import { Navigate, Route, Routes } from "react-router-dom";
import { useWallet } from "@thruputchain/react";
import type { AppConfig } from "@/config";
import { CreatePoolPage } from "@/pools/create-pool-page";
import { PoolListPage } from "@/pools/pool-list-page";
import { PoolPage } from "@/pools/pool-page";
import { QueuedRequestProvider } from "@/transactions/queued-request-provider";
import { PageHeader } from "@/components/app-shell";

export function AppRoutes({ config }: { config: AppConfig }) {
  const wallet = useWallet();
  const connected = wallet.status === "connected";
  // Each account has its own saved requests, so remount on account changes.
  const account = wallet.address ?? "read-only";
  return (
    <QueuedRequestProvider key={account} config={config}>
      <Routes>
        <Route path="/" element={<Navigate to="/pools" replace />} />
        <Route path="/pools" element={<PoolListPage config={config} />} />
        <Route
          path="/pools/new"
          element={
            connected ? (
              <CreatePoolPage key={account} config={config} />
            ) : (
              <ConnectPrompt />
            )
          }
        />
        <Route
          path="/pools/:token0/:token1"
          element={<PoolPage key={account} config={config} />}
        />
        <Route path="*" element={<Navigate to="/pools" replace />} />
      </Routes>
    </QueuedRequestProvider>
  );
}

function ConnectPrompt() {
  return (
    <PageHeader
      title="Connect your wallet"
      description="Connect a wallet above to create this pool. Your token selection is kept in the link."
    />
  );
}
