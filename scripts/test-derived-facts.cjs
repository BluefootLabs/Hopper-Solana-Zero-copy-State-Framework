// node scripts/test-derived-facts.cjs BUILD SDK [KIT_PROJECT] [--guard PROGRAM] [--replay archive.json [second-ledger.json]]
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const { createRequire } = require("node:module");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { setTimeout: delay } = require("node:timers/promises");
const { signedV1, landV1Wire } = require("./record-v1.cjs");
const args = process.argv.slice(2);
const guardAt = args.indexOf("--guard");
const guardAddress = guardAt < 0 ? undefined : args.splice(guardAt, 2)[1];
if (guardAt >= 0 && !guardAddress) throw new Error("--guard requires a program address");
const replayAt = args.indexOf("--replay");
const inputs = replayAt === -1 ? args : args.slice(0, replayAt);
const archives = replayAt === -1 ? [] : args.slice(replayAt + 1);
if (inputs.length < 2 || inputs.length > 3 || (replayAt !== -1 && !archives.length) || archives.length > 2) {
  throw new Error("Expected BUILD SDK [KIT_PROJECT] [--replay archive.json [second-ledger.json]]");
}
const [build, sdk, kitProject = sdk] = inputs.map(p => path.resolve(p));
const deps = createRequire(path.join(sdk, "package.json"));
const kit = createRequire(path.join(kitProject, "package.json"));
const { Connection, Keypair, PublicKey, SystemProgram, SYSVAR_INSTRUCTIONS_PUBKEY: history,
  TransactionMessage, VersionedTransaction } = deps("@solana/web3.js");
const token = deps("@solana/spl-token");
const policySdk = require(path.join(sdk, "policy/js"));
const consumer = require(path.join(sdk, "consumer/js"));
const digest = bytes => createHash("sha256").update(bytes).digest();
const key = name => new PublicKey(digest("hopper local derived facts " + name));
const payer = Keypair.fromSeed(digest("hopper local derived facts payer"));
const owner = payer.publicKey;
const policyProgram = new PublicKey("CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq");
const observer = key("observer"), holding = key("holding"), mint = key("mint"),
  delegate = key("delegate"), policy = key("policy"), other = key("other policy"), receipt = key("receipt");
const manifests = ["policy", "consumer"].map(role => fs.readFileSync(path.join(build, role, "manifest.json")));
const [policyLayout, receiptLayout] = manifests.map(bytes => JSON.parse(bytes).layouts[0]);
if (guardAddress) manifests.push(fs.readFileSync(path.join(build, "guards/manifest.json")));

function state(layout, fields) {
  const data = Buffer.alloc(layout.totalSize);
  data[0] = layout.disc;
  data[1] = layout.version;
  Buffer.from(layout.layoutId, "hex").copy(data, 4);
  data.writeUInt32LE(1, 12);
  for (const field of layout.fields) {
    const value = fields[field.name];
    if (typeof value === "number") data.writeBigUInt64LE(BigInt(value), field.offset);
    else value.toBuffer().copy(data, field.offset);
  }
  return data;
}
const policyBytes = limit => state(policyLayout, { holding, mint, delegate, owner, limit });
const receiptBytes = amount => state(receiptLayout, { policy, amount });
const approve = (n, who = delegate) => token.createApproveCheckedInstruction(holding, mint, who, owner, BigInt(n), 0);
const revoke = token.createRevokeInstruction(holding, owner);
const payment = SystemProgram.transfer({ fromPubkey: owner, toPubkey: delegate, lamports: 1 });
const certify = (approvalAt, n, address = policy, strict = false) =>
  (strict ? policySdk.createCertifyStrictInstruction : policySdk.createCertifyInstruction)(
    { approvalAt, permitted: BigInt(n) }, { instructions: history, policy: address }, policyProgram);
const use = decisionAt => consumer.createObserveInstruction({ decisionAt }, { instructions: history, receipt }, observer);
const limit = n => policySdk.createSetLimitInstruction({ limit: BigInt(n) }, { owner, policy }, policyProgram);
const refusal = (index, reason) => ({ InstructionError: [index, reason] });
const invalid = i => refusal(i, "InvalidAccountData"), argument = i => refusal(i, "InvalidArgument");

function observeApproval(amount, allowed) {
  // Older captured interfaces supplied the two indices explicitly.
  if (!consumer.accountFacts.OBSERVED) return [approve(amount), certify(0, allowed), use(1)];
  const root = approve(amount), decision = certify(65535, allowed), observed = use(65535);
  assert.deepEqual(consumer.accountFacts.OBSERVED.slice(1), policySdk.accountFacts.CAPPED_ALLOWANCE);
  return consumer.linkAccountFacts([root, decision, observed], [
    { contract: consumer.accountFacts.OBSERVED, tree: [observed, [decision, root]] },
  ], owner);
}

