use super::*;

// Storage tokens granted to each contract under the default cost model, well above what these tests
// spend.
const CONTRACT_FUNDING: i64 = 1_000_000_000;

// How many requests the driver under test will hold at once. Deliberately far smaller than the
// figure the factory deploys with, so a test can reach the ceiling in a handful of transactions;
// comfortably above the depth any other test here queues.
pub const MAX_QUEUE_LEN: u32 = 8;

// The crank floor under test. Deliberately below `MAX_QUEUE_LEN`, so that a full queue exercises
// the cap (a crank owes the floor, not the backlog) and a shorter one exercises the floor tracking
// what is waiting.
pub const MIN_CRANK_BATCH: u32 = 4;

// Deploy nonces, at module scope so a contract's deterministic address can be computed (and funded)
// before it is deployed.
hash_ident! { static TOKEN_0_NONCE: DeployNonce; }
hash_ident! { static TOKEN_1_NONCE: DeployNonce; }
hash_ident! { static LP_NONCE: DeployNonce; }
hash_ident! { static HANDLER_NONCE: DeployNonce; }
hash_ident! { static DRIVER_NONCE: DeployNonce; }

// Under the default cost model a contract pays for the storage it writes. Grant storage tokens to
// the (deterministic) address `deployer` will deploy `hash` to with `nonce`, so the freshly
// deployed contract is solvent.
fn deploy_address_of<C>(
    env: &TestEnvironmentHandle,
    deployer: &ContractAddress,
    nonce: &DeployNonce,
    code: &ContractHash<C>,
) -> Address<C> {
    exec_tx(env, deployer, || code.deploy_address(nonce)).expect("compute deploy address")
}

fn fund_deploy_target<C>(
    env: &TestEnvironmentHandle,
    deployer: &ContractAddress,
    nonce: &DeployNonce,
    code: &ContractHash<C>,
) {
    let addr = deploy_address_of(env, deployer, nonce, code);
    env.setup_grant_storage_tokens(&addr, CONTRACT_FUNDING);
}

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

    // Register the token contract
    let token_contract = token::register_mock_contract(&env);
    let token_hash = ContractHash::of_mock(&token_contract);

    // Register the request-handler contract
    let handler_contract = swap_handler::register_mock_contract(&env);
    let handler_hash = ContractHash::of_mock(&handler_contract);

    // Register the driver contract
    let driver_contract = swap_driver::register_mock_contract(&env);
    let driver_hash = ContractHash::of_mock(&driver_contract);

    setup_contracts(&env, token_hash, handler_hash, driver_hash)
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

    let token_hash = ContractHash::new(env.setup_create_contract(&token_contract));
    let handler_hash = ContractHash::new(env.setup_create_contract(&handler_contract));
    let driver_hash = ContractHash::new(env.setup_create_contract(&driver_contract));

    setup_contracts(&env, token_hash, handler_hash, driver_hash)
}

