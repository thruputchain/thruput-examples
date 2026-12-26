//! The GSR driver in front of a real pool: a handler, its LP token, and two ERC20s.
//!
//! The rule itself is tested in `src/gsr.rs`. These check what only a pool can show: that the
//! requests of a block are laned and handed to the handler in the order the rule chooses, that the
//! price it follows is the pool's, and that a later block's requests wait for an earlier one's.

use swap_gsr_driver::*;
use swap_if::*;
use swap_pair::{from_token, to_token};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

hash_ident! { static TEST_ADDR: ContractAddress; }
hash_ident! { static FACTORY_ADDR: ContractAddress; }
// The driver takes requests from the router alone; these tests enqueue as it.
hash_ident! { static ROUTER_ADDR: ContractAddress; }
hash_ident! { static PROVIDER: ContractAddress; }
hash_ident! { static ALICE: ContractAddress; }
hash_ident! { static MALLORY: ContractAddress; }

hash_ident! { static TOKEN_0_NONCE: DeployNonce; }
hash_ident! { static TOKEN_1_NONCE: DeployNonce; }
hash_ident! { static LP_NONCE: DeployNonce; }
hash_ident! { static HANDLER_NONCE: DeployNonce; }
hash_ident! { static DRIVER_NONCE: DeployNonce; }

const CONTRACT_FUNDING: i64 = 1_000_000_000;
const CAPACITY: u32 = 16;
const POOL_DEPTH: Amount = 1_000_000_000_000;
const WALLET: Amount = 100 * POOL_DEPTH;

// A front-run, the victim's trade, and a back-run, as in `src/gsr.rs`.
const FRONT_RUN: Amount = POOL_DEPTH / 50;
const VICTIM: Amount = POOL_DEPTH / 200;
const BACK_RUN: Amount = POOL_DEPTH / 50;

// The code of a pool's two tokens, its handler and its driver.
type ContractHashes = (
    ContractHash<ERC20Client>,
    ContractHash<SwapHandlerClient>,
    ContractHash<SwapDriverClient>,
);

#[derive(Clone)]
struct Pool {
    env: TestEnvironmentHandle,
    tokens: Addresses,
    handler: Address<SwapHandlerClient>,
    driver: Address<SwapDriverClient>,
}

// Without anything to add liquidity with, the trades would all fail; a pool with liquidity, and
// three traders who have let the handler take their tokens.
fn pool() -> Pool {
    pool_with(CAPACITY)
}

