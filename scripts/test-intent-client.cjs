// node scripts/test-intent-client.cjs [intents.ts] [--crypto]
// Requires TypeScript on PATH, or HOPPER_TSC naming the compiler: an
// executable, or TypeScript's own `lib/tsc.js`, which runs under this
// Node. Windows needs the second form, because a `.cmd` shim cannot be
// started without a shell. --crypto also requires OpenSSL 3.5+.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawnSync } = require('node:child_process');

const args = process.argv.slice(2);
const source = path.resolve(args.find(arg => arg !== '--crypto') ?? path.join(__dirname, '../crates/hopper-schema/src/clientgen/intents.ts'));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hopper-intent-client-'));
const key = byte => new Uint8Array(32).fill(byte);
const u16 = value => { const b = Buffer.alloc(2); b.writeUInt16LE(value); return b; };
const u32 = value => { const b = Buffer.alloc(4); b.writeUInt32LE(value); return b; };
const u64 = value => { const b = Buffer.alloc(8); b.writeBigUInt64LE(value); return b; };
const equal = (a, b) => assert.deepEqual(Buffer.from(a), Buffer.from(b));
const referenceIntent = (domain, window, action) => Buffer.concat([
  Buffer.from('HOPPER-INTENT-V1'), domain.deployment, domain.authorizingProgram,
  domain.authorityAccount, action.programId, u16(domain.suite), u64(domain.keyEpoch),
  u64(window.nonce), u64(window.validFromSlot), u64(window.validUntilSlot),
  u16(action.keys.length), u32(action.data.length),
  ...action.keys.flatMap(meta => [meta.pubkey, Buffer.from([Number(meta.isWritable) + 2 * Number(meta.isSigner)])]),
  action.data,
]);
const referencePolicy = policy => Buffer.concat([
  Buffer.from('HOPPOL01'), u16(policy.suite), u16(policy.requirements.length),
  ...policy.requirements.flatMap(key => [u16(key.scheme), u16(0), u32(key.minSignatureLength),
    u32(key.maxSignatureLength), u32(key.publicKey.length), key.publicKey]),
]);
const referenceProof = (message, signatures) => Buffer.concat([
  Buffer.from('HOPPRF01'), u32(message.length), u16(signatures.length), u16(0), message,
  ...signatures.flatMap(signature => [u32(signature.length), signature]),
]);

function run(command, args, check = true) {
  const result = spawnSync(command, args, { cwd: tmp, encoding: 'utf8' });
  if (result.error) throw result.error;
  if (check) assert.equal(result.status, 0, result.stdout + result.stderr);
  return result.status === 0;
}

