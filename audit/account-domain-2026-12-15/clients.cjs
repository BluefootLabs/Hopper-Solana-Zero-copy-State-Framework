// Pass the one- and four-lane generated SDK directories, wide then packed for each.
const assert = require("node:assert/strict");
const { createRequire } = require("node:module");
const path = require("node:path");
const dirs = process.argv.slice(2).map(p => path.resolve(p, "js/index.js"));
assert.equal(dirs.length, 4);
const { PublicKey } = createRequire(dirs[0])("@solana/web3.js");
const program = new PublicKey(Buffer.alloc(32, 81));
const issuer = new PublicKey(Buffer.alloc(32, 82));
const ids = [0n, 1n, 2n, 3n, 4n, 8n, 15n, 16n, 17n, 1n << 63n, (1n << 64n) - 1n];
const receipts = [];
for (const [i, lanes] of [1n, 4n].entries()) {
  const wide = require(dirs[2 * i]);
  const packed = require(dirs[2 * i + 1]);
  assert.notEqual(wide.BOOK_LAYOUT_ID, packed.BOOK_LAYOUT_ID);
  for (const id of ids) {
    const number = (id / 16n) ^ (id % lanes);
    const page = Buffer.alloc(8);
    page.writeBigUInt64LE(number);
    const [address, bump] = PublicKey.findProgramAddressSync([
      Buffer.from("hopper-index-v1"), Buffer.from(wide.BOOK_LAYOUT_ID, "hex"),
      issuer.toBuffer(), page,
    ], program);
    for (const sdk of [wide, packed]) {
      const record = sdk.resolveIndexedRecord("Book", program, issuer, id);
      assert(record.page.equals(address));
      assert.equal(record.bump, bump);
      assert.equal(record.number, number);
      assert.equal(record.slot, Number(id % 16n));
    }
    receipts.push({ lanes: Number(lanes), id: String(id), key: address.toBase58(), bump });
  }
  for (const [sdk, other, header, offset] of [[wide, packed, 16, 4], [packed, wide, 10, 2]]) {
    const data = Buffer.alloc(144);
    data[0] = 98;
    data[1] = header === 10 ? 65 : 1;
    if (header === 16) data.writeUInt32LE(1, 12);
    Buffer.from(sdk.BOOK_LAYOUT_ID, "hex").copy(data, offset);
    const body = data.subarray(header, header + 128);
    for (let n = 0; n < 16; n++) body.writeBigUInt64LE(BigInt(n + 1), n * 8);
    assert.equal(sdk.BOOK_SIZE, header + body.length);
    const exact = data.subarray(0, sdk.BOOK_SIZE);
    assert.deepEqual(Buffer.from(sdk.decodeBook(exact).balances), body);
    assert.throws(() => sdk.decodeBook(exact.subarray(0, -1)));
    data[1] = 1;
    assert.throws(() => other.decodeBook(data));
    for (let bit = 0; bit < 64; bit++) {
      const corrupt = Buffer.from(exact);
      corrupt[offset + (bit >> 3)] ^= 1 << (bit % 8);
      assert.throws(() => sdk.decodeBook(corrupt));
    }
  }
}
console.log(JSON.stringify(receipts, null, 2));
