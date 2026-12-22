import { randomBytes } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import {
  createWalletClient,
  createPubkeyAccount,
  Ed25519Signer,
  toBase58,
} from "@thruputchain/client";
import { ERC20 } from "@thruputchain/client/contracts";
import {
  NATIVE_TOKEN_ADDRESS as native,
  gasAmount,
} from "@thruputchain/protocol";
import { createLocalClient } from "../../../examples/typescript/local-client.ts";
import { gasLimit } from "../src/contracts/market";

const client = await createLocalClient();
const network = toBase58(client.network.networkHash);
const rpc = process.env.THRUPUT_RPC_URL ?? "http://127.0.0.1:9545";
const config = `VITE_THRUPUT_NETWORK_ID=${network}\nTHRUPUT_RPC_URL=${rpc}\n`;
const previous = await readFile(".env.local", "utf8").catch((error) => {
  if (error.code !== "ENOENT") throw error;
  return null;
});
if (previous !== null && previous !== config)
  throw new Error(
    "Preserve the existing .env.local and move it before changing networks.",
  );
const account = createPubkeyAccount({
  signer: new Ed25519Signer(randomBytes(32)),
});
const balance = await ERC20.v0_1.getBalanceOf.view({
  client,
  address: native,
  caller: account.address,
  args: { addr: native },
});
// A fresh node needs a reserve for native allowance rows.
if (balance.value < 1_000_000n) {
  const wallet = createWalletClient({ client, account });
  await wallet.requestAirdrop();
  const result = await wallet.executeAndWait({
    invocation: ERC20.v0_1.transfer.invocation(native, gasLimit, {
      receiver: native,
      amount: 10_000_000n,
    }),
    gasLimit: gasAmount(3_000_000n),
  });
  console.log("Native reserve transaction:", toBase58(result.transactionHash));
}
if (previous === null) await writeFile(".env.local", config, { flag: "wx" });
