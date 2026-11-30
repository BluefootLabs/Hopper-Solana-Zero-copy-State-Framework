// Inspect top-level Pyth submissions in a fixed, recent signature sample.
const assert=require("node:assert/strict");
const fs=require("node:fs");
const path=require("node:path");
const {createRequire}=require("node:module");
const {createHash}=require("node:crypto");
const {setTimeout:delay}=require("node:timers/promises");
const [web3Project,kitProject,mode,snapshot]=process.argv.slice(2);
const deps=createRequire(path.resolve(web3Project,"package.json"));
const kit=createRequire(path.resolve(kitProject,"package.json"))("@solana/kit");
const reader=require("./signed-solana-message.cjs")(deps,kit);
const receiver="rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ";
const pushOracle="pythWSnswVUd12oZpeFP8e9CVaEqJg25g1Vtc2biRsT";
const coreBridge="HDwcJBJXjL9FpJ7UBsYBtaDjsBUhuLCUYoz3zr8SWWaQ";
const {PublicKey}=deps("@solana/web3.js");
const base58=createRequire(deps.resolve("@solana/web3.js"))("bs58");
const file=path.resolve(__dirname,"../audit/account-streams-2026-11-29/pyth-mainnet.json");
const read=p=>JSON.parse(fs.readFileSync(p,"utf8"));
const hash=data=>createHash("sha256").update(data).digest();
const pushTag=hash("global:update_price_feed").subarray(0,8);
const verifyTag=hash("global:verify_encoded_vaa_v1").subarray(0,8);
const closeTag=hash("global:close_encoded_vaa").subarray(0,8);
const names=["post_update","post_update_atomic"];
const tags=names.map(name=>hash("global:"+name).subarray(0,8));

