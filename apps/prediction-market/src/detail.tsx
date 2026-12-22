import { useEffect, useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  contractViewQueryOptions,
  getClientQueryKey,
  useClient,
  useWallet,
  useWalletClient,
} from "@thruputchain/react";
import { NATIVE_TOKEN_ADDRESS } from "@thruputchain/protocol";
import { skipToken, useQuery } from "@tanstack/react-query";
import {
  addressFromBase58,
  formatUnits,
  hashFromBase58,
  toBase58,
  type ContractCall,
} from "@thruputchain/client";
import { toast } from "sonner";
import { Copy } from "lucide-react";
import { PageHeader } from "./components/app-shell";
import { BlockchainIdentifier } from "./components/blockchain-identifier";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { Card, CardContent, CardHeader, CardTitle } from "./components/ui/card";
import {
  clearGas,
  events,
  gasLimit,
  hasFill,
  market,
  nameOf,
  outcomes,
  sharePrice,
  tokens,
} from "./contracts/market";
import {
  orderId,
  readAccount,
  readMarket,
  type MarketInfo,
} from "./contracts/read";
import {
  profitText,
  recordReceipt,
  remember,
  saveOrder,
  type SavedOrder,
} from "./records";
import { useRecord } from "./transactions/saved-record";
import type { Trading } from "./routes";
import { Bids, Progress, Ticket, type CheckCalls, type Send } from "./ticket";
import { transactionGas } from "./transactions/use-wallet-transaction";
import { Activity, useActivity } from "./activity";

export function MarketPage(props: Trading) {
  const id = useParams().address!;
  const client = useClient();
  const { data, error } = useQuery({
    queryKey: [...getClientQueryKey(client), "market", id],
    queryFn: () => readMarket(client, id),
    staleTime: Infinity,
    retry: false,
  });
  useEffect(() => {
    if (data) remember(props.directory, id);
  }, [data, props.directory, id]);
  if (!data)
    return (
      <PageHeader
        title={
          data === null
            ? "No compatible market at this address. Check the network and link."
            : (error?.message ?? "Loading market…")
        }
        actions={<Link to="/markets">Back to markets</Link>}
      />
    );
  return <Detail key={id} {...props} {...data} />;
}

function useClearing({
  address,
  batch,
  enabled,
}: {
  address: MarketInfo["address"];
  batch: bigint;
  enabled: boolean;
}) {
  const client = useClient();
  return useQuery({
    ...contractViewQueryOptions({
      client,
      method: market.clearing,
      address,
      caller: NATIVE_TOKEN_ADDRESS,
      args: { batch },
      enabled,
    }),
    refetchInterval: (q) => (q.state.data?.value ? false : 4000),
    select: (view) => view.value,
  });
}

