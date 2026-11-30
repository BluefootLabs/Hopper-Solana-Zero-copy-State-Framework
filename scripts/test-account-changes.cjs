// node scripts/test-account-changes.cjs SDK BUILD PROGRAM NEW_RUN [--devnet PAYER] [--observation PROGRAM]
// node scripts/test-account-changes.cjs SDK --replay|--devnet-replay REPORT
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { spawn } = require("node:child_process");
const { createRequire } = require("node:module");
const { setTimeout: delay } = require("node:timers/promises");
const args = process.argv.slice(2);
const option = args.indexOf("--observation");
const observationId = option < 0 ? undefined : args.splice(option,2)[1];
const [sdkDir, buildArg, programArg, runArg, flag, payerFile] = args;
const sdk = path.resolve(sdkDir);
const deps = createRequire(path.join(sdk, "package.json"));
const { Connection, Keypair, PublicKey, SystemProgram: system, SYSVAR_INSTRUCTIONS_PUBKEY: history,
  TransactionInstruction, TransactionMessage, VersionedTransaction } = deps("@solana/web3.js");
const token = deps("@solana/spl-token");
const codec = createRequire(deps.resolve("@solana/web3.js"))("bs58");
const base58 = codec.default ?? codec;
const client = require(path.join(sdk, "js"));
const lighthouse = new PublicKey("L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95");
const hash = bytes => crypto.createHash("sha256").update(bytes).digest("hex");
const meta = (pubkey, isWritable = false, isSigner = false) => ({pubkey, isWritable, isSigner});
const invalid = index => ({InstructionError:[index, "InvalidArgument"]});
const unknown = index => ({InstructionError:[index, "InvalidInstructionData"]});

function signed128(value) {
  const bytes = Buffer.alloc(16);
  bytes.writeBigUInt64LE(BigInt.asUintN(64, value));
  bytes.writeBigInt64LE(value >> 64n, 8);
  return bytes;
}

// Pinned Lighthouse SDK discriminators and Borsh shapes. Store the classic
// SPL account's amount at offset zero in the payer's Lighthouse memory PDA.
function memoryInstructions(payer, subject, id) {
  const [address, bump] = PublicKey.findProgramAddressSync([Buffer.from("memory"), payer.toBuffer(), Buffer.from([id])], lighthouse);
  const capture = new TransactionInstruction({programId:lighthouse,
    keys:[meta(lighthouse), meta(system.programId), meta(payer,true,true), meta(address,true), meta(subject)],
    data:Buffer.from([0,id,bump,0,0,64,0,8,0])});
  const compare = value => new TransactionInstruction({programId:lighthouse, keys:[meta(address),meta(subject)],
    data:Buffer.concat([Buffer.from([4,0,1,0,64,6]),signed128(BigInt(value)),Buffer.from([0])])});
  return {address,capture,compare};
}

