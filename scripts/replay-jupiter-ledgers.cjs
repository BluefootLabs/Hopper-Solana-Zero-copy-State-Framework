// node scripts/replay-jupiter-ledgers.cjs SDK KIT_PROJECT --collect|--replay FILE
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const {createRequire} = require("node:module");
const {setTimeout: delay} = require("node:timers/promises");
const [sdk,kitDir,mode,file]=process.argv.slice(2);
const deps=createRequire(path.resolve(sdk,"package.json"));
const kit=createRequire(path.resolve(kitDir,"package.json"))("@solana/kit");
const reader=require("./signed-solana-message.cjs")(deps,kit);
const ledgers=["HtncvpUBGhSrs48KtC58ntJcTDw53sn78Lpq71zVwiez","HxTk98CmBcxmtkrBWqRszYxrnDpqAsbitQBc2QjVBG3j",
  "CnUPHtfUVw3D2s4FB8H6QBuLwoes8YxauVgDtFybm7rz","FhLPkpFmszHtSyyayj7KsXNZeBTqfQbUPmvgWAyJHBXh"];
const jupiter="JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4";
const token="TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const mainnetGenesis="5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
const tag=name=>createHash("sha256").update("global:"+name).digest().subarray(0,8);
const set=tag("set_token_ledger"), route=tag("route_with_token_ledger"),shared=tag("shared_accounts_route_with_token_ledger");

async function rpc(method,params) {
  for(let i=0;i<8;i++) {
    const response=await fetch("https://api.mainnet-beta.solana.com",{method:"POST",headers:{"content-type":"application/json"},
      body:JSON.stringify({jsonrpc:"2.0",id:1,method,params})});
    if(response.status!==429) {
      assert(response.ok,"HTTP "+response.status);
      const out=await response.json();
      if(!out.error) return out.result;
      if(out.error.code!==429) throw Error(JSON.stringify(out.error));
    }
    await delay(Math.min(1000*2**i,10000));
  }
  throw Error("Rate limit on "+method);
}

function writersBetween(tx, start, end) {
  const writers = [];
  for (let index = start.index + 1; index < end; index++) {
    const instruction = tx.instructions[index];
    const writable = instruction.accounts.some(
      account => tx.keys[account] === start.subject && tx.writable(account)
    );
    if (!writable) continue;
    const program = tx.keys[instruction.program];
    const opcode = instruction.data[0];
    const accounts = instruction.accounts.length;
    // An upper bound on coverage. This identifies wire shapes only. The on-chain
    // interpreter also binds the mint and the earlier transaction prefix.
    const supportedTokenShape = program === token && instruction.data.length === 10 &&
      ((opcode === 12 && accounts >= 4) || ([14, 15].includes(opcode) && accounts >= 3));
    writers.push({index, program, supportedTokenShape});
  }
  return writers;
}

function classify(row) {
  const tx=reader.decode(row);
  reader.verifySignatures(tx);
  assert.equal(reader.signature(tx),row.signature);
  const starts = new Map(), windows=[];
  for(const [i,ix] of tx.instructions.entries()) {
    if(tx.keys[ix.program]!==jupiter) continue;
    const prefix=ix.data.subarray(0,8);
    if(prefix.equals(set) && ix.data.length===8 && ix.accounts.length>=2) {
      const ledger=tx.keys[ix.accounts[0]];
      if(ledgers.includes(ledger)) starts.set(ledger,{index:i, subject:tx.keys[ix.accounts[1]]});
      continue;
    }
    const roles=prefix.equals(route)?[7,2]:prefix.equals(shared)?[10,3]:null;
    if(!roles) continue;
    const ledger=tx.keys[ix.accounts[roles[0]]],start=starts.get(ledger);
    if(!start || tx.keys[ix.accounts[roles[1]]]!==start.subject) continue;
    const writers=writersBetween(tx,start,i);
    windows.push({start:start.index,end:i,subject:start.subject,ledger,writers});
  }
  return windows;
}

