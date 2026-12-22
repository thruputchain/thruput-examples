import { formatUnits, type CoreThruputClient } from "@thruputchain/client";
import { ERC20 } from "@thruputchain/client/contracts";
import {
  NATIVE_TOKEN_ADDRESS as native,
  gasAmount,
  type ContractAddress,
} from "@thruputchain/protocol";
import { BatchMarket, prediction_market_batch } from "./generated/market";
export const events = prediction_market_batch.v0_1.market;

export const market = BatchMarket.v0_1;
export const share = 100_000n;
export const tokens = (atoms: bigint) => formatUnits(atoms, 7);
export const sharePrice = (tick: bigint | number) =>
  `0.${String(tick).padStart(2, "0")}`;
export const gasLimit = gasAmount(1_000_000n);
export const clearGas = gasAmount(9_000_000n);
export const deploymentGas = gasAmount(10_000_000n);
export const outcomes = [1n, 2n, 3n] as const;
export const nameOf = (side: 1n | 2n | 3n) =>
  side === 1n ? "Yes" : side === 2n ? "No" : "Void";

// Redeeming without a claim aborts the whole transaction, including refunds.
export function hasFill(
  clearing: BatchMarket.v0_1.ClearResult,
  side: string,
  limit: bigint,
) {
  if (clearing.yes_price === null) return false;
  const price = side === "Yes" ? clearing.yes_price : 100n - clearing.yes_price;
  const boundary = clearing.boundary;
  return (
    limit > price ||
    (limit === price &&
      (!boundary || nameOf(boundary.side) !== side || boundary.available > 0n))
  );
}

export async function funding(client: CoreThruputClient, bytes: number) {
  const { execution } = await client.getChainConfig();
  if (!execution) throw new Error("Storage prices are unavailable.");
  const c = execution.storageCosts;
  const deployment =
    c.balanceCost +
    c.baseContractDeploymentCost +
    BigInt(bytes) * c.contractDeploymentCostPerByte;
  // Budget for config, history and claims in a small market.
  return deployment + 10_000_000n;
}

export function bid(
  address: ContractAddress,
  args: BatchMarket.v0_1.SubmitArgs,
) {
  return [
    ERC20.v0_1.adjustAllowance.call({
      address: native,
      gasLimit,
      args: { spender: address, difference: args.quantity * args.limit },
    }),
    market.submit.call({ address, gasLimit, args }),
  ] as const;
}
