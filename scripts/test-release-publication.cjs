// Exercise a deployed reviewer and publisher from empty accounts using their generated clients.
// node scripts/test-release-publication.cjs SDK_DIR RUN_DIR PAYER_KEYPAIR [local_rpc_url] [--guard PROGRAM]
// node scripts/test-release-publication.cjs SDK_DIR --replay EVIDENCE_JSON [local_rpc_url] [--guard PROGRAM]
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { createRequire } = require("node:module");
const { setTimeout: delay } = require("node:timers/promises");

const [sdkDir, runArg, inputFile] = process.argv.slice(2, 5);
const sdk = path.resolve(sdkDir);
const { Connection, Keypair, PublicKey, SYSVAR_INSTRUCTIONS_PUBKEY: history, SystemProgram,
  TransactionInstruction, TransactionMessage, VersionedTransaction } =
  createRequire(path.join(sdk, "package.json"))("@solana/web3.js");
const reviewer = require(path.join(sdk, "reviewer/js"));
const publisher = require(path.join(sdk, "publication/js"));
const options = process.argv.slice(5);
const guardAt = options.indexOf("--guard");
const guardId = guardAt < 0 ? undefined : new PublicKey(options.splice(guardAt, 2)[1]);
if (options.length > 1) throw new Error("Expected one RPC URL");
const rpcUrl = options[0] ?? "https://api.devnet.solana.com";
const local = new URL(rpcUrl).hostname === "127.0.0.1";
assert(local || rpcUrl === "https://api.devnet.solana.com");
const rpc = new Connection(rpcUrl, "confirmed");
const fromFile = file => Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(file))));
const contracts = publisher.accountFacts.JOINT;
assert.equal(contracts[0].sameOrigin, true);
const [publisherId, reviewerId, memoId] = contracts.slice(0, 3).map(step => new PublicKey(step.program));
const packageName = Buffer.from("hopper.pkg.00001");
const sequence = Buffer.from("00000001");
const digest = Buffer.from(createHash("sha256").update("Hopper signed release fixture").digest("hex"));
const statement = Buffer.concat([Buffer.from("hopper.release/1/"), packageName, sequence, digest]);

