import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import { chromium } from "playwright-core";
import { withLocalScenario } from "@thruputchain/testkit";
import {
  addressFromBase58,
  createPubkeyAccount,
  Ed25519Signer,
  hashSignedTransaction,
  serializeSignedTransaction,
  signTransaction,
  toBase58,
  toHex0x,
} from "@thruputchain/client";
import {
  ANNOUNCE_PROVIDER_EVENT,
  REQUEST_PROVIDER_EVENT,
  parseProviderRequest,
  parseSignedTransactionHex,
  parseTransactionHex,
} from "@thruputchain/client/provider";
import { ERC20 } from "@thruputchain/client/contracts";
import {
  NATIVE_TOKEN_ADDRESS as native,
  networkHash,
  sha256Hash,
} from "@thruputchain/protocol";
import { clearGas, gasLimit, market } from "../src/contracts/market";

const funds = { initialStorageTokens: 1_000_000_000n };
await withLocalScenario(
  {
    seed: "market-browser",
    accounts: {
      alice: funds,
      bob: funds,
      limited: { initialStorageTokens: 3_000_000n },
    },
    ramDatabaseBytes: 1024 ** 3,
  },
  async (scenario) => {
    const { client } = scenario;
    const alice = scenario.actor("alice");
    await alice.call([
      ERC20.v0_1.transfer.call({
        address: native,
        gasLimit,
        args: { receiver: native, amount: 10_000_000n },
      }),
    ]);
    const accounts = [
      alice.account,
      scenario.actor("bob").account,
      createPubkeyAccount({ signer: new Ed25519Signer(randomBytes(32)) }),
      scenario.actor("limited").account,
    ];
    const network = toBase58(client.network.networkHash);
    process.env.THRUPUT_RPC_URL = scenario.local.rpcUrl;
    process.env.VITE_THRUPUT_RPC_URL = scenario.local.rpcUrl;
    process.env.VITE_THRUPUT_NETWORK_ID = network;
    const server = await createServer({
      root: fileURLToPath(new URL("../", import.meta.url)),
      server: { port: 0, host: "127.0.0.1" },
    });
    await server.listen();
    try {
      const browser = await chromium.launch({
        executablePath: process.env.CHROMIUM_PATH || "/usr/bin/chromium",
      });
      try {
        const page = await browser.newPage();
        page.setDefaultTimeout(12000);
        page.once("dialog", (dialog) => void dialog.accept());
        page.on("pageerror", (error) => console.error(error));
        let lastHash = "";
        await page.exposeFunction("marketWallet", async (input: unknown) => {
          const request = parseProviderRequest(input);
          if (request.method === "signTransaction") {
            if (!lastHash) {
              await page
                .getByRole("link", { name: "Markets", exact: true })
                .first()
                .click();
              await page
                .getByRole("link", { name: "Create market" })
                .first()
                .click();
              const pending = page.getByRole("button", { name: "Creating…" });
              await pending.waitFor();
              assert.ok(await pending.isDisabled());
            }
            const account = accounts.find(
              (a) => toBase58(a.address) === request.params.account,
            )!;
            const signed = await signTransaction(
              parseTransactionHex(request.params.transaction),
              account.signers,
              networkHash(sha256Hash(client.network.networkHash)),
            );
            return {
              signedTransaction: toHex0x(serializeSignedTransaction(signed)),
              hash: toBase58(hashSignedTransaction(signed)),
            };
          }
          if (request.method === "submitTransaction") {
            const progress = page.getByRole("button", {
              name: /^(Creating|Resolving|Placing order|Processing|Collecting)…$/,
            });
            await progress.waitFor();
            assert.ok(await progress.isDisabled());
            assert.equal(await page.getByText("Check again").count(), 0);
            const signedTransaction = serializeSignedTransaction(
              parseSignedTransactionHex(request.params.signedTransaction),
            );
            lastHash = toBase58(
              (await client.sendTransaction({ signedTransaction }))
                .transactionHash,
            );
            return { hash: lastHash };
          }
          throw new Error("Unexpected wallet request");
        });
        const publicAccounts = accounts.map((a) => {
          assert.ok("ed25519" in a.publicKey);
          return {
            address: toBase58(a.address),
            publicKey: toBase58(a.publicKey.ed25519),
            nonce: String(a.nonce),
          };
        });
        await page.addInitScript({
          content: `(()=>{
 const accounts=${JSON.stringify(publicAccounts)}
 let session={networkHash:${JSON.stringify(network)},accounts:[]}
 const listeners=new Set()
 const provider={info:{id:"market-test",name:"Market test wallet",version:"2.0.0"},
 supportedMethods:["getCapabilities"],
 on(event,listener){listeners.add(listener);return ()=>listeners.delete(listener)},
 async request(req){
 if(req.method==="connect"){session={...session,accounts};listeners.forEach(f=>f(session));return session}
 if(req.method==="getSession")return session
 if(req.method==="getCapabilities")return {...req.params,atomicBatch:req.params.account===accounts[2].address?null:{maxCalls:16}}
 return window.marketWallet(req)
 }}
 const announce=()=>window.dispatchEvent(new CustomEvent("${ANNOUNCE_PROVIDER_EVENT}",{detail:provider}))
 window.addEventListener("${REQUEST_PROVIDER_EVENT}",announce);announce()
 })()`,
        });
        const click = (name: string) =>
          page.getByRole("button", { name, exact: true }).click();
        const switchTo = async (index: number) => {
          const { address } = publicAccounts[index]!;
          await page.getByRole("combobox", { name: "Wallet account" }).click();
          await page
            .getByRole("option", {
              name: `${address.slice(0, 6)}...${address.slice(-4)}`,
            })
            .click();
        };
        try {
          await page.goto(server.resolvedUrls!.local[0]!);
          await page.evaluate(
            ({ key, hash }) => {
              localStorage.setItem(
                key,
                JSON.stringify({
                  label: "Create market",
                  hash,
                  expiresAt: "1",
                  context: { create: true, market: hash },
                }),
              );
            },
            {
              key: `markets:${network}:${publicAccounts[0]!.address}:pending`,
              hash: network,
            },
          );
          assert.ok(
            await page
              .getByRole("button", { name: "Create market" })
              .isDisabled(),
          );
          await click("Connect wallet");
          await page.getByText(/expired without committing/).waitFor();
          await page
            .getByRole("link", { name: "Create market" })
            .first()
            .click();
          await switchTo(2);
          await page.getByLabel("Question").fill("Unfunded?");
          await page.getByText(/Connect the funded account/).waitFor();
          assert.ok(
            await page
              .getByRole("button", { name: "Create market" })
              .isDisabled(),
          );
          await switchTo(0);
          await page.getByLabel("Question").fill("Heads?");
          await click("Create market");
          await page.getByText("No bids yet").first().waitFor();
          const directory = await browser.newPage();
          let deploymentReads = 0;
          directory.on("request", (request) => {
            if (
              request.url().endsWith("/thruput-rpc") &&
              request.postDataJSON()?.method === "getContractDeployment"
            )
              deploymentReads++;
          });
          await directory.goto(server.resolvedUrls!.local[0]!);
          await directory.getByRole("radio", { name: "Resolved" }).click();
          await directory.getByText("No resolved markets").waitFor();
          await directory.getByRole("radio", { name: "Open" }).click();
          await directory.getByText("No funds committed yet").waitFor();
          await directory
            .getByRole("link", { name: "No", exact: true })
            .click();
          await directory.getByRole("heading", { name: "Heads?" }).waitFor();
          await directory
            .getByRole("radio", { name: "No", exact: true, checked: true })
            .waitFor();
          assert.equal(deploymentReads, 1);
          await directory.goto(
            `${server.resolvedUrls!.local[0]}markets/${toBase58(native)}`,
          );
          await directory
            .getByRole("heading", { name: /No compatible market/ })
            .waitFor();
          await directory.close();
          const amount = page.getByLabel("Amount (native tokens)");
          const place = page.getByRole("button", { name: "Place Yes order" });
          await switchTo(2);
          await amount.fill("0.1");
          await page.getByText(/supports 2 calls/).waitFor();
          assert.ok(await place.isDisabled());
          await switchTo(3);
          await amount.fill("0.1");
          await page
            .getByText(/0.4 free native tokens for scheduling/)
            .waitFor();
          assert.ok(await place.isDisabled());
          await switchTo(0);
          await click("+1");
          await click("+5");
          await page.getByText("12 tokens", { exact: true }).waitFor();
          await page.locator("summary").filter({ hasText: "0.50" }).waitFor();
          await page.getByText("Edit", { exact: true }).click();
          await page.getByLabel("Maximum price (native tokens)").fill("0.62");
          await amount.fill("5");
          await page.getByText("4.9999962", { exact: true }).waitFor();
          await amount.fill("6.20");
          await click("Place Yes order");
          await page
            .getByRole("button", { name: "Cancel", exact: true })
            .waitFor();
          await page
            .context()
            .grantPermissions(["clipboard-read", "clipboard-write"]);
          await click("Copy order ID");
          const orderId = await page
            .locator('[aria-label^="Order ID: "]')
            .getAttribute("aria-label");
          assert.equal(
            orderId,
            `Order ID: ${await page.evaluate(() => navigator.clipboard.readText())}`,
          );
          const visitor = await browser.newPage({
            viewport: { width: 320, height: 800 },
            colorScheme: "dark",
          });
          await visitor.goto(page.url());
          await visitor.getByText("10 shares", { exact: true }).waitFor();
          await visitor.getByText("Yes · 6.2 (100%)").waitFor();
          await visitor
            .getByRole("img", { name: /Native tokens committed/ })
            .waitFor();
          assert.deepEqual(
            await visitor.evaluate(() =>
              [...document.querySelectorAll("body *")]
                .filter(
                  (node) => node.getBoundingClientRect().right > innerWidth,
                )
                .map((node) => node.tagName + " " + node.className),
            ),
            [],
          );
          await visitor.close();
          await switchTo(1);
          assert.equal(await page.getByText("Your orders").count(), 0);
          await page.getByRole("radio", { name: "No", exact: true }).click();
          await page.locator("summary").filter({ hasText: "0.38" }).waitFor();
          await page.getByText("Edit", { exact: true }).click();
          await page.getByLabel("Maximum price (native tokens)").fill("0.43");
          await amount.fill("2.58");
          await click("Place No order");
          await page
            .getByRole("button", { name: "Cancel", exact: true })
            .waitFor();
          const grid = await browser.newPage({
            viewport: { width: 320, height: 800 },
          });
          await grid.goto(server.resolvedUrls!.local[0]!);
          await grid.getByText("Yes 71%", { exact: true }).waitFor();
          await grid.getByText("No 29%", { exact: true }).waitFor();
          assert.ok(
            await grid.evaluate(
              () => document.documentElement.scrollWidth <= innerWidth,
            ),
          );
          await client.dev_produceBlocks({ count: 120 });
          await page
            .locator("summary")
            .filter({ hasText: "Awaiting result" })
            .click();
          await click("Process orders early");
          await page.getByText(/refunded 0.3/).waitFor();
          await page.evaluate(() => localStorage.clear());
          await page.reload();
          await click("Connect wallet");
          await page
            .locator("summary")
            .filter({ hasText: "Awaiting result" })
            .click();
          await click("Process orders early");
          await page.getByText(/refunded 2.48/).waitFor();
          let lagging = true;
          await page.route("**/thruput-rpc", async (route) => {
            const request = route.request().postDataJSON();
            if (
              !lagging ||
              request.method !== "getEvents" ||
              request.params.filters.length !== 1
            )
              return route.continue();
            const response = await route.fetch();
            const json = await response.json();
            json.result.latestIndexedBlockHeight =
              json.result.oldestIndexedBlockHeight;
            await route.fulfill({ response, json });
          });
          await click("Resolve Yes");
          await page.getByText("Resolved · Yes").waitFor();
          await click("Collect 6 native tokens");
          lagging = false;
          await page.getByText(/refunded 2.48/).waitFor();
          await page.getByText("8.48 native tokens", { exact: true }).waitFor();
          await page.getByText("+2.28 (+61.29%)", { exact: true }).waitFor();
          // The event index has not caught up with the final bids.
          let delayedIndex = false;
          await grid.route("**/thruput-rpc", async (route) => {
            const request = route.request().postDataJSON();
            if (
              request.method !== "getEvents" ||
              request.params.filters.length !== 2
            )
              return route.continue();
            const response = await route.fetch();
            const json = await response.json();
            delayedIndex = true;
            json.result.events = [];
            json.result.latestIndexedBlockHeight =
              json.result.oldestIndexedBlockHeight;
            await route.fulfill({ response, json });
          });
          await grid.reload();
          await grid.getByText("Resolved · Yes").waitFor();
          await grid.getByText("Funding at close").waitFor();
          assert.ok(delayedIndex);
          await grid.getByText("Yes 71%", { exact: true }).waitFor();
          await grid.getByText("No 29%", { exact: true }).waitFor();
          await grid.close();
          // Replay settlements before the newest redemption is available.
          let holdRedemption = true;
          await page.route("**/thruput-rpc", async (route) => {
            const request = route.request().postDataJSON();
            if (
              !holdRedemption ||
              request.method !== "getEvents" ||
              request.params.filters.length !== 1
            )
              return route.continue();
            const response = await route.fetch();
            const json = await response.json();
            json.result.events.shift();
            await route.fulfill({ response, json });
          });
          await page.evaluate(() => localStorage.clear());
          await page.reload();
          await click("Connect wallet");
          await page.getByText("Updating your receipt…").waitFor();
          assert.equal(await page.getByText(/−100%/).count(), 0);
          holdRedemption = false;
          await page.getByText("+2.28 (+61.29%)", { exact: true }).waitFor();
          await page.getByText(/refunded 2.48/).waitFor();
          await switchTo(1);
          await page.getByText(/refunded 0.3/).waitFor();
          await page.getByText("−2.28 (−100%)", { exact: true }).waitFor();
          await page
            .getByRole("link", { name: "Create market" })
            .first()
            .click();
          await page.getByLabel("Question").fill("Unmatched?");
          await click("Create market");
          await amount.fill("5");
          await page.getByText("10 tokens", { exact: true }).waitFor();
          await click("Place Yes order");
          await page
            .getByRole("button", { name: "Cancel", exact: true })
            .waitFor();
          const submissionHash = lastHash;
          await client.dev_produceBlocks({ count: 120 });
          const address = addressFromBase58(
            new URL(page.url()).pathname.split("/").at(-1)!,
          );
          page.once("dialog", async (dialog) => {
            await alice.call([
              market.clear.call({
                address,
                gasLimit: clearGas,
                args: { batch: 0n },
              }),
            ]);
            await dialog.accept();
          });
          await click("Resolve Yes");
          await click("Get refund");
          await page.getByText("Fully refunded", { exact: true }).waitFor();
          await page
            .getByText(/0 filled. Deposited 5, refunded 5, paid 0/)
            .waitFor();
          // Keep the settlement in history but omit its older submission.
          await page.route("**/thruput-rpc", async (route) => {
            const request = route.request().postDataJSON();
            if (request.method !== "getEvents") return route.continue();
            request.params.limit = 1;
            await route.continue({ postData: JSON.stringify(request) });
          });
          await page.evaluate(() => localStorage.clear());
          await page.reload();
          await click("Connect wallet");
          await switchTo(1);
          await page.getByText("Recover a missing order").click();
          await page
            .getByLabel("Order ID or submission hash")
            .fill(submissionHash);
          await click("Import order");
          await page
            .getByText(/0 filled. Deposited 5, refunded 5, paid 0/)
            .waitFor();
        } catch (error) {
          console.error(await page.locator("body").innerText());
          throw error;
        }
      } finally {
        await browser.close();
      }
    } finally {
      await server.close();
    }
  },
);