function workload(program, payer, m, left, right, sol, memory, observation) {
  const transfer = (from,to,n) => token.createTransferCheckedInstruction(from,m,to,payer,BigInt(n),0);
  const mint = n => token.createMintToCheckedInstruction(m,right,payer,BigInt(n),0);
  const burn = n => token.createBurnCheckedInstruction(right,m,payer,BigInt(n),0);
  const check = (value, subject=right, currency=m) => client.createRequireTokensInstruction(
    {subject:subject.toBytes(),mint:currency.toBytes(),expected:BigInt(value)}, {instructions:history},program);
  const native = n => client.createRequireLamportsInstruction(
    {subject:sol.toBytes(),expected:BigInt(n)}, {instructions:history},program);
  const pay = n => system.transfer({fromPubkey:payer,toPubkey:sol,lamports:n});
  const changes = () => [transfer(left,right,9),transfer(right,right,1),transfer(right,left,2)];
  const route = () => client.createRouteInstruction({amount:4n,decimals:0},
    {source:left,mint:m,destination:right,authority:payer,tokenProgram:token.TOKEN_PROGRAM_ID},program);
  // Expected changes to left, right, supply and the separate SOL recipient.
  const cases = [
    ["create memory", [memory.capture,memory.compare(0)], null,[0,0,0,0]],
    ["stored transfers", [memory.capture,...changes(),memory.compare(7)], null,[-7,7,0,0]],
    ["reconstructed transfers", [...changes(),check(7)], null,[-7,7,0,0]],
    ["signed debit", [transfer(right,left,3),check(-3)], null,[3,-3,0,0]],
    ["mint and burn", [mint(11),burn(4),check(7)], null,[0,7,7,0]],
    ["different mint", [transfer(left,right,2),check(2,right,sol)], unknown(1),[0,0,0,0]],
    ["wrong net", [transfer(left,right,5),check(4)], invalid(1),[0,0,0,0]],
    ["different subject", [transfer(left,right,5),check(5,left)], invalid(1),[0,0,0,0]],
    ["opaque token CPI", [route(),check(4)], unknown(1),[0,0,0,0]],
    ["stored opaque token CPI", [memory.capture,route(),memory.compare(4)], null,[-4,4,0,0]],
    ["unrecognized writer after known transfer", [transfer(left,right,6),token.createRevokeInstruction(right,payer),check(6)], unknown(2),[0,0,0,0]],
    ["unrelated SOL write", [pay(13),transfer(left,right,1),check(1)], null,[-1,1,0,13]],
    ["native credits", [pay(11),pay(17),native(28)], null,[0,0,0,28]],
    ["native mismatch", [pay(9),native(10)], invalid(1),[0,0,0,0]],
    ["future transfer outside prefix", [check(0),transfer(left,right,2)], null,[-2,2,0,0]],
  ];
  if (!observation) return cases;
  const observer = require(path.resolve(sdk,"../account-observation/js"));
  const id = new PublicKey(observation);
  const initial = cases.reduce((sum,c)=>sum+c[3][1],25);
  const start = (amount,holding=right,mint=m) => observer.createStartInstruction(
    {mint:mint.toBytes(),amount:BigInt(amount)}, {holding}, id);
  const finish = (net,holding=right,at=0) => observer.createFinishInstruction(
    {at,expected:BigInt(net)}, {instructions:history,holding}, id);
  const owner = () => observer.createStartAuthorityInstruction({authority:payer.toBytes()},{holding:right},id);
  const handoff = (expected) => observer.createFinishHandoffInstruction(
    {at:0,expected:expected.toBytes()},{instructions:history,holding:right},id);
  const rotate = () => token.createSetAuthorityInstruction(right,payer,token.AuthorityType.AccountOwner,sol);
  return cases.concat([
    ["observed opaque token CPI",[start(initial),route(),finish(4)],null,[-4,4,0,0]],
    ["stale observed start",[start(initial),route(),finish(4)],invalid(0),[0,0,0,0]],
    ["other starting mint",[start(initial+4,right,sol),route(),finish(4)],invalid(0),[0,0,0,0]],
    ["other final account",[start(initial+4),route(),finish(4,left)],invalid(2),[0,0,0,0]],
    ["wrong observed change",[start(initial+4),route(),finish(3)],invalid(2),[0,0,0,0]],
    ["other start issuer",[start(initial+4),route(),finish(4,right,1)],{InstructionError:[2,"IncorrectProgramId"]},[0,0,0,0]],
    ["signed debit after observation",[start(initial+4),transfer(right,left,3),finish(-3)],null,[3,-3,0,0]],
    ["unchanged authority",[owner(),handoff(payer)],invalid(1),[0,0,0,0]],
    ["wrong new authority",[owner(),rotate(),handoff(left)],invalid(2),[0,0,0,0]],
    ["verified authority handoff",[owner(),rotate(),handoff(sol)],null,[0,0,0,0]],
  ]);
}

async function rpcTransaction(url, signature, commitment) {
  for (let attempt=0; attempt<9; attempt++) {
    const response = await fetch(url,{method:"POST",headers:{"content-type":"application/json"},
      body:JSON.stringify({jsonrpc:"2.0",id:1,method:"getTransaction",params:[signature,
        {encoding:"base64",commitment,maxSupportedTransactionVersion:0}]})});
    if (response.status !== 429) {
      assert(response.ok, "RPC HTTP " + response.status);
      const reply = await response.json();
      if (reply.result) return reply.result;
      if (reply.error && reply.error.code !== 429) throw Error(JSON.stringify(reply.error));
    }
    await delay(Math.min(500 * 2 ** attempt, 6000));
  }
  throw Error("Receipt unavailable for " + signature);
}

