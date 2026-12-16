import { decodePacked } from "./accounts.mts";
import assert from "node:assert/strict";

const data = Uint8Array.of(73, ...Array(8).fill(0x77), 0xa5);
for (let control = 0; control < 256; control++) {
  data[0] = control;
  if (control === 9 || control === 73) {
    assert.equal(decodePacked(data).value, 0xa5);
  } else {
    assert.throws(() => decodePacked(data));
  }
}
data[0] = 73;
for (const offset of [1, 2, 3, 4, 5, 6, 7, 8]) {
  data[offset] ^= 1;
  assert.throws(() => decodePacked(data));
  data[offset] ^= 1;
}
for (let size = 0; size < data.length; size++) {
  assert.throws(() => decodePacked(data.subarray(0, size)));
}
console.log("Passed all 256 control bytes, 8 fingerprint bytes and 10 short buffers.");
