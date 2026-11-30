// node scripts/test-settlement-placement.cjs <build root> <SDK root> [Kit project] [--grouped|--ordered]
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const {spawn} = require("node:child_process");
const {createHash, createPublicKey, verify} = require("node:crypto");
const {createRequire} = require("node:module");
const {setTimeout: delay} = require("node:timers/promises");
const args = process.argv.slice(2);
const grouped = args.at(-1) === "--grouped";
const ordered = args.at(-1) === "--ordered";
if (grouped || ordered) args.pop();
const [build, clients, kitProject = clients] = args.map(p => path.resolve(p));
const modes = ordered ? ["linear","two-lane"] : ["linear", "two-lane", grouped ? "grouped" : "profiled"];
const deps = createRequire(path.join(clients, "linear/js/index.js"));
const kitDeps = createRequire(path.join(kitProject, "package.json"));
const {signedV1,landV1Wire} = require("./record-v1.cjs");
const {Connection, Keypair, PublicKey, SystemProgram, TransactionMessage, VersionedTransaction} = deps("@solana/web3.js");
const codec = createRequire(deps.resolve("@solana/web3.js"))("bs58");
const bs58 = codec.default ?? codec;
const hash = bytes => createHash("sha256").update(bytes).digest();
const key = label => Keypair.fromSeed(hash("local Hopper settlement placement " + label));
const issuer = key("issuer");
const payers = [key("left payer"), key("right payer")];
if (ordered) payers.push(key("third payer"));
const programId = mode => key("program " + mode).publicKey;
const elfFile = mode => path.join(build, mode, "hopper_record_ledger.so");

function conflicts(left, right) {
  return left.staticAccountKeys.filter((key, i) => {
    const j = right.staticAccountKeys.findIndex(other => key.equals(other));
    return j >= 0 && (left.isAccountWritable(i) || right.isAccountWritable(j));
  }).map(key => key.toBase58());
}

async function landV1(rpc, payer, ix, sdk) {
  const block = await rpc.getLatestBlockhash();
  const signed = signedV1(kitDeps,block,[payer,issuer],[ix]);
  const receipt = await landV1Wire(rpc,block,signed,"v1 settlement");
  const decoded = signed.message;
  const [[access]] = sdk.captureRecordWorkload("Book",ix.programId,[[{message:decoded}]]);
  assert.deepEqual(access.writes.map(r=>r.id), ["0","1","2"]);
  assert.deepEqual(access.writeAccounts,[payer.publicKey.toBase58()]);
  return receipt;
}

