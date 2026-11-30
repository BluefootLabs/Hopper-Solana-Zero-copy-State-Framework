import { Buffer } from "buffer";

interface WireStep {
  readonly name: string; readonly type: string; readonly size?: number;
  readonly max?: number; readonly stride?: number; readonly utf8?: boolean;
}
interface SourceEntry {
  readonly name: string;
  readonly discriminator: readonly number[];
  readonly accounts: readonly string[];
  readonly positional: boolean;
  readonly optional: readonly string[];
  readonly maxRemaining: number;
  readonly operands?: readonly {name: string; offset: number; size: number; type: string}[];
  readonly wirePrefix?: readonly WireStep[];
  readonly keyForm?: {readonly tag: number; readonly prefix: readonly WireStep[]};
  readonly fieldLayouts?: readonly {
    role: string; field: string; layout: string; layoutId: string; offset: number; size: number; type: string;
  }[];
}

interface SourceRoutes {
  locate?: (layout: string, program: PublicKey, namespace: PublicKey, id: bigint) =>
    {page: PublicKey; slot: number; number: bigint; field: string};
}

interface SourceGuard {
  readonly condition: string;
  readonly branch: string;
}

interface SourceRole {
  readonly name: string;
  readonly source: string | null;
  readonly expression?: string;
  readonly signer: boolean;
  readonly writable: boolean;
}

interface SourceSite {
  readonly builder: string;
  readonly builderPath?: string;
  readonly method: string;
  readonly roles: readonly SourceRole[];
  readonly programSource?: string;
  readonly operands: Readonly<Record<string, string>>;
  readonly signer: {
    readonly argument: string | null;
    readonly bindings: readonly { readonly name: string; readonly expression: string }[];
    readonly bindingsTruncated?: boolean;
  };
  readonly guards: readonly SourceGuard[];
  readonly via: readonly string[];
}

interface SourceRecordGroup {
  readonly layout: string;
  readonly field: string;
  readonly ownerProgram?: string;
  readonly bindings: readonly {name: string; namespace: string | {argument: string}; id: string; writable?: boolean}[];
}

interface SourceCallTable {
  readonly schema?: string;
  readonly observations?: readonly string[];
  readonly handlers: readonly {
    readonly name: string;
    readonly accountKeyForm?: {readonly argument: string; readonly tag: number};
    readonly sites: readonly SourceSite[];
    readonly recordBorrows?: SourceRecordGroup;
    readonly recordGroups?: readonly SourceRecordGroup[];
    readonly outcomes?: readonly {
      role: string; field: string; argument: string; relation: "credit" | "debit" | "equals";
      record?: {namespace: string; id: string};
    }[];
    readonly accountConditions?: readonly {
      readonly role: string;
      readonly condition: string;
      readonly guards: readonly SourceGuard[];
      readonly via: readonly string[];
    }[];
    readonly unknowns: readonly {
      readonly reason: string;
      readonly expression: string;
      readonly guards: readonly SourceGuard[];
      readonly via: readonly string[];
    }[];
  }[];
}

function endOfStep(data: Buffer, offset: number, step: WireStep): number {
  if (step.size !== undefined) {
    if (offset + step.size > data.length) throw new Error("Truncated instruction operand");
    return offset + step.size;
  }
  if (step.max === undefined || step.stride === undefined || offset + 2 > data.length) throw new Error("Invalid instruction prefix");
  const count = data.readUInt16LE(offset);
  const end = offset + 2 + count * step.stride;
  if (count > step.max || end > data.length) throw new Error("Invalid bounded instruction operand");
  if (step.utf8) new TextDecoder("utf-8", {fatal:true}).decode(data.subarray(offset + 2, end));
  return end;
}

function keyOffset(data: Buffer, start: number, prefix: readonly WireStep[]) {
  return prefix.reduce((offset,step) => endOfStep(data,offset,step),start);
}

/** Recover the ordinary instruction for logical inspection. Physical grants are read from the signed message. */
export function unpackAddressArgument(ix: TransactionInstruction, expectedProgramId: PublicKey): TransactionInstruction {
  if (!ix.programId.equals(expectedProgramId)) throw new Error("Unexpected program ID");
  const entry = sourceEntries.find(e => e.keyForm && e.keyForm.tag === ix.data[0]);
  if (!entry?.keyForm) return ix;
  if (ix.data.length < 2) throw new Error("Missing account-key selector");
  const selector = ix.data[1];
  const key = selector === 0 ? ix.keys[ix.keys.length - 1] : ix.keys[selector - 1];
  if (!key) throw new Error("Invalid account-key selector");
  const offset = keyOffset(ix.data,2,entry.keyForm.prefix);
  return new TransactionInstruction({programId:ix.programId, keys:selector === 0 ? ix.keys.slice(0,-1) : ix.keys,
    data:Buffer.concat([Uint8Array.from(entry.discriminator),ix.data.subarray(2,offset),key.pubkey.toBuffer(),ix.data.subarray(offset)])});
}

