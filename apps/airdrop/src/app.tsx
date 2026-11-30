import { useQuery } from "@tanstack/react-query";
import { useBalance, useClient, useWallet } from "@thruputchain/react";
import { addressFromBase58, formatUnits, toBase58 } from "@thruputchain/client";
import { ERC20 } from "@thruputchain/client/contracts";
import { ArrowRight, Copy } from "lucide-react";
import { toast } from "sonner";
import { Airdrop } from "./contracts/generated/airdrop";
import { useClaim, type Status } from "./claim";
import { WalletControls } from "./wallet-controls";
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
    <div className="app">
      <header>
        <a
          className="brand"
          href={import.meta.env.BASE_URL}
          aria-label="Thruput Airdrop homepage"
        >
          <picture>
            <source
              srcSet={`${import.meta.env.BASE_URL}brand/stellar-dark.svg`}
              media="(prefers-color-scheme: dark)"
            />
            <img
              src={`${import.meta.env.BASE_URL}brand/stellar.svg`}
              width="100"
              height="25"
              alt="Stellar"
            />
          </picture>
          <span>Thruput Airdrop</span>
        </a>
        <WalletControls />
      </header>
      <main>
        <h1>Token Airdrop</h1>
        <p className="lede">
          Claim one of each test token below. Each wallet can claim once, and
          the tokens have no monetary value.
        </p>
        <ul className="tokens" role="list">
          {config.tokens.map((token) => (
            <li key={token.address}>
              <div className="token-heading">
                <div className="token-mark" aria-hidden="true">
                  {token.symbol.replace(/^t/, "").slice(0, 1)}
                </div>
                <div>
                  <h2>{token.symbol}</h2>
                  <p>{token.name}</p>
                </div>
              </div>
              <p className="amount">
                {formatUnits(BigInt(token.claimAmount), token.decimals)}
              </p>
              <p className="token-address">
                <span className="hash" title={token.address}>
                  {token.address.slice(0, 6)}...{token.address.slice(-4)}
                </span>
                <button
                  type="button"
                  className="secondary icon-button"
                  aria-label={`Copy ${token.symbol} address`}
                  title="Copy address"
                  onClick={() => void copyAddress(token)}
                >
                  <Copy size={14} aria-hidden="true" />
                </button>
              </p>
            </li>
          ))}
        </ul>
        <button
          className="claim"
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
          <ArrowRight size={18} aria-hidden="true" />
        </button>
        <div className="status">
          {claim.pending ? (
            <div role="status">
              <p>
                {claim.waitTimedOut
                  ? "No receipt yet. The claim can still commit, so do not sign a new one."
                  : "Waiting for your claim. A reload keeps watching it."}
              </p>
              <p className="hash">Transaction: {claim.pending.hash}</p>
              <div className="status-actions">
                <button
                  className="secondary"
                  onClick={() => void claim.checkAgain()}
                >
                  Check again
                </button>
                {claim.unknownOutcome && (
                  <button className="secondary" onClick={claim.forgetUnknown}>
                    Forget this transaction
                  </button>
                )}
              </div>
              {status && (
                <p
                  role={status.tone === "error" ? "alert" : undefined}
                  className={status.tone}
                >
                  {status.text}
                </p>
              )}
            </div>
          ) : (
            status && (
              <p
                role={status.tone === "error" ? "alert" : "status"}
                className={status.tone}
              >
                {status.text}
                {status.tone === "success" && (
                  <>
                    {" "}
                    <a href={config.swapUrl}>Trade them in Swap</a>
                  </>
                )}
              </p>
            )
          )}
        </div>
      </main>
      <footer>
        Test tokens. Real transactions.{" "}
        <a href="https://www.thruput.network/docs/">Read the docs ↗</a>
      </footer>
    </div>
  );
}

/** Copy a token address, for example to add the token to a wallet. */
async function copyAddress(token: { symbol: string; address: string }) {
  try {
    await navigator.clipboard.writeText(token.address);
    toast.success(`Copied the ${token.symbol} address.`);
  } catch {
    toast.error("Could not copy the address.");
  }
}
