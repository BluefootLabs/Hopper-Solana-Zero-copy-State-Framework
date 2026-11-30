// node scripts/test-record-quote.cjs <hopper> <web3.js and TypeScript project> <sBPF build and manifest directory> [--validator]
const assert = require("node:assert/strict");
const {execFileSync, spawn} = require("node:child_process");
const {createHash} = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const {createRequire} = require("node:module");
const {setTimeout: delay} = require("node:timers/promises");
// --sdk <compiled index.js> can reuse the verified client on a second validator host.
const prebuilt = process.argv[2] === "--sdk";
const [tool, project, build] = process.argv.slice(prebuilt ? 3 : 2, prebuilt ? 6 : 5).map(p => path.resolve(p));
const deps = createRequire(path.join(project, "package.json"));
const {Connection, Keypair, PublicKey, SystemProgram, TransactionMessage, VersionedTransaction} = deps("@solana/web3.js");
const run = fs.mkdtempSync(path.join(prebuilt ? require("node:os").tmpdir() : project, "quote-"));
const manifestFile = path.join(build, "manifest.json");
const manifest = JSON.parse(fs.readFileSync(manifestFile));
function compileSdk(cli) {
  execFileSync(cli, ["compile", "--emit", "ts", manifestFile, "--out-dir", run], {stdio: "inherit"});
  const tsc = path.join(path.dirname(deps.resolve("typescript/package.json")), "bin/tsc");
  execFileSync(process.execPath, [tsc, "--strict", "--skipLibCheck", "--target", "ES2020", "--module", "Node16",
    "--outDir", "js", "index.ts"], {cwd: run, stdio: "inherit"});
  // A manifest must explicitly grant or withhold write access for every v2 binding.
  for (const change of [
    m => { m.sourceCalls.schema = "hopper.source-calls.v1"; },
    m => { delete m.sourceCalls.handlers.find(h => h.name === "quote").recordGroups[0].bindings[0].writable; },
    m => { const g = m.sourceCalls.handlers.find(h => h.name === "quote").recordGroups[1]; g.bindings[1].id = g.bindings[0].id; },
  ]) {
    const invalid = JSON.parse(JSON.stringify(manifest));
    change(invalid);
    const file = path.join(run,"bad-manifest.json");
    fs.writeFileSync(file,JSON.stringify(invalid));
    assert.throws(() => execFileSync(cli,["compile","--emit","ts",file,"--out-dir",path.join(run,"bad")],{stdio:"pipe"}),
      e => e.status !== 0 && /invalid record/.test(e.stderr.toString()));
  }
  return path.join(run, "js/index.js");
}
const sdk = require(prebuilt ? tool : compileSdk(tool));
const owners = [Keypair.generate(), Keypair.generate()];
const program = Keypair.generate().publicKey, shop = Keypair.generate().publicKey;
const accounts = new Map(), pages = new Map();
function account(key, owner, bytes = Buffer.alloc(0)) {
  accounts.set(key.toBase58(), {pubkey: key.toBase58(), account: {owner: owner.toBase58(), executable: false,
    lamports: 5_000_000, rentEpoch: 0, data: [bytes.toString("base64"), "base64"]}});
}
account(shop, SystemProgram.programId);
for (const buyer of owners) account(buyer.publicKey, SystemProgram.programId);
function page(name, namespace, number, initial) {
  const layout = manifest.layouts.find(l => l.name === name);
  const seed = Buffer.alloc(8);
  seed.writeBigUInt64LE(BigInt(number));
  const [key] = PublicKey.findProgramAddressSync([Buffer.from("hopper-index-v1"), Buffer.from(layout.layoutId, "hex"),
    namespace.toBuffer(), seed], program);
  const bytes = Buffer.alloc(layout.totalSize);
  bytes[0] = layout.disc;
  bytes[1] = layout.version;
  Buffer.from(layout.layoutId, "hex").copy(bytes, 4);
  bytes.writeUInt32LE(1, 12);
  for (const [slot, value] of initial) {
    if (name === "Catalog") bytes.writeUInt32LE(value, 16 + 4 * slot);
    else bytes.writeBigUInt64LE(value, 16 + 8 * slot);
  }
  account(key, program, bytes);
  pages.set(key.toBase58(), bytes);
  return key;
}
const catalog = page("Catalog", shop, 0, [[3, 7], [5, 2]]);
const orders = owners.map(({publicKey}, i) => [
  page("Orders", publicKey, 0, [[4, BigInt(11 + 11 * i)]]),
  page("Orders", publicKey, 1, [[1, 9n], [5, (1n << 64n) - 1n]]),
]);
const ix = (buyer, priorId = 4n, orderId = 8n, zone = 3n) => sdk.createQuoteWithRecords(
  {item: 3n, zone, priorId, orderId, quantity: 3}, {shop, buyer: owners[buyer].publicKey}, program);
