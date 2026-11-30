// Pass the compiled TypeScript SDK from the account_changes integration test's manifest.
const assert = require('node:assert/strict');
const path = require('node:path');
const { createRequire } = require('node:module');
const sdk = path.resolve(process.argv[2]);
const { planAdvancedObservation } = require(sdk);
const { PublicKey, SYSVAR_INSTRUCTIONS_PUBKEY, TransactionInstruction, TransactionMessage } =
  createRequire(path.join(sdk, 'index.js'))('@solana/web3.js');
const key = n => new PublicKey(Buffer.alloc(32, n));
const programId = key(1), subject = key(2), payerKey = key(3);
const meta = (pubkey, isWritable = false) => ({ pubkey, isSigner: false, isWritable });
const ix = (id, keys, data) => new TransactionInstruction({ programId: id, keys, data: Buffer.from(data) });
const between = Object.freeze([ix(key(4), [meta(subject, true)], [99])]);
const message = instructions => new TransactionMessage({ instructions, payerKey,
  recentBlockhash: key(5).toBase58() }).compileToV0Message().serialize();

for (const prefix of [[], [ix(key(6), [], [1]), ix(key(7), [], [2])]]) {
  Object.freeze(prefix);
  const plan = planAdvancedObservation(programId, subject, Uint8Array.of(4), { steps: 2 }, prefix, between);
  const manual = [...prefix, ix(programId, [meta(subject)], [11, 1, 4]), ...between,
    ix(programId, [meta(SYSVAR_INSTRUCTIONS_PUBKEY), meta(subject)], [12, prefix.length, 0, 2])];
  assert.deepEqual(message(plan), message(manual));
}
assert.throws(() => planAdvancedObservation(programId, subject, new Uint8Array(2), { steps: 2 }, [], between), /exactly 1 byte/);
