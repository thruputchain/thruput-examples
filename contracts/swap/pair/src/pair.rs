//! The pair's operations (cf. UniswapV2Pair).
//!
//! Not a contract: these pair operations run inside contract `swap-handler`.
//!
//! Most events are emitted in `swap-handler`, which has more context
//! information than is available here. The one exception is `SyncEvent`, which
//! is emitted by `Reserves::update`.

use crate::reserves::*;
use crate::u256::{U256, mul_div_u128};
use crate::{Addresses, Amount, Amounts, SwapPairError};
use core::cmp::min;
use core::iter::zip;
use core::ops::Mul;
use swap_if::{LiquidityToken, SwapFactoryClient};
use thruput_sdk::storage::*;
use thruput_sdk::*;
use thruput_token_controls_if::TokenBurnClient;
use thruput_token_if::{TokenClient, TokenError};

/// Deployment API of the example token chosen for LP shares.
#[contract]
pub trait ExampleInit {
    fn initialize(&mut self, administrator: &ContractAddress);
}

/// The Token interface counts in `i128` (never negative on the wire); the
/// pair's arithmetic is in `u128`. A token reporting a negative amount is
/// misbehaving, and that is reported as the token's own error.
pub fn from_token(amount: i128) -> u128 {
    u128::try_from(amount).or_throw(TokenError::NegativeAmount)
}

/// The reverse: an amount above `i128::MAX` cannot be held by any token.
pub fn to_token(amount: u128) -> i128 {
    i128::try_from(amount).or_throw(TokenError::TooLarge)
}

/// The pool's configuration: everything set once, at creation, and never
/// changed.
///
/// One value rather than a field apiece, because every field of a storage
/// struct is a key of its own, and a transaction's first read of a key is a
/// database load priced at tens of thousands of gas -- more than the rest of a
/// swap's arithmetic put together. Kept together, a request's configuration is
/// one cold read however many of these it consults.
#[contract_type]
#[derive(Copy, Clone)]
// `Address` implements `Debug` on hosts only, so a guest build does not format addresses.
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct PoolConfig {
    // Token (A, B) addresses
    pub tokens: Addresses,

    // A subsidiary Token contract, implementing the LP token.
    pub lp_token: Address<LiquidityToken>,

    // The factory that created this pair.  The pair consults it for the
    // protocol `fee_to` (cf. UniswapV2Pair reading `factory.feeTo()`).
    pub factory: Address<SwapFactoryClient>,

    // The only contract whose requests swap-handler will handle.  The pair
    // never reads it, nor calls it; it is the handler's, and lives here only to
    // share the key.
    pub driver: ContractAddress,
}

/// The pair's state.
#[derive(Storage)]
pub struct Pair {
    // Configuration
    config: Value<PoolConfig>,

    // State: the reserve product (k) as of the most recent liquidity event,
    // used to compute the protocol fee.  Zero while the fee is disabled.
    k_last: Value<U256>,

    // State
    reserves: Value<Reserves>,
}

impl Pair {
    /// Adopt the pool's contracts.  Called once, by swap-handler's
    /// `initialize`.
    pub fn initialize(
        &mut self,
        factory: &Address<SwapFactoryClient>,
        token0: &Address<TokenClient>,
        token1: &Address<TokenClient>,
        // Deployed but not initialized:
        lp_token: &Address<LiquidityToken>,
        driver: &ContractAddress,
    ) {
        if self.config.try_get().none_if_missing().is_some() {
            throw(SwapPairError::AlreadyInitialized);
        }

        self.config.set(&PoolConfig {
            tokens: [*token0, *token1],
            lp_token: *lp_token,
            factory: *factory,
            driver: *driver,
        });
        self.k_last.set(&U256::ZERO);
        self.reserves.set(&Reserves::new());

        // Adopt the LP contract, initializing it under our control.
        ExampleInitClient::new(&self.liquidity_token()).initialize(&get_current_address());
    }

    /// The pool's configuration.
    pub fn config(&self) -> PoolConfig {
        self.config.get()
    }

    /// The LP token this pair mints and burns.
    pub fn liquidity_token(&self) -> Address<LiquidityToken> {
        self.config.get().lp_token
    }

