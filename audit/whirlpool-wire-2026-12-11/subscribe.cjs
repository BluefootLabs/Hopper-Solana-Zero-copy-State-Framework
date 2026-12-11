// Run against a separately deployed probe on public devnet.
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const anchor = require("@coral-xyz/anchor");
const w = anchor.web3;
const read = file => JSON.parse(fs.readFileSync(file));
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const hash = bytes => createHash("sha256").update(bytes).digest("hex");

async function main() {
  const [payerFile, deploymentFile, elfFile, receipt] = process.argv.slice(2);
  assert(receipt && !fs.existsSync(receipt), "supply a payer, deployment, ELF and fresh receipt path");
  const rpc = new w.Connection("https://api.devnet.solana.com", "finalized");
  assert.equal(await rpc.getGenesisHash(), "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  const payer = w.Keypair.fromSecretKey(Uint8Array.from(read(payerFile)));
  const deployment = read(deploymentFile);
  const id = new w.PublicKey(deployment.programId);
  const idl = read(path.join(__dirname, "current-idl.json"));
  assert.notEqual(id.toBase58(), idl.address);
  const elf = fs.readFileSync(elfFile);
  const loader = new w.PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
  async function verifyProgram() {
    const program = await rpc.getAccountInfo(id);
    assert(program.executable && program.owner.equals(loader) && program.data.readUInt32LE(0) === 2);
    const data = await rpc.getAccountInfo(new w.PublicKey(program.data.subarray(4, 36)));
    assert(data.owner.equals(loader) && data.data.readUInt32LE(0) === 3);
    assert(data.data.subarray(45, 45 + elf.length).equals(elf));
    assert(data.data.subarray(45 + elf.length).every(byte => byte === 0));
  }
  await verifyProgram();
  const provider = new anchor.AnchorProvider(rpc, new anchor.Wallet(payer), { commitment: "confirmed" });
  const program = new anchor.Program({ ...idl, address: id.toBase58() }, provider);
  const wire = fs.readFileSync(path.join(__dirname, "traded.bin"));
  const expected = program.coder.events.decode(wire.toString("base64"));
  const fields = event => Object.fromEntries(Object.entries(event).map(([name, value]) =>
    [name, typeof value === "boolean" ? value : value.toString()]));
  const received = new Map();
  const listener = program.addEventListener("traded", (event, slot, signature) => {
    received.set(signature, { slot, fields: fields(event) });
  });
  let tick;
  try {
    // Wait for the shared websocket to deliver a slot before submitting the probe.
    const ready = new Promise(resolve => { tick = rpc.onSlotChange(resolve); });
    await Promise.race([ready, wait(20000).then(() => { throw Error("websocket unavailable"); })]);
    const ix = new w.TransactionInstruction({ programId: id, keys: [], data: Buffer.concat([Buffer.from([0]), wire.subarray(8)]) });
    const signature = await w.sendAndConfirmTransaction(rpc, new w.Transaction().add(ix), [payer], { commitment: "finalized" });
    for (let i = 0; i < 40 && !received.has(signature); i++) await wait(250);
    const callback = received.get(signature);
    assert(callback, "Anchor subscriber missed the confirmed transaction");
    const tx = await rpc.getTransaction(signature, { commitment: "finalized", maxSupportedTransactionVersion: 0 });
    assert.equal(tx.meta.err, null);
    assert.equal(tx.slot, callback.slot);
    assert.deepEqual(callback.fields, fields(expected.data));
    const logs = tx.meta.logMessages.filter(line => line.startsWith("Program data: "));
    assert.deepEqual(logs, ["Program data: " + wire.toString("base64")]);
    await verifyProgram();
    const result = { cluster: "devnet", commitment: "finalized", anchor: "0.32.1", program: id.toBase58(),
      deployment: deployment.signature, elfSha256: hash(elf), elfBytes: elf.length, signature, slot: tx.slot,
      cu: tx.meta.computeUnitsConsumed, eventBytes: wire.length, eventSha256: hash(wire), callback };
    fs.writeFileSync(receipt, JSON.stringify(result, null, 2) + "\n", { flag: "wx" });
    console.log(signature, tx.slot, tx.meta.computeUnitsConsumed);
  } finally {
    if (tick !== undefined) await rpc.removeSlotChangeListener(tick);
    await program.removeEventListener(listener);
  }
}
main().then(() => process.exit(0), error => { console.error(error); process.exit(1); });
