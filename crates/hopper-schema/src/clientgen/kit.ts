import {
  AccountRole, address, appendTransactionMessageInstructions, compileTransaction,
  createTransactionMessage, getAddressDecoder, getAddressEncoder,
  getBase64EncodedWireTransaction, getCompiledTransactionMessageDecoder, getProgramDerivedAddress,
  getTransactionEncoder, setTransactionMessageConfig, setTransactionMessageFeePayer,
  setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash,
  type AccountMeta, type Address, type Blockhash, type Instruction, type Rpc,
  type SolanaRpcApi, type TransactionSigner,
} from "@solana/kit";

export type { Address, Instruction, TransactionSigner } from "@solana/kit";
export { getAddressDecoder };

/** Encode exactly the 32 wire bytes used by Hopper's native address type. */
export function encodeKitAddress(value: Address) {
  return getAddressEncoder().encode(address(value));
}

export function kitAccountMeta(
  input: Address | TransactionSigner | null | undefined,
  programId: Address, signer: boolean, writable: boolean, optional: boolean,
): AccountMeta {
  if (input == null) {
    if (!optional) throw new Error("Missing required account");
    return { address: address(programId), role: AccountRole.READONLY };
  }
  const key = address(typeof input === "string" ? input : input.address);
  if (optional && key === programId) return { address: key, role: AccountRole.READONLY };
  const role = signer
    ? writable ? AccountRole.WRITABLE_SIGNER : AccountRole.READONLY_SIGNER
    : writable ? AccountRole.WRITABLE : AccountRole.READONLY;
  if (typeof input === "string") return { address: key, role };
  if (!signer) throw new Error("A non-signer account cannot carry a transaction signer");
  const meta = { address: key, role, signer: input };
  return meta;
}

type KitAccountInput = Address | TransactionSigner | null | undefined;

type KitPdaOperand =
  | {readonly executingProgram: true}
  | {readonly account: string}
  | {readonly address: string}
  | {readonly bytes: readonly number[]}
  | {readonly argument: string; readonly bits: number; readonly signed: boolean; readonly littleEndian: boolean};

interface KitPdaRecipe {
  readonly role: string;
  readonly program: KitPdaOperand;
  readonly seeds: readonly KitPdaOperand[];
}

function kitIntegerSeed(value: unknown, bits: number, signed: boolean, littleEndian: boolean) {
  if (![8, 16, 32, 64, 128].includes(bits) ||
      (typeof value !== "bigint" && (typeof value !== "number" || !Number.isSafeInteger(value)))) {
    throw new RangeError("Invalid PDA integer seed");
  }
  const n = BigInt(value);
  if ((signed ? BigInt.asIntN(bits, n) : BigInt.asUintN(bits, n)) !== n)
    throw new RangeError("PDA integer seed out of range");
  let raw = BigInt.asUintN(bits, n);
  const bytes = new Uint8Array(bits / 8);
  for (let i = 0; i < bytes.length; i++) {
    bytes[littleEndian ? i : bytes.length - 1 - i] = Number(raw & 255n);
    raw >>= 8n;
  }
  return bytes;
}

/** Resolve a manifest's canonical PDA recipes without RPC or web3.js.
 * Explicit addresses and signer objects are retained; null omits an optional
 * account. Dependencies are evaluated before their consumers, independent
 * of instruction account order. Unknown seeds are never guessed.
 */
