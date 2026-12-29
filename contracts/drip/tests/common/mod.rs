//! Helpers the test files share. Each file uses some of them.
#![allow(dead_code)]

use drip::*;
use erc20::ERC20Client;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use thruput_sdk::*;

/// What each trader starts with of each token, all of it on an allowance to the pool.
pub const BALANCE: i128 = 1_000_000_000_000;

/// Seconds between boundaries.
pub const INTERVAL: u32 = 10;

pub const SECOND: TimeSpan = TimeSpan::from_secs(1);

/// The pool's fee: 0.3%.
pub const FEE_BPS: u32 = 30;

/// The least an order may sell.
pub const MIN_ORDER: i128 = 1_000;

/// What the provider first deposits of each token: a price of 1.
pub const DEPTH: i128 = 1_000_000_000;

/// The traders every fixture funds, besides the numbered ones.
pub const NAMED: [&str; 5] = ["provider", "arb", "ana", "ben", "cy"];

/// How many numbered traders each fixture funds.
pub const CROWD: u32 = 64;

/// When every pool starts: a fixed time well clear of the epoch, on a boundary, so that tests
/// replay alike.
pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn trader_name(k: u32) -> String {
    format!("trader-{k}")
}

/// Run `f` as `caller` in the current block of `env`, require it to succeed, and return what it
/// returned.
pub fn call_as<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    caller: &ContractAddress,
    f: impl FnOnce() -> T,
) -> T {
    let out = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    env.transact(|tx| {
        tx.call(caller).run(AssertUnwindSafe(move || {
            *sink.lock().unwrap() = Some(f());
        }))
    })
    .assert_success();
    let value = out.lock().unwrap().take();
    value.unwrap()
}

/// The codes of the conflicts a commit failed with.
pub fn conflicts(result: TryCommitResult) -> Vec<DbConflictCode> {
    match result {
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticAll {
            conflicts,
        }) => conflicts.iter().map(|c| c.code).collect(),
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticFirst {
            first,
        }) => vec![first.code],
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/// A small deterministic generator, so that a failing case can be replayed.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number from `low` to `high`, both included.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.next_u64() % (high - low + 1)
    }

    /// An index below `len`.
    pub fn index_below(&mut self, len: usize) -> usize {
        usize::try_from(self.next_u64() % u64::try_from(len).unwrap()).unwrap()
    }

    /// A number from `low` to `high`, both included, spread evenly over its powers of two.
    pub fn spread(&mut self, low: u128, high: u128) -> u128 {
        let bits = 128 - high.leading_zeros();
        let low_bits = 128 - low.leading_zeros();
        let width = self.between(u64::from(low_bits), u64::from(bits));
        let top = if width >= 128 {
            u128::MAX
        } else {
            (1u128 << width) - 1
        };
        let value = (u128::from(self.next_u64()) << 64 | u128::from(self.next_u64())) & top;
        value.clamp(low, high)
    }
}

/// A pool on two fresh tokens, with the provider's first deposit in it, and traders who each
/// hold `BALANCE` of both tokens on an allowance to the pool.
pub struct Fixture {
    pub env: TestEnvironmentHandle,
    code: MockContract,
    // Kept so that the token contract stays registered.
    _token_code: MockContract,
    pub pool: ContractAddress,
    pub tokens: [ContractAddress; 2],
}