// A pool whose driver holds up to `capacity` requests.
//
// Under `guest_test` the contracts are the RV32 artifacts `thruput build` made (with `erc20` built
// `-F metadata`, as `scripts/build-guest.sh` builds it), run by the mock executor under the
// protocol's limits -- its 64 KiB of guest memory among them.
fn pool_with(capacity: u32) -> Pool {
    let env = TestEnvironment::new(None);

    #[cfg(not(feature = "guest_test"))]
    let (token_hash, handler_hash, driver_hash): ContractHashes = (
        ContractHash::of_mock(&erc20::register_mock_contract(&env)),
        ContractHash::of_mock(&swap_handler::register_mock_contract(&env)),
        ContractHash::of_mock(&swap_gsr_driver::register_mock_contract(&env)),
    );

    #[cfg(feature = "guest_test")]
    let (token_hash, handler_hash, driver_hash): ContractHashes = {
        let load = |name: &str| {
            let path = format!("../../../target/thruput/{name}.rv32a");
            env.setup_create_contract(&load_rv32_contract(path))
        };
        (
            ContractHash::new(load("erc20")),
            ContractHash::new(load("swap_handler")),
            ContractHash::new(load("swap_gsr_driver")),
        )
    };

    let accounts: [&ContractAddress; 5] = [&TEST_ADDR, &FACTORY_ADDR, &PROVIDER, &ALICE, &MALLORY];
    for addr in accounts {
        env.setup_grant_storage_tokens(addr, CONTRACT_FUNDING);
    }
    let lp_hash = token_hash.cast::<LiquidityToken>();
    fund_deploy_target(&env, &TEST_ADDR, &TOKEN_0_NONCE, &token_hash);
    fund_deploy_target(&env, &TEST_ADDR, &TOKEN_1_NONCE, &token_hash);
    fund_deploy_target(&env, &FACTORY_ADDR, &LP_NONCE, &lp_hash);
    fund_deploy_target(&env, &FACTORY_ADDR, &HANDLER_NONCE, &handler_hash);
    let driver = fund_deploy_target(&env, &FACTORY_ADDR, &DRIVER_NONCE, &driver_hash);

    let tokens = exec(&env, &TEST_ADDR, || {
        let tokens = [
            token_hash.deploy(&TOKEN_0_NONCE),
            token_hash.deploy(&TOKEN_1_NONCE),
        ];
        for token in &tokens {
            #[cfg(not(feature = "guest_test"))]
            token.client().initialize(&TEST_ADDR);
            #[cfg(feature = "guest_test")]
            thruput_erc20_metadata_if::ERC20MetadataClient::new(token)
                .initialize(&TEST_ADDR, None, None, None);

            let token = token.client();
            for user in users() {
                token.mint(user, to_token(WALLET));
            }
        }
        tokens
    });
    env.advance_block();

    // As the factory would: the handler (the pool, adopting its LP token), then its driver.
    let handler = exec(&env, &FACTORY_ADDR, || {
        let lp = lp_hash.deploy(&LP_NONCE);
        let handler = handler_hash.deploy(&HANDLER_NONCE);
        handler.client().initialize(
            Address::from_ref(&FACTORY_ADDR),
            &tokens[0],
            &tokens[1],
            &lp,
            &driver,
        );
        handler
    });
    env.advance_block();

    exec(&env, &FACTORY_ADDR, || {
        driver_hash.deploy(&DRIVER_NONCE);
        driver
            .client()
            .initialize(&handler, &ROUTER_ADDR, capacity, 4);
    });
    env.advance_block();

    for user in users() {
        exec(&env, user, || {
            for token in &tokens {
                token.client().adjust_allowance(&handler, to_token(WALLET));
            }
        });
    }
    env.advance_block();

    Pool {
        env,
        tokens,
        handler,
        driver,
    }
}

impl Pool {
    // Enqueue `request`, as the router, in a block of its own.
    fn request(&self, request: SwapRequest) -> RequestId {
        let driver = self.driver;
        let request = std::sync::Mutex::new(Some(request));
        let id = exec(&self.env, &ROUTER_ADDR, move || {
            driver
                .client()
                .request(request.lock().unwrap().take().unwrap())
        });
        self.env.advance_block();
        id
    }

    // Enqueue `requests` in turn, as the router, all in one block: one batch.
    fn request_block<const K: usize>(&self, requests: [SwapRequest; K]) -> [RequestId; K] {
        let driver = self.driver;
        let requests = std::sync::Mutex::new(Some(requests));
        let ids = exec(&self.env, &ROUTER_ADDR, move || {
            requests
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .map(|request| driver.client().request(request))
        });
        self.env.advance_block();
        ids
    }

    // Try to enqueue `request`, as the router, returning the whole result.
    fn try_request(&self, request: SwapRequest) -> TransactResult {
        let driver = self.driver;
        let request = std::sync::Mutex::new(Some(request));
        let r = self.env.transact(|tx| {
            tx.call(&ROUTER_ADDR).run(|| {
                driver
                    .client()
                    .request(request.lock().unwrap().take().unwrap())
            })
        });
        self.env.advance_block();
        r
    }

    fn provide(&self, amount: Amount) -> RequestId {
        self.request(SwapRequest::add_liquidity(
            &PROVIDER,
            [amount, amount],
            [0, 0],
            &PROVIDER,
        ))
    }

    fn crank(&self) -> TransactResult {
        self.crank_for(8)
    }

    // Crank with gas for a batch of `batch_size`.
    fn crank_for(&self, batch_size: u32) -> TransactResult {
        let driver = self.driver;
        let r = self.env.transact(|tx| {
            tx.call(&TEST_ADDR).run(|| {
                driver
                    .client()
                    .with_gas_limit(process_requests_gas(batch_size))
                    .process_requests()
            })
        });
        self.env.advance_block();
        r
    }

