# One portfolio, three lending reserves

Alice's ETH can back her USDC loan and fund Bob's ETH loan at the same time.
Each token has a **reserve** of cash and loans. A deposit earns interest when
someone borrows that token. It also counts as collateral immediately.

## What if Bob borrows all the ETH?

Follow `mutual_loans` in the [test fixture](tests/common/mod.rs). Time stays
fixed so the balances below exclude interest. USDC stays at $1.

1. Alice supplies 5 ETH at $2,000 each. Bob supplies 20,000 USDC. They can
   borrow up to $7,000 and $14,000 respectively.
2. Alice borrows 6,000 USDC. Bob borrows all 5 ETH. The ETH reserve has
   **zero cash**, but Alice still owns shares worth 5 ETH.
3. ETH falls to $1,400. Alice's collateral is worth $7,000. Her $6,000 debt
   exceeds the liquidation threshold of $5,600.
4. Carol pays 2,000 USDC toward Alice's debt. With the 5% bonus, she receives
   $2,100 worth of Alice's shares, a claim on 1.5 ETH. No ETH moves.
   Alice still owes $4,000 against $4,900, so another liquidation is possible.
5. Bob repays 2 ETH. In the next block Carol redeems her shares for 1.5 ETH.
   The reserve now has 0.5 ETH in cash and 3 ETH on loan.

Carol's **receipt** is a separate balance of the same shares. It earns interest
and bears losses, but cannot back a loan. Crediting Carol's regular portfolio
would make every liquidation compete for one exclusive write. Receipt credits
add together, even if Carol herself owes ETH.

## Run the example

