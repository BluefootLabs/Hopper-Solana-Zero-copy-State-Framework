// Build the weighbridge calls independently with Anchor's TypeScript 1.2.0 client.
// Run from the workspace root after building the two ELFs:
// npm install --prefix /tmp/hopper-anchor-client --ignore-scripts @anchor-lang/core@1.2.0
// NODE_PATH=/tmp/hopper-anchor-client/node_modules node bench/anchor-idl/reference/examples/scale_client.cjs > /tmp/anchor-idl/scale-ts.txt
// Use scale-ts.txt as the client file for replay_upgrade.py or HOPPER_SCALE_CLIENT.
const { AnchorError, BN, Program, web3 } = require("@anchor-lang/core");
const idl = require("../../caller/idl/weighbridge.json");

async function main() {
  if (process.argv[2] === "--check-upgrade") {
    const assert = require("node:assert/strict");
    const receipt = JSON.parse(require("node:fs").readFileSync(process.argv[3], "utf8"));
    const parsed = [receipt.repeatBefore, receipt.repeatAfter].map((tx) => {
      assert.deepEqual(tx.error, { InstructionError: [0, { Custom: 2013 }] });
      const err = AnchorError.parse(tx.logs);
      assert.ok(err instanceof AnchorError);
      return err.error;
    });
    assert.deepEqual(parsed[1], parsed[0]);
    assert.equal(parsed[0].origin, "scale");
    assert.deepEqual(parsed[0].errorCode, { code: "ConstraintZero", number: 2013 });
    return;
  }
  const scale = new web3.PublicKey(Buffer.alloc(32, 0x52));
  const keeper = new web3.PublicKey(Buffer.alloc(32, 0x61));
  const program = new Program(idl, {
    connection: new web3.Connection("http://127.0.0.1:8899"),
  });
  const gross = new BN("55555555555555555555555555555555", 16);
  const flags = [9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6];
  const tare = program.methods.tare(keeper, gross, new BN(88000), new BN(301774112), flags);
  const instructions = [["tare", tare, { scale }], ["tally", program.methods.tally(), { scale }]];
  for (let mask = 0; mask < 16; mask++) {
    const builder = program.methods.adjust(
      mask & 1 ? new BN("18446744073709551615") : null,
      mask & 2 ? keeper : null,
      mask & 4 ? { from: new BN(-71), hours: 513 } : null,
      Boolean(mask & 8),
    );
    instructions.push(["adjust", builder, { lane: scale }]);
  }
  for (const count of [0, 3, 16]) {
    const seals = Array.from({ length: count }, (_, index) => ({
      id: new BN("18446744073709551615").subn(index), intact: index % 2 === 0,
    }));
    instructions.push(["inspect", program.methods.inspect(seals, keeper, count !== 0), { lane: scale }]);
  }
  for (const toll of [null, new BN(0)]) {
    for (const variant of [{ car: {} }, { truck: { axles: 6 } }, { convoy: { 0: 513, 1: "Tōkyō" } }]) {
      const stop = { town: "Málaga", km: 76543, toll };
      instructions.push(["admit", program.methods.admit(stop, variant, new BN("18446744073709551615")), { lane: scale }]);
    }
  }
  for (const [plate, loads, limit] of [
    ["", [], null], ["A", [0, 0xabcdef01, 0xffffffff], 0], ["Málaga", Array(16).fill(513), 0xffffffff],
  ]) {
    instructions.push(["weigh", program.methods.weigh(plate, loads, limit), { lane: scale }]);
  }
  for (let mask = 0; mask <= 8; mask++) {
    const empty = mask === 8;
    const builder = program.methods.declare(
      Buffer.from(empty ? [] : [0xfa, 0, 0xff]),
      (mask & 1) || empty ? scale : null,
      (mask & 2) || empty ? (empty ? "" : "Å") : null,
      (mask & 4) || empty ? (empty ? [] : [0, 513, 65535]) : null,
    );
    instructions.push(["declare", builder, { lane: scale }]);
  }
  for (const [name, builder, accounts] of instructions) {
    const ix = await builder.accountsStrict(accounts).instruction();
    if (ix.keys.length !== 1) throw new Error("expected one scale account");
    const [meta] = ix.keys;
    console.log(name, ix.programId.toBase58(), meta.pubkey.toBase58(),
      meta.isSigner, meta.isWritable, ix.data.toString("hex"));
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
