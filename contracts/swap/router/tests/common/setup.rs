use super::*;
use std::env;
use swap_factory::{POOL_FUNDING, SwapFactoryClient, SwapHashes};
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;

pub fn setup_etx() -> Result<Etx> {
    #[cfg(not(feature = "guest_test"))]
    {
        setup_etx_native()
    }

    #[cfg(feature = "guest_test")]
    {
        setup_etx_guest()
    }
}

pub fn setup_etx_native() -> Result<Etx> {
    let env = thruput_sdk::TestEnvironment::new(None); // use default cost model

    // Register the contracts the factory deploys, plus the factory and the single suite-wide router
    // (both deployed directly).
    let hashes = SwapHashes {
        token: ContractHash::of_mock(&token::register_mock_contract(&env)),
        handler: ContractHash::of_mock(&swap_handler::register_mock_contract(&env)),
        driver: ContractHash::of_mock(&swap_driver::register_mock_contract(&env)),
    };
    let factory_hash = ContractHash::of_mock(&swap_factory::register_mock_contract(&env));
    let router_hash = ContractHash::of_mock(&swap_router::register_mock_contract(&env));

    setup_contracts(&env, hashes, factory_hash, router_hash)
}

#[cfg(feature = "guest_test")]
pub fn setup_etx_guest() -> Result<Etx> {
    let guest_path =
        |name: &str, arch: &str| -> String { format!("../../../target/thruput/{name}.{arch}") };
    let load = |name: &str| load_rv32_contract(guest_path(name, "rv32a"));

    let token_contract = load("token");
    let handler_contract = load("swap_handler");
    let driver_contract = load("swap_driver");
    let router_contract = load("swap_router");
    let factory_contract = load("swap_factory");

    let env = thruput_sdk::TestEnvironment::new(None); // use default cost model

    let hashes = SwapHashes {
        token: ContractHash::new(env.setup_create_contract(&token_contract)),
        handler: ContractHash::new(env.setup_create_contract(&handler_contract)),
        driver: ContractHash::new(env.setup_create_contract(&driver_contract)),
    };
    let factory_hash = ContractHash::new(env.setup_create_contract(&factory_contract));
    let router_hash = ContractHash::new(env.setup_create_contract(&router_contract));

    setup_contracts(&env, hashes, factory_hash, router_hash)
}

// Storage tokens granted to each contract under the default cost model, well above what the swap
// flow spends.
const CONTRACT_FUNDING: i64 = 1_000_000_000;

// Deploy nonces, at module scope so a contract's deterministic address can be computed (and funded)
// before it is actually deployed.
hash_ident! { static TOKEN_0_NONCE: DeployNonce; }
hash_ident! { static TOKEN_1_NONCE: DeployNonce; }
hash_ident! { static FACTORY_NONCE: DeployNonce; }
hash_ident! { static ROUTER_NONCE: DeployNonce; }

// Under the default cost model, a contract must pay for the storage it writes. Grant storage tokens
// to the (deterministic) address `TEST_ADDR` will deploy `hash` to with `nonce`, so the freshly
// deployed contract is solvent.
fn fund_deploy_target<C>(env: &TestEnvironmentHandle, nonce: &DeployNonce, code: &ContractHash<C>) {
    let addr =
        exec_tx(env, &TEST_ADDR, || code.deploy_address(nonce)).expect("compute deploy address");
    env.setup_grant_storage_tokens(&addr, CONTRACT_FUNDING);
}

