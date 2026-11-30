// node scripts/test-field-outcomes-devnet.cjs <generated SDK index.js> <program ID> <local .so> <payer keyfile> <authority keyfile> <target/run-dir>
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const fs = require("node:fs");
const {createRequire} = require("node:module");
const path = require("node:path");
const {setTimeout: delay} = require("node:timers/promises");
const [sdkFile, programId, elfFile, payerFile, authorityFile, outArg] = process.argv.slice(2);
const sdkPath = path.resolve(sdkFile);
const sdk = require(sdkPath);
const fromSdk = createRequire(sdkPath);
const {Connection, Keypair, PublicKey, SystemProgram, Transaction} = fromSdk("@solana/web3.js");
const codec = createRequire(fromSdk.resolve("@solana/web3.js"))("bs58");
const base58 = codec.default ?? codec;
const connection = new Connection("https://api.devnet.solana.com", "finalized");
const program = new PublicKey(programId);
const out = path.resolve(outArg);
const relative = path.relative(path.resolve(__dirname, "../target"), out);
assert(relative && relative.split(path.sep)[0] !== ".." && !path.isAbsolute(relative));
const load = file => JSON.parse(fs.readFileSync(file, "utf8"));
const keypair = file => Keypair.fromSecretKey(Uint8Array.from(load(file)));
const hash = bytes => createHash("sha256").update(bytes).digest("hex");
const write = (file, obj) => {
  const dest = path.join(out, file + ".json");
  fs.writeFileSync(dest + ".tmp", JSON.stringify(obj, null, 2) + "\n");
  fs.renameSync(dest + ".tmp", dest);
};

