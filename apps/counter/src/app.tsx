import { useEffect, useState } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { WalletProvider } from "@thruputchain/react";
import { AlertCircleIcon } from "lucide-react";
import { AppHeader } from "@/components/app-header";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Skeleton } from "@/components/ui/skeleton";
import { CounterDisplay } from "@/components/counter-display";
import { CounterControls } from "@/components/counter-controls";
import { KeyboardPad } from "@/components/keyboard-pad";
import { SessionActivity } from "@/components/session-activity";
import { TopupSigner } from "@/components/topup-signer";
import { errorMessage, parseConfig, type AppConfig } from "./config";
import type { Direction, Snapshot } from "./transactions/engine";
import { useCounter } from "./transactions/use-counter";
import { createPublicClient } from "./thruput/public-client";
import { useCounterValue } from "./thruput/use-counter-value";

type Runtime = {
  config: AppConfig;
  client: Awaited<ReturnType<typeof createPublicClient>>;
  queries: QueryClient;
};

export function App() {
  const [runtime, setRuntime] = useState<Runtime | null>(null);
  const [message, setMessage] = useState("");
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function start() {
      try {
        const response = await fetch(`${import.meta.env.BASE_URL}api/config`, {
          signal: controller.signal,
        });
        const body: unknown = await response.json();
        if (!response.ok)
          throw new Error(
            errorMessage(body, "Could not load Counter configuration."),
          );
        const config = parseConfig(body);
        const client = await createPublicClient(
          config,
          new URL(`${import.meta.env.BASE_URL}thruput-rpc`, location.origin)
            .href,
        );
        if (!controller.signal.aborted)
          setRuntime({ config, client, queries: new QueryClient() });
      } catch (error) {
        if (!controller.signal.aborted) {
          setMessage(errorMessage(error));
          timer = setTimeout(start, 2_000);
        }
      }
    }
    void start();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, []);
  if (!runtime)
    return (
      <>
        <AppHeader product="Counter" homeHref={import.meta.env.BASE_URL} />
        <main className="mx-auto flex w-full max-w-5xl flex-col gap-6 px-4 py-10 sm:px-6 sm:py-14">
          {message ? (
            <Alert>
              <AlertCircleIcon />
              <AlertTitle>{message}</AlertTitle>
              <AlertDescription>
                Node connections retry automatically.
              </AlertDescription>
            </Alert>
          ) : (
            <Skeleton className="h-64 w-full rounded-xl" />
          )}
        </main>
      </>
    );
  return (
    <QueryClientProvider client={runtime.queries}>
      <WalletProvider client={runtime.client}>
        <ConnectedCounter
          key={`${runtime.config.networkId}:${runtime.config.counterAddress}`}
          config={runtime.config}
        />
      </WalletProvider>
    </QueryClientProvider>
  );
}

export function ConnectedCounter({ config }: { config: AppConfig }) {
  const development = useCounter(config);
  const counter = useCounterValue(config.counterAddress);
  const canSend = Boolean(config.signerAddress) && development.snapshot.ready;
  const message =
    counter.error?.message ??
    (config.signerAddress
      ? development.snapshot.message
      : "No development signer is configured. Run Counter setup to send updates.");
  const snapshot = {
    ...development.snapshot,
    value: counter.data?.value ?? null,
    ready: Boolean(counter.data) && !counter.error && canSend,
    message,
  };
  return (
    <CounterPage
      config={config}
      snapshot={snapshot}
      send={development.send}
      readStale={Boolean(counter.error)}
    />
  );
}

export function CounterPage({
  config,
  snapshot,
  send,
  readStale = !snapshot.ready,
}: {
  config: AppConfig | null;
  snapshot: Snapshot;
  send(direction: Direction): void;
  readStale?: boolean;
}) {
  const disabled = !snapshot.ready || snapshot.atCapacity;
  return (
    <>
      <AppHeader
        product="Counter"
        homeHref={import.meta.env.BASE_URL}
        actions={
          config?.signerAddress ? (
            <TopupSigner disabled={false} balance={snapshot.signerBalance} />
          ) : null
        }
      />
      <main className="mx-auto flex w-full max-w-5xl flex-col gap-6 px-4 py-10 sm:px-6 sm:py-14">
        <div className="flex flex-col gap-2">
          <h1 className="app-page-title">Every key counts</h1>
          <p className="text-muted-foreground">
            A shared counter. One key. One transaction. No wallet prompts.
          </p>
        </div>
        {!snapshot.ready && snapshot.message ? (
          <Alert>
            <AlertCircleIcon />
            <AlertDescription>{snapshot.message}</AlertDescription>
          </Alert>
        ) : null}
        <div className="grid gap-6 lg:grid-cols-2">
          <section aria-label="Counter controls">
            <CounterDisplay value={snapshot.value} stale={readStale}>
              <CounterControls
                disabled={disabled}
                value={snapshot.value}
                send={send}
              />
              {snapshot.atCapacity ? (
                <p role="status" className="text-warning">
                  At capacity. Wait for pending transactions before sending
                  more.
                </p>
              ) : null}
            </CounterDisplay>
          </section>
          <KeyboardPad disabled={disabled} onInput={send} />
        </div>
        <SessionActivity
          snapshot={snapshot}
          explorerUrl={config?.explorerUrl ?? null}
        />
      </main>
    </>
  );
}
