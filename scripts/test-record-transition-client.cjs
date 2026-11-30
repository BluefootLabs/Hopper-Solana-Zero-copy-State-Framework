// node scripts/test-record-transition-client.cjs <hopper binary> <project with typescript and @solana/web3.js installed>
const assert = require("node:assert/strict");
const {execFileSync} = require("node:child_process");
const {createHash} = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const {createRequire} = require("node:module");

const [hopper, project] = process.argv.slice(2).map(p => path.resolve(p));
const fromProject = createRequire(path.join(project, "package.json"));
const {PublicKey, TransactionMessage, VersionedTransaction} = fromProject("@solana/web3.js");
const tsc = path.join(path.dirname(fromProject.resolve("typescript/package.json")), "bin/tsc");
const out = fs.mkdtempSync(path.join(project, "record-client-"));
const audit = path.resolve(__dirname, "../audit/indexed-state-2026-11-28");
const read = file => JSON.parse(fs.readFileSync(file, "utf8"));
const receipts = read(path.join(audit, "record-transitions.json"));

function compileClient(manifest, name) {
  const dir = path.join(out, name);
  execFileSync(hopper, ["compile", "--emit", "ts", manifest, "--out-dir", dir], {stdio: "inherit"});
  execFileSync(process.execPath, [tsc, "--strict", "--target", "ES2020", "--module", "Node16",
    "--skipLibCheck", "--outDir", "compiled", "index.ts"], {cwd: dir, stdio: "inherit"});
  return require(path.join(dir, "compiled/index.js"));
}

const merchant = new PublicKey(receipts.identity.merchant);
for (const placement of receipts.placements) {
  const sdk = compileClient(path.join(audit, "record-transitions-" + placement.lanes + ".manifest.json"),
    "lanes-" + placement.lanes);
  const program = new PublicKey(placement.program);
  const build = (id, quantity) => sdk.createRestockTransition({id, quantity}, {merchant}, program);
  for (const [i, binding] of placement.bound.entries()) {
    const ix = build(BigInt(binding.id), BigInt(binding.amount));
    const {message} = VersionedTransaction.deserialize(Buffer.from(placement.updates[i].wireBase64, "base64"));
    const [signed] = message.compiledInstructions;
    assert(message.staticAccountKeys[signed.programIdIndex].equals(ix.programId));
    assert.deepEqual(Buffer.from(signed.data), ix.data);
    assert.deepEqual(Array.from(signed.accountKeyIndexes, index => message.staticAccountKeys[index].toBase58()),
      ix.keys.map(meta => meta.pubkey.toBase58()));
    const [rule] = sdk.describeInstructionCalls(ix, program).outcomes;
    assert.equal(rule.logicalRecord.id, BigInt(binding.id));
    assert.equal(rule.location.offset, binding.offset);
    assert.equal(Buffer.from(rule.expectedBytes).readBigUInt64LE(), BigInt(binding.amount));
  }
  for (const invalid of [-1n, (1n << 64n) + 7n, 1.5, 7, "7"]) {
    assert.throws(() => build(0n, invalid));
    assert.throws(() => build(invalid, 0n));
  }
  assert.equal(build(0n, (1n << 64n) - 1n).data.readBigUInt64LE(9), (1n << 64n) - 1n);
}

// Independent wire oracle for fixed-width signed scalars, a cursor after a
// vector, and both halves of a signed account field.
const fixture = read(path.join(audit, "record-transitions-1.manifest.json"));
delete fixture.indexes;
delete fixture.sourceCalls;
fixture.contexts = [];
const fixed = (name, type, size) => ({name, type, size, encoding: "fixed"});
const vec = (name, type, size) => ({name, type: "BoundedVec<" + type + ",4>",
  encoding: "boundedVec", maxLen: 4, elementSize: size, size: 2 + 4 * size});