/**
 * Pack opted-in Address operands using keys already present in this unsigned transaction draft.
 * Instruction order, fee payer and transaction-wide privileges are preserved. Run before signing.
 */
export function packAddressArguments(program: PublicKey, payer: PublicKey, instructions: readonly TransactionInstruction[]) {
  const available = new Set([payer.toBase58()]);
  for (const ix of instructions) {
    available.add(ix.programId.toBase58());
    for (const meta of ix.keys) available.add(meta.pubkey.toBase58());
  }
  return instructions.map(ix => {
    if (!ix.programId.equals(program)) return ix;
    const entry = sourceEntries.find(e => e.keyForm && e.discriminator.every((b,i) => ix.data[i] === b));
    if (!entry?.keyForm) return ix;
    const start = entry.discriminator.length, offset = keyOffset(ix.data,start,entry.keyForm.prefix);
    if (offset + 32 > ix.data.length) throw new Error("Truncated address argument");
    const address = new PublicKey(ix.data.subarray(offset,offset + 32));
    if (!available.has(address.toBase58())) return ix;
    const index = ix.keys.findIndex(meta => meta.pubkey.equals(address));
    if (index >= 255) return ix;
    const keys = index >= 0 ? ix.keys : [...ix.keys,{pubkey:address,isSigner:false,isWritable:false}];
    return new TransactionInstruction({programId:program, keys,
      data:Buffer.concat([Buffer.from([entry.keyForm.tag,index + 1]),ix.data.subarray(start,offset),ix.data.subarray(offset + 32)])});
  });
}

/**
 * Fit a draft to its signed wire budget. Try eligible instructions in call order and stop
 * as soon as the transaction fits. Supply a byte counter for the actual message format.
 */
export function fitAddressArguments(program: PublicKey, payer: PublicKey, instructions: readonly TransactionInstruction[],
  maxBytes: number, measure: (draft: readonly TransactionInstruction[]) => number) {
  if (!Number.isSafeInteger(maxBytes) || maxBytes < 1) throw new RangeError("Invalid transaction byte limit");
  const size = (draft: readonly TransactionInstruction[]) => {
    const bytes = measure(draft);
    if (!Number.isSafeInteger(bytes) || bytes < 1) throw new RangeError("Invalid transaction wire size");
    return bytes;
  };
  const draft = instructions.slice(), packedIndices: number[] = [];
  const originalBytes = size(draft);
  let bytes = originalBytes;
  if (bytes > maxBytes) {
    const candidates = packAddressArguments(program,payer,instructions);
    for (const [index,candidate] of candidates.entries()) {
      if (candidate === instructions[index]) continue;
      draft[index] = candidate;
      const next = size(draft);
      if (next >= bytes) {
        draft[index] = instructions[index];
        continue;
      }
      bytes = next;
      packedIndices.push(index);
      if (bytes <= maxBytes) break;
    }
  }
  return {instructions:draft, originalBytes, bytes, packedIndices, fits:bytes <= maxBytes};
}

/**
 * Bind the handler's source-level call candidates to this instruction's account keys.
 * A conditional site may be skipped during execution. Unresolved role and program keys are null.
 */
