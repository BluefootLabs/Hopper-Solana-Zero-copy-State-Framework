import { PublicKey, SYSVAR_INSTRUCTIONS_PUBKEY, TransactionInstruction, TransactionMessage, type VersionedMessage } from "@solana/web3.js";
import { Buffer } from "buffer";

/** The parent index is a little-endian u16 at a byte offset in the child's complete instruction data. */
export interface AccountFactExpectation {
  instruction: TransactionInstruction;
  roles?: readonly ("state" | "identity")[];
  parent?: { historyRole: number; indexOffset: number; fact: AccountFactExpectation };
  secondParent?: { indexOffset: number; fact: AccountFactExpectation };
  sameOrigin?: true;
}

/** Packed wire fields in declaration order. Integer atoms use little-endian encoding. */
export type AccountFactBodyLayout =
  | "unit" | "u8" | "i8" | "wireBool" | "u16" | "i16" | "u32" | "i32"
  | "u64" | "i64" | "u128" | "i128" | "address"
  | { readonly array: AccountFactBodyLayout; readonly len: number }
  | { readonly fields: readonly { readonly name: string; readonly type: AccountFactBodyLayout }[] };

/** One step exported from the program's Rust account fact declaration. */
export interface AccountFactStep {
  readonly program: readonly number[];
  readonly discriminator: readonly number[];
  readonly bodySize: number;
  readonly bodyLayout?: AccountFactBodyLayout;
  readonly roles: readonly ("state" | "identity")[];
  readonly parent?: { readonly historyRole: number; readonly indexOffset: number };
  readonly secondParentOffset?: number;
  readonly sameOrigin?: true;
}

/** Attach concrete instruction arguments and account keys to a compiled contract.
 * Supply the child first, followed by its parents in declaration order. */
export function bindAccountFact(
  steps: readonly AccountFactStep[], ...instructions: readonly TransactionInstruction[]
): AccountFactExpectation {
  return bindSteps(steps, instructions);
}

interface ParentIndex { offset: number; step: number }

function bindSteps(
  steps: readonly AccountFactStep[], instructions: readonly TransactionInstruction[],
  onStep?: (index: number, parents: ParentIndex[]) => void,
): AccountFactExpectation {
  if (!steps.length || instructions.length !== steps.length) throw new RangeError("Expected an instruction for each account fact step");
  const pending: { step: number; fact: AccountFactExpectation }[] = [];
  for (let i = steps.length - 1; i >= 0; i--) {
    const step = steps[i], instruction = instructions[i];
    const tag = step.discriminator, program = instruction.programId.toBytes();
    if (step.program.length !== program.length || !step.program.every((b, j) => b === program[j]) || !tag.length ||
        instruction.keys.length !== step.roles.length || instruction.data.length !== tag.length + step.bodySize ||
        !tag.every((b, j) => b === instruction.data[j])) {
      throw new RangeError("Instruction does not match account fact step " + i);
    }
    const fact: AccountFactExpectation = { instruction, roles: step.roles };
    const parents: ParentIndex[] = [];
    function takeParent(offset: number) {
      const parent = pending.pop();
      if (!parent || !Number.isInteger(offset) || offset < tag.length || offset + 2 > instruction.data.length) {
        throw new RangeError("Missing parent or invalid signed index field at step " + i);
      }
      parents.push({ offset, step: parent.step });
      return parent.fact;
    }
    if (step.parent) fact.parent = { ...step.parent, fact: takeParent(step.parent.indexOffset) };
    if (step.secondParentOffset !== undefined) {
      if (!step.parent || Math.abs(step.parent.indexOffset - step.secondParentOffset) < 2) {
        throw new RangeError("A second parent requires a separate signed index");
      }
      fact.secondParent = { indexOffset: step.secondParentOffset, fact: takeParent(step.secondParentOffset) };
    }
    if (step.sameOrigin) {
      if (!fact.parent?.fact.parent || !fact.secondParent?.fact.parent ||
          fact.parent.fact.secondParent || fact.secondParent.fact.secondParent) {
        throw new RangeError("A common origin requires two single-parent reviews");
      }
      fact.sameOrigin = true;
    }
    onStep?.(i, parents);
    pending.push({ step: i, fact });
  }
  if (pending.length !== 1) throw new RangeError("Unexpected extra account fact steps");
  return pending[0].fact;
}