const [base] = fixture.instructions;
const signed = fixed("signed", "i128", 16);
fixture.instructions = [
  {...base, name: "fixed", accounts: [], args: [signed, fixed("small", "i16", 2)]},
  {...base, name: "variable", accounts: [], tag: 1, discriminatorBytes: [1],
    args: [vec("values", "i128", 16), vec("bytes", "u8", 1), signed]},
];
const [layout] = fixture.layouts;
layout.fields = [{name: "signed", type: "i128", size: 16, offset: 16, intent: "custom"}];
layout.totalSize = 32;
const manifest = path.join(out, "numeric.json");
fs.writeFileSync(manifest, JSON.stringify(fixture));
const sdk = compileClient(manifest, "numeric");
const min = -(1n << 127n), max = (1n << 127n) - 1n;
for (const value of [min, -(1n << 70n) + 42n, -1n, 0n, (1n << 90n) + 7n, max]) {
  const magnitude = value < 0n ? value + (1n << 128n) : value;
  const expected = Buffer.from(magnitude.toString(16).padStart(32, "0"), "hex").reverse();
  const encoded = sdk.createFixedInstruction({signed: value, small: -32768}, {}, merchant);
  assert.deepEqual(encoded.data.subarray(1, 17), expected);
  assert.equal(encoded.data.readInt16LE(17), -32768);
  const dynamic = sdk.createVariableInstruction({values: [value], bytes: Uint8Array.of(255), signed: value}, {}, merchant);
  assert.deepEqual(dynamic.data, Buffer.concat([Buffer.from([1, 1, 0]), expected, Buffer.from([1, 0, 255]), expected]));
  const account = Buffer.alloc(32);
  Buffer.from(layout.layoutId, "hex").copy(account, 4);
  expected.copy(account, 16);
  assert.equal(sdk.decodeInventory(account).signed, value);
}
for (const invalid of [min - 1n, max + 1n, 1]) {
  assert.throws(() => sdk.createFixedInstruction({signed: invalid, small: 0}, {}, merchant), RangeError);
  assert.throws(() => sdk.createVariableInstruction({values: [invalid], bytes: [], signed: 0n}, {}, merchant), RangeError);
}
for (const small of [-32769, 32768, NaN, Infinity, 1.5]) {
  assert.throws(() => sdk.createFixedInstruction({signed: 0n, small}, {}, merchant), RangeError);
}
assert.throws(() => sdk.createVariableInstruction({values: [], bytes: [256], signed: 0n}, {}, merchant), RangeError);
console.log("Both generated clients reproduce the four signed instructions. Integer boundary and signed 128-bit checks passed.");

const ledgerAudit = path.resolve(__dirname, "../audit/named-records-2026-11-29");
const ledgerFile = path.join(ledgerAudit, "ledger-four.manifest.json");
const finalized = read(path.join(ledgerAudit, "ledger-devnet.json"));
assert.equal(createHash("sha256").update(fs.readFileSync(ledgerFile)).digest("hex"), finalized.identity.manifestSha256);
const deployedSdk = compileClient(ledgerFile, "deployed-ledger");
const ledgerProgram = new PublicKey(finalized.identity.program);
const ledgerIssuer = new PublicKey(finalized.identity.issuer);
const settlements = [[8n,0n,4n,19n,2n], [8n,1n,4n,17n,3n], [8n,1n,2n,13n,1n]];
for (const [index, [fromId, toId, feeId, amount, fee]] of settlements.entries()) {
  const pages = index + 1;
  const receipt = finalized.steps.find(step => step.label === "settle-" + pages + "-pages");
  assert.equal(receipt.error, null);
  const signed = VersionedTransaction.deserialize(Buffer.from(receipt.wireBase64, "base64")).message;
  const instruction = deployedSdk.createSettleWithRecords({fromId, toId, feeId, amount, fee}, {issuer: ledgerIssuer}, ledgerProgram);
  const rebuilt = new TransactionMessage({payerKey: ledgerIssuer, recentBlockhash: signed.recentBlockhash,
    instructions: [instruction]}).compileToV0Message();
  assert.deepEqual(rebuilt.serialize(), signed.serialize());
  const [observed] = TransactionMessage.decompile(signed).instructions;
  const bindings = deployedSdk.describeInstructionCalls(observed, ledgerProgram).recordBorrows;
  assert.deepEqual(bindings.map(r => [r.name, r.id]), [["source", fromId], ["recipient", toId], ["fees", feeId]]);
  assert.equal(new Set(bindings.map(r => r.page.toBase58())).size, pages);
}
console.log("The regenerated SDK reproduces all three finalized ledger messages byte for byte.");

