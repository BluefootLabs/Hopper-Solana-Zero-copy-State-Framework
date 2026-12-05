/** Canonical Hopper signed-intent and authority wire formats. No signing algorithm is implied. */
export type IntentAddress = Uint8Array | { toBytes(): Uint8Array };
export interface IntentDomain {
  deployment: Uint8Array;
  authorizingProgram: IntentAddress;
  authorityAccount: IntentAddress;
  suite: number;
  keyEpoch: bigint;
}
export interface IntentWindow {
  nonce: bigint;
  validFromSlot: bigint;
  validUntilSlot: bigint;
}
/** Structurally compatible with a web3.js TransactionInstruction. */
export interface IntentInstruction {
  programId: IntentAddress;
  keys: readonly { pubkey: IntentAddress; isWritable: boolean; isSigner: boolean }[];
  data: Uint8Array;
}
export interface IntentRequirement {
  scheme: number;
  publicKey: Uint8Array;
  minSignatureLength: number;
  maxSignatureLength: number;
}
export interface IntentPolicy {
  suite: number;
  requirements: readonly IntentRequirement[];
}
export interface IntentAuthorityState {
  epoch: bigint;
  nextNonce: bigint;
  policy: IntentPolicy;
}

const ascii = (text: string) => Uint8Array.from(text, c => c.charCodeAt(0));
const INTENT = ascii('HOPPER-INTENT-V1');
const PROOF = ascii('HOPPRF01');
const POLICY = ascii('HOPPOL01');
const AUTHORITY = ascii('HOPAUT01');
const ROTATE = ascii('HOPROT01');
const U32 = 0xffffffff;
const U64 = (1n << 64n) - 1n;
const INTENT_HEADER = 184;

function integer(value: number, max: number, label: string, min = 0): number {
  if (!Number.isSafeInteger(value) || value < min || value > max) throw new RangeError(label);
  return value;
}
function word(value: bigint, label: string): bigint {
  if (typeof value !== 'bigint' || value < 0n || value > U64) throw new RangeError(label);
  return value;
}
function bytes(value: Uint8Array, label: string): Uint8Array {
  if (!(value instanceof Uint8Array)) throw new TypeError(label);
  return value;
}
function address(value: IntentAddress, label: string): Uint8Array {
  const raw = bytes(value instanceof Uint8Array ? value : value.toBytes(), label);
  if (raw.length !== 32) throw new RangeError(label);
  return raw;
}
function matches(value: Uint8Array, tag: Uint8Array): boolean {
  return value.length >= tag.length && tag.every((v, i) => value[i] === v);
}
function canonicalMessage(message: Uint8Array): void {
  bytes(message, 'message');
  if (message.length < INTENT_HEADER || !matches(message, INTENT)) throw new Error('Invalid intent header');
}

class Writer {
  readonly data: Uint8Array;
  private readonly view: DataView;
  private at = 0;
  constructor(length: number) {
    this.data = new Uint8Array(length);
    this.view = new DataView(this.data.buffer);
  }
  raw(value: Uint8Array): void { this.data.set(value, this.at); this.at += value.length; }
  u16(value: number): void { this.view.setUint16(this.at, value, true); this.at += 2; }
  u32(value: number): void { this.view.setUint32(this.at, value, true); this.at += 4; }
  u64(value: bigint): void { this.view.setBigUint64(this.at, value, true); this.at += 8; }
  finish(): Uint8Array {
    if (this.at !== this.data.length) throw new Error('Invalid encoding length');
    return this.data;
  }
}
class Reader {
  private readonly view: DataView;
  private at = 0;
  constructor(private readonly data: Uint8Array) {
    bytes(data, 'wire');
    this.view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  }
  raw(length: number): Uint8Array {
    if (length > this.data.length - this.at) throw new RangeError('Truncated wire data');
    const result = this.data.subarray(this.at, this.at + length);
    this.at += length;
    return result;
  }
  tag(tag: Uint8Array): void { if (!matches(this.raw(tag.length), tag)) throw new Error('Invalid wire tag'); }
  u16(): number { const at = this.at; this.raw(2); return this.view.getUint16(at, true); }
  u32(): number { const at = this.at; this.raw(4); return this.view.getUint32(at, true); }
  u64(): bigint { const at = this.at; this.raw(8); return this.view.getBigUint64(at, true); }
  finish(): void { if (this.at !== this.data.length) throw new Error('Trailing wire data'); }
}

/** Exact message for the selected signature scheme. Ordered roles, including aliases, are retained. */
export function encodeIntent(domain: IntentDomain, window: IntentWindow, action: IntentInstruction): Uint8Array {
  const suite = integer(domain.suite, 0xffff, 'suite', 1);
  const epoch = word(domain.keyEpoch, 'key epoch');
  const nonce = word(window.nonce, 'nonce');
  const first = word(window.validFromSlot, 'first slot');
  const last = word(window.validUntilSlot, 'last slot');
  if (first > last) throw new RangeError('Invalid slot window');
  const count = integer(action.keys.length, 0xffff, 'account count');
  const data = bytes(action.data, 'instruction data');
  integer(data.length, U32, 'instruction data length');
  const deployment = address(domain.deployment, 'deployment');
  const program = address(domain.authorizingProgram, 'authorizing program');
  const authority = address(domain.authorityAccount, 'authority account');
  const target = address(action.programId, 'target program');
  const out = new Writer(INTENT_HEADER + count * 33 + data.length);
  out.raw(INTENT); out.raw(deployment); out.raw(program); out.raw(authority); out.raw(target);
  out.u16(suite); out.u64(epoch); out.u64(nonce); out.u64(first); out.u64(last);
  out.u16(count); out.u32(data.length);
  for (const meta of action.keys) {
    if (typeof meta.isSigner !== 'boolean' || typeof meta.isWritable !== 'boolean') throw new TypeError('Account flags');
    out.raw(address(meta.pubkey, 'account address'));
    out.raw(Uint8Array.of(Number(meta.isWritable) | (Number(meta.isSigner) << 1)));
  }
  out.raw(data);
  return out.finish();
}