/** Find the latest matching assertion that stays valid through the consumer's outer
 * instruction. Every parent index is taken from its child's actual instruction bytes.
 * Plan again after editing the complete transaction. */
export function findAccountFact(
  instructions: readonly TransactionInstruction[], current: number,
  expected: TransactionInstruction | AccountFactExpectation, feePayer: PublicKey,
): number | undefined {
  if (!Number.isInteger(current) || current < 0 || current >= instructions.length) {
    throw new RangeError("Expected the index of a consumer instruction");
  }
  const matches = factMatcher(instructions, current, feePayer);
  const root = "instruction" in expected ? expected : { instruction: expected };
  for (let at = current - 1; at >= 0; at--) if (matches(root, at, current)) return at;
  return undefined;
}

function factMatcher(instructions: readonly TransactionInstruction[], current: number, feePayer: PublicKey) {
  const writable = new Set([feePayer.toBase58()]);
  const signers = new Set([feePayer.toBase58()]);
  // Through the observer, only the last use of each key can end a validity
  // interval. Later instructions can still promote that key's message-wide grant.
  const lastUse = new Map<string, number>();
  for (const [position, ix] of instructions.entries()) {
    for (const meta of ix.keys) {
      const key = meta.pubkey.toBase58();
      if (meta.isWritable) writable.add(key);
      if (meta.isSigner) signers.add(key);
      if (position <= current) lastUse.set(key, position);
    }
  }
  function matches(fact: AccountFactExpectation, at: number, before: number): boolean {
    if (!Number.isInteger(at) || at < 0 || at >= before) return false;
    const actual = instructions[at], wanted = fact.instruction;
    if (!actual.programId.equals(wanted.programId) || !actual.data.equals(wanted.data) ||
        actual.keys.length !== wanted.keys.length) return false;
    if (fact.roles && (fact.roles.length !== wanted.keys.length ||
        fact.roles.some(role => role !== "state" && role !== "identity"))) {
      throw new RangeError("Expected a state or identity role for every issuer account");
    }
    const parent = fact.parent;
    if (parent && (!Number.isInteger(parent.historyRole) || parent.historyRole < 0 ||
        parent.historyRole >= wanted.keys.length || !Number.isInteger(parent.indexOffset) ||
        parent.indexOffset < 0 || parent.indexOffset + 2 > actual.data.length)) {
      throw new RangeError("Invalid history account or parent index offset");
    }
    for (const [i, meta] of wanted.keys.entries()) {
      const key = meta.pubkey.toBase58();
      if (!actual.keys[i].pubkey.equals(meta.pubkey) || (meta.isSigner && !signers.has(key)) ||
          (meta.isWritable && !writable.has(key))) return false;
      const historyRole = parent?.historyRole === i;
      if (historyRole !== meta.pubkey.equals(SYSVAR_INSTRUCTIONS_PUBKEY)) return false;
      if (!historyRole && fact.roles?.[i] !== "identity" && writable.has(key) &&
          (lastUse.get(key) ?? -1) > at) return false;
    }
    const second = fact.secondParent;
    if (second && (!parent || !Number.isInteger(second.indexOffset) || second.indexOffset < 0 ||
        second.indexOffset + 2 > actual.data.length || Math.abs(second.indexOffset - parent.indexOffset) < 2)) {
      throw new RangeError("Invalid second parent index offset");
    }
    if (fact.sameOrigin && (!parent?.fact.parent || !second?.fact.parent)) return false;
    if (!parent) return true;
    const left = actual.data.readUInt16LE(parent.indexOffset);
    if (!matches(parent.fact, left, at)) return false;
    if (!second) return true;
    const right = actual.data.readUInt16LE(second.indexOffset);
    if (left === right || !matches(second.fact, right, at)) return false;
    return !fact.sameOrigin || instructions[left].data.readUInt16LE(parent.fact.parent!.indexOffset) ===
      instructions[right].data.readUInt16LE(second.fact.parent!.indexOffset);
  }
  return matches;
}

