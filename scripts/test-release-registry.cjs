// node scripts/test-release-registry.cjs BUILD SDK KIT_PROJECT [--quorum] [--check-drafts | --replay report.json [second.json]]
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const { createRequire } = require("node:module");
const os = require("node:os");
const path = require("node:path");
const { setTimeout: delay } = require("node:timers/promises");
const { draftV1, signedV1, landV1Wire } = require("./record-v1.cjs");
const [build, sdkDir, kitDir] = process.argv.slice(2, 5).map(p => path.resolve(p));
const deps = createRequire(path.join(sdkDir, "package.json"));
const kitDeps = createRequire(path.join(kitDir, "package.json"));
const kit = kitDeps("@solana/kit");
const { PublicKey, Keypair, SystemProgram, Connection, ComputeBudgetProgram, TransactionInstruction,
  TransactionMessage, VersionedTransaction, SYSVAR_INSTRUCTIONS_PUBKEY: history } = deps("@solana/web3.js");
const reviewer = require(path.join(sdkDir, "reviewer/js"));
const registry = require(path.join(sdkDir, "registry/js"));
const hash = input => createHash("sha256").update(input).digest();
const localSeed = name => hash("local Hopper release registry " + name);
const maintainer = Keypair.fromSeed(localSeed("maintainer"));
const builder = Keypair.fromSeed(localSeed("builder"));
const substitute = Keypair.fromSeed(localSeed("substitute"));
const fee = maintainer.publicKey;
const memoId = new PublicKey("Memo4c2pN8afCj432Lb7RMVKi9PbQnnW7ewFFaV3oAH");
const reviewerId = new PublicKey(Buffer.alloc(32, 82)), registryId = new PublicKey(Buffer.alloc(32, 83));
const domain = Buffer.from("hopper.release/1/");
const initialLamports = 100_000_000;
const withQuorum = process.argv.slice(5).includes("--quorum");
const quorumId = new PublicKey(Buffer.alloc(32, 84)), publicationId = new PublicKey(Buffer.alloc(32, 85));
const programsToLoad = [[reviewerId,"reviewer"], [registryId,"registry"]];
if (withQuorum) programsToLoad.push([quorumId,"quorum"], [publicationId,"publication"]);
const manifests = programsToLoad.map(([,role]) => fs.readFileSync(path.join(build, role, "manifest.json")));
const [policyLayout, entryLayout] = manifests.map(raw => JSON.parse(raw).layouts[0]);
const pkgs = Array.from({ length: 9 }, (_, i) => ({
  name: Buffer.from("hopper.pkg." + String(i).padStart(5, "0")),
  policy: new PublicKey(localSeed("policy " + i)),
  borrowed: new PublicKey(localSeed("entry B " + i)),
  inline: new PublicKey(localSeed("entry A " + i)),
  reread: new PublicKey(localSeed("entry R " + i)),
}));
const seq = n => Buffer.from(n.toString(16).padStart(8, "0"));
const digest = (i,n) => Buffer.from(hash("artifact " + i + " revision " + n).toString("hex"));
const update = (i, n, inline = false) => [i, n, inline ? "inline" : "borrowed"];
const failure = (i, reason) => ({ InstructionError: [i, reason] });
const prefix = ComputeBudgetProgram.setComputeUnitLimit({ units: 200_000 });
const payment = SystemProgram.transfer({ fromPubkey: fee, toPubkey: builder.publicKey, lamports: 1 });
const disable = reviewer.createConfigureInstruction({ enabled: false }, { maintainer: fee, policy: pkgs[0].policy }, reviewerId);