Run the [test](tests/test.rs) from the repository root after [setup](../../README.md#setup).

```sh
cargo test -p lending --locked --test test redeem_after_liquidity_returns
cargo test -p lending --locked
thruput test -p lending --no-capture
```

The first command runs the walkthrough. The second runs the native suite.
The third builds and tests the RV32
lending contract. The ERC20s and test oracle run natively in both suites.
No node or relay is needed.

## Use the market

Deploy and initialize the [market](src/market.rs) together. `config()` lists
the tokens in asset order (USDC, ETH, BTC in the tests). Approve the market
before it pulls tokens. One owner can owe two assets, but cannot supply and
owe the same asset. Repay or withdraw that asset in full to switch sides.

| Call | Result |
| --- | --- |
| `supply(asset, amount, min_shares)` | Deposit tokens and receive portfolio shares. |
| `withdraw(asset, shares, min_amount)` | Burn portfolio shares for available cash. |
| `borrow(asset, amount)` | Take cash against the whole portfolio. |
| `repay(asset, max_amount)` | Pay up to the outstanding debt. |
| `liquidate(owner, debt_asset, collateral_asset, max_payment, min_shares)` | Pay another owner's debt for receipt shares. |
| `redeem(asset, shares, min_amount)` | Burn receipts for available cash. |
| `write_off(owner)` | Clear debt if all remaining collateral is worthless. |

Read `position(owner)` for shares and debt units, `receipts(owner, asset)` for
seized shares and `reserve(asset)` for cash, debt, rates and the share price.
`health(owner)` values the portfolio in USD millionths multiplied by the
number of atoms per token. Its available credit is a risk limit. Check cash
separately.

## Which writes can merge?

| State | Rule |
| --- | --- |
| Cash | Supply and repayment release capacity. Borrowing and redemption consume it. Other transactions can use released capacity from the next block. |
| Total supply shares and debt units | Each operation adds or subtracts a delta from a `Balance`. |
| Interest and share price | Each [reserve](src/reserve.rs) saves its opening index and share ratio before the first change. Equal writes merge. |
| One owner's position | An exclusive write or delete prevents two transactions from spending the same collateral or claim. A single transaction can compose several calls. |
| Open positions | A second capacity constraint caps the pool's storage exposure. Closing the last balance deletes the record and returns a slot. |
| Receipts | Credits to one liquidator merge. Redemptions must fit both the receipt balance and reserve cash. |
| Losses | Write-offs in a reserve conflict with issuing, redeeming, seizing or relying on its shares as collateral, even for a loan in another asset. |

Commit order can choose winners when liquidity is scarce. There is no fairness
guarantee. A stream of conflicting share trades can delay loss recognition.
The slot limit covers portfolios only. Tiny positions can occupy all slots.
Fund storage for receipt balances separately when sizing the market's storage
budget. The tests fund predicted addresses before deployment.

## Follow the money

Amounts are integer token atoms. Use three trusted, exact-transfer tokens with
the same decimals and no clawbacks or callbacks. Direct transfers to the pool
stay outside its accounting. Only successful contract operations issue claims.

- [Accounting](src/accounting.rs) sets each annual borrow rate to 200 basis points plus the floor of 1,800 times
  debt divided by cash plus debt. A debt-free market quotes 200 basis points.
  Simple interest runs for whole elapsed seconds at the previous interval's
  opening utilization, with a 365-day year. It compounds at checkpoints.
  A read projects the index without saving it. Checkpoint frequency therefore
  affects compounding and truncation.
- Debt units start at 10¹² per atom. Round new units and individual payoffs up,
  partial burns and aggregate loan value down. A split payoff can cost an extra
  atom. Repay with a maximum to close exactly. Suppliers share the interest
  through the value of cash plus outstanding loans. Both share issuance and
  redemption round down. Use the minimum-output arguments to bound slippage.
- Shares and debt units use `i128` balances. At the initial scale of 10¹²
  units per atom, each total can represent about 1.7 × 10²⁶ atoms.
- All deposits and withdrawals use the block's opening share price. A
  withdrawal cannot change the price of a later deposit in the same transaction.
- If a block ends with no supplier shares, the pool assigns any rounding
  remainder to locked reserve shares. If a deposit commits alongside the
  final redemptions, the new supplier shares in that remainder instead.
  A claim worth less than one atom cannot be redeemed alone.
- The trusted [oracle](src/oracle.rs) quotes USD millionths per whole token. Missing,
  zero, mismatched, future or expired quotes stop borrowing, liquidation and
  withdrawal against debt. A source age equal to the limit is valid. A price
  published by a separate transaction takes effect next block. Repayment,
  deposits and debt-free withdrawals work without quotes.
- Borrowing and withdrawal require debt at or below 70% of collateral value.
  Liquidation starts strictly above 80%. Value each deposit down to whole
  atoms and each debt up to its payoff. Portfolio totals must fit in `u128`.
- A liquidator selects one debt and one deposit. Seized shares round down.
  The cost of all selected shares rounds up. A zero seizure fails. Even a
  fraction of an atom can have value, so settlement uses the exact share ratio.
- Exhausting the last valuable collateral removes all residual debts from
  their respective reserves. Each reserve's shareholders bear its losses.
  The cumulative loss counter sums individually floored write-offs, so it
  can differ from the change in aggregate book value by rounding. A reserve
  with outstanding shares but no assets rejects new deposits. If a borrower
  has only worthless collateral, anyone can call `write_off` without a price
  feed. See `cascading_losses` in the fixture.

## Reproduce the contention comparison

```sh
thruput test -p lending --match-test guest_storm --no-capture
```

One liquidator attempts 64 partial liquidations on distinct borrowers in one
block. All ETH is on loan. In the control, every transaction writes the same payment of 3,000
to one shared test cell. The writes conflict because they are exclusive,
even though the values match. Both runs use the same lending code, borrowers,
price drop and allowances.

| RV32 workload | Attempts | Commits | Commit conflicts |
| --- | ---: | ---: | ---: |
| With shared exclusive write | 64 | 1 | 63 |
| With the market's normal updates | 64 | 64 | 0 |

The test reconciles cash, loans, shares, receipts and the liquidator's allowance.
It prints elapsed harness time, gas per attempted liquidation
(excluding the control write) and peak guest stack bytes. The executor submits
transactions sequentially against one snapshot. These counts measure which
transactions fit together. They do not establish network TPS or wall-clock
speedup.

**Try a change.** In `liquidity_and_position_conflicts_roll_back_transfers`
in the [native tests](tests/test.rs), two borrowers request 40 and 60 atoms.
A supplier wants to withdraw 61. A donation gives the contract 101 tokens,
but only 100 count as cash. Move the withdrawal before the first borrow.
Predict which requests commit, then update the assertions and rerun the test.

This is a research example. It has no live price service, insurance fund,
close factor, liquidation scheduler or independent security audit.
