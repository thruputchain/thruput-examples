import { useQuery } from "@tanstack/react-query";
import { useBalance, useClient, useWallet } from "@thruputchain/react";
import { addressFromBase58, formatUnits, toBase58 } from "@thruputchain/client";
import { ERC20 } from "@thruputchain/client/contracts";
import { ArrowRightIcon, CopyIcon } from "lucide-react";
import { toast } from "sonner";
import { AppHeader } from "@/components/app-header";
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
  WalletControls,
  WalletInstallBanner,
} from "@/components/wallet-controls";
import { Airdrop } from "./contracts/generated/airdrop";
import { useClaim, type Status } from "./claim";
import type { PublicConfig } from "../shared/config";

export function App({ config }: { config: PublicConfig }) {
  const client = useClient();
  const wallet = useWallet();
  const claim = useClaim(config);
  const contract = addressFromBase58(config.address);
  const state = useQuery({
    queryKey: ["airdrop", config.address, wallet.address],
    refetchInterval: 10_000,
    queryFn: async () => {
      const anchor = await client.getBlockByHeight({
        blockHeight: BigInt(config.anchorHeight),
      });
      if (!anchor || toBase58(anchor.blockHash) !== config.anchorHash)
        throw new Error("Chain checkpoint changed. Update the deployment.");
      const options = { client, address: contract };
      const definition = (await Airdrop.v0_1.config.view(options)).value;
      if (
        definition.rewards.length !== config.tokens.length ||
        definition.rewards.some(
          (r, i) =>
            toBase58(r.token) !== config.tokens[i]!.address ||
            String(r.amount) !== config.tokens[i]!.claimAmount,
        )
      )
        throw new Error(
          "Token configuration does not match the deployed airdrop.",
        );
      const balances = await Promise.all(
        config.tokens.map((t) =>
          ERC20.v0_1.getBalanceOf.view({
            client,
            address: addressFromBase58(t.address),
            args: { addr: contract },
          }),
        ),
      );
      const funded = balances.every(
        (b, i) => b.value >= BigInt(config.tokens[i]!.claimAmount),
      );
      if (!wallet.address)
        return {
          eligible: false,
          claimed: false,
          funded,
        };
      const args = { address: addressFromBase58(wallet.address) };
      const [eligible, claimed] = await Promise.all([
        Airdrop.v0_1.eligible.view({ ...options, args }),
        Airdrop.v0_1.hasClaimed.view({ ...options, args }),
      ]);
      return {
        eligible: eligible.value,
        claimed: claimed.value,
        funded,
      };
    },
  });
  // A claim needs native tokens for gas capacity. Poll, so the button turns
  // on soon after the user requests tokens in the wallet.
  const native = useBalance({ query: { refetchInterval: 5_000 } });
  const connected = wallet.status === "connected";
  const noNativeTokens = connected && native.data?.rawBalance === 0n;
  const status = claimStatus();

  /** The one message under the claim button, most important first. */
  function claimStatus(): Status | null {
    if (state.error) return { tone: "error", text: state.error.message };
    if (claim.error) return { tone: "error", text: claim.error };
    if (claim.message) return claim.message;
    // A pending claim shows its own block; the hints below do not apply.
    if (claim.pending) return null;
    if (state.data?.claimed)
      return { tone: "success", text: "Airdrop claimed." };
    if (!wallet.provider)
      return { tone: "info", text: "Install Thruput Freighter to claim." };
    if (!connected)
      return { tone: "info", text: "Connect your wallet to claim." };
    if (state.data && !state.data.eligible)
      return {
        tone: "warning",
        text: "This airdrop is limited to an allowlist, and this address is not on it.",
      };
    if (state.data && !state.data.funded)
      return { tone: "warning", text: "This airdrop has run out of tokens." };
    if (noNativeTokens)
      return {
        tone: "warning",
        text: "Your wallet needs native tokens to claim. Request test tokens in your wallet.",
      };
    return null;
  }

  return (
    <div className="min-h-svh">
      <WalletInstallBanner />
      <AppHeader
        product="Airdrop"
        homeHref={import.meta.env.BASE_URL}
        actions={<WalletControls />}
      />
      <main className="mx-auto flex w-full max-w-3xl flex-col gap-6 px-4 py-10 sm:px-6 sm:py-14">
        <div>
          <h1 className="app-page-title">Token Airdrop</h1>
          <p className="mt-2 text-muted-foreground">
            Claim one of each test token below. Each wallet can claim once, and
            the tokens have no monetary value.
          </p>
        </div>
        <ul className="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-3">
          {config.tokens.map((token) => (
            <li key={token.address}>
              <Card size="sm">
                <CardHeader>
                  <CardTitle>{token.symbol}</CardTitle>
                  <CardDescription>{token.name}</CardDescription>
                </CardHeader>
                <CardContent className="font-mono text-xl tabular-nums">
                  {formatUnits(BigInt(token.claimAmount), token.decimals)}
                </CardContent>
                <CardFooter className="justify-between gap-2">
                  <span
                    className="font-mono text-xs text-muted-foreground"
                    title={token.address}
                  >
                    {token.address.slice(0, 6)}...{token.address.slice(-4)}
                  </span>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    aria-label={`Copy ${token.symbol} address`}
                    title="Copy address"
                    onClick={() => void copyAddress(token)}
                  >
                    <CopyIcon aria-hidden="true" />
                  </Button>
                </CardFooter>
              </Card>
            </li>
          ))}
        </ul>
        <div className="flex flex-col gap-3">
          <Button
            className="w-full"
            disabled={
              !connected ||
              claim.blocked ||
              noNativeTokens ||
              !state.data?.eligible ||
              state.data.claimed ||
              !state.data.funded ||
              state.isError
            }
            onClick={() => void claim.send()}
          >
            {claim.busy
              ? "Confirm in your wallet…"
              : state.data?.claimed
                ? "Already claimed"
                : "Claim airdrop"}
            <ArrowRightIcon aria-hidden="true" data-icon="inline-end" />
          </Button>
          {/* One place for every message, so the page does not jump. */}
          <div className="min-h-12 text-sm">
            {claim.pending ? (
              <Alert role="status">
                <AlertTitle>
                  {claim.waitTimedOut
                    ? "No receipt yet. The claim can still commit, so do not sign a new one."
                    : "Waiting for your claim. A reload keeps watching it."}
                </AlertTitle>
                <AlertDescription className="flex flex-col items-start gap-3">
                  <span className="font-mono break-all">
                    Transaction: {claim.pending.hash}
                  </span>
                  {status && (
                    <span
                      role={status.tone === "error" ? "alert" : undefined}
                      className={tones[status.tone]}
                    >
                      {status.text}
                    </span>
                  )}
                  <span className="flex flex-wrap gap-2">
                    <Button
                      variant="outline"
                      onClick={() => void claim.checkAgain()}
                    >
                      Check again
                    </Button>
                    {claim.unknownOutcome && (
                      <Button variant="outline" onClick={claim.forgetUnknown}>
                        Forget this transaction
                      </Button>
                    )}
                  </span>
                </AlertDescription>
              </Alert>
            ) : (
              status && (
                <p
                  role={status.tone === "error" ? "alert" : "status"}
                  className={tones[status.tone]}
                >
                  {status.text}
                  {status.tone === "success" && (
                    <>
                      {" "}
                      <a
                        className="text-foreground underline underline-offset-4"
                        href={config.swapUrl}
                      >
                        Trade them in Swap
                      </a>
                    </>
                  )}
                </p>
              )
            )}
          </div>
        </div>
      </main>
      <footer className="mx-auto flex w-full max-w-3xl justify-between gap-4 border-t px-4 py-6 text-xs text-muted-foreground sm:px-6">
        Test tokens. Real transactions.
        <a href="https://www.thruput.network/docs/">Read the docs ↗</a>
      </footer>
    </div>
  );
}

/** The text color for each message tone. */
const tones: Record<Status["tone"], string> = {
  info: "text-muted-foreground",
  success: "text-success",
  warning: "text-warning",
  error: "text-destructive",
};

/** Copy a token address, for example to add the token to a wallet. */
async function copyAddress(token: { symbol: string; address: string }) {
  try {
    await navigator.clipboard.writeText(token.address);
    toast.success(`Copied the ${token.symbol} address.`);
  } catch {
    toast.error("Could not copy the address.");
  }
}
