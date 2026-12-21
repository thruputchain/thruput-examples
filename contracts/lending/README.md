# Lending market

This example shows how to build a lending market on Thruput. Users deposit
tokens to earn interest and can borrow other tokens against their deposits.
The contract lets borrowers share the available cash while preventing any
one borrower from spending the same borrowing power twice.

The market supports three tokens. Each has its own **reserve**, which tracks
cash, outstanding loans and interest. Each user has one **portfolio** that
combines their deposits and debts across all three reserves.

## Run the example

After [setup](../../README.md#setup), run these commands from the repository
root. You do not need a node.

```sh
# Follow one loan from deposit to withdrawal.
cargo test -p lending --locked --test test earn_interest_and_close

# Run all native tests.
cargo test -p lending --locked

# Build and test the lending contract on RV32.
thruput test -p lending --no-capture
```

Both suites use native ERC20 contracts and a test price feed.

## Follow a loan

The `lifecycle` test in [tests/common/mod.rs](tests/common/mod.rs) uses
USDC, ETH and BTC as test tokens. Amounts below are in atoms, the smallest
unit of each token.

1. **Supply.** Alice deposits 200,000 USDC atoms. She receives shares that
   represent her portion of the USDC reserve.
2. **Borrow.** Bob deposits ETH and BTC. At the test prices, his combined
   deposits let him borrow up to 140,000 USDC atoms. He borrows 100,000.
3. **Accrue interest.** Half the USDC reserve is on loan, so the annual
   borrow rate is 11%. After one year, the reserve holds 100,000 atoms in
   cash and records 111,000 in outstanding debt.
4. **Repay.** Bob pays 50,000, then asks the market to collect the remaining
   balance. The final payment is 61,001 because the partial payment rounds
   down the number of debt units it clears. Bob withdraws his ETH and BTC.
5. **Withdraw.** In the next block, Alice exchanges her shares for 211,001
   USDC atoms. She receives her deposit plus the interest Bob paid.

Alice's share count stayed the same throughout the loan. The value of each
share rose as interest accrued. How much she could withdraw at any moment
also depended on how much cash the reserve held.

## Use the market

Deploy and initialize the [market](src/market.rs) together. `config()` lists
the tokens by asset ID: `0` for USDC, `1` for ETH and `2` for BTC in the
tests. Give the market an ERC20 allowance before it pulls tokens.

| Call | What it does |
| --- | --- |
| `supply(asset, amount, min_shares)` | Deposit tokens and receive shares. The deposit immediately counts as collateral. |
| `borrow(asset, amount)` | Borrow tokens from the reserve against the portfolio. |
| `repay(asset, max_amount)` | Pay up to the outstanding balance. |
| `withdraw(asset, shares, min_amount)` | Exchange deposit shares for tokens. |
| `liquidate(owner, debt_asset, collateral_asset, max_payment, min_shares)` | Repay another user's debt in exchange for collateral shares. |
| `redeem(asset, shares, min_amount)` | Exchange liquidation receipts for tokens. |
| `write_off(owner)` | Clear debt when all remaining collateral is worthless. |

A user can borrow two assets against one deposit. To borrow an asset they
already supply, they must first withdraw all their shares in it. To supply
an asset they owe, they must first repay it in full.

Use `position(owner)` to read shares and debt units. Before borrowing, check
both `health(owner)` for remaining borrowing power and `reserve(asset)` for
available cash. Health values use USD millionths multiplied by the number
of atoms per token.

### Interest and share prices

Each [reserve](src/reserve.rs) sets its annual borrow rate from the fraction
of its assets on loan:

```text
utilization = debt / (cash + debt)
annual borrow rate = 2% + 18% × utilization
share price = (cash + debt) / total shares
```

A debt-free reserve starts at 2%. [Accounting](src/accounting.rs) applies
simple interest for elapsed seconds at the previous interval's rate. Interest
compounds when the reserve saves an updated debt index. Reads project the
index without saving it.

Deposits and withdrawals use the block's opening share price, even across
several calls in one transaction. Both round the output down. Use `min_shares`
and `min_amount` to set the smallest acceptable output.
If a block ends with no supplier shares, the reserve locks any rounding
remainder in shares. A supplier who deposits in the same block as the last
withdrawals shares in that remainder instead.

### Collateral and liquidation

After a borrow or withdrawal, debt must be at most **70%** of the remaining
collateral value. If debt rises above **80%**, another user can repay part
or all of the debt in exchange for collateral shares with a 5% bonus.
The market values fractional shares before rounding down the monetary value.
It rounds each loan's payoff up to whole atoms.

For example, Alice deposits ETH and borrows USDC. Bob borrows all the ETH.
When ETH falls to $1,400 and Alice crosses the threshold, Carol can still
pay $2,000 of Alice's debt for shares worth 1.5 ETH. `liquidate` moves those
shares to Carol's `receipts(owner, asset)` balance. Credits to this separate
balance can merge without changing Carol's borrowing power.

Receipts earn interest and bear losses. Carol can call
`redeem(asset, shares, min_amount)` when the reserve has cash. A claim worth
less than one atom cannot be redeemed on its own.

If the last valuable collateral is gone, each affected reserve writes off
its remaining loan to that borrower. Its shareholders bear the loss. If a
loss leaves another borrower with only worthless collateral, anyone can
call `write_off(owner)`. A fractional claim still has value even when it
rounds down to zero atoms.

## Which transactions can commit together?

In `liquidity_and_position_conflicts_roll_back_transfers` in the
[native tests](tests/test.rs), four transactions see the same 100 atoms
of available cash. Each request fits on its own. In this commit order:

| Request | Result | Reason |
| --- | --- | --- |
| Bob borrows 40 | Commits | The reserve has enough cash. |
| Bob borrows 40 again | Conflicts | The first transaction already changed Bob's portfolio. |
| Alice withdraws 61 | Conflicts | Only 60 atoms of capacity remain. |
| Carol borrows 60 | Commits | Her portfolio is independent and the loan fits. |

The contract uses different storage rules for different constraints:

- A `CapacityConstraint` limits spending to each reserve's available cash.
  Other transactions can use deposits and repayments from the next block.
- An exclusive `Value` protects each portfolio, even when two transactions
  borrow different assets. A conflict rolls back the entire transaction,
  including token transfers.
- `Balance` updates add together for total shares, debt units and receipt
  credits. Equal writes of the opening interest index and share price merge.
- A write-off changes the share price next block. Deposits in the same block
  share the loss, while shares withdrawn that block escape it.
- A borrow or withdrawal that relies on BTC as collateral cannot commit in
  the same block as a BTC write-off, even if the loan is in ETH. Both actions
  write to the same `Value` in the BTC reserve. Matching actions can merge.

Try moving Alice's withdrawal before Bob's first loan. Which requests fit now?

### Run the concurrency experiment

```sh
thruput test -p lending --match-test guest_storm --no-capture
```

One liquidator settles loans for 64 different borrowers against one block
snapshot. With the market's normal updates, all 64 transactions commit.
Adding one exclusive write to a shared test cell reduces that to one commit.
The test checks which transactions can commit together, not network throughput.

## Assumptions and limits

- Use three trusted tokens with equal precision, exact transfers, no callbacks
  and no clawbacks. Direct transfers to the market do not increase lending capacity.
- The [oracle](src/oracle.rs) must supply fresh, positive USD prices for each
  asset in a health check. A borrower also needs a fresh price to add a new
  collateral asset. They can still add to an existing deposit or repay during
  an outage. Debt-free deposits and withdrawals need no prices.
- The market limits open portfolios. Fund storage for receipt balances as
  well. The tests fund the predicted contract addresses before deployment.
- Share and debt balances use `i128`. At the initial scale of 10¹² units per
  atom, each balance can represent about 1.7 × 10²⁶ atoms.
- After a total loss, the reserve rejects deposits while shares remain. Owners
  can burn worthless shares with `withdraw` or `redeem` and a minimum of zero.
  Withdrawing the last shares of a debt-free portfolio releases its slot.