async function exercise(rpc, mode) {
  const sdk = require(path.join(clients, mode, "js/index.js"));
  const manifest = fs.readFileSync(path.join(build, mode, "manifest.json"));
  const book = JSON.parse(manifest).layouts.find(l => l.name === "Book");
  const mask = {linear:0, "two-lane":1, profiled:4}[mode];
  const program = programId(mode), namespace = issuer.publicKey;
  const info = await rpc.getAccountInfo(program);
  assert(info?.executable);
  const elf = info.owner.toBase58() === "BPFLoaderUpgradeab1e11111111111111111111111"
    ? (await rpc.getAccountInfo(new PublicKey(info.data.subarray(4,36)))).data.subarray(45) : info.data;
  assert.deepEqual(elf, fs.readFileSync(elfFile(mode)));
  const pages = new Map();
  // Independent oracle for the compiler's table. Never derive it from the SDK.
  const offset = slot => mode === "grouped" ? Number([3,4,7].includes(slot)) : slot & mask;
  const number = id => (id >> 4n) ^ BigInt(offset(Number(id & 15n)));
  const route = id => {
    const n = number(id), bytes = Buffer.alloc(8);
    bytes.writeBigUInt64LE(n);
    const [page] = PublicKey.findProgramAddressSync([Buffer.from("hopper-index-v1"),
      Buffer.from(book.layoutId, "hex"), namespace.toBuffer(), bytes], program);
    const actual = sdk.resolveIndexedRecord("Book", program, namespace, id);
    assert.equal(actual.number, n);
    assert.equal(actual.slot, Number(id & 15n));
    assert(actual.page.equals(page));
    return page;
  };
  for (const id of [0n,1n,2n,3n,4n,5n,6n,7n,16n,255n,(1n<<64n)-1n]) route(id);
  const receipts = [];
  async function land(label, payer, instructions, error = null, lifetime) {
    const block = lifetime ?? await rpc.getLatestBlockhash();
    const message = new TransactionMessage({payerKey:payer.publicKey, recentBlockhash:block.blockhash, instructions}).compileToV0Message();
    const transaction = new VersionedTransaction(message);
    transaction.sign(payer === issuer ? [issuer] : [payer, issuer]);
    const wire = transaction.serialize();
    const sig = await rpc.sendRawTransaction(wire, {skipPreflight:true});
    const confirmation = await rpc.confirmTransaction({...block,signature:sig}, "confirmed");
    assert.deepEqual(confirmation.value.err,error,label);
    const result = await rpc.getTransaction(sig, {commitment:"confirmed",maxSupportedTransactionVersion:0});
    assert(result, label);
    assert.deepEqual(result.meta.err, error, label);
    const landed = result.transaction.message;
    assert.deepEqual(landed.serialize(), message.serialize());
    const signed = VersionedTransaction.deserialize(wire);
    assert.equal(bs58.encode(signed.signatures[0]), sig);
    signed.signatures.forEach((signature, i) => {
      const signer = createPublicKey({type:"spki",format:"der",key:Buffer.concat([
        Buffer.from("302a300506032b6570032100","hex"), landed.staticAccountKeys[i].toBuffer()])});
      assert(verify(null, landed.serialize(), signer, signature));
    });
    receipts.push({label, signature:sig, slot:result.slot, cu:result.meta.computeUnitsConsumed, error, wireBase64:Buffer.from(wire).toString("base64")});
    return landed;
  }
  const opening = [];
  for (const id of [0n,1n,2n,3n,4n,5n,6n,7n,...(grouped ? [16n,19n,20n] : ordered ? [16n,17n,21n] : [])]) {
    if (pages.has(number(id))) continue;
    const page = route(id);
    pages.set(number(id),page);
    opening.push(sdk.createOpenInstruction({id}, {issuer:namespace,page,systemProgram:SystemProgram.programId}, program));
  }
  await land("open pages",issuer,opening);
  const balances = new Map([[0n,50n],[1n,10n],[4n,50n],[5n,10n]]);
  if (grouped) {
    balances.set(3n,50n);
    balances.set(16n,50n);
  }
  await land(grouped ? "fund six balances" : "fund four balances",issuer,[...balances].map(([id,amount]) =>
    sdk.createIssueInstruction({id,amount}, {issuer:namespace}, program)));
  function settle(ids, amount, fee) {
    const [fromId,toId,feeId] = ids;
    const args = {fromId,toId,feeId,amount,fee};
    const ix = sdk.createSettleInstruction(args,{issuer:namespace},program);
    const expected = [...new Set(ids.map(id => route(id).toBase58()))];
    assert.deepEqual(ix.keys.slice(1).map(k => [k.pubkey.toBase58(),k.isWritable,k.isSigner]),expected.map(k=>[k,true,false]));
    assert.deepEqual(sdk.createSettleInstruction(args,{issuer:namespace},program,ix.keys.slice(1)),ix);
    return ix;
  }
  const windows = [];
  const scenarios = grouped ? [
    ["training",[[0n,1n,2n],[3n,4n,7n]],6n,1n,false],
    ["held out",[[0n,19n,20n],[16n,3n,4n]],3n,1n,false],
    ["shared fee record",[[0n,1n,2n],[3n,4n,2n]],5n,1n,false],
    ["shared payer",[[0n,1n,2n],[3n,4n,7n]],4n,1n,true],
  ] : [
    ["training",[[0n,1n,2n],[4n,5n,6n]],6n,1n,false],
    ["held out",[[1n,2n,3n],[5n,6n,7n]],3n,1n,false],
    ["shifted",[[0n,4n,2n],[1n,5n,3n]],2n,1n,false],
    ["shared fee record",[[0n,1n,2n],[4n,5n,2n]],5n,1n,false],
    ["shared payer",[[0n,1n,2n],[4n,5n,6n]],4n,1n,true],
  ];
  for (const [label,groups,amount,fee,sharedPayer] of scenarios) {
    const messages = [], pageReferences = [];
    for (const [i,ids] of groups.entries()) {
      const ix = settle(ids,amount,fee);
      messages.push(await land(label+" "+i,payers[sharedPayer ? 0 : i],[ix]));
      pageReferences.push(ix.keys.length-1);
      for (const [j,delta] of [-amount,amount-fee,fee].entries())
        balances.set(ids[j],(balances.get(ids[j])??0n)+delta);
    }
    const keys = conflicts(...messages);
    if (label === "training" || label === "held out") {
      const crossesBasePages = grouped && label === "held out" && mode === "linear";
      const refs = crossesBasePages || mode === "two-lane" ? 2 : 1;
      assert.equal(keys.length,{linear:refs,"two-lane":2,profiled:0,grouped:0}[mode]);
      assert.deepEqual(pageReferences,[refs,refs]);
    } else if (label === "shifted") {
      assert.equal(keys.length,{linear:1,"two-lane":0,profiled:2}[mode]);
      assert.deepEqual(pageReferences,mode === "profiled" ? [2,2] : [1,1]);
    } else {
      const shared = label === "shared payer" ? payers[0].publicKey : route(2n);
      assert(keys.includes(shared.toBase58()));
    }
    windows.push({label,pageReferences,conflictingKeys:keys});
  }
  receipts.push(await landV1(rpc, payers[0], settle([0n,1n,2n],2n,1n), sdk));
  balances.set(0n,balances.get(0n)-2n);
  balances.set(1n,balances.get(1n)+1n);
  balances.set(2n,balances.get(2n)+1n);
  let schedule;
  if (ordered) {
    const ids = [17n,5n,16n,1n,21n];
    const sponsors = [2,1,1,0,0];
    const lifetime = await rpc.getLatestBlockhash();
    const batch = ids.map((id,i) => {
      const ix = sdk.createIssueInstruction({id,amount:1n},{issuer:namespace},program);
      const payer = payers[sponsors[i]];
      const message = new TransactionMessage({payerKey:payer.publicKey,recentBlockhash:lifetime.blockhash,
        instructions:[ix]}).compileToV0Message();
      return {message,ix,payer};
    });
    schedule = sdk.scheduleTransactions(batch);
    assert.equal(schedule.batches.length,mode === "linear" ? 3 : 4);
    for (const round of schedule.batches) {
      for (const [at,i] of round.entries()) for (const j of round.slice(0,at)) {
        assert.deepEqual(conflicts(batch[i].message,batch[j].message),[]);
      }
      await Promise.all(round.map(async i => {
        const {message,ix,payer} = batch[i];
        const landed = await land("ordered "+i,payer,[ix],null,lifetime);
        assert.deepEqual(landed.serialize(),message.serialize());
        balances.set(ids[i],(balances.get(ids[i])??0n)+1n);
      }));
    }
  }
  const before = await rpc.getMultipleAccountsInfo([...pages.values()]);
  if (mode === "grouped") {
    const wrong = settle([0n,1n,2n],2n,1n);
    wrong.keys[1] = {...wrong.keys[1],pubkey:route(3n)};
    await land("refuse another live page",payers[0],[wrong],{InstructionError:[0,"InvalidSeeds"]});
  }
  await land("rollback both settlements", payers[0],[
    settle([0n,1n,2n],2n,1n),settle([4n,5n,6n],1000n,1n)
  ], {InstructionError:[1,"ArithmeticOverflow"]});
  for (let retry=0; retry<120; retry++) {
    const statuses=(await rpc.getSignatureStatuses(receipts.map(r=>r.signature))).value;
    if (statuses.every((s,i)=>s?.confirmationStatus==="finalized" &&
      JSON.stringify(s.err)===JSON.stringify(receipts[i].error))) break;
    assert(retry<119,"finalization timed out");
    await delay(500);
  }
  const snapshot=await rpc.getMultipleAccountsInfoAndContext([...pages.values()],
    {commitment:"finalized",minContextSlot:receipts.at(-1).slot});
  assert.deepEqual(snapshot.value,before);
  const state=[...pages.entries()].map(([n,page],i)=>{
    const account=snapshot.value[i], expected=Buffer.alloc(book.totalSize);
    expected[0]=book.disc; expected[1]=book.version;
    Buffer.from(book.layoutId,"hex").copy(expected,4); expected.writeUInt32LE(1,12);
    for (let slot=0;slot<16;slot++) {
      const id=((n ^ BigInt(offset(slot))) << 4n) | BigInt(slot);
      expected.writeBigUInt64LE(balances.get(id)??0n,book.fields[0].offset+8*slot);
    }
    assert(account.owner.equals(program));
    assert.deepEqual(account.data,expected);
    return {number:String(n),page:page.toBase58(),lamports:account.lamports,dataHex:account.data.toString("hex")};
  });
  return {mode,program:program.toBase58(),mask,layoutId:book.layoutId,elfSha256:hash(elf).toString("hex"),
    manifestSha256:hash(manifest).toString("hex"),windows,schedule,receipts,state,finalizedSlot:snapshot.context.slot};
}

