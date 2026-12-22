import { toBase58, type CoreThruputClient } from "@thruputchain/client";
import type { ContractAddress } from "@thruputchain/protocol";
import { events } from "./contracts/market";
import { readBids } from "./contracts/read";

export type Level = { side: 1n | 2n; limit: bigint; quantity: bigint };

// Mirror engine::clear: maximize pairs, then take the midpoint of the
// prices that fill every better bid. Only the contract fixes the price.
export function quote(levels: Level[]) {
  const yes = Array<bigint>(101).fill(0n);
  const no = Array<bigint>(101).fill(0n);
  let total = 0n;
  let yesFunds = 0n;
  let bestYes = 0,
    bestNo = 0;
  for (const { side, limit, quantity } of levels) {
    const book = side === 1n ? yes : no;
    book[Number(limit)] = book[Number(limit)]! + quantity;
    const deposit = limit * quantity;
    total += deposit;
    if (side === 1n) {
      yesFunds += deposit;
      bestYes = Math.max(bestYes, Number(limit));
    } else bestNo = Math.max(bestNo, Number(limit));
  }
  const yesPercent = total ? Number((yesFunds * 100n + total / 2n) / total) : 0;
  const funding = { total, yesFunds, yesPercent };
  if (bestYes + bestNo < 100) {
    return {
      ...funding,
      yes: bestNo > 0 ? 100 - bestNo : bestYes > 0 ? bestYes : 50,
      no: bestYes > 0 ? 100 - bestYes : bestNo > 0 ? bestNo : 50,
    };
  }
  for (let i = 99; i > 0; i--) {
    yes[i] = yes[i]! + yes[i + 1]!;
    no[i] = no[i]! + no[i + 1]!;
  }
  let pairs = 0n;
  for (let i = 1; i < 100; i++) {
    const matched = yes[i]! < no[100 - i]! ? yes[i]! : no[100 - i]!;
    if (matched > pairs) pairs = matched;
  }
  const feasible = [];
  for (let i = 1; i < 100; i++) {
    if (
      yes[i + 1]! <= pairs &&
      pairs <= yes[i]! &&
      no[101 - i]! <= pairs &&
      pairs <= no[100 - i]!
    )
      feasible.push(i);
  }
  const price = Math.ceil((feasible[0]! + feasible[feasible.length - 1]!) / 2);
  return { ...funding, yes: price, no: 100 - price };
}

export type Point = { height: bigint; yes: bigint; no: bigint };

export async function readActivity(
  client: CoreThruputClient,
  address: ContractAddress,
  start: bigint,
  batch: bigint,
  closedAt: bigint | undefined,
) {
  const filters = [
    events.Submitted.filter({ addresses: [address] }),
    events.Cancelled.filter({ addresses: [address] }),
  ];
  const page = await client.getEvents({
    filters,
    start: { order: "descending", anchor: { kind: "atEnd" } },
    limit: 100,
  });
  // Missing submissions would give a false total. Use current contract depth instead.
  if (
    page.nextCursor ||
    page.oldestIndexedBlockHeight > start ||
    (closedAt !== undefined && page.latestIndexedBlockHeight < closedAt)
  ) {
    const levels = await readBids(client, address, batch, closedAt);
    return { levels, points: null, prices: quote(levels) };
  }
  const orders = new Map<string, Level>();
  const points: Point[] = [{ height: start, yes: 0n, no: 0n }];
  for (const { event, blockHeight } of page.events.reverse()) {
    const submitted = events.Submitted.decode(event);
    const cancelled = events.Cancelled.decode(event);
    const last = points[points.length - 1]!;
    const next = { ...last, height: blockHeight };
    if (submitted && submitted.fields.order.batch === batch) {
      const order = submitted.fields.order;
      orders.set(toBase58(submitted.topics.id), order);
      next[order.side === 1n ? "yes" : "no"] += order.limit * order.quantity;
    } else if (cancelled) {
      const id = toBase58(cancelled.topics.id);
      const order = orders.get(id);
      if (!order) continue;
      orders.delete(id);
      next[order.side === 1n ? "yes" : "no"] -= cancelled.fields.refund;
    } else continue;
    points.push(next);
  }
  const grouped = new Map<string, Level>();
  for (const { side, limit, quantity } of orders.values()) {
    const key = `${side}:${limit}`;
    grouped.set(key, {
      side,
      limit,
      quantity: quantity + (grouped.get(key)?.quantity ?? 0n),
    });
  }
  const levels = [...grouped.values()].sort((a, b) =>
    Number(b.limit - a.limit),
  );
  return { levels, points, prices: quote(levels) };
}
