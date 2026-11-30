// node scripts/replay-settlement-placement.cjs <hopper> <hopper-topology> <npm project> [Kit project]
const assert = require("node:assert/strict");
const {execFileSync} = require("node:child_process");
const {createHash, createPublicKey, verify} = require("node:crypto");
const fs = require("node:fs");
const {createRequire} = require("node:module");
const path = require("node:path");

const [hopper, topology, project, kitProject = project] = process.argv.slice(2).map(p => path.resolve(p));
const deps = createRequire(path.join(project, "package.json"));
const kitDeps = createRequire(path.join(kitProject, "package.json"));
const kit = kitDeps("@solana/kit");
const {fromLegacyTransactionInstruction} = kitDeps("@solana/compat");
const {AddressLookupTableAccount, PublicKey, TransactionInstruction, TransactionMessage, VersionedTransaction} = deps("@solana/web3.js");
const codec = createRequire(deps.resolve("@solana/web3.js"))("bs58");
const tsc = path.join(path.dirname(deps.resolve("typescript/package.json")), "bin/tsc");
const out = fs.mkdtempSync(path.join(project, "placement-"));
const audit = path.resolve(__dirname, "../audit");
const archive = path.join(audit, "settlement-placement-2026-11-29");
const read = file => JSON.parse(fs.readFileSync(file, "utf8"));
const runs = read(path.join(archive, "settlements-localnet.json")).runs;

function client(name, manifest, digest) {
  assert.equal(createHash("sha256").update(fs.readFileSync(manifest)).digest("hex"), digest);
  const dir = path.join(out, name);
  execFileSync(hopper, ["compile", "--emit", "ts", manifest, "--out-dir", dir]);
  execFileSync(process.execPath, [tsc, "--strict", "--target", "ES2020", "--module", "Node16",
    "--skipLibCheck", "--outDir", "js", "index.ts"], {cwd: dir, stdio: "inherit"});
  return require(path.join(dir, "js/index.js"));
}

function signed(archive, label, expectedError = null) {
  const receipt = archive.receipts.find(r => r.label === label);
  assert(receipt, label);
  assert.deepEqual(receipt.error, expectedError, label);
  const wire = VersionedTransaction.deserialize(Buffer.from(receipt.wireBase64, "base64"));
  assert.equal((codec.default ?? codec).encode(wire.signatures[0]), receipt.signature);
  for (const [i, signature] of wire.signatures.entries()) {
    const signer = createPublicKey({type:"spki", format:"der", key:Buffer.concat([
      Buffer.from("302a300506032b6570032100","hex"), wire.message.staticAccountKeys[i].toBuffer()])});
    assert(verify(null, wire.message.serialize(), signer, signature), label);
  }
  return wire;
}

function signedV1(receipt) {
  const bytes = Buffer.from(receipt.wireBase64, "base64");
  const tx = kit.getTransactionDecoder().decode(bytes);
  const message = kit.getCompiledTransactionMessageDecoder().decode(tx.messageBytes);
  assert.equal(message.version, 1);
  assert.deepEqual(Buffer.from(kit.getTransactionEncoder().encode(tx)), bytes);
  const signers = message.staticAccounts.slice(0, message.header.numSignerAccounts);
  for (const [i, address] of signers.entries()) {
    const key = createPublicKey({type:"spki", format:"der", key:Buffer.concat([
      Buffer.from("302a300506032b6570032100","hex"), new PublicKey(address).toBuffer()])});
    assert(verify(null, tx.messageBytes, key, tx.signatures[address]));
    if (i === 0) assert.equal((codec.default ?? codec).encode(tx.signatures[address]), receipt.signature);
  }
  return {message};
}

function fit(windows, layout = "Book", field = "balances", validationWindows, budgets = {}) {
  const input = JSON.stringify({maxPages:2, maxPagesPerTransaction:2, ...budgets, windows, validationWindows});
  return JSON.parse(execFileSync(topology, ["index-fit",layout,field,"16","-"], {input, encoding:"utf8"}));
}

