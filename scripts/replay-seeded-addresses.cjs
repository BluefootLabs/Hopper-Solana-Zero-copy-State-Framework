// node scripts/replay-seeded-addresses.cjs <web3 project> <Kit project> [--capture <blocks directory> | --refetch]
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const {createRequire} = require("node:module");
const [project,kitProject,mode,rawDir] = process.argv.slice(2);
const deps = createRequire(path.resolve(project,"package.json"));
const {PublicKey} = deps("@solana/web3.js");
const kit = createRequire(path.resolve(kitProject,"package.json"))("@solana/kit");
const {decode,verifySignatures,signature} = require("./signed-solana-message.cjs")(deps,kit);
const audit = path.resolve(__dirname,"../audit");
const file = path.join(audit,"account-key-arguments-2026-11-29/seeded-mainnet.json");
const read = p => JSON.parse(fs.readFileSync(p,"utf8").replace(/^\uFEFF/,""));
const blocks = read(path.join(audit,"bubblegum-workload-2026-11-29/mainnet.json")).blocks;
const system = PublicKey.default.toBase58();

function classify(row) {
  const tx = decode(row);
  const matches = [];
  for (const [i,ix] of tx.instructions.entries()) {
    if (tx.keys[ix.program] !== system || ix.data.length < 4 || ix.data.readUInt32LE(0) !== 3) continue;
    const base = new PublicKey(ix.data.subarray(4,36));
    const seedLength = Number(ix.data.readBigUInt64LE(36));
    assert(seedLength <= 32 && ix.data.length === 44 + seedLength + 16 + 32);
    const seed = ix.data.subarray(44,44+seedLength);
    const owner = new PublicKey(ix.data.subarray(-32));
    const derived = new PublicKey(createHash("sha256").update(base.toBuffer()).update(seed).update(owner.toBuffer()).digest());
    assert.equal(tx.keys[ix.accounts[1]],derived.toBase58());
    const role = key => ix.accounts.some(index=>tx.keys[index]===key) ? "instruction" : tx.keys.includes(key) ? "elsewhere" : "absent";
    assert(tx.signers.includes(base.toBase58()));
    matches.push({instruction:i,base:role(base.toBase58()),owner:role(owner.toBase58())});
  }
  if (matches.length) verifySignatures(tx);
  return {signature:signature(tx),matches};
}

async function scan() {
  const archive = [];
  for (const {slot,blockhash,transactionCount} of blocks) {
    let block;
    if (mode === "--capture") block = read(path.join(rawDir,"block-"+slot+".json")).result;
    else {
      const request = {method:"POST",headers:{"content-type":"application/json"},
        body:JSON.stringify({jsonrpc:"2.0",id:1,method:"getBlock",params:[slot,{commitment:"finalized",encoding:"base64",
          maxSupportedTransactionVersion:1,rewards:false,transactionDetails:"full"}]})};
      let response;
      for (let attempt=0; attempt<4; attempt++) {
        response = await fetch(process.env.SOLANA_MAINNET_RPC ?? "https://api.mainnet-beta.solana.com",request);
        if (response.status !== 429 || attempt === 3) break;
        await response.body?.cancel();
        await new Promise(resolve=>setTimeout(resolve,1000*Math.max(5*(attempt+1),Number(response.headers.get("retry-after")) || 0)));
      }
      assert(response.ok,"getBlock HTTP "+response.status);
      const result = await response.json();
      assert(result.result,JSON.stringify(result.error));
      block = result.result;
      await new Promise(resolve=>setTimeout(resolve,4000));
    }
    assert.equal(block.blockhash,blockhash);
    assert.equal(block.transactions.length,transactionCount);
    const rows = [], successes = {legacy:0,"0":0,"1":0};
    for (const [position,r] of block.transactions.entries()) {
      if (r.meta.err) continue;
      const version = r.version ?? "legacy";
      assert(Object.hasOwn(successes,version));
      successes[version]++;
      const row = {position,version,wireBase64:r.transaction[0],loadedAddresses:r.meta.loadedAddresses ?? null};
      const result = classify(row);
      if (result.matches.length) rows.push({...row,...result});
    }
    archive.push({slot,blockhash,successes,rows});
  }
  return archive;
}

(async () => {
  if (mode && !["--capture","--refetch"].includes(mode)) throw Error("Unknown mode "+mode);
  const rows = mode ? await scan() : read(file);
  if (mode === "--capture") fs.writeFileSync(file,JSON.stringify(rows,null,2)+"\n");
  if (mode === "--refetch") assert.deepEqual(rows,read(file));
  const counts = {}, successes = rows.reduce((n,b)=>n+Object.values(b.successes).reduce((a,c)=>a+c,0),0);
  for (const b of rows) for (const row of b.rows) {
    const result = classify(row);
    assert.deepEqual(result,{signature:row.signature,matches:row.matches});
    for (const match of result.matches) for (const argument of ["base","owner"]) {
      const key = argument+" "+match[argument];
      counts[key] = (counts[key] ?? 0)+1;
    }
  }
  console.log({successfulTransactions:successes,counts});
})().catch(e=>{console.error(e);process.exitCode=1});
