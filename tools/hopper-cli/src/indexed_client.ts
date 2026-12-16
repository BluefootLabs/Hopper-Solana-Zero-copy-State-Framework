
type Index = typeof indexes[number];
import { planAccountTable } from "./transactions";

function indexByName(layout: Index["layout"]) {
  const index = indexes.find(entry => entry.layout === layout);
  if (!index) throw new Error("Unknown indexed layout");
  return index;
}

function locate(index: Index, id: bigint) {
  if (typeof id !== "bigint" || id < 0n || id > 0xffffffffffffffffn) {
    throw new RangeError("id must fit u64");
  }
  const slot = Number(id % BigInt(index.slots));
  const number = (id / BigInt(index.slots)) ^ routeBits(index,slot);
  return { number, slot };
}

function routeBits(index: Index, slot: number) {
  const bits: readonly number[] = index.bankBits;
  return BigInt(bits.length ? ((bits[slot >> 3] >> (slot & 7)) & 1) : slot & index.pageMask);
}

function idAt(index: Index, number: bigint, slot: number): bigint {
  const slots = BigInt(index.slots);
  if (typeof number !== "bigint" || number < 0n || number > 0xffffffffffffffffn / slots ||
      !Number.isInteger(slot) || slot < 0 || slot >= index.slots) throw new RangeError("Invalid page number or slot");
  return ((number ^ routeBits(index, slot)) * slots) + BigInt(slot);
}

/** Recover the original u64 ID from the page number and row slot. */
export function indexedRecordId(layout: Index["layout"], number: bigint, slot: number): bigint {
  return idAt(indexByName(layout), number, slot);
}

/** Verify the supplied account is the canonical page and recover each logical ID in wire order. */
export function decodeIndexedRun<Row>(
  layout: Index["layout"], program: PublicKey, namespace: PublicKey, page: PublicKey,
  number: bigint, rows: readonly Row[], slotOf: (row: Row) => number,
): bigint[] {
  const index = indexByName(layout);
  if (!rows.length) throw new RangeError("Expected at least one row");
  idAt(index, number, 0);
  if (!page.equals(pageAddress(index, program, namespace, number)[0])) {
    throw new Error("Account does not match the indexed page");
  }
  return Array.from(rows, row => idAt(index, number, slotOf(row)));
}

/** Split consecutive IDs at page and row-count boundaries, preserving order and repetitions. */
export function planIndexedRuns(layout: Index["layout"], program: PublicKey, namespace: PublicKey,
  ids: readonly bigint[], maxRows: number) {
  if (!Number.isSafeInteger(maxRows) || maxRows < 1) throw new RangeError("Invalid maximum rows per run");
  const index = indexByName(layout);
  const runs: { number: bigint; page: PublicKey; start: number; slots: number[] }[] = [];
  for (const [i,id] of ids.entries()) {
    const {number,slot} = locate(index,id);
    let run = runs[runs.length-1];
    if (!run || run.number !== number || run.slots.length === maxRows) {
      run = {number,page:pageAddress(index,program,namespace,number)[0],start:i,slots:[]};
      runs.push(run);
    }
    run.slots.push(slot);
  }
  return runs;
}

function pageAddress(index: Index, program: PublicKey, namespace: PublicKey, number: bigint) {
  const seed = new Uint8Array(8);
  new DataView(seed.buffer).setBigUint64(0, number, true);
  return PublicKey.findProgramAddressSync([
    new TextEncoder().encode("hopper-index-v1"), Uint8Array.from(index.addressId), namespace.toBytes(), seed
  ], program);
}

/** Resolve every row against one table of writable or read-only pages, in original row order. */
export function planIndexedRows(layout: Index["layout"], program: PublicKey, namespace: PublicKey,
  ids: readonly bigint[], maxPages: number) {
  const index = indexByName(layout);
  const locations = ids.map(id => locate(index, id));
  const { entries, selectors } = planAccountTable(locations.map(location => location.number), maxPages);
  const pages = entries.map(number => ({ number, page: pageAddress(index, program, namespace, number)[0] }));
  const rows = locations.map(({ slot }, i) => ({ pageIndex: selectors[i], slot }));
  return { pages, rows };
}

