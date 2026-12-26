//! Tests for the swap factory: one-transaction pool bring-up, the pair registry, and the protocol
//! fee flowing to the factory's `fee_to`.

use swap_factory::{Addresses, POOL_FUNDING, SwapFactoryClient, SwapFactoryError};
use swap_handler::SwapHandlerClient;
use swap_if::{LiquidityToken, SwapHashes};
use swap_pair::Pair;
use swap_pair::u256::U256;
use thruput_erc20_if::{Difference, ERC20Client};
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::Node;
use thruput_sdk::*;

hash_ident! { pub static DEPLOYER: ContractAddress; }
hash_ident! { pub static FEE_ADDR: ContractAddress; }
// The factory hands this on to every driver it creates, as the only address whose requests they
// will take. Nothing here enqueues, so a bare address stands in for the router contract.
hash_ident! { pub static ROUTER_ADDR: ContractAddress; }

// Enough for the fee test's prime + donation + second add.
const SUPPLY: u128 = 3_000_000;

// Storage tokens granted to each contract under the default cost model, well above what these tests
// spend.
const CONTRACT_FUNDING: i64 = 1_000_000_000;

// What the tests hand `create_pair` for each of the pool's three contracts.
const FUNDING: u128 = POOL_FUNDING.recommended;

// Deploy nonces, at module scope so a contract's deterministic address can be computed (and funded)
// before it is deployed.
hash_ident! { static T0_NONCE: DeployNonce; }
hash_ident! { static T1_NONCE: DeployNonce; }
hash_ident! { static T2_NONCE: DeployNonce; }
hash_ident! { static FACTORY_NONCE: DeployNonce; }

// Under the default cost model a contract pays for the storage it writes. Grant storage tokens to
// the (deterministic) address `DEPLOYER` will deploy `hash` to with `nonce`, so the freshly
// deployed contract is solvent.
fn fund_deploy_target<C>(env: &TestEnvironmentHandle, nonce: &DeployNonce, code: &ContractHash<C>) {
    let addr =
        exec_tx(env, &DEPLOYER, || code.deploy_address(nonce)).expect("compute deploy address");
    env.setup_grant_storage_tokens(&addr, CONTRACT_FUNDING);
}

struct Setup {
    env: TestEnvironmentHandle,
    factory: Address<SwapFactoryClient>,
    token0: Address<ERC20Client>,
    token1: Address<ERC20Client>,
    // The token the factory deploys, for tests that need one more of them.
    token_hash: ContractHash<ERC20Client>,
}

// Register the pool's contracts, deploy two funded tokens, and deploy+init a factory with `fee_to =
// Some(FEE_ADDR)`.
fn setup() -> Setup {
    setup_with_fee(Some(FEE_ADDR))
}

// The pool's contracts, natively for ordinary tests and as built guest binaries under `guest_test`
// -- where gas is metered for real, which is what the protocol-fee calibration needs.
#[cfg(not(feature = "guest_test"))]
fn register_contracts(
    env: &TestEnvironmentHandle,
) -> (SwapHashes, ContractHash<SwapFactoryClient>) {
    (
        SwapHashes {
            token: ContractHash::of_mock(&erc20::register_mock_contract(env)),
            handler: ContractHash::of_mock(&swap_handler::register_mock_contract(env)),
            driver: ContractHash::of_mock(&swap_driver::register_mock_contract(env)),
        },
        ContractHash::of_mock(&swap_factory::register_mock_contract(env)),
    )
}

#[cfg(feature = "guest_test")]
fn register_contracts(
    env: &TestEnvironmentHandle,
) -> (SwapHashes, ContractHash<SwapFactoryClient>) {
    let load = |name: &str| load_rv32_contract(format!("../../../target/thruput/{name}.rv32a"));

    (
        SwapHashes {
            token: ContractHash::new(env.setup_create_contract(&load("erc20"))),
            handler: ContractHash::new(env.setup_create_contract(&load("swap_handler"))),
            driver: ContractHash::new(env.setup_create_contract(&load("swap_driver"))),
        },
        ContractHash::new(env.setup_create_contract(&load("swap_factory"))),
    )
}

