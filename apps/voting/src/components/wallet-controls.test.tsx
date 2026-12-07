// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  createThruputClient,
  defineCluster,
  Ed25519Signer,
  hashFromBase58,
  MockTransport,
  toBase58,
} from "@thruputchain/client";
import {
  registerWalletProvider,
  type WalletProvider as Provider,
  type WalletSession,
} from "@thruputchain/client/provider";
import { createPubkeyAccount } from "@thruputchain/client/wallet";
import { networkHash } from "@thruputchain/protocol";
import { WalletProvider } from "@thruputchain/react";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { Toaster } from "./ui/sonner";
import { WalletControls } from "./wallet-controls";

const network = toBase58(new Uint8Array(32).fill(0xab));
const signer = new Ed25519Signer(new Uint8Array(32).fill(1));
const account = createPubkeyAccount({ signer, nonce: 1n });
const walletAccount = {
  address: toBase58(account.address),
  publicKey: toBase58(signer.publicKey.ed25519),
  nonce: "1",
};
const unregister: (() => void)[] = [];

beforeAll(() => {
  // jsdom has no media queries or modal dialogs.
  window.matchMedia ??= (query: string) =>
    ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent: () => false,
    }) satisfies MediaQueryList;
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.open = false;
  };
});
afterEach(() => {
  cleanup();
  unregister.splice(0).forEach((done) => done());
});

function addWallet(id: string, name: string) {
  let session: WalletSession = {
    networkHash: network,
    accounts: [walletAccount],
  };
  const listeners = new Set<(value: WalletSession) => void>();
  const request = vi.fn<Provider["request"]>(async () => session);
  unregister.push(
    registerWalletProvider({
      info: { id, name, version: "2.0.0" },
      request,
      on(_event, listener) {
        listeners.add(listener);
        return () => void listeners.delete(listener);
      },
    }),
  );
  return {
    request,
    change(next: WalletSession) {
      session = next;
      listeners.forEach((listener) => listener(next));
    },
  };
}

async function renderControls() {
  const transport = new MockTransport();
  const client = await createThruputClient({
    cluster: defineCluster({
      networkHash: networkHash(hashFromBase58(network)),
      capabilities: [] as const,
    }),
    transport: {
      request: (method, params) =>
        method === "getNetworkInfo"
          ? Promise.resolve({ networkHash: network } as never)
          : transport.request(method, params),
    },
  });
  render(
    <WalletProvider client={client}>
      <WalletControls />
      <Toaster />
    </WalletProvider>,
  );
  return userEvent.setup();
}

it("asks which wallet to connect when several are installed", async () => {
  const first = addWallet("first", "First Wallet");
  const second = addWallet("second", "Second Wallet");
  const user = await renderControls();
  await user.click(screen.getByRole("button", { name: "Connect wallet" }));
  await user.click(screen.getByRole("button", { name: "Second Wallet" }));
  await screen.findByRole("button", { name: "Disconnect" });
  expect(second.request).toHaveBeenCalled();
  expect(first.request).not.toHaveBeenCalled();
});

it("shows a wrong network as one toast", async () => {
  const wallet = addWallet("only", "Only Wallet");
  const user = await renderControls();
  await user.click(screen.getByRole("button", { name: "Connect wallet" }));
  await act(async () =>
    wallet.change({
      networkHash: toBase58(new Uint8Array(32).fill(0xcd)),
      accounts: [walletAccount],
    }),
  );
  await screen.findByText("Select this app's network in your wallet.");
  expect(screen.queryByText(/does not match/)).toBeNull();
});