/** Unsigned instructions in consumer-to-origin order. A numeric position distinguishes
 * two appearances of the same instruction object. */
type FactReference = TransactionInstruction | number;
/** A leaf instruction, or an instruction followed by its one or two inputs. */
export type AccountFactTree = FactReference |
  readonly [FactReference, AccountFactTree] | readonly [FactReference, AccountFactTree, AccountFactTree];
export interface AccountFactBinding {
  contract: readonly AccountFactStep[];
  chain: readonly FactReference[];
}
export interface AccountFactTreeBinding {
  contract: readonly AccountFactStep[];
  tree: AccountFactTree;
}

function referencesFor(binding: AccountFactBinding | AccountFactTreeBinding): readonly FactReference[] {
  if (!("tree" in binding)) return binding.chain;
  const references: FactReference[] = [];
  const pending = [binding.tree];
  while (pending.length) {
    const node = pending.pop()!;
    const step = binding.contract[references.length];
    if (!step) throw new RangeError("Too many instructions in the account fact tree");
    const count = Number(step.parent !== undefined) + Number(step.secondParentOffset !== undefined);
    if (typeof node === "number" || "programId" in node) {
      if (count) throw new RangeError("Missing inputs in the account fact tree");
      references.push(node);
    } else {
      if (!count || node.length !== count + 1) throw new RangeError("Wrong number of inputs in the account fact tree");
      references.push(node[0]);
      if (node.length === 3) pending.push(node[2]);
      pending.push(node[1]);
    }
  }
  return references;
}

/** Resolve every declared parent index against the final unsigned order. Only
 * index fields are rewritten. Validate all chains through their own consumer,
 * including message-wide privileges, before returning the linked draft. */
export function linkAccountFacts(
  draft: readonly TransactionInstruction[], bindings: readonly (AccountFactBinding | AccountFactTreeBinding)[], feePayer: PublicKey,
): TransactionInstruction[] {
  const positions = new Map<TransactionInstruction, number>();
  for (const [i, ix] of draft.entries()) positions.set(ix, positions.has(ix) ? -1 : i);
  const patches = new Map<number, { offset: number; parent: number }[]>();
  const chains = bindings.map(binding => {
    const { contract } = binding;
    const indices = referencesFor(binding).map(ref => {
      const at = typeof ref === "number" ? ref : positions.get(ref);
      if (at === undefined || !Number.isInteger(at) || at < 0 || at >= draft.length || at > 65535) {
        throw new RangeError("Expected a unique instruction in the final draft or its exact position");
      }
      return at;
    });
    if (indices.length < 2) throw new RangeError("Expected a consumer and its parent");
    bindSteps(contract, indices.map(i => draft[i]), (i, inputs) => {
      const at = indices[i];
      const next = inputs.map(({ offset, step }) => ({ offset, parent: indices[step] }));
      if (next.some(edge => edge.parent >= at) || (next.length === 2 && next[0].parent === next[1].parent)) {
        throw new RangeError("Expected distinct earlier instructions for the declared inputs");
      }
      const prior = patches.get(at);
      if (prior && (prior.length !== next.length || prior.some((edge, j) =>
          edge.offset !== next[j].offset || edge.parent !== next[j].parent))) {
        throw new RangeError("Two bindings disagree on the inputs of one instruction");
      }
      patches.set(at, next);
    });
    return { contract, indices };
  });
  const linked = draft.slice();
  for (const [at, inputs] of patches) {
    if (!inputs.length) continue;
    const ix = draft[at], data = Buffer.from(ix.data);
    for (const { offset, parent } of inputs) data.writeUInt16LE(parent, offset);
    linked[at] = new TransactionInstruction({ programId: ix.programId, keys: ix.keys, data });
  }
  for (const { contract, indices } of chains) {
    const at = indices[0], expected = bindAccountFact(contract, ...indices.map(i => linked[i]));
    if (!factMatcher(linked, at, feePayer)(expected, at, at + 1)) {
      throw new RangeError("Account fact chain is unavailable at consumer instruction " + at);
    }
  }
  return linked;
}