const inspect = instruction => sdk.describeInstructionCalls(instruction, program).recordBorrows;
const a = ix(0), b = ix(1);
assert.throws(() => sdk.createQuoteWithRecords({item:3n,zone:3n,priorId:4n,orderId:8n,quantity:3},
  {shop:orders[0][0],buyer:owners[0].publicKey},program), /aliases a declared/);
assert.deepEqual(a.keys.slice(2).map(k => [k.pubkey.toBase58(), k.isWritable]),
  [[catalog.toBase58(), false], [orders[0][0].toBase58(), true]]);
assert.deepEqual(inspect(a).map(r => [r.name, r.writable, r.pageWritable, r.pageIndex]),
  [["unit",false,false,0],["shipping",false,false,0],["previous",false,true,1],["total",true,true,1]]);
const split = ix(0, 1n, 8n, 5n);
assert.deepEqual(split.keys.slice(2).map(k => [k.pubkey.toBase58(), k.isWritable]),
  [[catalog.toBase58(),false],[orders[0][1].toBase58(),false],[orders[0][0].toBase58(),true]]);
function message(instruction, payerKey, blockhash) {
  return new TransactionMessage({payerKey, recentBlockhash: blockhash, instructions: [instruction]}).compileToV0Message();
}
function conflicts(left, right) {
  return left.staticAccountKeys.flatMap((key, i) => {
    const j = right.staticAccountKeys.findIndex(k => k.equals(key));
    return j >= 0 && (left.isAccountWritable(i) || right.isAccountWritable(j)) ? [key.toBase58()] : [];
  });
}
function offline(instruction, buyer) { return message(instruction, owners[buyer].publicKey, program.toBase58()); }
assert.deepEqual(conflicts(offline(a,0), offline(b,1)), []);
const promoted = ix(0);
promoted.keys[2].isWritable = true;
assert.deepEqual(conflicts(offline(promoted,0), offline(b,1)), [catalog.toBase58()]);
assert.deepEqual(inspect(promoted).slice(0,2).map(r => [r.writable,r.pageWritable]), [[false,true],[false,true]]);
assert.throws(() => ix(0,8n,8n), /distinct/);
const alias = ix(0);
alias.data.writeBigUInt64LE(8n, 17);
const downgraded = ix(0);
downgraded.keys[3].isWritable = false;
const swapped = ix(0);
[swapped.keys[2],swapped.keys[3]] = [swapped.keys[3],swapped.keys[2]];
for (const invalid of [alias, downgraded, swapped]) assert.throws(() => inspect(invalid));
const extra = ix(0);
extra.keys.push({pubkey:orders[0][1],isSigner:false,isWritable:false});
assert.throws(() => inspect(extra));
const missing = ix(0);
missing.keys.pop();
assert.throws(() => inspect(missing));
const cases = [];
function expect(label, buyer, instruction, error, result) {
  if (result !== undefined) pages.get(orders[buyer][0].toBase58()).writeBigUInt64LE(result, 16 + 8 * 8);
  cases.push({label, buyer, instruction, error,
    pages: Object.fromEntries(Array.from(pages, ([k, bytes]) => [k,bytes.toString("hex")]))});
}
expect("first buyer shared catalog",0,a,null,39n);
expect("second buyer shared catalog",1,b,null,50n);
expect("distinct read-only prior page",0,split,null,32n);
expect("same record read and written",0,alias,"InvalidArgument");
expect("read-only output",0,downgraded,"Immutable");
expect("wrong page order",0,swapped,"InvalidSeeds");
expect("extra page",0,extra,"InvalidArgument");
expect("missing page",0,missing,"NotEnoughAccountKeys");
expect("checked arithmetic",0,ix(0,5n,8n),"ArithmeticOverflow");
expect("promoted catalog remains immutable",0,promoted,null,39n);
const fixture = {program:program.toBase58(), accounts:Array.from(accounts.values(), record => ({...record,
  dataHex:Buffer.from(record.account.data[0],"base64").toString("hex")})), cases:cases.map(c => ({
  label:c.label, data:c.instruction.data.toString("hex"), error:c.error, pages:c.pages,
  keys:c.instruction.keys.map(k => ({key:k.pubkey.toBase58(), signer:k.isSigner, writable:k.isWritable})),
}))};
fs.writeFileSync(path.join(build, "quote-fixture.json"), JSON.stringify(fixture, null, 2) + "\n");
console.log("Generated SDK and complete transaction lock checks passed. Wrote", path.join(build,"quote-fixture.json"));

