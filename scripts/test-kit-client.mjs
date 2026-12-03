import assert from "node:assert/strict";
import { address, getAddressEncoder, getProgramDerivedAddress } from "@solana/kit";
import {
  resolveKitAccounts, sizeV1ResourceLimits, prepareEstimatedV1Transaction,
  fetchMaybeKitAccount, fetchKitAccount, fetchKitAccounts,
} from "../crates/hopper-schema/src/clientgen/kit.ts";

const program = address("11111111111111111111111111111111");
const otherProgram = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const authority = address("SysvarRent111111111111111111111111111111111");
const recipes = [
  {role:"foreign", program:{address:otherProgram}, seeds:[
    {account:"vault"}, {argument:"nonce", bits:64, signed:false, littleEndian:true},
  ]},
  {role:"vault", program:{executingProgram:true}, seeds:[{bytes:[118,97,117,108,116]}, {account:"authority"}]},
];
const resolved = await resolveKitAccounts(program, {authority}, {nonce:258n}, recipes, []);
const [vault] = await getProgramDerivedAddress({programAddress:program,
  seeds:[Uint8Array.from([118,97,117,108,116]),getAddressEncoder().encode(authority)]});
const [foreign] = await getProgramDerivedAddress({programAddress:otherProgram,
  seeds:[getAddressEncoder().encode(vault),Uint8Array.from([2,1,0,0,0,0,0,0])]});
assert.equal(resolved.vault,vault);
assert.equal(resolved.foreign,foreign);
assert.equal((await resolveKitAccounts(program,{authority,vault:otherProgram},{nonce:258n},recipes,[])).vault,otherProgram);
await assert.rejects(resolveKitAccounts(program,{authority,vault:null},{nonce:258n},recipes,["vault"]),/Missing PDA dependency/);
await assert.rejects(resolveKitAccounts(program,{authority},{nonce:-1n},recipes,[]),/out of range/);
await assert.rejects(resolveKitAccounts(program,{}, {}, [
  {role:"a",program:{executingProgram:true},seeds:[{account:"b"}]},
  {role:"b",program:{executingProgram:true},seeds:[{account:"a"}]},
],[]), /Cyclic PDA/);

assert.deepEqual(sizeV1ResourceLimits(100n,1024), {
  computeUnitLimit:110,loadedAccountsDataSizeLimit:32768,
  computeMarginClamped:false,loadedDataMarginClamped:false,
});
assert.equal(sizeV1ResourceLimits(1_400_000,64*1024*1024).computeMarginClamped,true);
assert.equal(sizeV1ResourceLimits(100,32768).loadedAccountsDataSizeLimit,32768);
assert.equal(sizeV1ResourceLimits(100,32769).loadedAccountsDataSizeLimit,65536);
assert.equal(sizeV1ResourceLimits(100,32768,0,1000).loadedAccountsDataSizeLimit,65536);
assert.equal(sizeV1ResourceLimits(100,64*1024*1024,0,1000).loadedDataMarginClamped,true);
assert.throws(()=>sizeV1ResourceLimits(-1,0),/Invalid simulation/);

const simulationCalls = [];
const rpc = {simulateTransaction(wire,config) {
  simulationCalls.push({wire,config});
  return {async send() {
    return {context:{slot:BigInt(simulationCalls.length)},value:{err:null,unitsConsumed:100n,loadedAccountsDataSize:1024}};
  }};
}};
const lifetime = {blockhash:"11111111111111111111111111111111",lastValidBlockHeight:10n};
const prepared = await prepareEstimatedV1Transaction(rpc,authority,lifetime,
  [{programAddress:otherProgram,data:Uint8Array.from([1])}]);
assert.equal(simulationCalls.length,2);
assert.equal(simulationCalls[1].wire,prepared.wire);
assert.equal(simulationCalls[1].config.minContextSlot,1n);
assert.equal(prepared.config.computeUnitLimit,110);

const encode = {data:["AQID","base64"], executable:false, lamports:1n, owner:program, rentEpoch:0n, space:3n};
const accountRpc = {
  getAccountInfo(key) {
    return {async send(){return {context:{slot:1n},value:key===authority ? encode : null}}};
  },
  getMultipleAccounts(keys) {
    return {async send(){return {context:{slot:1n},value:keys.map(key=>key===authority?encode:null)}}};
  },
};
const decode = data => [...data];
assert.deepEqual((await fetchKitAccount(accountRpc,authority,program,decode)).data,[1,2,3]);
assert.equal(await fetchMaybeKitAccount(accountRpc,otherProgram,program,decode),null);
await assert.rejects(fetchKitAccount(accountRpc,authority,otherProgram,decode),/Unexpected account owner/);
const batch = await fetchKitAccounts(accountRpc,[otherProgram,authority],program,decode);
assert.equal(batch[0],null);
assert.deepEqual(batch[1].data,[1,2,3]);
console.log("Kit client contract checks passed");