// Count shared keys in the complete signed messages. Removing a ledger key
// here is a counterfactual. Jupiter's deployed route still requires its ledger.
function compareLedgerLocks(transactions) {
  const messages = transactions.filter(row => row.windows.length).map(row => {
    const tx = reader.decode(row);
    return {
      signature:row.signature,
      slot:row.slot,
      payer:tx.signers[0],
      ledgers:new Set(row.windows.map(window => window.ledger)),
      keys:new Map(tx.keys.map((address,index) => [address,tx.writable(index)])),
    };
  });
  let sharedLedgerPairs = 0, distinctPayerPairs = 0;
  const ledgerOnly = [];
  for (const [index,left] of messages.entries()) {
    for (const right of messages.slice(index+1)) {
      const shared = [...left.ledgers].filter(ledger => right.ledgers.has(ledger)
        && (left.keys.get(ledger) || right.keys.get(ledger)));
      if (!shared.length) continue;
      sharedLedgerPairs++;
      if (left.payer === right.payer) continue;
      distinctPayerPairs++;
      const otherConflict = [...left.keys].some(([address,writable]) =>
        !shared.includes(address) && right.keys.has(address) && (writable || right.keys.get(address)));
      if (!otherConflict) ledgerOnly.push({ledgers:shared,slots:[left.slot,right.slot],
        signatures:[left.signature,right.signature]});
    }
  }
  return {sharedLedgerPairs,distinctPayerPairs,ledgerOnly};
}

async function main() {
  let report;
  if(mode==="--collect") {
    const genesis=await rpc("getGenesisHash",[]);
    assert.equal(genesis,mainnetGenesis);
    const heads=[], selected=new Set();
    for(const ledger of ledgers) {
      const entries=await rpc("getSignaturesForAddress",[ledger,{limit:6,commitment:"finalized"}]);
      heads.push({ledger,entries:entries.map(({signature,slot,err})=>({signature,slot,err}))});
      for(const e of entries.filter(e=>!e.err).slice(0,3)) selected.add(e.signature);
      await delay(500);
    }
    report={genesis,heads,transactions:[]};
    for(const signature of selected) {
      const tx=await rpc("getTransaction",[signature,{encoding:"base64",maxSupportedTransactionVersion:1,commitment:"finalized"}]);
      assert(tx?.meta && tx.meta.err===null,signature);
      const row={signature,slot:tx.slot,version:tx.version??"legacy",loadedAddresses:tx.meta.loadedAddresses,
        wireBase64:tx.transaction[0]};
      row.windows=classify(row);
      report.transactions.push(row);
      await delay(1500);
    }
    fs.writeFileSync(file,JSON.stringify(report,null,2)+"\n",{flag:"wx"});
  } else if(mode==="--replay") report=JSON.parse(fs.readFileSync(file));
  else throw Error("Expected --collect or --replay");
  assert.equal(report.genesis,mainnetGenesis);
  assert.deepEqual(report.heads.map(h=>h.ledger),ledgers);
  const selectedSlots = new Map();
  for (const {entries} of report.heads) {
    assert(entries.length <= 6);
    assert(entries.every((entry,index) => index === 0 || entries[index-1].slot >= entry.slot));
    for (const entry of entries.filter(entry => !entry.err).slice(0,3)) {
      if (selectedSlots.has(entry.signature)) assert.equal(selectedSlots.get(entry.signature),entry.slot);
      selectedSlots.set(entry.signature,entry.slot);
    }
  }
  assert.deepEqual([...selectedSlots.keys()],report.transactions.map(t=>t.signature));
  for (const row of report.transactions) {
    assert.equal(row.slot,selectedSlots.get(row.signature));
    assert.deepEqual(row.windows,classify(row));
  }
  const windows=report.transactions.flatMap(r=>r.windows);
  console.log(JSON.stringify({transactions:report.transactions.length,matchedWindows:windows.length,
    windowsWithUnknownWriters:windows.filter(w=>w.writers.some(x=>!x.supportedTokenShape)).length,
    windowsWithoutWriters:windows.filter(w=>!w.writers.length).length,
    writerPrograms:[...new Set(windows.flatMap(w=>w.writers.map(x=>x.program)))],
    signedMessageLocks:compareLedgerLocks(report.transactions)},null,2));
}
main().catch(e=>{console.error(e);process.exitCode=1;});