    /// The last-recorded reserves, and when they were recorded.
    pub fn get_reserves(&self) -> (u128, u128, u32) {
        let r = self.reserves.get();
        let [r0, r1] = r.balances();
        (r0, r1, r.block_timestamp())
    }

    /// The cumulative prices, as UQ112x112 fixed-point values, for use as a
    /// time-weighted-average-price oracle.
    pub fn get_cumulative_prices(&self) -> [U256; 2] {
        self.reserves.get().cumulative_prices
    }

    /// The total supply of LP tokens.
    pub fn get_liquidity(&self) -> Amount {
        from_token(self.lp().total_supply())
    }

    /// Mint LP to `recipient` in exchange for the A/B-tokens deposited here
    /// since the last recorded reserves.
    ///
    /// Returns the amount minted.
    pub fn mint_lp(&mut self, recipient: &ContractAddress) -> Amount {
        let mut reserves = self.reserves.get();

        // Get the previous snapshot of our reserve balances
        let prev_balances = reserves.balances();

        // Get the current reserve balances, now that the LP has made transfers to us
        let balances = Self::token_balances(&self.tokens());

        // Record the new balances
        reserves.update(balances);
        self.reserves.set(&reserves);

        // Calculate the amounts provided by the user (i.e., the current
        // balances minus the previously-recorded reserve balances).
        let amounts = [
            balances[0].strict_sub(prev_balances[0]),
            balances[1].strict_sub(prev_balances[1]),
        ];

        ensure(
            amounts[0] > 0 && amounts[1] > 0,
            SwapPairError::InsufficientLiquidityMinted,
        );

        let lp = self.lp();

        // Mint the protocol fee (if enabled) on growth since the last liquidity
        // event, using the reserves prior to this deposit.
        let fee_on = self.mint_fee(prev_balances);

        // Read the supply *after* any fee mint
        let lp_total_supply = from_token(lp.total_supply());

        let lp_to_create = if lp_total_supply == 0 {
            // Permanently lock the first MINIMUM_LIQUIDITY tokens
            thruput_token_if::TokenMintClient::at(&self.liquidity_token())
                .mint(&Self::BLACK_HOLE, to_token(Self::MINIMUM_LIQUIDITY));

            let lp: u128 = U256::widening_mul_u128(amounts[0], amounts[1])
                .integer_sqrt()
                .try_into()
                .unwrap();
            lp.strict_sub(Self::MINIMUM_LIQUIDITY)
        } else {
            min(
                mul_div_u128(amounts[0], lp_total_supply, prev_balances[0]),
                mul_div_u128(amounts[1], lp_total_supply, prev_balances[1]),
            )
        };

        ensure(lp_to_create > 0, SwapPairError::InsufficientLiquidityMinted);

        // Mint the new liquidity to the address specified by the LP
        thruput_token_if::TokenMintClient::at(&self.liquidity_token())
            .mint(recipient, to_token(lp_to_create));
        let lp_minted = lp_to_create;

        // Record k for the next fee computation (reserves are now `balances`).
        if fee_on {
            self.set_k_last(balances);
        }

        // Return the amount of liquidity minted
        lp_minted
    }

    /// Return pair-tokens to `recipient` in exchange for the LP tokens
    /// deposited here.
    ///
    /// Returns the amounts redeemed.
    pub fn burn_lp(&mut self, recipient: &ContractAddress) -> Amounts {
        let tokens = self.tokens();
        let balances = Self::token_balances(&tokens);

        let lp = self.lp();

        // Amount of LP tokens returned to us
        let lp_returned = from_token(lp.get_balance());

        // Mint the protocol fee (if enabled) before computing the burn, using
        // the last-recorded reserves.
        let recorded = self.reserves.get().balances();
        let fee_on = self.mint_fee(recorded);

        // Read the supply *after* any fee mint.
        let total_liquidity = from_token(lp.total_supply());

        // NOTE: added this check to avoid divide-by-zero below
        ensure(total_liquidity > 0, SwapPairError::NoLiquidityToBurn);

        let amounts = [
            mul_div_u128(lp_returned, balances[0], total_liquidity),
            mul_div_u128(lp_returned, balances[1], total_liquidity),
        ];
        ensure(
            amounts[0] > 0 && amounts[1] > 0,
            SwapPairError::InsufficientLiquidityBurned,
        );

        // Vaporize our LP tokens: we hold them, so this is a holder's burn.
        TokenBurnClient::at(&self.liquidity_token()).burn(to_token(lp_returned));

        // Return pair tokens to the user
        Self::transfer_to(&tokens, recipient, amounts);

        // Update the record of our holdings
        let balances = Self::token_balances(&tokens);
        self.record_balances(balances);

        // Record k for the next fee computation (reserves now reflect the
        // post-burn balances).
        if fee_on {
            self.set_k_last(balances);
        }

        // Return amounts redeemed
        amounts
    }