// Project each control from the original signed layout and predict the other two deployments.
const pinned = read(path.resolve(__dirname, "../examples/hopper-record-ledger/settlements.placement.json"));
for (const run of runs) {
  const sdk = client(run.mode, path.join(archive, run.mode+".manifest.json"), run.manifestSha256);
  const program = new PublicKey(run.program);
  const v1 = signedV1(run.receipts.find(r => r.label === "v1 settlement"));
  const control = signed(run, "training 0");
  const [[v1Access], [v0Access]] = sdk.captureRecordWorkload("Book",program,[[v1],[control]]);
  assert.deepEqual(v1Access.writes, v0Access.writes);
  assert.deepEqual(v1Access.reads, v0Access.reads);
  assert.deepEqual(v1Access.writeAccounts.toSorted(), v0Access.writeAccounts.toSorted());
  assert.deepEqual(v1Access.readAccounts.toSorted(), v0Access.readAccounts.toSorted());
  const settle = sdk.createSettleInstruction({fromId:0n,toId:1n,feeId:2n,amount:2n,fee:1n},
    {issuer:new PublicKey(v1Access.writes[0].namespace)},program);
  const rebuilt = kit.compileTransactionMessage({
    version:1, feePayer:{address:v1.message.staticAccounts[0]},
    lifetimeConstraint:{blockhash:v1.message.lifetimeToken,lastValidBlockHeight:0n},
    config:{computeUnitLimit:100_000,loadedAccountsDataSizeLimit:1_000_000},
    instructions:[fromLegacyTransactionInstruction(settle)],
  });
  const encode = kit.getCompiledTransactionMessageEncoder();
  assert.deepEqual(encode.encode(rebuilt),encode.encode(v1.message));
  if (run.mode === "profiled") {
    // The RPC account list is an independent oracle for privileges in a mainnet v1 swap.
    const swap = read(path.join(archive, "mainnet-v1-swap.json"));
    const publicTx = signedV1(swap);
    assert.deepEqual(sdk.scheduleTransactions([publicTx,publicTx]).batches,[[0],[1]]);
    const programs = publicTx.message.instructionHeaders.map(h => new PublicKey(publicTx.message.staticAccounts[h.programAccountIndex]));
    const [, [fixed]] = sdk.captureRecordWorkload("Book",program,[[v1],[publicTx]],{fixedPrograms:programs});
    assert.deepEqual(fixed.writeAccounts, swap.accountKeys.filter(k => k.writable).map(k => k.pubkey));
    assert.deepEqual(fixed.readAccounts, swap.accountKeys.filter(k => !k.writable).map(k => k.pubkey));
    for (const i of [2,4,6]) assert(fixed.writeAccounts.includes(swap.swap.accounts[i]));
    assert.throws(() => sdk.captureRecordWorkload("Book", program,
      [[{message:{...v1.message,numInstructions:0}}]]), /header/);
    assert.throws(() => sdk.captureRecordWorkload("Book", program,
      [[{...v1,lookup:{addressLookupTableAccounts:[]}}]]), /lookup/);
  }
  for (const {label} of run.windows) {
    const pair = [signed(run, label+" 0"), signed(run, label+" 1")];
    const windows = sdk.captureRecordWorkload("Book", program, [pair]);
    const report = fit(windows);
    for (const other of runs) {
      const observed = other.windows.find(w => w.label === label);
      const candidate = report.candidates.find(c => c.pageMask === other.mask);
      assert.equal(candidate.conflictingPairs, Number(observed.conflictingKeys.length > 0));
      assert.equal(candidate.pageReferences, observed.pageReferences.reduce((a,b) => a+b));
    }
    if (label === "training" || label === "held out") {
      assert.deepEqual(report.placement, pinned);
      assert.equal(report.unavoidablePairs, 0);
    } else if (label === "shifted") {
      assert.equal(report.placement.pageMask, 1);
      assert.equal(report.unavoidablePairs, 0);
      const training = sdk.captureRecordWorkload("Book", program,
        [[signed(run, "training 0"), signed(run, "training 1")]]);
      const frozen = fit(training, "Book", "balances", windows);
      assert.deepEqual(frozen.placement, pinned);
      assert.equal(frozen.validation.conflictingPairs, 1);
      assert.equal(frozen.validation.pageReferences, 4);
    } else {
      assert.equal(report.unavoidablePairs, 1);
    }
    if (label === "training" && run.mode === "linear") {
      // Re-encode the same instructions with an address table, including its writable entry.
      const tx = TransactionMessage.decompile(pair[0].message);
      const [ix] = tx.instructions;
      const table = new AddressLookupTableAccount({key:program, state:{
        deactivationSlot:0xffffffffffffffffn, lastExtendedSlot:0, lastExtendedSlotStartIndex:0,
        addresses:ix.keys.filter(k => !k.isSigner).map(k => k.pubkey),
      }});
      const message = tx.compileToV0Message([table]);
      assert.equal(message.addressTableLookups.length, 1);
      assert.throws(() => sdk.captureRecordWorkload("Book", program, [[{message}]]));
      const lookup = {addressLookupTableAccounts:[table]};
      assert.throws(() => sdk.scheduleTransactions([{message}]));
      assert.deepEqual(sdk.scheduleTransactions([{message,lookup}, pair[0]]).batches,[[0],[1]]);
      assert.deepEqual(sdk.captureRecordWorkload("Book", program, [[{message, lookup}]]), [[windows[0][0]]]);
      assert.deepEqual(sdk.captureRecordWorkload("Book", program, [[{message:tx.compileToLegacyMessage()}]]), [[windows[0][0]]]);
      assert.throws(() => sdk.captureRecordWorkload("Book", program, [[signed(run, "open pages")]]));
    }
  }
}

