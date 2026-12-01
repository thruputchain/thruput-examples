import { Badge } from "@/components/ui/badge";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import type { ReactNode } from "react";

export function CounterDisplay({
  value,
  stale,
  children,
}: {
  value: bigint | null;
  stale: boolean;
  children: ReactNode;
}) {
  const text = value?.toLocaleString("en-US") ?? "—";
  return (
    <Card>
      <CardHeader>
        <CardTitle>Latest chain value</CardTitle>
        <CardDescription>
          Shared by everyone. Updated from the chain.
        </CardDescription>
        {stale && value !== null ? (
          <CardAction>
            <Badge variant="outline">Stale</Badge>
          </CardAction>
        ) : null}
      </CardHeader>
      <CardContent className="flex flex-col gap-6">
        <div className="flex min-h-24 items-center justify-center">
          {value === null && !stale ? (
            <Skeleton className="h-16 w-full max-w-72" />
          ) : (
            <div
              data-testid="counter-value"
              className={
                text.length > 14
                  ? "max-w-full font-mono text-3xl font-medium tracking-tight break-all tabular-nums sm:text-4xl"
                  : "max-w-full font-mono text-5xl font-medium tracking-tight break-all tabular-nums sm:text-6xl"
              }
            >
              {text}
            </div>
          )}
        </div>
        {children}
      </CardContent>
    </Card>
  );
}
