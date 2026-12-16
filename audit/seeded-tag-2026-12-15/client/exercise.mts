import { decodePacked, decodeSeeded } from "./accounts.mts";
import assert from "node:assert/strict";

for (const [decode, token, tags] of [
  [decodePacked, 0x77, [0x09, 0x49]],
  [decodeSeeded, 0x99, [0x5d]],
] as const) {
  const data = Uint8Array.of(tags[0], ...Array(8).fill(token), 0xa5);
  for (let control = 0; control < 256; control++) {
    data[0] = control;
    if (tags.some(t => t === control)) {
      assert.equal(decode(data).value, 0xa5);
    } else {
      assert.throws(() => decode(data));
    }
  }
  data[0] = tags[0];
  for (let byte = 1; byte <= 8; byte++) {
    for (let bit = 0; bit < 8; bit++) {
      data[byte] ^= 1 << bit;
      assert.throws(() => decode(data));
      data[byte] ^= 1 << bit;
    }
  }
  for (let size = 0; size < data.length; size++) {
    assert.throws(() => decode(data.subarray(0, size)));
  }
}
console.log("Both decoders passed all 256 tag values, 64 fingerprint bit flips and 10 short lengths.");
