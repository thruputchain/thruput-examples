import { useEffect, useState } from "react";
import {
  Link,
  Navigate,
  Route,
  Routes,
  useMatch,
  useNavigate,
} from "react-router-dom";
import {
  contractViewQueryOptions,
  getClientQueryKey,
  useClient,
  useWallet,
} from "@thruputchain/react";
import { addressFromBase58 } from "@thruputchain/client";
import { NATIVE_TOKEN_ADDRESS } from "@thruputchain/protocol";
import {
  queryOptions,
  useInfiniteQuery,
  useIsMutating,
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { ArrowUpRight, Check } from "lucide-react";
import { FundingSplit, useActivity } from "./activity";
import { ToggleGroup, ToggleGroupItem } from "./components/ui/toggle-group";
import { PageHeader } from "./components/app-shell";
import { Button } from "./components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "./components/ui/card";
import {
  Empty,
  EmptyHeader,
  EmptyTitle,
  EmptyDescription,
} from "./components/ui/empty";
import { useWalletTransaction } from "./transactions/use-wallet-transaction";
import { list, recordReceipt, remember } from "./records";
import {
  readMarket,
  recentMarketCandidates,
  type MarketInfo,
} from "./contracts/read";
import { market, nameOf, tokens } from "./contracts/market";
import type { AppConfig } from "./config";
import { CreateMarket } from "./create";
import { MarketPage } from "./detail";

export function AppRoutes({ config }: { config: AppConfig }) {
  const wallet = useWallet();
  const account = wallet.status === "connected" ? wallet.address : null;
  return (
    <Session
      key={account}
      account={account}
      directory={`markets:${config.networkId}`}
    />
  );
}

type Context = { market: string; create?: true; action?: string };
export type SessionProps = { account: string | null; directory: string };
export type Trading = SessionProps & {
  tx: ReturnType<typeof useWalletTransaction<Context>>;
};

function Session({ account, directory }: SessionProps) {
  const client = useClient();
  const navigate = useNavigate();
  const queries = useQueryClient();
  const pendingKey = `${directory}:${account}:pending`;
  const wallet = useWalletTransaction<Context>(
    pendingKey,
    ({ context, receipt, succeeded }) => {
      if (succeeded) {
        remember(directory, context.market);
        if (context.create) navigate(`/markets/${context.market}`);
        else if (account)
          recordReceipt(
            `${directory}:${context.market}:${account}`,
            context.market,
            account,
            receipt,
          );
      }
      void queries.invalidateQueries({ queryKey: getClientQueryKey(client) });
    },
  );
  // Keep the account locked across navigation and account switches, even before signing.
  const mutationKey = [pendingKey];
  const running = useIsMutating({ mutationKey }) > 0;
  const { mutateAsync } = useMutation({
    mutationKey,
    mutationFn: (work: () => Promise<void>) => work(),
    networkMode: "always",
    gcTime: 0,
  });
  async function submit(work: () => Promise<void>) {
    if (wallet.blocked || queries.isMutating({ mutationKey })) return;
    await mutateAsync(work);
  }
  const tx: Trading["tx"] = {
    ...wallet,
    blocked: wallet.blocked || running,
    send: (...args) => submit(() => wallet.send(...args)),
  };
  return (
    <>
      {tx.completed && !tx.completed.succeeded && !tx.pending && (
        <p role="status" className="text-sm">
          {tx.completed.label} failed. Check the market and your balance before
          trying again.
        </p>
      )}
      {tx.message && (
        <p role="alert" className="break-all text-destructive">
          {tx.message}
        </p>
      )}
      {tx.pending ? (
        <PendingStatus tx={tx} />
      ) : tx.busy ? (
        <p role="status">Confirm in your wallet…</p>
      ) : null}
      <Routes>
        <Route
          path="/markets"
          element={<Markets directory={directory} account={account} />}
        />
        <Route
          path="/markets/new"
          element={
            account ? (
              <CreateMarket
                account={account}
                pendingKey={pendingKey}
                deploy={submit}
                pending={
                  tx.pending
                    ? !!tx.pending.context?.create && !tx.unknownOutcome
                    : running && !wallet.busy
                }
                blocked={tx.blocked}
              />
            ) : (
              <Navigate to="/markets" replace />
            )
          }
        />
        <Route
          path="/markets/:address"
          element={
            <MarketPage account={account} directory={directory} tx={tx} />
          }
        />
        <Route path="*" element={<Navigate to="/markets" replace />} />
      </Routes>
    </>
  );
}
function PendingStatus({ tx }: Pick<Trading, "tx">) {
  const client = useClient();
  const creating = useMatch("/markets/new") && tx.pending?.context?.create;
  const market = useMatch("/markets/:address")?.params.address;
  const acting =
    tx.pending?.context?.action && tx.pending.context.market === market;
  const { hash, expiresAt, label } = tx.pending!;
  const tip = useQuery({
    queryKey: [...getClientQueryKey(client), "pending-height", hash],
    queryFn: async () => (await client.getChainTip()).blockHeight,
    refetchInterval: 3000,
  });
  const expired = tip.data !== undefined && tip.data > BigInt(expiresAt);
  useEffect(() => {
    // Only the saved-outcome check can prove that an expired write did not commit.
    if (expired && !tx.unknownOutcome) void tx.checkAgain();
  }, [expired, hash, tip.dataUpdatedAt]);
  if (
    (creating || acting) &&
    !expired &&
    !tx.waitTimedOut &&
    !tx.unknownOutcome &&
    !tip.error &&
    !tx.message
  )
    return null;
  return (
    <div role="status" className="flex flex-wrap items-center gap-2 break-all">
      <details>
        <summary className="cursor-pointer">
          {label} · {expired ? "Checking result…" : "Waiting for confirmation…"}
        </summary>
        {hash} · Expires after block {expiresAt}
        {tip.data !== undefined && ` (current block ${tip.data})`}
      </details>
      <Button variant="outline" onClick={tx.checkAgain}>
        Check again
      </Button>
      {tx.unknownOutcome && (
        <Button variant="outline" onClick={tx.forgetUnknown}>
          Forget after verification
        </Button>
      )}
    </div>
  );
}
function Markets({ directory, account }: SessionProps) {
  const client = useClient();
  const [filter, setFilter] = useState("All");
  const recent = useInfiniteQuery({
    queryKey: [...getClientQueryKey(client), "recent-markets"],
    initialPageParam: null as string | null,
    queryFn: ({ pageParam }) => recentMarketCandidates(client, pageParam),
    getNextPageParam: (page) => page.nextCursor,
    refetchInterval: (query) =>
      query.state.data?.pages.length === 1 ? 15000 : false,
  });
  const ids = [
    ...new Set([
      ...(recent.data?.pages.flatMap((page) => page.ids) ?? []),
      ...list<string>(directory),
    ]),
  ];
  const markets = useQueries({
    queries: ids.map((id) => ({
      queryKey: [...getClientQueryKey(client), "market", id],
      queryFn: () => readMarket(client, id),
      staleTime: Infinity,
      retry: false,
    })),
  });
  const statuses = useQueries({
    queries: ids.map((id, i) =>
      queryOptions({
        ...contractViewQueryOptions({
          client,
          method: market.outcome,
          address: addressFromBase58(id),
          caller: NATIVE_TOKEN_ADDRESS,
          enabled: !!markets[i]?.data,
        }),
        refetchInterval: (q) => (q.state.data?.value ? false : 10000),
      }),
    ),
  });
  const cards = ids
    .map((id, i) => {
      const info = markets[i]!.data;
      if (info === null) return null;
      const status = statuses[i]!.data;
      if (!info || !status)
        return (
          <Link
            key={id}
            to={`/markets/${id}`}
            className="text-sm text-muted-foreground"
          >
            {markets[i]!.error || statuses[i]!.error
              ? "Market unavailable"
              : "Loading market…"}
          </Link>
        );
      const closed = status.stateBlockHeight >= info.config.close;
      if (
        (filter === "Open" && closed) ||
        (filter === "Resolved" && !status.value)
      )
        return null;
      return (
        <MarketLink
          key={id}
          id={id}
          info={info}
          height={status.stateBlockHeight}
          outcome={status.value}
        />
      );
    })
    .filter(Boolean);
  return (
    <>
      <PageHeader title="Prediction markets" />
      <ToggleGroup
        type="single"
        aria-label="Filter markets"
        value={filter}
        onValueChange={(v) => v && setFilter(v)}
      >
        {["All", "Open", "Resolved"].map((label) => (
          <ToggleGroupItem key={label} value={label}>
            {label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      {recent.error && (
        <p role="alert">Could not load recent markets. Try refreshing.</p>
      )}
      {cards.length ? (
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">{cards}</div>
      ) : recent.isPending ? (
        <p>Loading markets…</p>
      ) : (
        !recent.error && (
          <Empty>
            <EmptyHeader>
              <EmptyTitle>
                {filter === "All"
                  ? "No recent markets"
                  : `No ${filter.toLowerCase()} markets`}
              </EmptyTitle>
              <EmptyDescription>
                {recent.hasNextPage
                  ? "Check older markets or open a shared link."
                  : filter !== "All"
                    ? "Choose All to see other markets."
                    : account
                      ? "Create the first market."
                      : "Connect your wallet to create a market."}
              </EmptyDescription>
            </EmptyHeader>
          </Empty>
        )
      )}
      {recent.hasNextPage && (
        <Button
          className="self-center"
          variant="outline"
          disabled={recent.isFetching}
          onClick={() => void recent.fetchNextPage()}
        >
          {recent.isFetchingNextPage ? "Loading…" : "Check older markets"}
        </Button>
      )}
    </>
  );
}
function MarketLink({
  id,
  info,
  height,
  outcome,
}: {
  id: string;
  info: MarketInfo;
  height: bigint;
  outcome: 1n | 2n | 3n | null;
}) {
  const { address, config, start } = info;
  const closed = height >= config.close;
  const batch =
    ((closed ? config.close - 1n : height) - start) / config.window_len;
  const activity = useActivity(
    address,
    start,
    batch,
    closed ? config.close : undefined,
  );
  const prices = activity.data?.prices;
  const url = `/markets/${id}`;
  return (
    <Card className="relative justify-between transition-colors hover:border-muted-foreground">
      <CardHeader>
        <CardTitle className="flex items-start justify-between gap-3">
          <Link to={url} className="wrap-anywhere after:absolute after:inset-0">
            <span className="line-clamp-3">{config.question}</span>
          </Link>
          <ArrowUpRight
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden
          />
        </CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        {activity.data ? (
          <FundingSplit data={activity.data} closed={closed} />
        ) : (
          <p className="text-xs text-muted-foreground">
            {activity.error ? "Funding unavailable" : "Loading funding…"}
          </p>
        )}
        {closed ? (
          <p
            className={`flex min-h-9 items-center gap-1.5 ${
              outcome === 1n
                ? "text-success"
                : outcome === 2n
                  ? "text-destructive"
                  : "text-muted-foreground"
            }`}
          >
            {(outcome === 1n || outcome === 2n) && (
              <Check className="size-4" aria-hidden />
            )}
            {outcome ? `Resolved · ${nameOf(outcome)}` : "Awaiting result"}
          </p>
        ) : (
          <div className="relative grid grid-cols-2 gap-2">
            {(["Yes", "No"] as const).map((side) => (
              <Button
                key={side}
                variant="ghost"
                className="outcome"
                data-side={side}
                asChild
              >
                <Link to={`${url}?side=${side}`}>{side}</Link>
              </Button>
            ))}
          </div>
        )}
        <div className="flex flex-wrap justify-between gap-1 text-xs text-muted-foreground">
          <span>
            {prices &&
              `${tokens(prices.total)} tokens ${closed ? "at close" : "committed"}`}
          </span>
          {!closed && <span>{config.close - height} blocks left</span>}
        </div>
      </CardContent>
    </Card>
  );
}
