// Replay against a temporary validator started with this treasury at PROGRAM
// and the supplied test key as its genesis mint.
const { Connection, Keypair, PublicKey, SystemProgram, Transaction, TransactionInstruction, sendAndConfirmTransaction } = require("@solana/web3.js");
const fs = require("fs");
const assert = require("assert/strict");

async function main() {
  const port = Number(process.argv[3] || 21367);
  const connection = new Connection(`http://127.0.0.1:${port}`, "confirmed");
  const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(process.argv[2]))));
  const program = new PublicKey("8VWGXJZJJy9gRVtkNc8AfbwHwXkoAUbuaGeohRZC9SjC");
  const wallet = Keypair.generate();
  const [treasury, bump] = PublicKey.findProgramAddressSync([Buffer.from("treasury"), wallet.publicKey.toBuffer()], program);
  await sendAndConfirmTransaction(connection, new Transaction().add(SystemProgram.transfer({
    fromPubkey: payer.publicKey, toPubkey: wallet.publicKey, lamports: 100000000,
  })), [payer]);
  const meta = (pubkey, isSigner, isWritable) => ({pubkey, isSigner, isWritable});
  const keys = [meta(wallet.publicKey, true, true), meta(treasury, false, true), meta(SystemProgram.programId, false, false)];
  const rows = {};
  async function send(name, bytes, error) {
    const tx = new Transaction().add(new TransactionInstruction({programId: program, keys, data: bytes}));
    tx.feePayer = payer.publicKey;
    const block = await connection.getLatestBlockhash();
    tx.recentBlockhash = block.blockhash;
    tx.sign(payer, wallet);
    const signature = await connection.sendRawTransaction(tx.serialize(), {skipPreflight: true});
    const confirmation = await connection.confirmTransaction({...block, signature}, "confirmed");
    assert.deepEqual(confirmation.value.err, error);
    const receipt = await connection.getTransaction(signature, {commitment: "confirmed", maxSupportedTransactionVersion: 0});
    assert.deepEqual(receipt.meta.err, error);
    rows[name] = {signature, slot: receipt.slot, cu: receipt.meta.computeUnitsConsumed, error};
  }
  await send("initialize", Buffer.concat([Buffer.from([0, 1]), wallet.publicKey.toBuffer(), Buffer.from([bump])]), null);
  const before = await connection.getAccountInfo(treasury);
  const walletBefore = await connection.getBalance(wallet.publicKey);
  const data = Buffer.alloc(9);
  data[0] = 3;
  data.writeBigUInt64LE(1000000n, 1);
  await send("deposit", data, null);
  const after = await connection.getAccountInfo(treasury);
  assert.equal(after.lamports - before.lamports, 1000000);
  assert.equal(walletBefore - await connection.getBalance(wallet.publicKey), 1000000);
  const expected = Buffer.from(before.data);
  expected.writeBigUInt64LE(1000000n, 59);
  assert.deepEqual(after.data, expected);
  data.writeBigUInt64LE(0n, 1);
  await send("zero", data, {InstructionError:[0, "InvalidArgument"]});
  data.writeBigUInt64LE(0xffffffffffffffffn, 1);
  await send("overflow", data, {InstructionError:[0, "ArithmeticOverflow"]});
  assert.deepEqual(await connection.getAccountInfo(treasury), after);
  assert.equal(walletBefore - await connection.getBalance(wallet.publicKey), 1000000);
  console.log(JSON.stringify({program: program.toBase58(), treasury: treasury.toBase58(), beforeLamports: before.lamports,
    afterLamports: after.lamports, storedTotal: after.data.readBigUInt64LE(59).toString(), transactions: rows}, null, 2));
}
main().catch((e) => { console.error(e); process.exitCode = 1 });