export async function resolveKitAccounts(
  programId: Address,
  input: Readonly<Record<string, KitAccountInput>>,
  args: Readonly<Record<string, unknown>>,
  recipes: readonly KitPdaRecipe[],
  optionalRoles: readonly string[],
): Promise<Record<string, KitAccountInput>> {
  const program = address(programId);
  const keys = Object.assign(Object.create(null) as Record<string, KitAccountInput>, input);
  const argumentsSnapshot = {...args};
  const byRole = new Map(recipes.map(recipe => [recipe.role, recipe]));
  const optional = new Set(optionalRoles);
  if (byRole.size !== recipes.length) throw new Error("Duplicate PDA recipe role");
  const visiting = new Set<string>();

  async function key(role: string): Promise<Address> {
    const existing = keys[role];
    if (existing !== undefined) {
      if (existing === null) throw new Error("Missing PDA dependency: " + role);
      const resolved = address(typeof existing === "string" ? existing : existing.address);
      if (optional.has(role) && resolved === program)
        throw new Error("Absent optional PDA dependency: " + role);
      return resolved;
    }
    const recipe = byRole.get(role);
    if (!recipe) throw new Error("Supply account: " + role);
    if (visiting.has(role)) throw new Error("Cyclic PDA dependencies; supply an explicit address for " + role);
    visiting.add(role);
    try {
      const programAddress = await addressOperand(recipe.program);
      if (recipe.seeds.length > 15) throw new RangeError("Too many PDA seeds: " + role);
      const seeds: (ReturnType<typeof encodeKitAddress> | Uint8Array)[] = [];
      for (const operand of recipe.seeds) {
        let seed;
        if ("bytes" in operand) {
          if (operand.bytes.some(byte => !Number.isInteger(byte) || byte < 0 || byte > 255))
            throw new RangeError("Invalid byte seed: " + role);
          seed = Uint8Array.from(operand.bytes);
        } else if ("argument" in operand) {
          seed = kitIntegerSeed(argumentsSnapshot[operand.argument], operand.bits, operand.signed, operand.littleEndian);
        } else {
          seed = encodeKitAddress(await addressOperand(operand));
        }
        if (seed.length > 32) throw new RangeError("PDA seed exceeds 32 bytes: " + role);
        seeds.push(seed);
      }
      const [derived] = await getProgramDerivedAddress({programAddress, seeds});
      keys[role] = derived;
      return derived;
    } finally {
      visiting.delete(role);
    }
  }

  async function addressOperand(operand: KitPdaOperand): Promise<Address> {
    if ("executingProgram" in operand) return program;
    if ("address" in operand) return address(operand.address);
    if ("account" in operand) return key(operand.account);
    throw new Error("PDA program operand must resolve to an address");
  }

  for (const recipe of recipes) {
    // Explicit addresses can intentionally select noncanonical accounts.
    // Explicit null preserves an optional omission, including dependencies.
    if (keys[recipe.role] !== undefined) continue;
    await key(recipe.role);
  }
  return keys;
}

export interface V1ResourceConfig {
  computeUnitLimit: number;
  loadedAccountsDataSizeLimit: number;
  /** Absolute priority fee, not micro-lamports per compute unit. */
  priorityFeeLamports?: bigint;
  heapSize?: number;
}

export interface V1Lifetime {
  blockhash: Blockhash;
  lastValidBlockHeight: bigint;
}

function checkedConfig(config: V1ResourceConfig) {
  const {computeUnitLimit, loadedAccountsDataSizeLimit, priorityFeeLamports, heapSize} = config;
  if (!Number.isSafeInteger(computeUnitLimit) || computeUnitLimit <= 0 || computeUnitLimit > 1_400_000)
    throw new RangeError("computeUnitLimit must be between 1 and 1,400,000");
  if (!Number.isSafeInteger(loadedAccountsDataSizeLimit) ||
      loadedAccountsDataSizeLimit <= 0 || loadedAccountsDataSizeLimit > 64 * 1024 * 1024)
    throw new RangeError("loadedAccountsDataSizeLimit must be between 1 and 64 MiB");
  if (priorityFeeLamports !== undefined &&
      (typeof priorityFeeLamports !== "bigint" || BigInt.asUintN(64, priorityFeeLamports) !== priorityFeeLamports))
    throw new RangeError("priorityFeeLamports must fit u64");
  if (heapSize !== undefined &&
      (!Number.isSafeInteger(heapSize) || heapSize < 32 * 1024 || heapSize > 256 * 1024 || heapSize % 1024 !== 0))
    throw new RangeError("heapSize must be 32 to 256 KiB in 1 KiB steps");
  return {
    computeUnitLimit, loadedAccountsDataSizeLimit,
    ...(priorityFeeLamports === undefined ? {} : {priorityFeeLamports}),
    ...(heapSize === undefined ? {} : {heapSize}),
  };
}

/** A version 1 message with explicit nonzero resource limits.
 * Uses Kit's compiler and encoder, never a second implementation of the wire format.
 * The returned message retains any supplied Kit signer objects.
 */
export function createV1Message(
  payer: Address | TransactionSigner,
  lifetime: V1Lifetime,
  instructions: readonly Instruction[],
  config: V1ResourceConfig,
) {
  if (!instructions.length) throw new Error("Supply at least one instruction");
  for (const ix of instructions) {
    if (ix.programAddress === "ComputeBudget111111111111111111111111111111")
      throw new Error("Use the v1 resource config instead of ComputeBudget instructions");
    if (ix.accounts?.some(meta => "lookupTableAddress" in meta))
      throw new Error("Version 1 does not support address lookup tables");
  }
  const initial = createTransactionMessage({version: 1});
  const funded = typeof payer === "string"
    ? setTransactionMessageFeePayer(address(payer), initial)
    : setTransactionMessageFeePayerSigner(payer, initial);
  const live = setTransactionMessageLifetimeUsingBlockhash(lifetime, funded);
  const populated = appendTransactionMessageInstructions(instructions, live);
  return setTransactionMessageConfig(checkedConfig(config), populated);
}

/** Compile a message once, check the serialized transaction size, and preserve
 * the exact unsigned bytes suitable for RPC simulation and external signing.
 */