async function validator() {
  const port = Number(process.env.HOPPER_QUOTE_RPC_PORT ?? 18899);
  assert(Number.isInteger(port) && port >= 1024 && port <= 65474, "invalid local validator port");
  const args = ["--log","--ledger",path.join(run,"ledger"),"--bind-address","127.0.0.1",
    "--rpc-port",String(port),"--faucet-port",String(port+11),"--gossip-port",String(port+12),
    "--dynamic-port-range",(port+13)+"-"+(port+61),
    "--mint",Keypair.generate().publicKey.toBase58(),"--bpf-program",program.toBase58(),path.join(build,"hopper_record_quote.so")];
  for (const [addr, record] of accounts) {
    const file = path.join(run,addr + ".json");
    fs.writeFileSync(file,JSON.stringify(record));
    args.push("--account",addr,file);
  }
  const log = fs.openSync(path.join(run,"validator.log"),"w");
  const validatorBin = process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator";
  const child = spawn(validatorBin,args,{cwd:run,windowsHide:true,stdio:["ignore",log,log]});
  const ended = new Promise(resolve => {child.once("exit",resolve); child.once("error",resolve);});
  const conn = new Connection("http://127.0.0.1:"+port,"confirmed");
  try {
    let ready = false;
    for (let i=0; i<90 && child.exitCode === null && !ready; i++) {
      try { ready = (await conn.getSlot()) >= 8 && !!(await conn.getAccountInfo(program))?.executable; } catch {}
      if (!ready) await delay(1000);
    }
    assert(ready,"local validator startup failed, see " + path.join(run,"validator.log"));
    const elf = fs.readFileSync(path.join(build,"hopper_record_quote.so"));
    const executable = await conn.getAccountInfo(program);
    const deployed = executable.owner.toBase58() === "BPFLoaderUpgradeab1e11111111111111111111111"
      ? (await conn.getAccountInfo(new PublicKey(executable.data.subarray(4,36)))).data.subarray(45) : executable.data;
    assert.deepEqual(deployed, elf);
    const initial = await conn.getMultipleAccountsInfo(Array.from(accounts.keys(), key => new PublicKey(key)));
    for (const [i, record] of Array.from(accounts.values()).entries()) {
      const observed = initial[i];
      assert(observed, "missing genesis account " + record.pubkey);
      assert.equal(observed.lamports, record.account.lamports);
      assert.equal(observed.data.toString("base64"),record.account.data[0]);
    }
    const receipts = [];
    async function send(label, buyer, instruction, error = null) {
      const payer = owners[buyer];
      const block = await conn.getLatestBlockhash();
      const tx = new VersionedTransaction(message(instruction,payer.publicKey,block.blockhash));
      tx.sign([payer]);
      const wire = tx.serialize();
      const sig = await conn.sendRawTransaction(wire,{skipPreflight:true});
      let receipt, status;
      for (let i=0; i<240 && !receipt; i++) {
        status = (await conn.getSignatureStatuses([sig])).value[0];
        if (status) receipt = await conn.getTransaction(sig,{commitment:"confirmed",maxSupportedTransactionVersion:0});
        else if (i > 0 && i % 8 === 0) await conn.sendRawTransaction(wire,{skipPreflight:true});
        if (!receipt) await delay(250);
      }
      assert(receipt, "transaction confirmation timed out for " + label + " " + JSON.stringify(status));
      assert.deepEqual(receipt.meta.err,error ? {InstructionError:[0,error]} : null,label + " " + receipt.meta.logMessages.join(" "));
      assert.deepEqual(Buffer.from(receipt.transaction.message.serialize()), Buffer.from(tx.message.serialize()));
      receipts.push({label,signature:sig,slot:receipt.slot,cu:receipt.meta.computeUnitsConsumed,error:receipt.meta.err,
        wireBase64:Buffer.from(wire).toString("base64")});
      return receipt.slot;
    }
    for (const c of cases) {
      const slot = await send(c.label, c.buyer, c.instruction, c.error);
      const keys = Object.keys(c.pages);
      const states = await conn.getMultipleAccountsInfo(keys.map(k => new PublicKey(k)),{minContextSlot:slot});
      states.forEach((s,i) => {
        assert(s.owner.equals(program));
        assert.equal(s.data.toString("hex"),c.pages[keys[i]],c.label);
      });
    }
    const merchant = owners[0].publicKey, buyer = owners[1].publicKey;
    const catalogPage = sdk.resolveIndexedRecord("Catalog",program,merchant,35n).page;
    const orderPage = sdk.resolveIndexedRecord("Orders",program,buyer,40n).page;
    assert.deepEqual(await conn.getMultipleAccountsInfo([catalogPage,orderPage]),[null,null]);
    await send("open new catalog page",0,sdk.createOpenCatalogInstruction({id:35n},
      {shop:merchant,page:catalogPage,systemProgram:SystemProgram.programId},program));
    await send("open new buyer page",1,sdk.createOpenOrdersInstruction({id:40n},
      {buyer,page:orderPage,systemProgram:SystemProgram.programId},program));
    await send("merchant sets unit price",0,sdk.createPublishPriceWithRecords({item:35n,amount:7},{shop:merchant},program));
    await send("buyer quotes from initialized pages",1,sdk.createQuoteWithRecords(
      {item:35n,zone:35n,priorId:36n,orderId:40n,quantity:3},{shop:merchant,buyer},program));
    const signatures = receipts.map(r => r.signature);
    let statuses;
    for (let i=0; i<120; i++) {
      statuses = (await conn.getSignatureStatuses(signatures,{searchTransactionHistory:true})).value;
      if (statuses.every(s => s?.confirmationStatus === "finalized")) break;
      await delay(500);
    }
    assert(statuses.every(s => s?.confirmationStatus === "finalized"), "local transactions did not finalize");
    const snapshot = await conn.getMultipleAccountsInfoAndContext([catalogPage, orderPage],{
      commitment:"finalized",minContextSlot:receipts.at(-1).slot});
    for (const [i, name] of ["Catalog","Orders"].entries()) {
      const layout = manifest.layouts.find(l => l.name === name);
      const expected = Buffer.alloc(layout.totalSize);
      expected[0] = layout.disc; expected[1] = layout.version;
      Buffer.from(layout.layoutId,"hex").copy(expected,4); expected.writeUInt32LE(1,12);
      if (i === 0) expected.writeUInt32LE(7,16+3*4); else expected.writeBigUInt64LE(28n,16+8*8);
      assert(snapshot.value[i].owner.equals(program));
      assert.deepEqual(snapshot.value[i].data, expected);
    }
    const hash = bytes => createHash("sha256").update(bytes).digest("hex");
    const evidence = {cluster:"localnet",genesis:await conn.getGenesisHash(),version:await conn.getVersion(),
      program:fixture.program,elfSha256:hash(elf),manifestSha256:hash(fs.readFileSync(manifestFile)),receipts,
      finalizedSlot:snapshot.context.slot, freshPages:snapshot.value.map((s,i) => ({
        key:[catalogPage,orderPage][i].toBase58(),lamports:s.lamports,dataHex:s.data.toString("hex")}))};
    fs.writeFileSync(path.join(build,"quote-localnet.json"),JSON.stringify(evidence,null,2)+"\n");
    console.table(receipts.map(({label,cu}) => ({label,cu})));
  } finally {
    if (child.exitCode === null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}
if (process.argv.includes("--validator")) validator().catch(e => { console.error(e); process.exitCode=1; });