function verify(report) {
  const [payer,m,left,right,sol,program] = ["payer","mint","left","right","nativeRecipient","program"]
    .map(field=>new PublicKey(report[field]));
  const memory = memoryInstructions(payer,right,report.memoryId);
  assert.equal(String(memory.address),report.memory);
  const cases = workload(program,payer,m,left,right,sol,memory,report.observationProgram);
  const setup = ["initialize mint","initialize holdings","fund balances"];
  assert.equal(report.transactions.length,cases.length+setup.length);
  let state = [1000,25,1025,2000000];
  assert.deepEqual(report.transactions[setup.length-1].after,state);
  for (const [index,row] of report.transactions.entries()) {
    const tx = VersionedTransaction.deserialize(Buffer.from(row.wireBase64,"base64"));
    const message = tx.message;
    const keys = message.staticAccountKeys;
    assert(keys[0].equals(payer));
    assert.equal(base58.encode(tx.signatures[0]),row.signature);
    for (let n=0;n<tx.signatures.length;n++) {
      const spki = Buffer.concat([Buffer.from("302a300506032b6570032100","hex"),keys[n].toBuffer()]);
      assert(crypto.verify(null,Buffer.from(message.serialize()),{key:spki,format:"der",type:"spki"},tx.signatures[n]));
    }
    assert.equal(row.bytes,Buffer.from(tx.serialize()).length);
    assert(row.cu>0 && row.slot>0);
    assert.deepEqual(keys.filter((_,n)=>message.isAccountWritable(n)).map(String),row.writes);
    if (index<setup.length) { assert.equal(row.name,setup[index]); assert.equal(row.err,null); continue; }
    const [name,ixs,error,delta] = cases[index-setup.length];
    assert.equal(row.name,name);
    assert.deepEqual(row.err,error);
    assert.equal(message.compiledInstructions.length,ixs.length);
    for (const [i,ix] of ixs.entries()) {
      const actual = message.compiledInstructions[i];
      assert(keys[actual.programIdIndex].equals(ix.programId));
      assert.deepEqual(actual.accountKeyIndexes.map(n=>String(keys[n])), ix.keys.map(k=>String(k.pubkey)));
      assert.deepEqual(Buffer.from(actual.data),ix.data);
    }
    state = state.map((v,i)=>v+delta[i]);
    assert.deepEqual(row.after,state,name);
  }
  assert.deepEqual(report.final,state);
  const stored=report.transactions.find(r=>r.name==="stored transfers");
  const reconstructed=report.transactions.find(r=>r.name==="reconstructed transfers");
  assert(stored.writes.includes(report.memory));
  assert.deepEqual(stored.writes.filter(k=>k!==report.memory).sort(),[...reconstructed.writes].sort());
  if(report.observationProgram) {
    const observed=report.transactions.find(r=>r.name==="observed opaque token CPI");
    assert.deepEqual([...observed.writes].sort(),[...reconstructed.writes].sort());
    assert.equal(report.finalAuthority,report.nativeRecipient);
  }
  console.log("Verified",cases.length,"signed cases, including independent stored and reconstructed results.");
}

// A public RPC can interrupt the client after it accepts a signed message.
// A resumed run first resolves each saved signature and never resends that wire.
function restoreAmounts(previous, result, message, report) {
  const amounts=[...previous];
  const keys=message.staticAccountKeys.map(String);
  for(const entry of result.meta.postTokenBalances ?? []) {
    const key=keys[entry.accountIndex];
    const index=[report.left,report.right].indexOf(key);
    if(index>=0) {
      assert.equal(entry.mint,report.mint);
      amounts[index]=Number(entry.uiTokenAmount.amount);
    }
  }
  // This fixture creates one mint with exactly these two holdings.
  amounts[2]=amounts[0]+amounts[1];
  const recipient=keys.indexOf(report.nativeRecipient);
  if(recipient>=0) amounts[3]=result.meta.postBalances[recipient];
  return amounts;
}

