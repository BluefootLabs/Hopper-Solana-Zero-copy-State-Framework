// Run with the pinned SDK and Agave on a new loopback-only ledger.
const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const anchor = require("@coral-xyz/anchor");
const { IDL } = require("@marinade.finance/marinade-ts-sdk/dist/src/programs/idl/types/marinade_finance");
const w = anchor.web3;
const sha = b => createHash("sha256").update(b).digest("hex");
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function wait(check, label) {
  for (let n = 0; n < 150; n++) {
    const result = await check();
    if (result) return result;
    await sleep(250);
  }
  throw Error("Timed out waiting for " + label);
}

async function main() {
  const [reference, replacement, callerBinary, snapshotFile, output] = process.argv.slice(2).map(p=>path.resolve(p));
  assert(output && !fs.existsSync(output));
  const rpcUrl = "http://127.0.0.1:22471";
  const programId = new w.PublicKey("MarBmsSgKXdrN1egZf5sqe1TMai9K1rChYNDJgjq7aD");
  const state = new w.PublicKey("8szGkuLTAux9XMgZ2vtY39jVSowEcpBfFfD8hXSEqdGC");
  assert.equal(sha(fs.readFileSync(reference)), "296fd550ce78a556ba05dbaff8f8fd6c04fa538bc99f9a0a836e5e430645a3ac");
  const snapshot = JSON.parse(fs.readFileSync(snapshotFile));
  const original = Buffer.from(snapshot.value.data[0],"base64");
  assert.equal(snapshot.value.owner,programId.toBase58());
  const payer = w.Keypair.generate(), other = w.Keypair.generate(), caller = w.Keypair.generate().publicKey;
  const rpc = new w.Connection(rpcUrl, "confirmed");
  const provider = new anchor.AnchorProvider(rpc, new anchor.Wallet(payer), {commitment:"confirmed"});
  const program = new anchor.Program(IDL,programId,provider);
  const codec = program.coder.accounts;
  const actual = codec.decode("state",original);
  const prefix = await codec.encode("state",actual);
  assert.deepEqual(prefix, original.subarray(0,prefix.length));
  async function localState(paused) {
    const data = Buffer.from(original);
    (await codec.encode("state",{...actual, pauseAuthority:payer.publicKey,paused})).copy(data);
    return data;
  }
  const off = await localState(false), on = await localState(true);
  assert.equal(on.filter((v,i)=>v!==off[i]).length,1);
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),"hopper-marinade-"));
  function jsonFile(name, obj) {
    const filename=path.join(dir,name+".json");
    fs.writeFileSync(filename,JSON.stringify(obj),{mode:0o600,flag:"wx"});
    return filename;
  }
  const payerFile=jsonFile("payer",[...payer.secretKey]);
  const bufferKey=jsonFile("buffer",[...w.Keypair.generate().secretKey]);
  const accountFile=jsonFile("state",{pubkey:state.toBase58(),account:{
    executable:false,owner:programId.toBase58(),lamports:snapshot.value.lamports,rentEpoch:0,
    space:off.length,data:[off.toString("base64"),"base64"]}});
  const cli=(...args)=>JSON.parse(execFileSync("solana",["--url",rpcUrl,"--commitment","confirmed",
    "--keypair",payerFile,"--output","json",...args],{encoding:"utf8",timeout:240000}));
  const version=execFileSync("solana-test-validator",["--version"],{encoding:"utf8"}).trim();
  const log=fs.openSync(path.join(dir,"validator.log"),"w");
  const validator=spawn("solana-test-validator",["--log","--ledger",path.join(dir,"ledger"),
    "--bind-address","127.0.0.1","--rpc-port","22471","--faucet-port","22611",
    "--dynamic-port-range","22620-22648","--mint",payer.publicKey.toBase58(),
    "--upgradeable-program",programId.toBase58(),reference,payer.publicKey.toBase58(),
    "--upgradeable-program",caller.toBase58(),callerBinary,payer.publicKey.toBase58(),
    "--account",state.toBase58(),accountFile],{cwd:dir,stdio:["ignore",log,log]});
  const stopped=new Promise(resolve=>validator.once("exit",resolve));
  async function image(key,file,immutable=false) {
    const loader=new w.PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
    const acct=await rpc.getAccountInfo(key);
    assert(acct.executable && acct.owner.equals(loader) && acct.data.readUInt32LE(0)===2);
    const pd=await rpc.getAccountInfo(new w.PublicKey(acct.data.subarray(4,36)));
    assert(pd.owner.equals(loader) && pd.data.readUInt32LE(0)===3);
    if (immutable) assert.equal(pd.data[12],0);
    const bytes=fs.readFileSync(file);
    assert.deepEqual(pd.data.subarray(45,45+bytes.length),bytes);
    assert(pd.data.subarray(45+bytes.length).every(b=>b===0));
    return {sha256:sha(bytes),bytes:bytes.length,slot:Number(pd.data.readBigUInt64LE(4))};
  }
  async function checkState(expected) {
    const acct=await rpc.getAccountInfo(state);
    assert(acct.owner.equals(programId) && !acct.executable);
    assert.equal(acct.lamports,snapshot.value.lamports);
    assert.deepEqual(acct.data,expected ? on : off);
    assert.equal(codec.decode("state",acct.data).paused,expected);
    return sha(acct.data);
  }
  const events=[],transactions=[],listenerIds=[];
  try {
    await wait(async()=>{
      if (validator.exitCode!==null) throw Error(fs.readFileSync(path.join(dir,"validator.log"),"utf8").slice(-1800));
      try { return await rpc.getSlot()>=3; } catch {return false;}
    },"validator");
    const before=await image(programId,reference);
    const freeze=cli("program","set-upgrade-authority",caller.toBase58(),"--final");
    const immutableCaller=await image(caller,callerBinary,true);
    await checkState(false);
    // Anchor 0.28 returns a listener ID before logsSubscribe is acknowledged.
    // The pinned web3.js 1.99 connection shares identical log subscriptions.
    // Watch the handshake before registering Anchor, then drop only the probe.
    const probe=rpc.onLogs(programId,()=>{});
    let subscribed=false;
    const unwatch=rpc._onSubscriptionStateChange(probe,status=>{
      subscribed=status==="subscribed";
    });
    try {
      for (const name of ["EmergencyPauseEvent","ResumeEvent"]) {
        listenerIds.push(await program.addEventListener(name,(event,slot,signature)=>{
          events.push({name,slot,signature,state:event.state.toBase58()});
        }));
      }
      await wait(()=>subscribed,"Marinade log subscription");
    } finally {
      unwatch();
      await rpc.removeOnLogsListener(probe);
    }
    let current=false;
    async function action(label, method, expectedError=null, authority=payer) {
      const inner=await program.methods[method]().accounts({state,pauseAuthority:authority.publicKey}).instruction();
      const outer=new w.TransactionInstruction({programId:caller,data:inner.data,
        keys:[...inner.keys,{pubkey:programId,isSigner:false,isWritable:false}]});
      const tx=new w.Transaction().add(outer);
      const block=await rpc.getLatestBlockhash();
      tx.recentBlockhash=block.blockhash;
      tx.feePayer=payer.publicKey;
      tx.sign(...(authority===payer?[payer]:[payer,authority]));
      const sig=await rpc.sendRawTransaction(tx.serialize(),{skipPreflight:true});
      const confirmation=await rpc.confirmTransaction({...block,signature:sig},"confirmed");
      const error=expectedError===null?null:{InstructionError:[0,{Custom:expectedError}]};
      assert.deepEqual(confirmation.value.err,error);
      const info=await wait(()=>rpc.getTransaction(sig,{commitment:"confirmed",maxSupportedTransactionVersion:0}),label);
      assert.deepEqual(info.meta.err,error);
      assert(info.meta.logMessages.includes("Program "+programId.toBase58()+" invoke [2]"));
      const dataLogs=info.meta.logMessages.filter(line=>line.startsWith("Program data: "));
      let eventWire=null;
      if (expectedError===null) {
        const name=method==="pause"?"EmergencyPauseEvent":"ResumeEvent";
        const expected=Buffer.concat([createHash("sha256").update("event:"+name).digest().subarray(0,8),state.toBuffer()]);
        assert.deepEqual(dataLogs,["Program data: "+expected.toString("base64")]);
        await wait(()=>events.some(e=>e.signature===sig && e.slot===info.slot && e.name===name && e.state===state.toBase58()),name);
        eventWire=expected.toString("hex");
        current=method==="pause";
      } else {
        assert.deepEqual(dataLogs,[]);
      }
      transactions.push({label,method,signature:sig,slot:info.slot,cu:info.meta.computeUnitsConsumed,
        wire:inner.data.toString("hex"),eventWire,error:expectedError,stateSha256:await checkState(current)});
    }
    async function sequence(mode) {
      await action(mode+" pause","pause");
      await action(mode+" repeated pause","pause",6075);
      await action(mode+" other authority","resume",6078,other);
      await action(mode+" resume","resume");
      await action(mode+" repeated resume","resume",6076);
    }
    await sequence("original");
    const upgrade=cli("program","deploy",replacement,"--program-id",programId.toBase58(),"--buffer",bufferKey,"--use-rpc");
    const after=await image(programId,replacement);
    const confirmed=await rpc.getTransaction(upgrade.signature,{commitment:"confirmed",maxSupportedTransactionVersion:0});
    assert(confirmed?.meta && !confirmed.meta.err && confirmed.slot===after.slot);
    await wait(async()=>await rpc.getSlot()>after.slot,"upgraded program active");
    await checkState(false);
    await sequence("Hopper");
    assert.deepEqual(events.map(e=>e.name),["EmergencyPauseEvent","ResumeEvent","EmergencyPauseEvent","ResumeEvent"]);
    for (let i=0;i<5;i++) for (const key of ["method","wire","eventWire","error","stateSha256"]) {
      assert.deepEqual(transactions[i][key],transactions[i+5][key]);
    }
    assert.deepEqual(await image(caller,callerBinary,true),immutableCaller);
    for (const listener of listenerIds) await program.removeEventListener(listener);
    fs.writeFileSync(output,JSON.stringify({cluster:"loopback",validatorVersion:version,
      subscriptionReadyBeforeFirstCall:subscribed,
      sdk:require("@marinade.finance/marinade-ts-sdk/package.json").version,
      anchor:require("@coral-xyz/anchor/package.json").version,program:programId.toBase58(),state:state.toBase58(),
      originalSlot:snapshot.context.slot,snapshotSha256:sha(original),originalLamports:snapshot.value.lamports,
      stateBytes:original.length,localPauseAuthority:payer.publicKey.toBase58(),initialStateSha256:sha(off),
      caller:caller.toBase58(),freeze,immutableCaller,before,after,upgrade:upgrade.signature,transactions,events},null,2)+"\n",{flag:"wx"});
  } finally {
    validator.kill("SIGTERM");
    await Promise.race([stopped,sleep(4000)]);
    if(validator.exitCode===null && validator.signalCode===null) validator.kill("SIGKILL");
    await stopped;
    fs.closeSync(log);
    fs.rmSync(dir,{recursive:true,force:true});
  }
}
main().then(()=>process.exit(0),err=>{console.error(err);process.exit(1)});
