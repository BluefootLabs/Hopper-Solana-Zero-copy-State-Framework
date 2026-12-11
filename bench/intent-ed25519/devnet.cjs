// Run with the cluster-init fixture deployed and @anchor-lang/core 1.2.0 installed.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { web3: w } = require("@anchor-lang/core");

function integer(value, width) {
  const bytes = Buffer.alloc(width);
  if (width === 8) bytes.writeBigUInt64LE(BigInt(value));
  else bytes.writeUIntLE(value, 0, width);
  return bytes;
}

async function main() {
  const [address, payerFile, elfFile, output] = process.argv.slice(2);
  if (!output || fs.existsSync(output))
    throw Error(
      "expected program address, devnet payer, ELF and new receipt path",
    );
  const rpc = new w.Connection("https://api.devnet.solana.com", "finalized");
  const genesis = await rpc.getGenesisHash();
  assert.equal(genesis, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG");
  const program = new w.PublicKey(address);
  const elf = fs.readFileSync(elfFile);
  const executable = await rpc.getAccountInfo(program);
  assert(executable.executable && executable.data.readUInt32LE() === 2);
  const programData = new w.PublicKey(executable.data.subarray(4, 36));
  async function deployment() {
    const data = await rpc.getAccountInfo(programData);
    assert.equal(
      data.owner.toBase58(),
      "BPFLoaderUpgradeab1e11111111111111111111111",
    );
    assert.equal(data.data.readUInt32LE(), 3);
    assert.deepEqual(data.data.subarray(45, 45 + elf.length), elf);
    assert(data.data.subarray(45 + elf.length).every((b) => b === 0));
    return Number(data.data.readBigUInt64LE(4));
  }
  const deploymentSlot = await deployment();
  const payer = w.Keypair.fromSecretKey(
    Uint8Array.from(JSON.parse(fs.readFileSync(payerFile))),
  );
  const authority = w.Keypair.generate();
  const recipient = w.Keypair.generate().publicKey;
  const [funds, bump] = w.PublicKey.findProgramAddressSync(
    [Buffer.from("funds"), authority.publicKey.toBuffer()],
    program,
  );
  const system = w.SystemProgram.programId;
  const rent = await rpc.getMinimumBalanceForRentExemption(0);
  const records = [];
  async function submit(name, instructions, signers = [], fails = false) {
    const latest = await rpc.getLatestBlockhash();
    const tx = new w.Transaction({ feePayer: payer.publicKey, ...latest }).add(
      ...instructions,
    );
    tx.sign(payer, ...signers);
    const signature = await rpc.sendRawTransaction(tx.serialize(), {
      skipPreflight: fails,
    });
    let executed;
    for (let attempt = 0; attempt < 100; attempt++) {
      executed = await rpc.getTransaction(signature, {
        commitment: "finalized",
        maxSupportedTransactionVersion: 0,
      });
      if (executed) break;
      await new Promise((resolve) => setTimeout(resolve, 1200));
    }
    assert(executed && executed.meta, signature);
    if (fails)
      assert.deepEqual(executed.meta.err, {
        InstructionError: [1, "InvalidInstructionData"],
      });
    else assert.equal(executed.meta.err, null);
    records.push({
      name,
      signature,
      slot: executed.slot,
      error: executed.meta.err,
      transactionCU: executed.meta.computeUnitsConsumed,
    });
  }
  const meta = (pubkey, isWritable, isSigner = false) => ({
    pubkey,
    isWritable,
    isSigner,
  });
  const init = new w.TransactionInstruction({
    programId: program,
    keys: [meta(authority.publicKey, true, true)],
    data: Buffer.from("init"),
  });
  await submit(
    "initialize",
    [
      w.SystemProgram.createAccount({
        fromPubkey: payer.publicKey,
        newAccountPubkey: authority.publicKey,
        programId: program,
        space: 92,
        lamports: await rpc.getMinimumBalanceForRentExemption(92),
      }),
      init,
      ...[funds, recipient].map((toPubkey) =>
        w.SystemProgram.transfer({
          fromPubkey: payer.publicKey,
          toPubkey,
          lamports: rent + 1000,
        }),
      ),
    ],
    [authority],
  );
  const amount = 37;
  const window = Buffer.concat([integer(0, 8), Buffer.alloc(8, 255)]);
  const transfer = Buffer.concat([integer(2, 4), integer(amount, 8)]);
  const message = Buffer.concat([
    Buffer.from("HOPPER-INTENT-V1"),
    Buffer.alloc(32, 0x5a),
    program.toBuffer(),
    authority.publicKey.toBuffer(),
    system.toBuffer(),
    integer(2, 2),
    integer(1, 8),
    integer(0, 8),
    window,
    integer(2, 2),
    integer(12, 4),
    funds.toBuffer(),
    Buffer.from([3]),
    recipient.toBuffer(),
    Buffer.from([1]),
    transfer,
  ]);
  const proof = w.Ed25519Program.createInstructionWithPrivateKey({
    privateKey: authority.secretKey,
    message,
  });
  const call = new w.TransactionInstruction({
    programId: program,
    keys: [
      meta(authority.publicKey, true),
      meta(funds, true),
      meta(recipient, true),
      meta(system, false),
      meta(w.SYSVAR_INSTRUCTIONS_PUBKEY, false),
    ],
    data: Buffer.concat([window, integer(amount, 8), Buffer.from([bump, 0])]),
  });
  async function state() {
    const [a, f, r] = await rpc.getMultipleAccountsInfo([
      authority.publicKey,
      funds,
      recipient,
    ]);
    assert(a.owner.equals(program));
    return {
      nonce: Number(a.data.readBigUInt64LE(16)),
      funds: f.lamports,
      recipient: r.lamports,
      authoritySha256: createHash("sha256").update(a.data).digest("hex"),
    };
  }
  const before = await state();
  assert.equal(before.nonce, 0);
  await submit("transfer", [proof, call]);
  const after = await state();
  assert.equal(after.nonce, 1);
  assert.equal(before.funds - after.funds, amount);
  assert.equal(after.recipient - before.recipient, amount);
  // A different transaction signature lets the identical proof reach the program again.
  await submit(
    "replay",
    [
      proof,
      call,
      w.ComputeBudgetProgram.setComputeUnitLimit({ units: 200000 }),
    ],
    [],
    true,
  );
  assert.deepEqual(await state(), after);
  assert.equal(await deployment(), deploymentSlot);
  fs.writeFileSync(
    output,
    JSON.stringify(
      {
        genesis,
        program: address,
        deploymentSlot,
        elfSha256: createHash("sha256").update(elf).digest("hex"),
        authority: authority.publicKey.toBase58(),
        funds: funds.toBase58(),
        recipient: recipient.toBase58(),
        before,
        after,
        transactions: records,
      },
      null,
      2,
    ) + "\n",
    { flag: "wx" },
  );
}
main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