// Recover the irregular layout from each independently deployed program's signed messages.
const groupedDir = path.join(audit, "grouped-placement-2026-11-29");
const groupedRuns = read(path.join(groupedDir, "settlements-localnet.json")).runs;
const groupedPlan = read(path.resolve(__dirname, "../examples/hopper-record-ledger/grouped.placement.json"));
for (const run of groupedRuns) {
  const manifest = path.join(groupedDir, run.mode+".manifest.json");
  const sdk = client("grouped-"+run.mode, manifest, run.manifestSha256);
  const program = new PublicKey(run.program);
  const capture = label => sdk.captureRecordWorkload("Book", program,
    [[signed(run, label+" 0"), signed(run, label+" 1")]]);
  const training = capture("training");
  const held = capture("held out");
  const strict = fit(training, "Book", "balances", held, {maxPagesPerTransaction:1, maxAdditionalConflicts:0});
  assert.deepEqual(strict.placement, groupedPlan);
  assert.equal(strict.validation.withinBudget, true);
  assert.equal(strict.validation.conflictingPairs, 0);
  assert.equal(strict.validation.pageReferences, 2);
  const [[v1]] = sdk.captureRecordWorkload("Book", program, [[signedV1(run.receipts.find(r => r.label === "v1 settlement"))]]);
  assert.deepEqual(v1.writes, training[0][0].writes);
  const ns = new PublicKey(v1.writes[0].namespace);
  for (const id of [0n, 3n, 19n, (1n << 53n) + 7n, (1n << 64n) - 1n]) {
    const route = sdk.resolveIndexedRecord("Book", program, ns, id);
    const external = JSON.parse(execFileSync(topology, ["index-route",manifest,"Book",run.program,ns.toBase58(),String(id)]));
    assert.deepEqual(external, {...route, number:String(route.number), page:route.page.toBase58()});
    assert.equal(sdk.indexedRecordId("Book",route.number,route.slot),id);
    assert.deepEqual(sdk.decodeIndexedRun("Book",program,ns,route.page,route.number,[route.slot,route.slot],slot=>slot),[id,id]);
  }
  for (const {label} of run.windows) {
    const window = capture(label);
    const score = fit(training, "Book", "balances", window);
    assert.equal(score.validation.unavoidablePairs, Number(label.startsWith("shared")));
    for (const other of groupedRuns) {
      const observed = other.windows.find(w => w.label === label);
      const cost = other.mode === "grouped" ? score.validation :
        fit(window).candidates.find(c => c.pageMask === other.mask);
      assert.equal(cost.conflictingPairs, Number(observed.conflictingKeys.length > 0));
      assert.equal(cost.pageReferences, observed.pageReferences.reduce((a,b) => a+b));
    }
  }
}

// Identical program and page addresses isolate the two implementations of the same bit table.
const word = groupedRuns.find(r => r.mode === "grouped");
const byte = read(path.join(groupedDir, "byte-routing-localnet.json")).runs.find(r => r.mode === "grouped");
for (const key of ["program","layoutId","manifestSha256","windows","state"]) assert.deepEqual(byte[key], word[key]);
assert.notEqual(byte.elfSha256, word.elfSha256);
assert.deepEqual(byte.receipts.map(r => r.label), word.receipts.map(r => r.label));
for (const [i, old] of byte.receipts.entries()) {
  const current = word.receipts[i];
  assert.deepEqual(old.error, current.error);
  if (old.label === "v1 settlement") {
    const before = signedV1(old).message;
    const after = signedV1(current).message;
    assert.deepEqual({...before, lifetimeToken:after.lifetimeToken}, after);
  } else {
    const before = signed(byte,old.label,old.error).message;
    const after = signed(word,old.label,old.error).message;
    before.recentBlockhash = after.recentBlockhash;
    assert.deepEqual(before.serialize(), after.serialize());
  }
  assert(current.cu < old.cu, old.label);
}