// State columns are the delegated amount, recorded cap, policy limit and delegate's SOL gains.
const cases = [
  ["cap a real approval", observeApproval(17, 10), null, [17,10,10,0]],
  ["payment before policy", [approve(7), payment, certify(0, 7), use(2)], null, [7,7,10,1]],
  ["strict contract after payment", [approve(8), payment, certify(0, 8, policy, true)], invalid(2), [7,7,10,1]],
  ["payment after policy", [approve(12), certify(0, 10), payment, use(1)], null, [12,10,10,2]],
  ["revoke after policy", [approve(9), certify(0, 9), revoke, use(1)], invalid(3), [12,10,10,2]],
  ["change cap after policy", [approve(4), certify(0, 4), limit(3), use(1)], invalid(3), [12,10,10,2]],
  ["different policy", [approve(5), certify(0, 5, other), use(1)], argument(2), [12,10,10,2]],
  ["unearned cap", [approve(12), certify(0, 11), use(1)], argument(1), [12,10,10,2]],
  ["different delegate", [approve(3, other), certify(0, 3), use(1)], argument(1), [12,10,10,2]],
  ["later approval cannot repair old decision", [approve(6), certify(0, 6), revoke, approve(6), use(1)], invalid(4), [12,10,10,2]],
  ["fresh approval and decision", [approve(6), certify(0, 6), revoke, approve(6), certify(3, 6), use(4)], null, [6,6,10,2]],
  ["change cap before policy", [limit(3), approve(8), certify(1, 3), use(2)], null, [8,3,3,2]],
  ["v1 payment after policy", [approve(2), certify(0, 2), payment, use(1)], null, [2,2,3,3], 1],
  ["v1 revoke after policy", [approve(9), certify(0, 3), revoke, use(1)], invalid(3), [2,2,3,3], 1],
  ["v1 revoke after observation", [approve(7), certify(0, 3), use(1), revoke], null, [0,3,3,3], 1],
];

if (guardAddress) {
  const guards = require(path.join(sdk, "guards/js"));
  const guardId = new PublicKey(guardAddress);
  const guard = (subject, minimum) => guards.createRequireAllowanceInstruction(
    { observedAt: 2, receipt: subject.toBytes(), minimum: BigInt(minimum) }, { instructions: history }, guardId);
  const [, , cap, payments] = cases.at(-1)[3];
  const retained = [17, cap, cap, payments];
  cases.push(
    ["imported allowance", [...observeApproval(17, cap), guard(receipt, cap)], null, retained],
    ["imported allowance below minimum", [...observeApproval(18, cap), guard(receipt, cap + 1)], argument(3), retained],
    ["imported allowance wrong receipt", [...observeApproval(19, cap), guard(other, cap)], argument(3), retained],
    ["imported allowance after revoke", [...observeApproval(20, cap), revoke, guard(receipt, cap)], invalid(4), retained],
  );
}

function checkPlanner() {
  const find = (ixs, current, expected) => consumer.findAccountFact(ixs, current, expected, owner);
  const contract = consumer.accountFacts.CAPPED_ALLOWANCE;
  const expected = (child, parent) => consumer.bindAccountFact(contract, child, parent);
  for (const [label, ixs] of cases) {
    const current = ixs.findIndex(ix => ix.programId.equals(observer));
    if (current < 0) continue;
    const at = ixs[current].data.readUInt16LE(1), child = ixs[at];
    const fact = expected(child, ixs[child.data.readUInt16LE(1)]);
    const stale = ["revoke after policy", "change cap after policy", "later approval cannot repair old decision",
      "v1 revoke after policy"].includes(label);
    assert.equal(find(ixs, current, fact), stale ? undefined : at, label);
    assert.equal(find(ixs, current, child), undefined, "history must name a parent");
  }
  const [, payFirst] = cases[1];
  assert.equal(find(payFirst, 2, payFirst[0]), undefined);
  const approval = policySdk.bindAccountFact(policySdk.accountFacts.APPROVAL, payFirst[0]);
  assert.equal(find(payFirst, 2, approval), 0);
  const [, valid] = cases[0];
  const fact = expected(valid[1], valid[0]);
  assert.throws(() => find(valid, 2, { ...fact, parent: { ...fact.parent, indexOffset: 77 } }), RangeError);
  assert.equal(find(valid, 2, expected(valid[1], approve(99))), undefined);
  assert.throws(() => expected(valid[0], valid[1]), RangeError);
  assert.throws(() => consumer.bindAccountFact(contract, valid[1]), RangeError);
}

