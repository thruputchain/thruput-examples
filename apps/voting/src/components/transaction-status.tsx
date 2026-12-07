import { CheckCircle2Icon, LoaderCircleIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import type { Transaction } from "../transactions/use-transaction";

export function TransactionStatus({
  transaction: tx,
}: {
  transaction: Transaction;
}) {
  if (!tx.pending && !tx.message && !tx.busy)
    return tx.completed ? (
      <Alert role="status" className="text-success">
        <CheckCircle2Icon />
        <AlertTitle>{tx.completed} confirmed.</AlertTitle>
      </Alert>
    ) : null;
  return (
    <Alert role="region" aria-label="Transaction status" aria-live="polite">
      {tx.pending || tx.busy ? (
        <LoaderCircleIcon className="animate-spin" />
      ) : null}
      {tx.pending ? (
        <>
          <AlertTitle>{tx.pending.label}</AlertTitle>
          <AlertDescription className="flex flex-col items-start gap-3">
            <p>
              {tx.waitTimedOut
                ? "No receipt yet. The transaction can still commit, so do not send it again."
                : "Waiting for confirmation…"}
            </p>
            <p className="font-mono break-all">{tx.pending.hash}</p>
            <div className="flex flex-wrap gap-2">
              <Button variant="outline" onClick={() => void tx.checkAgain()}>
                Check again
              </Button>
              {tx.unknownOutcome ? (
                <Button variant="outline" onClick={tx.forgetUnknown}>
                  Forget this transaction
                </Button>
              ) : null}
            </div>
          </AlertDescription>
        </>
      ) : tx.busy ? (
        <AlertTitle>Approve the transaction in your wallet.</AlertTitle>
      ) : null}
      {tx.message ? (
        <AlertDescription role="alert" className="text-destructive">
          {tx.message}
        </AlertDescription>
      ) : null}
    </Alert>
  );
}
