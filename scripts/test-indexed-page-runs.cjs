// Called by test-record-producers.cjs after both scalar quote controls have landed.
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const {draftV1,signedV1,landV1Wire} = require("./record-v1.cjs");

module.exports = async function pageRuns({consumer,executor,buyer,shop,systemProgram,rpc,kitDeps,send,
  receipts,quote,publish,state,ids,totals,readOrderPages}) {
  const payer = buyer.publicKey, kit = kitDeps("@solana/kit");
  const pack = ixs=>consumer.packAddressArguments(executor,payer,ixs);
  const hash = buf=>createHash("sha256").update(buf).digest("hex");
  function row(slot,quantity,limit) {
    const bytes = Buffer.alloc(13);
    bytes[0]=slot;
    bytes.writeUInt32LE(quantity,1);
    bytes.writeBigUInt64LE(limit,5);
    return bytes;
  }
  function runs(orderIds,quantity,limit=()=>2000n) {
    const plan = consumer.planIndexedRuns("Orders",executor,payer,orderIds,64);
    return plan.map(p=>{
      const rows = p.slots.map((slot,j)=>{
        const i = p.start+j;
        assert.equal(consumer.indexedRecordId("Orders",p.number,slot),orderIds[i]);
        return row(slot,quantity(i),limit(i));
      });
      return consumer.createQuotePageInstruction({shop:shop.publicKey,item:3n,zone:3n,number:p.number,rows},
        {buyer:payer,orders:p.page},executor);
    });
  }
  const signers=[buyer,shop];
  async function land(label,ixs,error=null) {
    const block=await rpc.getLatestBlockhash(), signed=signedV1(kitDeps,block,signers,ixs,400_000);
    const r=await landV1Wire(rpc,block,signed,label,error);
    receipts.push(r);
    return r;
  }
  const indexPlan = (ids,max)=>consumer.planIndexedRuns("Orders",executor,payer,ids,max);
  assert.deepEqual(indexPlan([],1),[]);
  assert.deepEqual(indexPlan([ids[0],ids[1],ids[0],ids[16],ids[0]],2).map(r=>[r.start,r.slots]),
    [[0,[0,1]],[2,[0]],[3,[0]],[4,[0]]]);
  assert.throws(()=>consumer.indexedRecordId("Orders",1n<<60n,0),RangeError);
  assert.throws(()=>consumer.indexedRecordId("Orders",0n,16),RangeError);
  const prices = price=>publish(0,price);
  const repeat=runs([ids[0],ids[1],ids[0]],i=>i+1);
  await land("revisit the first slot after the second",pack([prices(11),...repeat]));
  const repeated=totals.map(buf=>Buffer.from(buf));
  repeated[0].writeBigUInt64LE(35n,16);
  await readOrderPages(repeated);
  await land("page runs reset 47 totals",pack([prices(10),...runs(ids,()=>0)]));
  const condensed=pack([prices(11),...runs(ids,i=>i+1,()=>1000n)]);
  const result=await land("three page runs quote 47 orders",condensed);
  const hashes=await readOrderPages(totals);
  const sameInputs=pack([prices(11),...ids.map((id,i)=>quote(buyer,3n,1000n,shop.publicKey,id,i+1))]);
  const block=await rpc.getLatestBlockhash();
  const toKit=ixs=>draftV1(kitDeps,block,payer.toBase58(),ixs,400_000);
  const messages=[sameInputs,condensed].map(ixs=>kit.compileTransactionMessage(toKit(ixs)));
  function grants(m) {
    const {numSignerAccounts:s,numReadonlySignerAccounts:rs,numReadonlyNonSignerAccounts:rn}=m.header;
    return m.staticAccounts.map((key,i)=>[key,i<s,i<s ? i<s-rs : i<m.staticAccounts.length-rn]).sort();
  }
  assert.deepEqual(grants(messages[0]),grants(messages[1]));
  const v0Draft={...toKit(condensed),version:0};
  delete v0Draft.config;
  const v0Bytes=kit.getTransactionMessageSize(v0Draft);
  if (v0Bytes<=1232) await send("three page runs quote 47 orders v0",signers,condensed);
  const interleaved=[];
  for(let slot=0;slot<16;slot++) for(let start=0;start<ids.length;start+=16) {
    if(start+slot<ids.length) interleaved.push(start+slot);
  }
  const spacedIds=interleaved.map(i=>ids[i]);
  const spacedPages=runs(spacedIds,i=>interleaved[i]+1,()=>1000n);
  assert.equal(spacedPages.length,ids.length);
  await land("interleaved 47 orders with scalar quotes",pack([prices(11),
    ...interleaved.map(i=>quote(buyer,3n,1000n,shop.publicKey,ids[i],i+1))]));
  assert.deepEqual(await readOrderPages(totals),hashes);
  await land("interleaved 47 orders with singleton page runs",pack([prices(11),...spacedPages]));
  assert.deepEqual(await readOrderPages(totals),hashes);
  const rolled=pack([prices(12),...runs(ids,i=>i+1,i=>i===ids.length-1 ? 1n : 1000n)]);
  await land("last row of third page refuses",rolled,{InstructionError:[3,"InvalidArgument"]});
  assert.deepEqual(await readOrderPages(totals),hashes);

  const build = (number,page,rows) => consumer.createQuotePageInstruction(
    {shop:shop.publicKey,item:3n,zone:3n,number,rows},{buyer:payer,orders:page},executor);
  const [first,second] = indexPlan(ids,64);
  const unsigned=build(first.number,first.page,[row(0,1,100n)]);
  unsigned.keys[0]={...unsigned.keys[0],isSigner:false};
  await send("page run requires buyer signature",[shop],[unsigned],{InstructionError:[0,"MissingRequiredSignature"]});
  const readOnly=build(first.number,first.page,[row(0,1,100n)]);
  readOnly.keys[1]={...readOnly.keys[1],isWritable:false};
  await send("page run requires writable orders",[buyer],[readOnly],{InstructionError:[0,"Immutable"]});
  for(const [label,ix,reason] of [
    ["page run refuses another canonical page",build(first.number,second.page,[row(0,1,100n)]),"InvalidSeeds"],
    ["page run refuses late invalid slot",build(first.number,first.page,[row(0,2,100n),row(16,1,100n)]),"InvalidInstructionData"],
    ["page run refuses an empty input",build(first.number,first.page,[]),"InvalidInstructionData"],
    ["page run refuses page outside u64 IDs",build(1n<<60n,first.page,[row(0,1,100n)]),"InvalidInstructionData"],
  ]) await send(label,[buyer],[ix],{InstructionError:[0,reason]});
  assert.deepEqual(await readOrderPages(totals),hashes);

  // New pages isolate the 96-order result from the preceding controls.
  const larger=Array.from({length:96},(_,i)=>{
    const slot=15-(i%16), number=30+Math.floor(i/16);
    return BigInt((number^(slot&3))*16+slot);
  });
  const pages=indexPlan(larger,64);
  assert.equal(pages.length,6);
  for(const p of pages) assert.equal(await rpc.getAccountInfo(p.page),null);
  await send("open six order pages",[buyer],pages.map(p=>consumer.createOpenOrdersInstruction(
    {id:larger[p.start]},{buyer:payer,page:p.page,systemProgram},executor)));
  const largeIxs=pack([prices(11),...runs(larger,i=>i+1)]);
  await land("six page runs quote 96 orders",largeIxs);
  await land("last of 96 rows refuses",pack([prices(12),...runs(larger,i=>i+1,i=>i===95 ? 1n : 2000n)]),
    {InstructionError:[6,"InvalidArgument"]});
  const last=receipts.at(-1);
  // Wait for this exact failure's bank to root before checking all earlier writes.
  for(let i=0;i<120 && (await rpc.getSlot("finalized"))<last.slot;i++)
    await new Promise(r=>setTimeout(r,500));
  const snapshot=await rpc.getMultipleAccountsInfoAndContext(pages.map(p=>p.page),
    {commitment:"finalized",minContextSlot:last.slot});
  const evidence=pages.map((p,j)=>{
    const expected=state("Orders",0,0);
    for(let k=0;k<16;k++) expected.writeBigUInt64LE(BigInt(11*(p.start+k+1)+2),16+8*(15-k));
    assert(snapshot.value[j].owner.equals(executor));
    assert.deepEqual(snapshot.value[j].data,expected);
    return {number:String(p.number),key:p.page.toBase58(),dataHex:expected.toString("hex")};
  });
  const scalar96=pack([prices(11),...larger.map((id,i)=>quote(buyer,3n,2000n,shop.publicKey,id,i+1))]);
  let instructionLimit;
  assert.throws(()=>kit.compileTransactionMessage(toKit(scalar96)),error=>{
    instructionLimit=error.context?.maxAllowed;
    return instructionLimit===64 && error.context.actualCount===scalar96.length;
  });
  return {ids:larger.map(String),pages:evidence,finalizedSlot:snapshot.context.slot,
    v0Bytes,threeRunBytes:Buffer.from(result.wireBase64,"base64").length,
    threeRunHashes:totals.map(hash),scalar96Instructions:scalar96.length,instructionLimit};
};
