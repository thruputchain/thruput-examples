import { useEffect, useRef } from "react";
import { WalletIcon } from "lucide-react";
import {
  Link,
  NavLink,
  Route,
  Routes,
  useLocation,
  useNavigate,
} from "react-router-dom";
import { useWallet } from "@thruputchain/react";
import { AppShell, PageHeader } from "@/components/app-shell";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  WalletControls,
  WalletInstallBanner,
} from "@/components/wallet-controls";
import type { AppConfig } from "./config";
import {
  useTransaction,
  type Transaction,
} from "./transactions/use-transaction";
import { TransactionStatus } from "./components/transaction-status";
import { PollEditor } from "./components/poll-editor";
import { PollList } from "./pages/poll-list";
import { PollDetail } from "./pages/poll-detail";
import { GAS, methods } from "./contracts/polls";

export function App({ config }: { config: AppConfig }) {
  const transaction = useTransaction(config);
  const location = useLocation();
  return (
    <AppShell
      navigationKey={location.key}
      product="Voting"
      banner={<WalletInstallBanner />}
      navigation={
        <>
          <NavLink className="app-nav-link" to="/" end>
            Explore
          </NavLink>
          <NavLink className="app-nav-link" to="/admin">
            My polls
          </NavLink>
          <NavLink className="app-nav-link" to="/new">
            Create poll
          </NavLink>
        </>
      }
      actions={<WalletControls />}
    >
      <TransactionStatus transaction={transaction} />
      <Routes>
        <Route path="/" element={<PollList config={config} />} />
        <Route
          path="/admin"
          element={<PollList key="admin" config={config} admin />}
        />
        <Route
          path="/new"
          element={<CreatePoll config={config} transaction={transaction} />}
        />
        <Route
          path="/polls/:id"
          element={<PollDetail config={config} transaction={transaction} />}
        />
        <Route
          path="*"
          element={
            <PageHeader
              title="Page not found"
              actions={
                <Button variant="outline" asChild>
                  <Link to="/">Explore polls</Link>
                </Button>
              }
            />
          }
        />
      </Routes>
    </AppShell>
  );
}

export function CreatePoll({
  config,
  transaction: tx,
}: {
  config: AppConfig;
  transaction: Transaction;
}) {
  const wallet = useWallet();
  const navigate = useNavigate();
  // Only a poll sent from this page moves on to Manage polls. A confirmation
  // from an earlier visit is just cleared.
  const sentHere = useRef(false);
  useEffect(() => {
    if (tx.completed !== "Create poll") return;
    tx.dismissConfirmation();
    if (sentHere.current) navigate("/admin");
  }, [tx.completed, navigate]);
  return (
    <>
      <PageHeader
        title="Start with a question"
        description="Save a draft, review it, then open voting for everyone."
      />
      {wallet.status !== "connected" ? (
        <Alert>
          <WalletIcon />
          <AlertTitle>Connect your wallet to create a poll</AlertTitle>
          <AlertDescription>Your wallet will be its admin.</AlertDescription>
        </Alert>
      ) : null}
      <PollEditor
        initial={{
          title: "",
          description: "",
          questions: [{ title: "", options: ["", ""] }],
        }}
        disabled={wallet.status !== "connected" || tx.blocked}
        onSave={(definition) => {
          sentHere.current = true;
          return tx.send(
            "Create poll",
            methods.createPoll.invocation(config.address, GAS, { definition }),
          );
        }}
      />
    </>
  );
}
