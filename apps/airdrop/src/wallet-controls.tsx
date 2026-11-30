import { useEffect, useRef } from "react";
import { useWallet } from "@thruputchain/react";
import { ChevronRightIcon, LogOutIcon, XIcon } from "lucide-react";
import { toast } from "sonner";
import { WalletProviderError } from "@thruputchain/client/provider";

/** Show wallet failures as toasts, so they do not change the header layout. */
function useWalletToasts() {
  const { error, status } = useWallet();
  useEffect(() => {
    if (!error) return;
    // 4001: the user closed the wallet popup. 4901: the wallet is on another
    // network, which the wrong-network warning below already explains.
    if (
      error instanceof WalletProviderError &&
      (error.code === 4001 || error.code === 4901)
    )
      return;
    toast.error(error.message, { id: "wallet-error" });
  }, [error]);
  useEffect(() => {
    if (status !== "wrongNetwork") return;
    // Keep the warning until the wallet changes network or disconnects.
    toast.warning("Select this app's network in your wallet.", {
      id: "wallet-network",
      duration: Infinity,
    });
    return () => void toast.dismiss("wallet-network");
  }, [status]);
}

export function WalletControls() {
  useWalletToasts();
  const wallet = useWallet();
  const dialog = useRef<HTMLDialogElement>(null);
  const address = wallet.address;
  const busy =
    wallet.status === "connecting" || wallet.status === "disconnecting";

  function connect(providerId?: string) {
    dialog.current?.close();
    if (providerId) wallet.selectProvider(providerId);
    void wallet.connect();
  }

  return (
    <section aria-label="Wallet" className="wallet">
      {wallet.status === "connected" || wallet.status === "wrongNetwork" ? (
        <button
          className="wallet-button"
          type="button"
          aria-label="Disconnect"
          title={`Disconnect ${address}`}
          disabled={busy}
          onClick={() => void wallet.disconnect()}
        >
          {address?.slice(0, 6)}...{address?.slice(-4)}
          <LogOutIcon aria-hidden="true" size={16} />
        </button>
      ) : (
        <button
          type="button"
          className="wallet-button"
          disabled={!wallet.provider || busy}
          // With several wallets installed, ask which one to use.
          onClick={() =>
            wallet.providers.length > 1
              ? dialog.current?.showModal()
              : connect()
          }
        >
          {wallet.status === "connecting" ? "Connecting…" : "Connect wallet"}
        </button>
      )}
      <dialog
        ref={dialog}
        className="wallet-dialog"
        aria-labelledby="wallet-dialog-title"
        // A click on the backdrop targets the dialog itself.
        onClick={(event) => {
          if (event.target === event.currentTarget) dialog.current?.close();
        }}
      >
        <div className="dialog-heading">
          <h2 id="wallet-dialog-title">Connect a wallet</h2>
          <button
            type="button"
            className="secondary icon-button"
            aria-label="Close"
            onClick={() => dialog.current?.close()}
          >
            <XIcon aria-hidden="true" size={16} />
          </button>
        </div>
        <p className="muted">Choose the wallet to use with this app.</p>
        <ul>
          {wallet.providers.map((provider) => (
            <li key={provider.info.id}>
              <button
                type="button"
                className="secondary"
                onClick={() => connect(provider.info.id)}
              >
                {provider.info.name}
                <ChevronRightIcon aria-hidden="true" size={16} />
              </button>
            </li>
          ))}
        </ul>
      </dialog>
      {wallet.session && wallet.session.accounts.length > 1 ? (
        <select
          name="account"
          aria-label="Wallet account"
          value={address ?? ""}
          onChange={(e) => wallet.selectAccount(e.target.value)}
        >
          {wallet.session.accounts.map((a) => (
            <option key={a.address} value={a.address}>
              {a.address}
            </option>
          ))}
        </select>
      ) : null}
    </section>
  );
}