export function describeInstructionCalls(ix: TransactionInstruction, expectedProgramId: PublicKey) {
  ix = unpackAddressArgument(ix,expectedProgramId);
  const matches = sourceEntries.filter(entry =>
    entry.discriminator.length > 0 && entry.discriminator.length <= ix.data.length &&
    entry.discriminator.every((byte, index) => ix.data[index] === byte)
  );
  if (matches.length !== 1) throw new Error("Unknown or ambiguous instruction discriminator");
  const entry = matches[0];
  if (!entry.positional) throw new Error("Cannot bind account positions for this instruction");
  const optional = new Set(entry.optional);
  if (entry.accounts.slice(ix.keys.length).some(name => !optional.has(name)) ||
      ix.keys.length > entry.accounts.length + entry.maxRemaining) {
    throw new Error("Unexpected instruction account count");
  }
  const positions = new Map<string, PublicKey | null>(entry.accounts.map((name, index) => {
    const meta = ix.keys[index];
    if (!meta) return [name, null] as const;
    if (optional.has(name) && meta.pubkey.equals(expectedProgramId)) {
      if (meta.isSigner || meta.isWritable) throw new Error("Optional placeholder must be read-only and unsigned");
      return [name, null] as const;
    }
    return [name, meta.pubkey] as const;
  }));
  if (positions.size !== entry.accounts.length) throw new Error("Ambiguous instruction account names");
  const handlers = sourceCalls.handlers.filter(handler => handler.name === entry.name);
  if (handlers.length !== 1) throw new Error("Missing or ambiguous source call metadata");
  const handler = handlers[0];
  function resolve(name: string | null | undefined): PublicKey | null {
    return name == null ? null : positions.get(name) ?? null;
  }
  function operandFor(name: string) {
    const fixed = entry.operands?.find(arg => arg.name === name);
    if (fixed || !entry.wirePrefix) return fixed;
    let offset = entry.discriminator.length;
    for (const step of entry.wirePrefix) {
      const end = endOfStep(ix.data,offset,step);
      if (step.size !== undefined && step.name === name) return {name,offset,size:step.size,type:step.type};
      offset = end;
    }
  }
  function recordId(name: string): bigint {
    const arg = operandFor(name);
    if (!arg || arg.size !== 8 || arg.type !== "u64") throw new Error("Cannot resolve indexed record ID from this manifest");
    if (arg.offset + 8 > ix.data.length) throw new Error("Truncated record ID");
    return new DataView(ix.data.buffer, ix.data.byteOffset, ix.data.byteLength).getBigUint64(arg.offset, true);
  }
  const groups = handler.recordGroups ?? (handler.recordBorrows && [handler.recordBorrows]);
  const pages = new Map<string, {index: number; group: SourceRecordGroup}>();
  const seen = new Map<string, boolean>();
  const recordBorrows = groups?.flatMap(borrowed => borrowed.bindings.map(({name, namespace: role, id: argument, writable = true}) => {
    const address = typeof role === "string" ? undefined : operandFor(role.argument);
    const namespace = typeof role === "string" ? resolve(role)
      : address?.type === "Pubkey" && address.size === 32 && address.offset + 32 <= ix.data.length
        ? new PublicKey(ix.data.subarray(address.offset,address.offset+32)) : null;
    if (!namespace || !sourceRoutes.locate) throw new Error("Cannot resolve record namespace or layout");
    const id = recordId(argument);
    const ownerProgram = borrowed.ownerProgram && borrowed.ownerProgram !== "self" ? new PublicKey(borrowed.ownerProgram) : expectedProgramId;
    const {page, number, slot, field} = sourceRoutes.locate(borrowed.layout, ownerProgram, namespace, id);
    const key = page.toBase58();
    const existing = pages.get(key);
    const pageIndex = existing?.index ?? pages.size;
    const cell = key + "/" + slot;
    const meta = ix.keys[entry.accounts.length + pageIndex];
    const prior = seen.get(cell);
    if ((existing && existing.group !== borrowed) ||
        field !== borrowed.field || !meta || (writable && !meta.isWritable) || !page.equals(meta.pubkey) ||
        (prior !== undefined && (prior || writable)) || ix.keys.slice(0, entry.accounts.length).some(m => m.pubkey.equals(page))) {
      throw new Error("Incorrect or repeated mutable record binding");
    }
    if (!existing) pages.set(key, {index: pageIndex, group: borrowed});
    seen.set(cell, writable);
    return {name, namespace, id, layout: borrowed.layout, ownerProgram, field, page, pageNumber: number, pageIndex, slot, writable, pageWritable: meta.isWritable};
  }));
  if (groups && ix.keys.length !== entry.accounts.length + pages.size) throw new Error("Unexpected record page count");
  return {
    instruction: entry.name,
    ...(recordBorrows && {recordBorrows}),
    outcomes: (handler.outcomes ?? []).map(rule => {
      const operand = operandFor(rule.argument);
      const location = entry.fieldLayouts?.find(f => f.role === rule.role && f.field === rule.field);
      if (operand && operand.offset + operand.size > ix.data.length) throw new Error("Truncated outcome operand");
      const pubkey = resolve(rule.role);
      let resolved = location ? {...location} : null;
      let logicalRecord: {namespace: PublicKey; id: bigint; pageNumber: bigint; slot: number} | null = null;
      const record = rule.record;
      if (record) {
        const namespace = resolve(record.namespace);
        if (!sourceRoutes.locate || !namespace || !location || !operand) {
          throw new Error("Cannot resolve indexed transition from this manifest and instruction");
        }
        const id = recordId(record.id);
        const route = sourceRoutes.locate(location.layout, expectedProgramId, namespace, id);
        if (!pubkey?.equals(route.page) || route.field !== rule.field) throw new Error("Incorrect page for indexed transition");
        resolved = {...location, offset:location.offset + route.slot * location.size};
        logicalRecord = {namespace,id,pageNumber:route.number,slot:route.slot};
      }
      return {
        ...rule, pubkey, location: resolved, logicalRecord, expectedType: operand?.type ?? null,
        expectedBytes: operand ? Uint8Array.from(ix.data.subarray(operand.offset, operand.offset + operand.size)) : null,
      };
    }),
    accountConditions: (handler.accountConditions ?? []).map(rule => ({...rule, pubkey: resolve(rule.role)})),
    sites: handler.sites.map(site => ({
      ...site,
      programId: resolve(site.programSource),
      roles: site.roles.map(role => ({ ...role, pubkey: resolve(role.source) })),
    })),
    unknowns: handler.unknowns,
  };
}

