// node scripts/replay-bubblegum-workload.cjs <npm project> <topology binary> <compiled SDK index.js> [--refetch | --capture <RPC directory>]
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const {createPublicKey, verify} = require("node:crypto");
const {createRequire} = require("node:module");
const {execFileSync} = require("node:child_process");
const [project, topology, sdkFile, flag, rpcDir] = process.argv.slice(2);
const {scheduleTransactions} = require(path.resolve(sdkFile));
const deps = createRequire(path.resolve(project, "package.json"));
const {PublicKey, VersionedTransaction} = deps("@solana/web3.js");
const web3deps = createRequire(deps.resolve("@solana/web3.js"));
const bs58 = web3deps("bs58");
const {keccak_256} = web3deps("@noble/hashes/sha3");
const program = "BGUMAp9Gq7iTEuizy4pqaxsTyUCBK68MDfK752saRPUY";
const noop = "mnoopTCrg4p8ry25e4bcWA9XZjbNjMTfgYVGGEdRsf3";
const compression = "mcmt6YrQEMKw8Mw43FmpRLmf7BqRnFMKmAcbxE3xkAW";
const archive = path.resolve(__dirname, "../audit/bubblegum-workload-2026-11-29");
const read = p => JSON.parse(fs.readFileSync(p, "utf8").replace(/^\uFEFF/,""));
const write = (name, data) => fs.writeFileSync(path.join(archive, name), JSON.stringify(data,null,2)+"\n");

function capture(dir) {
  const history = read(path.join(dir, "bubble.json")).map(({slot,signature,err}) => ({slot,signature,success:err===null}));
  const counts = new Map();
  for (const tx of history) if (tx.success) counts.set(tx.slot, (counts.get(tx.slot) ?? 0) + 1);
  const slots = [...counts.keys()].filter(s => counts.get(s) >= 3).sort((a,b) => a-b);
  const blocks = slots.map(slot => extractBlock(slot,read(path.join(dir,"block-"+slot+".json")).result));
  return {program, history, blocks};
}

function extractBlock(slot,block) {
  const rows = [];
  for (const [position, tx] of block.transactions.entries()) {
    if (tx.meta.err || !tx.meta.logMessages?.some(l => l.startsWith("Program "+program+" invoke ["))) continue;
    assert.equal(tx.transaction[1],"base64");
    rows.push({position,wireBase64:tx.transaction[0],loadedAddresses:tx.meta.loadedAddresses,
      innerInstructions:tx.meta.innerInstructions});
  }
  return {slot,blockhash:block.blockhash,blockTime:block.blockTime,transactionCount:block.transactions.length,rows};
}

async function refetch(blocks) {
  for (const block of blocks) {
    const response=await fetch("https://api.mainnet-beta.solana.com",{method:"POST",headers:{"content-type":"application/json"},
      body:JSON.stringify({jsonrpc:"2.0",id:1,method:"getBlock",params:[block.slot,
        {encoding:"base64",commitment:"finalized",maxSupportedTransactionVersion:1,rewards:false,transactionDetails:"full"}]})});
    if (!response.ok) throw new Error("getBlock "+block.slot+": "+response.status);
    const {result,error}=await response.json();
    if (error || !result) throw new Error("getBlock "+block.slot+": "+JSON.stringify(error));
    assert.deepEqual(extractBlock(block.slot,result),block);
    await new Promise(r=>setTimeout(r,4000));
  }
  console.log("All archived rows match the public finalized blocks.");
}