function Detail({
  address,
  start,
  config,
  account,
  tx,
  directory,
}: Trading & MarketInfo) {
  const client = useClient();
  const id = toBase58(address);
  const key = `${directory}:${id}:${account}`;
  const prefix = getClientQueryKey(client);
  const signingWallet = useWalletClient();
  const { provider } = useWallet();
  const capabilities = useQuery({
    queryKey: [...prefix, "capabilities", provider?.info.id, account],
    queryFn: signingWallet ? () => signingWallet.getCapabilities() : skipToken,
    // Receipt invalidation can run before the wallet is idle again.
    staleTime: "static",
    gcTime: 0,
    retry: false,
  });
  const rows =
    useRecord<SavedOrder[]>(key, (value) =>
      Array.isArray(value) ? value : null,
    ) ?? [];
  const caller = account ? addressFromBase58(account) : NATIVE_TOKEN_ADDRESS;
  const base = { client, address, caller };
  const state = useQuery({
    queryKey: [...prefix, "trading", id, account],
    refetchInterval: (q) => (q.state.data?.outcome ? false : 3000),
    queryFn: async () => {
      const {
        results: [current, result],
        stateBlockHeight,
      } = await client.readViews({
        calls: [
          market.currentBatch.viewRequest(base),
          market.outcome.viewRequest(base),
        ],
      });
      if (current.kind !== "return" || result.kind !== "return")
        throw new Error("Could not read market status.");
      return {
        batch: current.value,
        outcome: result.value,
        height: stateBlockHeight,
      };
    },
  });
  const wallet = useQuery({
    queryKey: [...prefix, "account", key, rows],
    enabled: !!account,
    refetchInterval: 5000,
    queryFn: () => readAccount(client, address, caller, rows),
  });
  const outcome = state.data?.outcome;
  const claims = wallet.data?.claims;
  const payout = outcome && claims?.[Number(outcome) - 1];
  const confirmed =
    tx.completed?.context.market === id
      ? tx.completed.receipt.blockHeight
      : undefined;
  const snapshot = outcome ? state.data?.height : undefined;
  const through =
    confirmed !== undefined && (snapshot === undefined || confirmed > snapshot)
      ? confirmed
      : snapshot;
  const noClaim = payout === 0n;
  const history = useQuery({
    queryKey: [
      ...prefix,
      "market-history",
      key,
      String(start),
      outcome?.toString(),
      through?.toString(),
      noClaim,
    ],
    enabled: !!account && !!state.data,
    queryFn: async ({ signal }) => {
      const page = await client.getEvents(
        {
          filters: [{ addresses: [address] }],
          start: { order: "descending", anchor: { kind: "atEnd" } },
          limit: 100,
        },
        { signal },
      );
      signal.throwIfAborted();
      if (!account) return null;
      if (through !== undefined && page.latestIndexedBlockHeight < through)
        return { syncing: true };
      const totals = recordReceipt(
        key,
        id,
        account,
        {
          events: page.events.map((entry) => entry.event).reverse(),
        },
        outcome,
      );
      if (page.nextCursor || page.oldestIndexedBlockHeight > start) return null;
      // An empty claim can mean redemption arrived before its event.
      if (noClaim && totals && totals.earned !== totals.paid)
        return { syncing: true };
      return { totals, syncing: false };
    },
    refetchInterval: ({ state: { data } }) => (data?.syncing ? 3000 : false),
  });
  const [input, setInput] = useState("");
  async function importOrder() {
    try {
      let order = input.trim();
      const submitted = await market.order.view({
        ...base,
        args: { id: orderId(order) },
      });
      if (!submitted.value) {
        const receipt = await client.getTransactionReceipt({
          transactionHash: hashFromBase58(order),
        });
        const event =
          receipt && events.Submitted.allFromReceipt(receipt, { address })[0];
        if (!event || toBase58(event.fields.order.owner) !== account)
          throw new Error();
        order = toBase58(event.topics.id);
        saveOrder(key, order, event.fields.order);
      } else {
        if (toBase58(submitted.value.owner) !== account) throw new Error();
        saveOrder(key, order, submitted.value);
      }
      await history.refetch();
      setInput("");
      toast.success("Order imported");
    } catch {
      toast.error(
        "No order found for this account. Check the ID, market and network.",
      );
    }
  }
  const [signing, setSigning] = useState("");
  const action = tx.pending
    ? tx.pending.context?.market === id && !tx.unknownOutcome
      ? tx.pending.context.action
      : undefined
    : tx.busy
      ? signing
      : undefined;
  const send: Send = (label, calls, action) => {
    setSigning(action);
    void tx.send(label, () => ({ calls }), { market: id, action });
  };
  const resolver = toBase58(config.resolver);
  const blocked =
    tx.blocked || !account || state.isError || !wallet.data || wallet.isError;
  const maxCalls = capabilities.data?.atomicBatch?.maxCalls ?? 1;
  const checkCalls: CheckCalls = (calls) => {
    if (calls.length > 1 && capabilities.isPending)
      return "Checking wallet support…";
    if (calls.length > 1 && capabilities.error)
      return "Could not check wallet support. Reconnect your wallet.";
    if (calls.length > maxCalls)
      return `Use a wallet that supports ${calls.length} calls in one transaction.`;
    const required = transactionGas(calls);
    const balance = wallet.data?.balance;
    if (balance !== undefined && balance < required)
      return `This transaction needs ${tokens(required)} free native tokens for scheduling. You have ${tokens(balance)}.`;
  };
  const batches = [...new Set(rows.map((row) => row.batch))];
  const finalBatch = (config.close - start - 1n) / config.window_len;
  const activity = useActivity(
    address,
    start,
    state.data?.batch === null ? finalBatch : state.data?.batch,
    state.data?.batch === null ? config.close : undefined,
  );
  const canResolve =
    account === resolver && state.data?.batch === null && !outcome;
  const finalClearing = useClearing({
    address,
    batch: finalBatch,
    enabled: canResolve,
  });
  function resolutionCalls(
    outcome: 1n | 2n | 3n,
    clearing: typeof finalClearing.data,
  ) {
    const calls: ContractCall[] = [];
    if (!clearing && activity.data?.levels.length)
      calls.push(
        market.clear.call({
          address,
          gasLimit: clearGas,
          args: { batch: finalBatch },
        }),
      );
    calls.push(market.resolve.call({ address, gasLimit, args: { outcome } }));
    return calls;
  }
  function resolve(choice: 1n | 2n | 3n) {
    if (!confirm(`Resolve as ${nameOf(choice)}? This decision is permanent.`))
      return;
    const action = `resolve:${choice}`;
    setSigning(action);
    void tx.send(
      "Resolve market",
      async () => {
        // Another trader can clear the auction during confirmation.
        const { data } = await finalClearing.refetch({ throwOnError: true });
        const calls = resolutionCalls(choice, data);
        const issue = checkCalls(calls);
        if (issue) throw new Error(issue);
        return { calls };
      },
      { market: id, action },
    );
  }
  const lastPayout = useRecord(`${key}:lastPayout`, (value) =>
    typeof value === "string" ? value : null,
  );
  if (!state.data)
    return <PageHeader title={state.error?.message ?? "Reading auction…"} />;
  const { batch, height } = state.data;
  // All outcomes have the same call count and gas budget.
  const resolveIssue =
    canResolve && checkCalls(resolutionCalls(outcomes[0], finalClearing.data));
  const redemption = [market.redeem.call({ address, gasLimit })];
  const redeemIssue = checkCalls(redemption);
  const end =
    batch === null ? config.close : start + (batch + 1n) * config.window_len;
  const cutoff = end < config.close ? end : config.close;
  const showRecovery = history.isError || history.data === null;
  const totals = history.data?.totals;
  const receipt =
    outcome &&
    !showRecovery &&
    totals &&
    totals.count === rows.length &&
    noClaim &&
    !wallet.isError ? (
      <Receipt {...totals} />
    ) : null;
  return (
    <>
      <PageHeader
        title={
          <span className="whitespace-pre-wrap break-words">
            {config.question}
          </span>
        }
        description={
          <span className="inline-flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
            <span>
              {outcome
                ? `Resolved · ${nameOf(outcome)}`
                : batch === null
                  ? `Trading closed · Resolve within ${config.deadline - height} blocks`
                  : `${finalBatch === 0n ? "Trading closes" : "Auction ends"} in ${cutoff - height} blocks`}
            </span>
            {!outcome &&
              (resolver === account ? (
                "You decide the outcome"
              ) : (
                <span>
                  Resolver:{" "}
                  <BlockchainIdentifier
                    label="Resolver"
                    kind="address"
                    value={resolver}
                  />
                </span>
              ))}
          </span>
        }
        actions={
          <Button
            variant="outline"
            onClick={() =>
              navigator.clipboard.writeText(location.href).then(
                () => toast.success("Market link copied"),
                () => toast.error("Copy the link from your address bar."),
              )
            }
          >
            Copy link
          </Button>
        }
      />
      {(state.error || wallet.error) && (
        <p role="alert">Could not refresh the market. Check the network.</p>
      )}
      <div className="grid items-start gap-8 lg:grid-cols-[minmax(0,1fr)_23rem]">
        <aside className="flex min-w-0 flex-col gap-5 lg:sticky lg:top-6 lg:col-start-2 lg:row-start-1">
          {batch !== null ? (
            activity.data && (
              <Ticket
                key={String(batch)}
                prices={activity.data.prices}
                connected={!!account}
                address={address}
                batch={batch}
                send={send}
                placing={action === "place"}
                balance={wallet.data?.balance}
                checkCalls={checkCalls}
                blocked={blocked}
              />
            )
          ) : !account ? (
            <p>Connect your wallet to see your orders.</p>
          ) : (
            !outcome && (
              <Card>
                <CardHeader>
                  <CardTitle>
                    {account === resolver
                      ? "What was the outcome?"
                      : "Awaiting result"}
                  </CardTitle>
                </CardHeader>
                <CardContent>
                  {account === resolver ? (
                    <div className="flex flex-wrap gap-2">
                      {outcomes.map((choice) => (
                        <Button
                          key={String(choice)}
                          disabled={
                            blocked ||
                            !!resolveIssue ||
                            !activity.data ||
                            finalClearing.isPending ||
                            finalClearing.isError
                          }
                          aria-busy={action === `resolve:${choice}`}
                          variant="outline"
                          onClick={() => resolve(choice)}
                        >
                          {action === `resolve:${choice}` ? (
                            <Progress>Resolving…</Progress>
                          ) : (
                            `Resolve ${nameOf(choice)}`
                          )}
                        </Button>
                      ))}
                      {resolveIssue && <p role="status">{resolveIssue}</p>}
                      {finalClearing.error && (
                        <p role="alert">Could not read clearing.</p>
                      )}
                    </div>
                  ) : (
                    "The resolver can now decide the outcome."
                  )}
                </CardContent>
              </Card>
            )
          )}
          {history.data?.syncing && !payout ? (
            <p role="status">Updating your receipt…</p>
          ) : (
            (receipt ??
            (claims && (claims.some((c) => c > 0n) || !!lastPayout) && (
              <Card>
                <CardHeader>
                  <CardTitle>
                    {outcome ? "Your payout" : "Possible payouts"}
                  </CardTitle>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                  {!outcome && (
                    <div className="grid grid-cols-3 gap-2">
                      {outcomes.map((side, i) => (
                        <div key={String(side)}>
                          <p className="text-sm text-muted-foreground">
                            If {nameOf(side)}
                          </p>
                          <strong>{tokens(claims[i]!)}</strong>
                        </div>
                      ))}
                    </div>
                  )}
                  {outcome && (
                    <>
                      {lastPayout !== null && (
                        <p>
                          {lastPayout === "0"
                            ? "No winning shares."
                            : `Last payout: ${lastPayout} native tokens.`}
                        </p>
                      )}
                      {!payout && lastPayout === null && (
                        <p>No payout available for {nameOf(outcome)}.</p>
                      )}
                      {!!payout && (
                        <Button
                          aria-busy={action === "redeem"}
                          disabled={blocked || !!redeemIssue}
                          onClick={() => send("Redeem", redemption, "redeem")}
                        >
                          {action === "redeem" ? (
                            <Progress>Collecting…</Progress>
                          ) : (
                            `Collect ${tokens(payout)} native tokens`
                          )}
                        </Button>
                      )}
                      {!!payout && redeemIssue && (
                        <p role="status">{redeemIssue}</p>
                      )}
                    </>
                  )}
                </CardContent>
              </Card>
            )))
          )}
        </aside>
        <div className="flex min-w-0 flex-col gap-6 lg:col-start-1 lg:row-start-1">
          {activity.error && (
            <p role="alert">
              Could not refresh orders.{" "}
              <Button variant="outline" onClick={() => void activity.refetch()}>
                Retry
              </Button>
            </p>
          )}
          {activity.isPending && <p>Loading orders…</p>}
          {activity.data && (
            <>
              <Activity
                data={activity.data}
                height={batch === null ? config.close : height}
                closed={batch === null}
              />
              {batch !== null && (
                <Bids
                  levels={activity.data.levels}
                  busy={activity.isFetching}
                  refresh={() => void activity.refetch()}
                />
              )}
            </>
          )}
          {account && rows.length > 0 && (
            <section className="flex flex-col gap-3">
              <h2 className="font-semibold">Your orders</h2>
              {batches.map((n) => (
                <Batch
                  key={n}
                  address={address}
                  batch={BigInt(n)}
                  ended={batch === null || BigInt(n) < batch}
                  resolved={!!outcome}
                  awaitingResult={batch === null && !outcome}
                  rows={rows.filter((row) => row.batch === n)}
                  open={wallet.data?.open}
                  action={action}
                  send={send}
                  checkCalls={checkCalls}
                  maxCalls={maxCalls}
                  blocked={blocked}
                />
              ))}
            </section>
          )}
          {account && showRecovery && (
            <details className="text-sm">
              <summary className="cursor-pointer text-muted-foreground">
                Recover a missing order
              </summary>
              <p className="my-3">
                Changed browsers or cleared your data? Enter the order ID or the
                transaction hash from your wallet. Recent receipts are available
                for a limited time.
              </p>
              <form
                className="flex flex-wrap items-center gap-2"
                onSubmit={(e) => {
                  e.preventDefault();
                  void importOrder();
                }}
              >
                <Input
                  aria-label="Order ID or submission hash"
                  className="min-w-40 flex-1"
                  placeholder="Order ID or submission hash"
                  value={input}
                  onChange={(e) => setInput(e.target.value)}
                />
                <Button variant="outline" disabled={!input.trim()}>
                  Import order
                </Button>
              </form>
            </details>
          )}
        </div>
      </div>
    </>
  );
}