// Recover two different ordered layouts from the same five logical credits.
const orderedRuns = read(path.join(audit, "bubblegum-workload-2026-11-29", "ordered-localnet.json")).runs;
assert.deepEqual(orderedRuns.map(run => run.mode), ["linear","two-lane"]);
for (const run of orderedRuns) {
  const sdk = client("ordered-"+run.mode, path.join(groupedDir,run.mode+".manifest.json"),run.manifestSha256);
  const transactions = Array.from({length:5},(_,i)=>signed(run,"ordered "+i));
  const result = sdk.scheduleTransactions(transactions);
  assert.deepEqual(result,run.schedule);
  const program = new PublicKey(run.program);
  const windows = sdk.captureRecordWorkload("Book",program,[transactions]);
  for (const [objective,mode,mask,pairs] of [["conflictingPairs","two-lane",1,5],["dependencyDepth","linear",0,6]]) {
    const report = fit(windows, "Book", "balances", undefined, {objective,maxAdditionalDepth:2});
    const candidate = report.candidates.find(c=>c.pageMask===mask);
    const expected = orderedRuns.find(r=>r.mode===mode).schedule;
    assert.equal(report.placement.pageMask,mask);
    assert.equal(candidate.conflictingPairs,pairs);
    assert.deepEqual(report.dependencyPaths[0].placedBatches,expected.batches);
    assert.equal(report.dependencyPaths[0].logicalPath.length,2);
    assert.equal(report.dependencyPaths[0].placedPath.length,expected.criticalPath.length);
  }
  const v1 = signedV1(run.receipts.find(r=>r.label==="v1 settlement"));
  assert.deepEqual(sdk.scheduleTransactions([v1,v1]).batches,[[0],[1]]);
  const legacy = TransactionMessage.decompile(transactions[0].message).compileToLegacyMessage();
  assert.deepEqual(sdk.scheduleTransactions([{message:legacy},transactions[0]]).batches,[[0],[1]]);
  assert.deepEqual(sdk.scheduleTransactions([]),{batches:[],criticalPath:[]});
}

// The published devnet settlements use the same payer and debit the same source.
const devnet = path.join(audit, "named-records-2026-11-29");
const publicRun = read(path.join(devnet, "ledger-devnet.json"));
const publicSdk = client("devnet", path.join(devnet, "ledger-four.manifest.json"), publicRun.identity.manifestSha256);
const publicProgram = new PublicKey(publicRun.identity.program);
const publicMessages = [1,2,3].map(n => signed({receipts:publicRun.steps}, "settle-"+n+"-pages"));
const publicWindow = publicSdk.captureRecordWorkload("Book", publicProgram, [publicMessages]);
const publicFit = fit(publicWindow);
assert.equal(publicFit.unavoidablePairs, 3);
assert(publicFit.candidates.every(candidate => candidate.conflictingPairs === 3));
assert.equal(publicFit.candidates.find(c => c.pageMask === 3).pageReferences, 6);
assert.equal(publicFit.placement.pageMask, 0);

// Capture an atomic SPL transfer and checkpoint. The token accounts stay in the workload.
const checkpoint = path.join(audit, "balance-checkpoint-2026-11-29");
const captureRun = read(path.join(checkpoint, "associated-localnet.json"));
const captureSdk = client("checkpoint", path.join(checkpoint, "manifest.json"), captureRun.manifestSha256);
const [captureProgram, token] = captureRun.programs.map(p => new PublicKey(p.address));
const transfer = signed(captureRun, "transfer 15 then capture 25");
assert.throws(() => captureSdk.captureRecordWorkload("Checkpoints", captureProgram, [[transfer]]));
const [[capture]] = captureSdk.captureRecordWorkload("Checkpoints", captureProgram, [[transfer]], {fixedPrograms:[token]});
const [tokenIx] = TransactionMessage.decompile(transfer.message).instructions;
assert(tokenIx.programId.equals(token));
assert.equal(capture.writes.length, 1);
assert(capture.readAccounts.includes(token.toBase58()));
for (const meta of tokenIx.keys) {
  assert((meta.isWritable ? capture.writeAccounts : capture.readAccounts).includes(meta.pubkey.toBase58()));
}

