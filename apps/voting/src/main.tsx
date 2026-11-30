import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { WalletProvider } from "@thruputchain/react";
import {
  createThruputClient,
  defineCluster,
  hashFromBase58,
} from "@thruputchain/client";
import { networkHash } from "@thruputchain/protocol";
import { AlertCircleIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Toaster } from "@/components/ui/sonner";
import { App } from "./app";
import { errorMessage, parseConfig } from "./config";
import "./styles.css";

const root = createRoot(document.getElementById("root")!);
async function main() {
  const response = await fetch(`${import.meta.env.BASE_URL}api/config`);
  if (!response.ok) throw new Error("Could not load the Voting configuration.");
  const config = parseConfig(await response.json());
  const client = await createThruputClient({
    cluster: defineCluster({
      name: "local",
      rpcUrl: new URL(`${import.meta.env.BASE_URL}thruput-rpc`, location.origin)
        .href,
      networkHash: networkHash(hashFromBase58(config.networkId)),
      capabilities: [] as const,
    }),
  });
  const queries = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  root.render(
    <StrictMode>
      <QueryClientProvider client={queries}>
        <WalletProvider client={client}>
          <BrowserRouter basename={import.meta.env.BASE_URL}>
            <App config={config} />
          </BrowserRouter>
          <Toaster />
        </WalletProvider>
      </QueryClientProvider>
    </StrictMode>,
  );
}
main().catch((error) =>
  root.render(
    <main className="mx-auto flex w-full max-w-xl flex-col items-start gap-6 px-4 py-10 sm:px-6 sm:py-14">
      <h1 className="app-page-title">Voting setup</h1>
      <Alert variant="destructive">
        <AlertCircleIcon />
        <AlertTitle>Voting is unavailable</AlertTitle>
        <AlertDescription>{errorMessage(error)}</AlertDescription>
      </Alert>
      <Button variant="outline" onClick={() => location.reload()}>
        Try again
      </Button>
    </main>,
  ),
);