    fn reserves(&self) -> Amounts {
        let handler = self.handler;
        exec(&self.env, &TEST_ADDR, || {
            handler.client().pool_state().reserves
        })
    }

    fn balance(&self, user: &'static ContractAddress, token: usize) -> Amount {
        let token = self.tokens[token];
        exec(&self.env, &TEST_ADDR, || {
            from_token(token.client().get_balance_of(user))
        })
    }
}

// A front-run, the victim's trade, and a back-run, in that order.
fn sandwich() -> [SwapRequest; 3] {
    [
        SwapRequest::swap_exact_in(&MALLORY, FRONT_RUN, 0, 1, &MALLORY),
        SwapRequest::swap_exact_in(&ALICE, VICTIM, 0, 1, &ALICE),
        SwapRequest::swap_exact_in(&MALLORY, BACK_RUN, 0, 0, &MALLORY),
    ]
}

// Within a block, the order that matters is not the order of arrival. Queued as a sandwich -- the
// front-run first, then the victim's trade, then the back-run, all in one block -- the batch
// reaches the pool as GSR orders it: from p₀, the back-run lowers the price, and only then do the
// two trades that raise it go, in the queue's order. The victim's trade is not between Mallory's.
#[test]
fn a_sandwich_comes_apart() {
    let pool = pool();
    pool.provide(POOL_DEPTH);
    pool.crank().assert_success();
    assert_eq!(pool.reserves(), [POOL_DEPTH, POOL_DEPTH]);

    let [front, victim, back] = pool.request_block(sandwich());

    let crank = pool.crank();
    crank.assert_success();
    assert_eq!(crank.assert_return_as::<(u32, u32)>(), (3, 0));
    let order = swap_request_ids(&crank);
    assert_eq!(order[0], back);
    assert_same(&order[1..], &[front, victim]);

    // Valued at p₀ (one for one, here), Mallory's round trip cost her the fees and bought her
    // nothing.
    assert!(pool.balance(&MALLORY, 0) + pool.balance(&MALLORY, 1) < 2 * WALLET);
}

// The rule orders the requests of one block, and no more. The same sandwich queued over three
// blocks is three batches of one, and reaches the pool as it arrived: a request never waits for one
// enqueued in a later block.
#[test]
fn blocks_keep_their_order() {
    let pool = pool();
    pool.provide(POOL_DEPTH);
    pool.crank().assert_success();

    let [front, victim, back] = sandwich().map(|request| pool.request(request));

    let crank = pool.crank();
    crank.assert_success();
    assert_eq!(crank.assert_return_as::<(u32, u32)>(), (3, 0));
    assert_eq!(swap_request_ids(&crank), [front, victim, back]);
}

// Liquidity goes first only within its block, so liquidity that keeps arriving cannot keep a trade
// waiting: a trade queued a block before it reaches the pool ahead of all of it.
#[test]
fn liquidity_arriving_later_does_not_overtake_a_trade() {
    use swap_pair::events::{LiquidityMintEvent, SwapEvent};

    let pool = pool();
    pool.provide(POOL_DEPTH);
    pool.crank().assert_success();

    let trade = pool.request(SwapRequest::swap_exact_in(&ALICE, VICTIM, 0, 1, &ALICE));
    let provided = pool.request_block([(); 4].map(|_| {
        SwapRequest::add_liquidity(&PROVIDER, [POOL_DEPTH, POOL_DEPTH], [0, 0], &PROVIDER)
    }));

    let crank = pool.crank();
    crank.assert_success();
    assert_eq!(crank.assert_return_as::<(u32, u32)>(), (5, 0));
    assert_eq!(swap_request_ids(&crank), [trade]);
    assert_same(&mint_request_ids(&crank), &provided);

    // The trade's event comes before any of the liquidity's.
    let position = |sig| {
        let events = crank.events();
        events
            .iter()
            .position(|e| EmittedEvent::from(e).topic(0) == sig)
    };
    assert!(position(SwapEvent::signature()) < position(LiquidityMintEvent::signature()));
}