// A consumer of two catalogs can fit one producer independently, retaining the other's page.
const quotes = path.join(audit, "record-producers-2026-11-29");
const quoteRun = read(path.join(quotes, "specialized-localnet.json"));
const quoteSdk = client("quote", path.join(quotes, "consumer-manifest.json"), quoteRun.manifestSha256);
const [prices, shipping, consumer] = quoteRun.programs.map(p => new PublicKey(p.key));
const quotePair = [signed(quoteRun, "quote for buyer 0"), signed(quoteRun, "quote for buyer 1")];
assert.deepEqual(quoteSdk.scheduleTransactions(quotePair).batches,[[0,1]]);
const catalogs = quoteSdk.captureRecordWorkload("Catalog", consumer, [quotePair], {ownerProgram:prices});
assert.equal(fit(catalogs, "Catalog", "prices").unavoidablePairs, 0);
for (const [i, row] of catalogs[0].entries()) {
  const [ix] = TransactionMessage.decompile(quotePair[i].message).instructions;
  const {recordBorrows} = quoteSdk.describeInstructionCalls(ix, consumer);
  const price = recordBorrows.find(r => r.ownerProgram.equals(prices));
  assert.deepEqual(row.reads, [{namespace:price.namespace.toBase58(), id:price.id.toString()}]);
  assert.equal(row.writes.length, 0);
  assert(row.readAccounts.includes(recordBorrows.find(r => r.ownerProgram.equals(shipping)).page.toBase58()));
  assert(row.writeAccounts.includes(recordBorrows.find(r => r.ownerProgram.equals(consumer)).page.toBase58()));
}
// A signature can carry a wider privilege than the Rust borrow. Refuse to discard it.
const altered = TransactionMessage.decompile(quotePair[0].message);
const [ix] = altered.instructions;
const [price] = quoteSdk.describeInstructionCalls(ix, consumer).recordBorrows;
ix.keys.find(k => k.pubkey.equals(price.page)).isWritable = true;
assert.throws(() => quoteSdk.captureRecordWorkload("Catalog", consumer,
  [[{message:altered.compileToV0Message()}]], {ownerProgram:prices}), /Page grant/);
const identityArchive = path.join(audit, "address-namespace-2026-11-29");
const identityRuns = ["control","wire"].map(mode => read(path.join(identityArchive,mode+"-localnet.json")));
assert.deepEqual(identityRuns[0].accounts, identityRuns[1].accounts);
assert.deepEqual(identityRuns[0].programs.slice(0,2), identityRuns[1].programs.slice(0,2));
assert.equal(identityRuns[0].programs[2].key, identityRuns[1].programs[2].key);
assert.equal(identityRuns[0].namespaceTraffic.shop, identityRuns[1].namespaceTraffic.shop);
for (const [i,run] of identityRuns.entries()) {
  const sdk = i ? client("namespace",path.join(identityArchive,"wire-manifest.json"),run.manifestSha256) : quoteSdk;
  if (!i) assert.equal(run.manifestSha256,quoteRun.manifestSha256);
  const program = new PublicKey(run.programs[2].key), shop = new PublicKey(run.namespaceTraffic.shop);
  const quote = signed(run,"quote for buyer 0");
  const payment = signed(run,"independent shop payment"), update = signed(run,"independent price publication");
  const [ix] = TransactionMessage.decompile(quote.message).instructions;
  const [price,shipping,order] = sdk.describeInstructionCalls(ix,program).recordBorrows;
  assert(price.namespace.equals(shop) && shipping.namespace.equals(shop));
  assert.deepEqual([price,shipping,order].map(r => r.ownerProgram.toBase58()),run.programs.map(p => p.key));
  assert.deepEqual([price,shipping,order].map(r => r.page.toBase58()),run.accounts.slice(0,3).map(a => a.key));
  assert.deepEqual([price.writable,shipping.writable,order.writable],[false,false,true]);
  assert(payment.message.staticAccountKeys[0].equals(shop) && update.message.staticAccountKeys[0].equals(shop));
  assert.equal(quote.message.staticAccountKeys.some(k => k.equals(shop)),!i);
  assert.deepEqual(sdk.scheduleTransactions([quote,payment]).batches,i ? [[0,1]] : [[0],[1]]);
  assert.deepEqual(sdk.scheduleTransactions([quote,update]).batches,[[0],[1]]);
  const rows = sdk.captureRecordWorkload("Catalog",program,[[quote]],{ownerProgram:price.ownerProgram})[0];
  assert.deepEqual(rows[0].reads,[{namespace:shop.toBase58(),id:"3"}]);
  assert.equal(rows[0].readAccounts.includes(shop.toBase58()),!i);
  const atomic = signed(run,"publish 11 then quote at 35");
  assert.equal(quote.serialize().length,i ? 340 : 341);
  assert.equal(atomic.serialize().length,i ? 486 : 455);
  const grants = atomic.message.staticAccountKeys;
  const shopIndex = grants.findIndex(k => k.equals(shop));
  assert(shopIndex >= 0 && atomic.message.isAccountSigner(shopIndex));
  assert.equal(atomic.message.isAccountWritable(shopIndex),false);
  assert(atomic.message.isAccountWritable(grants.findIndex(k => k.equals(price.page))));
  const composed = TransactionMessage.decompile(quote.message);
  const [transfer] = TransactionMessage.decompile(payment.message).instructions;
  composed.instructions.push(transfer);
  const [[combinedRow]] = sdk.captureRecordWorkload("Catalog",program,[[{message:composed.compileToV0Message()}]],{
    ownerProgram:price.ownerProgram, fixedPrograms:[transfer.programId],
  });
  assert(combinedRow.writeAccounts.includes(shop.toBase58()));
  if (i) {
    assert.deepEqual(ix.data.subarray(1,33),shop.toBuffer());
    const wrong = signed(run,"different namespace with authentic original pages",{InstructionError:[0,"InvalidSeeds"]});
    const [badIx] = TransactionMessage.decompile(wrong.message).instructions;
    assert.deepEqual(badIx.keys,ix.keys);
    assert.throws(() => sdk.describeInstructionCalls(badIx,program));
  }
}
const formDir = path.join(audit,"account-key-arguments-2026-11-29");
const formRun = read(path.join(formDir,"localnet.json"));
const formSdk = client("key-forms",path.join(formDir,"manifest.json"),formRun.manifestSha256);
const formProgram = new PublicKey(formRun.programs[2].key);
for (const receipt of formRun.receipts) {
  if (receipt.version === 1) signedV1(receipt);
  else signed(formRun,receipt.label,receipt.error);
}
const packet = formRun.packedBatch;
const long = VersionedTransaction.deserialize(Buffer.from(packet.canonicalWireBase64,"base64"));
const longSig = (codec.default ?? codec).encode(long.signatures[0]);
signed({receipts:[{label:"oversized",signature:longSig,error:null,wireBase64:packet.canonicalWireBase64}]},"oversized");
const short = signed(formRun,"one publication and distinct orders fit the packet");
assert.equal(long.serialize().length,packet.canonicalBytes);
assert.equal(short.serialize().length,packet.packedBytes);
assert(packet.canonicalBytes > 1232 && packet.packedBytes <= 1232);
assert.match(packet.rpcError,/too large/);
const before = TransactionMessage.decompile(long.message);
const after = TransactionMessage.decompile(short.message);
const packedIxs = formSdk.packAddressArguments(formProgram,before.payerKey,before.instructions);
const rebuild = ixs => new TransactionMessage({...before,instructions:ixs});
assert.deepEqual(rebuild(packedIxs).compileToV0Message().serialize(),short.message.serialize());
const measureV0 = ixs => new VersionedTransaction(rebuild(ixs).compileToV0Message()).serialize().length;
const fittedPlan = formSdk.fitAddressArguments(formProgram,before.payerKey,before.instructions,1232,measureV0);
assert.equal(fittedPlan.originalBytes,packet.canonicalBytes);
assert.deepEqual(fittedPlan.packedIndices,[1]);
const v0FittedTx = signed(formRun,"budget-fitted eleven orders v0");
const rebuiltV0 = new TransactionMessage({...before,recentBlockhash:v0FittedTx.message.recentBlockhash,
  instructions:fittedPlan.instructions}).compileToV0Message();
