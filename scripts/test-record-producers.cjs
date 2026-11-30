// node scripts/test-record-producers.cjs <publisher SDK index.js> <consumer SDK index.js> <build> [--identity-check [Kit project]]
// build/{publisher,consumer} contain hopper_record_quote.so; consumer also contains manifest.json.
const assert = require("node:assert/strict");
const {spawn} = require("node:child_process");
const {createHash} = require("node:crypto");
const fs = require("node:fs");
const {createRequire} = require("node:module");
const os = require("node:os");
const path = require("node:path");
const {setTimeout: delay} = require("node:timers/promises");
const {draftV1,signedV1,landV1Wire} = require("./record-v1.cjs");
const [pubSdk, consumerSdk, build] = process.argv.slice(2).map(p => path.resolve(p));
const identityCheck = process.argv[5] === "--identity-check";
const publisher = require(pubSdk), consumer = require(consumerSdk);
const {Connection, Keypair, PublicKey, SystemProgram, TransactionMessage, VersionedTransaction} =
  createRequire(consumerSdk)("@solana/web3.js");
const manifestBytes = fs.readFileSync(path.join(build, "consumer/manifest.json"));
const manifest = JSON.parse(manifestBytes);
const hash = data => createHash("sha256").update(data).digest("hex");
const key = name => new PublicKey(createHash("sha256").update("hopper local test catalog producer " + name).digest());
// Optional reproducible accounts for comparing compiler builds on isolated local ledgers.
function localKey(role) {
  const seed = process.env.HOPPER_PRODUCER_FIXTURE_SEED;
  return seed ? Keypair.fromSeed(createHash("sha256").update("hopper local fixture\0"+seed+"\0"+role).digest()) : Keypair.generate();
}
const producers = [key("unit"), key("shipping")], executor = localKey("consumer").publicKey;
const shop = localKey("shop"), buyers = [localKey("buyer-a"), localKey("buyer-b")];
const systemProgram = SystemProgram.programId;
const packedForms = manifest.sourceCalls.schema === "hopper.source-calls.v5";
const addressOperand = packedForms || manifest.sourceCalls.schema === "hopper.source-calls.v4";
const fixedRoles = addressOperand ? 1 : 2;
const tail = ix => ix.keys.slice(fixedRoles);
function quote(buyer, item = 3n, limit = 100n, namespace = shop.publicKey, orderId = 8n, quantity = 3) {
  const args = {item, zone:3n, orderId, quantity, limit};
  if (addressOperand) args.shop = namespace;
  const accounts = addressOperand ? {buyer:buyer.publicKey} : {shop:namespace, buyer:buyer.publicKey};
  const ix = consumer.createQuoteWithRecords(args, accounts, executor);
  if (identityCheck) assert.deepEqual(consumer.createQuoteInstruction(args, accounts, executor), ix);
  return ix;
}
const publish = (p, amount) => publisher.createPublishPriceWithRecords({item:3n, amount}, {shop:shop.publicKey}, producers[p]);
const catalog = (producer, id) => publisher.resolveIndexedRecord("Catalog", producer, shop.publicKey, id).page;
const catalogs = producers.map(p => catalog(p, 3n));
const orders = buyers.map(b => consumer.resolveIndexedRecord("Orders", executor, b.publicKey, 8n).page);
const instructions = buyers.map(b => quote(b));
assert(["hopper.source-calls.v3","hopper.source-calls.v4","hopper.source-calls.v5"].includes(manifest.sourceCalls.schema));
assert(!catalogs[0].equals(catalogs[1]));
for (const [i, ix] of instructions.entries()) {
  assert.deepEqual(tail(ix).map(m => [m.pubkey.toBase58(), m.isWritable]),
    [...catalogs.map(p => [p.toBase58(), false]), [orders[i].toBase58(), true]]);
  assert.deepEqual(consumer.describeInstructionCalls(ix, executor).recordBorrows.map(r => r.ownerProgram.toBase58()),
    [...producers,executor].map(p => p.toBase58()));
}
assert.throws(() => consumer.planRecordAccess(executor, [["Catalog",shop.publicKey,3n,true,producers[0]]]), /shared access/);
assert.throws(() => consumer.planRecordAccess(executor, [
  ["Catalog",shop.publicKey,3n,false], ["Catalog",shop.publicKey,3n,false,executor],
]), /Repeated physical page/);