export function prepareV1Transaction(
  payer: Address | TransactionSigner, lifetime: V1Lifetime,
  instructions: readonly Instruction[], config: V1ResourceConfig,
) {
  const message = createV1Message(payer, lifetime, instructions, config);
  const transaction = compileTransaction(message);
  const bytes = getTransactionEncoder().encode(transaction).length;
  if (bytes > 4096) throw new RangeError("Version 1 transaction exceeds 4,096 bytes");
  const wire = getBase64EncodedWireTransaction(transaction);
  const compiled = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  if (compiled.version !== 1) throw new Error("Expected a compiled version 1 message");
  const {numSignerAccounts: signers, numReadonlySignerAccounts: signedReads,
    numReadonlyNonSignerAccounts: unsignedReads} = compiled.header;
  const grants = compiled.staticAccounts.map((key, index) => ({
    address: key, signer: index < signers,
    writable: index < signers ? index < signers - signedReads
      : index < compiled.staticAccounts.length - unsignedReads,
  }));
  return { message, transaction, wire, bytes, grants };
}

export interface V1PlanRequest {
  payer: Address | TransactionSigner;
  lifetime: V1Lifetime;
  config: V1ResourceConfig;
  /** Addresses of additional signers the caller can supply. */
  additionalSigners?: readonly Address[];
  alternatives: readonly {name: string; instructions: readonly Instruction[]}[];
  before?: readonly Instruction[];
  after: readonly Instruction[];
  commitment?: "processed" | "confirmed" | "finalized";
  minContextSlot?: bigint;
}

type Grant = {address: Address; signer: boolean; writable: boolean};

function strictlyFewerGrants(a: readonly Grant[], b: readonly Grant[]) {
  const other = new Map(b.map(grant => [grant.address, grant]));
  let strict = a.length < b.length;
  for (const grant of a) {
    const match = other.get(grant.address);
    if (!match || (grant.signer && !match.signer) || (grant.writable && !match.writable)) return false;
    if (grant.signer !== match.signer || grant.writable !== match.writable) strict = true;
  }
  return strict;
}

/** Simulate caller-approved alternatives at one blockhash and budget.
 * Compile every complete draft before the first RPC await. A successful
 * simulation is evidence at its returned slot, not a guarantee of execution.
 * Supply trusted outcome checks in after; they remain in the signed bytes.
 */
export async function compareV1TransactionPlans(
  rpc: Pick<Rpc<SolanaRpcApi>, "simulateTransaction">, request: V1PlanRequest,
) {
  if (!request.after?.length) throw new Error("Supply at least one on-chain outcome check");
  if (!request.alternatives.length) throw new Error("Supply at least one transaction alternative");
  const names = request.alternatives.map(plan => plan.name);
  if (names.some(name => !name.trim()) || new Set(names).size !== names.length)
    throw new Error("Transaction alternatives need distinct, nonempty names");
  const available = new Set([typeof request.payer === "string" ? request.payer : request.payer.address,
    ...(request.additionalSigners ?? [])]);
  const commitment = request.commitment ?? "confirmed";
  const minContextSlot = request.minContextSlot;
  const drafts = request.alternatives.map(plan => {
    try {
      const instructions = [...(request.before ?? []), ...plan.instructions, ...request.after];
      const prepared = prepareV1Transaction(request.payer, request.lifetime, instructions, request.config);
      const localSigners = new Set(available);
      for (const ix of instructions) {
        for (const meta of ix.accounts ?? []) {
          if ("signer" in meta) localSigners.add(meta.address);
        }
      }
      const missing = prepared.grants.find(grant => grant.signer && !localSigners.has(grant.address));
      if (missing) throw new Error("Missing signer " + missing.address);
      return {name: plan.name, prepared};
    } catch (error) {
      return {name: plan.name, reason: String(error)};
    }
  });
  const results = await Promise.all(drafts.map(async draft => {
    if (!draft.prepared) return {status: "ineligible" as const, name: draft.name, reason: draft.reason};
    try {
      const {context, value} = await rpc.simulateTransaction(draft.prepared.wire, {
        encoding: "base64", sigVerify: false, replaceRecentBlockhash: false, commitment,
        ...(minContextSlot === undefined ? {} : {minContextSlot}),
      }).send();
      if (value.err !== null) return {status: "rejected" as const, name: draft.name,
        slot: context.slot, error: value.err, logs: value.logs};
      return {status: "passed" as const, name: draft.name, slot: context.slot,
        accounts: draft.prepared.grants, unsignedTransaction: draft.prepared.wire,
        bytes: draft.prepared.bytes, unitsConsumed: value.unitsConsumed};
    } catch (error) {
      return {status: "unavailable" as const, name: draft.name, reason: String(error)};
    }
  }));
  const passed = results.filter(result => result.status === "passed");
  const minimalGrants = passed.filter(plan => !passed.some(other => strictlyFewerGrants(other.accounts, plan.accounts)));
  return {results, minimalGrants};
}