async function live() {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "hopper-derived-facts-"));
  const port = Number(process.env.HOPPER_QUOTE_RPC_PORT || 19335);
  const args = ["--log", "--ledger", path.join(temp, "ledger"), "--bind-address", "127.0.0.1",
    "--rpc-port", String(port), "--faucet-port", String(port + 11), "--gossip-port", String(port + 12),
    "--dynamic-port-range", (port + 13) + "-" + (port + 61)];
  const deployed = [[policyProgram, "policy", "hopper_derived_facts.so"], [observer, "consumer", "hopper_derived_facts.so"]];
  if (guardAddress) deployed.push([new PublicKey(guardAddress), "guards", "hopper_imported_guards.so"]);
  const programs = deployed.map(([address, role, binary]) => {
    const file = path.join(build, role, binary);
    args.push("--bpf-program", address.toBase58(), file);
    return { address: address.toBase58(), role, sha256: digest(fs.readFileSync(file)).toString("hex") };
  });
  function genesis(address, ownerProgram, data) {
    const file = path.join(temp, address.toBase58() + ".json");
    fs.writeFileSync(file, JSON.stringify({ pubkey:address, account:{owner:ownerProgram,
      lamports:100000000, rentEpoch:0, executable:false, data:[data.toString("base64"),"base64"]} }));
    args.push("--account", address.toBase58(), file);
  }
  genesis(owner, SystemProgram.programId, Buffer.alloc(0));
  genesis(delegate, SystemProgram.programId, Buffer.alloc(0));
  genesis(policy, policyProgram, policyBytes(10));
  genesis(other, policyProgram, policyBytes(10));
  genesis(receipt, observer, receiptBytes(0));
  const mintData = Buffer.alloc(token.MINT_SIZE), holdingData = Buffer.alloc(token.ACCOUNT_SIZE);
  token.MintLayout.encode({ mintAuthorityOption:0, mintAuthority:PublicKey.default, supply:5n, decimals:0,
    isInitialized:true, freezeAuthorityOption:0, freezeAuthority:PublicKey.default }, mintData);
  token.AccountLayout.encode({ mint, owner, amount:5n, delegateOption:0, delegate:PublicKey.default,
    state:1, isNativeOption:0, isNative:0n, delegatedAmount:0n, closeAuthorityOption:0,
    closeAuthority:PublicKey.default }, holdingData);
  genesis(mint, token.TOKEN_PROGRAM_ID, mintData);
  genesis(holding, token.TOKEN_PROGRAM_ID, holdingData);
  const log = fs.openSync(path.join(temp, "validator.log"), "w");
  const child = spawn(process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator", args,
    { cwd:temp, stdio:["ignore",log,log], windowsHide:true });
  const ended = new Promise(resolve => { child.once("exit", resolve); child.once("error", resolve); });
  const rpc = new Connection("http://127.0.0.1:" + port, "confirmed");
  const receipts = [];
  try {
    let ready = false;
    for (let n = 0; n < 90 && child.exitCode === null && !ready; n++) {
      try { ready = await rpc.getSlot() >= 5; } catch {}
      if (!ready) await delay(500);
    }
    assert(ready, path.join(temp, "validator.log"));
    for (const program of programs) {
      const info = await rpc.getAccountInfo(new PublicKey(program.address));
      assert(info?.executable);
      const bytes = info.owner.toBase58() === "BPFLoaderUpgradeab1e11111111111111111111111"
        ? (await rpc.getAccountInfo(new PublicKey(info.data.subarray(4,36)))).data.subarray(45) : info.data;
      assert.equal(digest(bytes).toString("hex"), program.sha256);
    }
    async function snapshot(slot, commitment) {
      const {value,context} = await rpc.getMultipleAccountsInfoAndContext([holding,receipt,policy,delegate],
        {commitment,minContextSlot:slot});
      return {slot:context.slot, accounts:value.map(a=>({owner:a.owner.toBase58(),
        dataHex:a.data.toString("hex"),lamports:a.lamports}))};
    }
    for (const [label, ixs, error, expected, version = 0] of cases) {
      const block = await rpc.getLatestBlockhash();
      let row;
      if (version === 1) {
        row = await landV1Wire(rpc, block, signedV1(kit, block, [payer], ixs), label, error);
      } else {
        const tx = new VersionedTransaction(new TransactionMessage({ payerKey:owner,
          recentBlockhash:block.blockhash, instructions:ixs }).compileToV0Message());
        tx.sign([payer]);
        const wire = Buffer.from(tx.serialize());
        const signature = await rpc.sendRawTransaction(wire, {skipPreflight:true});
        await rpc.confirmTransaction({...block,signature}, "confirmed");
        const result = await rpc.getTransaction(signature, {commitment:"confirmed",maxSupportedTransactionVersion:0});
        assert.deepEqual(result?.meta.err, error, label + " " + result?.meta.logMessages.join(" "));
        assert.deepEqual(result.transaction.message.serialize(), tx.message.serialize());
        row = {label, signature, slot:result.slot, version, error, cu:result.meta.computeUnitsConsumed,
          wireBase64:wire.toString("base64")};
      }
      row.after = await snapshot(row.slot, "confirmed");
      checkState(row.after, expected);
      receipts.push(row);
      console.log(label, row.cu);
    }
    let finalized = false;
    for (let n = 0; n < 120 && !finalized; n++) {
      const out = await rpc.getSignatureStatuses(receipts.map(r=>r.signature));
      finalized = out.value.every((s,i)=>s?.confirmationStatus === "finalized" &&
        s.slot === receipts[i].slot && JSON.stringify(s.err) === JSON.stringify(receipts[i].error));
      if (!finalized) await delay(500);
    }
    assert(finalized);
    return {cluster:"localnet", version:await rpc.getVersion(), genesis:await rpc.getGenesisHash(), programs,
      manifestSha256:manifests.map(b=>digest(b).toString("hex")), receipts,
      final:await snapshot(receipts.at(-1).slot,"finalized")};
  } finally {
    if (child.exitCode === null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}

function checkState(sample, [allowance, amount, cap, payments]) {
  const [source, record, rule, wallet] = sample.accounts;
  assert.deepEqual(sample.accounts.map(a=>a.owner),
    [token.TOKEN_PROGRAM_ID,observer,policyProgram,SystemProgram.programId].map(k=>k.toBase58()));
  const spl = token.AccountLayout.decode(Buffer.from(source.dataHex,"hex"));
  assert(spl.mint.equals(mint) && spl.owner.equals(owner));
  assert.equal(spl.amount,5n);
  assert.equal(spl.delegatedAmount,BigInt(allowance));
  assert.equal(spl.delegateOption,allowance ? 1 : 0);
  if (allowance) assert(spl.delegate.equals(delegate));
  assert.equal(record.dataHex,receiptBytes(amount).toString("hex"));
  assert.equal(rule.dataHex,policyBytes(cap).toString("hex"));
  assert.equal(wallet.lamports,100000000 + payments);
}

function replay(report) {
  const reader = require("./signed-solana-message.cjs")(deps,kit("@solana/kit"));
  assert.deepEqual(report.manifestSha256,manifests.map(b=>digest(b).toString("hex")));
  assert.equal(report.receipts.length,cases.length);
  for (const [i,[label,ixs,error,expected,version=0]] of cases.entries()) {
    const row = report.receipts[i], tx = reader.decode(row);
    reader.verifySignatures(tx);
    assert.equal(reader.signature(tx),row.signature);
    assert.equal(row.label,label);
    assert.equal(row.version,version);
    assert.deepEqual(row.error,error);
    assert.deepEqual(tx.signers,[owner.toBase58()]);
    assert.equal(tx.instructions.length,ixs.length);
    const writes = new Set([owner.toBase58(),...ixs.flatMap(ix=>ix.keys.filter(k=>k.isWritable).map(k=>k.pubkey.toBase58()))]);
    for (const [j,k] of tx.keys.entries()) assert.equal(tx.writable(j),writes.has(k));
    for (const [j,ix] of tx.instructions.entries()) {
      assert.equal(tx.keys[ix.program],ixs[j].programId.toBase58());
      assert.deepEqual(ix.accounts.map(k=>tx.keys[k]),ixs[j].keys.map(k=>k.pubkey.toBase58()));
      assert.deepEqual(ix.data,ixs[j].data);
    }
    assert(row.slot <= row.after.slot && row.cu > 0);
    checkState(row.after,expected);
  }
  assert(report.final.slot >= report.receipts.at(-1).slot);
  checkState(report.final,cases.at(-1)[3]);
  console.log("Verified",cases.length,"signed transactions and resulting account snapshots.");
}

(async () => {
  checkPlanner();
  if (archives.length) {
    const first = JSON.parse(fs.readFileSync(archives[0]));
    replay(first);
    if (archives[1]) {
      const second = JSON.parse(fs.readFileSync(archives[1]));
      replay(second);
      assert.notEqual(first.genesis, second.genesis);
      assert.deepEqual(first.programs, second.programs);
      assert.deepEqual(first.final.accounts, second.final.accounts);
      const observations = run => run.receipts.map(row => [row.cu, Buffer.from(row.wireBase64, "base64").length, row.after.accounts]);
      assert.deepEqual(observations(first), observations(second));
      console.log("Independent ledgers reproduced compute, signed sizes and account snapshots.");
    }
    return;
  }
  const report = await live();
  replay(report);
  fs.writeFileSync(path.join(build,"localnet.json"),JSON.stringify(report,null,2) + "\n");
})().catch(e=>{console.error(e); process.exitCode=1;});
