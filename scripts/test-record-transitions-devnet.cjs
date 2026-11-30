// Arguments: <one-lane SDK index.js> <four-lane SDK index.js> <build directory>
// <one-lane program ID> <four-lane program ID> <devnet merchant keyfile> <target/run>.
// Each build subdirectory (1 and 4) contains the ELF and its source manifest.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {createDevnetRunner} = require("./devnet-record-runner.cjs");
const [oneSdk, fourSdk, builds, oneId, fourId, merchantFile, runDir] = process.argv.slice(2);
const {out, connection, Keypair, PublicKey, SystemProgram, hash, json, key, save, message, grants, land, verifyElf} = createDevnetRunner(oneSdk, runDir);
const merchant = key(merchantFile);
function conflicts(a,b) {
  return a.filter(x => b.some(y => y.key === x.key && (y.writable || x.writable))).map(x => x.key).sort();
}
async function main() {
  const genesis = await connection.getGenesisHash();
  assert.equal(genesis,"EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  fs.mkdirSync(out,{recursive:true});
  const payers = ["fee-a","fee-b"].map(name => {
    const f = path.join(out,name + "-keypair.json");
    if (!fs.existsSync(f)) fs.writeFileSync(f,JSON.stringify([...Keypair.generate().secretKey]),{flag:"wx"});
    return key(f);
  });
  const ids = [0n,1n], amounts = [7n,11n];
  const identity = {genesis,programs:[oneId,fourId],merchant:merchant.publicKey.toBase58(),payers:payers.map(p=>p.publicKey.toBase58())};
  const identityFile = path.join(out,"identity.json");
  if (fs.existsSync(identityFile)) assert.deepEqual(json(identityFile),identity);
  else save("identity",identity);
  assert.equal(new Set([identity.merchant,...identity.payers]).size,3);
  const funding = await connection.getMinimumBalanceForRentExemption(0) + 100000;
  const transfer = (from,to,lamports) => SystemProgram.transfer({fromPubkey:from,toPubkey:to,lamports});
  const fund = await land("fund-sponsors",payers.map(p=>transfer(merchant.publicKey,p.publicKey,funding)),merchant,[]);
  const report = {identity,fund,placements:[]};
  for (const [lanes,sdkFile,id] of [[1,oneSdk,oneId],[4,fourSdk,fourId]]) {
    const sdk = require(path.resolve(sdkFile)), program = new PublicKey(id);
    const dir = path.join(builds,String(lanes));
    const elf = fs.readFileSync(path.join(dir,"hopper_indexed_inventory.so"));
    const manifest = fs.readFileSync(path.join(dir,"manifest.json"));
    const layout = JSON.parse(manifest).layouts.find(l=>l.name==="Inventory");
    const deploySlot = await verifyElf(program,elf);
    const operations = ids.map((id,i) => sdk.createRestockTransition({id,quantity:amounts[i]}, {merchant:merchant.publicKey}, program));
    const bound = operations.map((ix,i) => {
      const [rule] = sdk.describeInstructionCalls(ix,program).outcomes;
      assert.equal(rule.logicalRecord.id,ids[i]); assert(rule.logicalRecord.namespace.equals(merchant.publicKey));
      assert.equal(rule.relation,"credit"); assert.equal(rule.location.type,"WireU64");
      assert.equal(rule.location.offset,16+i*8); assert.equal(rule.location.size,8);
      assert.equal(Buffer.from(rule.expectedBytes).readBigUInt64LE(),amounts[i]);
      // Independent address oracle for catalog IDs zero and one.
      const number = lanes === 1 ? 0 : i, seed = Buffer.alloc(8);
      seed.writeBigUInt64LE(BigInt(number));
      const [page] = PublicKey.findProgramAddressSync([Buffer.from("hopper-index-v1"),
        Buffer.from(layout.layoutId,"hex"),merchant.publicKey.toBuffer(),seed],program);
      assert(page.equals(rule.pubkey)); assert.equal(rule.logicalRecord.pageNumber,BigInt(number));
      return {id:Number(ids[i]),page:page.toBase58(),number,offset:rule.location.offset,amount:Number(amounts[i])};
    });
    const pages = [...new Set(bound.map(r=>r.page))];
    const opens = [];
    for (const page of pages) {
      const record = bound.find(r=>r.page===page);
      const init = sdk.createOpenInstruction({id:BigInt(record.id)},{merchant:merchant.publicKey,
        page:new PublicKey(page),systemProgram:SystemProgram.programId},program);
      opens.push(await land(lanes + "-open-" + record.number,[init],merchant,[]));
    }
    const block = (await connection.getLatestBlockhash()).blockhash;
    const updates = await Promise.all(operations.map((ix,i)=>land(lanes+"-restock-"+i,[ix],payers[i],[merchant],null,block)));
    const conflict = conflicts(updates[0].locks,updates[1].locks);
    assert.deepEqual(conflict,lanes===1 ? [pages[0]] : []);
    const sameIdLocks = grants(message(payers[1].publicKey,block,[operations[0]]));
    assert.deepEqual(conflicts(updates[0].locks,sameIdLocks),[pages[0]]);
    const sharedSponsorLocks = grants(message(payers[0].publicKey,block,[operations[1]]));
    assert.deepEqual(conflicts(updates[0].locks,sharedSponsorLocks),[...conflict,identity.payers[0]].sort());
    const wrong = sdk.createRestockInstruction({id:16n,quantity:1n},{merchant:merchant.publicKey,page:new PublicKey(pages[0])},program);
    assert.throws(()=>sdk.describeInstructionCalls(wrong,program),/Incorrect page/);
    const refused = await land(lanes+"-wrong-page",[wrong],payers[0],[merchant],{InstructionError:[0,"InvalidSeeds"]});
    const snapshot = await connection.getMultipleAccountsInfoAndContext(pages.map(p=>new PublicKey(p)),{minContextSlot:refused.slot,commitment:"finalized"});
    const stored = snapshot.value.map((account,i)=>{
      assert(account && account.owner.equals(program)); assert.equal(account.data.length,144);
      assert.equal(account.data[0],96); assert.equal(account.data.subarray(4,12).toString("hex"),layout.layoutId);
      const cells = Array.from({length:16},(_,s)=>account.data.readBigUInt64LE(16+s*8));
      const expected = Array(16).fill(0n);
      for (const r of bound.filter(r=>r.page===pages[i])) expected[r.id]=BigInt(r.amount);
      assert.deepEqual(cells,expected);
      return {page:pages[i],lamports:account.lamports,dataSha256:hash(account.data),cells:cells.map(String)};
    });
    assert.equal(await verifyElf(program,elf,snapshot.context.slot),deploySlot);
    report.placements.push({lanes,program:id,elfSha256:hash(elf),elfBytes:elf.length,manifestSha256:hash(manifest),
      deploySlot,bound,opens,updates,conflict,sameIdLocks,sharedSponsorLocks,refused,snapshotSlot:snapshot.context.slot,stored});
    save("receipts",report);
  }
  const fees = payers.map((_,i) => report.placements.reduce((total,p) => total+p.updates[i].fee+(i===0?p.refused.fee:0),0));
  report.reclaim = await land("reclaim-sponsors",payers.map((p,i)=>transfer(p.publicKey,merchant.publicKey,funding-fees[i])),merchant,payers);
  for (const p of payers) assert.equal(await connection.getBalance(p.publicKey,{minContextSlot:report.reclaim.slot}),0);
  save("receipts",report);
}
main().catch(err=>{ console.error(err.stack); process.exitCode=1; });
