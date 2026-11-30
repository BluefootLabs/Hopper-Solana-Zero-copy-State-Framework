// Runs on the isolated validator owned by test-record-producers.cjs.
const assert = require("node:assert/strict");
const {createRequire} = require("node:module");
const {signedV1,landV1Wire,draftV1} = require("./record-v1.cjs");

module.exports = async function streams({consumer,consumerSdk,executor,buyer,shop,catalogs,rpc,kitDeps,
  send,receipts,publish,quote,ids,totals,readOrderPages,localKey,pageRuns}) {
  const deps=createRequire(consumerSdk);
  const {PublicKey,SystemProgram}=deps("@solana/web3.js"), token=deps("@solana/spl-token");
  const payer=buyer.publicKey, budget=400_000, kit=kitDeps("@solana/kit");
  const meta=(pubkey,isWritable)=>({pubkey,isWritable,isSigner:false});
  const orderAccounts={buyer:payer,unit:catalogs[0],shipping:catalogs[1]};
  const make=(args,keys)=>consumer.createQuoteStreamInstruction(args,orderAccounts,executor,keys);
  function orders(idList,quantities,limits) {
    const plan=consumer.planIndexedRows("Orders",executor,payer,idList,8);
    const rows=plan.rows.map(({pageIndex,slot},i)=>{
      const data=Buffer.alloc(14);
      data[0]=pageIndex;
      data[1]=slot;
      data.writeUInt32LE(quantities[i],2);
      data.writeBigUInt64LE(limits[i],6);
      return data;
    });
    const pages=plan.pages.map(({number})=>{
      const bytes=Buffer.alloc(8);
      bytes.writeBigUInt64LE(number);
      return bytes;
    });
    const args={shop:shop.publicKey.toBytes(),item:3n,zone:3n,pages,rows};
    const keys=plan.pages.map(p=>meta(p.page,true));
    return {args,keys,ix:make(args,keys)};
  }
  async function land(label,ixs,error=null) {
    const block=await rpc.getLatestBlockhash();
    const signed=signedV1(kitDeps,block,[buyer,shop],ixs,budget);
    const receipt=await landV1Wire(rpc,block,signed,label,error);
    receipts.push(receipt);
    return receipt;
  }
  function interleave(list) {
    const positions=[];
    for(let slot=0;slot<16;slot++) {
      for(let i=slot;i<list.length;i+=16) positions.push(i);
    }
    return {ordered:positions.map(i=>list[i]),quantities:positions.map(i=>i+1)};
  }
  async function exercise(list,limit,expected) {
    const {ordered,quantities}=interleave(list);
    const limits=ordered.map(()=>limit), count=list.length;
    const {ix,args,keys}=orders(ordered,quantities,limits);
    async function check(wanted) {
      const values=await rpc.getMultipleAccountsInfo(keys.map(k=>k.pubkey),
        {commitment:"confirmed",minContextSlot:receipts.at(-1).slot});
      assert(values.every(account=>account.owner.equals(executor)));
      assert.deepEqual(values.map(account=>account.data),wanted);
    }
    // Reset every total before the stream so skipped writes cannot pass a state check.
    await land("stream resets "+count+" interleaved orders",[publish(0,10),orders(ordered,quantities.map(()=>0),limits).ix]);
    const reset=expected.map(buf=>Buffer.from(buf));
    for(const row of args.rows) reset[row[0]].writeBigUInt64LE(2n,16+8*row[1]);
    await check(reset);
    const ixs=[publish(0,11),ix];
    await land("stream quotes "+count+" interleaved orders",ixs);
    await check(expected);
    const block=await rpc.getLatestBlockhash();
    const message={...draftV1(kitDeps,block,payer.toBase58(),ixs,budget),version:0};
    delete message.config;
    if(kit.getTransactionMessageSize(message)<=1232) await send("stream quotes "+count+" interleaved orders v0",[buyer,shop],ixs);
    const low=limits.slice();
    low[low.length-1]=1n;
    await land("last interleaved stream row refuses "+count,[publish(0,12),orders(ordered,quantities,low).ix],
      {InstructionError:[1,"InvalidArgument"]});
    return {args,keys};
  }
  const {args,keys}=await exercise(ids,1000n,totals);
  await readOrderPages(totals);
  async function refuses(label,ix,error) {
    await send(label,[buyer],[ix],{InstructionError:[0,error]});
  }
  const first=args.rows[0], other=Buffer.from(first);
  other[0]=1;
  for (const [label,argsPatch,keyPatch,error] of [
    ["stream refuses a skipped first selector",{rows:[other]},keys,"InvalidInstructionData"],
    ["stream refuses an unused page",{rows:[first]},keys,"InvalidArgument"],
    ["stream refuses missing page number",{pages:args.pages.slice(1)},keys,"InvalidArgument"],
    ["stream refuses a duplicate physical account",{},[keys[0],keys[0],keys[2]],"InvalidAccountData"],
    ["stream refuses swapped page identities",{},[keys[1],keys[0],keys[2]],"InvalidSeeds"],
    ["stream refuses a readonly output",{},[meta(keys[0].pubkey,false),...keys.slice(1)],"Immutable"],
  ]) await refuses(label,make({...args,...argsPatch},keyPatch),error);
  const badSlot=Buffer.from(first);
  badSlot[1]=16;
  await refuses("stream refuses invalid slot after page revisits",make({...args,rows:[...args.rows,badSlot]},keys),"InvalidInstructionData");
  const wrongPublisher=make(args,keys);
  [wrongPublisher.keys[1],wrongPublisher.keys[2]]=[wrongPublisher.keys[2],wrongPublisher.keys[1]];
  await refuses("stream refuses swapped price publishers",wrongPublisher,"InvalidSeeds");
  await readOrderPages(totals);
  await exercise(pageRuns.ids.map(BigInt),2000n,pageRuns.pages.map(p=>Buffer.from(p.dataHex,"hex")));

  // Eight distinct destinations. Every row pays the cost to authenticate its own output.
  const largeIds=pageRuns.ids.map(BigInt);
  const origins=[[largeIds,48],[ids,0],[largeIds,16],[ids,16],[largeIds,64],[ids,32],[largeIds,0],[largeIds,32]];
  const unique=origins.map(([source,index])=>source[index]), quantities=origins.map(([,index])=>index+1);
  const limits=unique.map(()=>2000n), spaced=orders(unique,quantities,limits);
  assert.equal(spaced.keys.length,8);
  const prior=await rpc.getMultipleAccountsInfo(spaced.keys.map(k=>k.pubkey),"confirmed");
  const before=prior.map(acc=>acc.data);
  const reset=before.map(buf=>Buffer.from(buf));
  spaced.args.rows.forEach(row=>reset[row[0]].writeBigUInt64LE(2n,16+row[1]*8));
  async function checkEight(expected) {
    const values=await rpc.getMultipleAccountsInfo(spaced.keys.map(k=>k.pubkey),
      {commitment:"confirmed",minContextSlot:receipts.at(-1).slot});
    assert(values.every(v=>v.owner.equals(executor)));
    assert.deepEqual(values.map(v=>v.data),expected);
  }
  const resetIx=orders(unique,unique.map(()=>0),limits).ix;
  await land("clear eight distinct destinations before scalar",[publish(0,10),resetIx]);
  await checkEight(reset);
  const scalars=unique.map((id,i)=>quote(buyer,3n,2000n,shop.publicKey,id,quantities[i]));
  await land("eight scalar quotes on eight distinct pages",consumer.packAddressArguments(executor,payer,[publish(0,11),...scalars]));
  await checkEight(before);
  await land("clear eight distinct destinations before stream",[publish(0,9),resetIx]);
  await checkEight(reset);
  await land("one stream quotes eight distinct pages",[publish(0,11),spaced.ix]);
  await checkEight(before);

  // No Hopper layout is involved here. Source balances live in ordinary SPL token accounts.
  const mintKey=localKey("stream-mint"), mint=mintKey.publicKey;
  const create=async (pubkey,space)=>SystemProgram.createAccount({fromPubkey:payer,newAccountPubkey:pubkey,
    space,lamports:await rpc.getMinimumBalanceForRentExemption(space),programId:token.TOKEN_PROGRAM_ID});
  await send("create stream token mint",[buyer,mintKey],[await create(mint,token.MINT_SIZE),
    token.createInitializeMint2Instruction(mint,0,payer,null)]);
  const accountKeys=["a","b","foreign"].map(name=>localKey("stream-holding-"+name));
  const holdings=accountKeys.map(k=>k.publicKey);
  for(const [i,signer] of accountKeys.entries()) {
    const key=signer.publicKey,owner=i<2?payer:shop.publicKey;
    await send("initialize stream holding "+i,[buyer,signer],[await create(key,token.ACCOUNT_SIZE),
      token.createInitializeAccount3Instruction(key,mint,owner),
      token.createMintToCheckedInstruction(mint,key,payer,i===0?10n:20n,0)]);
  }
  function debits(addresses,amounts,mintAddress=mint) {
    const {entries,selectors}=consumer.planAccountTable(addresses.map(a=>a.toBase58()),8);
    const rows=selectors.map((index,i)=>{
      const row=Buffer.alloc(9);
      row[0]=index;
      row.writeBigUInt64LE(BigInt(amounts[i]),1);
      return row;
    });
    return consumer.createCheckDebitsInstruction({mint:mintAddress.toBytes(),rows},{buyer:payer},executor,
      entries.map(key=>meta(new PublicKey(key),false)));
  }
  const [a,b,foreign]=holdings;
  await send("nonadjacent token debits fit ten and twenty",[buyer],[debits([a,b,a],[6,20,4])]);
  await refuses("nonadjacent token debits exceed ten",debits([a,b,a],[6,20,5]),"InsufficientFunds");
  const transfer=token.createTransferCheckedInstruction(b,mint,a,payer,3n,0);
  await send("transfer then check token debits",[buyer],[transfer,debits([a,b,a],[8,17,5])]);
  await send("later token check rolls back transfer",[buyer],[transfer,debits([a,b,a],[10,14,7])],
    {InstructionError:[1,"InsufficientFunds"]});
  await refuses("token debit refuses another authority",debits([foreign],[1]),"InvalidAccountData");
  await refuses("token debit refuses a different mint",debits([a],[1],shop.publicKey),"InvalidAccountData");
  const lastSlot=receipts.at(-1).slot;
  for(let attempt=0;attempt<120 && (await rpc.getSlot("finalized"))<lastSlot;attempt++)
    await new Promise(resolve=>setTimeout(resolve,500));
  const final=await rpc.getMultipleAccountsInfoAndContext([...pageRuns.pages.map(p=>new PublicKey(p.key)),...holdings],
    {commitment:"finalized",minContextSlot:lastSlot});
  for(const [i,page] of pageRuns.pages.entries()) {
    assert(final.value[i].owner.equals(executor));
    assert.equal(final.value[i].data.toString("hex"),page.dataHex);
  }
  const balances=final.value.slice(pageRuns.pages.length).map((acc,i)=>{
    assert(acc.owner.equals(token.TOKEN_PROGRAM_ID));
    const decoded=token.unpackAccount(holdings[i],acc);
    assert(decoded.mint.equals(mint));
    assert(decoded.owner.equals(i===2?shop.publicKey:payer));
    assert.equal(decoded.amount,[13n,17n,20n][i]);
    return {key:holdings[i].toBase58(),dataHex:acc.data.toString("hex")};
  });
  return {mint:mint.toBase58(),balances,finalizedSlot:final.context.slot};
};
