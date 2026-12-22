import { expect, it } from "vitest";
import { profitText, receiptText } from "./records";
import { hasFill, share } from "./contracts/market";

it("distinguishes breaking even on a matched order from a full refund", () => {
  expect(profitText(0n, 20_000_000n)).toBe("Break even");
  expect(profitText(0n, 0n)).toBe("Fully refunded");
});

it("does not redeem a zero fill, even at an exhausted price level", () => {
  const clearing = {
    yes_price: 62n,
    pairs: share,
    boundary: { side: 1n as const, available: 0n, requested: share },
  };
  expect(hasFill(clearing, "Yes", 62n)).toBe(false);
  expect(hasFill(clearing, "Yes", 63n)).toBe(true);
  expect(hasFill(clearing, "No", 38n)).toBe(true);
  expect(hasFill(clearing, "No", 37n)).toBe(false);
  expect(
    hasFill({ yes_price: null, pairs: 0n, boundary: null }, "Yes", 99n),
  ).toBe(false);
});

const row = {
  id: "test",
  side: "Yes",
  batch: "0",
  quantity: "1000000",
  limit: "62",
};
it("accounts for all native tokens when the marginal level fills partly", () => {
  const text = receiptText(row, {
    numerator: 6n * share,
    denominator: 10n * share,
    refund: 24_800_000n,
    win: 60_000_000n,
    void: 30_000_000n,
  });
  expect(text).toContain("6 filled. Deposited 6.2, refunded 2.48, paid 3.72");
  expect(text).toContain("6 shares were available for 10 requested");
});
it("shows a full refund when there was no match", () => {
  expect(
    receiptText(row, {
      numerator: 0n,
      denominator: 1n,
      refund: 62_000_000n,
      win: 0n,
      void: 0n,
    }),
  ).toContain("0 filled. Deposited 6.2, refunded 6.2, paid 0");
});
it("uses the actual refund even when the share fraction repeats", () => {
  const text = receiptText(
    { ...row, quantity: "100000", limit: "38" },
    {
      numerator: 64n,
      denominator: 65n,
      refund: 58461n,
      win: 9846154n,
      void: 4923077n,
    },
  );
  expect(text).toContain("≈0.9846153");
  expect(text).toContain("refunded 0.0058461, paid 0.3741539");
});
