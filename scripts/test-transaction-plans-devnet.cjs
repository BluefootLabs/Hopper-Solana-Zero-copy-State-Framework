// Exercise a generated Hopper client against the native System Program, Hopper
// escrow, classic SPL Token and Lighthouse. All submitted transfers use the
// archived devnet test wallets. The fee payer is separate from the recipients.
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const {readFileSync, writeFileSync, existsSync, mkdirSync, renameSync} = require("node:fs");
const {createRequire} = require("node:module");
const {join, resolve, relative, isAbsolute, sep} = require("node:path");
const {setTimeout: delay} = require("node:timers/promises");
const [sdkArg, outArg, payerFile, fixtureDir] = process.argv.slice(2);
const sdkPath = resolve(sdkArg), out = resolve(outArg), root = resolve(__dirname, "..");
const runDirectory = relative(join(root, "target"), out);
assert(runDirectory && !isAbsolute(runDirectory) && runDirectory.split(sep)[0] !== "..");
const fromSdk = createRequire(sdkPath), sdk = require(sdkPath);
const {AddressLookupTableAccount, Connection, Keypair, PublicKey, SystemProgram, TransactionInstruction, TransactionMessage,
  VersionedTransaction} = fromSdk("@solana/web3.js");
const codec = createRequire(fromSdk.resolve("@solana/web3.js"))("bs58");
const bs58 = codec.default ?? codec;
const endpoint = "https://api.devnet.solana.com";
const connection = new Connection(endpoint, "confirmed");
const json = path => JSON.parse(readFileSync(path, "utf8"));
const baseline = json(join(root, "audit/conditional-accounts-2026-11-28/evidence.json"));
const original = json(join(root, "audit/devnet-evidence-2026-09-30/escrow-round12/accounts.json"));
const a = Object.fromEntries(Object.entries({...original, ...baseline.restoredAccounts, program: baseline.program})
  .map(([k,v]) => [k, new PublicKey(v)]));
