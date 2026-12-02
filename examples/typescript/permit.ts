import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { readFile } from "node:fs/promises";
import {
  createPubkeyAccount,
  createWalletClient,
  defineSignedOperation,
  Ed25519Signer,
  isThruputError,
  prepareContractDeployment,
  randomNonce,
  returnedToken,
  toBase58,
  type Invocation,
} from "@thruputchain/client";
import { ERC20, ERC20Permit, SignedOp } from "@thruputchain/client/contracts";
import {
  gasAmount,
  networkHash,
  sha256Hash,
  type ContractAddress,
} from "@thruputchain/protocol";
import {
  PermitWallet,
  spec as permitWalletSpec,
} from "./generated/permit_wallet.ts";
import { createLocalClient } from "./local-client.ts";
import { waitForView } from "./wait-for-view.ts";

// Build these artifacts and the binding together with npm run examples:generate.
const artifact = (name: string) =>
  readFile(new URL(`../../target/thruput/${name}.rv32a`, import.meta.url));
const [tokenCode, walletCode] = await Promise.all([
  artifact("erc20"),
  artifact("permit_wallet"),
]);
const callGas = gasAmount(2_000_000n);
const walletGas = gasAmount(10_000_000n);
const wait = { timeoutMs: 60_000 };
const minted = 1_000n;
const granted = 250n;

const client = await createLocalClient();
// Alice owns the tokens. Her key only signs off chain; she sends no transaction.
const alice = new Ed25519Signer(randomBytes(32));
// The admin deploys the contracts. The spender submits Alice's permit and uses it.
const admin = createWalletClient({
  client,
  account: createPubkeyAccount({ signer: new Ed25519Signer(randomBytes(32)) }),
});
const spender = createWalletClient({
  client,
  account: createPubkeyAccount({ signer: new Ed25519Signer(randomBytes(32)) }),
});
await Promise.all([admin.requestAirdrop(), spender.requestAirdrop()]);

// Deploy the token, and Alice's wallet, which accepts her key.
async function deploy(
  contract: Uint8Array,
  initialize: (address: ContractAddress) => Invocation,
) {
  const deployment = prepareContractDeployment({
    deployer: admin.account.address,
    contract,
  });
  const { address } = await admin.deployContractAndWait(
    deployment,
    {
      gasLimit: walletGas,
      amount: 10_000_000n, // 1 test native token for the contract's storage reserve.
      initializer: initialize(deployment.address),
    },
    wait,
  );
  return address;
}
const token = await deploy(tokenCode, (address) =>
  ERC20.v0_1.initialize.invocation(address, callGas, {
    administrator: admin.account.address,
  }),
);
const aliceWallet = await deploy(walletCode, (address) =>
  PermitWallet.v0_1.initialize.invocation(address, callGas, {
    administrator: admin.account.address,
    owner: alice.publicKey.ed25519,
  }),
);
await admin.executeAndWait(
  {
    invocation: ERC20.v0_1.mint.invocation(token, callGas, {
      receiver: aliceWallet,
      amount: minted,
    }),
    gasLimit: walletGas,
  },
  wait,
);

// Alice signs a permit off chain: the spender may draw `granted` tokens.
const tip = await client.getChainTip();
const permit = await defineSignedOperation({
  typeName: "WalletRequest",
  typeDefs: permitWalletSpec.type_defs,
}).sign(alice, {
  network: networkHash(sha256Hash(client.network.networkHash)),
  verifyingContract: aliceWallet,
  blockExpiryHeight: tip.blockHeight + 100n,
  nonce: randomNonce(),
  body: {
    case: "Permit",
    value: [{ token, spender: spender.account.address, amount: granted }],
  },
});

// One transaction from the spender's wallet. The first call checks Alice's
// signature and returns a grant token. returnedToken passes that token to the
// second call, which records the allowance. No relayer contract is needed.
const issue = SignedOp.v0_1.executeSignedOp.call({
  address: aliceWallet,
  gasLimit: callGas,
  args: permit,
});
const allow = ERC20Permit.v0_1.increaseAllowanceSigned.call({
  address: token,
  gasLimit: callGas,
  args: { grant: returnedToken(issue) },
});
const { transactionHash } = await spender.executeCallsAndWait(
  { calls: [issue, allow], gasLimit: walletGas },
  wait,
);
console.error(`Permit transaction: ${toBase58(transactionHash)}`);

// Draw on the allowance, as any spender would.
const { receipt } = await spender.executeAndWait(
  {
    invocation: ERC20.v0_1.transferFrom.invocation(token, callGas, {
      owner: aliceWallet,
      receiver: spender.account.address,
      amount: granted,
    }),
    gasLimit: walletGas,
  },
  wait,
);
const balance = await waitForView(() =>
  ERC20.v0_1.getBalanceOf.view({
    client,
    address: token,
    args: { addr: spender.account.address },
    minStateBlockHeight: receipt.blockHeight,
  }),
);
assert.equal(balance.value, granted, "The spender drew the permitted amount");

// The wallet consumed the permit's nonce, so the same permit fails, and the
// whole transaction rolls back.
await assert.rejects(
  spender.executeCallsAndWait(
    { calls: [issue, allow], gasLimit: walletGas },
    wait,
  ),
  (error) => isThruputError(error, "transactionFailed"),
);

console.log(
  JSON.stringify({
    token: toBase58(token),
    aliceWallet: toBase58(aliceWallet),
    spender: toBase58(spender.account.address),
    drawn: balance.value.toString(),
  }),
);
