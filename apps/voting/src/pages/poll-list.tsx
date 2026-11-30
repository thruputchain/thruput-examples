import { useState } from "react";
import {
  AlertCircleIcon,
  RefreshCwIcon,
  VoteIcon,
  WalletIcon,
} from "lucide-react";
import { Link } from "react-router-dom";
import { useClient, useWallet } from "@thruputchain/react";
import { useQuery } from "@tanstack/react-query";
import { toBase58 } from "@thruputchain/client";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { listPolls, statusName } from "../contracts/polls";
import type { AppConfig } from "../config";
import { StatusBadge } from "../components/status-badge";

export function PollList({
  config,
  admin = false,
}: {
  config: AppConfig;
  admin?: boolean;
}) {
  const client = useClient();
  const wallet = useWallet();
  const [page, setPage] = useState(0);
  const [filter, setFilter] = useState("All");
  const query = useQuery({
    queryKey: ["voting", "list", page],
    queryFn: () => listPolls(client, config, page),
    refetchInterval: 5_000,
  });
  const polls = query.data?.polls.filter(
    ({ poll }) =>
      (!admin || toBase58(poll.admin) === wallet.address) &&
      (filter === "All" || statusName(poll.status) === filter),
  );
  // Every poll fits on the first page, so this wallet has none of its own.
  const ownPollsEmpty =
    admin &&
    Boolean(wallet.address) &&
    filter === "All" &&
    page === 0 &&
    query.data !== undefined &&
    query.data.count <= 12n;
  return (
    <>
      <div>
        <h1 className="app-page-title">
          {admin ? "My polls" : "Community polls"}
        </h1>
        <p className="mt-2 text-muted-foreground">
          {admin
            ? "Create a poll, set the questions, and open it when you are ready."
            : "One wallet. One answer per question. Every result on-chain."}
        </p>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <ToggleGroup
          type="single"
          variant="outline"
          value={filter}
          onValueChange={(value) => value && setFilter(value)}
          aria-label="Filter polls"
        >
          {["All", "Draft", "Open", "Closed"].map((status) => (
            <ToggleGroupItem key={status} value={status}>
              {status}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
        <Button
          variant="outline"
          disabled={query.isFetching}
          onClick={() => void query.refetch()}
        >
          <RefreshCwIcon data-icon="inline-start" />
          Refresh
        </Button>
      </div>
      {admin && !wallet.address ? (
        <Alert>
          <WalletIcon />
          <AlertTitle>
            Connect your wallet to see the polls you manage
          </AlertTitle>
        </Alert>
      ) : null}
      {query.error ? (
        <Alert variant="destructive">
          <AlertCircleIcon />
          <AlertTitle>Polls unavailable</AlertTitle>
          <AlertDescription>{query.error.message}</AlertDescription>
        </Alert>
      ) : null}
      {query.isPending ? (
        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
          <p role="status" className="sr-only">
            Loading polls…
          </p>
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} className="h-48 rounded-xl" />
          ))}
        </div>
      ) : null}
      {polls?.length === 0 ? (
        <Empty className="border bg-card">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <VoteIcon />
            </EmptyMedia>
            {ownPollsEmpty ? (
              <>
                <EmptyTitle>No polls yet</EmptyTitle>
                <EmptyDescription>
                  Create a poll to see it here.
                </EmptyDescription>
              </>
            ) : (
              <>
                <EmptyTitle>No matching polls on this page</EmptyTitle>
                <EmptyDescription>
                  {query.data?.count === 0n
                    ? "Create the first poll to get started."
                    : "Try another status or page."}
                </EmptyDescription>
              </>
            )}
          </EmptyHeader>
          {ownPollsEmpty ? (
            <Button asChild>
              <Link to="/new">Create poll</Link>
            </Button>
          ) : null}
        </Empty>
      ) : null}
      {polls?.length ? (
        <ul role="list" className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
          {polls.map(({ id, poll }) => (
            <li key={id.toString()}>
              <Link
                to={`/polls/${id}`}
                className="group block h-full rounded-xl"
              >
                <Card className="h-full transition-shadow group-hover:ring-foreground/25">
                  <CardHeader>
                    <CardDescription className="font-mono">
                      Poll #{id.toString()}
                    </CardDescription>
                    <CardAction>
                      <StatusBadge status={poll.status} />
                    </CardAction>
                    <CardTitle
                      role="heading"
                      aria-level={2}
                      className="col-span-2 break-words"
                    >
                      {poll.title}
                    </CardTitle>
                  </CardHeader>
                  <CardContent className="flex-1">
                    <p className="line-clamp-3 break-words whitespace-pre-wrap text-muted-foreground">
                      {poll.description || "No description."}
                    </p>
                  </CardContent>
                  <CardFooter className="text-muted-foreground">
                    {poll.question_count.toString()}{" "}
                    {poll.question_count === 1n ? "question" : "questions"} ·{" "}
                    {toBase58(poll.admin) === wallet.address
                      ? "Managed by you"
                      : `By ${toBase58(poll.admin).slice(0, 8)}…`}
                  </CardFooter>
                </Card>
              </Link>
            </li>
          ))}
        </ul>
      ) : null}
      <nav
        aria-label="Poll pages"
        className="flex items-center justify-end gap-2"
      >
        <Button
          variant="outline"
          disabled={page === 0}
          onClick={() => setPage((p) => p - 1)}
        >
          Newer
        </Button>
        <p className="px-2 text-sm text-muted-foreground tabular-nums">
          Page {page + 1}
        </p>
        <Button
          variant="outline"
          disabled={!query.data || BigInt((page + 1) * 12) >= query.data.count}
          onClick={() => setPage((p) => p + 1)}
        >
          Older
        </Button>
      </nav>
    </>
  );
}