function makeRelease(i, n, inline = false, options = {}) {
  const statement = Buffer.concat([domain, pkgs[options.subject ?? i].name, seq(n), options.digest ?? digest(i,n)]);
  const memo = new TransactionInstruction({
    programId: memoId,
    keys: [fee, options.builder ?? builder.publicKey].map((pubkey,j) => ({
      pubkey, isSigner: j === 0 || !options.unsignedBuilder, isWritable:false,
    })),
    data: statement,
  });
  const args = { memoAt: 65535 };
  const reviewAccounts = { instructions: history, policy: options.policy ?? pkgs[i].policy };
  const review = inline
    ? reviewer.createReviewInlineInstruction({ ...args, sequence:seq(n), digest:options.repeat ?? digest(i,n) }, reviewAccounts, reviewerId)
    : reviewer.createReviewInstruction(args, reviewAccounts, reviewerId);
  const variant = options.reread ? "reread" : inline ? "inline" : "borrowed";
  const entry = pkgs[options.entry ?? i][variant];
  const [create, contract] = {
    reread: [registry.createPublishRereadInstruction, registry.accountFacts.PUBLISH_REREAD],
    inline: [registry.createPublishInlineInstruction, registry.accountFacts.PUBLISH_INLINE],
    borrowed: [registry.createPublishInstruction, registry.accountFacts.PUBLISH],
  }[variant];
  const publish = create({ reviewAt:65535 }, { instructions:history, entry }, registryId);
  return { memo, review, publish, instructions:[memo, review, publish], binding:{contract, chain:[publish, review, memo]} };
}

const quorum = withQuorum && require("./release-quorum-cases.cjs")({
  reviewer, certifier:require(path.join(sdkDir,"quorum/js")), publisher:require(path.join(sdkDir,"publication/js")),
  reviewerId, quorumId, publicationId, fee, builder:builder.publicKey, secondBuilder:substitute.publicKey,
  key:name=>new PublicKey(localSeed(name)), history, prefix, memoId, policyLayout, TransactionInstruction, v0Size,
  entryLayout:JSON.parse(manifests[3]).layouts[0], pkg:pkgs[0], layoutBytes, fixture, makeRelease, seq, digest,
});

const link = (draft, ...releases) => registry.linkAccountFacts(draft, releases.map(r => r.binding), fee);
const single = release => link(release.instructions, release);
const sizeBlock = {blockhash:PublicKey.default.toBase58(), lastValidBlockHeight:1};
function v0Size(ixs) {
  const message = {...draftV1(kitDeps, sizeBlock, fee.toBase58(), ixs), version:0};
  delete message.config;
  return kit.getTransactionMessageSize(message);
}
function batch(count, inline) {
  const releases = Array.from({ length:count }, (_,j) => makeRelease(j+1,1,inline));
  // Bundle by phase, so each publish must name its own earlier review and memo.
  return link([...releases.map(r=>r.memo), ...releases.map(r=>r.review), ...releases.map(r=>r.publish)], ...releases);
}
const sizes = [];
for (let n = 1; n < pkgs.length; n++) {
  sizes.push({ packages:n, inline:v0Size(batch(n,true)), borrowed:v0Size(batch(n,false)) });
}
const boundary = sizes.find(row => row.inline > 1232 && row.borrowed <= 1232);
assert(boundary, "No v0 inline-key boundary in the measured drafts");