/** Number distinct account identities by first use. Repeated rows retain their position. */
export function planAccountTable<K extends string | bigint>(keys: readonly K[], maxAccounts: number) {
  if (!Number.isInteger(maxAccounts) || maxAccounts < 1 || maxAccounts > 64) {
    throw new RangeError("Account table capacity must be between 1 and 64");
  }
  if (!keys.length) throw new RangeError("Expected at least one row");
  const indices = new Map<K, number>();
  const entries: K[] = [];
  const selectors = keys.map(key => {
    let index = indices.get(key);
    if (index === undefined) {
      if (entries.length === maxAccounts) throw new RangeError("Too many distinct accounts for the table");
      index = entries.length;
      entries.push(key);
      indices.set(key, index);
    }
    return index;
  });
  return { entries, selectors };
}

// Structural view of Solana Kit's V1CompiledTransactionMessage. The Kit decoder owns the wire format.
interface KitV1Message {
  readonly version: 1;
  readonly numStaticAccounts: number;
  readonly numInstructions: number;
  readonly staticAccounts: readonly string[];
  readonly header: {numSignerAccounts: number; numReadonlySignerAccounts: number; numReadonlyNonSignerAccounts: number};
  readonly instructionHeaders: readonly {programAccountIndex: number; numInstructionAccounts: number; numInstructionDataBytes: number}[];
  readonly instructionPayloads: readonly {
    instructionAccountIndices: readonly number[];
    instructionData: Pick<Uint8Array, "buffer" | "byteOffset" | "byteLength">;
  }[];
}

export interface TransactionScheduleInput {
  message: VersionedMessage | KitV1Message;
  lookup?: Parameters<typeof TransactionMessage.decompile>[1];
}

// web3.js has a version 1 message of its own from 1.99.0, read through the
// same methods as its legacy and version 0 messages. Only Kit's compiled
// message carries `staticAccounts`, so the shape tells them apart where the
// version number no longer does.
function isKitV1(message: TransactionScheduleInput["message"]): message is KitV1Message {
  return "staticAccounts" in message;
}

function accountGrants({message, lookup}: TransactionScheduleInput) {
  if (!isKitV1(message)) {
    const keys = message.getAccountKeys(lookup);
    if (keys.length === 0 || !message.isAccountSigner(0) || !message.isAccountWritable(0)) throw new Error("Missing writable fee payer");
    return Array.from({length:keys.length}, (_, i) => ({
      pubkey:keys.get(i)!, isSigner:message.isAccountSigner(i), isWritable:message.isAccountWritable(i),
    }));
  }
  if (lookup !== undefined) throw new Error("A v1 message cannot use address lookup tables");
  const {staticAccounts, instructionHeaders, instructionPayloads} = message;
  const {numSignerAccounts:signers, numReadonlySignerAccounts:signedReads, numReadonlyNonSignerAccounts:unsignedReads} = message.header;
  if (![signers,signedReads,unsignedReads].every(n => Number.isInteger(n) && n >= 0) ||
      signers <= signedReads || signers > staticAccounts.length || unsignedReads > staticAccounts.length - signers ||
      staticAccounts.length > 256 || message.numStaticAccounts !== staticAccounts.length ||
      message.numInstructions !== instructionHeaders.length || instructionHeaders.length !== instructionPayloads.length) {
    throw new Error("Invalid v1 account or instruction header");
  }
  return staticAccounts.map((key, i) => ({
    pubkey:new PublicKey(key), isSigner:i < signers,
    isWritable:i < signers ? i < signers - signedReads : i < staticAccounts.length - unsignedReads,
  }));
}

