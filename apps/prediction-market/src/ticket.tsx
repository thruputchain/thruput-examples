import { useState } from "react";
import { LoaderCircle } from "lucide-react";
import { useSearchParams } from "react-router-dom";
import {
  formatUnits,
  parseUnits,
  type ContractCall,
} from "@thruputchain/client";
import type { ContractAddress } from "@thruputchain/protocol";
import { Button } from "./components/ui/button";
import { Field, FieldLabel, FieldGroup } from "./components/ui/field";
import { ToggleGroup, ToggleGroupItem } from "./components/ui/toggle-group";
import { Input } from "./components/ui/input";
import { Card, CardHeader, CardTitle, CardContent } from "./components/ui/card";
import { bid, nameOf, sharePrice, tokens } from "./contracts/market";
import type { Level, quote } from "./auction";

export type Send = (
  label: string,
  calls: readonly ContractCall[],
  action: string,
) => void;
export type CheckCalls = (calls: readonly ContractCall[]) => string | undefined;

export function Progress({ children }: { children: string }) {
  return (
    <>
      <LoaderCircle aria-hidden className="motion-safe:animate-spin" />
      {children}
    </>
  );
}

export function Ticket({
  address,
  batch,
  balance,
  checkCalls,
  send,
  placing,
  blocked,
  prices,
  connected,
}: {
  address: ContractAddress;
  batch: bigint;
  balance: bigint | undefined;
  checkCalls: CheckCalls;
  send: Send;
  placing: boolean;
  blocked: boolean;
  prices: ReturnType<typeof quote>;
  connected: boolean;
}) {
  const [params] = useSearchParams();
  const [side, setSide] = useState<1n | 2n>(
    params.get("side") === "No" ? 2n : 1n,
  );
  const [custom, setCustom] = useState("");
  const [amount, setAmount] = useState("");
  const [locked, setLocked] = useState<typeof prices | null>(null);
  const shown = locked ?? prices;
  const suggested = side === 1n ? shown.yes : shown.no;
  const limit = !custom
    ? BigInt(suggested)
    : /^0?\.\d{1,2}$/.test(custom)
      ? parseUnits(custom.replace(/^\./, "0."), 2)
      : 0n;
  function changeAmount(value: string) {
    setAmount(value);
    setLocked(value ? shown : null);
  }
  const budget = /^(?:\d{1,21}(?:\.\d{0,7})?|\.\d{1,7})$/.test(amount)
    ? parseUnits(amount.replace(/^\./, "0.").replace(/\.$/, ""), 7)
    : 0n;
  // Round down to the contract's smallest share unit so we never exceed the budget.
  const quantity = limit ? budget / limit : 0n;
  const deposit = limit * quantity;
  const calls =
    deposit > 0n
      ? bid(address, { expectedBatch: batch, side, limit, quantity })
      : undefined;
  const issue = calls && connected ? checkCalls(calls) : undefined;
  const insufficient = balance !== undefined && deposit >= balance;
  const label = `Place ${nameOf(side)} order`;
  const enabled =
    !blocked && balance !== undefined && !insufficient && !issue && !!calls;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Make a prediction</CardTitle>
      </CardHeader>
      <CardContent>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (enabled) send(label, calls, "place");
          }}
        >
          <FieldGroup>
            <ToggleGroup
              className="w-full"
              variant="outline"
              type="single"
              aria-label="Side"
              value={nameOf(side)}
              onValueChange={(v) => {
                if (v) {
                  setSide(v === "Yes" ? 1n : 2n);
                  setCustom("");
                  setLocked(amount ? prices : null);
                }
              }}
            >
              <ToggleGroupItem
                value="Yes"
                data-side="Yes"
                className="outcome flex-1"
              >
                Yes
              </ToggleGroupItem>
              <ToggleGroupItem
                value="No"
                data-side="No"
                className="outcome flex-1"
              >
                No
              </ToggleGroupItem>
            </ToggleGroup>
            <Field>
              <FieldLabel htmlFor="amount">Amount (native tokens)</FieldLabel>
              <Input
                id="amount"
                inputMode="decimal"
                aria-invalid={!!amount && (!budget || (!!limit && !quantity))}
                value={amount}
                className="text-right tabular-nums md:text-xl"
                placeholder="0"
                onChange={(e) => changeAmount(e.target.value)}
              />
              <div className="grid grid-cols-4 gap-2">
                {[1, 5, 10, 25].map((n) => (
                  <Button
                    key={n}
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() =>
                      changeAmount(tokens(budget + BigInt(n) * 10_000_000n))
                    }
                  >
                    +{n}
                  </Button>
                ))}
              </div>
              {amount && !budget ? (
                <p role="alert">
                  Enter a positive amount with up to 7 decimal places.
                </p>
              ) : budget > 0n && limit > 0n && !quantity ? (
                <p role="alert">
                  Enter at least {tokens(limit)} native tokens at this price.
                </p>
              ) : null}
            </Field>
            <dl
              aria-live="polite"
              className="grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-2 border-t pt-4 text-sm tabular-nums [&_dd]:text-right [&_dd]:wrap-anywhere"
            >
              {deposit > 0n && deposit !== budget && (
                <>
                  <dt>Actual deposit</dt>
                  <dd>{tokens(deposit)}</dd>
                </>
              )}
              <dt>If {nameOf(side)} wins</dt>
              <dd>{tokens(quantity * 100n)} tokens</dd>
              <dt>Potential profit</dt>
              <dd>+{tokens(quantity * 100n - deposit)}</dd>
            </dl>
            <details className="text-sm">
              <summary className="flex cursor-pointer items-center justify-between gap-2">
                Price per share
                <span className="tabular-nums">
                  {limit ? sharePrice(limit) : "Invalid price"}{" "}
                  <span className="ml-2 text-muted-foreground underline underline-offset-4">
                    Edit
                  </span>
                </span>
              </summary>
              <Field className="mt-3">
                <FieldLabel htmlFor="price">
                  Maximum price (native tokens)
                </FieldLabel>
                <Input
                  id="price"
                  inputMode="decimal"
                  aria-invalid={!limit}
                  value={custom}
                  placeholder={sharePrice(suggested)}
                  onChange={(e) => setCustom(e.target.value)}
                />
                {!limit && (
                  <p role="alert">Enter 0.01 to 0.99, or clear to reset.</p>
                )}
                <p className="text-xs text-muted-foreground">
                  Each winning share pays 1 native token. Clear the field to use
                  the suggested price.
                </p>
              </Field>
            </details>
            {locked && suggested !== (side === 1n ? prices.yes : prices.no) && (
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setLocked(prices);
                  setCustom("");
                }}
              >
                Use updated price
              </Button>
            )}
            <p className="text-sm text-muted-foreground">
              {issue ??
                (insufficient
                  ? `Available: ${tokens(balance)} native tokens. Keep some for transactions.`
                  : "Assumes a full match at close. Unmatched funds are refunded.")}
            </p>
            <Button disabled={!enabled} aria-busy={placing}>
              {placing ? (
                <Progress>Placing order…</Progress>
              ) : connected ? (
                label
              ) : (
                "Connect wallet to trade"
              )}
            </Button>
          </FieldGroup>
        </form>
      </CardContent>
    </Card>
  );
}