function inspect(row) {
  const tx=reader.decode(row);
  assert.equal(reader.signature(tx),row.signature);
  reader.verifySignatures(tx);
  assert(tx.keys.includes(receiver));
  const posts=[];
  for(const [index,ix] of tx.instructions.entries()) {
    const push=tx.keys[ix.program]===pushOracle && ix.data.subarray(0,8).equals(pushTag);
    if(!push && tx.keys[ix.program]!==receiver) continue;
    const kind=push?2:tags.findIndex(tag=>ix.data.subarray(0,8).equals(tag));
    if(kind===-1) continue;
    const accounts=Array.from(ix.accounts,i=>tx.keys[i]);
    assert.equal(accounts.length,7);
    assert(tx.signers.includes(accounts[0]));
    if(!push) assert(tx.signers.includes(accounts[6]));
    else assert.equal(accounts[1],receiver);
    assert.equal(accounts[push?6:5],"11111111111111111111111111111111");
    let offset=8, evidence=accounts[push?2:1];
    if(kind===1) {
      const length=ix.data.readUInt32LE(offset); offset+=4;
      assert(length>0 && offset+length<ix.data.length);
      evidence=hash(ix.data.subarray(offset,offset+length)).toString("hex");
      offset+=length;
    }
    // MerklePriceUpdate uses u32-length vectors of message bytes and 20-byte sibling hashes.
    const messageLength=ix.data.readUInt32LE(offset); offset+=4;
    assert(messageLength>=33 && offset+messageLength+5<=ix.data.length);
    const feed=ix.data.subarray(offset+1,offset+33).toString("hex");
    offset+=messageLength;
    const proofLength=ix.data.readUInt32LE(offset);
    const end=offset+4+20*proofLength+1;
    assert.equal(end+(push?34:0),ix.data.length);
    let invoked=false;
    if(push) {
      const shard=ix.data.subarray(end,end+2), feedId=ix.data.subarray(end+2);
      assert.equal(feedId.toString("hex"),feed);
      const [output]=PublicKey.findProgramAddressSync([shard,feedId],new PublicKey(pushOracle));
      assert.equal(output.toBase58(),accounts[5]);
      // Inner instructions come from finalized execution metadata. The outer instruction is signed.
      const inner=row.innerInstructions.find(group=>group.index===index)?.instructions??[];
      for(const call of inner.filter(c=>tx.keys[c.programIdIndex]===receiver)) {
        assert(Buffer.from((base58.default??base58).decode(call.data)).subarray(0,8).equals(tags[0]));
        assert.deepEqual(call.accounts.map(n=>tx.keys[n]),[accounts[0],accounts[2],accounts[3],accounts[4],accounts[5],accounts[6],accounts[5]]);
        invoked=true;
      }
    }
    const verificationIndex=ix.accounts[push?2:1];
    const earlierProgram=tx.instructions.slice(0,index).some(instruction=>
      tx.keys[instruction.program]!==pushOracle && tx.keys[instruction.program]!==receiver &&
      Array.from(instruction.accounts).includes(verificationIndex));
    const bridgeCall=(instruction,tag)=>tx.keys[instruction.program]===coreBridge && instruction.data.equals(tag) &&
      instruction.accounts[1]===verificationIndex && tx.signers.includes(tx.keys[instruction.accounts[0]]);
    const verifyBefore=tx.instructions.slice(0,index).some(instruction=>bridgeCall(instruction,verifyTag));
    const closeAfter=tx.instructions.slice(index+1).some(instruction=>bridgeCall(instruction,closeTag));
    const balance=row.verificationBalances.find(b=>b.index===verificationIndex);
    if(push) assert(balance && Number.isSafeInteger(balance.pre) && Number.isSafeInteger(balance.post));
    posts.push({index,kind:push?"update_price_feed":names[kind],evidence,feed,output:accounts[push?5:4],payer:accounts[0],
      verificationWritable:tx.writable(verificationIndex),earlierProgram,verifyBefore,closeAfter,
      ephemeral:balance?.pre===0 && balance?.post===0,
      authority:push?null:accounts[6],verificationAccount:accounts[push?2:1],config:accounts[push?3:2],treasury:accounts[push?4:3],invoked});
  }
  return posts;
}
async function load(sample) {
  const rows=[];
  for(const {signature,slot} of sample.filter(r=>r.err===null).slice(0,16)) {
    const body=JSON.stringify({jsonrpc:"2.0",id:1,method:"getTransaction",params:[signature,
      {commitment:"finalized",encoding:"base64",maxSupportedTransactionVersion:1}]});
    for(let attempt=0;;attempt++) {
      const r=await fetch(process.env.SOLANA_MAINNET_RPC??"https://api.mainnet-beta.solana.com",
        {method:"POST",headers:{"Content-Type":"application/json"},body});
      if(r.status===429 && attempt<5) {
        await r.body?.cancel(); await delay(1000*Math.max(Number(r.headers.get("retry-after"))||0,5*(attempt+1))); continue;
      }
      assert(r.ok,"RPC HTTP "+r.status);
      const reply=await r.json(), tx=reply.result;
      assert(tx,JSON.stringify(reply.error));
      assert.equal(tx.slot,slot); assert.equal(tx.meta.err,null);
      const row={signature,slot,version:tx.version??"legacy",wireBase64:tx.transaction[0],
        loadedAddresses:tx.meta.loadedAddresses??null,innerInstructions:tx.meta.innerInstructions??[]};
      const signed=reader.decode(row);
      const indices=new Set(signed.instructions.filter(ix=>signed.keys[ix.program]===pushOracle && ix.data.subarray(0,8).equals(pushTag))
        .map(ix=>ix.accounts[2]));
      row.verificationBalances=[...indices].map(index=>({index,pre:tx.meta.preBalances[index],post:tx.meta.postBalances[index]}));
      rows.push(row);
      break;
    }
    await delay(1500);
  }
  return rows;
}
(async()=>{
  if(mode && !["--capture","--refetch"].includes(mode)) throw Error("Unknown mode");
  const sample=mode==="--capture"?read(snapshot).map(({signature,slot,err})=>({signature,slot,err})):read(file).sample;
  assert.equal(sample.length,64);
  assert.equal(new Set(sample.map(s=>s.signature)).size,64);
  const rows=mode?await load(sample):read(file).rows;
  assert.deepEqual(rows.map(r=>[r.signature,r.slot]),sample.filter(s=>s.err===null).slice(0,16).map(s=>[s.signature,s.slot]));
  const result=rows.map(inspect);
  if(mode==="--capture") fs.writeFileSync(file,JSON.stringify({receiver,pushOracle,sample,rows},null,2)+"\n");
  if(mode==="--refetch") assert.deepEqual(rows,read(file).rows);
  const posts=result.flat();
  const repeated=result.map(packet=>{
    const groups=new Map();
    for(const p of packet) {
      const key=JSON.stringify([p.kind,p.verificationAccount,p.evidence,p.config,p.treasury,p.payer,p.authority]);
      if(!groups.has(key)) groups.set(key,{feeds:new Set(),outputs:new Set(),writable:p.verificationWritable,earlierProgram:false,bracketed:true,ephemeral:true});
      const group=groups.get(key);
      group.feeds.add(p.feed);
      group.outputs.add(p.output);
      group.earlierProgram ||= p.earlierProgram;
      group.bracketed &&= p.verifyBefore && p.closeAfter;
      group.ephemeral &&= p.ephemeral;
    }
    return [...groups.values()].filter(group=>group.outputs.size>1 && group.feeds.size>1);
  }).filter(groups=>groups.length);
  console.log({transactions:rows.length,withTopLevelPosts:result.filter(p=>p.length).length,
    postUpdate:posts.filter(p=>p.kind===names[0]).length,postUpdateAtomic:posts.filter(p=>p.kind===names[1]).length,
    pushRows:posts.filter(p=>p.kind==="update_price_feed").length,receiverCpis:posts.filter(p=>p.invoked).length,
    distinctPushVaas:new Set(posts.filter(p=>p.kind==="update_price_feed").map(p=>p.evidence)).size,
    repeatedContextDistinctOutputs:repeated.length,
    repeatedWithWritableVerificationAccount:repeated.filter(groups=>groups.some(g=>g.writable)).length,
    repeatedWithEarlierOtherProgramReference:repeated.filter(groups=>groups.some(g=>g.earlierProgram)).length,
    repeatedBetweenVerifyAndClose:repeated.filter(groups=>groups.some(g=>g.bracketed)).length,
    repeatedBetweenVerifyAndCloseWithZeroEndpointBalances:repeated.filter(groups=>groups.some(g=>g.bracketed&&g.ephemeral)).length});
})().catch(e=>{console.error(e);process.exitCode=1;});