function scenarios() {
  const cases = [];
  const add = (label, instructions, {error=null, updates=[], payments=0, version=0} = {}) =>
    cases.push({label,instructions,error,updates,payments,version});
  add("inline digest", single(makeRelease(0,1,true)), {updates:[update(0,1,true)]});
  add("borrow signed digest", single(makeRelease(0,1)), {updates:[update(0,1)]});
  add("reread signed digest", single(makeRelease(0,1,false,{reread:true})), {updates:[[0,1,"reread"]]});
  const moved = makeRelease(0,2);
  const movedDraft = [prefix, moved.memo, moved.review, payment, moved.publish];
  add("wallet prepends before signing", link(movedDraft,moved), {updates:[update(0,2)],payments:1});
  assert.equal(moved.review.data.readUInt16LE(1),65535);
  assert.equal(moved.publish.data.readUInt16LE(1),65535);
  assert.equal(cases.at(-1).instructions[2].data.readUInt16LE(1),1);
  assert.equal(cases.at(-1).instructions[4].data.readUInt16LE(1),2);
  const revoked = makeRelease(0,3);
  const valid = single(revoked);
  assert.throws(() => link([revoked.memo,revoked.review,disable,revoked.publish],revoked),RangeError);
  add("policy disabled after review", [valid[0],valid[1],disable,valid[2]], {error:failure(3,"InvalidAccountData")});
  add("wrong signing builder", single(makeRelease(0,3,false,{builder:substitute.publicKey})), {error:failure(1,"InvalidArgument")});
  add("one signer in two roles", single(makeRelease(0,3,false,{builder:fee})), {error:failure(1,"InvalidArgument")});
  add("memo requires builder signature", single(makeRelease(0,3,false,{unsignedBuilder:true})), {error:failure(0,"MissingRequiredSignature")});
  add("different signed package", single(makeRelease(0,3,false,{subject:1})), {error:failure(1,"InvalidArgument")});
  add("digest outside wire alphabet", single(makeRelease(0,3,false,{digest:Buffer.alloc(64,0x7a)})), {error:failure(1,"InvalidInstructionData")});
  add("inline digest differs from memo", single(makeRelease(0,3,true,{repeat:digest(0,4)})), {error:failure(1,"InvalidArgument")});
  add("registry owned by a different policy", single(makeRelease(0,3,false,{entry:1})), {error:failure(2,"InvalidArgument")});
  add("registry rejects old signed sequence", single(makeRelease(0,1)), {error:failure(2,"InvalidArgument"),version:1});
  const different = makeRelease(0,4);
  assert.throws(() => link([different.memo,revoked.memo,revoked.review,revoked.publish],
    revoked,{binding:{...revoked.binding,chain:[revoked.publish,revoked.review,different.memo]}}),RangeError);
  assert.throws(() => link([revoked.memo,revoked.memo,revoked.review,revoked.publish], revoked),RangeError);
  const explicit = {binding:{...revoked.binding,chain:[3,2,1]}};
  const repeatedDraft = [revoked.memo,revoked.memo,revoked.review,revoked.publish];
  add("choose exact repeated memo", link(repeatedDraft,explicit), {updates:[update(0,3)]});
  assert.equal(cases.at(-1).instructions[2].data.readUInt16LE(1),1);
  assert.throws(() => link([revoked.review,revoked.memo,revoked.publish],revoked),RangeError);
  const n = boundary.packages;
  add("inline package batch on v1", batch(n,true), {version:1,updates:Array.from({length:n},(_,j)=>update(j+1,1,true))});
  add("borrowed package batch on v0", batch(n,false), {updates:Array.from({length:n},(_,j)=>update(j+1,1))});
  return quorum ? cases.concat(quorum.cases()) : cases;
}

function layoutBytes(layout, fields) {
  const bytes = Buffer.alloc(layout.totalSize);
  bytes[0]=layout.disc;
  bytes[1]=layout.version;
  Buffer.from(layout.layoutId,"hex").copy(bytes,4);
  bytes.writeUInt32LE(1,12);
  for (const {name,offset} of layout.fields) {
    const value = fields[name];
    if (typeof value === "number") bytes[offset]=value;
    else Buffer.from(value).copy(bytes,offset);
  }
  return bytes;
}
function fixture(address, owner, bytes) {
  return { key:address.toBase58(), owner:owner.toBase58(), dataHex:bytes.toString("hex"), lamports:initialLamports };
}
function genesis() {
  const rows = [fixture(builder.publicKey,SystemProgram.programId,Buffer.alloc(0))];
  for (const pkg of pkgs) {
    const policy = layoutBytes(policyLayout,{package:pkg.name,maintainer:fee.toBytes(),builder:builder.publicKey.toBytes(),enabled:1});
    assert.deepEqual(Buffer.from(reviewer.decodeReleasePolicy(policy).package),pkg.name);
    rows.push(fixture(pkg.policy,reviewerId,policy));
    for (const entry of [pkg.borrowed,pkg.inline]) {
      rows.push(fixture(entry,registryId,layoutBytes(entryLayout,{policy:pkg.policy.toBytes(),sequence:seq(0),digest:Buffer.alloc(64)})));
    }
  }
  rows.push(fixture(pkgs[0].reread,registryId,layoutBytes(entryLayout,{
    policy:pkgs[0].policy.toBytes(),sequence:seq(0),digest:Buffer.alloc(64),
  })));
  return quorum ? rows.concat(quorum.genesis()) : rows;
}
function applyExpected(rows, test) {
  if (quorum) quorum.advance(rows, test);
  rows[0].lamports += test.payments;
  for (const [i,n,variant] of test.updates) {
    const pkg=pkgs[i], entry=rows.find(r=>r.key===pkg[variant].toBase58());
    entry.dataHex=layoutBytes(entryLayout,{policy:pkg.policy.toBytes(),sequence:seq(n),digest:digest(i,n)}).toString("hex");
  }
}
const stateHash = rows => hash(JSON.stringify(rows)).toString("hex");
function signersFor(ixs) {
  return [maintainer, ...[builder,substitute].filter(k=>ixs.some(ix=>ix.keys.some(m=>m.isSigner && m.pubkey.equals(k.publicKey))))];
}