try {
  const tsc = process.env.HOPPER_TSC || 'tsc';
  const compiler = /\.[cm]?js$/.test(tsc) ? [process.execPath, [tsc]] : [tsc, []];
  run(compiler[0], [...compiler[1], '--strict', '--target', 'ES2022', '--module', 'commonjs', '--lib', 'ES2022', '--outDir', tmp, source]);
  const sdk = require(path.join(tmp, 'intents.js'));
  const domain = { deployment: key(1), authorizingProgram: key(2), authorityAccount: key(3), suite: 7, keyEpoch: 11n };
  const window = { nonce: 13n, validFromSlot: 17n, validUntilSlot: 19n };
  const action = { programId: key(4), keys: [
    { pubkey: key(5), isWritable: true, isSigner: false },
    { pubkey: key(6), isWritable: false, isSigner: true },
  ], data: Uint8Array.of(1, 2, 3) };
  const message = sdk.encodeIntent(domain, window, action);
  equal(message, referenceIntent(domain, window, action));
  assert.equal(message.length, 253);
  assert.equal(crypto.createHash('sha256').update(message).digest('hex'), 'a098e6e0c16dd64c1c41cbf8fabecb92642c466141ccbf4939d28019c670886d');
  const wrapped = { ...action, programId: { toBytes: () => action.programId }, keys: action.keys.map(meta => ({ ...meta, pubkey: { toBytes: () => meta.pubkey } })) };
  equal(sdk.encodeIntent(domain, window, wrapped), message);

  let parity = 0;
  for (const count of [0, 1, 2, 8, 32, 96, 255]) {
    for (const length of [0, 1, 12, 256, 1024]) {
      const ix = { ...action, keys: Array.from({ length: count }, (_, i) => ({ pubkey: key(i % 5), isSigner: !!(i & 2), isWritable: !!(i & 1) })), data: new Uint8Array(length).fill(99) };
      equal(sdk.encodeIntent(domain, window, ix), referenceIntent(domain, window, ix));
      parity++;
    }
  }
  for (const bad of [0, -1, 65536, 1.5, NaN]) assert.throws(() => sdk.encodeIntent({ ...domain, suite: bad }, window, action));
  for (const bad of [-1n, 1n << 64n, 13]) assert.throws(() => sdk.encodeIntent(domain, { ...window, nonce: bad }, action));
  assert.throws(() => sdk.encodeIntent(domain, { ...window, validFromSlot: 20n }, action));
  assert.throws(() => sdk.encodeIntent(domain, window, { ...action, programId: new Uint8Array(31) }));
  assert.throws(() => sdk.encodeIntent(domain, window, { ...action, keys: [{ ...action.keys[0], isSigner: 1 }] }));

  const policy = { suite: 7, requirements: [
    { scheme: 1, publicKey: key(7), minSignatureLength: 64, maxSignatureLength: 64 },
    { scheme: 2, publicKey: new Uint8Array(1312).fill(8), minSignatureLength: 2420, maxSignatureLength: 2420 },
  ] };
  const policyWire = sdk.encodeIntentPolicy(policy);
  equal(policyWire, referencePolicy(policy));
  const decoded = sdk.decodeIntentPolicy(policyWire);
  assert.equal(decoded.suite, policy.suite);
  assert.equal(decoded.requirements.length, 2);
  equal(decoded.requirements[1].publicKey, policy.requirements[1].publicKey);
  assert.equal(decoded.requirements[1].publicKey.buffer, policyWire.buffer);
  const state = Buffer.concat([Buffer.from('HOPAUT01'), u64(11n), u64(13n), u32(policyWire.length), u32(0), policyWire, Buffer.alloc(31)]);
  const authority = sdk.decodeIntentAuthority(state);
  assert.equal(authority.epoch, 11n);
  assert.equal(authority.nextNonce, 13n);
  equal(sdk.encodeAuthorityIntent(domain.deployment, domain.authorizingProgram, domain.authorityAccount, authority, 17n, 19n, action), message);
  const replacement = { suite: 8, requirements: [policy.requirements[1]] };
  const rotation = sdk.intentRotation(domain.authorizingProgram, domain.authorityAccount, replacement);
  equal(rotation.data, Buffer.concat([Buffer.from('HOPROT01'), referencePolicy(replacement)]));
  assert.equal(rotation.keys.length, 1);
  assert.equal(rotation.keys[0].isWritable, true);
  assert.equal(rotation.keys[0].isSigner, false);
  equal(sdk.encodeAuthorityIntent(domain.deployment, domain.authorizingProgram, domain.authorityAccount, authority, 17n, 19n, rotation), referenceIntent(domain, window, rotation));
  assert.throws(() => sdk.encodeAuthorityIntent(domain.deployment, domain.authorizingProgram, domain.authorityAccount, { ...authority, nextNonce: (1n << 64n) - 1n }, 17n, 19n, action));
  assert.throws(() => sdk.decodeIntentAuthority(Buffer.concat([state.subarray(0, 8), Buffer.alloc(8), state.subarray(16)])));
  for (let end = 0; end < policyWire.length; end++) assert.throws(() => sdk.decodeIntentPolicy(policyWire.subarray(0, end)));
  assert.throws(() => sdk.decodeIntentPolicy(Buffer.concat([policyWire, Buffer.of(0)])));
  assert.throws(() => sdk.encodeIntentPolicy({ suite: 7, requirements: [] }));
  assert.throws(() => sdk.encodeIntentPolicy({ suite: 7, requirements: [{ ...policy.requirements[0], maxSignatureLength: 63 }] }));

  const signatures = [new Uint8Array(64).fill(10), new Uint8Array(2420).fill(11)];
  const proof = sdk.encodeIntentProof(message, signatures);
  equal(proof, referenceProof(message, signatures));
  assert.equal(proof.length, 2761);
  const prefix = Buffer.alloc(9);
  const pooled = Buffer.concat([prefix, proof, Buffer.alloc(4)]).subarray(9, 9 + proof.length);
  const borrowed = sdk.decodeIntentProof(pooled, 2);
  equal(borrowed.message, message);
  equal(borrowed.signatures[0], signatures[0]);
  equal(borrowed.signatures[1], signatures[1]);
  assert.equal(borrowed.message.buffer, pooled.buffer);
  assert.equal(borrowed.signatures[1].buffer, pooled.buffer);
  assert.equal(borrowed.message.byteOffset, pooled.byteOffset + 16);
  for (let end = 0; end < proof.length; end++) assert.throws(() => sdk.decodeIntentProof(proof.subarray(0, end), 2));
  for (const at of [0, 8, 12, 14, 16, 16 + message.length, 16 + message.length + 68]) {
    const bad = proof.slice(); bad[at] ^= 0x80;
    assert.throws(() => sdk.decodeIntentProof(bad, 2));
  }
  assert.throws(() => sdk.decodeIntentProof(proof, 1));
  assert.throws(() => sdk.decodeIntentProof(Buffer.concat([proof, Buffer.of(0)]), 2));
  assert.throws(() => sdk.encodeIntentProof(message, [new Uint8Array(0)]));
  console.log(`TypeScript strict: ${parity} wire parity shapes, ${policyWire.length} policy truncations, ${proof.length} proof truncations; borrowed offsets verified.`);

  if (args.includes('--crypto')) {
    fs.writeFileSync(path.join(tmp, 'message'), message);
    const algorithms = ['ED25519', 'ML-DSA-44'];
    const signed = algorithms.map((algorithm, i) => {
      run('openssl', ['genpkey', '-algorithm', algorithm, '-out', `key${i}.pem`]);
      run('openssl', ['pkey', '-in', `key${i}.pem`, '-pubout', '-out', `pub${i}.pem`]);
      run('openssl', ['pkeyutl', '-sign', '-rawin', '-inkey', `key${i}.pem`, '-in', 'message', '-out', `sig${i}`]);
      return fs.readFileSync(path.join(tmp, `sig${i}`));
    });
    const check = proof => {
      const parsed = sdk.decodeIntentProof(proof, 2);
      fs.writeFileSync(path.join(tmp, 'message'), parsed.message);
      return parsed.signatures.every((signature, i) => {
        fs.writeFileSync(path.join(tmp, 'verify.sig'), signature);
        return run('openssl', ['pkeyutl', '-verify', '-rawin', '-pubin', '-inkey', `pub${i}.pem`, '-in', 'message', '-sigfile', 'verify.sig'], false);
      });
    };
    assert.equal(signed[0].length, 64);
    assert.equal(signed[1].length, 2420);
    assert(check(sdk.encodeIntentProof(message, signed)));
    const changedMessage = sdk.encodeIntent(domain, { ...window, nonce: 14n }, action);
    assert(!check(sdk.encodeIntentProof(changedMessage, signed)));
    for (let i = 0; i < 2; i++) {
      const bad = signed.map(signature => Uint8Array.from(signature));
      bad[i][0] ^= 1;
      assert(!check(sdk.encodeIntentProof(message, bad)));
    }
    assert(!check(sdk.encodeIntentProof(message, signed.slice().reverse())));
    console.log('OpenSSL: Ed25519 + ML-DSA-44 accepted; four tampered hybrid envelopes refused.');
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
