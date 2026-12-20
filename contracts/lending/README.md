# Lending against a shared pool

Two borrowers see the same 100 atoms of base liquidity. One borrows 40.
A supplier asks to withdraw 61. Another borrower asks for 60. All three
calls can finish successfully. Which transactions can commit together?

Run the [test](tests/test.rs) from the repository root after [setup](../../README.md#setup).

```sh
cargo test -p lending --locked --test test liquidity_and_position_conflicts -- --nocapture
cargo test -p lending --locked
thruput test -p lending --no-capture
```

The first test gives the pool one extra atom by direct transfer. Its ERC20
balance of 101 covers 40 + 61, but its lending capacity of 100 does not.
The 40 and 60 commit. The withdrawal and a duplicate 40 fail at commit and
leave no transfers behind.

The second command runs the native suite. The third builds and tests the RV32
lending contract. The ERC20s and test oracle run natively in both suites.
No node or relay is needed.

## Read the example

1. [Market](src/market.rs) holds one base token and two collateral tokens.
   Deploy and initialize together. Give the pool ERC20 allowances before it
   pulls funds. The caller owns the position. Supply mints shares and
   withdrawal burns them. Pledged tokens stay in escrow and earn no interest.
2. [Accounting](src/accounting.rs) prices loans without visiting borrowers.
   [Oracle](src/oracle.rs) reads a fixed, trusted contract. Only the
   [test fixture](tests/common/mod.rs) has a price setter.
3. Start with `lifecycle` and `crash` in the fixture. Then read `mixed` in
   [the native tests](tests/test.rs). It checks 16 seeded blocks of eight
   transactions against a separate integer ledger in both commit orders.
   Time stays fixed there so the ledger needs no interest implementation.

## Which writes can merge?

| State | Rule |
| --- | --- |
| Cash | Supply and repayment release capacity. Borrowing and redemption consume it. Other transactions can use released capacity from the next block. |
| Total supply shares and debt units | Each operation adds or subtracts a delta from a `Balance`. |
| Interest | Every market operation that changes cash or debt writes the same accrued index for the block-start balances and time. Equal writes merge. |
| One owner's position | An exclusive write or delete prevents two transactions from spending the same collateral or claim. A single transaction can compose several calls. |
| Open positions | A second capacity constraint caps the pool's storage exposure. Closing the last balance deletes the record and returns a slot. |
| Losses | Write-offs can share a block with one another. They conflict with issuing or redeeming supplier shares at the old price. |

Commit order can choose winners when liquidity is scarce. There is no fairness
guarantee. A stream of conflicting share trades can delay loss recognition.
The pool needs storage funding even with a slot limit. Tiny positions can
occupy all slots. The tests fund predicted deployment addresses before deployment.

## Follow the money

Amounts are integer token atoms. Use three trusted, exact-transfer tokens with
the same decimals and no clawbacks or callbacks. Direct transfers to the pool
stay outside its accounting. Only successful contract operations issue claims.

- The annual borrow rate is 200 basis points plus the floor of 1,800 times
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
- A transaction that redeems the last supplier shares cannot deposit again
  in that transaction. It would reset the price while other deposits still
  use the block-start price.
- If a block ends with no supplier shares, the pool assigns any rounding
  remainder to locked reserve shares. If a deposit commits alongside the
  final redemptions, the new supplier shares in that remainder instead.
  A claim worth less than one atom cannot be redeemed alone.
- Each price is USD millionths per whole token, including the base. Missing,
  zero, mismatched, future or expired quotes stop borrowing, liquidation and
  release against debt. A source age equal to the limit is valid. A price
  published by a separate transaction takes effect next block. Repayment,
  additional collateral and debt-free release work without quotes.
- Borrow and release require debt at or below 70% of collateral value.
  Liquidation starts strictly above 80%. For example, 1,000 collateral at
  $10 backs 6,300 base at $1. At $7.50 the liquidation limit falls to 6,000.
  Paying 3,000 buys 420 collateral with the 5% bonus. The remaining 580 backs
  a limit of 3,480, above the remaining debt of 3,300.
- A liquidator selects one collateral and caps payment. Seizure rounds down,
  and taking the last atom costs the rounded-up price. A zero seizure fails.
  Exhausting the last collateral removes residual debt from supplier assets.
  The cumulative loss counter sums individually floored write-offs, so it
  can differ from the change in aggregate book value by rounding. Suppliers
  bear losses in proportion to their shares. A borrower who also supplies
  keeps those shares and bears the same proportional loss. Only pledged
  assets serve as collateral. Stale or incorrect prices, delayed liquidations
  or insufficient liquidator capital can leave loans undercollateralized.

## Reproduce the contention comparison

```sh
thruput test -p lending --match-test guest_storm --no-capture
```

One liquidator attempts 64 partial liquidations on distinct borrowers in one
block. In the control, every transaction writes the same payment of 3,000
to one shared test cell. The writes conflict because they are exclusive,
even though the values match. Both runs use the same lending code, borrowers,
price drop and allowances.

| RV32 workload | Attempts | Commits | Commit conflicts |
| --- | ---: | ---: | ---: |
| With shared exclusive write | 64 | 1 | 63 |
| With the market's normal updates | 64 | 64 | 0 |

The test asserts these counts and reconciles cash, loans and transferred
collateral. It prints elapsed harness time, gas per attempted liquidation
(excluding the control write) and peak guest stack bytes. The executor submits
transactions sequentially against one snapshot. These counts measure which
transactions fit together. They do not establish network TPS or wall-clock
speedup.

**Try a change.** Change the order of the competing requests in the opening test,
putting the 61 withdrawal before the 40 borrow. Predict the winning set,
update the balance assertions and run it again.

This is a research example. It has no live price service, insurance fund,
close factor, liquidation scheduler or independent security audit.