fn setup_with_fee(fee_to: Option<ContractAddress>) -> Setup {
    let env = thruput_sdk::TestEnvironment::new(None); // use default cost model

    let (hashes, factory_hash) = register_contracts(&env);
    // The pool's LP token and the tokens it swaps are the same ERC20 code.
    let token_hash = hashes.token.cast::<ERC20Client>();

    // The native token is a precompile: it is live at its address from genesis and cannot be
    // redeployed. It still keeps its allowance ledger in its own storage, and pays for it like any
    // other contract.
    env.setup_grant_storage_tokens(&ADDRESS_NATIVE_TOKEN, CONTRACT_FUNDING);

    // Under the default cost model each contract pays for the storage it writes, so pre-fund the
    // deployer and the contracts it deploys directly.
    env.setup_grant_storage_tokens(&DEPLOYER, CONTRACT_FUNDING);
    fund_deploy_target(&env, &T0_NONCE, &token_hash);
    fund_deploy_target(&env, &T1_NONCE, &token_hash);
    fund_deploy_target(&env, &FACTORY_NONCE, &factory_hash);

    // Deploy + init two tokens, minting a supply to the deployer.
    let (token0, token1) = exec_tx(&env, &DEPLOYER, || {
        let t0 = token_hash.deploy(&T0_NONCE);
        let t1 = token_hash.deploy(&T1_NONCE);
        t0.client().initialize(&DEPLOYER);
        t1.client().initialize(&DEPLOYER);
        t0.client().mint(&DEPLOYER, i128::try_from(SUPPLY).unwrap());
        t1.client().mint(&DEPLOYER, i128::try_from(SUPPLY).unwrap());
        (t0, t1)
    })
    .unwrap();
    env.advance_block();

    // Deploy + init the factory.
    let factory = exec_tx(&env, &DEPLOYER, || {
        let f = factory_hash.deploy(&FACTORY_NONCE);
        f.client().initialize(hashes, fee_to, &ROUTER_ADDR);
        f
    })
    .unwrap();
    env.advance_block();

    // The factory funds the pool's three contracts as it deploys them, on the allowance the creator
    // grants it.
    exec_tx(&env, &DEPLOYER, || {
        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
            .adjust_allowance(&factory, CONTRACT_FUNDING as Difference);
    })
    .unwrap();
    env.advance_block();

    Setup {
        env: env.clone(),
        factory,
        token0,
        token1,
        token_hash,
    }
}

// The registry's creation-ordered list is a `Vector`, whose length is written under an exclusive
// lock, so the factory creates at most one pool per block: of two `create_pair`s for *different*
// pairs in one block, the second's frame runs to completion but its commit is refused (it is left
// out of the block, not included as a failure) and submitted again in the next block, it lands.
#[test]
fn a_second_pool_in_one_block_fails_at_commit() {
    let s = setup();

    // A third token, for a second pair.
    fund_deploy_target(&s.env, &T2_NONCE, &s.token_hash);
    let token_hash = s.token_hash;
    let token2 = exec_tx(&s.env, &DEPLOYER, || {
        let t2 = token_hash.deploy(&T2_NONCE);
        t2.client().initialize(&DEPLOYER);
        t2
    })
    .unwrap();
    s.env.advance_block();

    let (factory, token0, token1) = (s.factory, s.token0, s.token1);
    let create = |a: Address<ERC20Client>, b: Address<ERC20Client>| {
        exec_tx(&s.env, &DEPLOYER, move || {
            factory.client().create_pair(&a, &b, FUNDING)
        })
    };

    create(token0, token1).expect("the first pool of the block");
    let refused = create(token0, token2).expect_err("the second fails at commit");
    refused.assert_commit_failed_nondeterministically();
    s.env.advance_block();

    // Nothing of the refused one reached the registry ...
    exec_tx(&s.env, &DEPLOYER, || {
        let factory = factory.client();
        assert_eq!(factory.all_pairs_length(), 1);
        assert_eq!(factory.get_pair(&token0, &token2), None);
    })
    .unwrap();

    // ... and, submitted again, it goes through.
    let pool = create(token0, token2).expect("submitted again in the next block");
    s.env.advance_block();
    exec_tx(&s.env, &DEPLOYER, || {
        let factory = factory.client();
        assert_eq!(factory.all_pairs_length(), 2);
        assert_eq!(factory.get_pair(&token0, &token2), Some(pool.handler));
    })
    .unwrap();
}

// A `funding` below the factory's floor is refused outright, before anything is deployed. This is
// the only under-funding the factory can report: past the floor, a shortfall is only felt when the
// transaction's storage deposits are reserved, which leaves the transaction out of the block rather
// than aborting it. See `SwapFactoryError::InsufficientFunding`.
#[test]
fn create_pair_refuses_funding_below_the_floor() {
    let s = setup();

    let result = exec_tx(&s.env, &DEPLOYER, || {
        s.factory.client().try_create_pair(&s.token0, &s.token1, 1)
    })
    .unwrap();
    assert_eq!(
        result.unwrap_err().try_as(),
        Some(SwapFactoryError::InsufficientFunding)
    );
    s.env.advance_block();

    // Nothing was created: the pair is still absent from the registry.
    exec_tx(&s.env, &DEPLOYER, || {
        let factory = s.factory.client();
        assert_eq!(factory.get_pair(&s.token0, &s.token1), None);
        assert_eq!(factory.all_pairs_length(), 0);
    })
    .unwrap();
}

