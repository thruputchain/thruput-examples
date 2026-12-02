# Commitments and private payments

A wallet can keep amounts private while the contract decides whether a spend is valid. Follow how the contract uses one Ristretto255 operation to add commitments, check that a merge preserves value, and verify the ranges on a payment with change.

Follow a shop’s notes through two lessons. Each runs on its own contract.

1. [Merge two committed notes](commitment-merge/README.md). The shop combines 3 and 4 into 7. First the contract adds the commitments. Then the shop chooses a fresh blinding and proves that the total stays the same.
2. [Pay an invoice and keep the change](payment-change/README.md). Starting with a 7-unit note, the shop pays a supplier 5 and keeps 2. The contract verifies the sum and both output ranges. The supplier checks its own note against the invoice.
