/**
 * Connect, choose, and disconnect a wallet. Every wallet app keeps an
 * identical copy of this file (scripts/shared-files.test.mjs checks it).
 */
import { useEffect, useState } from "react";
import { ChevronRightIcon, LogOutIcon, WalletIcon } from "lucide-react";
import { toast } from "sonner";
import { useWallet } from "@thruputchain/react";
import { WalletProviderError } from "@thruputchain/client/provider";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

/** Tell the user to install a wallet when the browser has none. */
export function WalletInstallBanner() {
  const { providers } = useWallet();
  if (providers.length) return null;
  return (
    <div
      role="status"
      className="bg-signal px-4 py-2 text-center text-sm text-primary-foreground"
    >
      <a
        href="https://www.thruput.network/docs/tools/wallet-extension/"
        className="underline underline-offset-4"
      >
        Install or enable Thruput Freighter to use this app
      </a>
    </div>
  );
}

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
  const [choosing, setChoosing] = useState(false);
  const busy =
    wallet.status === "connecting" || wallet.status === "disconnecting";
  // A wallet on another network stays connected, so it can still disconnect.
  const address =
    wallet.status === "connected" || wallet.status === "wrongNetwork"
      ? wallet.address
      : null;
  const accounts = wallet.session?.accounts ?? [];

  function connect(providerId?: string) {
    setChoosing(false);
    if (providerId) wallet.selectProvider(providerId);
    void wallet.connect();
  }

  return (
    <section
      aria-label="Wallet connection"
      className="flex min-w-0 items-center gap-2"
    >
      {address && accounts.length > 1 ? (
        <Select value={address} onValueChange={wallet.selectAccount}>
          <SelectTrigger aria-label="Wallet account" className="max-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectGroup>
              {accounts.map((account) => (
                <SelectItem key={account.address} value={account.address}>
                  {account.address.slice(0, 6)}...{account.address.slice(-4)}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      ) : null}
      {address ? (
        <Button
          variant="outline"
          aria-label="Disconnect"
          title={`Disconnect ${address}`}
          disabled={busy}
          onClick={() => void wallet.disconnect()}
        >
          <WalletIcon aria-hidden="true" data-icon="inline-start" />
          {address.slice(0, 6)}...{address.slice(-4)}
          <LogOutIcon aria-hidden="true" data-icon="inline-end" />
        </Button>
      ) : (
        <Button
          variant="outline"
          disabled={!wallet.provider || busy}
          // With several wallets installed, ask which one to use.
          onClick={() =>
            wallet.providers.length > 1 ? setChoosing(true) : connect()
          }
        >
          <WalletIcon aria-hidden="true" data-icon="inline-start" />
          {busy ? "Connecting..." : "Connect wallet"}
        </Button>
      )}
      <Dialog open={choosing} onOpenChange={setChoosing}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Connect a wallet</DialogTitle>
            <DialogDescription>
              Choose the wallet to use with this app.
            </DialogDescription>
          </DialogHeader>
          <ul className="flex flex-col gap-2">
            {wallet.providers.map((provider) => (
              <li key={provider.info.id}>
                <Button
                  variant="outline"
                  className="w-full justify-between"
                  onClick={() => connect(provider.info.id)}
                >
                  {provider.info.name}
                  <ChevronRightIcon aria-hidden="true" data-icon="inline-end" />
                </Button>
              </li>
            ))}
          </ul>
        </DialogContent>
      </Dialog>
    </section>
  );
}