#[rustfmt::skip]
pub fn setup_contracts(
    env: &TestEnvironmentHandle,
    token_hash: ContractHash<TokenClient>,
    handler_hash: ContractHash<SwapHandlerClient>,
    driver_hash: ContractHash<SwapDriverClient>,
) -> Result<Etx> {

    // Pre-fund the test addresses and each contract we deploy (at its deterministic address), so
    // their storage writes are solvent under the cost model.
    for u in USERS {
        env.setup_grant_storage_tokens(u.addr, CONTRACT_FUNDING);
    }
    fund_deploy_target(env, &TEST_ADDR, &TOKEN_0_NONCE, &token_hash);
    fund_deploy_target(env, &TEST_ADDR, &TOKEN_1_NONCE, &token_hash);
    fund_deploy_target(env, &FACTORY_ADDR, &LP_NONCE, &token_hash.cast::<LiquidityToken>());
    fund_deploy_target(env, &FACTORY_ADDR, &HANDLER_NONCE, &handler_hash);
    fund_deploy_target(env, &FACTORY_ADDR, &DRIVER_NONCE, &driver_hash);

    // Deploy and init the A/B token contracts
    let token_addrs = exec_tx(env, &TEST_ADDR, || ab_tokens_deploy_init(&token_hash))?;

    /* ----- */ env.advance_block(); /* ----- */

    // Seed our users with A/B tokens
    exec_tx(env, &TEST_ADDR, || airdrop_tokens(&token_addrs));

    /* ----- */ env.advance_block(); /* ----- */

    // As the factory, deploy and init the handler. It is the pool: it adopts the LP token, holds
    // the reserves, and performs the pair's operations itself. The handler takes requests from its
    // driver alone, and the driver is deployed below -- but to a deterministic address, so it can
    // be told now.
    let driver_addr_predicted = deploy_address_of(env, &FACTORY_ADDR, &DRIVER_NONCE, &driver_hash);

    let (request_handler_addr, liquidity_token) = exec_tx(env, &FACTORY_ADDR, || {
        handler_deploy_init(&handler_hash, &token_hash, token_addrs, &driver_addr_predicted)
    })?;

    /* ----- */ env.advance_block(); /* ----- */

    // As the factory, deploy and init a driver contract (pointed at the handler)
    let driver_addr = exec_tx(env, &FACTORY_ADDR, || {
        driver_deploy_init(&driver_hash, &request_handler_addr)
    })?;
    assert_eq!(
        driver_addr, driver_addr_predicted,
        "the driver must land at the address the handler was told"
    );

    /* ----- */ env.advance_block(); /* ----- */

    let env = env.clone();
    let ctx = Ctx {
        driver_addr,
        request_handler_addr,
        liquidity_token,
        token_addrs
    };

    Ok(Etx { env, ctx })
}

#[rustfmt::skip]
pub fn setup_etx_primed() -> Result<Etx> {
    let etx = setup_etx()?;

    // Primer buys liquidity tokens, establishing a stable price
    etx.user_buy_unpriced(PRIMER)?;

    /* ----- */ etx.advance_block(); /* ----- */

    Ok(etx)
}

// Contract code

// Deploy and init A/B token contracts, given the hash of a registered token contract.
fn ab_tokens_deploy_init(token_hash: &ContractHash<TokenClient>) -> Addresses {
    assert_eq!(&get_current_address(), &TEST_ADDR);

    // Deploy contracts for two tokens that we'd like to swap between
    let token0_addr = token_hash.deploy(&TOKEN_0_NONCE);
    let token1_addr = token_hash.deploy(&TOKEN_1_NONCE);

    #[cfg(not(feature = "token_metadata"))]
    {
        // Initialize the token contracts, putting them under control of the test
        token::ExampleInitClient::new(&token0_addr).initialize(TEST.addr);
        token::ExampleInitClient::new(&token1_addr).initialize(TEST.addr);
    }

    #[cfg(feature = "token_metadata")]
    {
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
    }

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

// Deploy and init the handler, which is the pool: it adopts the LP token and performs the pair's
// operations in its own frame.
fn handler_deploy_init(
    handler_hash: &ContractHash<SwapHandlerClient>,
    token_hash: &ContractHash<TokenClient>,
    token_addrs: Addresses,
    driver_addr: &Address<SwapDriverClient>,
) -> (Address<SwapHandlerClient>, Address<LiquidityToken>) {
    assert_eq!(&get_current_address(), &FACTORY_ADDR);

    // Deploy the LP-token contract (to be initialized by the handler)
    let lp_addr = token_hash.cast::<LiquidityToken>().deploy(&LP_NONCE);

    let handler_addr = handler_hash.deploy(&HANDLER_NONCE);
    let handler = handler_addr.client();

    handler.initialize(
        Address::from_ref(&FACTORY_ADDR),
        &token_addrs[0],
        &token_addrs[1],
        &lp_addr,
        driver_addr,
    );

    (handler_addr, handler.pool_state().liquidity_token)
}

// Deploy and init a driver contract, pointed at the request handler.
fn driver_deploy_init(
    driver_hash: &ContractHash<SwapDriverClient>,
    handler_addr: &Address<SwapHandlerClient>,
) -> Address<SwapDriverClient> {
    assert_eq!(&get_current_address(), &FACTORY_ADDR);

    let driver_addr = driver_hash.deploy(&DRIVER_NONCE);

    let driver = driver_addr.client();

    driver.initialize(handler_addr, &ROUTER_ADDR, MAX_QUEUE_LEN, MIN_CRANK_BATCH);

    driver_addr
}