    /// Swap the given amounts out to `recipient`, against whatever was paid
    /// in.
    ///
    /// Returns the input amounts, calculated from the change to the current
    /// contract's balance.
    pub fn swap(
        &mut self,
        amount0_out: Amount,
        amount1_out: Amount,
        recipient: &ContractAddress,
    ) -> Amounts {
        let amounts_out = [amount0_out, amount1_out];

        ensure(
            amounts_out[0] > 0 || amounts_out[1] > 0,
            SwapPairError::InsufficientOutputAmount,
        );

        // Get the previous reserve balances
        let mut reserves = self.reserves.get();
        let r = reserves.balances();

        ensure(
            amounts_out[0] < r[0] && amounts_out[1] < r[1],
            SwapPairError::InsufficientLiquidity,
        );

        let addrs = self.token_addrs();
        ensure(
            recipient != &addrs[0] && recipient != &addrs[1],
            SwapPairError::InvalidDestination,
        );
        let tokens = addrs.map(|addr| addr.client());

        Self::transfer_to(&tokens, recipient, amounts_out);

        // Optional TODO: Callback for flash-swap goes here.

        // Update the snapshot of reserve balances
        let balances = Self::token_balances(&tokens);
        reserves.update(balances);
        self.reserves.set(&reserves);

        // The unchecked subtractions here will not wrap, due to an `ensure` above
        let amounts_in = [
            // cur - (prev - out)
            balances[0].saturating_sub(Amount::from(r[0]) - amounts_out[0]),
            balances[1].saturating_sub(Amount::from(r[1]) - amounts_out[1]),
        ];

        ensure(
            amounts_in[0] > 0 || amounts_in[1] > 0,
            SwapPairError::InsufficientInputAmount,
        );

        let balance_adj = [
            U256::from(balances[0]) * 1000u32 - U256::from(amounts_in[0]) * 3u32,
            U256::from(balances[1]) * 1000u32 - U256::from(amounts_in[1]) * 3u32,
        ];
        let balance_prod = balance_adj[0].mul(balance_adj[1]);
        let reserve_adj = r.map(|b| U256::from(b) * 1000u32);
        let reserve_prod = reserve_adj[0] * reserve_adj[1];
        ensure(
            balance_prod >= reserve_prod,
            SwapPairError::InvalidSwapProduct,
        );

        amounts_in
    }

    /// Send any balance in excess of the recorded reserves to `to`.
    pub fn skim(&mut self, to: &ContractAddress) {
        let reserves = self.reserves.get();
        let prev_balances = reserves.balances();

        let tokens = self.tokens();
        let cur_balances = Self::token_balances(&tokens);

        let surpluses = [
            cur_balances[0].strict_sub(prev_balances[0]),
            cur_balances[1].strict_sub(prev_balances[1]),
        ];

        Self::transfer_to(&tokens, to, surpluses);
    }

    /// Record the pair's actual balances as its reserves. Emits `SyncEvent`.
    ///
    /// A sync that finds the reserves already equal to the balances writes
    /// nothing and emits nothing.  The reserves are one storage value that
    /// only one transaction per block can write, and the crank is the one
    /// that must: an idle sync that rewrote them (if only to stamp the block)
    /// would conflict with a crank in the same block, and since `sync` is open
    /// to anyone that would let anyone take the block's drain away from the
    /// crank for free.  Skipping the write loses nothing: the cumulative
    /// prices accrue linearly in the time the reserves stay unchanged, so the
    /// next real update accounts for the whole interval exactly as a chain of
    /// idle syncs would have.
    pub fn sync(&mut self) {
        self.record_balances(Self::token_balances(&self.tokens()));
    }

