// Run against emitted, TypeScript-checked modules and the independent Rust planner.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { createRequire } = require("node:module");
const { resolve } = require("node:path");

const [entry, topology, manifest] = process.argv.slice(2);
if (!manifest) throw new Error("usage: node test-runtime-choice-client.cjs <compiled index.js> <hopper-topology> <manifest.json>");
const sdk = require(resolve(entry));
const { PublicKey } = createRequire(resolve(entry))("@solana/web3.js");
const key = byte => new PublicKey(new Uint8Array(32).fill(byte));
const [program, merchant, producer, feed] = [1, 2, 3, 4].map(key);
function plan(ids, budget) {
  return sdk.planIndexedWrites("StockPage", program, merchant, ids, budget);
}

for (const ids of [[1n, 0n], [4n, 0n], [17n, 17n], [2n ** 64n - 1n, 0n]]) {
  const pages = plan(ids, 2);
  const planner = JSON.parse(execFileSync(topology, [
    "index-candidates", manifest, "StockPage", program.toBase58(), merchant.toBase58(), "2", ...ids.map(String)
  ], { encoding: "utf8" }));
  assert.deepEqual(pages.map(meta => meta.pubkey.toBase58()), planner.pages);
  const ix = sdk.createReceiveInstruction({ first: ids[0], second: ids[1], quantity: 7n },
    { merchant, producer, feed }, program, pages);
  assert.deepEqual(ix.keys.map(meta => [meta.pubkey.toBase58(), meta.isSigner, meta.isWritable]), [
    [merchant.toBase58(), true, false], [producer.toBase58(), false, false], [feed.toBase58(), false, false],
    ...planner.pages.map(page => [page, false, true])
  ]);
  assert.equal(ix.data.length, 25);
  assert.equal(ix.data[0], 1);
  assert.deepEqual([1, 9, 17].map(offset => ix.data.readBigUInt64LE(offset)), [...ids, 7n]);
}
assert.equal(plan([4n, 0n], 1).length, 1);
assert.throws(() => plan([0n, 1n], 1), /budget/);
assert.throws(() => plan([], 2), /record/);
assert.throws(() => plan([1n << 64n], 2), /u64/);
assert.throws(() => plan([1], 2), /u64/);
const proof = require("../audit/runtime-choice-2026-11-28/devnet.json");
const publicProgram = new PublicKey(proof.program);
const publicMerchant = new PublicKey(proof.merchant);
const publicPages = sdk.planIndexedWrites("StockPage", publicProgram, publicMerchant, [0n, 1n], 2);
const publicIx = sdk.createReceiveInstruction({ first: 0n, second: 1n, quantity: 13n },
  { merchant: publicMerchant, producer: publicProgram, feed: new PublicKey(proof.feed) },
  publicProgram, publicPages);
assert.equal(publicIx.data.toString("hex"), proof.receiveDataHex);
for (const label of ["receive-zero", "receive-one"]) {
  assert.deepEqual(publicIx.keys.map(meta => meta.pubkey.toBase58()), proof.steps[label].instruction.accounts);
}
const footprint = JSON.parse(execFileSync(topology, [
  "call-footprint", resolve(__dirname, "../examples/hopper-runtime-choice/footprint.json"), proof.program + "=" + manifest
], { encoding: "utf8" }));
const savedPlan = require("../examples/hopper-runtime-choice/footprint.json");
const { entry: namedEntry, ...calls } = savedPlan;
function planFromInstruction(instruction, innerCalls) {
  const entryInstruction = {
    programId: instruction.programId.toBase58(),
    keys: instruction.keys.map(({ pubkey, isSigner, isWritable }) => ({ pubkey: pubkey.toBase58(), isSigner, isWritable })),
    dataHex: instruction.data.toString("hex")
  };
  return JSON.parse(execFileSync(topology, ["call-footprint", "-", proof.program + "=" + manifest], {
    input: JSON.stringify({ ...calls, calls: innerCalls, entryInstruction }), encoding: "utf8"
  }));
}
const fromSdk = planFromInstruction(publicIx, calls.calls);
assert.equal(fromSdk.entry.instruction, namedEntry.instruction);
assert.deepEqual(fromSdk.accounts, footprint.accounts);
assert.deepEqual(fromSdk.calls, footprint.calls);
assert.deepEqual(fromSdk.entry.roles.map(({ keys, signer, writable }) => [keys, signer, writable]),
  footprint.entry.roles.map(({ keys, signer, writable }) => [keys, signer, writable]));
const read = sdk.createReadAssignmentInstruction({ feed: new PublicKey(proof.feed) }, publicProgram);
const readPlan = planFromInstruction(read, []);
assert.equal(readPlan.entry.instruction, "read_assignment");
assert.equal(readPlan.accounts.length, 3);
assert.deepEqual(readPlan.accounts.filter(a => a.writable || a.signer),
  [{ pubkey: proof.merchant, signer: true, writable: true }]);
for (const label of ["receive-zero", "receive-one"]) {
  const { instruction, innerInstruction } = proof.steps[label];
  const { header, accountKeys } = instruction;
  const message = accountKeys.map((pubkey, i) => {
    const signer = i < header.numRequiredSignatures;
    const writable = signer ? i < header.numRequiredSignatures - header.numReadonlySignedAccounts
      : i < accountKeys.length - header.numReadonlyUnsignedAccounts;
    return { pubkey, signer, writable };
  });
  assert.equal(footprint.accounts.length, message.length);
  for (const expected of message) {
    assert.deepEqual(footprint.accounts.find(a => a.pubkey === expected.pubkey), expected);
  }
  assert.deepEqual(footprint.entry.roles.map(r => r.keys), instruction.accounts.map(k => [k]));
  assert.deepEqual(footprint.calls[0].roles.map(r => r.keys), innerInstruction.accounts.map(k => [k]));
}
console.log("Generated SDK and footprint planner matched both finalized receives, including the outer message flags and ordered CPI keys.");
