import { CheckIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import type { Snapshot, Transaction } from "../transactions/engine";
import { BlockchainIdentifier } from "./blockchain-identifier";

const stateBadge = {
  confirmed: "secondary",
  failed: "destructive",
  unknown: "outline",
  queued: "outline",
  signing: "outline",
  pending: "outline",
} as const satisfies Record<Transaction["state"], string>;

export function SessionActivity({
  snapshot,
  explorerUrl,
}: {
  snapshot: Snapshot;
  explorerUrl: string | null;
}) {
  const metrics = [
    ["Submitted", snapshot.submitted.toLocaleString()],
    ["Confirmed", snapshot.confirmed.toLocaleString()],
    ["Pending", snapshot.pending.toLocaleString()],
    ["Confirmed tx/s", snapshot.rate.toFixed(1)],
  ];
  return (
    <Card role="region" aria-label="Transaction activity">
      <CardHeader>
        <CardTitle>This session</CardTitle>
        <CardDescription>Rate over the last 5 seconds.</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-6">
        <dl className="grid grid-cols-2 gap-6 sm:grid-cols-4">
          {metrics.map(([label, value]) => (
            <div key={label} className="flex min-w-0 flex-col gap-1">
              <dt className="truncate text-muted-foreground">{label}</dt>
              <dd
                className="font-mono text-2xl tabular-nums"
                data-metric={label}
              >
                {value}
              </dd>
            </div>
          ))}
        </dl>
        {snapshot.failed > 0 || snapshot.unknown > 0 || snapshot.skipped > 0 ? (
          <p className="text-muted-foreground">
            {snapshot.failed.toLocaleString()} failed ·{" "}
            {snapshot.unknown.toLocaleString()} unknown ·{" "}
            {snapshot.skipped.toLocaleString()} inputs not accepted.
            {snapshot.unknown > 0
              ? " Unknown transactions are still being checked; they are not sent again."
              : ""}
          </p>
        ) : null}
        <Separator />
        <div className="flex flex-col gap-3">
          <h3 className="font-medium">Recent transactions</h3>
          {snapshot.recent.length === 0 ? (
            <p className="text-muted-foreground">
              Your first transaction starts here. Press a button or try the
              keyboard.
            </p>
          ) : (
            <ol role="list" className="flex flex-col gap-3">
              {snapshot.recent.map((transaction) => (
                <li
                  key={transaction.id}
                  className="flex flex-wrap items-center gap-x-4 gap-y-1"
                >
                  <span className="w-6 shrink-0 font-mono">
                    {transaction.direction === "increment" ? "+1" : "−1"}
                  </span>
                  <span className="min-w-0 flex-1 text-muted-foreground">
                    {transaction.hash ? (
                      <BlockchainIdentifier
                        value={transaction.hash}
                        kind="tx"
                        explorerUrl={explorerUrl}
                      />
                    ) : transaction.state === "failed" ? (
                      "Not sent"
                    ) : (
                      "Preparing…"
                    )}
                  </span>
                  <Badge variant={stateBadge[transaction.state]}>
                    {transaction.state === "confirmed" ? (
                      <CheckIcon data-icon="inline-start" aria-hidden="true" />
                    ) : null}
                    {transaction.state.charAt(0).toUpperCase() +
                      transaction.state.slice(1)}
                  </Badge>
                  {transaction.message ? (
                    <p className="w-full break-words text-muted-foreground">
                      {transaction.message}
                    </p>
                  ) : null}
                </li>
              ))}
            </ol>
          )}
        </div>
      </CardContent>
    </Card>
  );
}
