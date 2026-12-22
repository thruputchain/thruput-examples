import {
  addressFromBase58,
  formatUnits,
  toBase58,
  type TransactionReceipt,
} from "@thruputchain/client";
import type { BatchMarket } from "./contracts/generated/market";
import { events, nameOf, tokens } from "./contracts/market";
import { readRecord, writeRecord } from "./transactions/saved-record";

export type Order = NonNullable<BatchMarket.v0_1.OrderResult>;
export interface SavedOrder {
  id: string;
  batch: string;
  side: string;
  limit: string;
  quantity: string;
  result?: string;
}
export function list<T>(key: string): T[] {
  const value = readRecord(key);
  return Array.isArray(value) ? value : [];
}
export function remember(key: string, address: string) {
  const saved = list<string>(key);
  if (!saved.includes(address)) writeRecord(key, [address, ...saved]);
}
function orderRow(id: string, order: Order): SavedOrder {
  return {
    id,
    batch: String(order.batch),
    side: nameOf(order.side),
    limit: String(order.limit),
    quantity: String(order.quantity),
  };
}
export function saveOrder(key: string, id: string, order: Order) {
  const saved = list<SavedOrder>(key);
  if (saved.some((row) => row.id === id)) return;
  writeRecord(key, [orderRow(id, order), ...saved]);
}

export function profitText(net: bigint, invested: bigint) {
  if (invested === 0n) return "Fully refunded";
  if (net === 0n) return "Break even";
  const sign = net > 0n ? "+" : "−";
  const amount = net > 0n ? net : -net;
  const hundredths = (amount * 10_000n + invested / 2n) / invested;
  const percent = hundredths
    ? `${sign}${formatUnits(hundredths, 2)}%`
    : "<0.01%";
  return `${sign}${tokens(amount)} (${percent})`;
}

export function receiptText(row: SavedOrder, s: BatchMarket.v0_1.SettleResult) {
  const amount = BigInt(row.quantity);
  const deposit = amount * BigInt(row.limit);
  const scaled = amount * s.numerator;
  const filled =
    (scaled % s.denominator ? "≈" : "") +
    tokens((100n * scaled) / s.denominator);
  const why =
    s.numerator > 0n && s.numerator < s.denominator
      ? ` At your limit, ${tokens(100n * s.numerator)} shares were available for ${tokens(100n * s.denominator)} requested.`
      : "";
  return `${filled} filled. Deposited ${tokens(deposit)}, refunded ${tokens(s.refund)}, paid ${tokens(deposit - s.refund)} native tokens.${why}`;
}
export function recordReceipt(
  key: string,
  market: string,
  account: string,
  receipt: Pick<TransactionReceipt, "events">,
  outcome?: BatchMarket.v0_1.OutcomeResult,
) {
  const address = addressFromBase58(market);
  const redemptions = events.Redeemed.allFromReceipt(receipt, {
    address,
  }).filter((event) => toBase58(event.topics.owner) === account);
  const redemption = redemptions.at(-1);
  if (redemption) {
    writeRecord(`${key}:lastPayout`, tokens(redemption.fields.payout));
  }
  const orders = events.Submitted.allFromReceipt(receipt, { address }).filter(
    (event) => toBase58(event.fields.order.owner) === account,
  );
  const saved = list<SavedOrder>(key);
  const rows = new Map(saved.map((row) => [row.id, row]));
  const added: SavedOrder[] = [];
  for (const { topics, fields } of orders) {
    const id = toBase58(topics.id);
    if (rows.has(id)) continue;
    const row = orderRow(id, fields.order);
    rows.set(id, row);
    added.push(row);
  }
  let refunded = 0n;
  let earned = 0n;
  let finished = 0;
  for (const { topics, fields } of events.Settled.allFromReceipt(receipt, {
    address,
  })) {
    const row = rows.get(toBase58(topics.id));
    if (!row) continue;
    row.result = receiptText(row, fields.settlement);
    refunded += fields.settlement.refund;
    if (outcome === 3n) earned += fields.settlement.void;
    else if (outcome && row.side === nameOf(outcome))
      earned += fields.settlement.win;
    finished++;
  }
  for (const { topics, fields } of events.Cancelled.allFromReceipt(receipt, {
    address,
  })) {
    const row = rows.get(toBase58(topics.id));
    if (!row) continue;
    row.result = `Cancelled. Refunded ${tokens(fields.refund)} native tokens.`;
    refunded += fields.refund;
    finished++;
  }
  if (added.length || finished)
    writeRecord(key, [...added.reverse(), ...saved]);
  // Each order can be settled or cancelled exactly once.
  if (!finished || finished !== rows.size || orders.length !== rows.size)
    return;
  return {
    count: orders.length,
    deposited: orders.reduce(
      (sum, { fields: { order } }) => sum + order.quantity * order.limit,
      0n,
    ),
    refunded,
    earned,
    paid: redemptions.reduce((sum, event) => sum + event.fields.payout, 0n),
  };
}