/** Recover the signed IDs and check that every supplied page is canonical and used in first-use order. */
export function decodeIndexedRows(layout: Index["layout"], program: PublicKey, namespace: PublicKey,
  pages: readonly { number: bigint; page: PublicKey }[], rows: readonly { pageIndex: number; slot: number }[],
  maxPages: number): bigint[] {
  const index = indexByName(layout);
  if (!Number.isInteger(maxPages) || maxPages < 1 || maxPages > 64 ||
      !rows.length || !pages.length || pages.length > maxPages) throw new RangeError("Invalid row or page count");
  const seen = new Set<bigint>();
  const ids = Array.from(rows, ({ pageIndex, slot }) => {
    if (!Number.isInteger(pageIndex) || pageIndex < 0 || pageIndex > seen.size || pageIndex >= pages.length) {
      throw new RangeError("Invalid first-use page selector");
    }
    const { number, page } = pages[pageIndex];
    const id = idAt(index, number, slot);
    if (pageIndex === seen.size) {
      if (seen.has(number) || !page.equals(pageAddress(index, program, namespace, number)[0])) {
        throw new Error("Duplicate or noncanonical indexed page");
      }
      seen.add(number);
    }
    return id;
  });
  if (seen.size !== pages.length) throw new RangeError("Unused indexed page");
  return ids;
}

/** Resolve the page and slot for a single logical ID. */
export function resolveIndexedRecord(layout: Index["layout"], program: PublicKey, namespace: PublicKey, id: bigint) {
  const index = indexByName(layout);
  const { number, slot } = locate(index, id);
  const [page, bump] = pageAddress(index, program, namespace, number);
  return { page, bump, number, slot, field: index.field };
}

/** Pages of simultaneously borrowed mutable records in first-use order. */
export function planMutableRecords(layout: Index["layout"], program: PublicKey, records: readonly (readonly [PublicKey, bigint])[]) {
  return planRecordAccess(program, records.map(([ns, id]) => [layout, ns, id, true]))
    .map(meta => ({...meta, isWritable: true as const}));
}

/** Merge the records' access modes into one account meta per physical page. */
export function planRecordAccess(program: PublicKey, records: readonly (readonly [Index["layout"], PublicKey, bigint, boolean, PublicKey?])[]) {
  if (records.length < 1 || records.length > 64) throw new RangeError("expected 1 to 64 named records");
  type Meta = {pubkey: PublicKey; isSigner: false; isWritable: boolean};
  const pages = new Map<string, {meta: Meta; slots: Map<number, boolean>}>();
  const addresses = new Set<string>();
  for (const [layout, namespace, id, writable, producer] of records) {
    if (producer && writable) throw new RangeError("Pinned producer records require shared access");
    const index = indexByName(layout);
    const {number, slot} = locate(index, id);
    const key = layout + "/" + (producer?.toBase58() ?? "self") + "/" + namespace.toBase58() + "/" + number;
    let page = pages.get(key);
    if (!page) {
      const meta: Meta = {pubkey: pageAddress(index, producer ?? program, namespace, number)[0], isSigner: false, isWritable: false};
      const address = meta.pubkey.toBase58();
      if (addresses.has(address)) throw new RangeError("Repeated physical page across record groups");
      addresses.add(address);
      page = {meta, slots: new Map()};
      pages.set(key, page);
    }
    const prior = page.slots.get(slot);
    if (prior !== undefined && (prior || writable)) throw new RangeError("mutable bindings require distinct logical records");
    page.slots.set(slot, writable);
    if (writable) page.meta.isWritable = true;
  }
  return Array.from(pages.values(), page => page.meta);
}

/** Writable remaining accounts covering every signed alternative, ordered by page number. */
export function planIndexedWrites(
  layout: Index["layout"], program: PublicKey, namespace: PublicKey, ids: readonly bigint[], maxPages: number
) {
  if (!Number.isSafeInteger(maxPages) || maxPages < 0) throw new RangeError("invalid page budget");
  if (ids.length === 0) throw new RangeError("provide at least one possible record ID");
  const index = indexByName(layout);
  const pages = new Set(ids.map(id => locate(index, id).number));
  if (pages.size > maxPages) throw new RangeError(`requires ${pages.size} pages; budget is ${maxPages}`);
  const ordered = Array.from(pages).sort((a, b) => a < b ? -1 : a > b ? 1 : 0);
  return ordered.map(number => ({
    pubkey: pageAddress(index, program, namespace, number)[0], isSigner: false, isWritable: true
  }));
}
