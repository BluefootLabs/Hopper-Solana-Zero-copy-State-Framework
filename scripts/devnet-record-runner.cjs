const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const fs = require("node:fs");
const {createRequire} = require("node:module");
const path = require("node:path");
const {setTimeout: delay} = require("node:timers/promises");

// Only the devnet experiment directory contains signed retry journals.
function createDevnetRunner(sdkFile, runDir) {
  const root = path.resolve(__dirname, ".."), out = path.resolve(runDir);
  const relative = path.relative(path.join(root, "target"), out);
  assert(relative && relative.split(path.sep)[0] !== ".." && !path.isAbsolute(relative));
  const fromSdk = createRequire(path.resolve(sdkFile));
  const {Connection,Keypair,PublicKey,SystemProgram,TransactionMessage,VersionedTransaction} = fromSdk("@solana/web3.js");
  const codec = createRequire(fromSdk.resolve("@solana/web3.js"))("bs58");
  const bs58 = codec.default ?? codec, hash = bytes => createHash("sha256").update(bytes).digest("hex");
  const connection = new Connection("https://api.devnet.solana.com","finalized");
  const json = f => JSON.parse(fs.readFileSync(f,"utf8"));
  const key = f => Keypair.fromSecretKey(Uint8Array.from(json(f)));
  const save = (name,data) => {
    const file = path.join(out,name + ".json");
    fs.writeFileSync(file + ".tmp",JSON.stringify(data,null,2) + "\n");
    fs.renameSync(file + ".tmp",file);
  };
  function message(feePayer, blockhash, instructions) {
    return new TransactionMessage({payerKey:feePayer,recentBlockhash:blockhash,instructions}).compileToV0Message();
  }
  function grants(msg) {
    assert.equal(msg.addressTableLookups.length,0);
    return msg.staticAccountKeys.map((k,i) => ({key:k.toBase58(),writable:msg.isAccountWritable(i),signer:msg.isAccountSigner(i)}));
  }
  async function land(label, instructions, feePayer, signers, expectError = null, sharedBlockhash) {
    const file = path.join(out,label + "-wire.json");
    let tx;
    if (fs.existsSync(file)) {
      tx = VersionedTransaction.deserialize(Buffer.from(json(file),"base64"));
      assert.deepEqual(Buffer.from(tx.message.serialize()),
        Buffer.from(message(feePayer.publicKey,tx.message.recentBlockhash,instructions).serialize()));
    } else {
      const block = sharedBlockhash ?? (await connection.getLatestBlockhash()).blockhash;
      tx = new VersionedTransaction(message(feePayer.publicKey,block,instructions));
      tx.sign([feePayer,...signers]);
      save(label + "-wire",Buffer.from(tx.serialize()).toString("base64"));
    }
    const sig = bs58.encode(tx.signatures[0]);
    if (!(await connection.getSignatureStatuses([sig],{searchTransactionHistory:true})).value[0]) {
      assert((await connection.isBlockhashValid(tx.message.recentBlockhash,"confirmed")).value,"expired signed attempt: " + sig);
      assert.equal(await connection.sendRawTransaction(tx.serialize(),{skipPreflight:expectError !== null}),sig);
    }
    let receipt;
    for (let i=0; i<100 && !receipt; i++) {
      receipt = await connection.getTransaction(sig,{commitment:"finalized",maxSupportedTransactionVersion:0});
      if (!receipt) await delay(1200);
    }
    assert(receipt?.meta,sig);
    assert.deepEqual(Buffer.from(receipt.transaction.message.serialize()),Buffer.from(tx.message.serialize()));
    assert.deepEqual(receipt.transaction.signatures,tx.signatures.map(s => bs58.encode(s)));
    assert.deepEqual(receipt.meta.err,expectError);
    if (expectError) assert.deepEqual(receipt.meta.preBalances.slice(1),receipt.meta.postBalances.slice(1));
    console.log(label,sig,receipt.meta.computeUnitsConsumed);
    return {signature:sig,slot:receipt.slot,cu:receipt.meta.computeUnitsConsumed,fee:receipt.meta.fee,
      error:receipt.meta.err,locks:grants(tx.message),wireBase64:Buffer.from(tx.serialize()).toString("base64")};
  }
  async function verifyElf(program, elf, minContextSlot = 0) {
    const loader = new PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
    const config = {commitment:"finalized",minContextSlot};
    const code = await connection.getAccountInfo(program,config);
    assert(code?.executable && code.owner.equals(loader) && code.data.readUInt32LE() === 2);
    const data = await connection.getAccountInfo(new PublicKey(code.data.subarray(4,36)),config);
    assert(data && data.owner.equals(loader) && data.data.readUInt32LE() === 3);
    assert.deepEqual(data.data.subarray(45),elf);
    return Number(data.data.readBigUInt64LE(4));
  }
  return {out, connection, Keypair, PublicKey, SystemProgram, hash, json, key, save, message, grants, land, verifyElf};
}
module.exports = {createDevnetRunner};