function state(layoutName, slot, value) {
  const layout = manifest.layouts.find(l => l.name === layoutName);
  const bytes = Buffer.alloc(layout.totalSize);
  bytes[0] = layout.disc;
  bytes[1] = layout.version;
  Buffer.from(layout.layoutId, "hex").copy(bytes,4);
  bytes.writeUInt32LE(1,12);
  const field = layout.fields[0];
  if (layoutName === "Catalog") bytes.writeUInt32LE(value,field.offset + 4*slot);
  else bytes.writeBigUInt64LE(BigInt(value),field.offset + 8*slot);
  return bytes;
}

async function run() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hopper-producers-"));
  const port = Number(process.env.HOPPER_QUOTE_RPC_PORT ?? 18999);
  assert(Number.isInteger(port) && port >= 1024 && port <= 65474);
  const args = ["--log","--ledger",path.join(dir,"ledger"),"--bind-address","127.0.0.1","--rpc-port",String(port),
    "--faucet-port",String(port+11),"--gossip-port",String(port+12),"--dynamic-port-range",(port+13)+"-"+(port+61)];
  const programs = [...producers, executor];
  const artifacts = programs.map((_,i) => path.join(build,i < 2 ? "publisher" : "consumer","hopper_record_quote.so"));
  programs.forEach((p,i) => args.push("--bpf-program",p.toBase58(),artifacts[i]));
  function genesis(pubkey, owner, bytes) {
    const file = path.join(dir,pubkey.toBase58()+".json");
    fs.writeFileSync(file,JSON.stringify({pubkey, account:{owner, executable:false, lamports:50_000_000,
      rentEpoch:0, data:[bytes.toString("base64"),"base64"]}}));
    args.push("--account",pubkey.toBase58(),file);
  }
  for (const account of [shop,...buyers]) genesis(account.publicKey,systemProgram,Buffer.alloc(0));
  const wrongOwner = catalog(producers[0],35n), wrongLayout = catalog(producers[0],51n);
  genesis(wrongOwner,producers[1],state("Catalog",3,7));
  const damaged = state("Catalog",3,7);
  damaged[4] ^= 1;
  genesis(wrongLayout,producers[0],damaged);
  const swapped = quote(buyers[0]);
  [swapped.keys[fixedRoles],swapped.keys[fixedRoles+1]] = [swapped.keys[fixedRoles+1],swapped.keys[fixedRoles]];
  assert.throws(() => consumer.describeInstructionCalls(swapped,executor));
  const rpc = new Connection("http://127.0.0.1:"+port,"confirmed");
  const logPath = path.join(dir,"validator.log"), log = fs.openSync(logPath,"w");
  const child = spawn(process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator",args,
    {cwd:dir,stdio:["ignore",log,log],windowsHide:true});
  const ended = new Promise(resolve => { child.once("exit",resolve); child.once("error",resolve); });
  try {
    let ready = false;
    for (let i=0; i<90 && child.exitCode === null && !ready; i++) {
      try { ready = (await rpc.getSlot()) >= 8; } catch {}
      if (!ready) await delay(1000);
    }
    assert(ready,"validator failed to start: "+logPath);
    for (const [i,p] of programs.entries()) {
      const acc = await rpc.getAccountInfo(p);
      assert(acc?.executable);
      const deployed = acc.owner.toBase58() === "BPFLoaderUpgradeab1e11111111111111111111111"
        ? (await rpc.getAccountInfo(new PublicKey(acc.data.subarray(4,36)))).data.subarray(45) : acc.data;
      assert.deepEqual(deployed,fs.readFileSync(artifacts[i]));
    }
    assert.deepEqual(await rpc.getMultipleAccountsInfo([...catalogs,...orders]),[null,null,null,null]);
    const receipts = [];
    async function send(label, signers, ixs, error = null) {
      const block = await rpc.getLatestBlockhash();
      const message = new TransactionMessage({payerKey:signers[0].publicKey,recentBlockhash:block.blockhash,instructions:ixs}).compileToV0Message();
      const tx = new VersionedTransaction(message);
      tx.sign(signers);
      const wire = tx.serialize();
      const sig = await rpc.sendRawTransaction(wire,{skipPreflight:true});
      await rpc.confirmTransaction({...block,signature:sig},"confirmed");
      const transaction = await rpc.getTransaction(sig,{commitment:"confirmed",maxSupportedTransactionVersion:0});
      assert(transaction,"missing confirmed transaction: "+label);
      assert.deepEqual(transaction.meta.err,error,label+" "+transaction.meta.logMessages.join(" "));
      assert.deepEqual(Buffer.from(transaction.transaction.message.serialize()),Buffer.from(message.serialize()));
      receipts.push({label,signature:sig,slot:transaction.slot,cu:transaction.meta.computeUnitsConsumed,error,wireBase64:Buffer.from(wire).toString("base64")});
      return message;
    }
    for (const [i,p] of producers.entries()) {
      await send("initialize and price catalog "+i,[shop],[publisher.createOpenCatalogInstruction({id:3n},
        {shop:shop.publicKey,page:catalogs[i],systemProgram},p),publish(i,i===0 ? 7 : 2)]);
    }
    for (const [i,b] of buyers.entries()) {
      await send("initialize order "+i,[b],[consumer.createOpenOrdersInstruction({id:8n},
        {buyer:b.publicKey,page:orders[i],systemProgram},executor)]);
    }
    const buyerMessages = [];
    for (const [i,b] of buyers.entries()) buyerMessages.push(await send("quote for buyer "+i,[b],[instructions[i]]));
    const shared = buyerMessages[0].staticAccountKeys.flatMap((p,i) => {
      const j = buyerMessages[1].staticAccountKeys.findIndex(q => q.equals(p));
      if (j < 0) return [];
      assert(!buyerMessages[0].isAccountWritable(i) && !buyerMessages[1].isAccountWritable(j));
      return [p.toBase58()];
    });
    const readStates = async () => (await rpc.getMultipleAccountsInfo([...catalogs,...orders])).map(s => s.data);
    assert.deepEqual(await readStates(),[state("Catalog",3,7),state("Catalog",3,2),state("Orders",8,23),state("Orders",8,23)]);
    let namespaceTraffic;
    if (identityCheck) {
      const payment = await send("independent shop payment",[shop],[SystemProgram.transfer({
        fromPubkey:shop.publicKey, toPubkey:key("payment destination"), lamports:1_000_000,
      })]);
      const update = await send("independent price publication",[shop],[publish(0,7)]);
      function compare(message, expectedKeys) {
        const first = buyerMessages[0];
        const overlap = first.staticAccountKeys.flatMap((key,i) => {
          const j = message.staticAccountKeys.findIndex(other => key.equals(other));
          return j >= 0 && (first.isAccountWritable(i) || message.isAccountWritable(j)) ? [key.toBase58()] : [];
        }).sort();
        assert.deepEqual(overlap, expectedKeys.map(k => k.toBase58()).sort());
        const schedule = consumer.scheduleTransactions([{message:first},{message}]);
        assert.deepEqual(schedule.batches, overlap.length ? [[0],[1]] : [[0,1]]);
        return {overlap,batches:schedule.batches};
      }
      const identityLocks = addressOperand ? [] : [shop.publicKey];
      namespaceTraffic = {
        addressOperand, shop:shop.publicKey.toBase58(),
        payment:compare(payment, identityLocks),
        publication:compare(update, [...identityLocks,catalogs[0]]),
      };
      if (addressOperand) {
        assert(!buyerMessages[0].staticAccountKeys.some(k => k.equals(shop.publicKey)));
        const wrong = quote(buyers[0],3n,100n,key("other shop"));
        wrong.keys = instructions[0].keys;
        assert.throws(() => consumer.describeInstructionCalls(wrong,executor));
        await send("different namespace with authentic original pages",[buyers[0]],[wrong],{InstructionError:[0,"InvalidSeeds"]});
      }
    }
    const atomic = await send("publish 11 then quote at 35",[buyers[0],shop],[publish(0,11),quote(buyers[0])]);
    assert(atomic.isAccountWritable(atomic.staticAccountKeys.findIndex(p => p.equals(catalogs[0]))));
    const expected = [state("Catalog",3,11),state("Catalog",3,2),state("Orders",8,35),state("Orders",8,23)];
    assert.deepEqual(await readStates(),expected);
    await send("limit refuses 41 and rolls back price 13",[buyers[0],shop],[publish(0,13),quote(buyers[0],3n,35n)],{InstructionError:[1,"InvalidArgument"]});
    for (const [label,ix,error] of [
      ["swapped producer pages",swapped,"InvalidSeeds"],
      ["correct address with different owner",quote(buyers[0],35n),"IncorrectProgramId"],
      ["correct address and owner with different layout",quote(buyers[0],51n),"InvalidAccountData"],
    ]) await send(label,[buyers[0]],[ix],{InstructionError:[0,error]});
    let packedBatch;
    if (packedForms) {
      const buyer = buyers[0], payer = buyer.publicKey;
      const pack = (ixs, feePayer=payer) => consumer.packAddressArguments(executor,feePayer,ixs);
      const compile = (ixs, blockhash=PublicKey.default.toBase58()) => new TransactionMessage({
        payerKey:payer,recentBlockhash:blockhash,instructions:ixs,
      }).compileToV0Message();
      const grants = m => m.staticAccountKeys.map((k,i) => [k.toBase58(),m.isAccountSigner(i),m.isAccountWritable(i)]).sort();
      const plain = quote(buyer);
      assert.equal(pack([plain])[0],plain);
      const update = publish(0,11);
      const merged = pack([update,plain]);
      assert.equal(merged[0],update);
      assert.deepEqual([...merged[1].data.subarray(0,2)],[4,0]);
      assert.deepEqual(pack(merged),merged);
      assert.deepEqual(grants(compile([update,plain])),grants(compile(merged)));
      assert.deepEqual(consumer.describeInstructionCalls(merged[1],executor),consumer.describeInstructionCalls(plain,executor));
      await send("packed publish 11 then quote at 35",[buyer,shop],merged);
      const wrongPages = quote(buyer);
      const [wrongKey] = pack([wrongPages],shop.publicKey);
      wrongKey.keys[wrongKey.keys.length-1] = {pubkey:buyers[1].publicKey,isSigner:false,isWritable:false};
      assert.throws(() => consumer.describeInstructionCalls(wrongKey,executor));
      await send("packed namespace disagrees with pages",[buyer],[wrongKey],{InstructionError:[0,"InvalidSeeds"]});

      const guard = (expected, memo="signed café") => consumer.createVerifyBuyerInstruction(
        {memo,expected},{buyer:payer},executor);
      const check = guard(payer);
      await send("ordinary buyer check",[buyer],[check]);
      const [packedCheck] = pack([check]);
      assert.deepEqual([...packedCheck.data.subarray(0,2)],[6,1]);
      assert.deepEqual(packedCheck.keys,check.keys);
      await send("packed buyer check",[buyer],[packedCheck]);
      await send("packed guard rejects different signer",[shop,buyer],pack([guard(shop.publicKey)],shop.publicKey),{InstructionError:[0,"InvalidArgument"]});
      const [missing] = pack([check]);
      missing.keys = [{pubkey:payer,isSigner:false,isWritable:false}];
      await send("packed buyer must sign",[shop],[missing],{InstructionError:[0,"MissingRequiredSignature"]});
      const [badIndex] = pack([check]);
      badIndex.data[1] = 255;
      assert.throws(() => consumer.describeInstructionCalls(badIndex,executor));
      await send("index outside instruction accounts",[buyer],[badIndex],{InstructionError:[0,"NotEnoughAccountKeys"]});

      const orderIds = [];
      const batch = [update];
      for (let slot=0; slot<16; slot++) {
        const id = BigInt((10 ^ (slot & 3)) * 16 + slot);
        orderIds.push(id);
        batch.push(quote(buyer,3n,1000n,shop.publicKey,id,slot+1));
        if (new VersionedTransaction(compile(batch)).serialize().length > 1232) break;
      }
      const page = consumer.resolveIndexedRecord("Orders",executor,payer,orderIds[0]).page;
      assert(!orders.some(p => p.equals(page)));
      assert.equal(await rpc.getAccountInfo(page),null);
      await send("open batch order page",[buyer],[consumer.createOpenOrdersInstruction({id:orderIds[0]},
        {buyer:payer,page,systemProgram},executor)]);
      const compact = pack(batch);
      const sizeV0 = ixs => new VersionedTransaction(compile(ixs)).serialize().length;
      const fitV0 = consumer.fitAddressArguments(executor,payer,batch,1232,sizeV0);
      assert(fitV0.fits);
      assert.deepEqual(fitV0.packedIndices,[1]);
      await send("budget-fitted eleven orders v0",[buyer,shop],fitV0.instructions);
      assert.deepEqual(grants(compile(batch)),grants(compile(compact)));
      const fitted = await send("one publication and distinct orders fit the packet",[buyer,shop],compact);
      const oversized = new VersionedTransaction(compile(batch,fitted.recentBlockhash));
      oversized.sign([buyer,shop]);
      const overWire = oversized.serialize();
      const fitBytes = new VersionedTransaction(fitted).serialize().length;
      assert(overWire.length > 1232 && fitBytes <= 1232);
      let rpcError;
      try { await rpc.sendRawTransaction(overWire,{skipPreflight:true}); }
      catch (error) { rpcError = String(error); }
      assert.match(rpcError ?? "",/too large|too long|exceed|oversized/i);
      const rollback = [publish(0,12),...orderIds.map((id,i) =>
        quote(buyer,3n,i === orderIds.length-1 ? 1n : 1000n,shop.publicKey,id,i+1))];
      await send("last order refuses and rolls back publication and earlier orders",[buyer,shop],pack(rollback),
        {InstructionError:[orderIds.length,"InvalidArgument"]});
      const bytes = state("Orders",0,0);
      const offset = manifest.layouts.find(l => l.name === "Orders").fields[0].offset;
      orderIds.forEach((_,i) => bytes.writeBigUInt64LE(BigInt(11*(i+1)+2),offset+i*8));
      packedBatch = {ids:orderIds.map(String),page:page.toBase58(),dataHex:bytes.toString("hex"),
        canonicalWireBase64:Buffer.from(overWire).toString("base64"),canonicalBytes:overWire.length,packedBytes:fitBytes,rpcError};

      const kitDeps = createRequire(path.join(path.resolve(process.argv[6] ?? path.dirname(consumerSdk)), "package.json"));
      const v1Sign = (block,ixs) => signedV1(kitDeps,block,[buyer,shop],ixs,400_000);
      const smallBlock = await rpc.getLatestBlockhash();
      const kit = kitDeps("@solana/kit");
      const v1Draft = ixs => draftV1(kitDeps,smallBlock,payer.toBase58(),ixs,400_000);
      const sizeV1 = ixs => kit.getTransactionMessageSize(v1Draft(ixs));
      const limit = kit.getTransactionMessageSizeLimit(v1Draft(batch));
      const fitV1 = ixs => consumer.fitAddressArguments(executor,payer,ixs,limit,sizeV1);
      assert.deepEqual(fitV1(batch).instructions,batch);
      assert.deepEqual(fitV1(batch).packedIndices,[]);
      for (const [label,ixs] of [["ordinary eleven orders v1",batch],["packed eleven orders v1",compact]]) {
        receipts.push(await landV1Wire(rpc,smallBlock,v1Sign(smallBlock,ixs),label));
      }
      const ids = [], pages = new Map(), largeBatch = [update];
      for (let i=0; i<47; i++) {
        const slot = i%16, number = 20+Math.floor(i/16);
        const id = BigInt((number ^ (slot & 3))*16 + slot);
        const resolved = consumer.resolveIndexedRecord("Orders",executor,payer,id).page;
        if (!pages.has(number)) {
          assert.equal(await rpc.getAccountInfo(resolved),null);
          await send("open v1 order page "+number,[buyer],[consumer.createOpenOrdersInstruction({id},
            {buyer:payer,page:resolved,systemProgram},executor)]);
          pages.set(number,{key:resolved,bytes:state("Orders",0,0)});
        }
        const expectedPage = pages.get(number);
        assert(resolved.equals(expectedPage.key));
        expectedPage.bytes.writeBigUInt64LE(BigInt(11*(i+1)+2),offset+slot*8);
        ids.push(id);
        largeBatch.push(quote(buyer,3n,1000n,shop.publicKey,id,i+1));
      }
      const block = await rpc.getLatestBlockhash(), canonical = v1Sign(block,largeBatch);
      const packed = v1Sign(block,pack(largeBatch));
      assert(canonical.wire.length > 4096 && packed.wire.length <= 4096);
      let sizeError;
      try { await rpc.sendRawTransaction(canonical.wire,{skipPreflight:true}); }
      catch (error) { sizeError = String(error); }
      assert.match(sizeError ?? "",/too large|too long|exceed|oversized/i);
      const pageList = [...pages.values()];
      const totals = pageList.map(p=>p.bytes);
      const resetTotals = pageList.map(()=>state("Orders",0,0));
      ids.forEach((_,i)=>resetTotals[Math.floor(i/16)].writeBigUInt64LE(2n,offset+(i%16)*8));
      async function readOrderPages(wanted) {
        const accounts = await rpc.getMultipleAccountsInfo(pageList.map(p=>p.key),
          {commitment:"confirmed",minContextSlot:receipts.at(-1).slot});
        assert(accounts.every(account=>account.owner.equals(executor)));
        const actual = accounts.map(account=>account.data);
        assert.deepEqual(actual,wanted);
        return actual.map(hash);
      }
      receipts.push(await landV1Wire(rpc,block,packed,"packed 47 orders v1"));
      const fullyPackedHashes = await readOrderPages(totals);
      const reset = [update,...ids.map(id=>quote(buyer,3n,1000n,shop.publicKey,id,0))];
      receipts.push(await landV1Wire(rpc,block,v1Sign(block,pack(reset)),"reset all 47 totals to shipping v1"));
      const resetHashes = await readOrderPages(resetTotals);
      const fittedV1 = fitV1(largeBatch);
      assert(fittedV1.fits);
      assert.deepEqual(fittedV1.packedIndices,[1]);
      const mixed = v1Sign(block,fittedV1.instructions);
      assert.equal(mixed.wire.length,fittedV1.bytes);
      receipts.push(await landV1Wire(rpc,block,mixed,"budget-fitted 47 orders v1"));
      const fittedHashes = await readOrderPages(totals);
      const refuse = [publish(0,12),...ids.map((id,i) =>
        quote(buyer,3n,i===ids.length-1 ? 1n : 1000n,shop.publicKey,id,i+1))];
      const failBlock = await rpc.getLatestBlockhash();
      receipts.push(await landV1Wire(rpc,failBlock,v1Sign(failBlock,pack(refuse)),"last of 47 refuses v1",
        {InstructionError:[ids.length,"InvalidArgument"]}));
      packedBatch.v1 = {ids:ids.map(String),pages:[...pages.values()].map(p=>({key:p.key.toBase58(),dataHex:p.bytes.toString("hex")})),
        canonicalWireBase64:canonical.wire.toString("base64"),canonicalSignature:canonical.signature,
        canonicalBytes:canonical.wire.length,packedBytes:packed.wire.length,rpcError:sizeError,
        pageHashes:{fullyPacked:fullyPackedHashes,reset:resetHashes,fitted:fittedHashes}};
      if (typeof consumer.createQuotePageInstruction === "function") {
        packedBatch.pageRuns = await require("./test-indexed-page-runs.cjs")({
          consumer, executor, buyer, shop, systemProgram, rpc, kitDeps, send, receipts, quote, publish, state,
          ids, totals, readOrderPages,
        });
          if (typeof consumer.createQuoteStreamInstruction === "function") {
            packedBatch.streams = await require("./test-account-streams.cjs")({
              consumer, consumerSdk, executor, buyer, shop, catalogs, rpc, kitDeps, send,
                receipts, publish, quote, ids, totals, readOrderPages, localKey, pageRuns:packedBatch.pageRuns,
            });
          }
      }
    }
    let statuses;
    for (let i=0; i<120; i++) {
      statuses = (await rpc.getSignatureStatuses(receipts.map(r=>r.signature),{searchTransactionHistory:true})).value;
      if (statuses.every(s => s?.confirmationStatus === "finalized")) break;
      await delay(500);
    }
    assert(statuses.every(s => s?.confirmationStatus === "finalized"));
    const snapshot = await rpc.getMultipleAccountsInfoAndContext([...catalogs,...orders],{commitment:"finalized",minContextSlot:receipts.at(-1).slot});
    assert.deepEqual(snapshot.value.map(s => s.data),expected);
    assert.deepEqual(snapshot.value.map(s => s.owner.toBase58()),[...producers,executor,executor].map(p => p.toBase58()));
    if (packedBatch) {
      const batchPage = await rpc.getAccountInfo(new PublicKey(packedBatch.page),{commitment:"finalized",minContextSlot:receipts.at(-1).slot});
      assert(batchPage.owner.equals(executor));
      assert.equal(batchPage.data.toString("hex"),packedBatch.dataHex);
      const pages = packedBatch.v1.pages;
      const snapshot = await rpc.getMultipleAccountsInfo(pages.map(p=>new PublicKey(p.key)),
        {commitment:"finalized",minContextSlot:receipts.at(-1).slot});
      for (const [i,account] of snapshot.entries()) {
        assert(account.owner.equals(executor));
        assert.equal(account.data.toString("hex"),pages[i].dataHex);
      }
    }
    const report = {cluster:"localnet",genesis:await rpc.getGenesisHash(),version:await rpc.getVersion(),finalizedSlot:snapshot.context.slot,
      programs:programs.map((p,i)=>({key:p.toBase58(),elfSha256:hash(fs.readFileSync(artifacts[i]))})),manifestSha256:hash(manifestBytes),
      ...(packedBatch && {packedBatch}),...(namespaceTraffic && {namespaceTraffic}),sharedReadOnlyKeys:shared,receipts,accounts:snapshot.value.map((s,i)=>({key:[...catalogs,...orders][i].toBase58(),owner:s.owner.toBase58(),dataHex:s.data.toString("hex")}))};
    fs.writeFileSync(path.join(build,"producer-quote-localnet.json"),JSON.stringify(report,null,2)+"\n");
    console.table(receipts.map(({label,cu})=>({label,cu})));
  } finally {
    if (child.exitCode === null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}
run().catch(error => { console.error(error); process.exitCode=1; });