export function profileMessage(input: TransactionScheduleInput) {
  const accounts = accountGrants(input);
  const {message,lookup} = input;
  if (!isKitV1(message)) {
    return {accounts, instructions:TransactionMessage.decompile(message,lookup).instructions};
  }
  const {instructionHeaders,instructionPayloads} = message;
  const account = (i: number) => {
    if (!Number.isInteger(i) || !accounts[i]) throw new Error("Invalid v1 account index");
    return accounts[i];
  };
  const instructions = instructionHeaders.map((header, i) => {
    const {instructionData, instructionAccountIndices} = instructionPayloads[i];
    if (header.numInstructionDataBytes !== instructionData.byteLength ||
        header.numInstructionAccounts !== instructionAccountIndices.length || header.programAccountIndex === 0) {
      throw new Error("Invalid v1 instruction payload");
    }
    const {buffer, byteOffset, byteLength} = instructionData;
    const data = buffer instanceof ArrayBuffer ? Buffer.from(buffer, byteOffset, byteLength)
      : Buffer.from(new Uint8Array(buffer, byteOffset, byteLength));
    return new TransactionInstruction({programId:account(header.programAccountIndex).pubkey,
      keys:instructionAccountIndices.map(account), data});
  });
  return {accounts, instructions};
}

/** Group compiled messages into the fewest ordered rounds allowed by their declared account grants.
 * Each transaction has unit duration. Every overlapping write preserves the caller's input order.
 * Resolve v0 address tables against the bank the messages target. This function does not submit messages.
 */
export function scheduleTransactions(inputs: readonly TransactionScheduleInput[]) {
  const batches: number[][] = [];
  const stages: {round: number; predecessor?: number; account?: string}[] = [];
  const history = new Map<string, {writer?: number; deepestReader?: number}>();
  for (const [position,input] of inputs.entries()) {
    const accounts = accountGrants(input);
    const locks = new Map<string,boolean>();
    let round = 0;
    let predecessor: number | undefined;
    let account: string | undefined;
    for (const {pubkey,isWritable} of accounts) {
      const key = pubkey.toBase58();
      if (locks.has(key)) throw new Error("Duplicate key in transaction account list");
      locks.set(key,isWritable);
      const prior = history.get(key);
      if (!prior) continue;
      for (const p of [prior.writer, isWritable ? prior.deepestReader : undefined]) {
        if (p !== undefined && stages[p].round >= round) {
          round = stages[p].round + 1;
          predecessor = p;
          account = key;
        }
      }
    }
    stages.push({round, predecessor, account});
    (batches[round] ??= []).push(position);
    for (const [key,writable] of locks) {
      if (writable) {
        history.set(key,{writer:position});
      } else {
        const prior = history.get(key) ?? {};
        if (prior.deepestReader === undefined || stages[prior.deepestReader].round < round) prior.deepestReader = position;
        history.set(key,prior);
      }
    }
  }
  const criticalPath: {transaction: number; waitsOn?: string}[] = [];
  let at: number | undefined = batches[batches.length - 1]?.[0];
  while (at !== undefined) {
    const stage: (typeof stages)[number] = stages[at];
    criticalPath.push(stage.account === undefined ? {transaction:at} : {transaction:at, waitsOn:stage.account});
    at = stage.predecessor;
  }
  criticalPath.reverse();
  return {batches, criticalPath};
}

