//! Events emitted by the swap contracts.

use crate::{
    Amount, Amounts, ERC20Client, LiquidityToken, RequestId, SwapDriverClient, SwapHandlerClient,
};
use thruput_sdk::*;

/// Emitted by the pair when liquidity is added (`mint_lp`).
#[derive(Event, Clone, Debug, PartialEq, Eq, Hash)]
pub struct LiquidityMintEvent<'a> {
    /// The source of the deposit
    #[topic]
    pub sender: &'a ContractAddress,

    /// The amount of LP tokens minted
    pub amount_minted: Amount,

    /// The recipient of the minted LP tokens
    #[topic]
    pub recipient: &'a ContractAddress,

    /// The identifier of the batch-request this mint fulfilled, if it originated from one (see
    /// [`RequestId`]).
    pub request_id: Option<RequestId>,
}

impl<'a> LiquidityMintEvent<'a> {
    pub fn new(
        sender: &'a ContractAddress,
        amount_minted: Amount,
        recipient: &'a ContractAddress,
        request_id: Option<RequestId>,
    ) -> Self {
        Self {
            sender,
            amount_minted,
            recipient,
            request_id,
        }
    }
}

/// Emitted by the pair when liquidity is removed (`burn_lp`).
#[derive(Event, Clone, Debug, PartialEq, Eq, Hash)]
pub struct LiquidityBurnEvent<'a> {
    /// The source of the burned LP tokens
    #[topic]
    pub sender: &'a ContractAddress,

    /// The amounts of reserve tokens redeemed
    pub amounts_redeemed: Amounts,

    /// The recipient of the redeemed tokens
    #[topic]
    pub recipient: &'a ContractAddress,

    /// The identifier of the batch-request this burn fulfilled, if it originated from one (see
    /// [`RequestId`]).
    pub request_id: Option<RequestId>,
}

impl<'a> LiquidityBurnEvent<'a> {
    pub fn new(
        sender: &'a ContractAddress,
        amounts_redeemed: Amounts,
        recipient: &'a ContractAddress,
        request_id: Option<RequestId>,
    ) -> Self {
        Self {
            sender,
            amounts_redeemed,
            recipient,
            request_id,
        }
    }
}

/// Emitted by the pair on a `swap`.
#[derive(Event, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SwapEvent<'a> {
    /// The source of the input amounts
    #[topic]
    pub sender: &'a ContractAddress,

    /// The amounts paid into the swap pair
    pub amounts_in: Amounts,

    /// The amounts returned from the swap pair
    pub amounts_out: Amounts,

    /// The recipient of the swap proceeds
    #[topic]
    pub recipient: &'a ContractAddress,

    /// The identifier of the batch-request this burn fulfilled, if it originated from one (see
    /// [`RequestId`]).
    pub request_id: Option<RequestId>,
}

impl<'a> SwapEvent<'a> {
    pub fn new(
        sender: &'a ContractAddress,
        amounts_in: Amounts,
        amounts_out: Amounts,
        recipient: &'a ContractAddress,
        request_id: Option<RequestId>,
    ) -> Self {
        Self {
            sender,
            amounts_in,
            amounts_out,
            recipient,
            request_id,
        }
    }
}

/// Emitted by the pair whenever the recorded reserves are updated.
#[derive(Event, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SyncEvent {
    /// The token-reserve amounts as of the moment of the `sync` call
    pub reserves: Amounts,
}

impl SyncEvent {
    pub fn new(reserves: Amounts) -> Self {
        Self { reserves }
    }
}

/// Emitted by the factory when it creates a pair's contracts (cf. UniswapV2's `PairCreated`).
#[derive(Event, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct PoolCreated<'a> {
    #[topic]
    pub token0: &'a Address<ERC20Client>,

    #[topic]
    pub token1: &'a Address<ERC20Client>,

    pub liquidity_token: Address<LiquidityToken>,

    /// The pool itself, which performs the pair's operations.
    pub handler: Address<SwapHandlerClient>,

    pub driver: Address<SwapDriverClient>,

    /// The total number of pairs after this one was created.
    pub pair_count: u32,
}
