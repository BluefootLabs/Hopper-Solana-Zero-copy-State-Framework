// Build the ledger and dial calls independently with Anchor's TypeScript 1.2.0 client.
// Run from the workspace root:
// npm install --prefix /tmp/hopper-anchor-client --ignore-scripts @anchor-lang/core@1.2.0
// NODE_PATH=/tmp/hopper-anchor-client/node_modules node bench/anchor-idl/reference/examples/ledger_client.cjs > /tmp/anchor-idl/ledger-ts.txt
// The output must equal that of the Rust example of the same name. Use either as HOPPER_LEDGER_CLIENT.
const { BN, Program, web3 } = require("@anchor-lang/core");
const idl = require("../../caller/idl/weighbridge.json");

const key = (byte) => new web3.PublicKey(Buffer.alloc(32, byte));
const U64_MAX = new BN("18446744073709551615");
const I64_MAX = new BN("9223372036854775807");

function ledgers(keeper, inspector) {
  return [
    // Nothing past the fixed part but counts and tags.
    {
      keeper, openedAt: new BN(0), crossings: new BN(0), fee: 0, open: false, grade: { light: {} },
      window: { from: new BN(0), hours: 0 }, limits: [0, 0, 0, 0],
      plate: "", last: { id: new BN(0), intact: false }, seals: [], cargo: Buffer.alloc(0),
      closedAt: null, note: null, stop: { town: "", km: 0, toll: null }, class: { car: {} },
      stops: [], inspector, total: new BN(0),
    },
    // A ledger in use.
    {
      keeper, openedAt: new BN(-1700000000), crossings: new BN(4321), fee: 250, open: true,
      grade: { medium: {} }, window: { from: new BN(21600), hours: 18 },
      limits: [3500, 7500, 18000, 44000], plate: "MÁ-4471",
      last: { id: new BN(77), intact: true },
      seals: [
        { id: new BN(75), intact: true }, { id: new BN(76), intact: false }, { id: new BN(77), intact: true },
      ],
      cargo: Buffer.from([0xfa, 0, 0xff, 7]), closedAt: new BN(-1), note: "Å",
      stop: { town: "Málaga", km: 76543, toll: new BN(0) }, class: { truck: { axles: 6 } },
      stops: [{ town: "Tōkyō", km: 1, toll: null }, { town: "", km: 0xffffffff, toll: U64_MAX }],
      inspector, total: U64_MAX,
    },
    // Long text, the widest integers and more of everything.
    {
      keeper, openedAt: new BN("-9223372036854775808"), crossings: U64_MAX.subn(1), fee: 0xffffffff,
      open: true, grade: { heavy: {} }, window: { from: I64_MAX, hours: 0xffff },
      limits: [0xffffffff, 0, 1, 0x01020304], plate: "Ж".repeat(24),
      last: { id: U64_MAX, intact: false },
      seals: Array.from({ length: 16 }, (_, index) => ({ id: U64_MAX.subn(index), intact: index % 3 === 0 })),
      cargo: Buffer.from(Array.from({ length: 64 }, (_, index) => index * 4 + 3)),
      closedAt: I64_MAX, note: "ö".repeat(40),
      stop: { town: "Tōkyō", km: 513, toll: new BN(1) }, class: { convoy: { 0: 513, 1: "Málaga" } },
      stops: Array.from({ length: 5 }, (_, index) => ({
        town: "é".repeat(index), km: index * 1000, toll: index % 2 === 1 ? new BN(index) : null,
      })),
      inspector, total: new BN("9223372036854775808"),
    },
  ];
}

async function main() {
  const ledger = key(0x4c);
  const dial = key(0x44);
  const program = new Program(idl, {
    connection: new web3.Connection("http://127.0.0.1:8899"),
  });
  const instructions = [];
  for (const entry of ledgers(key(0x61), key(0x69))) {
    instructions.push(["record", program.methods.record(entry), { ledger }]);
    instructions.push(["peek", program.methods.peek(), { ledger }]);
    instructions.push(["total", program.methods.total(), { ledger }]);
    instructions.push(["audit", program.methods.audit(), { ledger }]);
  }
  for (const [kind, level, armed, peak, firstAt, firstLow, secondAt, secondLow, ticks] of [
    [0, new BN(0), false, new BN(0), 0, false, 0, false, 0],
    [201, U64_MAX, true, new BN("33333333333333333333333333333333", 16), 0xabcdef01, true, 513, false, 0xffff],
  ]) {
    const builder = program.methods.calibrate(
      kind, level, armed, peak, firstAt, firstLow, secondAt, secondLow, ticks,
    );
    instructions.push(["calibrate", builder, { dial }]);
    instructions.push(["gauge", program.methods.gauge(), { dial }]);
  }
  for (const [name, builder, accounts] of instructions) {
    const ix = await builder.accountsStrict(accounts).instruction();
    if (ix.keys.length !== 1) throw new Error("expected one account");
    const [meta] = ix.keys;
    console.log(name, ix.programId.toBase58(), meta.pubkey.toBase58(),
      meta.isSigner, meta.isWritable, ix.data.toString("hex"));
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