/** Accept web3.js legacy/v0 messages and v1 messages decoded by Solana Kit. */
export function captureRecordWorkload(
  layout: string,
  program: PublicKey,
  windows: readonly (readonly TransactionScheduleInput[])[],
  options: {ownerProgram?: PublicKey; fixedPrograms?: readonly PublicKey[]} = {},
) {
  if (!windows.length) throw new Error("A record workload needs a transaction window");
  const owner = options.ownerProgram ?? program;
  const fixedPrograms = new Set(options.fixedPrograms?.map(key => key.toBase58()));
  const allPages = new Set<string>();
  const allFixed = new Set<string>();
  const captured = windows.map(window => {
    if (!window.length) throw new Error("Empty record transaction window");
    return window.map(input => {
      const {accounts, instructions} = profileMessage(input);
      if (!instructions.length) throw new Error("Empty record transaction");
      allFixed.add(accounts[0].pubkey.toBase58());
      const records = new Map<string, {namespace: string; id: string; writable: boolean}>();
      const routedPages = new Set<string>();
      const writablePages = new Set<string>();
      for (const ix of instructions) {
        const programKey = ix.programId.toBase58();
        allFixed.add(programKey);
        if (!ix.programId.equals(program) && fixedPrograms.has(programKey)) {
          for (const meta of ix.keys) allFixed.add(meta.pubkey.toBase58());
          continue;
        }
        const {recordBorrows} = describeInstructionCalls(ix, program);
        if (!recordBorrows?.length) throw new Error("Placement capture requires named record instructions");
        const pages = new Set<string>();
        for (const record of recordBorrows) {
          if (record.layout !== layout || !record.ownerProgram.equals(owner)) continue;
          const namespace = record.namespace.toBase58();
          const id = record.id.toString();
          const cell = namespace + "/" + id;
          const page = record.page.toBase58();
          pages.add(page);
          routedPages.add(page);
          allPages.add(page);
          if (record.writable) writablePages.add(page);
          records.set(cell, {namespace, id, writable: record.writable || records.get(cell)?.writable === true});
        }
        for (const meta of ix.keys) {
          const address = meta.pubkey.toBase58();
          if (!pages.has(address)) allFixed.add(address);
        }
      }
      const reads: {namespace: string; id: string}[] = [];
      const writes: typeof reads = [];
      const readAccounts: string[] = [];
      const writeAccounts: string[] = [];
      for (const {namespace, id, writable} of records.values()) {
        (writable ? writes : reads).push({namespace, id});
      }
      const seen = new Set<string>();
      for (const {pubkey, isWritable: writable, isSigner} of accounts) {
        const address = pubkey.toBase58();
        if (seen.has(address)) throw new Error("Duplicate transaction account");
        seen.add(address);
        if (routedPages.has(address)) {
          if (isSigner) throw new Error("A fitted record page cannot sign");
          if (writable !== writablePages.has(address)) throw new Error("Page grant disagrees with declared record access");
        } else {
          allFixed.add(address);
          (writable ? writeAccounts : readAccounts).push(address);
        }
      }
      return {reads, writes, readAccounts, writeAccounts};
    });
  });
  if (!allPages.size) throw new Error("No named records matched the requested layout and owner");
  for (const key of allFixed) {
    if (allPages.has(key)) throw new Error("A fitted page also has a fixed account role in this workload");
  }
  return captured;
}
