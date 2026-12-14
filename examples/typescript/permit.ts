import { ExampleInit } from "./generated/token.js";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { readFile } from "node:fs/promises";
import {
  createPubkeyAccount,
  createWalletClient,
  Ed25519Signer,
  isThruputError,
  prepareContractDeployment,
  randomNonce,
  returnedToken,
  toBase58,
  type Invocation,
} from "@thruputchain/client";
import {
  Token,
  TokenMint,
  TokenPermit,
  thruput_token_if,
} from "@thruputchain/client/contracts";
import {
  gasAmount,
  networkHash,
  sha256Hash,
  type ContractAddress,
} from "@thruputchain/protocol";
import {
  PermitWallet,
  permit_wallet,
  SignedOp,
  signedOperation,
  thruput_signed_op_if,
} from "./generated/permit_wallet.ts";
import { createLocalClient } from "./local-client.ts";
import { waitForView } from "./wait-for-view.ts";

// Build the artifacts and binding with npm run examples:generate -- permit.
const artifact = (name: string) =>
  readFile(new URL(`../../target/thruput/${name}.rv32a`, import.meta.url));
const [tokenCode, walletCode] = await Promise.all([
  artifact("token"),
  artifact("permit_wallet"),
]);
const callGas = gasAmount(2_000_000n);
const walletGas = gasAmount(10_000_000n);
const wait = { timeoutMs: 60_000 };
const minted = 1_000n;
const granted = 250n;
const drawn = 100n;
const directAmount = 100n;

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
  ExampleInit.v0_1.initialize.invocation(address, callGas, {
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
    invocation: TokenMint.v0_1.mint.invocation(token, callGas, {
      receiver: aliceWallet,
      amount: minted,
    }),
    gasLimit: walletGas,
  },
  wait,
);

// Alice signs requests off chain: each is one operation her wallet runs once.
const signRequest = async (body: permit_wallet.v0_1.WalletRequest) => {
  const tip = await client.getChainTip();
  return signedOperation.sign(alice, {
    network: networkHash(sha256Hash(client.network.networkHash)),
    verifyingContract: aliceWallet,
    blockExpiryHeight: tip.blockHeight + 100n,
    nonce: randomNonce(),
    body,
  });
};
const signPermit = (amount: bigint) =>
  signRequest({
    case: "Permit",
    value: [{ token, spender: spender.account.address, amount }],
  });
const spenderBalance = async (minStateBlockHeight: bigint) => {
  const view = await waitForView(() =>
    Token.v0_1.getBalanceOf.view({
      client,
      address: token,
      args: { addr: spender.account.address },
      minStateBlockHeight,
    }),
  );
  return view.value;
};
const allowance = async (minStateBlockHeight: bigint) => {
  const view = await waitForView(() =>
    Token.v0_1.allowance.view({
      client,
      address: token,
      args: { owner: aliceWallet, spender: spender.account.address },
      minStateBlockHeight,
    }),
  );
  return view.value;
};
const draw = (amount: bigint) =>
  spender.executeAndWait(
    {
      invocation: Token.v0_1.transferFrom.invocation(token, callGas, {
        owner: aliceWallet,
        receiver: spender.account.address,
        amount,
      }),
      gasLimit: walletGas,
    },
    wait,
  );

// The permit: the spender may draw `granted` tokens.
const permit = await signPermit(granted);

// One transaction from the spender's wallet. The first call checks Alice's
// signature and returns a grant token. returnedToken passes that token to the
// second call, which records the allowance. No relayer contract is needed.
const issue = SignedOp.v0_2.executeSignedOp.call({
  address: aliceWallet,
  gasLimit: callGas,
  args: permit,
});
const allow = TokenPermit.v0_1.increaseAllowanceSigned.call({
  address: token,
  gasLimit: callGas,
  args: { grant: returnedToken(issue).as("PermitGrant") },
});
const submitPermit = () =>
  spender.executeCallsAndWait(
    { calls: [issue, allow], gasLimit: walletGas },
    wait,
  );
const { transactionHash: permitHash } = await submitPermit();
console.error(`Permit transaction: ${toBase58(permitHash)}`);