function decode(row) {
  const tx = VersionedTransaction.deserialize(Buffer.from(row.wireBase64,"base64"));
  const m = tx.message;
  assert.equal(m.version,0);
  assert.equal(tx.signatures.length,m.header.numRequiredSignatures);
  for (const [i, signature] of tx.signatures.entries()) {
    const pub = createPublicKey({format:"der",type:"spki",key:Buffer.concat([
      Buffer.from("302a300506032b6570032100","hex"),m.staticAccountKeys[i].toBuffer()])});
    assert(verify(null,m.serialize(),pub,signature));
  }
  const loaded = Object.fromEntries(Object.entries(row.loadedAddresses).map(([k,v]) => [k,v.map(a => new PublicKey(a))]));
  for (const [key,indices] of [["writable","writableIndexes"],["readonly","readonlyIndexes"]]) {
    assert.equal(loaded[key].length,m.addressTableLookups.reduce((n,l) => n+l[indices].length,0));
  }
  const keys = m.getAccountKeys({accountKeysFromLookups:loaded});
  const addr = i => keys.get(i).toBase58();
  const reads = [], writes = [];
  for (let i=0;i<keys.length;i++) (m.isAccountWritable(i) ? writes : reads).push(addr(i));
  assert.equal(new Set([...reads,...writes]).size,keys.length);

  // CPI instructions and events are finalized RPC execution evidence. Top-level instructions are signed bytes.
  const calls = [];
  for (const [i,top] of m.compiledInstructions.entries()) {
    const inner = row.innerInstructions.find(ix => ix.index === i)?.instructions ?? [];
    const stream = [{programIdIndex:top.programIdIndex,accounts:top.accountKeyIndexes,data:Buffer.from(top.data),height:1},
      ...inner.map(ix => ({...ix,data:Buffer.from(bs58.decode(ix.data)),height:ix.stackHeight}))];
    for (const [j,ix] of stream.entries()) {
      if (addr(ix.programIdIndex) !== program) continue;
      const disc = ix.data.subarray(0,8).toString("hex");
      const mint = disc === "78791792ad6ec7cd";
      assert(mint || disc === "772806ebeaddf831", "unknown Bubblegum instruction");
      const tree = keys.get(ix.accounts[6]);
      assert(writes.includes(tree.toBase58()));
      const children = [];
      for (const child of stream.slice(j+1)) {
        if (child.height <= ix.height) break;
        if (child.height === ix.height+1) children.push(child);
      }
      const events = children.filter(c => addr(c.programIdIndex)===noop && c.data[0]===1);
      assert.equal(events.length,1);
      const bytes = events[0].data;
      assert.equal(bytes.length,274);
      assert.equal(bytes.readUInt32LE(2),bytes.length-6);
      assert.deepEqual([...bytes.subarray(6,9)],[1,1,1]); // leaf event, V2, V2 enum variant
      assert.equal(bytes[1],0); // application event wrapper version
      const body = bytes.subarray(9,-32);
      const hash = Buffer.from(keccak_256(Buffer.concat([Buffer.from([2]),body])));
      assert.deepEqual(hash,bytes.subarray(-32));
      const nonceBytes = body.subarray(96,104);
      const nonce = nonceBytes.readBigUInt64LE();
      const [asset] = PublicKey.findProgramAddressSync([Buffer.from("asset"),tree.toBuffer(),nonceBytes],new PublicKey(program));
      assert(asset.toBuffer().equals(body.subarray(0,32)));
      const updates = children.filter(c => addr(c.programIdIndex)===compression);
      assert.equal(updates.length,1);
      const update = updates[0];
      assert(update.accounts.includes(ix.accounts[6]));
      if (mint) {
        assert.equal(update.data.subarray(0,8).toString("hex"),"957812deece158cb");
        assert.deepEqual(update.data.subarray(8),hash);
      } else {
        assert.equal(update.data.subarray(0,8).toString("hex"),"cca54c6449930080");
        assert.equal(ix.data.readBigUInt64LE(ix.data.length-12),nonce);
        assert.equal(ix.data.readUInt32LE(ix.data.length-4),update.data.readUInt32LE(104));
        assert.deepEqual(update.data.subarray(72,104),hash);
      }
      calls.push({kind:mint?"mint":"transfer",identitySource:mint?"mint execution":ix.height===1?"signed transfer":"transfer CPI",
        tree:tree.toBase58(),treeConfig:addr(ix.accounts[0]),recipient:mint?undefined:addr(ix.accounts[5]),nonce:String(nonce)});
    }
  }
  assert.equal(calls.length,1);
  return {signature:bs58.encode(tx.signatures[0]), payer:addr(0), ...calls[0], reads, writes,
    input:{message:m,lookup:{accountKeysFromLookups:loaded}}};
}

