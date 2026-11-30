// node scripts/test-address-recipes.cjs <hopper CLI> <Routes manifest> <compiled Routes SDK index.js>
const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const { createRequire } = require("node:module");
const os = require("node:os");
const path = require("node:path");
const [cli, manifestFile, client] = process.argv.slice(2).map((s) => path.resolve(s));
const sdk = require(client);
const raw = require(path.join(path.dirname(client), "instructions.js"));
const deps = createRequire(client);
const { PublicKey } = deps("@solana/web3.js");
const { getAssociatedTokenAddressSync } = deps("@solana/spl-token");
const fixedKey = (n) => new PublicKey(Buffer.alloc(32, n));
const [wallet, mint, router, program] = [1, 2, 3, 9].map(fixedKey);
const accounts = { wallet, mint, router };

for (const sequence of [-(1n << 63n), -257n, 0n, (1n << 63n) - 1n]) {
  const be = Buffer.alloc(8), le = Buffer.alloc(8);
  be.writeBigInt64BE(sequence);
  le.writeBigInt64LE(sequence);
  const holding = getAssociatedTokenAddressSync(mint, wallet, true);
  const [entry] = PublicKey.findProgramAddressSync([Buffer.from("ext\0"), be], router);
  const [checkpoint] = PublicKey.findProgramAddressSync([entry.toBytes(), le], program);
  const expected = raw.createRouteInstruction({ sequence }, { ...accounts, holding, checkpoint, entry }, program);
  const actual = sdk.createRouteInstruction({ sequence }, accounts, program);
  assert.deepEqual(actual, expected);
  assert.deepEqual(sdk.createRouteInstruction({ sequence }, { ...accounts, holding }, program), expected);
  assert.deepEqual(sdk.createRouteInstruction({ sequence }, { ...accounts, holding, checkpoint, entry }, program), expected);
  const suppliedEntry = fixedKey(7);
  const overridden = sdk.createRouteInstruction({ sequence }, { ...accounts, entry: suppliedEntry }, program);
  assert(overridden.keys[5].pubkey.equals(suppliedEntry));
  assert(overridden.keys[4].pubkey.equals(PublicKey.findProgramAddressSync([suppliedEntry.toBytes(), le], program)[0]));
  assert.deepEqual(actual.data, Buffer.concat([Buffer.of(0), le]));
}
for (const sequence of [1n << 63n, -(1n << 63n) - 1n, Number.MAX_SAFE_INTEGER + 1]) {
  assert.throws(() => sdk.createRouteInstruction({ sequence }, accounts, program), RangeError);
}

const manifest = JSON.parse(fs.readFileSync(manifestFile));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "hopper-address-recipes-"));
try {
  const compile = (change) => {
    const data = structuredClone(manifest);
    const { entries } = data.addressRecipes;
    change(data.addressRecipes, entries.find(e => e.pda.role === "entry").pda);
    const input = path.join(tmp, "manifest.json");
    fs.writeFileSync(input, JSON.stringify(data));
    const result = spawnSync(cli, ["compile", "--emit", "ts", input, "--out-dir", path.join(tmp, "sdk")], { encoding: "utf8" });
    if (result.error) throw result.error;
    return result;
  };
  for (const mutate of [
    r => { r.schema = "v99"; },
    r => { r.entries.push(r.entries[0]); },
    (_, p) => { p.role = "unknown"; },
    (_, p) => { p.program = { account: "unknown" }; },
    (_, p) => { p.program = { address: "?" }; },
    (_, p) => { p.seeds = [{ argument: 0, type: "u64", endian: "be" }]; },
    (_, p) => { p.seeds = [{ bytes: Array(33).fill(1) }]; },
    (_, p) => { p.seeds = Array(16).fill({ bytes: [1] }); },
    (_, p) => { p.seeds = [{ account: "mint", bytes: [1] }]; },
    (_, p) => { p.seeds = [{ executingProgram: true }]; },
  ]) {
    const result = compile(mutate);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /address recipe|addressRecipes|untagged/i);
  }
  const cycle = compile((_, p) => { p.program = { account: "checkpoint" }; });
  assert.equal(cycle.status, 0, cycle.stderr);
  assert.doesNotMatch(fs.readFileSync(path.join(tmp, "sdk/addresses.ts"), "utf8"), /createRouteInstruction/);
  assert.match(fs.readFileSync(path.join(tmp, "sdk/instructions.ts"), "utf8"), /createRouteInstruction/);
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
console.log("Verified generated routes, signed integer bounds, malformed recipes and explicit cycle fallback.");
