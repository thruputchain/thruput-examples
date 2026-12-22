import { expect, it } from "vitest";
import { quote } from "./auction";

it("distinguishes starting prices, an opposing bid and a gap", () => {
  const yes = { side: 1n, limit: 62n, quantity: 10n } as const;
  expect(quote([])).toMatchObject({ total: 0n, yes: 50, no: 50 });
  expect(quote([yes])).toMatchObject({
    yes: 62,
    no: 38,
  });
  expect(quote([yes, { side: 2n, limit: 30n, quantity: 8n }])).toMatchObject({
    yes: 70,
    no: 38,
  });
});

it("uses the marginal bid for a partial fill and rounds the midpoint up for a tie", () => {
  const yes = { side: 1n, limit: 62n, quantity: 10n } as const;
  const no = { side: 2n, limit: 43n, quantity: 6n } as const;
  expect(quote([yes, no])).toEqual({
    yes: 62,
    no: 38,
    total: 878n,
    yesFunds: 620n,
    yesPercent: 71,
  });
  expect(quote([yes, { ...no, quantity: 10n }])).toMatchObject({
    yes: 60,
    no: 40,
  });
  expect(quote([yes, { ...no, quantity: 12n }])).toMatchObject({
    yes: 57,
    no: 43,
  });
});