// Draw part of the allowance, as any spender would.
const { receipt } = await draw(drawn);
const balance = await spenderBalance(receipt.blockHeight);
assert.equal(balance, drawn, "The spender drew part of the allowance");
const remaining = await allowance(receipt.blockHeight);
assert.equal(remaining, granted - drawn, "The draw reduced the allowance");

// The wallet consumed the permit's nonce, so the same permit fails with
// AlreadyConsumed, and the whole transaction rolls back: the allowance is
// unchanged.
const replay = await expectAbort(submitPermit());
const refusal = SignedOp.v0_2.executeSignedOp.decodeException(replay.abortData);
assert.ok(
  refusal.kind === "declared" &&
    refusal.value ===
      thruput_signed_op_if.v0_1.error.SignedOpError.AlreadyConsumed,
  "The wallet refused the permit as already consumed",
);
assert.equal(
  await allowance(replay.blockHeight),
  remaining,
  "The replay left the allowance unchanged",
);

// Alice revokes the rest with a signed delete, in the same shape: the wallet
// mints a delete grant, and the token consumes it.
const revoke = SignedOp.v0_2.executeSignedOp.call({
  address: aliceWallet,
  gasLimit: callGas,
  args: await signRequest({
    case: "DeleteAllowance",
    value: [{ token, spender: spender.account.address }],
  }),
});
const remove = TokenPermit.v0_1.deleteAllowanceSigned.call({
  address: token,
  gasLimit: callGas,
  args: { grant: returnedToken(revoke).as("DeleteAllowanceGrant") },
});
const revoked = await spender.executeCallsAndWait(
  { calls: [revoke, remove], gasLimit: walletGas },
  wait,
);
console.error(`Revocation transaction: ${toBase58(revoked.transactionHash)}`);
assert.equal(
  await allowance(revoked.receipt.blockHeight),
  0n,
  "The signed revocation cleared the remaining allowance",
);
// Token checks the allowance before moving funds. Even one token is now too much.
const denied = await expectAbort(draw(1n));
const reason = Token.v0_1.transferFrom.decodeException(denied.abortData);
assert.ok(
  reason.kind === "declared" &&
    reason.value === thruput_token_if.v0_1.error.TokenError.TooLarge,
  "The token refused a draw above the remaining allowance",
);

// A fresh permit can pay the spender directly. Only the named spender can
// call transferFromSigned. It consumes the grant without writing an allowance.
const payment = SignedOp.v0_2.executeSignedOp.call({
  address: aliceWallet,
  gasLimit: callGas,
  args: await signPermit(directAmount),
});
const transfer = TokenPermit.v0_1.transferFromSigned.call({
  address: token,
  gasLimit: callGas,
  args: {
    grant: returnedToken(payment).as("PermitGrant"),
    receiver: spender.account.address,
    amount: directAmount,
  },
});
const paid = await spender.executeCallsAndWait(
  { calls: [payment, transfer], gasLimit: walletGas },
  wait,
);
console.error(`Direct transfer transaction: ${toBase58(paid.transactionHash)}`);
const received = (await spenderBalance(paid.receipt.blockHeight)) - balance;
assert.equal(received, directAmount, "The spender received the direct payment");
assert.equal(
  await allowance(paid.receipt.blockHeight),
  0n,
  "The direct payment left no allowance",
);

console.log(
  JSON.stringify({
    token: toBase58(token),
    aliceWallet: toBase58(aliceWallet),
    spender: toBase58(spender.account.address),
    permitHash: toBase58(permitHash),
    revocationHash: toBase58(revoked.transactionHash),
    transferHash: toBase58(paid.transactionHash),
    drawn: balance.toString(),
    revoked: true,
    transferred: received.toString(),
  }),
);

async function expectAbort(transaction: Promise<unknown>) {
  try {
    await transaction;
  } catch (error) {
    if (!isThruputError(error, "transactionFailed")) throw error;
    const receipt = error.transaction?.receipt;
    if (!receipt || !("abortData" in receipt.execution)) throw error;
    return {
      blockHeight: receipt.blockHeight,
      abortData: receipt.execution.abortData,
    };
  }
  assert.fail("Expected the transaction to abort");
}
