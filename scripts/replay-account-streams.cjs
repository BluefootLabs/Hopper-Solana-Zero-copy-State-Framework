const assert=require("node:assert/strict");

module.exports=function replayStreams({run,manifest,sdk,PublicKey,signed,signedV1}) {
  const program=new PublicKey(run.programs[2].key), shop=new PublicKey(run.namespaceTraffic.shop);
  const report=run.packedBatch.streams, base=run.packedBatch.v1, larger=run.packedBatch.pageRuns;
  const layout=manifest.layouts.find(l=>l.name==="Orders");
  const receipt=label=>{
    const r=run.receipts.find(r=>r.label===label);
    assert(r,label);
    assert(r.slot<=run.finalizedSlot);
    return r;
  };
  for(const r of run.receipts) {
    if(r.version===1) signedV1(r);
    else signed(run,r.label,r.error);
  }
  function grants(m) {
    const h=m.header;
    return m.staticAccounts.map((key,i)=>[key,i<h.numSignerAccounts,i<h.numSignerAccounts?
      i<h.numSignerAccounts-h.numReadonlySignerAccounts:i<m.staticAccounts.length-h.numReadonlyNonSignerAccounts]).sort();
  }
  for(const count of [47,96]) {
    const reference=count===47?base:larger, claim=receipt("stream quotes "+count+" interleaved orders");
    const {message:m}=signedV1(claim), payer=new PublicKey(m.staticAccounts[0]);
    const control=receipt(count===47?"interleaved 47 orders with scalar quotes":"six page runs quote 96 orders");
    assert.deepEqual(grants(m),grants(signedV1(control).message));
    assert.equal(m.instructionHeaders.length,2);
    assert.equal(m.staticAccounts[m.instructionHeaders[0].programAccountIndex],run.programs[0].key);
    assert.equal(m.staticAccounts[m.instructionHeaders[1].programAccountIndex],program.toBase58());
    const payload=m.instructionPayloads[1], data=Buffer.from(payload.instructionData);
    assert.equal(data[0],9);
    assert.deepEqual(data.subarray(1,33),shop.toBuffer());
    assert.equal(data.readBigUInt64LE(33),3n); assert.equal(data.readBigUInt64LE(41),3n);
    const accounts=Array.from(payload.instructionAccountIndices,i=>m.staticAccounts[i]);
    assert.deepEqual(accounts.slice(0,3),[payer.toBase58(),run.accounts[0].key,run.accounts[1].key]);
    assert.deepEqual(accounts.slice(3),reference.pages.map(p=>p.key));
    const size=data.readUInt16LE(49), lengthOffset=51+8*size;
    assert.equal(size,count===47?3:6);
    assert.equal(data.readUInt16LE(lengthOffset),count);
    assert.equal(data.length,lengthOffset+2+14*count);
    const pages=reference.pages.map(({key},i)=>({
      number:data.readBigUInt64LE(51+8*i),page:new PublicKey(key)
    }));
    for(const [i,page] of pages.entries()) {
      const [address]=PublicKey.findProgramAddressSync([Buffer.from("hopper-index-v1"),Buffer.from(layout.layoutId,"hex"),
        payer.toBuffer(),data.subarray(51+8*i,59+8*i)],program);
      assert(address.equals(page.page));
    }
    const ordered=[];
    for(let slot=0;slot<16;slot++) for(let i=slot;i<count;i+=16) ordered.push(i);
    const rows=ordered.map((index,i)=>{
      const offset=lengthOffset+2+14*i,pageIndex=data[offset],slot=data[offset+1];
      const id=((pages[pageIndex].number^BigInt(slot&3))<<4n)|BigInt(slot);
      assert.equal(id,BigInt(reference.ids[index]));
      const quantity=data.readUInt32LE(offset+2);
      assert.equal(quantity,index+1);
      assert.equal(data.readBigUInt64LE(offset+6),count===47?1000n:2000n);
      const total=Buffer.from(reference.pages[pageIndex].dataHex,"hex").readBigUInt64LE(16+8*slot);
      assert.equal(total,11n*BigInt(quantity)+2n);
      return {pageIndex,slot};
    });
    const ids=ordered.map(i=>BigInt(reference.ids[i]));
    assert.deepEqual(sdk.planIndexedRows("Orders",program,payer,ids,8),{pages,rows});
    assert.deepEqual(sdk.decodeIndexedRows("Orders",program,payer,pages,rows,8),ids);
    assert.throws(()=>sdk.decodeIndexedRows("Orders",program,payer,pages,rows.slice(1),8),RangeError);
    assert.throws(()=>sdk.decodeIndexedRows("Orders",program,shop,pages,rows,8));
    const reversed=pages.slice().reverse();
    assert.throws(()=>sdk.decodeIndexedRows("Orders",program,payer,pages.map((p,i)=>({...p,page:reversed[i].page})),rows,8));
    // Reordering complete, valid page bindings changes the signed logical operation.
    assert.notDeepEqual(sdk.decodeIndexedRows("Orders",program,payer,reversed,rows,8),ids);
    assert.throws(()=>sdk.planIndexedRows("Orders",program,payer,ids,size-1),RangeError);
    const failed=receipt("last interleaved stream row refuses "+count);
    assert.deepEqual(failed.error,{InstructionError:[1,"InvalidArgument"]});
    const failure=signedV1(failed).message;
    const expected=Buffer.from(data);
    expected.writeBigUInt64LE(1n,expected.length-8);
    assert.deepEqual(Buffer.from(failure.instructionPayloads[1].instructionData),expected);
    assert.equal(Buffer.from(failure.instructionPayloads[0].instructionData).readUInt32LE(9),12);
    assert(failed.slot<=report.finalizedSlot);
    if(count===47) {
      const v0=signed(run,"stream quotes 47 interleaved orders v0").message;
      assert.deepEqual(Buffer.from(v0.compiledInstructions[1].data),data);
      assert.deepEqual(v0.compiledInstructions[1].accountKeyIndexes.map(i=>v0.staticAccountKeys[i].toBase58()),accounts);
    }
  }
  const eight=signedV1(receipt("one stream quotes eight distinct pages")).message;
  const singles=signedV1(receipt("eight scalar quotes on eight distinct pages")).message;
  assert.deepEqual(grants(eight),grants(singles));
  assert.equal(eight.instructionHeaders.length,2);
  assert.equal(singles.instructionHeaders.length,9);
  const payload=eight.instructionPayloads[1],bytes=Buffer.from(payload.instructionData);
  const accounts=Array.from(payload.instructionAccountIndices,i=>eight.staticAccounts[i]);
  const roots=accounts.slice(0,3),destinations=accounts.slice(3);
  assert.equal(new Set(destinations).size,8);
  assert.equal(bytes[0],9);
  assert.equal(bytes.readUInt16LE(49),8); assert.equal(bytes.readUInt16LE(115),8);
  assert.equal(bytes.length,117+8*14);
  for(let i=0;i<8;i++) {
    const number=bytes.readBigUInt64LE(51+i*8),offset=117+i*14;
    assert.equal(bytes[offset],i);
    const slot=bytes[offset+1],id=((number^BigInt(slot&3))<<4n)|BigInt(slot);
    const q=singles.instructionPayloads[1+i],order=Buffer.from(q.instructionData);
    assert.deepEqual(Array.from(q.instructionAccountIndices,j=>singles.staticAccounts[j]),
      [...roots,destinations[i],shop.toBase58()]);
    assert.deepEqual(order.subarray(0,2),Buffer.from([4,0]));
    assert.equal(order.readBigUInt64LE(18),id);
    assert.deepEqual(order.subarray(26),bytes.subarray(offset+2,offset+14));
    assert.equal(sdk.resolveIndexedRecord("Orders",program,new PublicKey(roots[0]),id).page.toBase58(),destinations[i]);
  }
  for(const [label,reason] of [
    ["stream refuses a skipped first selector","InvalidInstructionData"],["stream refuses an unused page","InvalidArgument"],
    ["stream refuses missing page number","InvalidArgument"],["stream refuses a duplicate physical account","InvalidAccountData"],
    ["stream refuses swapped page identities","InvalidSeeds"],["stream refuses a readonly output","Immutable"],
    ["stream refuses invalid slot after page revisits","InvalidInstructionData"],["stream refuses swapped price publishers","InvalidSeeds"],
  ]) {
    const msg=signed(run,label,{InstructionError:[0,reason]}).message,ix=msg.compiledInstructions[0];
    const keys=ix.accountKeyIndexes.map(i=>msg.staticAccountKeys[i]),data=Buffer.from(ix.data);
    assert(msg.isAccountSigner(ix.accountKeyIndexes[0]));
    assert.equal(data[0],9);
    const size=data.readUInt16LE(49),rowStart=53+8*size;
    const picks=Array.from({length:data.readUInt16LE(rowStart-2)},(_,i)=>({
      pageIndex:data[rowStart+i*14],slot:data[rowStart+i*14+1]}));
    assert.equal(data.length,rowStart+picks.length*14);
    if(label==="stream refuses missing page number") { assert.equal(size,2); assert.equal(keys.length,6); continue; }
    const pages=keys.slice(3).map((page,i)=>({number:data.readBigUInt64LE(51+8*i),page}));
    const decode=()=>sdk.decodeIndexedRows("Orders",program,keys[0],pages,picks,8);
    if(reason==="Immutable") {
      assert.equal(decode().length,47);
      assert.equal(msg.isAccountWritable(ix.accountKeyIndexes[3]),false);
    } else if(label==="stream refuses swapped price publishers") {
      assert.equal(decode().length,47);
      assert.deepEqual(keys.slice(1,3).map(k=>k.toBase58()),[run.accounts[1].key,run.accounts[0].key]);
    } else {
      assert.throws(decode);
    }
  }
  const selections=[["nonadjacent token debits fit ten and twenty",[6n,20n,4n],null],
    ["nonadjacent token debits exceed ten",[6n,20n,5n],{InstructionError:[0,"InsufficientFunds"]}],
    ["transfer then check token debits",[8n,17n,5n],null],
    ["later token check rolls back transfer",[10n,14n,7n],{InstructionError:[1,"InsufficientFunds"]}]];
  const balances=report.balances.map(x=>x.key);
  for(const [label,amounts,error] of selections) {
    const tx=signed(run,label,error),m=tx.message,ix=m.compiledInstructions.at(-1);
    assert.equal(m.staticAccountKeys[ix.programIdIndex].toBase58(),program.toBase58());
    const [buyer,...holdings]=ix.accountKeyIndexes;
    assert(m.isAccountSigner(buyer));
    assert.deepEqual(holdings.map(i=>m.staticAccountKeys[i].toBase58()),balances.slice(0,2));
    const raw=Buffer.from(ix.data);
    assert.equal(raw[0],10); assert.deepEqual(raw.subarray(1,33),new PublicKey(report.mint).toBuffer());
    assert.equal(raw.readUInt16LE(33),3); assert.equal(raw.length,62);
    const selected=[0,1,2].map(i=>raw[35+i*9]);
    assert.deepEqual(selected,[0,1,0]);
    assert.deepEqual(selected.map((_,i)=>raw.readBigUInt64LE(36+i*9)),amounts);
    assert.deepEqual(sdk.planAccountTable(selected.map(i=>balances[i]),8),{entries:balances.slice(0,2),selectors:selected});
    if(m.compiledInstructions.length===1) assert(holdings.every(i=>!m.isAccountWritable(i)));
    else {
      const transfer=m.compiledInstructions[0];
      assert.equal(m.staticAccountKeys[transfer.programIdIndex].toBase58(),"TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
      assert.deepEqual(Array.from(transfer.data),[12,3,0,0,0,0,0,0,0,0]);
      assert.deepEqual(transfer.accountKeyIndexes.map(i=>m.staticAccountKeys[i].toBase58()),
        [balances[1],report.mint,balances[0],m.staticAccountKeys[buyer].toBase58()]);
    }
  }
  const buyer=signed(run,selections[0][0]).message.staticAccountKeys[0];
  report.balances.forEach((b,i)=>{
    const bytes=Buffer.from(b.dataHex,"hex");
    assert.equal(bytes.length,165);
    assert(bytes.subarray(0,32).equals(new PublicKey(report.mint).toBuffer()));
    assert(bytes.subarray(32,64).equals((i<2?buyer:shop).toBuffer()));
    assert.equal(bytes.readBigUInt64LE(64),[13n,17n,20n][i]);
    assert.equal(bytes[108],1);
  });
};
