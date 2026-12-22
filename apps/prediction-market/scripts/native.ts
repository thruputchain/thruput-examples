import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { withLocalScenario } from "@thruputchain/testkit";
import { prepareContractDeployment } from "@thruputchain/client";
import { NATIVE_TOKEN_ADDRESS as native } from "@thruputchain/protocol";
import { ERC20 } from "@thruputchain/client/contracts";
import {
  bid,
  clearGas,
  deploymentGas,
  funding,
  gasLimit,
  market,
  share,
  events,
} from "../src/contracts/market";

const contract = await readFile(
  new URL("../src/contracts/generated/market.b64", import.meta.url),
  "utf8",
).then((s) => Buffer.from(s, "base64"));
const funds = { initialStorageTokens: 1_000_000_000n };
await withLocalScenario(
  {
    seed: "market",
    accounts: { alice: funds, bob: funds },
    ramDatabaseBytes: 1024 ** 3,
  },
  async (scenario) => {
    const { client } = scenario;
    const alice = scenario.actor("alice"),
      bob = scenario.actor("bob");
    const resolver = alice.account.address;
    await alice.call([
      ERC20.v0_1.transfer.call({
        address: native,
        gasLimit,
        args: { receiver: native, amount: 10_000_000n },
      }),
    ]);
    const deployment = prepareContractDeployment({
      deployer: resolver,
      contract,
    });
    const { address } = deployment;
    const close = (await client.getChainTip()).blockHeight + 12n;
    const amount = await funding(client, contract.length);
    await alice.wallet.deployContractAndWait(deployment, {
      gasLimit: deploymentGas,
      amount,
      initializer: market.initialize.invocation(address, gasLimit, {
        cfg: {
          question: "Heads?",
          resolver,
          collateral: native,
          close,
          deadline: close + 20n,
          window_len: 6n,
        },
      }),
    });
    const balance = async (addr = address) =>
      (
        await ERC20.v0_1.getBalanceOf.view({
          client,
          address: native,
          caller: resolver,
          args: { addr },
        })
      ).value;
    console.log("Funding and initial free balance", amount, await balance());
    const submit = async (
      actor: typeof alice,
      side: 1n | 2n,
      limit: bigint,
      quantity: bigint,
      expectedBatch = 0n,
    ) => {
      const { receipt } = await actor.call(
        bid(address, {
          expectedBatch,
          side,
          limit,
          quantity: quantity * share,
        }),
      );
      return events.Submitted.allFromReceipt(receipt, { address })[0]!.topics
        .id;
    };
    const cancelled = await submit(alice, 1n, 50n, 1n);
    await alice.call([
      market.cancel.call({ address, gasLimit, args: { id: cancelled } }),
    ]);
    const a = await submit(alice, 1n, 62n, 10n);
    const b = await submit(bob, 2n, 43n, 6n);
    await client.dev_produceBlocks({ count: 2 });
    const lone = await submit(alice, 1n, 12n, 1n, 1n);
    await bob.call([
      market.clear.call({ address, gasLimit: clearGas, args: { batch: 0n } }),
    ]);
    const settle = async (id: typeof a) => {
      const { receipt } = await bob.call([
        market.settle.call({ address, gasLimit, args: { id } }),
      ]);
      return events.Settled.allFromReceipt(receipt, { address })[0]!.fields
        .settlement;
    };
    assert.equal((await settle(a)).refund, 24800000n);
    await client.dev_produceBlocks({ count: 2 });
    await alice.call([
      market.clear.call({ address, gasLimit: clearGas, args: { batch: 1n } }),
    ]);
    assert.equal((await settle(lone)).refund, 1_200_000n);
    await alice.call([
      market.resolve.call({ address, gasLimit, args: { outcome: 1n } }),
    ]);
    const before = await balance();
    const redeemed = await alice.call([
      market.redeem.call({ address, gasLimit }),
    ]);
    assert.equal(
      events.Redeemed.allFromReceipt(redeemed.receipt, { address })[0]!.fields
        .payout,
      60_000_000n,
    );
    assert.equal((await settle(b)).refund, 3000000n);
    await bob.call([market.redeem.call({ address, gasLimit })]);
    console.log(
      "Before redemption and after late settlement",
      before,
      await balance(),
    );
    assert.ok((await balance()) > 9_000_000n);

    const silent = prepareContractDeployment({ deployer: resolver, contract });
    // Fill distinct depth rows with small orders before the two matching bids.
    const levels = 30n;
    const end = (await client.getChainTip()).blockHeight + levels + 4n;
    await alice.wallet.deployContractAndWait(silent, {
      gasLimit: deploymentGas,
      amount,
      initializer: market.initialize.invocation(silent.address, gasLimit, {
        cfg: {
          question: "Unresolved?",
          resolver,
          collateral: native,
          close: end,
          deadline: end + 1n,
          window_len: levels + 4n,
        },
      }),
    });
    const target = { address: silent.address, gasLimit };
    const small = [];
    for (let limit = 1n; limit <= levels; limit++) {
      const { receipt } = await alice.call(
        bid(silent.address, {
          expectedBatch: 0n,
          side: 1n,
          limit,
          quantity: 1n,
        }),
      );
      small.push(
        events.Submitted.allFromReceipt(receipt, target)[0]!.topics.id,
      );
    }
    const yes = await alice.call(
      bid(silent.address, {
        expectedBatch: 0n,
        side: 1n,
        limit: 62n,
        quantity: share,
      }),
    );
    const no = await bob.call(
      bid(silent.address, {
        expectedBatch: 0n,
        side: 2n,
        limit: 38n,
        quantity: share,
      }),
    );
    const id = events.Submitted.allFromReceipt(yes.receipt, {
      address: silent.address,
    })[0]!.topics.id;
    await bob.call([
      market.clear.call({ ...target, gasLimit: clearGas, args: { batch: 0n } }),
    ]);
    await alice.call([market.settle.call({ ...target, args: { id } })]);
    const voided = await alice.call([market.redeem.call(target)]);
    assert.equal(
      events.Redeemed.allFromReceipt(voided.receipt, target)[0]!.fields.payout,
      5_000_000n,
    );
    for (const [index, id] of small.entries()) {
      const { receipt } = await alice.call([
        market.settle.call({ ...target, args: { id } }),
      ]);
      assert.equal(
        events.Settled.allFromReceipt(receipt, target)[0]!.fields.settlement
          .refund,
        BigInt(index + 1),
      );
    }
    const noId = events.Submitted.allFromReceipt(no.receipt, target)[0]!.topics
      .id;
    await bob.call([market.settle.call({ ...target, args: { id: noId } })]);
    await bob.call([market.redeem.call(target)]);
    const remaining = await balance(silent.address);
    console.log("Free balance after 32 orders and Void", remaining);
    assert.ok(remaining > 0n);
  },
);
