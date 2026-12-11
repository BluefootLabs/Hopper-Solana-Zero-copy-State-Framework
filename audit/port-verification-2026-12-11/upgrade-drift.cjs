// Run with the reference ELF, the Hopper ELF and a new receipt path.
const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const { createRequire } = require("node:module");
const { tmpdir } = require("node:os");
const path = require("node:path");
const dep = createRequire(require.resolve("@drift-labs/sdk/package.json"));
const { TokenFaucet } = dep("./lib/node/tokenFaucet");
const { BN } = dep("@coral-xyz/anchor");
const w = dep("@solana/web3.js");
const token = dep("@solana/spl-token");

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const hash = data => createHash("sha256").update(data).digest("hex");
const id = new w.PublicKey("V4v1mQiAdLz4qwckEb45WqHYceYizoib39cDBHSWfaB");

async function checkImage(rpc, elf) {
  const account = await rpc.getAccountInfo(id);
  const loader = new w.PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
  assert(account.executable && account.owner.equals(loader));
  const data = await rpc.getAccountInfo(new w.PublicKey(account.data.subarray(4, 36)));
  assert(data.owner.equals(loader) && data.data.readUInt32LE(0) === 3);
  const bytes = data.data.subarray(45);
  assert(bytes.subarray(0, elf.length).equals(elf));
  assert(bytes.subarray(elf.length).every(byte => byte === 0));
  return Number(data.data.readBigUInt64LE(4));
}

