// node scripts/replay-account-facts.cjs <npm project> [archive] [Kit project] [--report file]
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { createHash, createPublicKey, verify } = require("node:crypto");
const { createRequire } = require("node:module");
const project = path.resolve(process.argv[2]);
const archive = path.resolve(process.argv[3] || path.join(__dirname, "../audit/account-facts-2026-11-29"));
const deps = createRequire(path.join(project, "package.json"));
const { PublicKey, VersionedTransaction, TransactionInstruction, SYSVAR_INSTRUCTIONS_PUBKEY } =
  deps("@solana/web3.js");
const kitDeps = createRequire(path.join(path.resolve(process.argv[4] || project), "package.json"));
const kit = kitDeps("@solana/kit");
const reader = require("./signed-solana-message.cjs")(deps, kit);
const token = deps("@solana/spl-token");
const bs58 = createRequire(deps.resolve("@solana/web3.js"))("bs58");
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
function replay(run) {
  for (const [i, role] of ["issuer", "consumer"].entries()) {
    assert.equal(hash(fs.readFileSync(path.join(archive, role + "-manifest.json"))), run.manifestSha256[i]);
  }
  const programs = run.programs.map((p) => p.key),
    snapshots = run.accounts.slice(0, 9),
    holdings = run.accounts.slice(9);
  const holdingIds = holdings.map((a) => a.key),
    snapshotIds = snapshots.map((a) => a.key);
  const balances = [10n, 20n, 30n, 40n, 15n, 8n],
    saved = Array(9).fill(0n);
  const sysvar = SYSVAR_INSTRUCTIONS_PUBKEY.toBase58(),
    tokenId = token.TOKEN_PROGRAM_ID.toBase58();
  const mint = Buffer.from(holdings[0].dataHex, "hex").subarray(0, 32);
  const owner = Buffer.from(holdings[0].dataHex, "hex").subarray(32, 64);
  const wallet = new PublicKey(owner).toBase58();
  const layout = JSON.parse(fs.readFileSync(path.join(archive, "consumer-manifest.json"))).layouts.find(
    (l) => l.name === "Snapshot",
  );
  const position = (name) => layout.fields.find((f) => f.name === name).offset;
  const approvalLayout = JSON.parse(
    fs.readFileSync(path.join(archive, "consumer-manifest.json")),
  ).layouts.find((l) => l.name === "ApprovalRecord");
  const approvalData = Buffer.from(run.approval.dataHex, "hex");
  const approvalKeys = ["holding", "mint", "delegate", "owner"].map((name) => {
    const pos = approvalLayout.fields.find((f) => f.name === name).offset;
    return new PublicKey(approvalData.subarray(pos, pos + 32)).toBase58();
  });
  assert.deepEqual(
    [approvalKeys[0], approvalKeys[1], approvalKeys[3]],
    [holdingIds[0], new PublicKey(mint).toBase58(), wallet],
  );
  let allowance = 0n,
    approvalSnapshot = 0n;
  function check(condition, reason) {
    if (!condition) throw new Refusal(reason);
  }
  class Refusal extends Error {}
  assert.equal(new Set(run.receipts.map((r) => r.signature)).size, run.receipts.length);
  function measured(label) {
    const receipt = run.receipts.find((r) => r.label === label);
    assert(receipt && !receipt.error, label);
    const message = VersionedTransaction.deserialize(Buffer.from(receipt.wireBase64, "base64")).message;
    const grants = message.staticAccountKeys.map((key, i) => [
      key.toBase58(),
      message.isAccountSigner(i),
      message.isAccountWritable(i),
    ]);
    return { receipt, message, grants };
  }
  for (const count of [1, 2, 4, 8]) {
    const direct = measured("direct " + count),
      shared = measured("shared " + count);
    assert.equal(direct.message.compiledInstructions.length, count);
    assert.equal(shared.message.compiledInstructions.length, count + 1);
    assert.equal(
      shared.message.staticAccountKeys[shared.message.compiledInstructions[0].programIdIndex].toBase58(),
      programs[0],
    );
    const extras = shared.grants.filter(([key]) => key === sysvar || key === programs[0]).sort();
    assert.deepEqual(
      extras,
      [
        [sysvar, false, false],
        [programs[0], false, false],
      ].sort(),
    );
    assert.deepEqual(
      direct.grants.sort(),
      shared.grants.filter(([key]) => key !== sysvar && key !== programs[0]).sort(),
    );
    for (let i = 0; i < count; i++) {
      const ix = direct.message.compiledInstructions[i],
        consumer = shared.message.compiledInstructions[i + 1];
      assert.equal(direct.message.staticAccountKeys[ix.programIdIndex].toBase58(), programs[i + 2]);
      assert.equal(shared.message.staticAccountKeys[consumer.programIdIndex].toBase58(), programs[i + 2]);
      assert.deepEqual(
        ix.accountKeyIndexes.map((j) => direct.message.staticAccountKeys[j].toBase58()),
        [snapshotIds[i], ...holdingIds.slice(0, 4)],
      );
      assert.deepEqual(
        consumer.accountKeyIndexes.map((j) => shared.message.staticAccountKeys[j].toBase58()),
        [sysvar, snapshotIds[i]],
      );
    }
  }
  for (const receipt of run.receipts) {
    const bytes = Buffer.from(receipt.wireBase64, "base64");
    const tx = VersionedTransaction.deserialize(bytes),
      m = tx.message;
    assert.equal(bytes.length, receipt.bytes);
    assert(receipt.slot <= run.finalizedSlot);
    assert.equal((bs58.default ?? bs58).encode(tx.signatures[0]), receipt.signature);
    assert.equal(m.header.numRequiredSignatures, 1);
    const publicKey = createPublicKey({
      key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), m.staticAccountKeys[0].toBuffer()]),
      format: "der",
      type: "spki",
    });
    assert(verify(null, m.serialize(), publicKey, tx.signatures[0]));
    assert.equal(m.staticAccountKeys[0].toBase58(), wallet);
    const instructions = m.compiledInstructions.map((ix) => ({
      data: Buffer.from(ix.data),
      program: m.staticAccountKeys[ix.programIdIndex].toBase58(),
      keys: ix.accountKeyIndexes.map((i) => m.staticAccountKeys[i].toBase58()),
      writers: ix.accountKeyIndexes
        .filter((i) => m.isAccountWritable(i))
        .map((i) => m.staticAccountKeys[i].toBase58()),
    }));
    const local = [...balances],
      output = [...saved];
    let localAllowance = allowance,
      recordedApproval = approvalSnapshot;
    let error = null;
    for (const [i, ix] of instructions.entries()) {
      try {
        if (ix.program === tokenId) {
          if (ix.data[0] === 13) {
            assert.equal(ix.data.length, 10);
            assert.equal(ix.data[9], 0);
            assert.equal(ix.keys[0], holdingIds[0]);
            assert.equal(ix.keys[1], approvalKeys[1]);
            assert.equal(ix.keys[3], wallet);
            assert(ix.writers.includes(holdingIds[0]));
            localAllowance = ix.data.readBigUInt64LE(1);
            continue;
          }
          if (ix.data[0] === 5) {
            assert.deepEqual(ix.keys, [holdingIds[0], wallet]);
            assert(ix.writers.includes(holdingIds[0]));
            localAllowance = 0n;
            continue;
          }
          assert.equal(ix.data[0], 12);
          assert.equal(ix.data.length, 10);
          assert.equal(ix.data[9], 0);
          assert.equal(ix.keys[1], new PublicKey(mint).toBase58());
          assert.equal(ix.keys[3], wallet);
          const from = holdingIds.indexOf(ix.keys[0]),
            to = holdingIds.indexOf(ix.keys[2]),
            amount = ix.data.readBigUInt64LE(1);
          assert(from >= 0 && to >= 0 && local[from] >= amount);
          assert(ix.writers.includes(ix.keys[0]) && ix.writers.includes(ix.keys[2]));
          local[from] -= amount;
          local[to] += amount;
          continue;
        }
        function sum(keys) {
          assert.equal(keys.length, 4);
          check(new Set(keys).size === 4, "InvalidArgument");
          return keys.reduce((acc, k) => {
            const index = holdingIds.indexOf(k);
            assert(index >= 0);
            return acc + local[index];
          }, 0n);
        }
        if (programs.slice(0, 2).includes(ix.program)) {
          assert.equal(ix.data[0], 0);
          assert.equal(ix.data.length, 73);
          assert.deepEqual(ix.data.subarray(1, 33), owner);
          assert.deepEqual(ix.data.subarray(33, 65), mint);
          check(sum(ix.keys) === ix.data.readBigUInt64LE(65), "InvalidArgument");
          continue;
        }
        assert(programs.slice(2).includes(ix.program));
        if (ix.data[0] === 3) {
          assert.deepEqual(ix.keys, [sysvar, run.approval.key]);
          assert.equal(ix.program, run.approval.owner);
          assert(ix.writers.includes(run.approval.key));
          const at = ix.data.readUInt16LE(1),
            fact = instructions[at];
          assert(at < i);
          assert.equal(fact.program, tokenId);
          check(fact.data[0] === 13, "InvalidInstructionData");
          for (const intervening of instructions.slice(at + 1, i + 1)) {
            check(!intervening.writers.some((k) => fact.keys.includes(k)), "InvalidAccountData");
          }
          check(
            fact.keys.every((k, index) => k === approvalKeys[index]),
            "InvalidArgument",
          );
          assert.equal(fact.data.readBigUInt64LE(1), localAllowance);
          recordedApproval = localAllowance;
          continue;
        }
        if (ix.data[0] === 1) {
          const page = snapshotIds.indexOf(ix.keys[0]);
          assert(page >= 0);
          assert.equal(snapshots[page].owner, ix.program);
          assert(ix.writers.includes(ix.keys[0]));
          output[page] = sum(ix.keys.slice(1));
          continue;
        }
        let [source, outputKey] = ix.keys,
          consumer = ix.program;
        if (ix.data[0] === 2) {
          [consumer, source, outputKey] = ix.keys;
          const cpi = receipt.inner.find((group) => group.index === i)?.instructions[0];
          assert(cpi);
          assert.equal(m.staticAccountKeys[cpi.programIdIndex].toBase58(), consumer);
          assert.deepEqual(
            cpi.accounts.map((j) => m.staticAccountKeys[j].toBase58()),
            [source, outputKey],
          );
        } else {
          assert.equal(ix.data[0], 0);
        }
        const target = snapshotIds.indexOf(outputKey);
        assert(target >= 0 && snapshots[target].owner === consumer);
        assert(ix.writers.includes(outputKey));
        assert.equal(ix.data.length, 3);
        const at = ix.data.readUInt16LE(1);
        check(source === sysvar, "UnsupportedSysvar");
        check(at < i, "InvalidArgument");
        const fact = instructions[at];
        check(fact.program === programs[0], "IncorrectProgramId");
        for (const intervening of instructions.slice(at + 1, i + 1)) {
          check(!intervening.writers.some((k) => fact.keys.includes(k)), "InvalidAccountData");
        }
        const record = Buffer.from(snapshots[target].dataHex, "hex");
        check(
          record.subarray(position("wallet"), position("wallet") + 32).equals(fact.data.subarray(1, 33)),
          "InvalidArgument",
        );
        check(
          record.subarray(position("mint"), position("mint") + 32).equals(fact.data.subarray(33, 65)),
          "InvalidArgument",
        );
        output[target] = fact.data.readBigUInt64LE(65);
      } catch (e) {
        if (!(e instanceof Refusal)) throw e;
        error = { InstructionError: [i, e.message] };
        break;
      }
    }
    assert.deepEqual(error, receipt.error, receipt.label);
    if (!error) {
      balances.splice(0, balances.length, ...local);
      saved.splice(0, saved.length, ...output);
      allowance = localAllowance;
      approvalSnapshot = recordedApproval;
    }
  }
  assert.deepEqual(saved, [95n, 95n, 95n, 100n, 100n, 100n, 100n, 100n, 0n]);
  assert.deepEqual(balances, [5n, 20n, 30n, 40n, 18n, 10n]);
  assert.equal(approvalSnapshot, 17n);
  assert.equal(allowance, 17n);
  assert.equal(
    approvalData.readBigUInt64LE(approvalLayout.fields.find((f) => f.name === "amount").offset),
    approvalSnapshot,
  );
  snapshots.forEach((a, i) =>
    assert.equal(Buffer.from(a.dataHex, "hex").readBigUInt64LE(position("amount")), saved[i]),
  );
  holdings.forEach((a, i) => {
    assert.equal(a.owner, tokenId);
    const h = token.AccountLayout.decode(Buffer.from(a.dataHex, "hex"));
    assert.deepEqual(h.mint.toBuffer(), mint);
    assert.equal(h.owner.toBase58(), wallet);
    assert.equal(h.amount, balances[i]);
    if (i === 0) {
      assert.equal(h.delegateOption, 1);
      assert.equal(h.delegate.toBase58(), approvalKeys[2]);
      assert.equal(h.delegatedAmount, allowance);
    }
  });
  const wideIds = run.wide.accounts.map((a) => a.key);
  assert.equal(wideIds.length, 24);
  assert.equal(new Set(wideIds).size, 24);
  const recorded = Array(24).fill(0n);
  for (const receipt of run.wide.receipts) {
    const tx = reader.decode(receipt);
    reader.verifySignatures(tx);
    assert.equal(reader.signature(tx), receipt.signature);
    assert.deepEqual(tx.signers, [wallet]);
    assert.equal(Buffer.from(receipt.wireBase64, "base64").length, receipt.bytes);
    assert(receipt.slot <= run.finalizedSlot);
    const ixs = tx.instructions.map(
      (ix) =>
        new TransactionInstruction({
          programId: new PublicKey(tx.keys[ix.program]),
          data: ix.data,
          keys: Array.from(ix.accounts, (j) => ({
            pubkey: new PublicKey(tx.keys[j]),
            isSigner: tx.signers.includes(tx.keys[j]),
            isWritable: tx.writable(j),
          })),
        }),
    );
    const asV0 = {
      version: 0,
      feePayer: { address: wallet },
      lifetimeConstraint: { blockhash: "11111111111111111111111111111111", lastValidBlockHeight: 0n },
      instructions: ixs.map((ix) => kitDeps("@solana/compat").fromLegacyTransactionInstruction(ix)),
    };
    assert.equal(kit.getTransactionMessageSize(asV0), receipt.v0Bytes);
    const nextBalances = balances.slice(),
      nextRecords = recorded.slice();
    let error = null,
      visits = 0;
    for (const [i, ix] of ixs.entries()) {
      const keys = ix.keys.map((k) => k.pubkey.toBase58()),
        program = ix.programId.toBase58();
      if (program === tokenId) {
        assert.equal(ix.data.toString("hex"), "0c010000000000000000");
        assert.equal(keys[1], approvalKeys[1]);
        assert.equal(keys[3], wallet);
        const from = holdingIds.indexOf(keys[0]),
          to = holdingIds.indexOf(keys[2]);
        assert(from >= 0 && to >= 0 && nextBalances[from] > 0n);
        nextBalances[from]--;
        nextBalances[to]++;
      } else if (program === programs[0]) {
        assert.deepEqual(keys, holdingIds.slice(0, 4));
        assert.equal(ix.data[0], 0);
        assert.deepEqual(ix.data.subarray(1, 33), owner);
        assert.deepEqual(ix.data.subarray(33, 65), mint);
        assert.equal(
          ix.data.readBigUInt64LE(65),
          nextBalances.slice(0, 4).reduce((a, b) => a + b),
        );
      } else {
        const direct = ix.data[0] === 1,
          key = keys[direct ? 0 : 1],
          pos = wideIds.indexOf(key);
        assert.equal(pos, visits++);
        assert.equal(program, programs[2 + (pos % 8)]);
        assert(ix.keys[direct ? 0 : 1].isWritable);
        if (direct) {
          assert.deepEqual(keys.slice(1), holdingIds.slice(0, 4));
          nextRecords[pos] = nextBalances.slice(0, 4).reduce((a, b) => a + b);
        } else {
          assert.equal(keys[0], sysvar);
          assert.equal(ix.data.toString("hex"), "000000");
          assert(ixs[0].programId.toBase58() === programs[0]);
          if (
            ixs
              .slice(1, i + 1)
              .some((m) =>
                m.keys.some((k) => k.isWritable && holdingIds.slice(0, 4).includes(k.pubkey.toBase58())),
              )
          ) {
            error = { InstructionError: [i, "InvalidAccountData"] };
            break;
          }
          nextRecords[pos] = ixs[0].data.readBigUInt64LE(65);
        }
      }
    }
    assert.deepEqual(error, receipt.error, receipt.label);
    if (!error) {
      assert.equal(visits, 24);
      const value = receipt.label.startsWith("reset") ? 94n : 95n;
      assert(nextRecords.every((amount) => amount === value));
      assert.equal(new Set(recorded).size, 1);
      assert.notEqual(recorded[0], value);
      recorded.splice(0, 24, ...nextRecords);
      balances.splice(0, balances.length, ...nextBalances);
    }
  }
  assert.deepEqual(balances, [5n, 20n, 30n, 40n, 18n, 10n]);
  run.wide.accounts.forEach((a, i) => {
    assert.equal(a.owner, programs[2 + (i % 8)]);
    assert.equal(recorded[i], 95n);
    assert.deepEqual(Buffer.from(a.dataHex, "hex"), Buffer.from(snapshots[0].dataHex, "hex"));
  });
  console.log(
    "Verified",
    run.receipts.length + run.wide.receipts.length,
    "signed v0/v1 transactions, CPI accounts and finalized records.",
  );
}

if (process.argv[5] === "--report") {
  replay(JSON.parse(fs.readFileSync(process.argv[6])));
} else {
  compareLedgers();
}

function compareLedgers() {
  const reports = ["localnet.json", "crosscheck-localnet.json"].map((name) =>
    JSON.parse(fs.readFileSync(path.join(archive, name))),
  );
  for (const report of reports) replay(report);
  const [first, second] = reports;
  assert.notEqual(first.genesis, second.genesis);
  for (const field of ["programs", "accounts", "approval", "manifestSha256"])
    assert.deepEqual(first[field], second[field]);
  const outcomes = (report) =>
    report.receipts.map(({ label, cu, bytes, error }) => ({ label, cu, bytes, error }));
  assert.deepEqual(outcomes(first), outcomes(second));
  assert.deepEqual(first.wide.accounts, second.wide.accounts);
  assert.deepEqual(outcomes(first.wide), outcomes(second.wide));
  console.log("Both independent ledgers reproduced all results.");
}