// Build the whole pool through the factory: deploy the A/B tokens, then have a freshly deployed
// factory create the pair, LP token, request handler, driver, and router in a single transaction.
#[rustfmt::skip]
pub fn setup_contracts(
    env: &TestEnvironmentHandle,
    hashes: SwapHashes,
    factory_hash: ContractHash<SwapFactoryClient>,
    router_hash: ContractHash<SwapRouterClient>,
) -> Result<Etx> {

    // The native token is a precompile: it is live at its address from genesis and cannot be
    // redeployed. Like any other contract, it pays for the allowance ledger it keeps in its own
    // storage.
    env.setup_grant_storage_tokens(&ADDRESS_NATIVE_TOKEN, CONTRACT_FUNDING);

    // Under the default cost model each contract pays for the storage it writes, so pre-fund
    // everything before it is deployed: the test-user addresses, and each directly-deployed
    // contract.
    env.setup_grant_storage_tokens(&TEST_ADDR, CONTRACT_FUNDING);
    for u in USERS {
        env.setup_grant_storage_tokens(u.addr, CONTRACT_FUNDING);
    }
    fund_deploy_target(env, &TOKEN_0_NONCE, &hashes.token);
    fund_deploy_target(env, &TOKEN_1_NONCE, &hashes.token);
    fund_deploy_target(env, &FACTORY_NONCE, &factory_hash);
    fund_deploy_target(env, &ROUTER_NONCE, &router_hash);

    // Deploy and init the A/B token contracts
    let deployed = exec_tx(env, &TEST_ADDR,
        || ab_tokens_deploy_init(&hashes.token.cast()))?;

    /* ----- */ env.advance_block(); /* ----- */

    // Seed our users with A/B tokens
    exec_tx(env, &TEST_ADDR, || airdrop_tokens(&deployed))?;

    /* ----- */ env.advance_block(); /* ----- */

    // Canonical token ordering -- the factory sorts the pair internally, so we track the tokens in
    // the same order for `token0()`/`token1()` to line up with the pair's reserve0/reserve1.
    let token_addrs = sorted(deployed);

    // Each driver the factory creates takes requests from the router alone, so the factory has to
    // be told the router's address -- deterministic, and so knowable before the router is deployed
    // just below.
    let router_addr_predicted =
        exec_tx(env, &TEST_ADDR, move || router_hash.deploy_address(&ROUTER_NONCE))?;

    // Deploy and initialize the factory (protocol fee disabled).
    let factory_addr = exec_tx(env, &TEST_ADDR, move || {
        let factory_addr = factory_hash.deploy(&FACTORY_NONCE);
        factory_addr.client().initialize(hashes, None, &router_addr_predicted);
        factory_addr
    })?;

    /* ----- */ env.advance_block(); /* ----- */

    // Deploy the single, suite-wide router, pointed at the factory.
    let router_addr = exec_tx(env, &TEST_ADDR, move || {
        let router_addr = router_hash.deploy(&ROUTER_NONCE);
        router_addr.client().initialize(&factory_addr);
        router_addr
    })?;
    assert_eq!(
        router_addr, router_addr_predicted,
        "the router must land at the address the factory was told"
    );

    /* ----- */ env.advance_block(); /* ----- */

    // The factory funds this pair's contracts (LP token, handler, driver) as it deploys them, on
    // the allowance it is granted here.
    exec_tx(env, &TEST_ADDR, move || {
        TokenClient::new(&ADDRESS_NATIVE_TOKEN)
            .adjust_allowance(&factory_addr, 3 * POOL_FUNDING.recommended as i128);
    })?;

    /* ----- */ env.advance_block(); /* ----- */

    // Create this pair's contracts via the factory.
    let pool = exec_tx(env, &TEST_ADDR, move || {
        factory_addr.client().create_pair(
            &token_addrs[0],
            &token_addrs[1],
            POOL_FUNDING.recommended,
        )
    })?;

    /* ----- */ env.advance_block(); /* ----- */

    let env = env.clone();
    let ctx = Ctx {
        router_addr,
        driver_addr: pool.driver,
        request_handler_addr: pool.handler,
        liquidity_token: pool.liquidity_token,
        token_addrs,
    };

    Ok(Etx { env, ctx })
}

#[rustfmt::skip]
pub fn setup_etx_primed() -> Result<Etx> {
    let etx = setup_etx()?;

    // Primer buys liquidity tokens, establishing a stable price
    let ctx = etx.ctx;
    let minted = etx.exec_depositing_as_pair(
        PRIMER,
        |u| ctx.user_buy_unpriced(u),
        |pair| pair.mint_lp(PRIMER.addr),
    )?;
    println!("> {} bought {:.3} LP", PRIMER.name, decimalized(minted));

    /* ----- */ etx.advance_block(); /* ----- */

    Ok(etx)
}

// The two token addresses in canonical (ascending) order, matching the factory's own sort.
fn sorted(tokens: Addresses) -> Addresses {
    if tokens[0] <= tokens[1] {
        tokens
    } else {
        [tokens[1], tokens[0]]
    }
}

// Deploy and init A/B token contracts, given the hash of a registered token contract.
fn ab_tokens_deploy_init(token_hash: &ContractHash<TokenClient>) -> Addresses {
    assert_eq!(&get_current_address(), &TEST_ADDR);

    // Deploy contracts for two tokens that we'd like to swap between
    let token0_addr = token_hash.deploy(&TOKEN_0_NONCE);
    let token1_addr = token_hash.deploy(&TOKEN_1_NONCE);

    let token0 = token::MetadataInitClient::new(&token0_addr);
    let token1 = token::MetadataInitClient::new(&token1_addr);

    // Initialize the token contracts, putting them under control of the test
    token0.initialize(
        TEST.addr,
        "AAA".try_into().unwrap(),
        "AAA".try_into().unwrap(),
        7,
    );
    token1.initialize(
        TEST.addr,
        "BBB".try_into().unwrap(),
        "BBB".try_into().unwrap(),
        7,
    );

    [token0_addr, token1_addr]
}

fn airdrop_tokens(token_addrs: &Addresses) {
    let token0 = token_addrs[0].client();
    let token1 = token_addrs[1].client();

    assert_eq!(from_token(token0.get_balance_of(ALICE.addr)), 0);
    assert_eq!(from_token(token1.get_balance_of(ALICE.addr)), 0);

    // Initial airdrops
    for u in USERS {
        token::TokenMintClient::new(&token_addrs[0]).mint(u.addr, to_token(u.init.0));
        token::TokenMintClient::new(&token_addrs[1]).mint(u.addr, to_token(u.init.1));
    }
}