function Receipt({
  deposited,
  refunded,
  paid,
}: NonNullable<ReturnType<typeof recordReceipt>>) {
  const invested = deposited - refunded;
  const net = paid - invested;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Your result</CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-4 text-sm tabular-nums">
        <dl className="grid grid-cols-[1fr_auto] gap-y-2 [&_dd]:text-right [&_dt]:text-muted-foreground">
          <dt>Deposited</dt>
          <dd>{tokens(deposited)}</dd>
          <dt>Refunded</dt>
          <dd>{tokens(refunded)}</dd>
          <dt>Payout</dt>
          <dd>{tokens(paid)}</dd>
        </dl>
        <dl className="grid grid-cols-[auto_1fr] gap-2 border-t pt-3 font-medium [&_dd]:text-right">
          <dt>Total received</dt>
          <dd>{tokens(refunded + paid)} native tokens</dd>
          <dt>P&amp;L</dt>
          <dd
            className={
              net > 0n
                ? "text-success"
                : net < 0n
                  ? "text-destructive"
                  : undefined
            }
          >
            {profitText(net, invested)}
          </dd>
        </dl>
        {net !== 0n && (
          <p className="text-xs text-muted-foreground">
            Return on {tokens(invested)} native tokens invested.
          </p>
        )}
      </CardContent>
    </Card>
  );
}

