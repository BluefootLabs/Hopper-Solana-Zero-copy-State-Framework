
function integerSeed(value: number | bigint, bits: number, signed: boolean, littleEndian: boolean) {
  if (typeof value === "number" && !Number.isSafeInteger(value)) throw new RangeError("Invalid PDA integer");
  const n = BigInt(value);
  if ((signed ? BigInt.asIntN(bits, n) : BigInt.asUintN(bits, n)) !== n) throw new RangeError("PDA integer out of range");
  let raw = BigInt.asUintN(bits, n);
  const bytes = new Uint8Array(bits / 8);
  for (let i = 0; i < bytes.length; i++) {
    bytes[littleEndian ? i : bytes.length - 1 - i] = Number(raw & 255n);
    raw >>= 8n;
  }
  return bytes;
}