async function main() {
  const port=Number(process.env.HOPPER_QUOTE_RPC_PORT??19799);
  assert(Number.isInteger(port) && port>=1024 && port<=65474);
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),"hopper-settlement-"));
  const args=["--log","--ledger",path.join(temp,"ledger"),"--bind-address","127.0.0.1","--rpc-port",String(port),
    "--gossip-port",String(port+12),"--faucet-port",String(port+11),"--dynamic-port-range",(port+13)+"-"+(port+61)];
  for (const mode of modes) args.push("--bpf-program",programId(mode).toBase58(),elfFile(mode));
  for (const {publicKey} of [issuer,...payers]) {
    const file=path.join(temp,publicKey.toBase58()+".json");
    fs.writeFileSync(file,JSON.stringify({pubkey:publicKey,account:{owner:SystemProgram.programId,lamports:100_000_000,
      data:["","base64"],rentEpoch:0,executable:false}}));
    args.push("--account",publicKey.toBase58(),file);
  }
  const log=fs.openSync(path.join(temp,"validator.log"),"w");
  const child=spawn(process.env.HOPPER_QUOTE_VALIDATOR||"solana-test-validator",args,{cwd:temp,stdio:["ignore",log,log],windowsHide:true});
  const ended=new Promise(resolve=>{child.once("error",resolve);child.once("exit",resolve)});
  const rpc=new Connection("http://127.0.0.1:"+port,"confirmed");
  try {
    let ready=false;
    for(let i=0;i<90 && !ready && child.exitCode===null;i++) {
      try {ready=(await rpc.getSlot())>=8;} catch {}
      if (!ready) await delay(1000);
    }
    assert(ready,"validator startup failed: "+temp);
    const runs=[];
    for(const mode of modes) {
      const run=await exercise(rpc,mode);
      runs.push(run);
      console.log(mode,run.windows.map(w=>[w.label,w.pageReferences,w.conflictingKeys.length]));
    }
    const evidence={cluster:"localnet",genesis:await rpc.getGenesisHash(),version:await rpc.getVersion(),runs};
    fs.writeFileSync(path.join(build,ordered ? "ordered-localnet.json":"settlements-localnet.json"),JSON.stringify(evidence,null,2)+"\n");
  } finally {
    if(child.exitCode===null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}
main().catch(error=>{
  // main's finally has stopped the validator. A failed confirmation can leave a client websocket retrying.
  process.stderr.write(String(error.stack ?? error)+"\n",()=>process.exit(1));
});