const lighthouse = new PublicKey("L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95");
const hash = bytes => createHash("sha256").update(bytes).digest("hex");
const store = (name, value) => {
  const path = join(out, name + ".json");
  writeFileSync(path + ".tmp", JSON.stringify(value, null, 2) + "\n");
  renameSync(path + ".tmp", path);
};
const saved = name => existsSync(join(out, name + ".json")) && json(join(out, name + ".json"));
const signer = (file, key) => {
  const k = Keypair.fromSecretKey(Uint8Array.from(json(file)));
  assert(k.publicKey.equals(key));
  return k;
};
const signers = new Map();
function check(account, amount, token = false) {
  // Lighthouse AssertAccountInfo::Lamports or AssertTokenAccount::Amount, equal.
  const data = Buffer.alloc(12);
  data.set([token ? 9 : 5, 1, token ? 2 : 0]);
  data.writeBigUInt64LE(BigInt(amount), 3);
  return new TransactionInstruction({programId: lighthouse, keys: [{pubkey: account, isWritable: false, isSigner: false}], data});
}
const transfer = (fromPubkey, toPubkey, lamports) => SystemProgram.transfer({fromPubkey, toPubkey, lamports});
const names = result => result.minimalGrants.map(p => p.name);
function summary(result) {
  return {minimalGrants: names(result), blockhash: result.blockhash, results: result.results.map(plan => {
    if (plan.status !== "passed") return plan;
    const {unsignedTransaction, ...rest} = plan;
    return {...rest, messageSha256: hash(VersionedTransaction.deserialize(unsignedTransaction).message.serialize())};
  })};
}
async function finalized(signature) {
  for (let i = 0; i < 90; i++) {
    const receipt = await connection.getTransaction(signature, {commitment: "finalized", maxSupportedTransactionVersion: 0});
    if (receipt) return receipt;
    await delay(1500);
  }
  throw Error("Still awaiting finalized transaction " + signature);
}
// Journal before submission. Restarting after an ambiguous response reuses
// the same signature, and the on-chain preconditions also prevent a double credit.
async function land(label, make, expectedErrorIndex) {
  let pending = saved(label + "-pending");
  if (!pending) {
    const tx = await make();
    const keys = tx.message.staticAccountKeys.slice(0, tx.message.header.numRequiredSignatures);
    tx.sign(keys.map(k => signers.get(k.toBase58())));
    pending = {signature: bs58.encode(tx.signatures[0]), wire: Buffer.from(tx.serialize()).toString("base64")};
    store(label + "-pending", pending);
  }
  const wire = Buffer.from(pending.wire, "base64"), tx = VersionedTransaction.deserialize(wire);
  const [status] = (await connection.getSignatureStatuses([pending.signature], {searchTransactionHistory: true})).value;
  if (!status) {
    const live = await connection.isBlockhashValid(tx.message.recentBlockhash, {commitment: "confirmed"});
    if (!live.value) throw Error("Expired signed attempt. Inspect its finalized history before a fresh run: " + pending.signature);
    assert.equal(await connection.sendRawTransaction(wire, {skipPreflight: expectedErrorIndex !== null}), pending.signature);
  }
  const receipt = await finalized(pending.signature);
  assert(receipt.meta);
  assert.deepEqual(Buffer.from(receipt.transaction.message.serialize()), Buffer.from(tx.message.serialize()));
  assert.deepEqual(receipt.transaction.signatures, tx.signatures.map(s => bs58.encode(s)));
  if (expectedErrorIndex === null) assert.equal(receipt.meta.err, null);
  else {
    assert.equal(receipt.meta.err.InstructionError[0], expectedErrorIndex);
    assert(receipt.meta.logMessages.some(line => line.startsWith("Program " + lighthouse.toBase58() + " failed")));
    // Every account except the dedicated fee payer rolls back.
    assert.deepEqual(receipt.meta.preBalances.slice(1), receipt.meta.postBalances.slice(1));
  }
  return {signature: pending.signature, version: tx.version, slot: receipt.slot, error: receipt.meta.err, fee: receipt.meta.fee,
    units: receipt.meta.computeUnitsConsumed, messageSha256: hash(tx.message.serialize()), wireBase64: pending.wire,
    preBalances: receipt.meta.preBalances, postBalances: receipt.meta.postBalances,
    keys: tx.message.staticAccountKeys.map(k => k.toBase58()), logs: receipt.meta.logMessages};
}
async function main() {
  const genesis = await connection.getGenesisHash();
  assert.equal(genesis, baseline.genesis);
  mkdirSync(out, {recursive: true});
  // Read-only mode: <sdk> <out> --lookup-table <public devnet table>. No keypairs.
  if (payerFile === "--lookup-table") {
    const {context,value:table} = await connection.getAddressLookupTable(new PublicKey(fixtureDir), {commitment:"finalized"});
    assert(table && table.isActive());
    const addresses = table.state.addresses.slice(0,100);
    const infos = await connection.getMultipleAccountsInfo(addresses, {commitment:"finalized",minContextSlot:context.slot});
    const index = infos.findIndex((info,i) => info && !addresses[i].equals(a.payer) && !addresses[i].equals(lighthouse));
    assert(index >= 0);
    const watched = addresses[index];
    const owner = new TransactionInstruction({programId:lighthouse,keys:[{pubkey:watched,isSigner:false,isWritable:false}],
      data:Buffer.concat([Buffer.from([5,1,2]),infos[index].owner.toBuffer(),Buffer.from([0])])});
    // The fee payer and observer are static. Only the observed address is loaded from the table.
    const request = {payer:a.payer, alternatives:[{name:"read",instructions:[]}], after:[owner], lookupTables:[table],
      commitment:"finalized", minContextSlot:context.slot};
    const real = await sdk.compareTransactionPlans(connection, request);
    assert.deepEqual(names(real), ["read"]);
    const tx = VersionedTransaction.deserialize(real.minimalGrants[0].unsignedTransaction);
    assert.deepEqual([...tx.message.addressTableLookups[0].readonlyIndexes],[index]);
    // A mismatched cached entry must be refused before simulation can be attributed to that address.
    const cached = [...table.state.addresses];
    const wrong = Keypair.generate().publicKey;
    cached[index] = wrong;
    const staleTable = new AddressLookupTableAccount({key:table.key,state:{...table.state,addresses:cached}});
    const differentOwnerCheck = new TransactionInstruction({programId:lighthouse, data:owner.data,
      keys:[{pubkey:wrong,isSigner:false,isWritable:false}]});
    const mismatch = await sdk.compareTransactionPlans(connection, {...request, lookupTables:[staleTable], after:[differentOwnerCheck]});
    assert.equal(mismatch.results[0].status,"ineligible");
    assert.match(mismatch.results[0].reason,/indices resolve to different addresses/);
    store("lookup-check",{genesis,table:table.key,index,address:watched,owner:infos[index].owner,contextSlot:context.slot,
      live:summary(real),stale:mismatch.results[0]});
    console.log("Matched the public table and refused the mismatched cached index.", table.key.toBase58(), index);
    return;
  }
  for (const [name, path] of [["payer", payerFile], ["maker", join(fixtureDir,"maker.json")], ["taker", join(fixtureDir,"taker.json")]]) {
    signers.set(a[name].toBase58(), signer(path, a[name]));
  }
  const tracked = ["maker", "taker", "outsider"];
  const snapshot = async () => (await connection.getMultipleAccountsInfo(tracked.map(n => a[n]), "finalized")).map(info => {
    assert(info && info.owner.equals(SystemProgram.programId) && info.data.length === 0);
    return info.lamports;
  });
  const initial = saved("initial") || await snapshot();
  store("initial", initial);
  const target = initial[1];
  const compare = (alternatives, before, after, additionalSigners) => sdk.compareTransactionPlans(connection, {
    payer: a.payer, additionalSigners, alternatives, before, after, commitment: "confirmed", lookupTables: [],
  });
  const native = [
    {name:"ten", instructions:[transfer(a.maker, a.taker, 10)]},
    {name:"eleven", instructions:[transfer(a.maker, a.taker, 11)]},
    {name:"eleven-extra-write", instructions:[transfer(a.maker, a.taker, 11), transfer(a.maker, a.outsider, 0)]},
  ];
  const preview = n => compare(native, [check(a.taker, target)], [check(a.taker, target + n)], [a.maker]);
  let comparisons = saved("comparisons");
  if (!comparisons) {
    const {blockhash} = await connection.getLatestBlockhash();
    const unguarded = [];
    for (const [i, plan] of native.slice(0,2).entries()) {
      const tx = new VersionedTransaction(new TransactionMessage({payerKey:a.payer, recentBlockhash:blockhash,
        instructions:plan.instructions}).compileToV0Message());
      const {context,value} = await connection.simulateTransaction(tx, {commitment:"confirmed", sigVerify:false,
        accounts:{encoding:"base64", addresses:[a.taker.toBase58()]}});
      assert.equal(value.err, null);
      assert.equal(value.accounts[0].lamports, target + 10 + i);
      unguarded.push({name:plan.name, slot:context.slot, credit:value.accounts[0].lamports-target, units:value.unitsConsumed});
    }
    const ten = await preview(10), eleven = await preview(11);
    assert.deepEqual(names(ten), ["ten"]);
    assert.deepEqual(names(eleven), ["eleven"]);
    assert.deepEqual(eleven.results.map(p => p.status), ["rejected","passed","passed"]);
    const assetNames = ["state", "vault", "maker_b", "taker_a"];
    const [state, vault, makerB, takerA] = await connection.getMultipleAccountsInfo(assetNames.map(n => a[n]), "finalized");
    assert.equal(state, null); assert.equal(vault, null);
    assert(makerB.owner.equals(a.token) && takerA.owner.equals(a.token));
    const startingB = makerB.data.readBigUInt64LE(64), startingA = takerA.data.readBigUInt64LE(64);
    const [vaultAuthority] = PublicKey.findProgramAddressSync([Buffer.from("escrow-vault"), a.state.toBuffer()], a.program);
    const common = {maker:a.maker, escrow:a.state, vaultAuthority, vault:a.vault, mintA:a.mint_a, mintB:a.mint_b,
      makerReceive:a.maker_b, tokenProgram:a.token};
    const quote = {amountOffered:1000n, amountWanted:2000n};
    const make = sdk.createMakeInstruction(quote, {...common, makerSource:a.maker_a, systemProgram:SystemProgram.programId}, a.program);
    const taking = {...common, taker:a.taker, takerSource:a.taker_b, takerReceive:a.taker_a};
    const variants = sdk.createTakeAccountPlans([["makerRefund"]], quote, {...taking, makerRefund:a.maker_a}, a.program);
    assert.deepEqual(variants.map(plan => plan.name), ["take", "take without makerRefund"]);
    const [broad,narrow] = variants.map(plan => plan.instructions[0]);
    assert.deepEqual(narrow, sdk.createTakeInstruction(quote, taking, a.program));
    const tipData = Buffer.alloc(10);
    tipData[0] = 12; tipData.writeBigUInt64LE(1n, 1); tipData[9] = 6;
    const tip = new TransactionInstruction({programId:a.token, data:tipData, keys:[a.taker_b,a.mint_b,a.maker_b,a.taker]
      .map((pubkey,i) => ({pubkey,isWritable:i === 0 || i === 2,isSigner:i === 3}))});
    const alternatives = [{name:"make-take-narrow",instructions:[make,narrow]}, {name:"make-take-broad",instructions:[make,broad]},
      {name:"make-take-plus-one",instructions:[make,narrow,tip]}];
    const escrow = n => compare(alternatives, [check(a.maker_b,startingB,true),check(a.taker_a,startingA,true)],
      [check(a.maker_b,startingB+n,true),check(a.taker_a,startingA+1000n,true)], [a.maker,a.taker,a.state,a.vault]);
    const exact = await escrow(2000n), extra = await escrow(2001n);
    assert.deepEqual(names(exact), ["make-take-narrow","make-take-broad"]);
    assert.deepEqual(names(extra), ["make-take-plus-one"]);
    const grants = p => p.accounts.map(g => [g.address, g.signer, g.writable]).sort();
    assert.deepEqual(grants(exact.results[0]), grants(exact.results[1]));
    comparisons = {unguarded, ten:summary(ten), eleven:summary(eleven), escrowExact:summary(exact), escrowExtra:summary(extra)};
    store("comparisons", comparisons);
  }
  const wrong = await land("wrong-outcome", async () => {
    const {blockhash} = await connection.getLatestBlockhash();
    return new VersionedTransaction(new TransactionMessage({payerKey:a.payer, recentBlockhash:blockhash,
      instructions:[check(a.taker,target), ...native[0].instructions, check(a.taker,target+11)]}).compileToV0Message());
  }, 2);
  const selected = await land("selected", async () => {
    const result = await preview(11);
    assert.deepEqual(names(result), ["eleven"]);
    store("signed-choice", summary(result));
    return VersionedTransaction.deserialize(result.minimalGrants[0].unsignedTransaction);
  }, null);
  const signedChoice = saved("signed-choice");
  assert.equal(selected.messageSha256, signedChoice.results.find(p => p.name === "eleven").messageSha256);
  const recipient = selected.keys.indexOf(a.taker.toBase58());
  assert.equal(selected.postBalances[recipient] - selected.preBalances[recipient], 11);
  const restored = await land("restored", async () => {
    const r = await compare([{name:"restore", instructions:[transfer(a.taker,a.maker,11)]}],
      [check(a.taker,target+11)], [check(a.taker,target)], [a.taker]);
    assert.deepEqual(names(r), ["restore"]);
    return VersionedTransaction.deserialize(r.minimalGrants[0].unsignedTransaction);
  }, null);
  assert.deepEqual(await snapshot(), initial);
  store("evidence", {genesis, escrowProgram:baseline.program, lighthouse:lighthouse.toBase58(), comparisons, signedChoice,
    wrong, selected, restored, restoredLamports:Object.fromEntries(tracked.map((n,i) => [a[n].toBase58(),initial[i]]))});
  console.log("Finalized wrong-outcome refusal, selected eleven and full restoration.", selected.signature);
}
main().catch(e => {console.error(e); process.exitCode = 1;});
