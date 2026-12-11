const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const old = require("anchor-old");
const current = require("@coral-xyz/anchor");

const read = name => fs.readFileSync(path.join(__dirname, name));
async function check(version, anchor) {
  const idl = JSON.parse(read(version + "-idl.json"));
  const wire = read(version + ".bin");
  const coder = new anchor.BorshAccountsCoder(idl);
  const pool = coder.decode("Whirlpool", wire);
  assert.deepEqual(await coder.encode("Whirlpool", pool), wire);
  const rewards = pool.rewardInfos || pool.reward_infos;
  return rewards.map(reward => reward.authority?.toBuffer() || Buffer.from(reward.extension));
}

async function main() {
  const before = await check("historical", old);
  const after = await check("current", current);
  assert.deepEqual(before[0], before[1]);
  assert.notDeepEqual(before[1], after[1]);
  const idl = JSON.parse(read("current-idl.json"));
  const coder = new current.BorshCoder(idl);
  const event = coder.events.decode(read("traded.bin").toString("base64"));
  assert.equal(event.name, "Traded");
  assert.equal(event.data.whirlpool.toBase58(), JSON.parse(read("provenance.json")).current.address);
  console.log("Both published account decoders reproduced all 653 bytes. Traded decoded for the same pool.");
}
main().catch(error => { console.error(error); process.exitCode = 1; });
