// node scripts/test-record-ledger-devnet.cjs <compiled SDK index.js> <build dir> <program> <devnet issuer keyfile> <target/run>
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {createDevnetRunner} = require("./devnet-record-runner.cjs");
const [sdkFile, build, programAddress, issuerFile, journal] = process.argv.slice(2);
const {connection, PublicKey, SystemProgram, key, save, hash, land, verifyElf, out} = createDevnetRunner(sdkFile, journal);
const sdk = require(path.resolve(sdkFile));
const program = new PublicKey(programAddress), payer = key(issuerFile), issuer = payer.publicKey;
const manifest = fs.readFileSync(path.join(build, "manifest.json"));
const elf = fs.readFileSync(path.join(build, "hopper_record_ledger.so"));
const layoutId = JSON.parse(manifest).layouts.find(layout => layout.name === "Book").layoutId;

// Independent oracle for this deployment's four-lane, sixteen-cell geometry.
function position(id) {
  const slot = Number(id % 16n), number = (id / 16n) ^ BigInt(slot % 4);
  const seed = Buffer.alloc(8);
  seed.writeBigUInt64LE(number);
  const [page] = PublicKey.findProgramAddressSync([Buffer.from("hopper-index-v1"), Buffer.from(layoutId, "hex"),
    issuer.toBuffer(), seed], program);
  return {page, number, slot};
}

async function main() {
  assert.equal(JSON.parse(manifest).indexes[0].lanes, 4);
  const genesis = await connection.getGenesisHash();
  assert.equal(genesis, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  const identity = {genesis, issuer: issuer.toBase58(), program: programAddress, elfSha256: hash(elf),
    manifestSha256: hash(manifest), deploySlot: await verifyElf(program, elf)};
  fs.mkdirSync(out, {recursive: true});
  const identityFile = path.join(out, "identity.json");
  if (fs.existsSync(identityFile)) assert.deepEqual(JSON.parse(fs.readFileSync(identityFile)), identity);
  else save("identity", identity);
  const steps = [];
  const send = async (label, ix, expectedError = null) => {
    steps.push({label, ...await land(label, [ix], payer, [], expectedError)});
  };
  const ids = [0n, 1n, 2n];
  for (const id of ids) {
    await send("open-" + id, sdk.createOpenInstruction({id}, {issuer, page: position(id).page,
      systemProgram: SystemProgram.programId}, program));
  }
  const max = (1n << 64n) - 1n;
  for (const [id, amount] of [[8n, 100n], [6n, max]]) {
    await send("issue-" + id, sdk.createIssueWithRecords({id, amount}, {issuer}, program));
  }
  const model = new Map([[8n, 100n], [6n, max]]);
  const args = (fromId, toId, feeId, amount, fee) => ({fromId, toId, feeId, amount, fee});
  for (const [index, op] of [args(8n,0n,4n,19n,2n), args(8n,1n,4n,17n,3n), args(8n,1n,2n,13n,1n)].entries()) {
    const ix = sdk.createSettleWithRecords(op, {issuer}, program);
    const records = sdk.describeInstructionCalls(ix, program).recordBorrows;
    assert.deepEqual(records.map(r => r.name), ["source", "recipient", "fees"]);
    assert.equal(ix.keys.length, 2 + index);
    for (const [i, id] of [op.fromId, op.toId, op.feeId].entries()) {
      const independent = position(id), r = records[i];
      assert(r.namespace.equals(issuer) && r.id === id && r.page.equals(independent.page));
      assert.equal(r.slot, independent.slot);
      assert(ix.keys[1+r.pageIndex].pubkey.equals(independent.page));
    }
    await send("settle-" + (index + 1) + "-pages", ix);
    model.set(op.fromId, model.get(op.fromId) - op.amount);
    model.set(op.toId, (model.get(op.toId) ?? 0n) + op.amount - op.fee);
    model.set(op.feeId, (model.get(op.feeId) ?? 0n) + op.fee);
  }
  const refused = error => ({InstructionError: [0, error]});
  const overflow = sdk.createSettleWithRecords(args(8n,1n,6n,2n,1n), {issuer}, program);
  await send("refuse-last-credit-overflow", overflow, refused("ArithmeticOverflow"));
  const repeated = args(8n,8n,4n,1n,0n);
  assert.throws(() => sdk.createSettleWithRecords(repeated, {issuer}, program), /distinct/);
  const raw = sdk.createSettleInstruction(repeated, {issuer}, program, [overflow.keys[1]]);
  assert.throws(() => sdk.describeInstructionCalls(raw, program), /repeated/);
  await send("refuse-repeated-record", raw, refused("InvalidArgument"));
  const wrong = sdk.createSettleWithRecords(args(8n,1n,2n,1n,0n), {issuer}, program);
  [wrong.keys[1], wrong.keys[2]] = [wrong.keys[2], wrong.keys[1]];
  assert.throws(() => sdk.describeInstructionCalls(wrong, program), /Incorrect/);
  await send("refuse-reordered-pages", wrong, refused("InvalidSeeds"));
  const pages = ids.map(id => position(id).page);
  const snapshot = await connection.getMultipleAccountsInfoAndContext(pages,
    {commitment: "finalized", minContextSlot: steps.at(-1).slot});
  const state = snapshot.value.map((account, i) => {
    assert(account.owner.equals(program));
    assert.equal(account.data.length, 144);
    assert.equal(account.data[0], 98);
    assert.equal(account.data.subarray(4,12).toString("hex"), layoutId);
    const cells = Array.from({length: 16}, (_, slot) => account.data.readBigUInt64LE(16 + 8*slot));
    const expected = cells.map((_, slot) => model.get(16n * (BigInt(i) ^ BigInt(slot % 4)) + BigInt(slot)) ?? 0n);
    assert.deepEqual(cells, expected);
    return {page: pages[i].toBase58(), lamports: account.lamports, cells: cells.map(String), dataSha256: hash(account.data)};
  });
  assert.equal(await verifyElf(program, elf, snapshot.context.slot), identity.deploySlot);
  save("receipts", {identity, elfBytes: elf.length, steps, snapshotSlot: snapshot.context.slot, state});
}
main().catch(error => { console.error(error); process.exitCode = 1; });