async function main() {
  assert.equal(dep("./package.json").version, "2.163.0-beta.0");
  assert.equal(process.argv.length, 5, "supply reference.so hopper.so receipt.json");
  const [original, hopper, output] = process.argv.slice(2).map(file => path.resolve(file));
  assert(!fs.existsSync(output), "choose a fresh receipt path");
  const port = Number(process.env.HOPPER_TEST_RPC_PORT || 19949);
  const url = `http://127.0.0.1:${port}`;
  const rpc = new w.Connection(url, "confirmed");
  const dir = fs.mkdtempSync(path.join(tmpdir(), "hopper-drift-upgrade-"));
  const payer = w.Keypair.generate();
  function saveKey(name, key) {
    const file = path.join(dir, name + ".json");
    fs.writeFileSync(file, JSON.stringify([...key.secretKey]), { mode: 0o600, flag: "wx" });
    return file;
  }
  const keyFile = saveKey("payer", payer);
  const bufferFile = saveKey("buffer", w.Keypair.generate());
  const validatorVersion = execFileSync("solana-test-validator", ["--version"], { encoding: "utf8" }).trim();
  const log = fs.openSync(path.join(dir, "validator.log"), "w");
  const validator = spawn("solana-test-validator", [
    "--quiet", "--ledger", path.join(dir, "ledger"), "--bind-address", "127.0.0.1",
    "--rpc-port", String(port), "--faucet-port", String(port + 2),
    "--dynamic-port-range", `${port + 10}-${port + 50}`, "--mint", payer.publicKey.toBase58(),
    "--upgradeable-program", id.toBase58(), original, payer.publicKey.toBase58(),
  ], { cwd: dir, stdio: ["ignore", log, log] });
  const stopped = new Promise(resolve => validator.once("exit", resolve));
  try {
    let ready = false;
    for (let i = 0; i < 120 && !ready; i++) {
      if (validator.exitCode !== null) throw Error(fs.readFileSync(path.join(dir, "validator.log"), "utf8").slice(-3000));
      try { ready = await rpc.getSlot() >= 3; } catch { /* RPC starts after genesis. */ }
      if (!ready) await sleep(500);
    }
    assert(ready, "validator did not become ready");
    const referenceBytes = fs.readFileSync(original);
    const hopperBytes = fs.readFileSync(hopper);
    await checkImage(rpc, referenceBytes);
    const mint = await token.createMint(rpc, payer, payer.publicKey, null, 6);
    const recipient = await token.createAccount(rpc, payer, mint, payer.publicKey);
    const transactions = [];
    let step;
    const faucet = new TokenFaucet(rpc, { publicKey: payer.publicKey }, id, mint,
      { commitment: "confirmed" }, {
        connection: { toConnection: () => rpc },
        async sendTransaction(tx) {
          const signature = await w.sendAndConfirmTransaction(rpc, tx, [payer], { commitment: "confirmed" });
          let result;
          for (let i = 0; i < 40 && !result; i++) {
            result = await rpc.getTransaction(signature, { commitment: "confirmed", maxSupportedTransactionVersion: 0 });
            if (!result) await sleep(250);
          }
          assert(result?.meta && result.meta.err === null);
          transactions.push({ step, signature, slot: result.slot, cu: result.meta.computeUnitsConsumed });
          return signature;
        },
      });
    const config = await faucet.getFaucetConfigPublicKey();
    const authority = await faucet.getMintAuthority();
    const snapshots = [];
    async function state(label, amount, mintAuthority) {
      const current = await rpc.getMultipleAccountsInfo([config, mint, recipient]);
      assert(current[0].owner.equals(id) && current[0].data.length === 105);
      const fetched = await faucet.fetchState();
      assert(fetched.admin.equals(payer.publicKey) && fetched.mint.equals(mint) && fetched.mintAuthority.equals(authority));
      const m = token.unpackMint(mint, current[1]);
      const r = token.unpackAccount(recipient, current[2]);
      assert.equal(m.supply, amount);
      assert.equal(r.amount, amount);
      assert(m.mintAuthority.equals(mintAuthority));
      const accounts = current.map(a => ({ owner: a.owner.toBase58(), lamports: a.lamports, sha256: hash(a.data) }));
      snapshots.push({ label, accounts, supply: String(amount), balance: String(r.amount), mintAuthority: mintAuthority.toBase58() });
      return accounts;
    }
    step = "originalInitialize";
    await faucet.initialize();
    await state(step, 0n, authority);
    step = "originalMint";
    await faucet.mintToUser(recipient, new BN(513));
    const before = await state(step, 513n, authority);
    const upgrade = JSON.parse(execFileSync("solana", [
      "--url", url, "--keypair", keyFile, "--commitment", "confirmed", "--output", "json",
      "program", "deploy", hopper, "--program-id", id.toBase58(), "--buffer", bufferFile, "--use-rpc",
    ], { encoding: "utf8", timeout: 240000 }));
    const upgradeSlot = await checkImage(rpc, hopperBytes);
    // The upgraded executable becomes callable in the following slot.
    for (let i = 0; i < 60 && await rpc.getSlot("confirmed") <= upgradeSlot; i++) await sleep(250);
    assert(await rpc.getSlot("confirmed") > upgradeSlot);
    assert.deepEqual(await state("afterUpgrade", 513n, authority), before);
    step = "hopperMint";
    await faucet.mintToUser(recipient, new BN(7));
    await state(step, 520n, authority);
    step = "hopperTransfer";
    await faucet.transferMintAuthority();
    await state(step, 520n, payer.publicKey);
    const result = {
      cluster: "local", validator: validatorVersion, sdk: dep("./package.json").version, program: id.toBase58(),
      referenceSha256: hash(referenceBytes), hopperSha256: hash(hopperBytes), upgrade: upgrade.signature, upgradeSlot,
      config: config.toBase58(), mint: mint.toBase58(), recipient: recipient.toBase58(), transactions, snapshots,
    };
    fs.writeFileSync(output, JSON.stringify(result, null, 2) + "\n", { flag: "wx" });
    console.log("Drift client completed the in-place upgrade", output);
  } finally {
    validator.kill("SIGTERM");
    await Promise.race([stopped, sleep(5000)]);
    if (validator.exitCode === null && validator.signalCode === null) validator.kill("SIGKILL");
    await stopped;
    fs.closeSync(log);
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

// web3.js can keep its subscription reconnect timer alive after the validator stops.
main().then(() => process.exit(0), error => { console.error(error); process.exit(1); });
