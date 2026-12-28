# Commitments and private payments

This is an early sketch of how to mix on and off-chain privacy features on
thruput. They are simple-ish examples showcasing a couple variations on
Pedersen commitments to hide an attribute on a transaction. In particular we're
interested in showcasing how much more can be implemented in a smart contract
on Thruput since it unlocks so much more compute!

A wallet can keep amounts private while the contract decides whether a spend is valid. Follow how the contract uses one Ristretto255 operation to add commitments, check that a merge preserves value, and verify the ranges on a payment with change.

Follow a shop’s notes through two lessons. Each runs on its own contract.

1. [Merge two committed notes](commitment-merge/README.md). The shop combines 3 and 4 into 7. First the contract adds the commitments. Then the shop chooses a fresh blinding and proves that the total stays the same.
2. [Pay an invoice and keep the change](payment-change/README.md). Starting with a 7-unit note, the shop pays a supplier 5 and keeps 2. The contract verifies the sum and both output ranges. The supplier checks its own note against the invoice.

For a hash-based variation, [pay four invoices with one proof](hash-payment/README.md). This experimental lesson runs a STARK verifier in contract code and measures what it takes to settle the payment in the local SDK executor.