async function main() {
  const genesis = await connection.getGenesisHash();
  assert.equal(genesis, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  const elf = fs.readFileSync(elfFile);
  const payer = keypair(payerFile), authority = keypair(authorityFile);
  assert(!payer.publicKey.equals(authority.publicKey));
  fs.mkdirSync(out, {recursive:true});
  const vaultKeyFile = path.join(out, "vault-keypair.json");
  if (!fs.existsSync(vaultKeyFile)) {
    fs.writeFileSync(vaultKeyFile, JSON.stringify([...Keypair.generate().secretKey]), {flag:"wx"});
  }
  const vault = keypair(vaultKeyFile);
  const accounts = {authority:authority.publicKey, vault:vault.publicKey, systemProgram:SystemProgram.programId};
  const spec = {cluster:"devnet", genesis, program:programId, elfSha256:hash(elf),
    payer:payer.publicKey.toBase58(), authority:authority.publicKey.toBase58(), vault:vault.publicKey.toBase58()};
  async function verifyDeployment(minContextSlot = 0) {
    const loader = new PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
    const config = {commitment:"finalized", minContextSlot};
    const executable = await connection.getAccountInfo(program, config);
    assert(executable?.executable && executable.owner.equals(loader) && executable.data.readUInt32LE() === 2);
    const data = await connection.getAccountInfo(new PublicKey(executable.data.subarray(4,36)), config);
    assert(data && data.owner.equals(loader) && data.data.readUInt32LE() === 3);
    assert.deepEqual(data.data.subarray(45), elf);
    return Number(data.data.readBigUInt64LE(4));
  }
  const deploymentSlot = await verifyDeployment();
  const snapshot = async minContextSlot => {
    const {value:[v,a]} = await connection.getMultipleAccountsInfoAndContext([vault.publicKey,authority.publicKey],
      {commitment:"finalized", minContextSlot});
    assert(a && a.owner.equals(SystemProgram.programId));
    if (!v) return {vault:null, authorityLamports:a.lamports};
    assert(v.owner.equals(program));
    sdk.assertVaultLayout(v.data);
    const state = sdk.decodeVault(v.data);
    assert(new PublicKey(state.authority).equals(authority.publicKey));
    return {vault:{dataSha256:hash(v.data), lamports:v.lamports, count:Buffer.from(state.depositCount).readUInt32LE(),
      balance:Number(Buffer.from(state.balance).readBigUInt64LE())}, authorityLamports:a.lamports};
  };
  const journal = path.join(out, "evidence.json");
  let evidence;
  if (fs.existsSync(journal)) {
    evidence = load(journal);
    assert.deepEqual(evidence.identity, spec);
    assert.equal(evidence.deploymentSlot, deploymentSlot);
  } else {
    const initial = await snapshot(deploymentSlot);
    assert.equal(initial.vault, null);
    evidence = {identity:spec, deploymentSlot, initial, steps:[]};
    write("evidence", evidence);
  }
  let index = 0;
  async function step(label, instructions, state, options = {}) {
    const previous = index ? evidence.steps[index-1].after : evidence.initial;
    const old = evidence.steps[index++];
    if (old) { assert.equal(old.label, label); return; }
    const expectedError = options.error ? {InstructionError:[0,options.error]} : null;
    const file = path.join(out, label + "-signed.json");
    let tx;
    if (fs.existsSync(file)) {
      tx = Transaction.from(Buffer.from(load(file), "base64"));
      assert(tx.feePayer.equals(payer.publicKey));
      assert.deepEqual(tx.instructions.map(i => i.data), instructions.map(i => i.data));
    } else {
      const observed = await snapshot(evidence.steps.at(-1)?.slot ?? deploymentSlot);
      assert.deepEqual(observed, previous);
      const {blockhash} = await connection.getLatestBlockhash("finalized");
      tx = new Transaction({feePayer:payer.publicKey, recentBlockhash:blockhash}).add(...instructions);
      tx.sign(payer, authority, ...(options.create ? [vault] : []));
      write(label + "-signed", tx.serialize().toString("base64"));
    }
    const signature = base58.encode(tx.signature);
    if (!(await connection.getSignatureStatuses([signature], {searchTransactionHistory:true})).value[0]) {
      assert((await connection.isBlockhashValid(tx.recentBlockhash, "confirmed")).value, "signed attempt expired");
      assert.equal(await connection.sendRawTransaction(tx.serialize(), {skipPreflight:!!expectedError}), signature);
    }
    let receipt;
    for (let attempt = 0; !receipt && attempt < 100; attempt++) {
      receipt = await connection.getTransaction(signature, {commitment:"finalized",maxSupportedTransactionVersion:0});
      if (!receipt) await delay(1500);
    }
    assert(receipt?.meta, signature);
    const meta = receipt.meta;
    assert.deepEqual(meta.err, expectedError);
    const after = await snapshot(receipt.slot);
    if (expectedError) {
      assert.deepEqual(previous, after);
      assert.deepEqual(meta.preBalances.slice(1), meta.postBalances.slice(1));
    }
    if (options.systemCpi) assert(meta.logMessages.includes("Program " + SystemProgram.programId + " success"));
    state(after);
    evidence.steps.push({label, signature, slot:receipt.slot, error:meta.err, units:meta.computeUnitsConsumed,
      fee:meta.fee, after, logs:meta.logMessages});
    write("evidence", evidence);
    console.log(label, signature, meta.computeUnitsConsumed);
  }
  const initial = evidence.initial.authorityLamports;
  const init = sdk.createInitializeInstruction({...accounts, payer:authority.publicKey}, program);
  assert(init.keys.find(k => k.pubkey.equals(vault.publicKey)).isSigner);
  await step("initialize", [init], s => {
    assert.equal(s.vault.count, 0); assert.equal(s.vault.balance, 0);
    assert.equal(s.vault.lamports + s.authorityLamports, initial);
  }, {create:true, systemCpi:true});
  const rent = evidence.steps[0].after.vault.lamports;
  const at = (count, balance) => s => {
    assert.equal(s.vault.count, count); assert.equal(s.vault.balance, balance);
    assert.equal(s.vault.lamports, rent + balance); assert.equal(s.authorityLamports, initial - rent - balance);
  };
  const bump = sdk.createBumpWholeVaultInstruction(accounts, program);
  const checked = n => sdk.createBumpCheckedInstruction({expectedCount:n}, accounts, program);
  const deposit = sdk.createDepositInstruction({amount:11n}, accounts, program);
  const credit = n => sdk.createDepositCheckedInstruction({amount:11n,expectedCredit:BigInt(n)}, accounts, program);
  for (const [ix, control, field, arg, bytes] of [
    [checked(1), bump, "deposit_count", "expected_count", [1,0,0,0]],
    [credit(10), deposit, "balance", "expected_credit", [10,0,0,0,0,0,0,0]],
  ]) {
    assert.deepEqual(ix.keys, control.keys);
    const [rule] = sdk.describeInstructionCalls(ix, program).outcomes;
    assert(rule.pubkey.equals(vault.publicKey)); assert.equal(rule.relation, "credit");
    assert.equal(rule.field, field); assert.equal(rule.argument, arg); assert.deepEqual([...rule.expectedBytes], bytes);
    assert.throws(() => sdk.describeInstructionCalls({...ix, data:ix.data.subarray(0,-1)}, program), /Truncated outcome operand/);
  }
  await step("ordinary-bump", [bump], at(1,0));
  await step("checked-bump", [checked(1)], at(2,0));
  await step("wrong-bump", [checked(2)], at(2,0), {error:"InvalidAccountData"});
  await step("ordinary-deposit", [deposit], at(3,11), {systemCpi:true});
  await step("checked-deposit", [credit(11)], at(4,22), {systemCpi:true});
  await step("wrong-deposit", [credit(10)], at(4,22), {systemCpi:true,error:"InvalidAccountData"});
  await step("later-instruction", [checked(1),bump], at(6,22));
  await step("close", [sdk.createCloseInstruction(accounts, program)], s => {
    assert.equal(s.vault, null); assert.equal(s.authorityLamports, initial);
  });
  assert.equal(await verifyDeployment(evidence.steps.at(-1).slot), deploymentSlot);
  evidence.finalized = true;
  write("evidence", evidence);
}
main().catch(err => { console.error(err.message); process.exitCode = 1; });
