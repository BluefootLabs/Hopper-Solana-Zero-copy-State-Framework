// node scripts/test-balance-checkpoint.cjs <compiled SDK index.js> <ELF and manifest directory>
const assert = require("node:assert/strict");
const {spawn} = require("node:child_process");
const {createHash} = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const {createRequire} = require("node:module");
const {setTimeout: delay} = require("node:timers/promises");
const [index, build] = process.argv.slice(2).map(p => path.resolve(p));
const deps = createRequire(index), sdk = require(index);
const {Connection, Keypair, PublicKey, SystemProgram, TransactionMessage, VersionedTransaction} = deps("@solana/web3.js");
const token = deps("@solana/spl-token");
const hash = data => createHash("sha256").update(data).digest("hex");
const fixture = label => Keypair.fromSeed(createHash("sha256").update("hopper local balance checkpoint "+label).digest());
const wallets = [fixture("alice"), fixture("bob")], mintSigner = fixture("mint"), altSigner = fixture("other account");
const mint = mintSigner.publicKey, program = fixture("program").publicKey, other = altSigner.publicKey;
const accounts = wallets.map(w => token.getAssociatedTokenAddressSync(mint,w.publicKey));
const pages = wallets.map(w => sdk.resolveIndexedRecord("Checkpoints",program,w.publicKey,5n).page);
const capture = (i,minimum) => sdk.createCaptureInstruction({id:5n,minimum}, {wallet:wallets[i].publicKey,mint}, program);
for (const [i, w] of wallets.entries()) {
  const auto = capture(i,0n);
  assert.deepEqual(auto.keys.map(k=>[k.pubkey.toBase58(),k.isSigner,k.isWritable]),[
    [w.publicKey.toBase58(),true,false],[mint.toBase58(),false,false],[accounts[i].toBase58(),false,false],[pages[i].toBase58(),false,true]]);
  const roots = {wallet:w.publicKey, mint};
  const explicit = {...roots,holding:accounts[i]};
  const args = {id:5n,minimum:0n};
  assert.deepEqual(sdk.createCaptureInstruction(args,explicit,program,auto.keys.slice(3)),auto);
  assert.deepEqual(sdk.createCaptureInstruction(args,roots,program,auto.keys.slice(3)),auto);
  assert.equal(sdk.createCaptureInstruction(args,explicit,program).keys.length,3);
  assert.equal(sdk.createCaptureInstruction(args,roots,program,[]).keys.length,3);
}
async function run() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),"hopper-checkpoint-"));
  const port = Number(process.env.HOPPER_QUOTE_RPC_PORT ?? 19099);
  assert(Number.isInteger(port) && port >= 1024 && port <= 65474);
  const elf = path.join(build,"hopper_balance_checkpoint.so");
  const args = ["--log","--ledger",path.join(dir,"ledger"),"--bind-address","127.0.0.1","--rpc-port",String(port),
    "--faucet-port",String(port+11),"--gossip-port",String(port+12),"--dynamic-port-range",(port+13)+"-"+(port+61),
    "--bpf-program",program.toBase58(),elf];
  for (const {publicKey} of wallets) {
    const file = path.join(dir,publicKey.toBase58()+".json");
    fs.writeFileSync(file,JSON.stringify({pubkey:publicKey,account:{owner:SystemProgram.programId,lamports:100_000_000,
      data:["","base64"],rentEpoch:0,executable:false}}));
    args.push("--account",publicKey.toBase58(),file);
  }
  const logPath = path.join(dir,"validator.log"), log = fs.openSync(logPath,"w");
  const child = spawn(process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator",args,{cwd:dir,stdio:["ignore",log,log],windowsHide:true});
  const ended = new Promise(resolve=>{child.once("exit",resolve);child.once("error",resolve);});
  const rpc = new Connection("http://127.0.0.1:"+port,"confirmed");
  try {
    let ready = false;
    for (let i=0; i<90 && !ready && child.exitCode === null; i++) {
      try { ready = (await rpc.getSlot()) >= 8; } catch {}
      if (!ready) await delay(1000);
    }
    assert(ready,"validator failed to start: "+logPath);
    const programs = [];
    for (const key of [program,token.TOKEN_PROGRAM_ID,token.ASSOCIATED_TOKEN_PROGRAM_ID]) {
      const account = await rpc.getAccountInfo(key);
      assert(account?.executable);
      const bytes = account.owner.toBase58() === "BPFLoaderUpgradeab1e11111111111111111111111"
        ? (await rpc.getAccountInfo(new PublicKey(account.data.subarray(4,36)))).data.subarray(45) : account.data;
      if (key.equals(program)) assert.deepEqual(bytes,fs.readFileSync(elf));
      programs.push({address:key.toBase58(),elfSha256:hash(bytes)});
    }
    const receipts = [];
    async function send(label,signers,instructions,error = null) {
      const block = await rpc.getLatestBlockhash();
      const message = new TransactionMessage({payerKey:signers[0].publicKey,recentBlockhash:block.blockhash,instructions}).compileToV0Message();
      const tx = new VersionedTransaction(message);
      tx.sign(signers);
      const wire = tx.serialize(), sig = await rpc.sendRawTransaction(wire,{skipPreflight:true});
      await rpc.confirmTransaction({...block,signature:sig},"confirmed");
      const result = await rpc.getTransaction(sig,{commitment:"confirmed",maxSupportedTransactionVersion:0});
      assert(result,"missing receipt for "+label);
      assert.deepEqual(result.meta.err,error,label+" "+result.meta.logMessages.join(" "));
      assert.deepEqual(result.transaction.message.serialize(),message.serialize());
      receipts.push({label,signature:sig,slot:result.slot,cu:result.meta.computeUnitsConsumed,error,wireBase64:Buffer.from(wire).toString("base64")});
      return message;
    }
    const [alice,bob] = wallets;
    const create = async (newAccountPubkey,space) => SystemProgram.createAccount({fromPubkey:alice.publicKey,newAccountPubkey,
      space,lamports:await rpc.getMinimumBalanceForRentExemption(space),programId:token.TOKEN_PROGRAM_ID});
    await send("create classic mint",[alice,mintSigner],[await create(mint,token.MINT_SIZE),
      token.createInitializeMint2Instruction(mint,0,alice.publicKey,null)]);
    for (const [i,w] of wallets.entries()) {
      await send("open associated account and checkpoint "+i,[w],[
        token.createAssociatedTokenAccountInstruction(w.publicKey,accounts[i],w.publicKey,mint),
        sdk.createOpenInstruction({id:5n},{wallet:w.publicKey,page:pages[i],systemProgram:SystemProgram.programId},program)]);
    }
    await send("mint balances and open another valid token account",[alice,altSigner],[
      token.createMintToCheckedInstruction(mint,accounts[0],alice.publicKey,50n,0),
      token.createMintToCheckedInstruction(mint,accounts[1],alice.publicKey,10n,0),
      await create(other,token.ACCOUNT_SIZE),token.createInitializeAccount3Instruction(other,mint,bob.publicKey)]);
    const messages = [];
    for (const [i,w] of wallets.entries()) messages.push(await send("capture balance "+i,[w],[capture(i,1n)]));
    const shared = messages[0].staticAccountKeys.flatMap((key,i)=>{
      const j = messages[1].staticAccountKeys.findIndex(k=>key.equals(k));
      if (j<0) return [];
      assert(!messages[0].isAccountWritable(i) && !messages[1].isAccountWritable(j));
      return [key.toBase58()];
    });
    const transfer = amount => token.createTransferCheckedInstruction(accounts[0],mint,accounts[1],alice.publicKey,amount,0);
    await send("transfer 15 then capture 25",[bob,alice],[transfer(15n),capture(1,25n)]);
    const keys = [mint,...accounts,other,...pages];
    const before = await rpc.getMultipleAccountsInfo(keys);
    await send("threshold rolls back transfer of 4",[bob,alice],[transfer(4n),capture(1,30n)],{InstructionError:[1,"InsufficientFunds"]});
    const substituted = capture(1,0n);
    substituted.keys[2] = {...substituted.keys[2],pubkey:other};
    await send("valid token account outside canonical route",[bob],[substituted],{InstructionError:[0,"InvalidSeeds"]});
    const changeAuthority = token.createSetAuthorityInstruction(accounts[1],bob.publicKey,
      token.AuthorityType.AccountOwner,alice.publicKey);
    await send("canonical address with a changed token authority",[bob],[changeAuthority,capture(1,0n)],
      {InstructionError:[1,"InvalidAccountData"]});
    let statuses;
    for (let i=0;i<120;i++) {
      statuses = (await rpc.getSignatureStatuses(receipts.map(r=>r.signature),{searchTransactionHistory:true})).value;
      if (statuses.every(s=>s?.confirmationStatus==="finalized")) break;
      await delay(500);
    }
    assert(statuses.every(s=>s?.confirmationStatus==="finalized"));
    const latest = await rpc.getMultipleAccountsInfoAndContext(keys,{commitment:"finalized",minContextSlot:receipts.at(-1).slot});
    assert.deepEqual(latest.value,before);
    assert.equal(token.unpackMint(mint,latest.value[0]).supply,60n);
    for (const [i,key] of [...accounts,other].entries()) {
      const holding = token.unpackAccount(key,latest.value[i+1]);
      assert(holding.mint.equals(mint) && holding.owner.equals(wallets[Math.min(i,1)].publicKey));
      assert.equal(holding.amount,[35n,25n,0n][i]);
    }
    const manifestFile = fs.readFileSync(path.join(build,"manifest.json"));
    const layout = JSON.parse(manifestFile).layouts.find(l=>l.name==="Checkpoints");
    for (const [i,info] of latest.value.slice(4).entries()) {
      const expected = Buffer.alloc(layout.totalSize);
      expected[0]=layout.disc; expected[1]=layout.version;
      Buffer.from(layout.layoutId,"hex").copy(expected,4); expected.writeUInt32LE(1,12);
      expected.writeBigUInt64LE([50n,25n][i],layout.fields[0].offset+5*8);
      assert(info.owner.equals(program)); assert.deepEqual(info.data,expected);
    }
    const evidence = {cluster:"localnet",genesis:await rpc.getGenesisHash(),version:await rpc.getVersion(),finalizedSlot:latest.context.slot,
      programs,manifestSha256:hash(manifestFile),sharedReadOnlyKeys:shared,receipts,
      accounts:latest.value.map((s,i)=>({key:keys[i].toBase58(),owner:s.owner.toBase58(),dataHex:s.data.toString("hex")}))};
    fs.writeFileSync(path.join(build,"balance-checkpoint-localnet.json"),JSON.stringify(evidence,null,2)+"\n");
    console.table(receipts.map(({label,cu})=>({label,cu})));
  } finally {
    if (child.exitCode === null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}
run().catch(e=>{console.error(e);process.exitCode=1;});