/** Borrow transport slices without copying. The expected count must come from the trusted policy. */
export function decodeIntentProof(wire: Uint8Array, expectedCount: number): { message: Uint8Array; signatures: Uint8Array[] } {
  integer(expectedCount, 0xffff, 'signature count', 1);
  const reader = new Reader(wire);
  reader.tag(PROOF);
  const length = reader.u32();
  if (reader.u16() !== expectedCount || reader.u16() !== 0) throw new Error('Invalid proof header');
  const message = reader.raw(length);
  canonicalMessage(message);
  const signatures: Uint8Array[] = [];
  for (let i = 0; i < expectedCount; i++) {
    const size = integer(reader.u32(), U32, 'signature length', 1);
    signatures.push(reader.raw(size));
  }
  reader.finish();
  return { message, signatures };
}

export function encodeIntentProof(message: Uint8Array, signatures: readonly Uint8Array[]): Uint8Array {
  canonicalMessage(message);
  integer(message.length, U32, 'message length');
  integer(signatures.length, 0xffff, 'signature count', 1);
  let length = 16 + message.length;
  for (const signature of signatures) {
    length += 4 + integer(bytes(signature, 'signature').length, U32, 'signature length', 1);
  }
  const out = new Writer(length);
  out.raw(PROOF); out.u32(message.length); out.u16(signatures.length); out.u16(0); out.raw(message);
  for (const signature of signatures) { out.u32(signature.length); out.raw(signature); }
  return out.finish();
}

function requirementLength(requirement: IntentRequirement): number {
  integer(requirement.scheme, 0xffff, 'scheme', 1);
  integer(requirement.minSignatureLength, U32, 'minimum signature length', 1);
  integer(requirement.maxSignatureLength, U32, 'maximum signature length', requirement.minSignatureLength);
  return integer(bytes(requirement.publicKey, 'public key').length, U32, 'public key length', 1);
}

/** Policy IDs and key encodings are application-defined; this validates wire framing only. */
export function encodeIntentPolicy(policy: IntentPolicy): Uint8Array {
  integer(policy.suite, 0xffff, 'suite', 1);
  integer(policy.requirements.length, 0xffff, 'signature count', 1);
  let length = 12;
  for (const requirement of policy.requirements) length += 16 + requirementLength(requirement);
  const out = new Writer(length);
  out.raw(POLICY); out.u16(policy.suite); out.u16(policy.requirements.length);
  for (const key of policy.requirements) {
    out.u16(key.scheme); out.u16(0); out.u32(key.minSignatureLength); out.u32(key.maxSignatureLength);
    out.u32(key.publicKey.length); out.raw(key.publicKey);
  }
  return out.finish();
}

export function decodeIntentPolicy(wire: Uint8Array): IntentPolicy {
  const reader = new Reader(wire);
  reader.tag(POLICY);
  const suite = integer(reader.u16(), 0xffff, 'suite', 1);
  const count = integer(reader.u16(), 0xffff, 'signature count', 1);
  const requirements: IntentRequirement[] = [];
  for (let i = 0; i < count; i++) {
    const scheme = reader.u16();
    if (reader.u16() !== 0) throw new Error('Invalid key record');
    const minSignatureLength = reader.u32();
    const maxSignatureLength = reader.u32();
    const publicKey = reader.raw(reader.u32());
    const key = { scheme, minSignatureLength, maxSignatureLength, publicKey };
    requirementLength(key);
    requirements.push(key);
  }
  reader.finish();
  return { suite, requirements };
}

/** Read borrowed authority state. The caller must authenticate its address, owner and deployment separately. */
export function decodeIntentAuthority(wire: Uint8Array): IntentAuthorityState {
  const reader = new Reader(wire);
  reader.tag(AUTHORITY);
  const epoch = reader.u64();
  const nextNonce = reader.u64();
  const length = reader.u32();
  if (epoch === 0n || reader.u32() !== 0) throw new Error('Invalid authority header');
  const policy = decodeIntentPolicy(reader.raw(length));
  // Unused allocated capacity is not part of the policy.
  return { epoch, nextNonce, policy };
}

/** Rotation is an intent addressed to the authorizing program, with one writable unsigned authority role. */
export function intentRotation(program: IntentAddress, authority: IntentAddress, replacement: IntentPolicy): IntentInstruction {
  const encoded = encodeIntentPolicy(replacement);
  const out = new Writer(ROTATE.length + encoded.length);
  out.raw(ROTATE); out.raw(encoded);
  return { programId: program, keys: [{ pubkey: authority, isWritable: true, isSigner: false }], data: out.finish() };
}

/** Use the persisted suite, key epoch and nonce from an authenticated authority read. */
export function encodeAuthorityIntent(
  deployment: Uint8Array, authorizingProgram: IntentAddress, authorityAccount: IntentAddress,
  state: IntentAuthorityState, validFromSlot: bigint, validUntilSlot: bigint, action: IntentInstruction,
): Uint8Array {
  if (state.epoch === 0n || state.nextNonce === U64) throw new RangeError('Unusable authority state');
  return encodeIntent({ deployment, authorizingProgram, authorityAccount, suite: state.policy.suite, keyEpoch: state.epoch },
    { nonce: state.nextNonce, validFromSlot, validUntilSlot }, action);
}
