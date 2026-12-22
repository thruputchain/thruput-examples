import { useState } from "react";
import { LoaderCircle } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { useClient, useWalletClient } from "@thruputchain/react";
import {
  addressFromBase58,
  prepareContractDeployment,
  toBase58,
} from "@thruputchain/client";
import { parseSignedTransactionHex } from "@thruputchain/client/provider";
import { ERC20 } from "@thruputchain/client/contracts";
import { NATIVE_TOKEN_ADDRESS } from "@thruputchain/protocol";
import { PageHeader } from "./components/app-shell";
import { Button } from "./components/ui/button";
import { Field, FieldGroup, FieldLabel } from "./components/ui/field";
import { Input } from "./components/ui/input";
import { Textarea } from "./components/ui/textarea";
import { artifact } from "./contracts/read";
import {
  deploymentGas,
  market,
  tokens,
  gasLimit,
  funding,
} from "./contracts/market";
import { writeRecord } from "./transactions/saved-record";
import { userErrorMessage } from "./lib/errors";

export function CreateMarket({
  account,
  pendingKey,
  pending,
  blocked,
}: {
  account: string;
  pendingKey: string;
  pending: boolean;
  blocked: boolean;
}) {
  const client = useClient();
  const wallet = useWalletClient();
  const [question, setQuestion] = useState("");
  const [duration, setDuration] = useState("120");
  const [period, setPeriod] = useState("120");
  const [dates, setDates] = useState(false);
  const [endDate, setEndDate] = useState("");
  const [resolveDate, setResolveDate] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const reserve = useQuery({
    queryKey: ["funding"],
    queryFn: () => funding(client, artifact.length),
  });
  const balance = useQuery({
    queryKey: ["free-balance", account],
    queryFn: async () => {
      const caller = addressFromBase58(account);
      const { value } = await ERC20.v0_1.getBalanceOf.view({
        client,
        address: NATIVE_TOKEN_ADDRESS,
        caller,
        args: { addr: caller },
      });
      return value;
    },
    refetchInterval: 5000,
  });
  // The compute limit is a scheduling requirement, not an extra fee.
  const required =
    reserve.data && reserve.data > deploymentGas ? reserve.data : deploymentGas;
  const insufficient = balance.data !== undefined && balance.data < required;
  const bytes = new TextEncoder().encode(question.trim()).length;
  const fields = [
    ["Trading duration (blocks)", duration, setDuration],
    ["Resolution period after close (blocks)", period, setPeriod],
  ] as const;
  async function submit() {
    if (!wallet || !reserve.data || blocked || busy || insufficient) return;
    setBusy(true);
    setError("");
    try {
      const [{ blockHeight }, latest] = await Promise.all([
        client.getChainTip(),
        balance.refetch({ throwOnError: true }),
      ]);
      if (latest.data === undefined || latest.data < required) return;
      let close: bigint;
      let deadline: bigint;
      if (dates) {
        const span = blockHeight > 30n ? 30n : blockHeight - 1n;
        const [latest, earlier] =
          span > 0n
            ? await Promise.all([
                client.getBlockByHeight({ blockHeight }),
                client.getBlockByHeight({ blockHeight: blockHeight - span }),
              ])
            : [];
        if (
          !latest ||
          !earlier ||
          latest.blockTimepoint <= earlier.blockTimepoint
        )
          throw new Error("Cannot estimate block speed. Use blocks instead.");
        const ms =
          Number(latest.blockTimepoint - earlier.blockTimepoint) /
          1e6 /
          Number(span);
        const now = Date.now();
        const heightAt = (date: string) =>
          blockHeight + BigInt(Math.ceil((Date.parse(date + "Z") - now) / ms));
        close = heightAt(endDate);
        deadline = heightAt(resolveDate);
        if (
          close <= blockHeight ||
          deadline <= close ||
          deadline > 2n ** 63n - 1n
        )
          throw new Error(
            "Choose a future close and a later resolution deadline.",
          );
      } else {
        close = blockHeight + BigInt(duration);
        deadline = close + BigInt(period);
      }
      const resolver = addressFromBase58(account);
      const deployment = prepareContractDeployment({
        deployer: resolver,
        contract: artifact,
      });
      const cfg = {
        question: question.trim(),
        collateral: NATIVE_TOKEN_ADDRESS,
        resolver,
        window_len: close - blockHeight,
        close,
        deadline,
      };
      await wallet.deployContractAndWait(
        deployment,
        {
          amount: reserve.data,
          gasLimit: deploymentGas,
          initializer: market.initialize.invocation(
            deployment.address,
            gasLimit,
            { cfg },
          ),
        },
        {
          onSigned: ({ hash, signedTransaction }) => {
            const expiresAt = String(
              parseSignedTransactionHex(signedTransaction).tx.uniquifier
                .block_expiry_height,
            );
            // The same receipt observer handles deployment and ordinary wallet calls.
            writeRecord(pendingKey, {
              label: "Create market",
              hash,
              expiresAt,
              context: { market: toBase58(deployment.address), create: true },
            });
          },
        },
      );
    } catch (reason) {
      setError(userErrorMessage(reason, "Could not create this market."));
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <PageHeader title="Create market" />
      <form
        className="flex flex-col gap-6 sm:max-w-2xl"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <fieldset disabled={busy || blocked}>
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="question">Question</FieldLabel>
              <Textarea
                className="min-h-28"
                id="question"
                required
                value={question}
                aria-invalid={bytes > 768}
                placeholder="Will the team publish v2 by Friday at 17:00 UTC?"
                onChange={(e) => setQuestion(e.target.value)}
              />
              {bytes > 650 && (
                <span className="text-muted-foreground">
                  {bytes} / 768 bytes
                </span>
              )}
            </Field>
            <div className="flex items-center justify-between">
              <h2 className="font-semibold">Timing</h2>
              <Button
                type="button"
                variant="ghost"
                onClick={() => setDates(!dates)}
              >
                {dates ? "Use block durations" : "Use UTC dates"}
              </Button>
            </div>
            <div className="grid gap-4 sm:grid-cols-2">
              {dates && (
                <>
                  <Field>
                    <FieldLabel htmlFor="end">Trading closes (UTC)</FieldLabel>
                    <Input
                      id="end"
                      type="datetime-local"
                      required
                      value={endDate}
                      onChange={(e) => setEndDate(e.target.value)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="deadline">Resolve by (UTC)</FieldLabel>
                    <Input
                      id="deadline"
                      type="datetime-local"
                      required
                      value={resolveDate}
                      onChange={(e) => setResolveDate(e.target.value)}
                    />
                  </Field>
                  <p className="text-sm text-muted-foreground sm:col-span-2">
                    Dates are estimates from recent blocks. Only the block
                    heights are binding.
                  </p>
                </>
              )}
              {!dates &&
                fields.map(([label, value, change]) => (
                  <Field key={label}>
                    <FieldLabel htmlFor={label}>{label}</FieldLabel>
                    <Input
                      id={label}
                      required
                      inputMode="numeric"
                      pattern="[1-9][0-9]{0,9}"
                      value={value}
                      onChange={(e) => change(e.target.value)}
                    />
                  </Field>
                ))}
            </div>
          </FieldGroup>
        </fieldset>
        <div className="flex flex-col gap-3 text-sm">
          {balance.isError ? (
            <p role="alert">
              Could not check this account’s balance. Check the network.
            </p>
          ) : (
            insufficient && (
              <p role="alert">
                You have {tokens(balance.data!)} native tokens. This account
                needs {tokens(required)}. Connect the funded account to this
                site or request test tokens for this account.
              </p>
            )
          )}
          {(error || reserve.error) && (
            <p role="alert">{error || reserve.error?.message}</p>
          )}
          <Button
            className="self-start"
            aria-busy={busy || pending}
            disabled={
              !bytes ||
              bytes > 768 ||
              !wallet ||
              busy ||
              blocked ||
              balance.data === undefined ||
              balance.isError ||
              insufficient ||
              !reserve.data
            }
          >
            {busy || pending ? (
              <>
                <LoaderCircle
                  aria-hidden
                  className="motion-safe:animate-spin"
                />
                Creating…
              </>
            ) : (
              "Create market"
            )}
          </Button>
        </div>
      </form>
    </>
  );
}