assert.deepEqual(rebuiltV0.serialize(),v0FittedTx.message.serialize());
assert.equal(v0FittedTx.serialize().length,fittedPlan.bytes);
const impossible = formSdk.fitAddressArguments(formProgram,before.payerKey,before.instructions,packet.packedBytes-1,measureV0);
assert.equal(impossible.fits,false);
assert.equal(impossible.bytes,packet.packedBytes);
assert.equal(measureV0(before.instructions),packet.canonicalBytes);
assert.throws(()=>formSdk.fitAddressArguments(formProgram,before.payerKey,before.instructions,1232,()=>NaN),/wire size/);
const unpacked = after.instructions.map(ix => ix.programId.equals(formProgram) ? formSdk.unpackAddressArgument(ix,formProgram) : ix);
assert.deepEqual(rebuild(unpacked).compileToV0Message().serialize(),long.message.serialize());
const expectedPage = Buffer.alloc(144);
Buffer.from(formRun.accounts[2].dataHex,"hex").copy(expectedPage,0,0,16);
const ordersInBatch = new Set();
for (const [i,ix] of after.instructions.slice(1).entries()) {
  const [unit,shipping,total] = formSdk.describeInstructionCalls(ix,formProgram).recordBorrows;
  assert.deepEqual([unit.ownerProgram.toBase58(),shipping.ownerProgram.toBase58()],formRun.programs.slice(0,2).map(p=>p.key));
  assert.equal(total.page.toBase58(),packet.page);
  assert.equal(total.id.toString(),packet.ids[i]);
  assert.equal(Number(total.id % 16n),i);
  assert(total.writable && !ordersInBatch.has(packet.ids[i]));
  ordersInBatch.add(packet.ids[i]);
  expectedPage.writeBigUInt64LE(BigInt(11*(i+1)+2),16+i*8);
}
assert.equal(expectedPage.toString("hex"),packet.dataHex);
const rollback = signed(formRun,"last order refuses and rolls back publication and earlier orders",
  {InstructionError:[ordersInBatch.size,"InvalidArgument"]});
