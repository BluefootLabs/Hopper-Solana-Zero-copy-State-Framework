// Run against the index.js compiled from a generated TypeScript client.
const assert = require("node:assert/strict");
const {createHash, createPublicKey, verify} = require("node:crypto");
const {readFileSync} = require("node:fs");
const {createRequire} = require("node:module");
const {resolve} = require("node:path");
const sdkPath = resolve(process.argv[2]);
const {compareTransactionPlans, createTakeAccountPlans, createTakeInstruction} = require(sdkPath);
const {AddressLookupTableAccount, Keypair, PublicKey, SystemInstruction, TransactionInstruction, TransactionMessage,
  VersionedTransaction} = createRequire(sdkPath)("@solana/web3.js");

const key = n => new PublicKey(new Uint8Array(32).fill(n));
const payer = Keypair.generate();
const observer = key(2), jar = key(3), approval = key(4), other = key(5), program = key(6);
const meta = (pubkey, isWritable = false, isSigner = false) => ({pubkey, isWritable, isSigner});
const ix = (programId, keys, ...bytes) => new TransactionInstruction({programId, keys, data: Buffer.from(bytes)});
const credit = (...extra) => ix(program, [meta(jar, true), ...extra], 10);
const guard = n => ix(observer, [meta(jar)], n);
const plans = [
  {name: "plain", instructions: [credit()]},
  {name: "another write", instructions: [credit(meta(other, true))]},
  {name: "endorsed", instructions: [credit(meta(approval, false, true))]},
];
const blockhash = key(9).toBase58();
const request = {payer: payer.publicKey, additionalSigners: [approval], alternatives: plans, after: [guard(10)]};
const table = new AddressLookupTableAccount({key: key(8), state: {deactivationSlot: 0xffffffffffffffffn,
  lastExtendedSlot: 0, lastExtendedSlotStartIndex: 0, addresses: [jar, other]}});

// Independent instruction interpreter for this small test program. The
// optional signature adds a unit. The observer reads the resulting value.
const wires = [];
let tableReads = 0;
const rpc = {
  async getLatestBlockhashAndContext() {
    return {context: {slot: 100}, value: {blockhash, lastValidBlockHeight: 150}};
  },
  async getAddressLookupTable(address, config) {
    assert(address.equals(table.key));
    assert.deepEqual(config, {commitment: "confirmed", minContextSlot: 100});
    tableReads++;
    return {context: {slot: 102}, value: table};
  },
  async simulateTransaction(tx, config) {
    const slot = tx.message.version === 0 && tx.message.addressTableLookups.length ? 102 : 100;
    assert.deepEqual(config, {minContextSlot: slot, commitment: "confirmed", replaceRecentBlockhash: false, sigVerify: false});
    assert.equal(tx.message.recentBlockhash, blockhash);
    const decoded = TransactionMessage.decompile(tx.message, {addressLookupTableAccounts: [table]});
    let value = 0, err = null;
    for (const [index, op] of decoded.instructions.entries()) {
      if (op.programId.equals(program)) {
        value += op.data[0] + Number(op.keys.some(k => k.pubkey.equals(approval) && k.isSigner));
      } else if (op.programId.equals(observer) && value !== op.data[0]) {
        err = {InstructionError: [index, {Custom: 1}]};
        break;
      }
    }
    wires.push(tx.serialize());
    return {context: {slot: slot+1}, value: {err, logs: [], unitsConsumed: 22}};
  },
};