function Batch({
  address,
  batch,
  ended,
  resolved,
  awaitingResult,
  rows,
  open,
  checkCalls,
  maxCalls,
  action,
  send,
  blocked,
}: {
  address: MarketInfo["address"];
  batch: bigint;
  ended: boolean;
  resolved: boolean;
  awaitingResult: boolean;
  rows: SavedOrder[];
  open: string[] | undefined;
  checkCalls: CheckCalls;
  maxCalls: number;
  action: string | undefined;
  send: Send;
  blocked: boolean;
}) {
  const clearing = useClearing({ address, batch, enabled: ended });
  const price = clearing.data?.yes_price;
  const outstanding = rows.filter((row) => open?.includes(row.id));
  const extraCall = !clearing.data || resolved ? 1 : 0;
  const selected = outstanding.slice(
    0,
    Math.max(1, Math.min(8, maxCalls - extraCall)),
  );
  const collecting = action === `collect:${batch}`;
  const result = clearing.data;
  const filled =
    result &&
    selected.some((row) => hasFill(result, row.side, BigInt(row.limit)));
  const calls: ContractCall[] = [];
  if (ended && selected.length && result !== undefined) {
    if (!result)
      calls.push(
        market.clear.call({ address, gasLimit: clearGas, args: { batch } }),
      );
    for (const row of selected)
      calls.push(
        market.settle.call({
          address,
          gasLimit,
          args: { id: orderId(row.id) },
        }),
      );
    if (resolved && filled)
      calls.push(market.redeem.call({ address, gasLimit }));
  }
  const issue = calls.length ? checkCalls(calls) : undefined;
  function collect() {
    send(resolved ? "Collect" : "Process orders", calls, `collect:${batch}`);
  }
  return (
    <section className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2 empty:hidden">
        {ended && (
          <span className="text-sm text-muted-foreground">
            {batch > 0n ? `Auction ${batch + 1n}` : "Auction"}
            {price
              ? ` · Yes ${formatUnits(price, 2)} / No ${formatUnits(100n - price, 2)}`
              : clearing.data
                ? " · No match"
                : ""}
          </span>
        )}
        {ended &&
          result !== undefined &&
          selected.length > 0 &&
          (awaitingResult ? (
            <details>
              <summary className="cursor-pointer text-sm text-muted-foreground">
                Awaiting result
              </summary>
              <p className="my-2 text-sm">
                You can wait and collect once, or get any unused deposit back
                now.
              </p>
              <Button
                variant="outline"
                disabled={blocked || !!issue}
                onClick={collect}
                aria-busy={collecting}
              >
                {collecting ? (
                  <Progress>Processing…</Progress>
                ) : (
                  "Process orders early"
                )}
              </Button>
            </details>
          ) : (
            <Button
              disabled={blocked || !!issue}
              onClick={collect}
              aria-busy={collecting}
            >
              {collecting ? (
                <Progress>{resolved ? "Collecting…" : "Processing…"}</Progress>
              ) : !resolved ? (
                "Process orders"
              ) : selected.length < outstanding.length ? (
                `Collect next ${selected.length} ${selected.length === 1 ? "order" : "orders"}`
              ) : !result ? (
                "Calculate refund"
              ) : filled ? (
                "Collect"
              ) : (
                "Get refund"
              )}
            </Button>
          ))}
        {clearing.error && <p role="alert">Could not read clearing.</p>}
        {issue && <p role="status">{issue}</p>}
      </div>
      {rows.map((row) => {
        const cancel = [
          market.cancel.call({
            address,
            gasLimit,
            args: { id: orderId(row.id) },
          }),
        ];
        const cancelIssue = checkCalls(cancel);
        return (
          <div
            className="flex flex-wrap items-center justify-between gap-3 text-sm"
            key={row.id}
          >
            <div className="flex flex-col gap-1">
              <strong>
                {row.side} · {tokens(BigInt(row.quantity) * BigInt(row.limit))}{" "}
                native tokens at {sharePrice(BigInt(row.limit))} per share
              </strong>
              {row.result && (
                <p className="text-muted-foreground">{row.result}</p>
              )}
              <div className="flex items-center gap-1 text-muted-foreground">
                <BlockchainIdentifier
                  label="Order ID"
                  value={row.id}
                  nonInteractive
                />
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label="Copy order ID"
                  onClick={() =>
                    navigator.clipboard.writeText(row.id).then(
                      () => toast.success("Order ID copied"),
                      () => toast.error(row.id),
                    )
                  }
                >
                  <Copy aria-hidden />
                </Button>
              </div>
            </div>
            {!row.result &&
              (!open ? (
                "Checking order…"
              ) : !open.includes(row.id) ? (
                "Order unavailable"
              ) : !ended ? (
                <>
                  {cancelIssue && <p role="status">{cancelIssue}</p>}
                  <Button
                    variant="outline"
                    disabled={blocked || !!cancelIssue}
                    aria-busy={action === row.id}
                    onClick={() => send("Cancel order", cancel, row.id)}
                  >
                    {action === row.id ? (
                      <Progress>Cancelling…</Progress>
                    ) : (
                      "Cancel"
                    )}
                  </Button>
                </>
              ) : null)}
          </div>
        );
      })}
    </section>
  );
}