#[test]
fn create_pair_brings_up_pool() {
    let s = setup();

    // The addresses the factory predicts it will deploy to (used off-chain to pre-fund the
    // contracts before they are initialized).
    let predicted = exec_tx(&s.env, &DEPLOYER, || {
        s.factory.client().pool_addresses(&s.token0, &s.token1)
    })
    .unwrap();

    // The whole pool is deployed and wired in a single transaction. If any sub-initialization had
    // failed, `create_pair` would have thrown.
    let pool = exec_tx(&s.env, &DEPLOYER, || {
        s.factory
            .client()
            .create_pair(&s.token0, &s.token1, FUNDING)
    })
    .unwrap();
    s.env.advance_block();

    // The prediction matched what was actually deployed
    assert_eq!(predicted, pool);

    exec_tx(&s.env, &DEPLOYER, || {
        let factory = s.factory.client();

        // Registry, order-independent.
        assert_eq!(factory.get_pair(&s.token0, &s.token1), Some(pool.handler));
        assert_eq!(factory.get_pair(&s.token1, &s.token0), Some(pool.handler));
        assert_eq!(factory.all_pairs_length(), 1);
        assert_eq!(factory.fee_to(), Some(FEE_ADDR));

        // Enumeration: the creation-ordered list yields the pool's two tokens (canonically
        // ordered), which `pool_addresses` resolves back to the pool that was just created. One
        // past the end is `None`.
        let tokens = factory.pair_at(0).expect("pair 0 in bounds");
        assert_eq!(tokens, sorted([s.token0, s.token1]));
        assert_eq!(factory.pool_addresses(&tokens[0], &tokens[1]), pool);
        assert_eq!(factory.pair_at(1), None);

        // The pair adopted its LP token and is initialized (empty reserves).
        let pool_client = pool.handler.client();
        let state = pool_client.pool_state();
        assert_eq!(state.liquidity_token, pool.liquidity_token);
        let [r0, r1] = state.reserves;
        assert_eq!((r0, r1), (0, 0));
    })
    .unwrap();

    // Creating the same pair again is rejected. (Both arms of `create_pair`'s guard, in the one
    // test, so the successful bring-up above is not repeated.)
    let dup = exec_tx(&s.env, &DEPLOYER, || {
        s.factory
            .client()
            .try_create_pair(&s.token0, &s.token1, FUNDING)
    })
    .unwrap();
    assert_eq!(
        dup.unwrap_err().try_as(),
        Some(SwapFactoryError::PairExists)
    );
}

#[test]
fn fee_accrues_to_factory_fee_to() {
    let s = setup();

    let (pair, lp, t0, t1) = prime_and_grow(&s);

    let fee_before = exec_tx(&s.env, &DEPLOYER, || {
        ERC20Client::at(&lp).get_balance_of(&FEE_ADDR)
    })
    .unwrap();
    assert_eq!(fee_before, 0, "the first liquidity event mints no fee");

    // Snapshot the reserves and supply the next liquidity event will see.
    let [r0, r1] = exec_tx(&s.env, &DEPLOYER, || pair.client().pool_state().reserves).unwrap();
    let supply = exec_tx(&s.env, &DEPLOYER, || pair.client().pool_state().liquidity).unwrap();
    // k at the previous liquidity event (the prime, with equal reserves).
    let k_last = U256::from(PRIME) * U256::from(PRIME);

    // A second liquidity event triggers the protocol-fee mint to `fee_to`.
    second_liquidity_event(&s.env, pair, t0, t1).assert_success();
    s.env.advance_block();

    let fee = exec_tx(&s.env, &DEPLOYER, || {
        ERC20Client::at(&lp).get_balance_of(&FEE_ADDR)
    })
    .unwrap();

    // Expected: totalSupply * (rootK - rootKLast) / (5 * rootK + rootKLast), computed independently
    // from the on-chain reserves and supply. `U256` square roots and division are runtime
    // operations, so compute them in a transaction.
    let expected = exec_tx(&s.env, &DEPLOYER, || {
        let root_k = (U256::from(r0) * U256::from(r1)).integer_sqrt();
        let root_k_last = k_last.integer_sqrt();
        U256::from(supply) * (root_k - root_k_last) / (root_k * U256::from(5) + root_k_last)
    })
    .unwrap();

    // The fee reached the factory's `fee_to`, proving the pair consulted the factory dynamically.
    assert!(expected > U256::ZERO);
    assert_eq!(U256::from(u128::try_from(fee).unwrap()), expected);
}