export function Bids({
  levels,
  refresh,
  busy,
}: {
  levels: Level[];
  refresh: () => void;
  busy: boolean;
}) {
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <h2 className="font-semibold">Order book</h2>
        <Button size="sm" variant="ghost" disabled={busy} onClick={refresh}>
          {busy ? "Refreshing…" : "Refresh"}
        </Button>
      </div>
      <div className="grid grid-cols-2 gap-4">
        {([1n, 2n] as const).map((side) => {
          const rows = levels.filter((row) => row.side === side);
          return (
            <Card key={String(side)} className="min-w-0">
              <CardHeader>
                <CardTitle>
                  <span
                    className={
                      side === 1n ? "text-success" : "text-destructive"
                    }
                  >
                    {nameOf(side)}
                  </span>
                </CardTitle>
              </CardHeader>
              <CardContent className="flex flex-col gap-2 wrap-anywhere text-sm">
                {!rows.length
                  ? "No bids yet"
                  : rows.map((row) => (
                      <p
                        className="flex flex-wrap justify-between gap-1 tabular-nums"
                        key={String(row.limit)}
                      >
                        <span>{sharePrice(row.limit)}</span>
                        <span>{formatUnits(row.quantity, 5)} shares</span>
                      </p>
                    ))}
              </CardContent>
            </Card>
          );
        })}
      </div>
    </div>
  );
}
