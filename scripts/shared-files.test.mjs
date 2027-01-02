// The apps copy some files instead of sharing a package, so each app stays
// self-contained. This test keeps the copies identical.
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const apps = fileURLToPath(new URL("../apps/", import.meta.url));
const wallet = ["token-launchpad", "swap", "voting", "airdrop", "prediction-market"];
const all = ["counter", ...wallet];

/** Files every listed app must have, at the same path, with the same bytes. */
const copies = [
  { path: "components.json", apps: all },
  { path: "src/theme.css", apps: all },
  { path: "src/components/app-shell.tsx", apps: all },
  { path: "src/components/wallet-controls.tsx", apps: wallet },
  {
    path: "src/transactions/use-wallet-transaction.ts",
    apps: ["token-launchpad", "swap", "prediction-market"],
  },
  {
    path: "src/transactions/saved-record.ts",
    apps: ["token-launchpad", "swap", "prediction-market"],
  },
];

async function same(paths) {
  const [first, ...rest] = paths;
  const expected = await readFile(join(apps, first), "utf8");
  for (const path of rest)
    assert.equal(
      await readFile(join(apps, path), "utf8"),
      expected,
      `${path} differs from ${first}`,
    );
}

for (const copy of copies)
  test(`${copy.path} is identical in each app`, () =>
    same(copy.apps.map((app) => join(app, copy.path))));

test("saved-outcome.ts is identical in each wallet app", () =>
  same([
    "voting/src/transactions/saved-outcome.ts",
    "token-launchpad/src/transactions/saved-outcome.ts",
    "swap/src/transactions/saved-outcome.ts",
    "airdrop/src/saved-outcome.ts",
    "prediction-market/src/transactions/saved-outcome.ts",
  ]));

test("each shadcn/ui component is identical in every app that has it", async () => {
  const owners = new Map();
  for (const app of all)
    for (const file of await readdir(join(apps, app, "src/components/ui")))
      owners.set(file, [...(owners.get(file) ?? []), app]);
  for (const [file, owned] of owners)
    await same(owned.map((app) => join(app, "src/components/ui", file)));
});
