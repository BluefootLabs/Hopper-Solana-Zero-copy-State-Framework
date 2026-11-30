// Re-sign the previously finalized narrow take with a fresh blockhash while the
// test vault still holds the exact quote. Fetch the blockhash after loading
// web3 so package startup does not consume the transaction's validity window.
const assert = require("node:assert/strict");
const {readFileSync} = require("node:fs");
const {createRequire} = require("node:module");
const {resolve} = require("node:path");
const [sdkFile, requestFile, payerFile, takerFile] = process.argv.slice(2);
const fromSdk = createRequire(resolve(sdkFile));
const {Keypair, Message, PublicKey, TransactionMessage, VersionedTransaction} = fromSdk("@solana/web3.js");
const codec = createRequire(fromSdk.resolve("@solana/web3.js"))("bs58");
const sdk = require(resolve(sdkFile));
const {shape, makeSlot, addresses: a} = JSON.parse(readFileSync(requestFile));
const key = role => new PublicKey(a[role]);
const program = key("program");
const expected = sdk.createTakeInstruction({amountOffered:1000n, amountWanted:2000n}, {
  taker:key("taker"), maker:key("maker"), escrow:key("state"), vaultAuthority:key("authority"),
  vault:key("vault"), mintA:key("mint_a"), mintB:key("mint_b"), takerReceive:key("taker_a"),
  takerSource:key("taker_b"), makerReceive:key("maker_b"), tokenProgram:key("token")
}, program);
const signer = (file, role) => {
  const k = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(readFileSync(file))));
  assert(k.publicKey.equals(key(role)));
  return k;
};
async function sign() {
  const signers = [signer(payerFile,"payer"), signer(takerFile,"taker")];
  const response = await fetch("https://api.devnet.solana.com", {method:"POST",
    headers:{"Content-Type":"application/json"}, body:JSON.stringify({jsonrpc:"2.0",id:1,
      method:"getLatestBlockhash", params:[{commitment:"confirmed", minContextSlot:makeSlot}]})});
  if (!response.ok) throw new Error("getLatestBlockhash HTTP " + response.status);
  const {result, error} = await response.json();
  if (error) throw new Error(JSON.stringify(error));
  const message = new Message({...shape, recentBlockhash:result.value.blockhash});
  const compiled = TransactionMessage.decompile(message);
  assert.deepEqual(compiled.instructions, [expected]);
  assert(compiled.payerKey.equals(key("payer")));
  assert(!message.accountKeys.some(k => k.equals(key("maker_a"))));
  assert.equal(message.header.numRequiredSignatures, 2);
  const tx = new VersionedTransaction(message);
  tx.sign(signers);
  console.log(JSON.stringify({signature:(codec.default ?? codec).encode(tx.signatures[0]),
    wire:Buffer.from(tx.serialize()).toString("base64"), blockhashSlot:result.context.slot}));
}
sign().catch(error => { console.error(error.message); process.exitCode = 1; });