assert.equal(rollback.message.compiledInstructions.length,ordersInBatch.size+1);

// Compare compiled grants across message formats. The validator receipts above use v0 with static keys.
const table = new AddressLookupTableAccount({key:PublicKey.unique(),state:{
  deactivationSlot:0xffffffffffffffffn,lastExtendedSlot:0,lastExtendedSlotStartIndex:0,
  addresses:formRun.accounts.map(a=>new PublicKey(a.key)).concat(new PublicKey(packet.page)),
}});
function physical(m,lookup) {
  const keys = m.version === 0 ? m.getAccountKeys({addressLookupTableAccounts:lookup}) : m.getAccountKeys();
  return Array.from({length:keys.length},(_,i)=>[keys.get(i).toBase58(),m.isAccountSigner(i),m.isAccountWritable(i)]).sort();
}
for (const lookup of [undefined,[table]]) {
  const versions = [before.instructions,packedIxs].map(ixs => lookup
    ? rebuild(ixs).compileToV0Message(lookup) : rebuild(ixs).compileToLegacyMessage());
  assert.deepEqual(physical(versions[0],lookup),physical(versions[1],lookup));
  if (lookup) assert(versions[1].addressTableLookups.length);
}
const kitMessages = [before.instructions,packedIxs].map(ixs => kit.compileTransactionMessage({
  version:1,feePayer:{address:before.payerKey.toBase58()},
  lifetimeConstraint:{blockhash:before.recentBlockhash,lastValidBlockHeight:0n},
  config:{computeUnitLimit:100_000,loadedAccountsDataSizeLimit:1_000_000},instructions:ixs.map(ix=>fromLegacyTransactionInstruction(ix)),
}));
for (const m of kitMessages) {
  const [[row]] = formSdk.captureRecordWorkload("Orders",formProgram,[[{message:m}]],{fixedPrograms:[before.instructions[0].programId]});
  assert.deepEqual(row.writes.map(r=>r.id),packet.ids);
}
const v1 = packet.v1;
const v1Receipt = (label,error=null) => {
  const r = formRun.receipts.find(r=>r.label===label);
  assert.equal(r.version,1);
  assert.deepEqual(r.error,error);
  return r;
};
function reconstructV1(receipt, ixs) {
  const {message} = signedV1(receipt);
  const rebuilt = kit.compileTransactionMessage({version:1,feePayer:{address:before.payerKey.toBase58()},
    lifetimeConstraint:{blockhash:message.lifetimeToken,lastValidBlockHeight:0n},
    config:{computeUnitLimit:400_000,loadedAccountsDataSizeLimit:1_000_000},
    instructions:ixs.map(ix=>fromLegacyTransactionInstruction(ix))});
  assert.deepEqual(Buffer.from(kit.getCompiledTransactionMessageEncoder().encode(rebuilt)),
    Buffer.from(kit.getTransactionDecoder().decode(Buffer.from(receipt.wireBase64,"base64")).messageBytes));
  return message;
}
reconstructV1(v1Receipt("ordinary eleven orders v1"),before.instructions);
reconstructV1(v1Receipt("packed eleven orders v1"),packedIxs);
const shop = new PublicKey(formRun.namespaceTraffic.shop);
const pages = new Map(), large = [before.instructions[0]];
const failedPublication = TransactionMessage.decompile(rollback.message).instructions[0];
const refused = [failedPublication];
assert.equal(v1.ids.length,47);
assert.equal(new Set(v1.ids).size,47);
for (const [i,id] of v1.ids.map(BigInt).entries()) {
  const args = {shop,item:3n,zone:3n,orderId:id,quantity:i+1,limit:1000n};
  const order = arguments_ => formSdk.createQuoteInstruction(arguments_,{buyer:before.payerKey},formProgram);
  large.push(order(args));
  refused.push(order({...args,limit:i===v1.ids.length-1 ? 1n : args.limit}));
  const slot = Number(id%16n), number = Number((id>>4n)^(id&3n));
  assert.equal(number,20+Math.floor(i/16));
  assert.equal(slot,i%16);
  const page = formSdk.resolveIndexedRecord("Orders",formProgram,before.payerKey,id).page.toBase58();
  if (!pages.has(page)) {
    const data = Buffer.alloc(144);
    expectedPage.copy(data,0,0,16);
    pages.set(page,data);
  }
  pages.get(page).writeBigUInt64LE(BigInt(11*(i+1)+2),16+slot*8);
}
assert.equal(pages.size,3);
assert.deepEqual([...pages].map(([key,data])=>({key,dataHex:data.toString("hex")})),v1.pages);
const resetOrders = [before.instructions[0],...v1.ids.map(id=>formSdk.createQuoteInstruction(
  {shop,item:3n,zone:3n,orderId:BigInt(id),quantity:0,limit:1000n},{buyer:before.payerKey},formProgram))];
