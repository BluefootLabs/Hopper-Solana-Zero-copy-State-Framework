// node scripts/replay-phoenix-orders.cjs <web3 project> <Kit project> [--capture <signature snapshot> | --refetch]
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {createRequire} = require("node:module");
const {setTimeout:delay} = require("node:timers/promises");
const [web3Project,kitProject,mode,snapshot] = process.argv.slice(2);
const deps = createRequire(path.resolve(web3Project,"package.json"));
const kit = createRequire(path.resolve(kitProject,"package.json"))("@solana/kit");
const reader = require("./signed-solana-message.cjs")(deps,kit);
const program = "PhoeNiXZ8ByJGLkxNfZRnkUfjvmuYqLR89jjFHGqdXY";
const archive = path.resolve(__dirname,"../audit/indexed-page-runs-2026-11-29/phoenix-mainnet.json");
const read = file=>JSON.parse(fs.readFileSync(file,"utf8"));

function packet(bytes) {
  let offset=1;
  function take(n) {
    assert(offset+n<=bytes.length);
    const span=bytes.subarray(offset,offset+n);
    offset+=n;
    return span;
  }
  function option(n) {
    const tag=take(1)[0];
    assert(tag===0 || tag===1);
    return tag ? take(n) : null;
  }
  function side() {
    const count=take(4).readUInt32LE();
    assert(count<=Math.floor((bytes.length-offset)/18));
    const orders=[];
    for(let i=0;i<count;i++) {
      const price=take(8).readBigUInt64LE(), size=take(8).readBigUInt64LE();
      option(8); option(8);
      orders.push({price:String(price),size:String(size)});
    }
    return orders;
  }
  const bids=side(),asks=side();
  option(16);
  const behavior=take(1)[0];
  assert(behavior<=3);
  assert.equal(offset,bytes.length);
  return {bids,asks,behavior};
}
function matches(row) {
  const tx=reader.decode(row), packets=[];
  for(const [i,ix] of tx.instructions.entries()) {
    if(tx.keys[ix.program]!==program || ![16,17].includes(ix.data[0])) continue;
    assert.equal(tx.keys[ix.accounts[0]],program);
    const market=tx.keys[ix.accounts[2]], trader=tx.keys[ix.accounts[3]];
    assert(market && tx.signers.includes(trader));
    packets.push({index:i,tag:ix.data[0],market,trader,...packet(ix.data)});
  }
  if(packets.length) reader.verifySignatures(tx);
  return {signature:reader.signature(tx),packets};
}
function slots(sample) {
  assert.equal(sample.length,100);
  assert.equal(new Set(sample.map(r=>r.signature)).size,100);
  const count=new Map();
  for(const r of sample) if(r.err===null) count.set(r.slot,(count.get(r.slot)??0)+1);
  return [...count].sort((a,b)=>b[1]-a[1]||b[0]-a[0]).slice(0,3).map(([slot])=>slot);
}
async function blockAt(slot) {
  const body=JSON.stringify({jsonrpc:"2.0",id:1,method:"getBlock",params:[slot,{commitment:"finalized",
    encoding:"base64",maxSupportedTransactionVersion:1,rewards:false,transactionDetails:"full"}]});
  for(let i=0;i<4;i++) {
    const r=await fetch(process.env.SOLANA_MAINNET_RPC??"https://api.mainnet-beta.solana.com",
      {method:"POST",headers:{"content-type":"application/json"},body});
    if(r.status===429 && i<3) {
      await r.body?.cancel();
      await delay(1000*Math.max(5*(i+1),Number(r.headers.get("retry-after"))||0));
      continue;
    }
    assert(r.ok,"RPC HTTP "+r.status);
    const reply=await r.json(); assert(reply.result,JSON.stringify(reply.error)); return reply.result;
  }
}
async function scan(sample) {
  const blocks=[];
  for(const slot of slots(sample)) {
    const block=await blockAt(slot), rows=[];
    for(const [position,tx] of block.transactions.entries()) {
      if(tx.meta.err) continue;
      const row={position,version:tx.version??"legacy",wireBase64:tx.transaction[0],loadedAddresses:tx.meta.loadedAddresses??null};
      const result=matches(row);
      if(result.packets.length) rows.push({...row,...result});
    }
    blocks.push({slot,blockhash:block.blockhash,transactionCount:block.transactions.length,rows});
    await delay(4000);
  }
  return blocks;
}
(async()=>{
  if(mode && !["--capture","--refetch"].includes(mode)) throw Error("Unknown mode "+mode);
  const sample=mode==="--capture" ? read(snapshot).map(({signature,slot,err})=>({signature,slot,err})) : read(archive).sample;
  const blocks=mode ? await scan(sample) : read(archive).blocks;
  assert.deepEqual(blocks.map(b=>b.slot),slots(sample));
  if(mode==="--capture") fs.writeFileSync(archive,JSON.stringify({program,sample,blocks},null,2)+"\n");
  if(mode==="--refetch") assert.deepEqual(blocks,read(archive).blocks);
  let packetCount=0,orders=0,runs=0,nonemptySides=0;
  const adjacent=[];
  const sizes=[], markets=new Set();
  for(const b of blocks) for(const row of b.rows) {
    assert.deepEqual(matches(row),{signature:row.signature,packets:row.packets});
    for(const p of row.packets) {
      packetCount++; markets.add(p.market);
      sizes.push(p.bids.length+p.asks.length);
      for(const side of [p.bids,p.asks]) {
        if(side.length) nonemptySides++;
        let previous;
        for(const order of side) {
          const price=BigInt(order.price),number=(price>>4n)^(price&3n);
          orders++;
          if(previous!==undefined) adjacent.push({slot:b.slot,a:previous,b:price});
          if(previous===undefined || number!==((previous>>4n)^(previous&3n))) runs++;
          previous=price;
        }
      }
    }
  }
  // Select only on the earliest block. Ties prefer smaller pages, then the lower mask.
  const trainingSlot=Math.min(...blocks.map(b=>b.slot)), candidates=[];
  for(let shift=0;shift<=8;shift++) {
    const bits=BigInt(shift), slots=2**shift;
    for(let mask=0;mask<slots;mask++) {
      const route=id=>(id>>bits)^(id&BigInt(mask));
      const shared=adjacent.filter(({a,b})=>route(a)===route(b));
      candidates.push({slots,mask,train:shared.filter(x=>x.slot===trainingSlot).length,
        heldOut:shared.filter(x=>x.slot!==trainingSlot).length});
    }
  }
  const byTraining=[...candidates].sort((a,b)=>b.train-a.train || a.slots-b.slots || a.mask-b.mask);
  // Research control: price IDs in a coset of this binary subspace would share a page.
  // Each independent difference doubles the slots needed. Stop at the 256-slot budget.
  const trainingSpan=new Set([0n]);
  for(const {slot,a,b} of adjacent) {
    if(slot!==trainingSlot) continue;
    const difference=a^b;
    if(trainingSpan.has(difference) || trainingSpan.size===256) continue;
    for(const member of [...trainingSpan]) trainingSpan.add(member^difference);
  }
  const spanJoins=adjacent.filter(({a,b})=>trainingSpan.has(a^b));
  const experimentalSpan={slots:trainingSpan.size,train:spanJoins.filter(x=>x.slot===trainingSlot).length,
    heldOut:spanJoins.filter(x=>x.slot!==trainingSlot).length};
  const minGap=adjacent.reduce((min,{a,b})=>{
    const gap=a>b?a-b:b-a;
    return min===null || gap<min ? gap : min;
  },null);
  // A bank bit can only exchange adjacent pages within each aligned pair.
  const bankMapCanShare=minGap!==null && minGap<512n;
  console.log({packets:packetCount,orders,markets:markets.size,minRows:Math.min(...sizes),
    maxRows:Math.max(...sizes),nonemptySides,modeledPageRuns:runs,trainingSlot,
    maskCandidates:candidates.length,selected:byTraining[0],bestInSample:Math.max(...candidates.map(c=>c.train+c.heldOut)),
    minimumAdjacentPriceGap:String(minGap),bankMapRuledOutByDistance:minGap!==null && !bankMapCanShare,experimentalSpan});
})().catch(e=>{console.error(e);process.exitCode=1;});