// Compare complete message privileges for the same two operations under each layout.
// These messages are constructed offline with independent example fee payers.
const linearSdk = compileClient(path.join(ledgerAudit, "ledger-one.manifest.json"), "linear-ledger");
const sponsors = [1, 2].map(byte => new PublicKey(Buffer.alloc(32, byte)));
const recentBlockhash = VersionedTransaction.deserialize(Buffer.from(finalized.steps[0].wireBase64, "base64")).message.recentBlockhash;
function settlementMessage(client, payerKey, fromId, toId, feeId) {
  const instruction = client.createSettleWithRecords({fromId, toId, feeId, amount: 2n, fee: 1n},
    {issuer: ledgerIssuer}, ledgerProgram);
  return new TransactionMessage({payerKey, recentBlockhash, instructions: [instruction]}).compileToV0Message();
}
function conflictingKeys(left, right) {
  const shared = left.staticAccountKeys.filter((key, i) => {
    const j = right.staticAccountKeys.findIndex(other => key.equals(other));
    return j >= 0 && (left.isAccountWritable(i) || right.isAccountWritable(j));
  });
  return shared.map(key => key.toBase58());
}
for (const [client, lanes] of [[linearSdk, 1], [deployedSdk, 4]]) {
  const left = settlementMessage(client, sponsors[0], 8n, 0n, 4n);
  const right = settlementMessage(client, sponsors[1], 1n, 5n, 9n);
  const page = client.resolveIndexedRecord("Book", ledgerProgram, ledgerIssuer, 4n).page.toBase58();
  assert.deepEqual(conflictingKeys(left, right), lanes === 1 ? [page] : []);
  assert.deepEqual(conflictingKeys(left, settlementMessage(client, sponsors[1], 1n, 5n, 4n)), [page]);
  if (lanes === 4) assert.deepEqual(conflictingKeys(left, settlementMessage(client, sponsors[0], 1n, 5n, 9n)),
    [sponsors[0].toBase58()]);
}
console.log("Two disjoint settlements share a writable page with one lane and have no conflicting keys with four. The common-fee-record and common-payer controls conflict.");

const variableLedger = read(ledgerFile);
const settle = variableLedger.instructions.find(ix => ix.name === "settle");
settle.discriminatorBytes = [2, 254, 0, 127, 31, 32, 128, 255];
settle.args.unshift({name: "note", type: "BoundedString<8>", encoding: "boundedString", maxLen: 8, size: 10},
  vec("weights", "u16", 2));
const variableFile = path.join(out, "variable-ledger.json");
fs.writeFileSync(variableFile, JSON.stringify(variableLedger));
const ledgerSdk = compileClient(variableFile, "variable-ledger");
const operation = {fromId: 8n, toId: 1n, feeId: 4n, amount: 17n, fee: 3n, note: "λ", weights: [7,9]};
const ledgerAccounts = {issuer: merchant};
const packet = () => ledgerSdk.createSettleWithRecords(operation, ledgerAccounts, merchant);
const describe = ix => ledgerSdk.describeInstructionCalls(ix, merchant).recordBorrows;
assert.deepEqual(describe(packet()).map(r => [r.id, r.pageIndex, r.slot]), [[8n,0,8],[1n,1,1],[4n,0,4]]);
const badVector = packet();
assert.deepEqual([...badVector.data.subarray(0, 8)], settle.discriminatorBytes);
badVector.data.writeUInt16LE(5, settle.discriminatorBytes.length + 4);
assert.throws(() => describe(badVector), /bounded/);
const badText = packet();
badText.data[settle.discriminatorBytes.length + 2] = 255;
assert.throws(() => describe(badText), TypeError);
const truncated = packet();
truncated.data = truncated.data.subarray(0, 8);
assert.throws(() => describe(truncated));
const missing = packet();
missing.keys.pop();
assert.throws(() => describe(missing));
assert.throws(() => ledgerSdk.createSettleWithRecords({...operation, toId: 8n}, ledgerAccounts, merchant), /distinct/);
console.log("Named record bindings round-trip after bounded UTF-8 and vector arguments, and malformed prefixes are refused.");