function inspect(bundle) {
  assert.equal(bundle.program,program);
  assert.equal(bundle.history.length,100);
  const bySlot = new Map();
  for (const tx of bundle.history) if (tx.success) {
    if (!bySlot.has(tx.slot)) bySlot.set(tx.slot,[]);
    bySlot.get(tx.slot).push(tx.signature);
  }
  assert.deepEqual(bundle.blocks.map(b=>b.slot), [...bySlot].filter(([,s])=>s.length>=3).map(([s])=>s).sort((a,b)=>a-b));
  const windows = bundle.blocks.map(block => {
    const txs = block.rows.map(decode);
    assert.deepEqual(txs.map(t=>t.signature).sort(),bySlot.get(block.slot).toSorted());
    for (const [i,row] of block.rows.entries()) assert(row.position < block.transactionCount && row.position > (block.rows[i-1]?.position ?? -1));
    return txs;
  });
  // Counterfactual secondary writes to a Hopper-owned collection. Preserve every original message grant.
  const profile = windows.map(rows=>rows.map(t=>({writes:[{namespace:t.tree,id:t.nonce}],readAccounts:t.reads,writeAccounts:t.writes})));
  const cut = Math.floor(profile.length/2);
  const fit = input => JSON.parse(execFileSync(path.resolve(topology),["index-fit","AssetIndex","entries","16","-"],
    {input:JSON.stringify(input),encoding:"utf8"}));
  const result = fit({maxPages:128,objective:"dependencyDepth",windows:profile.slice(0,cut),validationWindows:profile.slice(cut)});
  const paths = [...result.dependencyPaths,...result.validation.dependencyPaths];
  const implementation = result.placement;
  const locate = n => {
    const id=BigInt(n), slot=Number(id%16n);
    const offset=implementation.bankBits ? (implementation.bankBits[slot>>3]>>(slot&7))&1 : slot&implementation.pageMask;
    return String((id>>4n)^BigInt(offset));
  };
  const summaries = windows.map((txs,i) => {
    // Independent O(n²) oracle over all pairs, also checks the key and ordinal of every emitted dependency.
    const inspectLocks = (mapId, path, batches) => {
      const grants = txs.map(tx => new Map([...tx.reads.map(k=>["account/"+k,false]),...tx.writes.map(k=>["account/"+k,true]),
        ["index/"+tx.tree+"/"+mapId(tx.nonce),true]]));
      const depths = []; let pairs=0;
      for (const [a,locks] of grants.entries()) {
        let depth=1;
        for(let b=0;b<a;b++) {
          if (![...locks].some(([k,w])=>grants[b].has(k)&&(w||grants[b].get(k)))) continue;
          pairs++;
          depth=Math.max(depth,depths[b]+1);
        }
        depths.push(depth);
      }
      assert.equal(path.length,Math.max(...depths));
      if (batches) {
        assert.deepEqual(batches,Array.from({length:path.length},(_,r)=>
          depths.flatMap((depth,i)=>depth===r+1?[i]:[])));
      }
      for(let j=1;j<path.length;j++) {
        const {transaction,waitsOn} = path[j], before=path[j-1].transaction;
        const entry=waitsOn.record??waitsOn.page;
        const key=entry?"index/"+entry.namespace+"/"+(entry.id??entry.number):"account/"+waitsOn.fixedAccount;
        assert(before<transaction && grants[before].has(key) && grants[transaction].has(key));
        assert(grants[before].get(key)||grants[transaction].get(key));
      }
      return {depth:path.length,pairs};
    };
    const logical=inspectLocks(n=>n,paths[i].logicalPath);
    const placed=inspectLocks(locate,paths[i].placedPath,paths[i].placedBatches);
    const original=scheduleTransactions(txs.map(t=>t.input));
    assert.deepEqual(original.batches,txs.map((_,i)=>[i]));
    for(let j=1;j<original.criticalPath.length;j++) {
      const {transaction,waitsOn}=original.criticalPath[j], prev=original.criticalPath[j-1].transaction;
      const a=txs[transaction], b=txs[prev];
      assert((a.writes.includes(waitsOn) && [...b.reads,...b.writes].includes(waitsOn)) ||
        (b.writes.includes(waitsOn) && a.reads.includes(waitsOn)));
    }
    const roles = (t,key) => Object.entries({feePayer:t.payer,tree:t.tree,treeConfig:t.treeConfig,recipient:t.recipient})
      .filter(([,address])=>address===key).map(([name])=>name);
    const originalChain=original.criticalPath.slice(1).map(({transaction,waitsOn},j)=>{
      const prev=original.criticalPath[j].transaction;
      return {before:prev,after:transaction,key:waitsOn,beforeRoles:roles(txs[prev],waitsOn),afterRoles:roles(txs[transaction],waitsOn)};
    });
    return {slot:bundle.blocks[i].slot,kind:txs.map(t=>t.identitySource),trees:new Set(txs.map(t=>t.tree)).size,
      payers:new Set(txs.map(t=>t.payer)).size,distinctAssets:new Set(txs.map(t=>t.tree+"/"+t.nonce)).size,
      originalDepth:original.batches.length,originalChain,logical,placed,logicalPath:paths[i].logicalPath,placedPath:paths[i].placedPath};
  });
  const sum=(rows,k)=>rows.reduce((n,r)=>n+r[k].pairs,0);
  assert.equal(sum(summaries.slice(0,cut),"logical"),result.unavoidablePairs);
  assert.equal(sum(summaries.slice(cut),"placed"),result.validation.conflictingPairs);
  return {placement:result.placement,trainingSlots:cut,windows:summaries};
}
const recording = path.join(archive,"mainnet.json");
assert([undefined,"--capture","--refetch"].includes(flag));
const bundle = flag==="--capture" ? capture(rpcDir) : read(recording);
const summary = inspect(bundle);
if(flag==="--capture") {
  fs.mkdirSync(archive,{recursive:true});
  write("mainnet.json",bundle); write("replay.json",summary);
} else {
  assert.deepEqual(summary,read(path.join(archive,"replay.json")));
}
console.log(summary.windows.map(w=>[w.slot,w.kind.length,w.logical,w.placed]));
if (flag==="--refetch") refetch(bundle.blocks).catch(err=>{console.error(err);process.exitCode=1;});