async function live(cases) {
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),"hopper-release-registry-"));
  const port=Number(process.env.HOPPER_QUOTE_RPC_PORT || 19535);
  const args=["--log","--ledger",path.join(temp,"ledger"),"--bind-address","127.0.0.1",
    "--rpc-port",String(port),"--faucet-port",String(port+11),"--gossip-port",String(port+12),
    "--dynamic-port-range",(port+13)+"-"+(port+61)];
  const programs=programsToLoad.map(([address,role])=>{
    const file=path.join(build,role,"hopper_release_registry.so");
    args.push("--bpf-program",address.toBase58(),file);
    return {key:address.toBase58(),role,sha256:hash(fs.readFileSync(file)).toString("hex")};
  });
  programs.push({key:memoId.toBase58(),role:"SPL Memo 4.0.0",sha256:"0c92063c6838d9ad8af50aaefea9a166b5bb41a2bfa2bc6327d7db320849bc78"});
  const expected=genesis(), keys=expected.map(row=>new PublicKey(row.key));
  for (const row of [...expected,fixture(fee,SystemProgram.programId,Buffer.alloc(0)),fixture(substitute.publicKey,SystemProgram.programId,Buffer.alloc(0))]) {
    const file=path.join(temp,row.key+".json");
    fs.writeFileSync(file,JSON.stringify({pubkey:row.key,account:{owner:row.owner,lamports:row.lamports,
      data:[Buffer.from(row.dataHex,"hex").toString("base64"),"base64"],executable:false,rentEpoch:0}}));
    args.push("--account",row.key,file);
  }
  const log=fs.openSync(path.join(temp,"validator.log"),"w");
  const child=spawn(process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator",args,{cwd:temp,stdio:["ignore",log,log],windowsHide:true});
  const ended=new Promise(resolve=>{child.once("exit",resolve);child.once("error",resolve);});
  const rpc=new Connection("http://127.0.0.1:"+port,"confirmed");
  const receipts=[];
  try {
    let ready=false;
    for(let i=0;i<100 && !ready && child.exitCode===null;i++) {
      try {ready=await rpc.getSlot()>=5;} catch {}
      if (!ready) await delay(600);
    }
    if (!ready) {
      const startup = fs.readFileSync(path.join(temp, "validator.log"), "utf8").split("\n").slice(-25).join("\n");
      throw new Error(`Agave did not become ready on port ${port}.\n${startup}`);
    }
    for(const program of programs) {
      const info=await rpc.getAccountInfo(new PublicKey(program.key));
      assert(info?.executable,program.role);
      const elf=info.owner.toBase58()==="BPFLoaderUpgradeab1e11111111111111111111111"
        ? (await rpc.getAccountInfo(new PublicKey(info.data.subarray(4,36)))).data.subarray(45) : info.data;
      assert.equal(hash(elf).toString("hex"),program.sha256,program.role);
    }
    async function snapshot(minContextSlot,commitment) {
      const {value,context}=await rpc.getMultipleAccountsInfoAndContext(keys,{minContextSlot,commitment});
      const rows=value.map((a,i)=>({key:keys[i].toBase58(),owner:a.owner.toBase58(),dataHex:a.data.toString("hex"),lamports:a.lamports}));
      assert.deepEqual(rows,expected);
      return {slot:context.slot,rows};
    }
    for(const test of cases) {
      const {label,instructions,error,version}=test, signers=signersFor(instructions);
      const block=await rpc.getLatestBlockhash();
      let row;
      if(version===1) {
        row=await landV1Wire(rpc,block,signedV1(kitDeps,block,signers,instructions),label,error);
      } else {
        const tx=new VersionedTransaction(new TransactionMessage({payerKey:fee,recentBlockhash:block.blockhash,instructions}).compileToV0Message());
        tx.sign(signers);
        const wire=Buffer.from(tx.serialize());
        assert.equal(wire.length,v0Size(instructions));
        const signature=await rpc.sendRawTransaction(wire,{skipPreflight:true});
        await rpc.confirmTransaction({...block,signature},"confirmed");
        const out=await rpc.getTransaction(signature,{commitment:"confirmed",maxSupportedTransactionVersion:0});
        assert.deepEqual(out?.meta.err,error,label+" "+out?.meta.logMessages.join(" "));
        assert.deepEqual(out.transaction.message.serialize(),tx.message.serialize());
        row={label,signature,slot:out.slot,version,error,cu:out.meta.computeUnitsConsumed,wireBase64:wire.toString("base64")};
      }
      applyExpected(expected,test);
      const after=await snapshot(row.slot,"confirmed");
      row.stateSha256=stateHash(after.rows);
      receipts.push(row);
      console.log(label,row.cu,Buffer.from(row.wireBase64,"base64").length);
    }
    let finalized=false;
    for(let i=0;i<120 && !finalized;i++) {
      const statuses=await rpc.getSignatureStatuses(receipts.map(r=>r.signature));
      finalized=statuses.value.every((s,i)=>s?.confirmationStatus==="finalized" && s.slot===receipts[i].slot &&
        JSON.stringify(s.err)===JSON.stringify(receipts[i].error));
      if(!finalized) await delay(500);
    }
    assert(finalized);
    return {cluster:"localnet",genesis:await rpc.getGenesisHash(),version:await rpc.getVersion(),programs,
      manifestSha256:manifests.map(m=>hash(m).toString("hex")),sizes,boundary,
      ...(quorum ? {quorumPackets:quorum.packetSizes} : {}),receipts,final:await snapshot(receipts.at(-1).slot,"finalized")};
  } finally {
    if(child.exitCode===null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}

function replay(report,cases) {
  const wire=require("./signed-solana-message.cjs")(deps,kit);
  assert.deepEqual(report.manifestSha256,manifests.map(m=>hash(m).toString("hex")));
  assert.deepEqual(report.sizes,sizes);
  assert.deepEqual(report.boundary,boundary);
  if (quorum) assert.deepEqual(report.quorumPackets,quorum.packetSizes);
  assert.equal(report.receipts.length,cases.length);
  const rows=genesis();
  for(const [i,test] of cases.entries()) {
    const row=report.receipts[i], tx=wire.decode(row);
    wire.verifySignatures(tx);
    assert.equal(wire.signature(tx),row.signature);
    assert.equal(row.label,test.label);
    assert.deepEqual(row.error,test.error);
    assert.equal(row.version,test.version);
    assert.equal(tx.instructions.length,test.instructions.length);
    assert.equal(tx.signers[0],fee.toBase58());
    assert.deepEqual(new Set(tx.signers),new Set(signersFor(test.instructions).map(s=>s.publicKey.toBase58())));
    const writes=new Set([fee.toBase58(),...test.instructions.flatMap(ix=>ix.keys.filter(m=>m.isWritable).map(m=>m.pubkey.toBase58()))]);
    tx.keys.forEach((key,i)=>assert.equal(tx.writable(i),writes.has(key)));
    for(const [j,actual] of tx.instructions.entries()) {
      const wanted=test.instructions[j];
      assert.equal(tx.keys[actual.program],wanted.programId.toBase58());
      assert.deepEqual(actual.accounts.map(k=>tx.keys[k]),wanted.keys.map(m=>m.pubkey.toBase58()));
      assert.deepEqual(actual.data,wanted.data);
      if (quorum && !row.error && wanted.programId.equals(publicationId)) quorum.checkPublication(tx, j);
      if (!row.error && wanted.programId.equals(registryId)) {
        const reviewAt=actual.data.readUInt16LE(1), review=tx.instructions[reviewAt];
        const memoAt=review.data.readUInt16LE(1), memo=tx.instructions[memoAt];
        assert(memoAt<reviewAt && reviewAt<j);
        assert.equal(tx.keys[review.program],reviewerId.toBase58());
        assert.equal(tx.keys[memo.program],memoId.toBase58());
        assert.deepEqual(memo.accounts.map(k=>tx.keys[k]),[fee.toBase58(),builder.publicKey.toBase58()]);
        const record=pkgs.find(p=>p.policy.toBase58()===tx.keys[review.accounts[1]]);
        assert.deepEqual(memo.data.subarray(domain.length,domain.length+16),record.name);
        const update=test.updates.find(([index,,variant])=>pkgs[index][variant].toBase58()===tx.keys[actual.accounts[1]]);
        const [index,n]=update;
        const payload=Buffer.concat([seq(n),digest(index,n)]);
        assert.deepEqual(memo.data.subarray(domain.length+16),payload);
        if(actual.data[0]===1) assert.deepEqual(review.data.subarray(3),payload);
        else assert.equal(review.data.length,3);
      }
    }
    applyExpected(rows,test);
    assert.equal(row.stateSha256,stateHash(rows));
    assert(row.slot<=report.final.slot && row.cu>0);
  }
  assert.deepEqual(report.final.rows,rows);
  for(let i=1;i<=boundary.packages;i++) assert.equal(rows[2+3*i].dataHex,rows[3+3*i].dataHex);
  console.log("Verified",cases.length,"signed transactions, publication paths and all final fixture accounts.");
}

(async()=>{
  const cases=scenarios();
  const flags = process.argv.slice(5).filter(flag => flag !== "--quorum");
  if (flags[0] === "--check-drafts") {
    const wire = require("./signed-solana-message.cjs")(deps, kit);
    for (const { version, instructions, label } of cases) {
      const signers = signersFor(instructions);
      if (version === 1) {
        const signed = signedV1(kitDeps, sizeBlock, signers, instructions);
        wire.verifySignatures(wire.decode({ version, wireBase64: signed.wire.toString("base64") }));
        console.log(label, signed.wire.length, "signed bytes");
      } else {
        assert(v0Size(instructions) <= 1232, label);
      }
    }
    return;
  }
  if(flags[0]==="--replay") {
    const reports=flags.slice(1).map(file=>JSON.parse(fs.readFileSync(file)));
    assert(reports.length===1 || reports.length===2);
    for(const report of reports) replay(report,cases);
    if(reports.length===2) {
      const [first,second]=reports;
      assert.notEqual(first.genesis,second.genesis);
      assert.deepEqual(first.programs,second.programs);
      const costs=report=>report.receipts.map(row=>[row.cu,Buffer.from(row.wireBase64,"base64").length,row.stateSha256]);
      assert.deepEqual(costs(first),costs(second));
      assert.deepEqual(first.final.rows,second.final.rows);
      console.log("Independent ledgers agree on compute, signed sizes and every account snapshot.");
    }
    return;
  }
  const report=await live(cases);
  replay(report,cases);
  fs.writeFileSync(path.join(build,"localnet.json"),JSON.stringify(report,null,2)+"\n");
})().catch(error=>{console.error(error);process.exit(1);});
