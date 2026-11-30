// Read-only comparison on public devnet. Arguments: generated SDK index.js,
// finalized field-outcome evidence.json, and a fresh output JSON file.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const {resolve} = require("node:path");
const {createRequire} = require("node:module");
const [sdkArg, evidenceFile, output] = process.argv.slice(2);
const sdkPath = resolve(sdkArg), sdk = require(sdkPath);
const {Connection, PublicKey, SystemProgram, TransactionInstruction, TransactionMessage,
  VersionedTransaction} = createRequire(sdkPath)("@solana/web3.js");
const evidence = JSON.parse(fs.readFileSync(evidenceFile));
const lighthouse = new PublicKey("L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95");
const connection = new Connection("https://api.devnet.solana.com", "finalized");
const {program, payer, authority, vault} = Object.fromEntries(["program","payer","authority","vault"]
  .map(name => [name, new PublicKey(evidence.identity[name])]));

// Lighthouse AssertAccountData, silent, compact offset, typed LE value, Equal.
// Both offsets in this fixture are one-byte unsigned LEB128.
function assertField(target, location, expected) {
  const {offset, size:width} = location;
  const bytes = Buffer.alloc(5 + width);
  assert(offset < 128 && ((width === 4 && location.type === "WireU32") || (width === 8 && location.type === "WireU64")));
  bytes.set([2,0,offset,width === 4 ? 5 : 7]);
  if (width === 4) bytes.writeUInt32LE(expected,4);
  else bytes.writeBigUInt64LE(BigInt(expected),4);
  return new TransactionInstruction({keys:[{pubkey:target,isSigner:false,isWritable:false}],programId:lighthouse,data:bytes});
}
async function main() {
  assert(evidence.finalized && evidence.steps.at(-1).after.vault === null);
  assert.equal(await connection.getGenesisHash(), evidence.identity.genesis);
  const floor = evidence.steps.at(-1).slot;
  const block = await connection.getLatestBlockhashAndContext({commitment:"finalized",minContextSlot:floor});
  const options = {commitment:"finalized",minContextSlot:block.context.slot};
  assert.equal(await connection.getAccountInfo(vault,options),null);
  const ac = {authority, vault, systemProgram:SystemProgram.programId};
  const init = sdk.createInitializeInstruction({...ac,payer:authority},program);
  const results = {}, contracts = {};
  async function simulate(label, operations, expected, failingInstruction) {
    const tx = new VersionedTransaction(new TransactionMessage({payerKey:payer,recentBlockhash:block.value.blockhash,
      instructions:[init,...operations]}).compileToV0Message());
    const {context,value} = await connection.simulateTransaction(tx, {...options,sigVerify:false,
      accounts:{addresses:[vault.toBase58()],encoding:"base64"}});
    const row = {slot:context.slot, cu:value.unitsConsumed, error:value.err, logs:value.logs};
    if (failingInstruction !== undefined) {
      assert.equal(value.err?.InstructionError?.[0], failingInstruction, JSON.stringify(row));
      assert(value.logs?.some(line => line.startsWith("Program " + lighthouse + " failed")));
    } else {
      assert.equal(value.err,null,JSON.stringify(row));
      // Independent oracle for the published Vault v1 ABI. This check must
      // keep catching an incorrect offset from the same client that built the
      // observer, even when both generated descriptions agree with each other.
      const account = value.accounts[0];
      assert.equal(account.owner,program.toBase58());
      const data = Buffer.from(account.data[0],"base64");
      assert.equal(data.length,76);
      assert.equal(data[0],7); assert.equal(data[1],1);
      assert.equal(data.subarray(4,12).toString("hex"),"606267a6bbe318f7");
      assert(new PublicKey(data.subarray(16,48)).equals(authority));
      assert.equal(data.readUInt32LE(56),expected[0]);
      assert.equal(data.readBigUInt64LE(48),BigInt(expected[1]));
    }
    results[label] = row;
  }
  await simulate("initialize",[],[0,0]);
  const cases = [
    ["counter","deposit_count",1,sdk.createBumpWholeVaultInstruction(ac,program),
      sdk.createBumpCheckedInstruction({expectedCount:1},ac,program),[1,0]],
    ["deposit","balance",11,sdk.createDepositInstruction({amount:11n},ac,program),
      sdk.createDepositCheckedInstruction({amount:11n,expectedCredit:11n},ac,program),[1,11]]
  ];
  for (const [name,field,delta,ordinary,checked,state] of cases) {
    const [rule] = sdk.describeInstructionCalls(checked,program).outcomes;
    assert(rule.pubkey.equals(vault) && rule.relation === "credit" && rule.field === field);
    assert.equal(rule.location.layoutId,sdk.VAULT_LAYOUT_ID);
    const bytes = Buffer.from(rule.expectedBytes);
    const encodedDelta = bytes.length === 4 ? bytes.readUInt32LE() : Number(bytes.readBigUInt64LE());
    assert.equal(encodedDelta,delta);
    contracts[name] = {pubkey:rule.pubkey.toBase58(),relation:rule.relation,argument:rule.argument,
      field:rule.location,expectedType:rule.expectedType,expectedHex:bytes.toString("hex")};
    const check = expected => assertField(rule.pubkey,rule.location,expected);
    const before = check(0);
    await simulate(name + "-ordinary",[ordinary],state);
    await simulate(name + "-checked",[checked],state);
    await simulate(name + "-external",[before,ordinary,check(encodedDelta)],state);
    await simulate(name + "-external-wrong",[before,ordinary,check(encodedDelta+1)],null,3);
  }
  const report = {cluster:"devnet",genesis:evidence.identity.genesis,program:program.toBase58(),
    lighthouse:lighthouse.toBase58(),vault:vault.toBase58(),blockhash:block.value.blockhash,minContextSlot:block.context.slot,contracts,results};
  fs.writeFileSync(output,JSON.stringify(report,null,2)+"\n",{flag:"wx"});
  console.table(Object.entries(results).map(([name,r]) => ({name,totalCu:r.cu,afterInitialization:r.cu-results.initialize.cu})));
}
main().catch(e => {console.error(e.message);process.exitCode=1});
