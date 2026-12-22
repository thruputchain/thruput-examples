import {
  addressFromBase58,
  bytesEqual,
  fixedFromBase58,
  fixedBytes,
  hashContract,
  rv32Contract,
  toBase58,
  type CoreThruputClient,
} from "@thruputchain/client";
import { ERC20, thruput_erc20_if } from "@thruputchain/client/contracts";
import {
  NATIVE_TOKEN_ADDRESS as native,
  type ContractAddress,
} from "@thruputchain/protocol";
import data from "./generated/market.b64?raw";
import { funding, market, outcomes } from "./market";
import type { SavedOrder } from "../records";

export const orderId = (id: string) => fixedBytes(fixedFromBase58(id, 32), 32);
export const artifact = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
const hash = hashContract(rv32Contract(artifact));
const viewsPerRequest = 16;
// Each deployment transfers the storage reserve from the creator to the market.
// The amount narrows the search. Only the code hash identifies a market.
export async function recentMarkets(
  client: CoreThruputClient,
  cursor: string | null,
) {
  const transfer = thruput_erc20_if.v0_1.events.TransferEvent;
  const [reserve, page] = await Promise.all([
    funding(client, artifact.length),
    client.getEvents({
      filters: [transfer.filter({ addresses: [native] })],
      ...(cursor
        ? { cursor }
        : ({
            start: { order: "descending", anchor: { kind: "atEnd" } },
          } as const)),
      limit: 100,
    }),
  ]);
  const candidates = new Set<string>();
  for (const { event } of page.events) {
    const payment = transfer.decode(event);
    if (payment?.fields.amount === reserve)
      candidates.add(toBase58(payment.topics.to));
  }
  const verified = await Promise.all(
    [...candidates].map(async (id) => {
      const { deployment } = await client.getContractDeployment({
        address: addressFromBase58(id),
      });
      return deployment && bytesEqual(deployment.hash, hash) ? id : null;
    }),
  );
  return {
    ids: verified.filter((id) => id !== null),
    nextCursor: page.nextCursor,
  };
}
export async function readMarket(client: CoreThruputClient, id: string) {
  const address = addressFromBase58(id);
  const { deployment } = await client.getContractDeployment({ address });
  if (!deployment || !bytesEqual(deployment.hash, hash))
    throw new Error(
      "No compatible market at this address. Check the network and link.",
    );
  const view = { address, caller: native };
  const {
    results: [config, start],
  } = await client.readViews({
    calls: [market.config.viewRequest(view), market.start.viewRequest(view)],
  });
  if (config.kind !== "return" || start.kind !== "return")
    throw new Error("Could not read market configuration.");
  if (!bytesEqual(config.value.collateral, native))
    throw new Error("This market does not use native tokens.");
  return { address, config: config.value, start: start.value };
}
export async function readAccount(
  client: CoreThruputClient,
  address: ContractAddress,
  caller: ContractAddress,
  orders: SavedOrder[],
) {
  const base = { address, caller };
  const { results } = await client.readViews({
    calls: [
      ERC20.v0_1.getBalanceOf.viewRequest({
        address: native,
        caller,
        args: { addr: caller },
      }),
      ...outcomes.map((outcome) =>
        market.claim.viewRequest({ ...base, args: { owner: caller, outcome } }),
      ),
    ],
  });
  const [balance, ...claims] = results.map((r) => {
    if (r.kind !== "return") throw new Error("Could not read wallet balances.");
    return r.value;
  });
  const open: string[] = [];
  const pending = orders.filter((order) => !order.result);
  for (let i = 0; i < pending.length; i += viewsPerRequest) {
    const chunk = pending.slice(i, i + viewsPerRequest);
    const { results } = await client.readViews({
      calls: chunk.map(({ id }) =>
        market.order.viewRequest({ ...base, args: { id: orderId(id) } }),
      ),
    });
    for (const [index, order] of results.entries()) {
      if (order.kind !== "return") throw new Error("Could not read orders.");
      if (order.value && bytesEqual(order.value.owner, caller))
        open.push(chunk[index]!.id);
    }
  }
  return { balance, claims, open };
}
export async function readBids(
  client: CoreThruputClient,
  address: ContractAddress,
  batch: bigint,
) {
  const levels = ([1n, 2n] as const).flatMap((side) =>
    Array.from({ length: 99 }, (_, i) => ({
      side,
      limit: BigInt(99 - i),
      batch,
    })),
  );
  const bids = [];
  for (let i = 0; i < levels.length; i += viewsPerRequest) {
    const chunk = levels.slice(i, i + viewsPerRequest);
    const { results } = await client.readViews({
      calls: chunk.map((args) =>
        market.depth.viewRequest({ address, caller: native, args }),
      ),
    });
    for (const [index, result] of results.entries()) {
      if (result.kind !== "return") throw new Error("Could not read bids.");
      if (result.value > 0n)
        bids.push({ ...chunk[index]!, quantity: result.value });
    }
  }
  return bids;
}
