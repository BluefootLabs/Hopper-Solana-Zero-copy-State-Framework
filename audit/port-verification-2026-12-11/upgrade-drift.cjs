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
const freshProgramKey = process.env.HOPPER_TRIAL_FRESH_PROGRAM;
const id = freshProgramKey
  ? w.Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(freshProgramKey, "utf8")))).publicKey
  : new w.PublicKey("V4v1mQiAdLz4qwckEb45WqHYceYizoib39cDBHSWfaB");

async function checkImage(rpc, elf, programId = id, immutable = false) {
  const account = await rpc.getAccountInfo(programId);
  const loader = new w.PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
  assert(account.executable && account.owner.equals(loader));
  const data = await rpc.getAccountInfo(new w.PublicKey(account.data.subarray(4, 36)));
  assert(data.owner.equals(loader) && data.data.readUInt32LE(0) === 3);
  if (immutable) assert.equal(data.data[12], 0, "caller must have no upgrade authority");
  const bytes = data.data.subarray(45);
  assert(bytes.subarray(0, elf.length).equals(elf));
  assert(bytes.subarray(elf.length).every(byte => byte === 0));
  return Number(data.data.readBigUInt64LE(4));
}

async function main() {
  assert.equal(dep("./package.json").version, "2.163.0-beta.0");
  assert([5, 6].includes(process.argv.length), "supply reference.so candidate.so receipt.json [caller.so]");
  const [original, candidate, output, callerFile] = process.argv.slice(2).map(file => path.resolve(file));
  const framework = process.env.HOPPER_TRIAL_FRAMEWORK || "hopper";
  assert(["hopper", "anchor", "pinocchio"].includes(framework));
  const candidateMint = framework + "Mint";
  // A paired local replay can reuse the same identities on two fresh ledgers.
  const seedFile = process.env.HOPPER_TEST_PAIR_SEED;
  const seed = seedFile && fs.readFileSync(seedFile);
  if (seed) assert.equal(seed.length, 32);
  function fixtureKey(role) {
    return seed
      ? w.Keypair.fromSeed(createHash("sha256").update(seed).update(role).digest())
      : w.Keypair.generate();
  }
  const caller = callerFile && fixtureKey("caller").publicKey;
  assert(!(freshProgramKey && caller), "the external caller targets the historical faucet address");
  assert(!fs.existsSync(output), "choose a fresh receipt path");
  const port = Number(process.env.HOPPER_TEST_RPC_PORT || 19949);
  const url = `http://127.0.0.1:${port}`;
  const rpc = new w.Connection(url, "confirmed");
  const dir = fs.mkdtempSync(path.join(tmpdir(), "hopper-drift-upgrade-"));
  const payer = fixtureKey("payer");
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
    "--log", "--ledger", path.join(dir, "ledger"), "--bind-address", "127.0.0.1",
    "--rpc-port", String(port), "--faucet-port", String(port + 2),
    "--dynamic-port-range", `${port + 10}-${port + 50}`, "--mint", payer.publicKey.toBase58(),
    ...(freshProgramKey ? [] : ["--upgradeable-program", id.toBase58(), original, payer.publicKey.toBase58()]),
    ...(caller ? ["--upgradeable-program", caller.toBase58(), callerFile, payer.publicKey.toBase58()] : []),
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
    const candidateBytes = fs.readFileSync(candidate);
    async function deploy(file, bytes, address, buffer) {
      const started = performance.now();
      const receipt = JSON.parse(execFileSync("solana", [
        "--url", url, "--keypair", keyFile, "--commitment", "confirmed", "--output", "json",
        "program", "deploy", file, "--program-id", address, "--buffer", buffer, "--use-rpc",
      ], { encoding: "utf8", timeout: 240000 }));
      const slot = await checkImage(rpc, bytes);
      const tx = await rpc.getTransaction(receipt.signature, {
        commitment: "confirmed", maxSupportedTransactionVersion: 0,
      });
      assert(tx?.meta && tx.meta.err === null && tx.slot === slot);
      return { signature: receipt.signature, slot, elapsedMs: Math.round(performance.now() - started) };
    }
    let firstDeploy;
    if (freshProgramKey) {
      assert.equal(await rpc.getAccountInfo(id), null);
      firstDeploy = await deploy(original, referenceBytes, freshProgramKey, saveKey("first-buffer", w.Keypair.generate()));
      if (process.env.HOPPER_TRIAL_REPORT_FIRST_DEPLOY === "1") {
        console.log(JSON.stringify({ milestone: "firstDeploy", ...firstDeploy }));
      }
    } else {
      await checkImage(rpc, referenceBytes);
    }
    const mint = await token.createMint(rpc, payer, payer.publicKey, null, 6, fixtureKey("mint"));
    const recipient = await token.createAccount(rpc, payer, mint, payer.publicKey);
    const notifications = [];
    const logCallbacks = new Map();
    let subscription;
    let logSubscription;
    let callerImage;
    let freeze;
    if (caller) {
      const callerBytes = fs.readFileSync(callerFile);
      freeze = JSON.parse(execFileSync("solana", [
        "--url", url, "--keypair", keyFile, "--commitment", "confirmed", "--output", "json",
        "program", "set-upgrade-authority", caller.toBase58(), "--final",
      ], { encoding: "utf8", timeout: 60000 }));
      await checkImage(rpc, callerBytes, caller, true);
      callerImage = hash(callerBytes);
      subscription = rpc.onAccountChange(recipient, (account, context) => {
        const balance = token.unpackAccount(recipient, account).amount;
        notifications.push({ slot: context.slot, balance: String(balance), sha256: hash(account.data) });
      }, "confirmed");
      logSubscription = rpc.onLogs(id, (event, context) => {
        logCallbacks.set(event.signature, { slot: context.slot, err: event.err, logs: event.logs });
      }, "confirmed");
    }
    const transactions = [];
    let step;
    const faucet = new TokenFaucet(rpc, { publicKey: payer.publicKey }, id, mint,
      { commitment: "confirmed" }, {
        connection: { toConnection: () => rpc },
        async sendTransaction(tx) {
          const throughCaller = caller && (step === "originalMint" || step === candidateMint);
          if (throughCaller) {
            assert.equal(tx.instructions.length, 1);
            const [mintIx] = tx.instructions;
            assert(mintIx.programId.equals(id));
            tx.instructions[0] = new w.TransactionInstruction({
              programId: caller, data: mintIx.data,
              keys: [...mintIx.keys, { pubkey: id, isWritable: false, isSigner: false }],
            });
          }
          const signature = await w.sendAndConfirmTransaction(rpc, tx, [payer], { commitment: "confirmed" });
          let result;
          for (let i = 0; i < 40 && !result; i++) {
            result = await rpc.getTransaction(signature, { commitment: "confirmed", maxSupportedTransactionVersion: 0 });
            if (!result) await sleep(250);
          }
          assert(result?.meta && result.meta.err === null);
          const receipt = { step, signature, slot: result.slot, cu: result.meta.computeUnitsConsumed };
          if (throughCaller) {
            const message = result.transaction.message;
            const keys = message.staticAccountKeys ?? message.accountKeys;
            const inner = result.meta.innerInstructions.find(group => group.index === 0).instructions;
            receipt.cpi = inner.map(ix => keys[ix.programIdIndex].toBase58());
            assert.deepEqual(receipt.cpi, [id.toBase58(), token.TOKEN_PROGRAM_ID.toBase58()]);
            assert(result.meta.logMessages.includes(`Program ${caller} invoke [1]`));
            assert(result.meta.logMessages.includes(`Program ${id} invoke [2]`));
            assert(result.meta.logMessages.includes(`Program ${token.TOKEN_PROGRAM_ID} invoke [3]`));
            for (let i = 0; i < 60 && !logCallbacks.has(signature); i++) await sleep(250);
            assert.deepEqual(logCallbacks.get(signature), { slot: result.slot, err: null, logs: result.meta.logMessages });
            receipt.liveLogsSha256 = hash(Buffer.from(JSON.stringify(result.meta.logMessages)));
            receipt.wire = tx.instructions[0].data.toString("hex");
          }
          transactions.push(receipt);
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
      if (caller && ["originalMint", candidateMint].includes(label)) {
        const { slot } = transactions.find(tx => tx.step === label);
        for (let i = 0; i < 60 && !notifications.some(n => n.slot === slot); i++) await sleep(250);
        assert.deepEqual(notifications.filter(n => n.slot === slot),
          [{ slot, balance: String(amount), sha256: accounts[2].sha256 }]);
      }
      snapshots.push({ label, accounts, supply: String(amount), balance: String(r.amount), mintAuthority: mintAuthority.toBase58() });
      return accounts;
    }
    step = "originalInitialize";
    await faucet.initialize();
    await state(step, 0n, authority);
    step = "originalMint";
    await faucet.mintToUser(recipient, new BN(513));
    const before = await state(step, 513n, authority);
    const upgrade = await deploy(candidate, candidateBytes, id.toBase58(), bufferFile);
    const upgradeSlot = upgrade.slot;
    // The upgraded executable becomes callable in the following slot.
    for (let i = 0; i < 60 && await rpc.getSlot("confirmed") <= upgradeSlot; i++) await sleep(250);
    assert(await rpc.getSlot("confirmed") > upgradeSlot);
    assert.deepEqual(await state("afterUpgrade", 513n, authority), before);
    step = candidateMint;
    const secondMint = caller ? 513 : 7;
    const finalSupply = 513n + BigInt(secondMint);
    await faucet.mintToUser(recipient, new BN(secondMint));
    await state(step, finalSupply, authority);
    step = framework + "Transfer";
    await faucet.transferMintAuthority();
    await state(step, finalSupply, payer.publicKey);
    if (caller) {
      const mints = transactions.filter(tx => tx.cpi);
      assert.equal(mints.length, 2);
      assert.equal(mints[0].wire, mints[1].wire);
      await checkImage(rpc, fs.readFileSync(callerFile), caller, true);
      await rpc.removeAccountChangeListener(subscription);
      await rpc.removeOnLogsListener(logSubscription);
    }
    const result = {
      cluster: "local", validator: validatorVersion, sdk: dep("./package.json").version, program: id.toBase58(),
      referenceSha256: hash(referenceBytes), [framework + "Sha256"]: hash(candidateBytes),
      framework, verifiedUpgradeMs: upgrade.elapsedMs, upgrade: upgrade.signature, upgradeSlot,
      ...(firstDeploy && { firstDeploy }),
      config: config.toBase58(), mint: mint.toBase58(), recipient: recipient.toBase58(), transactions, snapshots,
      ...(caller && { caller: caller.toBase58(), callerSha256: callerImage, callerFreeze: freeze,
        subscriptions: ["accountSubscribe/confirmed", "logsSubscribe/confirmed"], notifications }),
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