reconstructV1(v1Receipt("reset all 47 totals to shipping v1"),formSdk.packAddressArguments(formProgram,before.payerKey,resetOrders));
const digest = data=>createHash("sha256").update(data).digest("hex");
const fullHashes = [...pages.values()].map(digest);
const resetHashes = [...pages.values()].map(data=>{
  const reset = Buffer.from(data);
  for (let pos=16;pos<reset.length;pos+=8) if (reset.readBigUInt64LE(pos)) reset.writeBigUInt64LE(2n,pos);
  return digest(reset);
});
assert.deepEqual(v1.pageHashes,{fullyPacked:fullHashes,reset:resetHashes,fitted:fullHashes});
const oversizedV1 = {signature:v1.canonicalSignature,wireBase64:v1.canonicalWireBase64};
const fittedV1 = v1Receipt("packed 47 orders v1");
assert.equal(Buffer.from(oversizedV1.wireBase64,"base64").length,v1.canonicalBytes);
assert.equal(Buffer.from(fittedV1.wireBase64,"base64").length,v1.packedBytes);
assert(v1.canonicalBytes>4096 && v1.packedBytes<=4096);
assert.match(v1.rpcError,/too large.*4096/);
const originalV1 = reconstructV1(oversizedV1,large);
const packedV1 = reconstructV1(fittedV1,formSdk.packAddressArguments(formProgram,before.payerKey,large));
const sizeV1 = ixs => kit.getTransactionMessageSize({version:1,feePayer:{address:before.payerKey.toBase58()},
  lifetimeConstraint:{blockhash:originalV1.lifetimeToken,lastValidBlockHeight:0n},
  config:{computeUnitLimit:400_000,loadedAccountsDataSizeLimit:1_000_000},
  instructions:ixs.map(ix=>fromLegacyTransactionInstruction(ix))});
assert.deepEqual(formSdk.fitAddressArguments(formProgram,before.payerKey,before.instructions,4096,sizeV1).packedIndices,[]);
const fitLarge = formSdk.fitAddressArguments(formProgram,before.payerKey,large,4096,sizeV1);
assert.deepEqual(fitLarge.packedIndices,[1]);
const mixedReceipt = v1Receipt("budget-fitted 47 orders v1");
assert.equal(Buffer.from(mixedReceipt.wireBase64,"base64").length,fitLarge.bytes);
const mixedV1 = reconstructV1(mixedReceipt,fitLarge.instructions);
assert.deepEqual(mixedV1.staticAccounts,packedV1.staticAccounts);
assert.deepEqual(mixedV1.header,packedV1.header);
assert.deepEqual(originalV1.header,packedV1.header);
assert.deepEqual(originalV1.staticAccounts,packedV1.staticAccounts);
assert.equal(originalV1.lifetimeToken,packedV1.lifetimeToken);
for (const m of [originalV1,mixedV1,packedV1]) {
  const [[row]] = formSdk.captureRecordWorkload("Orders",formProgram,[[{message:m}]],{fixedPrograms:[large[0].programId]});
  assert.deepEqual(row.writes.map(r=>BigInt(r.id)).sort((a,b)=>Number(a-b)),v1.ids.map(BigInt).sort((a,b)=>Number(a-b)));
}
reconstructV1(v1Receipt("last of 47 refuses v1",{InstructionError:[47,"InvalidArgument"]}),
  formSdk.packAddressArguments(formProgram,before.payerKey,refused));
const runDir=path.join(audit,"indexed-page-runs-2026-11-29");
const runReport=read(path.join(runDir,"localnet.json")), runManifest=path.join(runDir,"manifest.json");
require("./replay-indexed-page-runs.cjs")({run:runReport,manifest:read(runManifest),phoenix:read(path.join(runDir,"phoenix-mainnet.json")),
  sdk:client("page-runs",runManifest,runReport.manifestSha256),PublicKey,TransactionInstruction,signed,signedV1,kit,fromLegacyTransactionInstruction});
const streamDir=path.join(audit,"account-streams-2026-11-29"), streamReport=read(path.join(streamDir,"localnet.json"));
const streamManifest=path.join(streamDir,"manifest.json");
require("./replay-account-streams.cjs")({run:streamReport,manifest:read(streamManifest),
  sdk:client("account-streams",streamManifest,streamReport.manifestSha256),PublicKey,signed,signedV1});
console.log("Verified account streams, token budgets, page runs, signed account-key forms and transaction grants.");
