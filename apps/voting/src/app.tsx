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
import { AppHeader } from "@/components/app-header";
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
    <>
      <WalletInstallBanner />
      <AppHeader
        product="Voting"
        navigationKey={location.key}
        navigation={
          <>
            <NavLink className="app-nav-link" to="/" end>
              Explore
            </NavLink>
            <NavLink className="app-nav-link" to="/admin">
              My polls
            </NavLink>
          </>
        }
        actions={
          <>
            <Button variant="outline" asChild>
              <Link to="/new">Create poll</Link>
            </Button>
            <WalletControls />
          </>
        }
      />
      <main className="mx-auto flex w-full max-w-5xl flex-col gap-6 px-4 py-10 sm:px-6 sm:py-14">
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
              <div className="flex flex-col items-start gap-4">
                <h1 className="app-page-title">Page not found</h1>
                <Button variant="outline" asChild>
                  <Link to="/">Explore polls</Link>
                </Button>
              </div>
            }
          />
        </Routes>
      </main>
    </>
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
      <div>
        <h1 className="app-page-title">Start with a question</h1>
        <p className="mt-2 text-muted-foreground">
          Save a draft, review it, then open voting for everyone.
        </p>
      </div>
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