// Liquidity goes first, from a lane of its own, and the trades then follow the price it left --
// which the driver reads from the pool. With the reserves the batch began with, an empty pool, the
// price would be at p₀ throughout, and the trades would all lower it first.
#[test]
fn trades_follow_the_price_liquidity_left() {
    let pool = pool();

    let [front, victim, back] = sandwich();
    let liquidity =
        SwapRequest::add_liquidity(&PROVIDER, [POOL_DEPTH, POOL_DEPTH], [0, 0], &PROVIDER);
    let [front, victim, back, provided] = pool.request_block([front, victim, back, liquidity]);

    let crank = pool.crank();
    crank.assert_success();
    assert_eq!(crank.assert_return_as::<(u32, u32)>(), (4, 0));
    assert_eq!(mint_request_ids(&crank), [provided]);
    let order = swap_request_ids(&crank);
    assert_eq!(order[0], back);
    assert_same(&order[1..], &[front, victim]);
}

// A trade that its limit refuses changes nothing, and the next step reads the same price.
#[test]
fn a_refused_trade_leaves_the_price_where_it_was() {
    let pool = pool();
    pool.provide(POOL_DEPTH);
    pool.crank().assert_success();

    // The back-run goes first, but asks for more than it can get, and fails. The price is still at
    // p₀, so the rule lowers it again if it can -- and, with nothing left to lower it, takes the
    // raising lane.
    let [front, victim, _] = sandwich();
    let back = SwapRequest::swap_exact_in(&MALLORY, BACK_RUN, BACK_RUN, 0, &MALLORY);
    let [front, victim, back] = pool.request_block([front, victim, back]);

    let crank = pool.crank();
    crank.assert_success();
    assert_eq!(crank.assert_return_as::<(u32, u32)>(), (3, 1));
    assert_eq!(request_failed_ids(&crank), [back]);
    assert_same(&swap_request_ids(&crank), &[front, victim]);
}

// The lanes share the queue's one ceiling: a request is turned away when the queue is full, whatever
// lane it would have gone in.
#[test]
fn the_lanes_share_one_ceiling() {
    let pool = pool();

    for i in 0..CAPACITY {
        let size = POOL_DEPTH / 1000 * (1 + Amount::from(i));
        pool.request(SwapRequest::swap_exact_in(&ALICE, size, 0, i % 2, &ALICE));
    }

    let overrun = pool.try_request(SwapRequest::add_liquidity(
        &PROVIDER,
        [1, 1],
        [0, 0],
        &PROVIDER,
    ));
    overrun.frame().assert_success();
    overrun.assert_commit_failed_nondeterministically();
}

// The contract sets the least a crank must take: whatever is waiting, up to the pool's
// `min_crank_batch` (4 here). A crank funded for less is refused before it touches the queue, and
// the batch is left for one that pays for it.
#[test]
fn a_crank_owes_what_is_waiting_up_to_the_floor() {
    let pool = pool();
    pool.provide(POOL_DEPTH);
    pool.crank().assert_success();

    for i in 0..4 {
        let size = POOL_DEPTH / 1000 * (1 + i);
        pool.request(SwapRequest::swap_exact_in(
            &ALICE,
            size,
            0,
            u32::try_from(i % 2).unwrap(),
            &ALICE,
        ));
    }

    let driver = pool.driver;
    let refused = exec(&pool.env, &TEST_ADDR, move || {
        driver
            .client()
            .with_gas_limit(process_requests_gas(1))
            .try_process_requests()
            .err()
            .and_then(|e| e.try_as::<SwapDriverError>())
    });
    assert_eq!(refused, Some(SwapDriverError::BatchTooSmall));
    pool.env.advance_block();

    let paid = pool.crank_for(4);
    assert_eq!(paid.assert_return_as::<(u32, u32)>(), (4, 0));
}

