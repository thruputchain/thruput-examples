import { useState } from "react";
import {
  AlertCircleIcon,
  CheckCircle2Icon,
  CheckIcon,
  CopyIcon,
  InfoIcon,
  LockIcon,
  RefreshCwIcon,
  VoteIcon,
} from "lucide-react";
import { useParams } from "react-router-dom";
import { useClient, useWallet } from "@thruputchain/react";
import { useQuery } from "@tanstack/react-query";
import { toBase58 } from "@thruputchain/client";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Card,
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
import {
  Field,
  FieldContent,
  FieldLabel,
  FieldLegend,
  FieldSet,
} from "@/components/ui/field";
import { Progress } from "@/components/ui/progress";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Skeleton } from "@/components/ui/skeleton";
import {
  GAS,
  methods,
  percentage,
  readPoll,
  type Poll,
} from "../contracts/polls";
import type { AppConfig } from "../config";
import type { Transaction } from "../transactions/use-transaction";
import { PollEditor } from "../components/poll-editor";
import { StatusBadge } from "../components/status-badge";
import { PageHeader } from "@/components/app-shell";

export function PollDetail({
  config,
  transaction: tx,
}: {
  config: AppConfig;
  transaction: Transaction;
}) {
  const params = useParams();
  const id =
    params.id &&
    /^(0|[1-9][0-9]*)$/.test(params.id) &&
    BigInt(params.id) < 2n ** 64n
      ? BigInt(params.id)
      : null;
  const client = useClient();
  const wallet = useWallet();
  const [selectedQuestion, setQuestion] = useState(0);
  const [edit, setEdit] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const query = useQuery({
    queryKey: ["voting", "poll", params.id, wallet.address],
    enabled: id !== null,
    queryFn: () => readPoll(client, config, id!, wallet.address ?? undefined),
    refetchInterval: 4_000,
  });
  if (id === null)
    return (
      <Alert variant="destructive">
        <AlertCircleIcon />
        <AlertTitle>Invalid poll link.</AlertTitle>
      </Alert>
    );
  if (!query.data)
    return query.error ? (
      <Alert variant="destructive">
        <AlertCircleIcon />
        <AlertTitle>Poll unavailable</AlertTitle>
        <AlertDescription>{query.error.message}</AlertDescription>
      </Alert>
    ) : (
      <div className="flex flex-col gap-6">
        <p role="status" className="sr-only">
          Loading poll…
        </p>
        <Skeleton className="h-10 w-2/3" />
        <div className="grid gap-6 lg:grid-cols-2">
          <Skeleton className="h-64 rounded-xl" />
          <Skeleton className="h-64 rounded-xl" />
        </div>
      </div>
    );
  const { poll, participants, totals, answers } = query.data;
  const question = Math.min(
    selectedQuestion,
    Math.max(0, poll.definition.questions.length - 1),
  );
  const isAdmin = toBase58(poll.admin) === wallet.address;
  const canWrite = wallet.status === "connected" && !tx.blocked;
  const q = poll.definition.questions[question];
  return (
    <>
      <PageHeader
        title={<span className="break-words">{poll.definition.title}</span>}
        description={
          poll.definition.description ? (
            <span className="break-words whitespace-pre-wrap">
              {poll.definition.description}
            </span>
          ) : undefined
        }
        actions={
          <>
            <Button
              variant="outline"
              size="icon"
              aria-label="Copy poll link"
              title="Copy poll link"
              onClick={() => {
                setCopiedId(null);
                void navigator.clipboard
                  .writeText(window.location.href)
                  .then(() => setCopiedId(params.id ?? null))
                  .catch(() =>
                    window.prompt("Copy this poll link", window.location.href),
                  );
              }}
            >
              {copiedId === params.id ? <CheckIcon /> : <CopyIcon />}
            </Button>
            <Button
              variant="outline"
              disabled={query.isFetching}
              onClick={() => void query.refetch()}
            >
              <RefreshCwIcon data-icon="inline-start" />
              Refresh
            </Button>
            {isAdmin && poll.status === 0n ? (
              <>
                <Button
                  variant="outline"
                  disabled={tx.blocked}
                  onClick={() => setEdit(!edit)}
                >
                  {edit ? "View draft" : "Edit draft"}
                </Button>
                <Button
                  disabled={
                    !canWrite || !poll.definition.questions.length || edit
                  }
                  onClick={() => {
                    if (
                      window.confirm(
                        "Open this poll? Its questions and options will become final.",
                      )
                    )
                      tx.send(
                        "Open poll",
                        methods.openPoll.invocation(config.address, GAS, {
                          id,
                        }),
                      );
                  }}
                >
                  Open poll
                </Button>
              </>
            ) : null}
            {isAdmin && poll.status === 1n ? (
              <Button
                variant="destructive"
                disabled={!canWrite}
                onClick={() => {
                  if (
                    window.confirm(
                      "Close this poll permanently? No more answers will be accepted.",
                    )
                  )
                    tx.send(
                      "Close poll",
                      methods.closePoll.invocation(config.address, GAS, { id }),
                    );
                }}
              >
                Close poll
              </Button>
            ) : null}
          </>
        }
      />
      <div className="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
        <StatusBadge status={poll.status} />
        <span className="font-mono">Poll #{id.toString()}</span>
        <span aria-hidden="true">·</span>
        <p>{participants.toString()} participants</p>
      </div>
      {query.error ? (
        <Alert variant="destructive">
          <AlertCircleIcon />
          <AlertTitle>
            Could not refresh. Showing the last successful read.
          </AlertTitle>
        </Alert>
      ) : null}
      {edit && isAdmin && poll.status === 0n ? (
        <PollEditor
          key={`${id}-edit`}
          initial={poll.definition}
          disabled={!canWrite}
          onSave={(definition) => {
            tx.send(
              "Save draft",
              methods.editPoll.invocation(config.address, GAS, {
                id,
                definition,
              }),
            );
          }}
        />
      ) : (
        <>
          {poll.status === 0n ? (
            <Alert>
              <InfoIcon />
              <AlertTitle>
                This is a draft. Voting starts when the admin opens the poll.
              </AlertTitle>
            </Alert>
          ) : null}
          {poll.status === 2n ? (
            <Alert>
              <LockIcon />
              <AlertTitle>
                This poll is closed. The results are final.
              </AlertTitle>
            </Alert>
          ) : null}
          {poll.definition.questions.length ? (
            <>
              <div className="flex flex-wrap items-center justify-between gap-3">
                <nav aria-label="Questions" className="flex flex-wrap gap-2">
                  {poll.definition.questions.map((_, index) => (
                    <Button
                      key={index}
                      variant={question === index ? "secondary" : "outline"}
                      aria-current={question === index ? "step" : undefined}
                      onClick={() => setQuestion(index)}
                    >
                      {index + 1}
                      {answers[index] != null ? (
                        <CheckIcon
                          aria-hidden="true"
                          data-icon="inline-end"
                          className="text-success"
                        />
                      ) : null}
                    </Button>
                  ))}
                </nav>
                {wallet.address && poll.status !== 0n ? (
                  <p className="text-sm text-muted-foreground">
                    {answers.filter((a) => a !== null).length} of{" "}
                    {poll.definition.questions.length} answered
                  </p>
                ) : null}
              </div>
              {q ? (
                <Question
                  key={`${id}-${question}-${wallet.address}`}
                  poll={poll}
                  index={question}
                  answer={answers[question] ?? null}
                  totals={totals[question] ?? []}
                  disabled={!canWrite || poll.status !== 1n}
                  connected={wallet.status === "connected"}
                  onVote={(option) =>
                    tx.send(
                      "Submit answer",
                      methods.vote.invocation(config.address, GAS, {
                        id,
                        question: BigInt(question),
                        option: BigInt(option),
                      }),
                    )
                  }
                />
              ) : null}
            </>
          ) : (
            <Empty className="border bg-card">
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <VoteIcon />
                </EmptyMedia>
                <EmptyTitle>No questions yet</EmptyTitle>
                <EmptyDescription>
                  Add questions before opening the poll.
                </EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
        </>
      )}
    </>
  );
}

function Question({
  poll,
  index,
  answer,
  totals,
  disabled,
  connected,
  onVote,
}: {
  poll: Poll;
  index: number;
  answer: bigint | null;
  totals: bigint[];
  disabled: boolean;
  connected: boolean;
  onVote(option: number): void;
}) {
  const [selected, setSelected] = useState<number | null>(null);
  const q = poll.definition.questions[index]!;
  const total = totals.reduce((sum, count) => sum + count, 0n);
  return (
    <div className="grid items-start gap-6 lg:grid-cols-2">
      <Card>
        <CardHeader>
          <CardDescription>Question {index + 1}</CardDescription>
          <CardTitle role="heading" aria-level={2} className="break-words">
            {q.title}
          </CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          <FieldSet className="min-w-0">
            <FieldLegend className="sr-only">Choose one option</FieldLegend>
            <RadioGroup
              disabled={disabled || answer !== null}
              value={String(answer ?? selected ?? "")}
              onValueChange={(value) => setSelected(Number(value))}
            >
              {q.options.map((option, i) => (
                <FieldLabel key={i} htmlFor={`answer-${index}-${i}`}>
                  <Field orientation="horizontal">
                    <RadioGroupItem
                      value={String(i)}
                      id={`answer-${index}-${i}`}
                    />
                    <FieldContent className="min-w-0 break-words">
                      {option}
                    </FieldContent>
                  </Field>
                </FieldLabel>
              ))}
            </RadioGroup>
          </FieldSet>
          {answer !== null ? (
            <Alert className="text-success">
              <CheckCircle2Icon />
              <AlertTitle>
                Your answer is confirmed and cannot change.
              </AlertTitle>
            </Alert>
          ) : null}
        </CardContent>
        {answer === null && poll.status === 1n ? (
          <CardFooter className="flex-col items-start gap-3">
            <p className="text-muted-foreground">
              {connected
                ? "Choose one option. Your submitted answer is final."
                : "Connect your wallet to answer this question."}
            </p>
            <Button
              disabled={disabled || selected === null}
              onClick={() => {
                if (
                  selected !== null &&
                  window.confirm(
                    `Submit “${q.options[selected]}”? You cannot change this answer.`,
                  )
                )
                  onVote(selected);
              }}
            >
              Submit answer
            </Button>
          </CardFooter>
        ) : null}
      </Card>
      <Card>
        <CardHeader>
          <CardDescription>
            {poll.status === 2n ? "Final results" : "Live results"}
          </CardDescription>
          <CardTitle role="heading" aria-level={2}>
            {total.toString()} answers
          </CardTitle>
        </CardHeader>
        <CardContent>
          <ul role="list" className="flex flex-col gap-4">
            {q.options.map((option, i) => {
              const count = totals[i] ?? 0n;
              const percent = percentage(count, total);
              return (
                <li key={i} className="flex flex-col gap-2">
                  <div className="flex items-start justify-between gap-3">
                    <p className="min-w-0 break-words">{option}</p>
                    <p className="shrink-0 font-mono text-muted-foreground tabular-nums">
                      {count.toString()} · {percent}%
                    </p>
                  </div>
                  <Progress
                    value={Number(percent)}
                    // The stock Progress does not pass value to Radix, so set
                    // the value for assistive technology here.
                    aria-valuenow={Number(percent)}
                    aria-label={`${option}: ${percent}%`}
                  />
                </li>
              );
            })}
          </ul>
        </CardContent>
        <CardFooter className="text-muted-foreground">
          Public on-chain votes. One wallet does not necessarily mean one
          person.
        </CardFooter>
      </Card>
    </div>
  );
}