impl Fixture {
    /// A pool with `interval` seconds between boundaries, a fee of `fee_bps`, and `depth` of each
    /// token deposited.
    pub fn with(interval: u32, fee_bps: u32, depth: [i128; 2]) -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start() - SECOND * 10);
        env.set_block_time_step(Some(SECOND));
        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let creator = addr("creator");
        let traders: Vec<ContractAddress> = NAMED
            .iter()
            .map(|name| addr(name))
            .chain((0..CROWD).map(|k| addr(&trader_name(k))))
            .collect();

        let tokens = call_as(&env, &creator, {
            let token_code = *token_code.as_hash();
            let traders = traders.clone();
            move || {
                [sha256_static!("token-0"), sha256_static!("token-1")].map(|nonce| {
                    let token = deploy_contract(&nonce, &token_code);
                    ERC20Client::new(&token).initialize(&creator);
                    for trader in &traders {
                        ERC20Client::new(&token).mint(trader, BALANCE);
                    }
                    token
                })
            }
        });
        env.advance_block();

        // The creator deploys and starts the pool in one transaction, so nobody can start it
        // first.
        let terms = Terms {
            tokens: tokens.map(Address::new),
            interval,
            fee_bps,
            min_order: MIN_ORDER,
        };
        let pool = call_as(&env, &creator, {
            let code = *code.as_hash();
            move || {
                let pool = deploy_contract(&sha256_static!("drip"), &code);
                DripClient::new(&pool).initialize(terms);
                pool
            }
        });
        env.advance_block();
        for trader in traders {
            call_as(&env, &trader, move || {
                for token in tokens {
                    ERC20Client::new(&token).adjust_allowance(&pool, BALANCE);
                }
            });
        }
        env.advance_block();

        let fixture = Self {
            env,
            code,
            _token_code: token_code,
            pool,
            tokens,
        };
        if depth != [0, 0] {
            fixture.call("provider", move |c| c.deposit(depth, 0));
            fixture.env.advance_block();
        }
        fixture
    }

    pub fn new() -> Self {
        Self::with(INTERVAL, FEE_BPS, [DEPTH; 2])
    }

    /// The pool's code, to deploy another.
    pub fn code(&self) -> SHA256Hash {
        *self.code.as_hash()
    }

    /// `call_as`, against the pool.
    pub fn call<R: Send + 'static>(&self, caller: &str, f: impl FnOnce(DripClient) -> R) -> R {
        let pool = self.pool;
        call_as(&self.env, &addr(caller), move || f(DripClient::new(&pool)))
    }

    /// Run `f` as `caller` in the current block, without committing it yet: several of these
    /// execute before any commits, which is how a test puts them in one block.
    pub fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(DripClient) + 'static,
    ) -> MockTransactionHandler {
        let pool = self.pool;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(DripClient::new(&pool))))
            .assert_success();
        tx
    }

    /// The error a call as `caller` throws.
    pub fn refused(&self, caller: &str, error: DripError, f: impl FnOnce(DripClient) -> CallError) {
        self.call(caller, move |c| {
            assert_eq!(f(c).try_as::<DripError>(), Some(error));
        });
    }

    /// Move `seconds` seconds on, in one block.
    pub fn wait(&self, seconds: u64) {
        self.wait_until(self.now() + seconds);
    }

    /// The current block's time, in seconds since the Unix epoch, as the pool reads it.
    pub fn now(&self) -> u64 {
        self.call("viewer", |_| {
            get_block_timepoint().as_unix_nanos() / 1_000_000_000
        })
    }

    /// Move to a block at `time`, in seconds since the Unix epoch.
    pub fn wait_until(&self, time: u64) {
        let now = self.now();
        assert!(time > now, "second {time} is not ahead: it is {now}");
        self.env
            .advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(time));
    }

    /// `owner` places order `id`, selling `amount` of token `side` for `intervals` intervals, and
    /// the block ends.
    pub fn place(&self, owner: &str, id: u64, side: u32, amount: i128, intervals: u32) -> Order {
        let order = self.call(owner, move |c| c.place(id, side, amount, intervals));
        self.env.advance_block();
        order
    }

    /// `owner` collects order `id`, and the block ends.
    pub fn withdraw(&self, owner: &str, id: u64) -> Payout {
        let payout = self.call(owner, move |c| c.withdraw(id));
        self.env.advance_block();
        payout
    }

    /// `owner` cancels order `id`, and the block ends.
    pub fn cancel(&self, owner: &str, id: u64) -> Payout {
        let payout = self.call(owner, move |c| c.cancel(id));
        self.env.advance_block();
        payout
    }

    /// `trader` swaps `amount_in` of token `side_in`, and the block ends.
    pub fn swap(&self, trader: &str, side_in: u32, amount_in: i128) -> i128 {
        let out = self.call(trader, move |c| c.swap(side_in, amount_in, 0));
        self.env.advance_block();
        out
    }

    /// `provider` redeems `shares`, and claims them a second later, when the batch is paid.
    /// Returns what the claim paid.
    pub fn leave(&self, provider: &str, shares: i128) -> [i128; 2] {
        let batch = self.call(provider, move |c| c.redeem(shares));
        self.wait(1);
        let paid = self.call(provider, move |c| c.claim(batch));
        self.env.advance_block();
        paid
    }

    pub fn pool(&self) -> Pool {
        self.call("viewer", |c| c.pool())
    }

    pub fn payout(&self, owner: &str, id: u64) -> Payout {
        let owner = addr(owner);
        self.call("viewer", move |c| c.payout(owner, id))
    }

    /// What `who` holds of token `side`.
    pub fn balance(&self, who: ContractAddress, side: usize) -> i128 {
        let token = self.tokens[side];
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&who)
        })
    }

    /// What trader `name` holds of each token.
    pub fn holdings(&self, name: &str) -> [i128; 2] {
        [0, 1].map(|side| self.balance(addr(name), side))
    }

    /// What the pool contract holds of each token.
    pub fn held(&self) -> [i128; 2] {
        [0, 1].map(|side| self.balance(self.pool, side))
    }
}
