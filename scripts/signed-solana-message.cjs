const assert = require("node:assert/strict");
const {createPublicKey,verify} = require("node:crypto");
const {createRequire} = require("node:module");

module.exports = function wireReader(deps,kit) {
  const {PublicKey,VersionedTransaction} = deps("@solana/web3.js");
  const codec = createRequire(deps.resolve("@solana/web3.js"))("bs58");
  const b58 = codec.default ?? codec;
  function decode(row) {
    const wire = Buffer.from(row.wireBase64,"base64");
    if (row.version === 1) {
      const tx = kit.getTransactionDecoder().decode(wire);
      const m = kit.getCompiledTransactionMessageDecoder().decode(tx.messageBytes);
      assert.equal(m.version,1);
      assert.deepEqual(Buffer.from(kit.getTransactionEncoder().encode(tx)),wire);
      const signers = m.staticAccounts.slice(0,m.header.numSignerAccounts);
      const writable=i=>i<signers.length ? i<signers.length-m.header.numReadonlySignerAccounts :
        i<m.staticAccounts.length-m.header.numReadonlyNonSignerAccounts;
      return {keys:m.staticAccounts,signers,writable,signatures:signers.map(k=>tx.signatures[k]),bytes:tx.messageBytes,
        instructions:m.instructionHeaders.map((h,i)=>({program:h.programAccountIndex,
          accounts:m.instructionPayloads[i].instructionAccountIndices,data:Buffer.from(m.instructionPayloads[i].instructionData)}))};
    }
    const tx = VersionedTransaction.deserialize(wire), m = tx.message;
    assert.equal(m.version,row.version);
    const loaded = row.loadedAddresses ?? {writable:[],readonly:[]};
    for(const [kind,indices] of [["writable","writableIndexes"],["readonly","readonlyIndexes"]]) {
      assert.equal(loaded[kind].length,(m.addressTableLookups ?? []).reduce((n,l)=>n+l[indices].length,0));
    }
    const keys=[...m.staticAccountKeys.map(k=>k.toBase58()),...loaded.writable,...loaded.readonly];
    return {keys,signers:keys.slice(0,m.header.numRequiredSignatures),writable:i=>m.isAccountWritable(i),signatures:tx.signatures,bytes:m.serialize(),
      instructions:m.compiledInstructions.map(ix=>({program:ix.programIdIndex,accounts:ix.accountKeyIndexes,data:Buffer.from(ix.data)}))};
  }
  function verifySignatures(tx) {
    assert.equal(tx.signatures.length,tx.signers.length);
    for(const [i,address] of tx.signers.entries()) {
      const key=createPublicKey({format:"der",type:"spki",key:Buffer.concat([
        Buffer.from("302a300506032b6570032100","hex"),new PublicKey(address).toBuffer()])});
      assert(verify(null,tx.bytes,key,tx.signatures[i]));
    }
  }
  return {decode,verifySignatures,signature:tx=>b58.encode(tx.signatures[0])};
};
