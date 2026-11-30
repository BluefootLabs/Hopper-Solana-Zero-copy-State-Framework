// node scripts/test-account-facts.cjs <build> <npm project containing generated issuer/js and consumer/js> [Kit project]
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { createRequire } = require("node:module");
const { setTimeout: delay } = require("node:timers/promises");
const [build, project] = process.argv.slice(2).map((p) => path.resolve(p));
const deps = createRequire(path.join(project, "package.json"));
const kitDeps = createRequire(path.join(path.resolve(process.argv[4] || project), "package.json"));
const { draftV1, signedV1, landV1Wire } = require("./record-v1.cjs");
const {
  Connection,
  Keypair,
  PublicKey,
  SystemProgram,
  SYSVAR_INSTRUCTIONS_PUBKEY,
  TransactionMessage,
  VersionedTransaction,
} = deps("@solana/web3.js");
const token = deps("@solana/spl-token");
const issuer = require(path.join(project, "issuer/js")),
  client = require(path.join(project, "consumer/js"));
const hash = (bytes) => createHash("sha256").update(bytes).digest();
const key = (name) => new PublicKey(hash("Hopper account facts fixture " + name));
const payer = Keypair.fromSeed(hash("Hopper local account fact payer"));
const producer = new PublicKey("CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq");
const consumers = Array.from({ length: 8 }, (_, i) => key("consumer " + i));
const copies = [producer, key("second issuer"), ...consumers];
const mint = key("mint"),
  holdings = Array.from({ length: 6 }, (_, i) => key("holding " + i));
const snapshots = consumers.map((_, i) => key("snapshot " + i)),
  wrongWallet = key("different wallet");
const sources = { a: holdings[0], b: holdings[1], c: holdings[2], d: holdings[3] };
const history = SYSVAR_INSTRUCTIONS_PUBKEY;
const manifest = JSON.parse(fs.readFileSync(path.join(build, "consumer/manifest.json")));
const layout = manifest.layouts.find((l) => l.name === "Snapshot");
const approvalLayout = manifest.layouts.find((l) => l.name === "ApprovalRecord");
const approvalRecord = key("approval record"),
  delegate = key("delegate");
const verify = (amount, program = producer, accounts = sources) =>
  issuer.createVerifyInstruction(
    { wallet: payer.publicKey.toBytes(), mint: mint.toBytes(), amount: BigInt(amount) },
    accounts,
    program,
  );
const apply = (i, at = 0, instructions = history, snapshot = snapshots[i]) =>
  client.createApplyInstruction({ at }, { instructions, snapshot }, consumers[i]);
const direct = (i, snapshot = snapshots[i]) =>
  client.createDirectInstruction({ snapshot, ...sources }, consumers[i]);
const transfer = (from, to, amount) =>
  token.createTransferCheckedInstruction(
    holdings[from],
    mint,
    holdings[to],
    payer.publicKey,
    BigInt(amount),
    0,
  );
const route = (target, at, extra) =>
  client.createForwardInstruction(
    { at },
    { consumer: consumers[target], instructions: history, snapshot: snapshots[target] },
    consumers[7],
    extra ? [extra] : [],
  );