function replay(path) {
  const evidence = JSON.parse(readFileSync(path));
  const prefix = Buffer.from("302a300506032b6570032100", "hex"); // Ed25519 SubjectPublicKeyInfo
  for (const [name, amount] of [["wrong",10n], ["selected",11n], ["restored",11n]]) {
    const receipt = evidence[name];
    const tx = VersionedTransaction.deserialize(Buffer.from(receipt.wireBase64, "base64"));
    const data = Buffer.from(tx.message.serialize());
    assert.equal(createHash("sha256").update(data).digest("hex"), receipt.messageSha256);
    tx.signatures.forEach((signature, i) => {
      const der = Buffer.concat([prefix, tx.message.staticAccountKeys[i].toBuffer()]);
      assert(verify(null, data, createPublicKey({key:der, format:"der", type:"spki"}), signature));
    });
    const {instructions:[before, payment, after]} = TransactionMessage.decompile(tx.message);
    const transfer = SystemInstruction.decodeTransfer(payment);
    assert.equal(transfer.lamports, amount);
    for (const guard of [before,after]) {
      assert.equal(guard.programId.toBase58(), evidence.lighthouse);
      assert.deepEqual([...guard.data.subarray(0,3)], [5,1,0]);
      assert.equal(guard.data.length, 12);
      assert.equal(guard.data[11], 0);
    }
    const watched = before.keys[0].pubkey;
    assert(after.keys[0].pubkey.equals(watched));
    const credited = name === "restored" ? -11n : 11n;
    assert.equal(after.data.readBigUInt64LE(3) - before.data.readBigUInt64LE(3), credited);
    assert(watched.equals(name === "restored" ? transfer.fromPubkey : transfer.toPubkey));
    const i = receipt.keys.indexOf(watched.toBase58());
    assert.equal(receipt.preBalances[i], Number(before.data.readBigUInt64LE(3)));
    assert.equal(receipt.postBalances[i] - receipt.preBalances[i], name === "wrong" ? 0 : Number(credited));
    if (name === "wrong") assert.equal(receipt.error.InstructionError[0], 2);
    else assert.equal(receipt.error, null);
  }
  const selected = evidence.signedChoice.results.find(r => r.name === "eleven");
  assert.equal(selected.messageSha256, evidence.selected.messageSha256);
  const {escrowExact, escrowExtra} = evidence.comparisons;
  assert.deepEqual(escrowExact.minimalGrants, ["make-take-narrow","make-take-broad"]);
  assert.deepEqual(escrowExtra.minimalGrants, ["make-take-plus-one"]);
}

