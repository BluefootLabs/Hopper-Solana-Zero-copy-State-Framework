// Run once per deployment. Pass the original receipt to check the upgrade.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { createHash } = require("node:crypto");
const { BN, Program, web3 } = require("@anchor-lang/core");
const idl = require("../../caller/idl/weighbridge.json");

const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function pacedFetch(url, init) {
  for (let attempt = 0; attempt < 8; attempt++) {
    await sleep(600);
    const response = await fetch(url, init);
    if (response.status !== 429 || attempt === 7) return response;
    const retryAfter = Number(response.headers.get("retry-after")) || 5;
    await response.arrayBuffer();
    await sleep(1000 * Math.max(retryAfter, 2 ** attempt));
  }
}

async function main() {
  const [address, payerFile, elfFile, output, previousFile] = process.argv.slice(2);
  if (!output || fs.existsSync(output)) throw Error("expected program, devnet payer, ELF, new receipt and optional original receipt");
  const rpc = new web3.Connection("https://api.devnet.solana.com", {
    commitment: "confirmed", fetch: pacedFetch, disableRetryOnRateLimit: true,
  });
  const genesis = await rpc.getGenesisHash();
  assert.equal(genesis, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  const payer = web3.Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(payerFile))));
  const program = new Program({ ...idl, address }, { connection: rpc });
  const programId = program.programId;
  const executable = await rpc.getAccountInfo(programId);
  assert(executable?.executable);
  assert.equal(executable.owner.toBase58(), "BPFLoaderUpgradeab1e11111111111111111111111");
  assert.equal(executable.data.readUInt32LE(), 2);
  const programData = new web3.PublicKey(executable.data.subarray(4, 36));
  const binary = fs.readFileSync(elfFile);
  const checkBinary = async () => {
    const data = await rpc.getAccountInfo(programData);
    assert.equal(data.owner.toBase58(), executable.owner.toBase58());
    assert.equal(data.data.readUInt32LE(), 3);
    assert.deepEqual(data.data.subarray(45, 45 + binary.length), binary);
    assert(data.data.subarray(45 + binary.length).every((b) => b === 0));
    return Number(data.data.readBigUInt64LE(4));
  };
  const deployedAt = await checkBinary();
  const receipt = { genesis, program: address, deploymentSlot: deployedAt, elfBytes: binary.length, elfSha256: digest(binary), transactions: [], accounts: {} };
  const previous = previousFile && JSON.parse(fs.readFileSync(previousFile));
  if (previous) {
    assert.equal(previous.program, address);
    assert.equal(previous.genesis, genesis);
    assert.notEqual(previous.elfSha256, receipt.elfSha256);
    assert(previous.deploymentSlot < deployedAt);
    assert(previous.transactions.every((tx) => tx.slot < deployedAt));
  }
  const call = async (name, ...ixs) => {
    const block = await rpc.getLatestBlockhash();
    const signed = new web3.Transaction({ feePayer: payer.publicKey, recentBlockhash: block.blockhash }).add(...ixs);
    signed.sign(payer);
    const sig = await rpc.sendRawTransaction(signed.serialize(), { maxRetries: 5 });
    let tx;
    for (let i = 0; i < 50 && !tx; i++) {
      tx = await rpc.getTransaction(sig, { commitment: "confirmed", maxSupportedTransactionVersion: 0 });
      if (!tx) await sleep(850);
    }
    assert(tx && tx.slot > deployedAt, name);
    assert.equal(tx.meta.err, null);
    const returned = tx.meta.returnData;
    if (returned) assert.equal(returned.programId, address);
    // Some RPC clients omit returnData from their typed result. The runtime log
    // still includes the complete eight bytes, even with trailing zeroes.
    const log = tx.meta.logMessages.find((line) => line.startsWith("Program return: " + address + " "));
    const value = returned?.data[0] ?? log?.split(" ").at(-1);
    receipt.transactions.push({ name, signature: sig, slot: tx.slot, cu: tx.meta.computeUnitsConsumed, ...(value && { value }) });
    return value;
  };
  const keeper = new web3.PublicKey(Buffer.alloc(32, 0x61));
  const bn = (n) => new BN(n);
  const stop = { town: "Malaga", km: 81, toll: bn(9) };
  const seal = { id: bn(514), intact: true };
  const ledger = { keeper, openedAt: bn(-1), crossings: bn(2), fee: 3, open: true, grade: { heavy: {} },
    window: { from: bn(-8), hours: 9 }, limits: [1, 2, 3, 4], plate: "AA-73", last: seal,
    seals: [seal], cargo: Buffer.from([4, 0, 7]), closedAt: null, note: "late", stop,
    class: { truck: { axles: 4 } }, stops: [stop], inspector: keeper, total: bn(88) };
  const setup = [
    ["ledger", 512, "record", [ledger], ["peek", "total", "audit"]],
    ["scale", 96, "tare", [keeper, bn(99), bn(4), bn(205), Array(16).fill(7)], ["tally"]],
    ["dial", 96, "calibrate", [5, bn(99), true, bn(1024), 33, false, 66, true, 17], ["gauge"]],
  ];
  const ix = (name, args, field, key) => program.methods[name](...args).accountsStrict({ [field]: key }).instruction();
  for (const [field, space, writer, args, readers] of setup) {
    const seed = web3.Keypair.generate().publicKey.toBase58().slice(0, 30);
    const key = await web3.PublicKey.createWithSeed(payer.publicKey, seed, programId);
    const create = web3.SystemProgram.createAccountWithSeed({ fromPubkey: payer.publicKey, newAccountPubkey: key,
      basePubkey: payer.publicKey, seed, space, lamports: await rpc.getMinimumBalanceForRentExemption(space), programId });
    await call(writer, create, await ix(writer, args, field, key));
    const info = await rpc.getAccountInfo(key);
    assert.equal(info.owner.toBase58(), address);
    const state = { address: key.toBase58(), sha256: digest(info.data), reads: {} };
    for (const reader of readers) {
      const value = await call(reader, await ix(reader, [], field, key));
      assert.equal(Buffer.from(value, "base64").length, 8);
      state.reads[reader] = value;
      if (previous) {
        const old = previous.accounts[field];
        assert.equal(old.sha256, state.sha256);
        assert.equal(old.reads[reader], value);
        const oldKey = new web3.PublicKey(old.address);
        assert.equal(await call(reader + " (original account)", await ix(reader, [], field, oldKey)), value);
        assert.equal(digest((await rpc.getAccountInfo(oldKey)).data), old.sha256);
      }
    }
    receipt.accounts[field] = state;
  }
  for (const [name, args] of [["weigh", ["AA-73", [13, 4], 70]], ["declare", [Buffer.from([1, 4]), keeper, "late", [8]]],
    ["inspect", [[seal], keeper, true]], ["admit", [stop, { car: {} }, bn(8)]], ["adjust", [bn(8), keeper, null, true]]]) {
    const value = await call(name, await ix(name, args, "lane", new web3.PublicKey(receipt.accounts.scale.address)));
    assert.equal(Buffer.from(value, "base64").length, 8);
    if (previous) assert.equal(value, previous.transactions.find((t) => t.name === name).value);
  }
  for (let i = 0; i < 120; i++) {
    const statuses = await rpc.getSignatureStatuses(receipt.transactions.map((t) => t.signature), { searchTransactionHistory: true });
    if (statuses.value.every((s) => s && s.confirmationStatus === "finalized" && !s.err)) {
      assert.equal(await checkBinary(), deployedAt);
      fs.writeFileSync(output, JSON.stringify(receipt, null, 2) + "\n", { flag: "wx" });
      console.log(receipt.transactions.length + " finalized devnet transactions at " + address);
      return;
    }
    await sleep(1000);
  }
  throw Error("transactions did not finalize before timeout");
}
main().catch((err) => { console.error(err); process.exitCode = 1; });
