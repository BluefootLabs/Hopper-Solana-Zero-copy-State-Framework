// Rebuild the logical order stream directly from the signed, page-relative ABI.
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");

module.exports = function replay({run,sdk,manifest,phoenix,PublicKey,TransactionInstruction,signed,signedV1,kit,fromLegacyTransactionInstruction}) {
  const data=run.packedBatch.pageRuns, base=run.packedBatch.v1;
  const program=new PublicKey(run.programs[2].key), shop=new PublicKey(run.namespaceTraffic.shop);
  const layout=manifest.layouts.find(l=>l.name==="Orders");
  assert.equal(layout.fields[0].offset,16);
  const receipt=label=>{
    const r=run.receipts.find(r=>r.label===label);
    assert(r,label);
    return r;
  };
  for (const r of run.receipts) {
    assert(r.slot<=run.finalizedSlot);
    if (r.version===1) signedV1(r);
    else signed(run,r.label,r.error);
  }
  function decoded(label) {
    const r=receipt(label), {message:m}=signedV1(r);
    const keys=m.staticAccounts, h=m.header;
    assert.equal(h.numSignerAccounts,2);
    assert.deepEqual(new Set(keys.slice(0,2)),new Set([keys[0],shop.toBase58()]));
    const payer=new PublicKey(keys[0]);
    const rows=[], pages=[];
    for (const [i,header] of m.instructionHeaders.entries()) {
      const payload=m.instructionPayloads[i], bytes=Buffer.from(payload.instructionData);
      const metas=Array.from(payload.instructionAccountIndices,index=>keys[index]);
      if (i===0) {
        assert.equal(keys[header.programAccountIndex],run.programs[0].key);
        assert.equal(bytes[0],3);
        assert.equal(bytes.readBigUInt64LE(1),3n);
        continue;
      }
      assert.equal(keys[header.programAccountIndex],program.toBase58());
      assert.deepEqual(bytes.subarray(0,2),Buffer.from([8,0]));
      assert.equal(metas.length,5);
      assert.deepEqual([metas[0],metas[2],metas[3],metas[4]],
        [payer.toBase58(),run.accounts[0].key,run.accounts[1].key,shop.toBase58()]);
      assert.equal(bytes.readBigUInt64LE(2),3n);
      assert.equal(bytes.readBigUInt64LE(10),3n);
      const number=bytes.readBigUInt64LE(18), count=bytes.readUInt16LE(26);
      assert(count>0 && count<=64);
      assert.equal(bytes.length,28+count*13);
      const pageBytes=Buffer.alloc(8);
      pageBytes.writeBigUInt64LE(number);
      const [page]=PublicKey.findProgramAddressSync([Buffer.from("hopper-index-v1"),Buffer.from(layout.layoutId,"hex"),
        payer.toBuffer(),pageBytes],program);
      assert.equal(metas[1],page.toBase58());
      pages.push(metas[1]);
      const signedSlots=[];
      for(let j=0;j<count;j++) {
        const offset=28+j*13,slot=bytes[offset]; assert(slot<16);
        const id=((number^BigInt(slot&3))<<4n)|BigInt(slot);
        assert.equal(sdk.indexedRecordId("Orders",number,slot),id);
        signedSlots.push(slot);
        rows.push({id,quantity:bytes.readUInt32LE(offset+1),limit:bytes.readBigUInt64LE(offset+5),slot});
      }
      const decode=(suppliedPage,slots)=>sdk.decodeIndexedRun("Orders",program,payer,suppliedPage,number,slots,slot=>slot);
      assert.deepEqual(decode(new PublicKey(metas[1]),signedSlots),rows.slice(-count).map(row=>row.id));
      assert.throws(()=>decode(shop,signedSlots),/does not match the indexed page/);
      assert.throws(()=>decode(page,[]),RangeError);
      assert.throws(()=>decode(page,[...signedSlots,16]),RangeError);
    }
    return {rows,pages,message:m,payer};
  }
  function grants(m) {
    const h=m.header;
    return m.staticAccounts.map((key,i)=>[key,i<h.numSignerAccounts,i<h.numSignerAccounts ?
      i<h.numSignerAccounts-h.numReadonlySignerAccounts : i<m.staticAccounts.length-h.numReadonlyNonSignerAccounts]).sort();
  }
  const three=decoded("three page runs quote 47 orders"), six=decoded("six page runs quote 96 orders");
  assert.deepEqual(grants(three.message),grants(signedV1(receipt("packed 47 orders v1")).message));
  assert.deepEqual(three.rows.map(r=>String(r.id)),base.ids);
  assert.deepEqual(six.rows.map(r=>String(r.id)),data.ids);
  const repeated=decoded("revisit the first slot after the second");
  assert.deepEqual(repeated.rows.map(r=>r.id),[three.rows[0].id,three.rows[1].id,three.rows[0].id]);
  assert.deepEqual(repeated.rows.map(r=>r.quantity),[1,2,3]);
  const spaced=decoded("interleaved 47 orders with singleton page runs");
  const scalarSpaced=signedV1(receipt("interleaved 47 orders with scalar quotes")).message;
  assert.deepEqual(grants(scalarSpaced),grants(spaced.message));
  assert.deepEqual(grants(scalarSpaced),grants(three.message));
  assert.equal(spaced.pages.length,47);
  assert(spaced.pages.every((page,i)=>i===0 || page!==spaced.pages[i-1]));
  assert.equal(scalarSpaced.instructionPayloads.length,48);
  const wantedOrder=[...three.rows].sort((a,b)=>a.slot-b.slot || a.quantity-b.quantity);
  assert.deepEqual(spaced.rows,wantedOrder);
  for(const [i,row] of wantedOrder.entries()) {
    const header=scalarSpaced.instructionHeaders[i+1],payload=scalarSpaced.instructionPayloads[i+1];
    const keys=scalarSpaced.staticAccounts;
    const metas=Array.from(payload.instructionAccountIndices,index=>keys[index]);
    const bytes=Buffer.from(payload.instructionData);
    assert.equal(keys[header.programAccountIndex],program.toBase58());
    assert.deepEqual(metas,[three.payer.toBase58(),run.accounts[0].key,run.accounts[1].key,spaced.pages[i],shop.toBase58()]);
    assert.deepEqual(bytes.subarray(0,2),Buffer.from([4,0]));
    assert.equal(bytes.readBigUInt64LE(18),row.id);
    assert.equal(bytes.readUInt32LE(26),row.quantity);
    assert.equal(bytes.readBigUInt64LE(30),row.limit);
  }
  let modeledRuns=0, priceCount=0;
  for(const block of phoenix.blocks) for(const tx of block.rows) for(const packet of tx.packets) {
    for(const side of [packet.bids,packet.asks]) {
      const prices=side.map(o=>BigInt(o.price));
      const plan=sdk.planIndexedRuns("Orders",program,new PublicKey(packet.market),prices,64);
      const recovered=plan.flatMap(p=>p.slots.map(slot=>sdk.indexedRecordId("Orders",p.number,slot)));
      assert.deepEqual(recovered,prices);
      modeledRuns+=plan.length;
      priceCount+=prices.length;
    }
  }
  assert.equal(modeledRuns,43);
  assert.equal(priceCount,43);
  assert.equal(new Set(data.ids).size,96);
  assert.equal(six.message.instructionHeaders.length,7);
  for(const [group,expectedPages] of [[three,base.pages],[six,data.pages]]) {
    assert.deepEqual(group.pages,expectedPages.map(p=>p.key));
    const wanted=expectedPages.map(()=>{
      const buf=Buffer.alloc(layout.totalSize);
      Buffer.from(run.accounts[2].dataHex,"hex").copy(buf,0,0,16);
      return buf;
    });
    group.rows.forEach(({quantity,limit,slot},i)=>{
      assert.equal(quantity,i+1);
      assert.equal(limit,group===three?1000n:2000n);
      wanted[Math.floor(i/16)].writeBigUInt64LE(BigInt(11*quantity+2),16+slot*8);
    });
    wanted.forEach((buf,i)=>assert.equal(buf.toString("hex"),expectedPages[i].dataHex));
    if(group===three) assert.deepEqual(wanted.map(buf=>createHash("sha256").update(buf).digest("hex")),data.threeRunHashes);
  }
  for(const [label,index] of [["last row of third page refuses",3],["last of 96 rows refuses",6]]) {
    assert.deepEqual(receipt(label).error,{InstructionError:[index,"InvalidArgument"]});
    const fail=decoded(label);
    assert.equal(fail.rows.at(-1).limit,1n);
    assert(fail.rows.slice(0,-1).every(r=>r.limit>=BigInt(12*r.quantity+2)));
    assert.equal(data.finalizedSlot>=receipt(label).slot,true);
  }
  const publish=three.message.instructionPayloads[0],accountIndices=publish.instructionAccountIndices;
  const keys=three.message.staticAccounts;
  const pub=new TransactionInstruction({programId:new PublicKey(run.programs[0].key),data:Buffer.from(publish.instructionData),
    keys:[{pubkey:new PublicKey(keys[accountIndices[0]]),isSigner:true,isWritable:false},
      {pubkey:new PublicKey(keys[accountIndices[1]]),isSigner:false,isWritable:true}]});
  const scalar=sdk.packAddressArguments(program,six.payer,[pub,...six.rows.map(({id,quantity,limit})=>
    sdk.createQuoteInstruction({shop,item:3n,zone:3n,orderId:id,quantity,limit},{buyer:six.payer},program))]);
  const scalarMessage={version:1,feePayer:{address:six.payer.toBase58()},
    lifetimeConstraint:{blockhash:six.message.lifetimeToken,lastValidBlockHeight:0n},
    config:{computeUnitLimit:400_000,loadedAccountsDataSizeLimit:1_000_000},
    instructions:scalar.map(ix=>fromLegacyTransactionInstruction(ix))};
  assert.equal(scalar.length,data.scalar96Instructions);
  assert.throws(()=>kit.compileTransactionMessage(scalarMessage),error=>
    error.context?.actualCount===97 && error.context.maxAllowed===64 && data.instructionLimit===64);
  const allGrants=new Map([[six.payer.toBase58(),[true,true]]]);
  for(const ix of scalar) {
    if(!allGrants.has(ix.programId.toBase58())) allGrants.set(ix.programId.toBase58(),[false,false]);
    for(const {pubkey,isSigner,isWritable} of ix.keys) {
      const key=pubkey.toBase58(), [s,w]=allGrants.get(key)??[false,false];
      allGrants.set(key,[s||isSigner,w||isWritable]);
    }
  }
  assert.deepEqual([...allGrants].map(([key,flags])=>[key,...flags]).sort(),grants(six.message));
  if(data.v0Bytes<=1232) assert.equal(signed(run,"three page runs quote 47 orders v0").serialize().length,data.v0Bytes);
};