async function main() {
  const quote = {amountOffered:10n, amountWanted:11n};
  const taking = Object.fromEntries(["taker","escrow","maker","vaultAuthority","vault","mintA","mintB","takerReceive",
    "takerSource","makerReceive","makerRefund","tokenProgram"].map((name,i) => [name,key(i+20)]));
  // Two differently named roles can refer to the same physical key.
  taking.makerRefund = taking.makerReceive;
  const generated = createTakeAccountPlans([[], ["makerRefund"], ["makerRefund","makerRefund"]], quote, taking, program);
  assert.deepEqual(generated.map(p => p.name), ["take","take without makerRefund"]);
  const [full, stripped] = generated.map(p => p.instructions[0]);
  assert.deepEqual(full, createTakeInstruction(quote, taking, program));
  assert.deepEqual(stripped, createTakeInstruction(quote, {...taking,makerRefund:null}, program));
  assert(stripped.keys.some(k => k.pubkey.equals(taking.makerReceive) && k.isWritable));
  assert.equal(createTakeAccountPlans([["makerRefund"]], quote, {...taking,makerRefund:null}, program).length, 1);
  for (const role of ["makerReceive","__proto__"]) {
    assert.throws(() => createTakeAccountPlans([[role]], quote, taking, program), /not optional/);
  }
  if (process.argv[3]) {
    // This fixture has an optional signer and an optional vault PDA seeded by that signer.
    const {createDepositAccountPlans, createDepositInstruction} = require(resolve(process.argv[3]));
    const groups = [["authority"],["vault"],["authority","vault"],["vault","authority"]];
    const variants = createDepositAccountPlans(groups, {authority:approval}, program);
    assert.equal(variants.length, 4);
    const [base, withoutAuthority, withoutVault, neither] = variants.map(p => p.instructions[0]);
    assert(withoutAuthority.keys[0].pubkey.equals(program));
    assert.deepEqual(withoutAuthority.keys[1], base.keys[1]);
    assert(!withoutAuthority.keys[1].pubkey.equals(createDepositInstruction({authority:null}, program).keys[1].pubkey));
    assert.deepEqual(withoutVault.keys[0], base.keys[0]);
    assert(neither.keys.every(k => k.pubkey.equals(program) && !k.isSigner && !k.isWritable));
  }
  for (const lookupTables of [undefined, [table]]) {
    const after = [guard(10)];
    const pending = compareTransactionPlans(rpc, {...request, lookupTables, after, before: [guard(0)]});
    // Editing a draft while the network request is in flight cannot alter what gets signed.
    after[0].data[0] = 11;
    after.length = 0;
    const result = await pending;
    assert.deepEqual(result.results.map(r => r.status), ["passed", "passed", "rejected"]);
    assert.deepEqual(result.minimalGrants.map(r => r.name), ["plain"]);
    const chosen = result.minimalGrants[0];
    assert.equal(chosen.unitsConsumed, 22);
    assert(wires.some(w => Buffer.from(w).equals(Buffer.from(chosen.unsignedTransaction))));
    const tx = VersionedTransaction.deserialize(chosen.unsignedTransaction);
    assert.equal(tx.version, lookupTables ? 0 : "legacy");
    if (lookupTables) assert.equal(tx.message.addressTableLookups.length, 1);
    const message = tx.message.serialize();
    tx.sign([payer]);
    assert.deepEqual(tx.message.serialize(), message);
    assert(tx.signatures[0].some(b => b !== 0));
    assert(chosen.accounts.find(a => a.address === jar.toBase58()).writable);
  }
  assert.equal(tableReads, 1);
  const changedTable = new AddressLookupTableAccount({key:table.key, state:{...table.state,addresses:[other,jar]}});
  for (const actual of [changedTable, null]) {
    const observed = wires.length;
    const mismatch = await compareTransactionPlans({...rpc, getAddressLookupTable: async () => ({context:{slot:102},value:actual})},
      {...request,lookupTables:[table]});
    assert(mismatch.results.every(r => r.status === "ineligible"));
    assert.equal(wires.length, observed);
  }
  const bonus = await compareTransactionPlans(rpc, {...request, after: [guard(11)]});
  assert.deepEqual(bonus.minimalGrants.map(r => r.name), ["endorsed"]);
  assert.deepEqual(bonus.results.map(r => r.status), ["rejected", "rejected", "passed"]);
  const unavailableSigner = await compareTransactionPlans(rpc, {...request, additionalSigners: [], after: [guard(11)]});
  assert.equal(unavailableSigner.results[2].status, "ineligible");
  assert.deepEqual(unavailableSigner.minimalGrants, []);

  // Equal counts with different keys, or equal grants with different code,
  // leave both alternatives for the caller. A shared guard can promote a key.
  const alternatives = [other, key(7)].map((k, i) => ({name: String(i), instructions: [credit(meta(k, true))]}));
  const distinct = await compareTransactionPlans(rpc, {...request, alternatives});
  assert.equal(distinct.minimalGrants.length, 2);
  const promoted = await compareTransactionPlans(rpc, {...request, alternatives: plans.slice(0, 2),
    after: [ix(observer, [meta(jar), meta(other, true)], 10)]});
  assert.equal(promoted.minimalGrants.length, 2);
  const tooLarge = ix(program, [meta(jar, true)]);
  tooLarge.data = Buffer.alloc(1300);
  const invalid = await compareTransactionPlans(rpc, {...request, alternatives: [{name: "large", instructions: [tooLarge]}]});
  assert.equal(invalid.results[0].status, "ineligible");
  const unavailable = await compareTransactionPlans({...rpc, simulateTransaction: async () => {throw Error("offline");}}, request);
  assert(unavailable.results.every(r => r.status === "unavailable"));
  assert.equal(unavailable.minimalGrants.length, 0);
  await assert.rejects(compareTransactionPlans(rpc, {...request, after: []}), /outcome check/);
  await assert.rejects(compareTransactionPlans(rpc, {...request, alternatives: [plans[0], plans[0]]}), /distinct/);
  replay(process.argv[4] ?? resolve(__dirname, "../audit/conditional-accounts-2026-11-28/transaction-plans.json"));
  console.log("Verified all finalized signatures and outcomes, legacy and v0 choices, lookup grants and draft isolation.");
}
main().catch(e => {console.error(e); process.exitCode = 1;});