function publicDevnet() {
  // Space requests and handle both endpoint and per-method quotas.
  const limitedFetch=async (url,opts)=>{
    for(let attempt=0;attempt<12;attempt++) {
      await delay(attempt ? Math.min(2000*attempt,12000) : 850);
      const reply=await fetch(url,opts);
      if(reply.status!==429) return reply;
      await reply.arrayBuffer();
    }
    throw Error("Devnet RPC remained rate-limited");
  };
  return new Connection("https://api.devnet.solana.com",{commitment:"confirmed",fetch:limitedFetch});
}

async function run(rpc, program, payer, runPath) {
  const genesis = await rpc.getGenesisHash();
  const resume=flag==="--resume-devnet";
  if (flag) assert.equal(genesis,"EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  if(!resume) fs.mkdirSync(runPath, {recursive:false});
  function fresh(name) {
    if(resume) return Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(path.join(runPath,name+"-keypair.json")))));
    const k = Keypair.generate();
    fs.writeFileSync(path.join(runPath,name+"-keypair.json"),JSON.stringify([...k.secretKey]),{flag:"wx",mode:0o600});
    return k;
  }
  const [mint,left,right,sol] = ["mint","left","right","sol"].map(fresh);
  const [m,l,r,s] = [mint,left,right,sol].map(k=>k.publicKey);
  const pk = payer.publicKey;
  let id=m.toBytes()[0], memory;
  const captureFile=path.join(runPath,"create memory.wire");
  const recordedMemory=resume && fs.existsSync(captureFile);
  if(recordedMemory) {
    const wire=fs.readFileSync(captureFile);
    id=VersionedTransaction.deserialize(wire).message.compiledInstructions[0].data[1];
  }
  for(let i=0; i<256; i++,id=(id+1)%256) {
    memory=memoryInstructions(pk,r,id);
    if (recordedMemory || !(await rpc.getAccountInfo(memory.address))) break;
    if (i===255) throw Error("No unused Lighthouse memory PDA for the test payer");
  }
  const report = {genesis,version:await rpc.getVersion(),program:String(program),payer:String(pk),mint:String(m),
    left:String(l),right:String(r),nativeRecipient:String(s),memoryId:id,memory:String(memory.address),programs:{},transactions:[]};
  if(observationId) report.observationProgram=String(new PublicKey(observationId));
  const programs=[program,lighthouse,token.TOKEN_PROGRAM_ID];
  if(observationId) programs.push(new PublicKey(observationId));
  for (const key of programs) {
    const info=await rpc.getAccountInfo(key,"finalized");
    assert(info?.executable,String(key));
    const elf=info.owner.toBase58()==="BPFLoaderUpgradeab1e11111111111111111111111"
      ? (await rpc.getAccountInfo(new PublicKey(info.data.subarray(4,36)),"finalized")).data.subarray(45) : info.data;
    report.programs[String(key)]=hash(elf);
    const fixture=key.equals(program) ? "hopper_account_changes.so" : String(key)===observationId ? "hopper_account_observation.so" : null;
    if(fixture) {
      const build=fs.readFileSync(path.join(buildArg,fixture));
      assert(elf.subarray(0,build.length).equals(build) && elf.subarray(build.length).every(byte=>byte===0),
        "Deployed bytes differ from "+fixture);
      report.executables ??= {};
      report.executables[String(key)]={bytes:build.length,sha256:hash(build),allocatedBytes:elf.length};
    }
  }
  const snapshot = async (slot,commitment) => {
    const {value}=await rpc.getMultipleAccountsInfoAndContext([l,r,m,s],{minContextSlot:slot,commitment});
    assert(value.slice(0,3).every(a=>a.owner.equals(token.TOKEN_PROGRAM_ID)));
    return [Number(token.AccountLayout.decode(value[0].data).amount),Number(token.AccountLayout.decode(value[1].data).amount),
      Number(token.MintLayout.decode(value[2].data).supply),value[3].lamports];
  };
  async function send(name,ixs,signers,expected,captureState=true) {
    const witness=path.join(runPath,name+".wire");
    const restored=resume && fs.existsSync(witness);
    let wire,signature;
    if(restored) {
      wire=fs.readFileSync(witness);
      signature=base58.encode(VersionedTransaction.deserialize(wire).signatures[0]);
    } else {
      const block=await rpc.getLatestBlockhash();
      const message=new TransactionMessage({payerKey:pk,recentBlockhash:block.blockhash,instructions:ixs}).compileToV0Message();
      const tx=new VersionedTransaction(message);
      tx.sign([payer,...signers]);
      wire=Buffer.from(tx.serialize());
      const sim=await rpc.simulateTransaction(tx,{sigVerify:true,commitment:"confirmed"});
      assert.deepEqual(sim.value.err,expected,name+" simulation "+(sim.value.logs??[]).join(" "));
      fs.writeFileSync(witness,wire,{flag:"wx"});
      signature=await rpc.sendRawTransaction(wire,{skipPreflight:true});
    }
    const message=VersionedTransaction.deserialize(wire).message;
    const expectedMessage=new TransactionMessage({payerKey:pk,recentBlockhash:message.recentBlockhash,instructions:ixs}).compileToV0Message();
    assert.deepEqual(message.serialize(),expectedMessage.serialize());
    const result=await rpcTransaction(rpc.rpcEndpoint,signature,"confirmed");
    assert.deepEqual(result.meta.err,expected,name+" "+(result.meta.logMessages??[]).join(" "));
    assert.equal(result.transaction[0],wire.toString("base64"));
    const row={name,signature,slot:result.slot,cu:result.meta.computeUnitsConsumed,fee:result.meta.fee,bytes:wire.length,
      err:result.meta.err,wireBase64:result.transaction[0],writes:message.staticAccountKeys.filter((_,n)=>message.isAccountWritable(n)).map(String),
      after:captureState ? (restored ? restoreAmounts(report.transactions.at(-1)?.after ?? [0,0,0,0],result,message,report)
        : await snapshot(result.slot,"confirmed")) : null};
    if(restored && captureState) row.afterSource="receipt token balances, issued supply and recipient lamports";
    report.transactions.push(row);
    console.log(name,row.cu,"CU",row.bytes,"bytes");
  }
  const rent=await rpc.getMinimumBalanceForRentExemption(token.ACCOUNT_SIZE);
  const mintRent=await rpc.getMinimumBalanceForRentExemption(token.MINT_SIZE);
  const create=(key,size,lamports)=>system.createAccount({fromPubkey:pk,newAccountPubkey:key,lamports,space:size,programId:token.TOKEN_PROGRAM_ID});
  await send("initialize mint",[create(m,token.MINT_SIZE,mintRent),token.createInitializeMint2Instruction(m,0,pk,null)],[mint],null,false);
  await send("initialize holdings",[l,r].flatMap(k=>[create(k,token.ACCOUNT_SIZE,rent),
    token.createInitializeAccount3Instruction(k,m,pk)]),[left,right],null,false);
  await send("fund balances",[token.createMintToCheckedInstruction(m,l,pk,1000n,0),
    token.createMintToCheckedInstruction(m,r,pk,25n,0),system.transfer({fromPubkey:pk,toPubkey:s,lamports:2000000})],[],null);
  for(const [name,ixs,error] of workload(program,pk,m,l,r,s,memory,observationId)) await send(name,ixs,[],error);
  for(let i=0;i<100;i++) {
    const {value}=await rpc.getSignatureStatuses(report.transactions.map(t=>t.signature),{searchTransactionHistory:true});
    if(value.every((status,n)=>status?.confirmationStatus==="finalized" && status.slot===report.transactions[n].slot &&
      JSON.stringify(status.err)===JSON.stringify(report.transactions[n].err))) break;
    if(i===99) throw Error("Finality timeout");
    await delay(1000);
  }
  report.final=await snapshot(report.transactions.at(-1).slot,"finalized");
  if(observationId) report.finalAuthority=String((await token.getAccount(rpc,r,"finalized")).owner);
  verify(report);
  fs.writeFileSync(path.join(runPath,"evidence.json"),JSON.stringify(report,null,2)+"\n",{flag:"wx"});
}

