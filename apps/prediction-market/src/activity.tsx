import { skipToken, useQuery } from "@tanstack/react-query";
import { toBase58 } from "@thruputchain/client";
import type { ContractAddress } from "@thruputchain/protocol";
import { getClientQueryKey, useClient } from "@thruputchain/react";
import { readActivity, type Point } from "./auction";
import { tokens } from "./contracts/market";

export function useActivity(
  address: ContractAddress,
  start: bigint,
  batch: bigint | undefined,
  closedAt: bigint | undefined,
) {
  const client = useClient();
  return useQuery({
    queryKey: [
      ...getClientQueryKey(client),
      "activity",
      toBase58(address),
      String(start),
      String(batch),
      closedAt?.toString(),
    ],
    queryFn:
      batch === undefined
        ? skipToken
        : () => readActivity(client, address, start, batch, closedAt),
    refetchInterval: closedAt === undefined ? 10000 : false,
    staleTime: 3000,
  });
}

type ActivityData = Awaited<ReturnType<typeof readActivity>>;

export function FundingSplit({
  data,
  closed,
}: {
  data: ActivityData;
  closed: boolean;
}) {
  const { yesPercent } = data.prices;
  const funded = data.prices.total > 0n;
  return (
    <div className="flex flex-col gap-2 text-xs tabular-nums">
      <div className="flex items-center justify-between gap-1">
        {funded && <span>Yes {yesPercent}%</span>}
        <span className="text-muted-foreground">
          {funded
            ? closed
              ? "Funding at close"
              : "Funding distribution"
            : closed
              ? "No funds committed"
              : "No funds committed yet"}
        </span>
        {funded && <span>No {100 - yesPercent}%</span>}
      </div>
      <div
        aria-hidden
        className="flex h-1.5 overflow-hidden rounded-full bg-muted"
      >
        {funded && (
          <>
            <div className="bg-success" style={{ width: `${yesPercent}%` }} />
            <div className="flex-1 bg-destructive" />
          </>
        )}
      </div>
    </div>
  );
}

export function Activity({
  data,
  height,
  closed,
}: {
  data: ActivityData;
  height: bigint;
  closed: boolean;
}) {
  const { points, prices } = data;
  const { yesFunds: yes, yesPercent } = prices;
  return (
    <section className="flex flex-col gap-4">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 className="font-semibold">Market activity</h2>
        <span className="text-sm text-muted-foreground">
          {tokens(prices.total)} native tokens{" "}
          {closed ? "at close" : "committed"}
        </span>
      </div>
      <div className="flex flex-wrap gap-x-5 gap-y-2 text-sm tabular-nums">
        <span className="inline-flex items-center gap-2">
          <span className="size-2 rounded-full bg-success" />
          Yes · {tokens(yes)}
          {prices.total > 0n && ` (${yesPercent}%)`}
        </span>
        <span className="inline-flex items-center gap-2">
          <span className="size-2 rounded-full bg-destructive" />
          No · {tokens(prices.total - yes)}
          {prices.total > 0n && ` (${100 - yesPercent}%)`}
        </span>
      </div>
      {!points ? (
        <p className="text-sm text-muted-foreground">
          Order history unavailable.
        </p>
      ) : points.length === 1 ? (
        <div className="flex min-h-40 items-center justify-center rounded-md border border-dashed p-5 text-center text-sm text-muted-foreground">
          {closed
            ? "No orders were placed."
            : "No orders yet. The chart starts with the first order."}
        </div>
      ) : (
        <Chart points={points} height={height} />
      )}
    </section>
  );
}

function Chart({ points, height }: { points: Point[]; height: bigint }) {
  const start = points[0]!.height;
  const span = Math.max(
    1,
    Number(height - start),
    Number(points[points.length - 1]!.height - start),
  );
  const peak = points.reduce(
    (n, p) => [p.yes, p.no].reduce((a, b) => (a > b ? a : b), n),
    1n,
  );
  const max = Number(peak);
  const line = (side: "yes" | "no") =>
    "M0 148 " +
    points
      .slice(1)
      .map(
        (p) =>
          `H${(600 * Number(p.height - start)) / span} V${148 - (142 * Number(p[side])) / max}`,
      )
      .join(" ") +
    " H600";
  return (
    <figure>
      <div className="flex gap-2">
        <svg
          role="img"
          aria-label="Native tokens committed to Yes and No by block"
          viewBox="0 0 600 154"
          preserveAspectRatio="none"
          className="h-44 min-w-0 flex-1 sm:h-56"
        >
          {[6, 77, 148].map((y) => (
            <path
              key={y}
              d={`M0 ${y}H600`}
              stroke="currentColor"
              strokeDasharray="3 5"
              className="text-border"
            />
          ))}
          <path
            d={line("yes")}
            className="stroke-success"
            fill="none"
            strokeWidth="3"
            vectorEffect="non-scaling-stroke"
          />
          <path
            d={line("no")}
            className="stroke-destructive"
            fill="none"
            strokeWidth="3"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
        <div className="flex max-w-24 flex-col justify-between wrap-anywhere text-right text-xs text-muted-foreground tabular-nums">
          <span>{tokens(peak)}</span>
          <span>{tokens(peak / 2n)}</span>
          <span>0</span>
        </div>
      </div>
      <figcaption className="flex justify-between text-xs text-muted-foreground">
        <span>Block {start}</span>
        <span>Block {height}</span>
      </figcaption>
    </figure>
  );
}