const meta = (pubkey, isWritable) => ({ pubkey, isWritable, isSigner: false });
const invalid = (index, reason) => ({ InstructionError: [index, reason] });
function checkPlanner() {
  const proof = verify(100),
    use = apply(0),
    wrong = verify(99);
  const find = (draft, at, expected, fee = payer.publicKey) =>
    client.findAccountFact(draft, at, expected, fee);
  assert.equal(find([wrong, proof, use], 2, proof), 1);
  assert.equal(find([proof, wrong, use], 2, proof), 0);
  assert.equal(find([wrong, use], 1, proof), undefined);
  assert.equal(find([use, proof], 0, proof), undefined);
  assert.equal(find([verify(100, copies[1]), use], 1, proof), undefined);
  assert.equal(
    find([verify(100, producer, { ...sources, a: sources.b, b: sources.a }), use], 1, proof),
    undefined,
  );
  const signer = verify(100);
  signer.keys[0].isSigner = true;
  assert.equal(find([proof, use], 1, signer), undefined);
  assert.equal(find([proof, use], 1, signer, holdings[0]), 0);
  const withSysvar = verify(100, producer, { ...sources, a: history });
  assert.equal(find([withSysvar, use], 1, withSysvar), undefined);
  assert.throws(() => find([proof], 1, proof), RangeError);
}
function snapshotBytes(wallet, amount) {
  const bytes = Buffer.alloc(layout.totalSize);
  bytes[0] = layout.disc;
  bytes[1] = layout.version;
  Buffer.from(layout.layoutId, "hex").copy(bytes, 4);
  bytes.writeUInt32LE(1, 12);
  const offset = (name) => layout.fields.find((f) => f.name === name).offset;
  wallet.toBuffer().copy(bytes, offset("wallet"));
  mint.toBuffer().copy(bytes, offset("mint"));
  bytes.writeBigUInt64LE(BigInt(amount), offset("amount"));
  return bytes;
}
async function run() {
  checkPlanner();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hopper-account-facts-"));
  const port = Number(process.env.HOPPER_QUOTE_RPC_PORT || 18821);
  const args = [
    "--log",
    "--ledger",
    path.join(dir, "ledger"),
    "--bind-address",
    "127.0.0.1",
    "--rpc-port",
    String(port),
    "--faucet-port",
    String(port + 11),
    "--gossip-port",
    String(port + 12),
    "--dynamic-port-range",
    port + 13 + "-" + (port + 61),
  ];
  const programs = copies.map((pubkey, i) => {
    const file = path.join(build, i < 2 ? "issuer" : "consumer", "hopper_account_facts.so");
    args.push("--bpf-program", pubkey.toBase58(), file);
    return { key: pubkey.toBase58(), file, sha256: hash(fs.readFileSync(file)).toString("hex") };
  });
  function genesis(pubkey, owner, data) {
    const file = path.join(dir, pubkey.toBase58() + ".json");
    fs.writeFileSync(
      file,
      JSON.stringify({
        pubkey,
        account: {
          lamports: 100000000,
          owner,
          data: [data.toString("base64"), "base64"],
          rentEpoch: 0,
          executable: false,
        },
      }),
    );
    args.push("--account", pubkey.toBase58(), file);
  }
  genesis(payer.publicKey, SystemProgram.programId, Buffer.alloc(0));
  snapshots.forEach((s, i) => genesis(s, consumers[i], snapshotBytes(payer.publicKey, 0)));
  const wideRecords = Array.from({ length: 24 }, (_, i) => key("wide snapshot " + i));
  wideRecords.forEach((s, i) =>
    genesis(s, consumers[i % consumers.length], snapshotBytes(payer.publicKey, 0)),
  );
  genesis(wrongWallet, consumers[0], snapshotBytes(key("other owner"), 0));
  const approvalBytes = Buffer.alloc(approvalLayout.totalSize);
  approvalBytes[0] = approvalLayout.disc;
  approvalBytes[1] = approvalLayout.version;
  Buffer.from(approvalLayout.layoutId, "hex").copy(approvalBytes, 4);
  approvalBytes.writeUInt32LE(1, 12);
  for (const [name, address] of Object.entries({
    holding: holdings[0],
    mint,
    delegate,
    owner: payer.publicKey,
  })) {
    address.toBuffer().copy(approvalBytes, approvalLayout.fields.find((f) => f.name === name).offset);
  }
  genesis(approvalRecord, consumers[0], approvalBytes);
  genesis(delegate, SystemProgram.programId, Buffer.alloc(0));
  const initial = [10n, 20n, 30n, 40n, 15n, 8n],
    mintData = Buffer.alloc(token.MINT_SIZE);
  token.MintLayout.encode(
    {
      mintAuthorityOption: 0,
      mintAuthority: PublicKey.default,
      supply: 123n,
      decimals: 0,
      isInitialized: true,
      freezeAuthorityOption: 0,
      freezeAuthority: PublicKey.default,
    },
    mintData,
  );
  genesis(mint, token.TOKEN_PROGRAM_ID, mintData);
  holdings.forEach((h, i) => {
    const data = Buffer.alloc(token.ACCOUNT_SIZE);
    token.AccountLayout.encode(
      {
        mint,
        owner: payer.publicKey,
        amount: initial[i],
        delegateOption: 0,
        delegate: PublicKey.default,
        state: 1,
        isNativeOption: 0,
        isNative: 0n,
        delegatedAmount: 0n,
        closeAuthorityOption: 0,
        closeAuthority: PublicKey.default,
      },
      data,
    );
    genesis(h, token.TOKEN_PROGRAM_ID, data);
  });
  const rpc = new Connection("http://127.0.0.1:" + port, "confirmed");
  const logfile = path.join(dir, "validator.log"),
    log = fs.openSync(logfile, "w");
  const child = spawn(process.env.HOPPER_QUOTE_VALIDATOR || "solana-test-validator", args, {
    cwd: dir,
    stdio: ["ignore", log, log],
    windowsHide: true,
  });
  const ended = new Promise((resolve) => {
    child.once("exit", resolve);
    child.once("error", resolve);
  });
  const receipts = [];
  try {
    let ready = false;
    for (let i = 0; i < 90 && child.exitCode === null && !ready; i++) {
      try {
        ready = (await rpc.getSlot()) >= 5;
      } catch {}
      if (!ready) await delay(1000);
    }
    assert(ready, logfile);
    for (const { key: address, file } of programs) {
      const acc = await rpc.getAccountInfo(new PublicKey(address));
      assert(acc?.executable);
      const elf =
        acc.owner.toBase58() === "BPFLoaderUpgradeab1e11111111111111111111111"
          ? (await rpc.getAccountInfo(new PublicKey(acc.data.subarray(4, 36)))).data.subarray(45)
          : acc.data;
      assert.deepEqual(elf, fs.readFileSync(file));
    }
    async function send(label, instructions, error = null) {
      let block, msg, bytes;
      do {
        block = await rpc.getLatestBlockhash();
        msg = new TransactionMessage({
          payerKey: payer.publicKey,
          recentBlockhash: block.blockhash,
          instructions,
        }).compileToV0Message();
        const tx = new VersionedTransaction(msg);
        tx.sign([payer]);
        bytes = Buffer.from(tx.serialize());
        if (!receipts.some((r) => r.wireBase64 === bytes.toString("base64"))) break;
        await delay(200);
      } while (true);
      const signature = await rpc.sendRawTransaction(bytes, { skipPreflight: true });
      await rpc.confirmTransaction({ ...block, signature }, "confirmed");
      const result = await rpc.getTransaction(signature, {
        commitment: "confirmed",
        maxSupportedTransactionVersion: 0,
      });
      assert(result, label);
      assert.deepEqual(result.meta.err, error, label + " " + result.meta.logMessages.join(" "));
      assert.deepEqual(result.transaction.message.serialize(), msg.serialize());
      receipts.push({
        label,
        signature,
        slot: result.slot,
        cu: result.meta.computeUnitsConsumed,
        bytes: bytes.length,
        error,
        wireBase64: Buffer.from(bytes).toString("base64"),
        inner: result.meta.innerInstructions,
      });
      console.log(label, result.meta.computeUnitsConsumed, bytes.length);
    }
    async function records(n, value) {
      const accounts = await rpc.getMultipleAccountsInfo(snapshots.slice(0, n));
      accounts.forEach((a, i) => {
        assert(a.owner.equals(consumers[i]));
        assert.deepEqual(a.data, snapshotBytes(payer.publicKey, value));
      });
    }
    for (const n of [1, 2, 4, 8]) {
      const indices = Array.from({ length: n }, (_, i) => i);
      // Give both forms identical, different-from-result starting output bytes.
      const reset = [transfer(0, 4, 1), ...indices.map((i) => direct(i)), transfer(4, 0, 1)];
      await send("reset for direct " + n, reset);
      await records(n, 99);
      await send(
        "direct " + n,
        indices.map((i) => direct(i)),
      );
      await records(n, 100);
      await send("reset for shared " + n, reset);
      await records(n, 99);
      const prove = verify(100),
        shared = [prove, ...indices.map((i) => apply(i))];
      for (let i = 1; i < shared.length; i++)
        assert.equal(client.findAccountFact(shared, i, prove, payer.publicKey), 0);
      await send("shared " + n, shared);
      await records(n, 100);
    }
    await send("incorrect aggregate", [verify(101), apply(0)], invalid(0, "InvalidArgument"));
    await send(
      "duplicate holding",
      [verify(100, producer, { ...sources, d: sources.a }), apply(0)],
      invalid(0, "InvalidArgument"),
    );
    await send("other issuer", [verify(100, copies[1]), apply(0)], invalid(1, "IncorrectProgramId"));
    await send(
      "wrong wallet record",
      [verify(100), apply(0, 0, history, wrongWallet)],
      invalid(1, "InvalidArgument"),
    );
    await send("wrong sysvar", [verify(100), apply(0, 0, mint)], invalid(1, "UnsupportedSysvar"));
    await send("future assertion", [apply(0, 1), verify(100)], invalid(0, "InvalidArgument"));
    await send("current assertion", [verify(100), apply(0, 1)], invalid(1, "InvalidArgument"));
    const previous = verify(100),
      stale = [previous, transfer(0, 4, 5), apply(0)];
    assert.equal(client.findAccountFact(stale, 2, previous, payer.publicKey), undefined);
    await send("transfer in window", stale, invalid(2, "InvalidAccountData"));
    await send("CPI consumer", [previous, route(0, 0)]);
    await records(1, 100);
    const exposed = [previous, route(0, 0, meta(holdings[0], true))];
    assert.equal(client.findAccountFact(exposed, 1, previous, payer.publicKey), undefined);
    await send("outer writer during CPI", exposed, invalid(1, "InvalidAccountData"));
    const promoted = [previous, route(0, 0, meta(holdings[0], false)), transfer(0, 4, 1)];
    assert.equal(client.findAccountFact(promoted, 1, previous, payer.publicKey), undefined);
    await send("runtime promotes outer read", promoted, invalid(1, "InvalidAccountData"));
    const after = [previous, apply(0), transfer(0, 4, 5)];
    assert.equal(client.findAccountFact(after, 1, previous, payer.publicKey), 0);
    await send("write after consumption", after);
    const fresh = verify(100),
      before = [transfer(4, 0, 5), fresh, apply(1, 1)];
    assert.equal(client.findAccountFact(before, 2, fresh, payer.publicKey), 1);
    await send("write before verification", before);
    const refreshed = verify(95),
      refresh = [previous, transfer(0, 4, 5), refreshed, apply(0, 2), route(1, 2)];
    assert.equal(client.findAccountFact(refresh, 4, refreshed, payer.publicKey), 2);
    assert.equal(client.findAccountFact(refresh, 4, previous, payer.publicKey), undefined);
    await send("reverify then consume through CPI", refresh);
    await records(2, 95);
    const unrelated = [verify(95), transfer(4, 5, 2), apply(2)];
    assert.equal(client.findAccountFact(unrelated, 2, unrelated[0], payer.publicKey), 0);
    await send("unrelated transfer in window", unrelated);
    const approve = (amount, to = delegate) =>
      token.createApproveCheckedInstruction(holdings[0], mint, to, payer.publicKey, BigInt(amount), 0);
    const revoke = token.createRevokeInstruction(holdings[0], payer.publicKey);
    const recordApproval = client.createRecordApprovalInstruction(
      { at: 0 },
      { instructions: history, record: approvalRecord },
      consumers[0],
    );
    async function revokedSnapshot(value) {
      const [record, source] = await rpc.getMultipleAccountsInfo([approvalRecord, holdings[0]]);
      const expected = Buffer.from(approvalBytes);
      expected.writeBigUInt64LE(value, approvalLayout.fields.find((f) => f.name === "amount").offset);
      assert.deepEqual(record.data, expected);
      const holding = token.unpackAccount(holdings[0], source);
      assert.equal(holding.delegate, null);
      assert.equal(holding.delegatedAmount, 0n);
    }
    assert.equal(
      client.findAccountFact([approve(7), recordApproval, revoke], 1, approve(7), payer.publicKey),
      0,
    );
    await send("consume SPL approval then revoke", [approve(7), recordApproval, revoke]);
    await revokedSnapshot(7n);
    const staleApproval = [approve(9), revoke, recordApproval];
    assert.equal(client.findAccountFact(staleApproval, 2, approve(9), payer.publicKey), undefined);
    await send("revoked SPL approval", staleApproval, invalid(2, "InvalidAccountData"));
    await send(
      "different SPL delegate",
      [approve(9, holdings[5]), recordApproval],
      invalid(1, "InvalidArgument"),
    );
    await send(
      "different SPL operation",
      [transfer(0, 4, 2), recordApproval],
      invalid(1, "InvalidInstructionData"),
    );
    await revokedSnapshot(7n);
    await send("record live SPL approval", [approve(17), recordApproval]);
    const wideReceipts = [];
    async function wideSend(label, ixs, error = null) {
      let block, signed;
      do {
        block = await rpc.getLatestBlockhash();
        signed = signedV1(kitDeps, block, [payer], ixs);
        if (!wideReceipts.some((r) => r.signature === signed.signature)) break;
        await delay(200);
      } while (true);
      const receipt = await landV1Wire(rpc, block, signed, label, error);
      const v0 = { ...draftV1(kitDeps, block, payer.publicKey.toBase58(), ixs), version: 0 };
      delete v0.config;
      receipt.v0Bytes = kitDeps("@solana/kit").getTransactionMessageSize(v0);
      receipt.bytes = signed.wire.length;
      wideReceipts.push(receipt);
      console.log(label, receipt.cu, receipt.bytes, "v0", receipt.v0Bytes);
    }
    const directWide = wideRecords.map((s, i) => direct(i % consumers.length, s));
    const sharedWide = [verify(95), ...wideRecords.map((s, i) => apply(i % consumers.length, 0, history, s))];
    async function checkWide(value, commitment = "confirmed") {
      const accounts = await rpc.getMultipleAccountsInfo(wideRecords, {
        commitment,
        minContextSlot: wideReceipts.at(-1).slot,
      });
      accounts.forEach((a, i) => {
        assert(a.owner.equals(consumers[i % consumers.length]));
        assert.deepEqual(a.data, snapshotBytes(payer.publicKey, value));
      });
      return accounts;
    }
    const resetWide = [transfer(0, 4, 1), ...directWide, transfer(4, 0, 1)];
    await wideSend("reset before 24 direct", resetWide);
    await checkWide(94);
    await wideSend("direct 24 outputs", directWide);
    await checkWide(95);
    await wideSend("reset before 24 shared", resetWide);
    await checkWide(94);
    await wideSend("shared 24 outputs", sharedWide);
    await checkWide(95);
    await wideSend(
      "v1 rejects intervening transfer",
      [verify(95), transfer(0, 4, 1), sharedWide[1]],
      invalid(2, "InvalidAccountData"),
    );
    let finalized = false;
    for (let i = 0; i < 100 && !finalized; i++) {
      const statuses = await rpc.getSignatureStatuses([...receipts, ...wideReceipts].map((r) => r.signature));
      finalized = statuses.value.every((s) => s?.confirmationStatus === "finalized");
      if (!finalized) await delay(500);
    }
    assert(finalized);
    const keys = [...snapshots, wrongWallet, ...holdings];
    const ending = await rpc.getMultipleAccountsInfoAndContext(keys, {
      commitment: "finalized",
      minContextSlot: wideReceipts.at(-1).slot,
    });
    ending.value
      .slice(0, 8)
      .forEach((a, i) => assert.deepEqual(a.data, snapshotBytes(payer.publicKey, i < 3 ? 95 : 100)));
    assert.deepEqual(ending.value[8].data, snapshotBytes(key("other owner"), 0));
    assert.deepEqual(
      ending.value.slice(9).map((a, i) => token.unpackAccount(holdings[i], a).amount),
      [5n, 20n, 30n, 40n, 18n, 10n],
    );
    const approved = token.unpackAccount(holdings[0], ending.value[9]);
    assert(approved.delegate.equals(delegate));
    assert.equal(approved.delegatedAmount, 17n);
    const approvalInfo = await rpc.getAccountInfo(approvalRecord, {
      commitment: "finalized",
      minContextSlot: receipts.at(-1).slot,
    });
    approvalBytes.writeBigUInt64LE(17n, approvalLayout.fields.find((f) => f.name === "amount").offset);
    assert(approvalInfo.owner.equals(consumers[0]));
    assert.deepEqual(approvalInfo.data, approvalBytes);
    const wide = await checkWide(95, "finalized");
    const files = ["issuer", "consumer"].map((role) =>
      fs.readFileSync(path.join(build, role, "manifest.json")),
    );
    const report = {
      cluster: "localnet",
      genesis: await rpc.getGenesisHash(),
      version: await rpc.getVersion(),
      finalizedSlot: ending.context.slot,
      programs: programs.map(({ key, sha256 }) => ({ key, sha256 })),
      manifestSha256: files.map((f) => hash(f).toString("hex")),
      receipts,
      wide: {
        receipts: wideReceipts,
        accounts: wide.map((a, i) => ({
          key: wideRecords[i].toBase58(),
          owner: a.owner.toBase58(),
          dataHex: a.data.toString("hex"),
        })),
      },
      approval: {
        key: approvalRecord.toBase58(),
        owner: consumers[0].toBase58(),
        dataHex: approvalBytes.toString("hex"),
      },
      accounts: ending.value.map((a, i) => ({
        key: keys[i].toBase58(),
        owner: a.owner.toBase58(),
        dataHex: a.data.toString("hex"),
      })),
    };
    fs.writeFileSync(path.join(build, "localnet.json"), JSON.stringify(report, null, 2) + "\n");
  } finally {
    if (child.exitCode === null) child.kill();
    await ended;
    fs.closeSync(log);
  }
}
run().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
