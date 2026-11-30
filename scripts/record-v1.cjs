const assert = require("node:assert/strict");
const {createPrivateKey,createPublicKey,sign,verify} = require("node:crypto");

function draftV1(kitDeps, block, payer, instructions, computeUnitLimit=100_000) {
  const {fromLegacyTransactionInstruction} = kitDeps("@solana/compat");
  return {version:1,feePayer:{address:payer},
    lifetimeConstraint:{blockhash:block.blockhash,lastValidBlockHeight:BigInt(block.lastValidBlockHeight)},
    config:{computeUnitLimit,loadedAccountsDataSizeLimit:1_000_000},
    instructions:instructions.map(ix=>fromLegacyTransactionInstruction(ix))};
}

function signedV1(kitDeps, block, signers, instructions, computeUnitLimit=100_000) {
  const kit = kitDeps("@solana/kit");
  const payer = signers[0].publicKey.toBase58();
  const message = kit.compileTransactionMessage(draftV1(kitDeps,block,payer,instructions,computeUnitLimit));
  const messageBytes = kit.getCompiledTransactionMessageEncoder().encode(message);
  const signatures = {};
  const keysByAddress = new Map(signers.map(key => [key.publicKey.toBase58(), key]));
  const signerAddresses = message.staticAccounts.slice(0, message.header.numSignerAccounts);
  assert.equal(keysByAddress.size, signerAddresses.length);
  for (const address of signerAddresses) {
    const key = keysByAddress.get(address);
    assert(key, "Missing transaction signer " + address);
    const privateKey = createPrivateKey({type:"pkcs8",format:"der",key:Buffer.concat([
      Buffer.from("302e020100300506032b657004220420","hex"),key.secretKey.subarray(0,32)])});
    const signature = sign(null,messageBytes,privateKey);
    assert(verify(null,messageBytes,createPublicKey(privateKey),signature));
    signatures[address] = signature;
  }
  const wire = Buffer.from(kit.getTransactionEncoder().encode({messageBytes,signatures}));
  return {wire,signature:kit.getBase58Decoder().decode(signatures[payer]),
    message:kit.getCompiledTransactionMessageDecoder().decode(kit.getTransactionDecoder().decode(wire).messageBytes)};
}

async function landV1Wire(rpc, block, signed, label, error=null) {
  const signature = await rpc.sendRawTransaction(signed.wire,{skipPreflight:true});
  assert.equal(signature,signed.signature);
  const confirmation = await rpc.confirmTransaction({...block,signature},"confirmed");
  assert.deepEqual(confirmation.value.err,error,label);
  const response = await fetch(rpc.rpcEndpoint,{method:"POST",headers:{"Content-Type":"application/json"},
    body:JSON.stringify({jsonrpc:"2.0",id:1,method:"getTransaction",
      params:[signature,{encoding:"base64",maxSupportedTransactionVersion:1,commitment:"confirmed"}]})});
  const reply = await response.json(), result = reply.result;
  assert(result,JSON.stringify(reply.error));
  assert.equal(result.version,1);
  assert.deepEqual(result.meta.err,error);
  assert.deepEqual(Buffer.from(result.transaction[0],"base64"),signed.wire);
  return {label,signature,slot:result.slot,cu:result.meta.computeUnitsConsumed,error,wireBase64:result.transaction[0],version:1};
}
module.exports = {draftV1,signedV1,landV1Wire};
