// Run with Agave 4.4.2 and @coral-xyz/anchor 0.32.1 on a disposable local ledger.
const anchor = require("@coral-xyz/anchor");
const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const w = anchor.web3;
const digest = data => createHash("sha256").update(data).digest("hex");
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function waitFor(action, name) {
  for (let i = 0; i < 120; i++) {
    const result = await action();
    if (result) return result;
    await sleep(250);
  }
  throw Error("Timed out waiting for " + name);
}

async function main() {
  const [reference, candidate, callerElf, snapshot, output] = process.argv.slice(2).map(f => path.resolve(f));
  assert(output && !fs.existsSync(output), "supply four inputs and a fresh receipt path");
  assert.equal(digest(fs.readFileSync(reference)), "c422b22f3eefe86dd55878a4f505b9c68c26e241dc96af1573ca032b24b8ee3f");
  const idl = require("./port/idl.json");
  const pool = new w.PublicKey("7vWRTPPBq3aNaJZsrfterTz1BSjht4YSHBXJwnbuV6SC");
  const original = fs.readFileSync(snapshot);
  assert.equal(digest(original), "b8717a43b6266ecf1f788c4606795d43751340a67aeaa9e7acc2bc9458af6f74");
  const id = new w.PublicKey(idl.address);
  const caller = w.Keypair.generate().publicKey;
  const payer = w.Keypair.generate();
  const other = w.Keypair.generate();
  const port = Number(process.env.HOPPER_TEST_RPC_PORT || 22271);
  const url = "http://127.0.0.1:" + port;
  const rpc = new w.Connection(url, "confirmed");
  const provider = new anchor.AnchorProvider(rpc, new anchor.Wallet(payer), {commitment: "confirmed"});
  const program = new anchor.Program(idl, provider);
  const coder = program.coder.accounts;
  const decoded = coder.decode("whirlpool", original);
  const config = decoded.whirlpoolsConfig;
  const configData = await coder.encode("whirlpoolsConfig", {
    feeAuthority: payer.publicKey, collectProtocolFeesAuthority: other.publicKey,
    rewardEmissionsSuperAuthority: other.publicKey, defaultProtocolFeeRate: 0, featureFlags: 0,
  });
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), "whirlpool-fee-replay-"));
  function write(name, value) {
    const file = path.join(folder, name + ".json");
    fs.writeFileSync(file, JSON.stringify(value), {mode: 0o600, flag: "wx"});
    return file;
  }
  function genesis(pubkey, bytes) {
    return write(pubkey.toBase58(), {pubkey: pubkey.toBase58(), account: {
      executable: false, owner: id.toBase58(), lamports: 15_000_000, rentEpoch: 0,
      data: [bytes.toString("base64"), "base64"], space: bytes.length,
    }});
  }
  const payerFile = write("payer", [...payer.secretKey]);
  const buffer = write("buffer", [...w.Keypair.generate().secretKey]);
  const validatorVersion = execFileSync("solana-test-validator", ["--version"], {encoding:"utf8"}).trim();
  const cli = (...args) => JSON.parse(execFileSync("solana", [
    "--url", url, "--keypair", payerFile, "--commitment", "confirmed", "--output", "json", ...args,
  ], {encoding: "utf8", timeout: 240000}));
  const log = fs.openSync(path.join(folder, "validator.log"), "w");
  const validator = spawn("solana-test-validator", [
    "--log", "--ledger", path.join(folder, "ledger"), "--bind-address", "127.0.0.1",
    "--rpc-port", String(port), "--faucet-port", String(port+2), "--dynamic-port-range", (port+10)+"-"+(port+50),
    "--mint", payer.publicKey.toBase58(), "--upgradeable-program", id.toBase58(), reference, payer.publicKey.toBase58(),
    "--upgradeable-program", caller.toBase58(), callerElf, payer.publicKey.toBase58(),
    "--account", pool.toBase58(), genesis(pool, original), "--account", config.toBase58(), genesis(config, configData),
  ], {cwd: folder, stdio: ["ignore",log,log]});
  const stopped = new Promise(resolve => validator.once("exit", resolve));
  async function image(address, elf, immutable = false) {
    const loader = new w.PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
    const info = await rpc.getAccountInfo(address);
    assert(info.executable && info.owner.equals(loader) && info.data.readUInt32LE() === 2);
    const pd = await rpc.getAccountInfo(new w.PublicKey(info.data.subarray(4,36)));
    assert(pd.owner.equals(loader) && pd.data.readUInt32LE() === 3);
    if (immutable) assert.equal(pd.data[12], 0);
    const expected = fs.readFileSync(elf);
    assert.deepEqual(pd.data.subarray(45,45+expected.length), expected);
    assert(pd.data.subarray(45+expected.length).every(byte => byte === 0));
    return {sha256: digest(expected), bytes: expected.length, slot: Number(pd.data.readBigUInt64LE(4))};
  }
  const transactions = [];
  const received = [];
  async function state(fee) {
    const expected = await coder.encode("whirlpool", {...decoded, feeRate: fee});
    const [p,c] = await rpc.getMultipleAccountsInfo([pool,config]);
    assert.deepEqual(p.data, expected);
    assert.deepEqual(c.data, configData);
    for (const account of [p,c]) {
      assert(account.owner.equals(id));
      assert.equal(account.lamports, 15_000_000);
    }
    return digest(expected);
  }
  try {
    await waitFor(async () => {
      if (validator.exitCode !== null) throw Error(fs.readFileSync(path.join(folder,"validator.log"),"utf8").slice(-1800));
      try { return await rpc.getSlot() >= 3; } catch { return false; }
    }, "validator genesis");
    const before = await image(id,reference);
    const freeze = cli("program","set-upgrade-authority",caller.toBase58(),"--final");
    const frozen = await image(caller,callerElf,true);
    const historicalHash = await state(decoded.feeRate);
    const listener = program.account.whirlpool.subscribe(pool, "confirmed");
    listener.on("change", account => received.push({feeRate:account.feeRate, whirlpoolsConfig:account.whirlpoolsConfig.toBase58()}));
    let current = decoded.feeRate;
    async function set(label, rate, error, authority = payer) {
      const inner = await program.methods.setFeeRate(rate).accountsStrict({
        whirlpoolsConfig:config, whirlpool:pool, feeAuthority:authority.publicKey,
      }).instruction();
      const ix = new w.TransactionInstruction({programId:caller, data:inner.data, keys:[
        ...inner.keys, {pubkey:id, isSigner:false, isWritable:false},
      ]});
      const tx = new w.Transaction().add(ix);
      const block = await rpc.getLatestBlockhash();
      tx.recentBlockhash = block.blockhash;
      tx.feePayer = payer.publicKey;
      tx.sign(...(authority === payer ? [payer] : [payer,authority]));
      const start = received.length;
      const signature = await rpc.sendRawTransaction(tx.serialize(), {skipPreflight:true});
      const status = await rpc.confirmTransaction({...block, signature}, "confirmed");
      const expected = error == null ? null : {InstructionError:[0,{Custom:error}]};
      assert.deepEqual(status.value.err, expected);
      const info = await waitFor(() => rpc.getTransaction(signature,{commitment:"confirmed",maxSupportedTransactionVersion:0}),label);
      assert.deepEqual(info.meta.err,expected);
      assert(info.meta.logMessages.includes("Program "+id+" invoke [2]"));
      if (error == null) {
        await waitFor(() => received.slice(start).some(event => event.feeRate === rate && event.whirlpoolsConfig === config.toBase58()),"Anchor account change");
        current = rate;
      }
      const poolSha256 = await state(current);
      transactions.push({label,signature,slot:info.slot,cu:info.meta.computeUnitsConsumed,wire:inner.data.toString("hex"),error:expected,poolSha256});
    }
    const firstRate = decoded.feeRate === 123 ? 124 : 123;
    await set("original set",firstRate);
    await set("original over limit",65535,6028);
    await set("original wrong authority",firstRate,2012,other);
    await set("original restore",decoded.feeRate);
    const upgrade = cli("program","deploy",candidate,"--program-id",id.toBase58(),"--buffer",buffer,"--use-rpc");
    const after = await image(id,candidate);
    const upgraded = await rpc.getTransaction(upgrade.signature,{commitment:"confirmed",maxSupportedTransactionVersion:0});
    assert(upgraded?.meta && upgraded.meta.err === null && upgraded.slot === after.slot);
    await waitFor(async () => await rpc.getSlot() > after.slot,"upgraded program active");
    assert.equal(await state(decoded.feeRate), historicalHash);
    await set("Hopper set",firstRate);
    await set("Hopper over limit",65535,6028);
    await set("Hopper wrong authority",firstRate,2012,other);
    for (let i=0;i<3;i++) {
      const a=transactions[i], b=transactions[i+4];
      assert.equal(a.wire,b.wire);
      assert.equal(a.poolSha256,b.poolSha256);
      assert.deepEqual(a.error,b.error);
    }
    await image(caller,callerElf,true);
    await program.account.whirlpool.unsubscribe(pool);
    const result = {cluster:"local",validatorVersion,anchorVersion:require("@coral-xyz/anchor/package.json").version,
      program:id.toBase58(),pool:pool.toBase58(),config:config.toBase58(), historicalHash,configSha256:digest(configData),
      caller:caller.toBase58(),frozen,freeze,before,after,upgrade:upgrade.signature,transactions,received};
    fs.writeFileSync(output,JSON.stringify(result,null,2)+"\n",{flag:"wx"});
  } finally {
    validator.kill("SIGTERM");
    await Promise.race([stopped,sleep(4000)]);
    if (validator.exitCode === null && validator.signalCode === null) validator.kill("SIGKILL");
    await stopped;
    fs.closeSync(log);
    fs.rmSync(folder,{recursive:true,force:true});
  }
}
main().then(()=>process.exit(0),error=>{console.error(error);process.exit(1)});