// A crank streams, holding no batch, so however long it runs its memory does not grow: half the
// factory's queue of trades in one crank. Natively memory is unbounded, so this shows something
// only under `guest_test`. (`GSR_BATCH` sets another size. Past about 199 swaps a crank fails
// whatever its driver: each swap emits five events, and a transaction may emit 1000.)
#[test]
fn a_long_crank_drains() {
    let n: u32 = std::env::var("GSR_BATCH")
        .map(|v| v.parse().unwrap())
        .unwrap_or(128);
    let pool = pool_with(n.max(16));
    pool.provide(POOL_DEPTH);
    pool.crank().assert_success();

    enqueue_trades(&pool, n);

    let crank = pool.crank_for(n);
    crank.assert_success();
    assert_eq!(crank.assert_return_as::<(u32, u32)>(), (n, 0));
}

// Queue `n` small trades, in both directions and of both kinds, each in a block of its own.
fn enqueue_trades(pool: &Pool, n: u32) {
    for i in 0..n {
        let size = POOL_DEPTH / 100_000 * Amount::from(1 + i % 7);
        let in_index = i % 2;
        pool.request(if i / 2 % 2 == 0 {
            SwapRequest::swap_exact_in(&ALICE, size, 0, in_index, &ALICE)
        } else {
            SwapRequest::swap_exact_out(&ALICE, size, Amount::MAX, in_index, &ALICE)
        });
    }
}

/////////////////////// helpers /////////////////////////////////////////////

fn users() -> [&'static ContractAddress; 3] {
    [&PROVIDER, &ALICE, &MALLORY]
}

// Grant storage tokens at the address `deployer` will deploy `code` to, so the contract is solvent
// once it is there, and return that address.
fn fund_deploy_target<C>(
    env: &TestEnvironmentHandle,
    deployer: &ContractAddress,
    nonce: &DeployNonce,
    code: &ContractHash<C>,
) -> Address<C> {
    let address = exec(env, deployer, || code.deploy_address(nonce));
    env.setup_grant_storage_tokens(&address, CONTRACT_FUNDING);
    address
}

fn exec<T>(
    env: &TestEnvironmentHandle,
    addr: &ContractAddress,
    f: impl Fn() -> T + std::panic::RefUnwindSafe,
) -> T {
    use std::sync::{Arc, Mutex};

    let out: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
    env.transact(|tx| {
        tx.call(addr).run(|| {
            *Arc::clone(&out).lock().unwrap() = Some(f());
        })
    })
    .assert_success();

    Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap()
}

// The same ids, in whatever order: the queue's order within a block is its own.
fn assert_same(a: &[RequestId], b: &[RequestId]) {
    let sorted = |ids: &[RequestId]| {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    };
    assert_eq!(sorted(a), sorted(b));
}

// The request ids carried by the `SwapEvent`s a transaction emitted, in order.
fn swap_request_ids(r: &TransactResult) -> Vec<RequestId> {
    use swap_pair::events::SwapEvent;

    let sig = SwapEvent::signature();
    r.events()
        .iter()
        .filter(|e| EmittedEvent::from(*e).topic(0) == sig)
        .map(|e| {
            TypedEvent::<SwapEvent>::new(e)
                .payload()
                .request_id
                .unwrap()
        })
        .collect()
}

// ... and by its `LiquidityMintEvent`s.
fn mint_request_ids(r: &TransactResult) -> Vec<RequestId> {
    use swap_pair::events::LiquidityMintEvent;

    let sig = LiquidityMintEvent::signature();
    r.events()
        .iter()
        .filter(|e| EmittedEvent::from(*e).topic(0) == sig)
        .map(|e| {
            TypedEvent::<LiquidityMintEvent>::new(e)
                .payload()
                .request_id
                .unwrap()
        })
        .collect()
}

// The ids carried by the `RequestFailed` events a transaction emitted.
fn request_failed_ids(r: &TransactResult) -> Vec<RequestId> {
    let sig = RequestFailed::signature();
    r.events()
        .iter()
        .filter_map(|e| {
            let e = EmittedEvent::from(e);
            (e.topic(0) == sig).then(|| RequestId::new(*e.topic(1).expect("request_id topic")))
        })
        .collect()
}
