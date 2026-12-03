import {
  Connection, PACKET_DATA_SIZE, PublicKey, TransactionInstruction, TransactionMessage, VersionedTransaction,
} from "@solana/web3.js";
import type { AddressLookupTableAccount, Commitment, TransactionError } from "@solana/web3.js";

export interface TransactionPlanRequest {
  payer: PublicKey;
  additionalSigners?: readonly PublicKey[];
  alternatives: readonly { name: string; instructions: readonly TransactionInstruction[] }[];
  before?: readonly TransactionInstruction[];
  after: readonly TransactionInstruction[];
  /** Supply tables (including an empty array) to compile v0 instead of legacy. */
  lookupTables?: readonly AddressLookupTableAccount[];
  commitment?: Commitment;
  minContextSlot?: number;
}

interface AccountGrant {
  address: string;
  signer: boolean;
  writable: boolean;
}

interface SuccessfulPlan {
  status: "passed";
  name: string;
  accounts: AccountGrant[];
  slot: number;
  unitsConsumed?: number;
  /** Deserialize and sign these bytes to retain the conditions that were simulated. */
  unsignedTransaction: Uint8Array;
}

type PlanResult = SuccessfulPlan
  | { status: "ineligible" | "unavailable"; name: string; reason: string }
  | { status: "rejected"; name: string; slot: number; error: TransactionError | string; logs: string[] | null };

// Compare actual public keys and privileges. Switching the contested account
// for another one of the same size does not establish a subset.
function strictlyFewerGrants(a: SuccessfulPlan, b: SuccessfulPlan): boolean {
  const other = new Map(b.accounts.map(grant => [grant.address, grant]));
  let strict = a.accounts.length < b.accounts.length;
  for (const grant of a.accounts) {
    const match = other.get(grant.address);
    if (!match || (grant.signer && !match.signer) || (grant.writable && !match.writable)) return false;
    if (grant.signer !== match.signer || grant.writable !== match.writable) strict = true;
  }
  return strict;
}

/**
 * Preview caller-approved alternatives with the same on-chain checks surrounding
 * every alternative. Returned transactions include the checks in signed message
 * data. The caller supplies trusted assertion instructions for the outcomes they
 * care about. A passing simulation is a preview at its reported slot.
 */
export async function compareTransactionPlans(
  rpc: Pick<Connection, "getLatestBlockhashAndContext" | "getAddressLookupTable" | "simulateTransaction">,
  request: TransactionPlanRequest,
) {
  const after = request.after;
  if (!after?.length) throw new Error("Supply at least one on-chain outcome check");
  if (!request.alternatives.length) throw new Error("Supply at least one transaction alternative");
  const names = request.alternatives.map(plan => plan.name);
  if (names.some(name => !name.trim()) || new Set(names).size !== names.length)
    throw new Error("Transaction alternatives need distinct, nonempty names");
  // Compile synchronously so a wallet editing its draft during the RPC request
  // cannot remove a check or change one alternative's instruction data. Only
  // the fixed-size recent blockhash is filled in after the shared RPC call.
  const signers = new Set([request.payer, ...(request.additionalSigners ?? [])].map(k => k.toBase58()));
  const commitment = request.commitment ?? "confirmed";
  const tables = request.lookupTables && Array.from(request.lookupTables);
  const drafts = request.alternatives.map(plan => {
    const name = plan.name;
    try {
      const instructions = [...(request.before ?? []), ...plan.instructions, ...after];
      const builder = new TransactionMessage({payerKey: request.payer, recentBlockhash: PublicKey.default.toBase58(), instructions});
      const message = tables ? builder.compileToV0Message(tables) : builder.compileToLegacyMessage();
      const keys = message.version === 0
        ? message.getAccountKeys({addressLookupTableAccounts: tables ?? []}) : message.getAccountKeys();
      const accounts = Array.from({length: keys.length}, (_, i) => ({
        address: keys.get(i)!.toBase58(), signer: message.isAccountSigner(i), writable: message.isAccountWritable(i),
      }));
      const missing = accounts.find(key => key.signer && !signers.has(key.address));
      if (missing) throw new Error("Missing signer " + missing.address);
      const wire = new VersionedTransaction(message).serialize();
      if (wire.length > PACKET_DATA_SIZE) throw new Error("Transaction exceeds the packet size limit");
      return {name, wire, accounts};
    } catch (error) {
      return {name, reason: String(error)};
    }
  });
  const latest = await rpc.getLatestBlockhashAndContext({commitment, minContextSlot: request.minContextSlot});
  const {blockhash, lastValidBlockHeight} = latest.value;
  const tableReads = new Map<string, ReturnType<Connection["getAddressLookupTable"]>>();
  function readTable(key: PublicKey) {
    const address = key.toBase58();
    let pending = tableReads.get(address);
    if (!pending) {
      pending = rpc.getAddressLookupTable(key, {commitment, minContextSlot: latest.context.slot});
      tableReads.set(address, pending);
    }
    return pending;
  }
  const results: PlanResult[] = await Promise.all(drafts.map(async (draft): Promise<PlanResult> => {
    const {name} = draft;
    if (draft.reason !== undefined) return {status: "ineligible", name, reason: draft.reason};
    const tx = VersionedTransaction.deserialize(draft.wire);
    tx.message.recentBlockhash = blockhash;
    const unsignedTransaction = tx.serialize();
    try {
      let minContextSlot = latest.context.slot;
      if (tx.message.version === 0 && tx.message.addressTableLookups.length) {
        // A v0 signature covers indices. Check the addresses the bank will
        // resolve before attributing an outcome or a privilege to a key.
        const responses = await Promise.all(tx.message.addressTableLookups.map(l => readTable(l.accountKey)));
        const live: AddressLookupTableAccount[] = [];
        for (const response of responses) {
          if (!response.value) return {status: "ineligible", name, reason: "Lookup table is absent on chain"};
          live.push(response.value);
          minContextSlot = Math.max(minContextSlot, response.context.slot);
        }
        let matches: boolean;
        try {
          const keys = tx.message.getAccountKeys({addressLookupTableAccounts: live});
          matches = draft.accounts.every((grant, i) => keys.get(i)?.toBase58() === grant.address);
        } catch {
          matches = false;
        }
        if (!matches) return {status: "ineligible", name, reason: "Lookup table indices resolve to different addresses on chain"};
      }
      const {context, value} = await rpc.simulateTransaction(tx, {
        commitment, minContextSlot, replaceRecentBlockhash: false, sigVerify: false,
      });
      if (value.err !== null) return {status: "rejected", name, slot: context.slot, error: value.err, logs: value.logs};
      return {status: "passed", name, accounts: draft.accounts, unsignedTransaction, slot: context.slot, unitsConsumed: value.unitsConsumed};
    } catch (error) {
      return {status: "unavailable", name, reason: String(error)};
    }
  }));
  const passed = results.filter((result): result is SuccessfulPlan => result.status === "passed");
  const minimalGrants = passed.filter(plan => !passed.some(other => strictlyFewerGrants(other, plan)));
  return {blockhash, lastValidBlockHeight, results, minimalGrants};
}