async function main() {
  if(buildArg==="--replay" || buildArg==="--devnet-replay") {
    const report=JSON.parse(fs.readFileSync(programArg));
    verify(report);
    if(buildArg==="--devnet-replay") {
      const rpc=publicDevnet();
      assert.equal(report.genesis,"EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
      assert.equal(await rpc.getGenesisHash(),report.genesis);
      let state=[0,0,0,0];
      for(const row of report.transactions) {
        const tx=await rpcTransaction(rpc.rpcEndpoint,row.signature,"finalized");
        assert.deepEqual([tx.transaction[0],tx.slot,tx.meta.computeUnitsConsumed,tx.meta.err,tx.meta.fee],
          [row.wireBase64,row.slot,row.cu,row.err,row.fee]);
        state=restoreAmounts(state,tx,VersionedTransaction.deserialize(Buffer.from(row.wireBase64,"base64")).message,report);
        if(row.after) assert.deepEqual(state,row.after,row.name);
        if(row.name==="verified authority handoff") {
          const index=VersionedTransaction.deserialize(Buffer.from(row.wireBase64,"base64")).message.staticAccountKeys.findIndex(k=>String(k)===report.right);
          assert.equal(tx.meta.preTokenBalances.find(b=>b.accountIndex===index).owner,report.payer);
          assert.equal(tx.meta.postTokenBalances.find(b=>b.accountIndex===index).owner,report.finalAuthority);
        }
        await delay(1200);
      }
      console.log("Verified finalized devnet receipts and per-case balances.");
    }
    return;
  }
  const program=new PublicKey(programArg);
  if(["--devnet","--resume-devnet"].includes(flag) && payerFile) {
    const payer=Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(payerFile))));
    return run(publicDevnet(),program,payer,runArg);
  }
  if(flag || !runArg) throw Error("Expected SDK BUILD PROGRAM NEW_RUN [--devnet PAYER]");
  const payer=Keypair.generate(), temp=fs.mkdtempSync(path.join(os.tmpdir(),"hopper-changes-"));
  const port=Number(process.env.HOPPER_QUOTE_RPC_PORT || 20635);
  const log=fs.openSync(path.join(temp,"validator.log"),"w");
  const funds=path.join(temp,"payer.json");
  fs.writeFileSync(funds,JSON.stringify({pubkey:String(payer.publicKey),account:{owner:String(system.programId),
    lamports:1000000000,data:["","base64"],executable:false,rentEpoch:0}}));
  const args=["--log","--ledger",path.join(temp,"ledger"),"--bind-address","127.0.0.1","--rpc-port",String(port),
    "--faucet-port",String(port+11),"--gossip-port",String(port+12),"--dynamic-port-range",(port+13)+"-"+(port+61),
    "--account",String(payer.publicKey),funds,"--bpf-program",String(program),path.resolve(buildArg,"hopper_account_changes.so"),
    "--bpf-program",String(lighthouse),path.resolve(buildArg,"lighthouse-mainnet.so")];
  if(observationId) args.push("--bpf-program",observationId,path.resolve(buildArg,"hopper_account_observation.so"));
  const child=spawn(process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator",args,{cwd:temp,stdio:["ignore",log,log]});
  const ended=new Promise(resolve=>{child.once("exit",resolve);child.once("error",resolve);});
  const rpc=new Connection("http://127.0.0.1:"+port,"confirmed");
  try {
    let ready=false;
    for(let i=0;i<150 && child.exitCode===null && !ready;i++) {
      try {ready=await rpc.getSlot()>=4;} catch {}
      if(!ready) await delay(500);
    }
    if(!ready) throw Error(fs.readFileSync(path.join(temp,"validator.log"),"utf8").split("\n").slice(-24).join("\n"));
    await run(rpc,program,payer,runArg);
  } catch (error) {
    console.error(fs.readFileSync(path.join(temp,"validator.log"),"utf8").split("\n").slice(-12).join("\n"));
    throw error;
  } finally {
    if(child.exitCode===null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}
main().then(()=>process.exit(0),e=>{console.error(e);process.exit(1);});
