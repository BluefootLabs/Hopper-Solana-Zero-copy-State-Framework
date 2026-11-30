// node scripts/compare-record-producer-runs.cjs <web3.js project> <baseline receipt> <candidate receipt>
const assert = require("node:assert/strict");
const {createPublicKey, verify} = require("node:crypto");
const fs = require("node:fs");
const {createRequire} = require("node:module");
const path = require("node:path");
const [project, ...files] = process.argv.slice(2);
const deps = createRequire(path.resolve(project,"package.json"));
const {VersionedTransaction} = deps("@solana/web3.js");
const bs58 = createRequire(deps.resolve("@solana/web3.js"))("bs58");
const [baseline, candidate] = files.map(f => JSON.parse(fs.readFileSync(f)));
assert.deepEqual(baseline.version, candidate.version);
assert.equal(baseline.cluster, "localnet");
assert.equal(candidate.cluster, "localnet");
assert.equal(baseline.manifestSha256, candidate.manifestSha256);
function programKeys(run) {
  return run.programs.map(p => {
    const key = p.key ?? p.address;
    assert.equal(typeof key, "string");
    return key;
  });
}
assert.deepEqual(programKeys(baseline), programKeys(candidate));
for (const id of ["TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA","ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"]) {
  const index = programKeys(baseline).indexOf(id);
  if (index >= 0) {
    assert.match(baseline.programs[index].elfSha256,/^[a-f0-9]{64}$/);
    assert.equal(baseline.programs[index].elfSha256,candidate.programs[index].elfSha256);
  }
}
assert.deepEqual(baseline.accounts, candidate.accounts);
assert.deepEqual(baseline.sharedReadOnlyKeys, candidate.sharedReadOnlyKeys);
assert.equal(baseline.receipts.length, candidate.receipts.length);

function instructionMessage(receipt) {
  const tx = VersionedTransaction.deserialize(Buffer.from(receipt.wireBase64,"base64"));
  assert.equal(bs58.encode(tx.signatures[0]),receipt.signature);
  const bytes = tx.message.serialize();
  tx.signatures.forEach((sig,i) => {
    const key = createPublicKey({type:"spki",format:"der",key:Buffer.concat([
      Buffer.from("302a300506032b6570032100","hex"),tx.message.staticAccountKeys[i].toBuffer()])});
    assert(verify(null,bytes,key,sig),"invalid message signature");
  });
  // Only the blockhash changes across independent validator ledgers.
  tx.message.recentBlockhash = "11111111111111111111111111111111";
  return tx.message.serialize();
}
console.table(candidate.receipts.map((row,i) => {
  const old = baseline.receipts[i];
  assert.equal(row.label,old.label);
  assert.deepEqual(row.error,old.error);
  assert.deepEqual(instructionMessage(row),instructionMessage(old));
  return {instruction:row.label,beforeCU:old.cu,afterCU:row.cu,savedCU:old.cu-row.cu};
}));