async function main() {
  const genesis = await rpc.getGenesisHash();
  if (!local) assert.equal(genesis, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  if (runArg === "--replay") {
    return replay(genesis, JSON.parse(fs.readFileSync(inputFile)));
  }
  const run = path.resolve(runArg);
  const payer = fromFile(inputFile);
  const programs = [reviewerId, publisherId, memoId];
  if (guardId) programs.push(guardId);
  const executables = await rpc.getMultipleAccountsInfo(programs, "finalized");
  assert(executables.every(account => account?.executable), "Expected executable program accounts");
  // A run has its own new keys and entries. Reconcile previously signed transactions before retrying.
  fs.mkdirSync(run, { recursive: false });
  function newSigner(name) {
    const key = Keypair.generate();
    fs.writeFileSync(path.join(run, name + "-keypair.json"), JSON.stringify([...key.secretKey]), { flag: "wx", mode: 0o600 });
    return key;
  }
  const builders = ["builder-a", "builder-b"].map(newSigner);
  const policies = ["policy-a", "policy-b"].map(newSigner);
  const entry = newSigner("entry"), manualEntry = newSigner("manual-entry");
  const report = { genesis, version: await rpc.getVersion(), programs: programs.map(String),
    payer: String(payer.publicKey), builders: builders.map(k => String(k.publicKey)),
    policies: policies.map(k => String(k.publicKey)), entry: String(entry.publicKey),
    manualEntry: String(manualEntry.publicKey), transactions: [] };
  async function send(name, instructions, keys, failureAt) {
    const block = await rpc.getLatestBlockhash();
    const message = new TransactionMessage({ payerKey: payer.publicKey, recentBlockhash: block.blockhash,
      instructions }).compileToV0Message();
    const tx = new VersionedTransaction(message);
    tx.sign([payer, ...keys]);
    const raw = Buffer.from(tx.serialize());
    const expected = failureAt === undefined ? null : { InstructionError: [failureAt, "InvalidArgument"] };
    const simulated = await rpc.simulateTransaction(tx, { sigVerify: true, commitment: "confirmed" });
    assert.deepEqual(simulated.value.err, expected, name + ": " + (simulated.value.logs ?? []).join("\n"));
    // The signed wire gives an operator the signature even after an ambiguous submission.
    fs.writeFileSync(path.join(run, name + ".wire"), raw, { flag: "wx" });
    const signature = await rpc.sendRawTransaction(raw, { skipPreflight: true, maxRetries: 4 });
    const confirmation = await rpc.confirmTransaction({ ...block, signature }, "finalized");
    assert.deepEqual(confirmation.value.err, expected, name);
    let landed;
    for (let attempt = 0; attempt < 12 && !landed; attempt++) {
      landed = await rpc.getTransaction(signature, { commitment: "finalized", maxSupportedTransactionVersion: 0 });
      if (!landed) await delay(1000);
    }
    assert(landed?.meta && landed.meta.computeUnitsConsumed > 0);
    assert.deepEqual(landed.meta.err, expected);
    assert.deepEqual(Buffer.from(landed.transaction.message.serialize()), Buffer.from(message.serialize()));
    report.transactions.push({ name, signature, slot: landed.slot, err: expected, cu: landed.meta.computeUnitsConsumed,
      fee: landed.meta.fee, bytes: raw.length, wireBase64: raw.toString("base64") });
    console.log(name, signature, landed.meta.computeUnitsConsumed, "CU");
  }
  const makePolicies = policies.map((policy, i) => reviewer.createInitializePolicyInstruction(
    { package: packageName, builder: builders[i].publicKey.toBytes() },
    { maintainer: payer.publicKey, policy: policy.publicKey, systemProgram: SystemProgram.programId }, reviewerId));
  const makeEntry = target => publisher.createInitializeEntryInstruction(
    { firstPolicy: policies[0].publicKey.toBytes(), secondPolicy: policies[1].publicKey.toBytes() },
    { payer: payer.publicKey, entry: target.publicKey, systemProgram: SystemProgram.programId }, publisherId);
  await send("initialize", [...makePolicies, makeEntry(entry), makeEntry(manualEntry)], [...policies, entry, manualEntry]);
  const created = await rpc.getMultipleAccountsInfo([...policies, entry].map(k => k.publicKey), "finalized");
  for (const [i, account] of created.entries()) {
    assert(account.owner.equals(i < 2 ? reviewerId : publisherId));
    if (i === 2) continue;
    const policy = reviewer.decodeReleasePolicy(account.data);
    assert.equal(policy.enabled, 1);
    assert.deepEqual(Buffer.from(policy.package), packageName);
    assert(new PublicKey(policy.builder).equals(builders[i].publicKey));
    assert(new PublicKey(policy.maintainer).equals(payer.publicKey));
  }
  const memo = () => new TransactionInstruction({ programId: memoId, data: statement,
    keys: [payer, ...builders].map(k => ({ pubkey:k.publicKey, isSigner:true, isWritable:false })) });
  const review = (i, memoAt) => reviewer.createReviewJointInstruction({ memoAt, builderRole:i + 1 },
    { instructions: history, policy: policies[i].publicKey }, reviewerId);
  const publish = () => publisher.createPublishJointInstruction({ reviews: Buffer.alloc(4, 255) },
    { instructions:history, entry:entry.publicKey }, publisherId);
  const roots = [memo(), memo()];
  const a = review(0, 0), b = review(1, 1), rejected = publish();
  const draft = [roots[0], roots[1], a, b, rejected];
  assert.throws(() => publisher.linkAccountFacts(draft, [
    { contract: contracts, tree:[rejected, [a, roots[0]], [b, roots[1]]] }], payer.publicKey), RangeError);
  // Bypass the wallet check to exercise the program on a signed, well-formed mismatch.
  rejected.data.writeUInt16LE(2, 1);
  rejected.data.writeUInt16LE(3, 3);
  await send("different-origins", draft, builders, 4);
  assert.deepEqual((await rpc.getAccountInfo(entry.publicKey, "finalized")).data, created[2].data);
  const last = review(1, 65535), approved = publish();
  const linked = publisher.linkAccountFacts([roots[0], a, last, approved], [
    { contract: contracts, tree:[approved, [a, roots[0]], [last, roots[0]]] }], payer.publicKey);
  if (guardId) {
    const guards = require(path.join(sdk, "guards/js"));
    const check = (target, expected) => guards.createRequireReleaseInstruction(
      { publishedAt: 3, entry: target.toBytes(), digest: expected }, { instructions: history }, guardId);
    for (const [name, guard] of [
      ["wrong-digest", check(entry.publicKey, Buffer.alloc(64))],
      ["wrong-entry", check(manualEntry.publicKey, digest)],
    ]) {
      await send(name, [...linked, guard], builders, 4);
      assert.deepEqual((await rpc.getAccountInfo(entry.publicKey, "finalized")).data, created[2].data);
    }
    await send("guarded-publication", [...linked, check(entry.publicKey, digest)], builders);
  } else {
    await send("common-origin", linked, builders);
  }
  const manual = publisher.createPublishJointManualInstruction({ reviews: Buffer.alloc(4, 255) },
    { instructions:history, entry:manualEntry.publicKey }, publisherId);
  const manualDraft = publisher.linkAccountFacts([roots[0], a, last, manual], [
    { contract:publisher.accountFacts.JOINT_MANUAL, tree:[manual, [a, roots[0]], [last, roots[0]]] }], payer.publicKey);
  await send("manual-control", manualDraft, builders);
  const final = await rpc.getAccountInfo(entry.publicKey, "finalized");
  assert.deepEqual((await rpc.getAccountInfo(manualEntry.publicKey, "finalized")).data, final.data);
  const result = publisher.decodeQuorumEntry(final.data);
  assert(new PublicKey(result.firstPolicy).equals(policies[0].publicKey));
  assert(new PublicKey(result.secondPolicy).equals(policies[1].publicKey));
  assert.deepEqual(Buffer.from(result.sequence), sequence);
  assert.deepEqual(Buffer.from(result.digest), digest);
  report.entryBeforeHex = created[2].data.toString("hex");
  report.entryAfterHex = final.data.toString("hex");
  fs.writeFileSync(path.join(run, "evidence.json"), JSON.stringify(report, null, 2) + "\n", { flag: "wx" });
}

async function replay(genesis, report) {
  assert.equal(genesis, report.genesis);
  const programs = [reviewerId, publisherId, memoId];
  if (guardId) programs.push(guardId);
  assert.deepEqual(report.programs, programs.map(String));
  const cases = guardId ? ["wrong-digest", "wrong-entry", "guarded-publication"] : ["common-origin"];
  assert.deepEqual(report.transactions.map(tx => tx.name), ["initialize", "different-origins", ...cases, "manual-control"]);
  for (const tx of report.transactions) {
    const response = await fetch(rpcUrl, { method: "POST", headers: {"Content-Type":"application/json"},
      body: JSON.stringify({ jsonrpc:"2.0", id:1, method:"getTransaction", params:[tx.signature,
        { commitment:"finalized", encoding:"base64", maxSupportedTransactionVersion:0 }] }) });
    assert(response.ok, "Fetching " + tx.signature + " returned " + response.status);
    const { result } = await response.json();
    assert(result?.meta, "Missing finalized transaction " + tx.signature);
    assert.deepEqual(result.transaction, [tx.wireBase64, "base64"]);
    assert.equal(Buffer.from(tx.wireBase64, "base64").length, tx.bytes);
    assert.equal(result.slot, tx.slot);
    assert.equal(result.meta.computeUnitsConsumed, tx.cu);
    assert.equal(result.meta.fee, tx.fee);
    const refused = ["different-origins", "wrong-digest", "wrong-entry"].includes(tx.name);
    assert.deepEqual(tx.err, refused ? { InstructionError:[4,"InvalidArgument"] } : null);
    if (guardId && cases.includes(tx.name)) {
      const message = VersionedTransaction.deserialize(Buffer.from(tx.wireBase64, "base64")).message;
      assert.equal(message.compiledInstructions.length, 5);
      assert(message.staticAccountKeys[message.compiledInstructions[4].programIdIndex].equals(guardId));
    }
    assert.deepEqual(result.meta.err, tx.err);
  }
  const final = Buffer.from(report.entryAfterHex, "hex");
  const decoded = publisher.decodeQuorumEntry(final);
  assert.deepEqual([decoded.firstPolicy, decoded.secondPolicy].map(bytes => String(new PublicKey(bytes))), report.policies);
  assert.deepEqual(Buffer.from(decoded.sequence), sequence);
  assert.deepEqual(Buffer.from(decoded.digest), digest);
  const entries = await rpc.getMultipleAccountsInfo([report.entry, report.manualEntry].map(key => new PublicKey(key)), "finalized");
  for (const entry of entries) {
    assert(entry.owner.equals(publisherId));
    assert.deepEqual(entry.data, final);
  }
  console.log("Verified", report.transactions.length, "finalized transactions, signed wire bytes, compute, fees and both publication entries.");
}
main().then(() => process.exit(0), error => { console.error(error); process.exit(1); });