// The liquidity a pool is primed with, and the amount donated afterwards to grow `k` the way
// accrued swap fees would.
const PRIME: u128 = 1_000_000;

// Create the pool, prime it with equal liquidity (which records `k_last` but mints no fee, there
// being no prior k), then donate and `sync` so that the next liquidity event finds a grown k.
// Returns `(pair, lp, token0, token1)`.
fn prime_and_grow(
    s: &Setup,
) -> (
    Address<SwapHandlerClient>,
    Address<LiquidityToken>,
    Address<ERC20Client>,
    Address<ERC20Client>,
) {
    // Copied out before the closures: capturing them through `s` would drag the whole `Setup` --
    // and its environment handle -- across `exec_tx`'s unwind boundary.
    let (factory, token0, token1) = (s.factory, s.token0, s.token1);

    let pool = exec_tx(&s.env, &DEPLOYER, || {
        factory.client().create_pair(&token0, &token1, FUNDING)
    })
    .unwrap();
    s.env.advance_block();

    let (pair, lp, t0, t1) = (pool.handler, pool.liquidity_token, token0, token1);

    deposit_and_mint(&s.env, pair, t0, t1).assert_success();
    s.env.advance_block();

    exec_tx(&s.env, &DEPLOYER, || {
        t0.client().transfer(&pair, i128::try_from(PRIME).unwrap());
        t1.client().transfer(&pair, i128::try_from(PRIME).unwrap());
        pair.client().sync();
    })
    .unwrap();
    s.env.advance_block();

    (pair, lp, t0, t1)
}

// The liquidity event that triggers the protocol fee, as its own transaction so that its cost can
// be read off the trace.
fn second_liquidity_event(
    env: &TestEnvironmentHandle,
    pair: Address<SwapHandlerClient>,
    t0: Address<ERC20Client>,
    t1: Address<ERC20Client>,
) -> TransactResult {
    env.transact(|tx| deposit_and_mint_frame(tx, pair, t0, t1))
}

// A liquidity event: the depositor moves its tokens into the pool, and then the pool's own frame
// mints against them. Both in one transaction, so the mint sees the deposit -- a second transaction
// would read the balances its own block began with.
fn deposit_and_mint(
    env: &TestEnvironmentHandle,
    pool: Address<SwapHandlerClient>,
    t0: Address<ERC20Client>,
    t1: Address<ERC20Client>,
) -> TransactResult {
    env.transact(|tx| deposit_and_mint_frame(tx, pool, t0, t1))
}

fn deposit_and_mint_frame(
    tx: &mut MockTransactionHandler,
    pool: Address<SwapHandlerClient>,
    t0: Address<ERC20Client>,
    t1: Address<ERC20Client>,
) -> FrameResult {
    tx.call(&DEPLOYER)
        .run_continuable(|frame| {
            t0.client().transfer(&pool, i128::try_from(PRIME).unwrap());
            t1.client().transfer(&pool, i128::try_from(PRIME).unwrap());

            frame
                .child_call(&pool)
                .run(|| {
                    let mut pair: Node<Pair> = swap_handler::pair_state();
                    pair.mint_lp(&DEPLOYER);
                })
                .assert_success();

            FrameAction::Close
        })
        .finish()
}

// The factory's canonical (ascending) token order, which its registry uses.
fn sorted(tokens: Addresses) -> Addresses {
    let [a, b] = tokens;
    if a <= b { [a, b] } else { [b, a] }
}

// Run `f` in a transaction called from `addr`, returning its value on success.
fn exec_tx<F, T>(
    env: &TestEnvironmentHandle,
    addr: &ContractAddress,
    f: F,
) -> Result<T, TransactResult>
where
    F: Fn() -> T + std::panic::RefUnwindSafe,
{
    use std::sync::{Arc, Mutex};

    let ret: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
    let r = env.transact(|tx| {
        tx.call(addr).run(|| {
            let ret = Arc::clone(&ret);
            *ret.lock().unwrap() = Some(f());
        })
    });
    let v = Mutex::into_inner(Arc::into_inner(ret).unwrap()).unwrap();

    if r.is_success() {
        Ok(v.unwrap())
    } else {
        Err(r)
    }
}