    // Record `balances` as the reserves, as `sync` does.
    fn record_balances(&mut self, balances: Amounts) {
        let mut reserves = self.reserves.load_mut();
        if reserves.balances() == balances {
            // Read only: the guard drops without writing.
            return;
        }
        reserves.update(balances);
    }
}

// Helper methods
impl Pair {
    pub const MINIMUM_LIQUIDITY: u128 = 1000;
    pub const BLACK_HOLE: ContractAddress = ContractAddress::zero();

    /// The LP token, as a client.
    pub fn lp(&self) -> TokenClient {
        TokenClient::at(&self.liquidity_token())
    }

    // The protocol-fee recipient, as reported by our factory.
    fn fee_to(&self) -> Option<ContractAddress> {
        self.config
            .get()
            .factory
            .client()
            .try_fee_to()
            .ok()
            .flatten()
    }

    /// The pool's two token addresses.
    pub fn token_addrs(&self) -> Addresses {
        self.config.get().tokens
    }

    /// The pool's two tokens, as clients.
    pub fn tokens(&self) -> [TokenClient; 2] {
        self.token_addrs().map(|addr| addr.client())
    }

    // Mint the protocol fee to `fee_to`, if enabled.
    // Returns whether the fee is enabled.
    //
    // The fee is equal to 1/6 of the growth in sqrt(k) since the last
    // liquidity event. `reserves` are the last-recorded reserves (before the
    // current event updates them).
    fn mint_fee(&mut self, reserves: Amounts) -> bool {
        let k_last = self.k_last.get();

        let Some(fee_to) = self.fee_to() else {
            // Fee disabled: clear any stale k so it isn't reused if the fee is
            // later re-enabled.
            if !k_last.is_zero() {
                self.k_last.set(&U256::ZERO);
            }
            return false;
        };

        if !k_last.is_zero() {
            let root_k = U256::widening_mul_u128(reserves[0], reserves[1]).integer_sqrt();
            let root_k_last = k_last.integer_sqrt();

            if root_k > root_k_last {
                let lp = self.lp();
                let total_supply = U256::from(from_token(lp.total_supply()));

                // liquidity = totalSupply * (rootK - rootKLast)
                //             / (5 * rootK + rootKLast)
                let numerator = total_supply * (root_k - root_k_last);
                let denominator = root_k * 5u32 + root_k_last;
                let liquidity: u128 = (numerator / denominator).try_into().unwrap();

                if liquidity > 0 {
                    thruput_token_if::TokenMintClient::at(&self.liquidity_token())
                        .mint(&fee_to, to_token(liquidity));
                }
            }
        }

        true
    }

    // Record k (= reserve0 * reserve1) as of the given balances, for the next
    // protocol-fee computation.
    fn set_k_last(&mut self, balances: Amounts) {
        self.k_last
            .set(&U256::widening_mul_u128(balances[0], balances[1]));
    }

    // Get our holdings of the A/B tokens.
    //
    // These helpers take the tokens rather than reading them from `config`,
    // which an operation has already done: a warm read still costs a syscall
    // and decoding the whole configuration.
    fn token_balances(tokens: &[TokenClient; 2]) -> Amounts {
        tokens.each_ref().map(|t| from_token(t.get_balance()))
    }

    fn transfer_to(tokens: &[TokenClient; 2], to: &ContractAddress, amounts: Amounts) {
        Self::try_transfer_to(tokens, to, amounts).unwrap_or_else(|e| throw(e));
    }

    fn try_transfer_to(
        tokens: &[TokenClient; 2],
        recipient: &ContractAddress,
        amounts: Amounts,
    ) -> Result<(), SwapPairError> {
        for (token, amount) in zip(tokens, amounts) {
            token
                .try_transfer(recipient, to_token(amount))
                .map_err(|_| SwapPairError::TransferFailed)?;
        }

        Ok(())
    }
}
