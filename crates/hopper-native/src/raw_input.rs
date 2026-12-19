//! Raw loader input parsing for Hopper Native.
//!
//! This is the single source of truth for Solana loader input decoding. It owns
//! duplicate-account resolution, canonical-account lookup, and original-index
//! tracking so higher layers operate on already-resolved account views.

use core::mem::MaybeUninit;

use crate::account_view::AccountView;
use crate::address::Address;
use crate::raw_account::RuntimeAccount;
use crate::MAX_PERMITTED_DATA_INCREASE;

const BPF_ALIGN_OF_U128: usize = 8;

/// Malformed-input trap.
///
/// The Solana loader guarantees duplicate markers refer only to **earlier**
/// account slots (Solana's account serialization documents the marker as
/// "the index of the first account it is a duplicate of". necessarily a
/// lower index). A forward-pointing marker therefore cannot be the result
/// of a well-formed invocation: it either indicates a loader bug or
/// adversarial input attempting to synthesize an aliasing `AccountView`.
/// The earlier parser silently fell back to account zero (or null for
/// slot 0), which produced either a null-pointer `AccountView` or an
/// aliasing view to an unrelated account. We now trap immediately via
/// `sol_panic_` (on Solana) so the transaction fails at parse time.
#[inline(never)]
#[cold]
pub(crate) fn malformed_duplicate_marker(marker: u8, slot: usize) -> ! {
    #[cfg(target_os = "solana")]
    // SAFETY: `MSG` is a static byte string; the pointer and the length
    // describe it.
    unsafe {
        // Keep the message short and on-chain-cheap. The loader log
        // attaches the program id automatically.
        const MSG: &[u8] = b"hopper: malformed duplicate marker";
        crate::syscalls::sol_panic_(MSG.as_ptr(), MSG.len() as u64, slot as u64, marker as u64);
    }
    #[cfg(not(target_os = "solana"))]
    {
        panic!(
            "hopper: malformed duplicate marker at slot {}: marker {} points forward",
            slot, marker
        );
    }
}

/// Metadata for one parsed account slot in the loader input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawAccountIndex {
    /// Index of this slot in the original loader account array.
    pub original_index: usize,
    /// Canonical account index this slot resolves to, if duplicated.
    pub duplicate_of: Option<usize>,
}

impl RawAccountIndex {
    /// Whether this slot is a duplicate reference to an earlier account.
    #[inline(always)]
    pub const fn is_duplicate(&self) -> bool {
        self.duplicate_of.is_some()
    }
}

/// Instruction tail discovered after scanning the loader input buffer.
#[derive(Clone)]
pub struct RawInstructionFrame {
    pub accounts_start: *mut u8,
    pub account_count: usize,
    pub instruction_data: &'static [u8],
    pub program_id: Address,
}

/// Advance a record-start offset past one canonical account record.
///
/// Folds the entire per-account stride, 88-byte `RuntimeAccount` header,
/// `data_len` bytes of account data, the `MAX_PERMITTED_DATA_INCREASE`
/// realloc reserve, the u128 alignment padding, and the 8-byte rent-epoch
/// tail, into one integer expression: adds plus one `and`-mask. This is
/// the Pinocchio-shape stride and compiles to straight-line ALU ops,
/// unlike `<*mut u8>::align_offset`, which the compiler cannot fold when
/// the pointer's base alignment is opaque (~6 extra instructions per
/// account).
///
/// Correctness of aligning the *relative* offset instead of the absolute
/// address: the SVM loader serializes the input region at
/// `MM_INPUT_START` (`0x4_0000_0000`; agave's `solana-sbpf`
/// `ebpf::MM_INPUT_START`), so the buffer base is 8-aligned
/// (`BPF_ALIGN_OF_U128`) and `offset % 8 == (base + offset) % 8`, the
/// two formulations land on the same byte for every `data_len`. Because
/// `RuntimeAccount::SIZE` (88), `MAX_PERMITTED_DATA_INCREASE` (10240),
/// the rent-epoch tail (8), and the duplicate stride (8) are all
/// multiples of 8, every record starts at an 8-aligned offset and only
/// `data_len` contributes misalignment. Folding the trailing rent-epoch
/// `+ 8` inside the round-up is exact since `8 ≡ 0 (mod 8)`:
/// `((x + 8) + 7) & !7 == (((x + 7) & !7) + 8)`.
///
/// The walks use [`next_record`], this stride applied to a pointer; the
/// offset form is the one the Kani stride lemma and the tests state, and
/// `next_record_matches_the_offset_stride` pins the two together.
#[cfg(any(test, kani))]
#[inline(always)]
const fn next_record_offset(offset: usize, data_len: usize) -> usize {
    (offset
        + RuntimeAccount::SIZE
        + data_len
        + MAX_PERMITTED_DATA_INCREASE
        + 8
        + (BPF_ALIGN_OF_U128 - 1))
        & !(BPF_ALIGN_OF_U128 - 1)
}

/// Bytes from the start of a canonical record to the start of the next one,
/// before rounding: the 88-byte `RuntimeAccount` header, the
/// `MAX_PERMITTED_DATA_INCREASE` realloc reserve, the 8-byte rent epoch,
/// and the 7 bytes of slack that turn the round-down in [`next_record`]
/// into a round-up. The record's `data_len` is added on top.
const CANONICAL_STRIDE: usize =
    RuntimeAccount::SIZE + MAX_PERMITTED_DATA_INCREASE + 8 + (BPF_ALIGN_OF_U128 - 1);

/// The record that follows the canonical record at `cursor`.
///
/// [`next_record_offset`] applied to a pointer. The loader's input region
/// starts 8-aligned (`MM_INPUT_START`), so rounding the address and
/// rounding the offset from the region start land on the same byte; the
/// pointer form saves the base-plus-offset add every record access would
/// otherwise pay. Two adds and a mask per record, the same shape as
/// Pinocchio's walk.
///
/// # Safety
///
/// `cursor` is the start of a canonical record in a loader input buffer
/// whose base is 8-aligned, and `data_len` is that record's data length.
#[inline(always)]
unsafe fn next_record(cursor: *mut u8, data_len: usize) -> *mut u8 {
    // SAFETY: the loader serializes the whole record and then at least the
    // 8-byte instruction-data length and the 32-byte program id, so the
    // unrounded pointer, at most 7 bytes past the next record, stays inside
    // the input buffer.
    let unrounded = unsafe { cursor.add(CANONICAL_STRIDE + data_len) };
    unrounded.map_addr(|address| address & !(BPF_ALIGN_OF_U128 - 1))
}

/// Materialize the canonical record at `cursor` into `slot` and return the
/// start of the next record.
///
/// # Safety
///
/// `cursor` is a canonical (`0xFF`-marked) record boundary of an 8-aligned
/// loader input buffer, the view has not escaped yet, and `slot` is
/// writable.
#[inline(always)]
unsafe fn take_canonical<'info>(cursor: *mut u8, slot: *mut AccountView<'info>) -> *mut u8 {
    let raw = cursor as *mut RuntimeAccount;
    // SAFETY: `raw` is a canonical loader record (the caller's contract).
    let view = unsafe { AccountView::new_unchecked(raw) };
    let data_len = view.data_len();
    // SAFETY: the caller hands over a writable slot.
    unsafe { slot.write(view) };
    // SAFETY: `cursor` is the canonical record `data_len` describes.
    unsafe { next_record(cursor, data_len) }
}

/// Resolve the duplicate marker at `cursor` (slot `slot`) to the earlier
/// view it names and return the start of the next record. Traps on a
/// marker that does not name an earlier slot.
///
/// Out of line and cold: the loader writes a duplicate only when an
/// instruction names one account twice, so the canonical path stays
/// straight and each unrolled slot pays one call site, not a copy of this
/// body.
///
/// # Safety
///
/// `slots` holds initialized views in `0..slot`, `slots.add(slot)` is
/// writable, and `cursor` is the duplicate record of slot `slot`.
#[cold]
#[inline(never)]
unsafe fn take_duplicate<'info>(
    cursor: *mut u8,
    marker: u8,
    slot: usize,
    slots: *mut AccountView<'info>,
) -> *mut u8 {
    let duplicate_of = marker as usize;
    // The marker must name a strictly earlier slot. Anything else (a
    // forward reference, or any duplicate marker on slot 0, which has no
    // earlier slot) is malformed loader input; trap rather than synthesize
    // a null or aliasing view.
    if duplicate_of >= slot {
        malformed_duplicate_marker(marker, slot);
    }
    // SAFETY: `duplicate_of < slot`, so that slot was initialized earlier
    // in this walk.
    let raw = unsafe { (*slots.add(duplicate_of)).raw_ptr() };
    // SAFETY: the caller hands over slot `slot` as writable, and `raw` came
    // from a validated earlier slot of this frame.
    unsafe { slots.add(slot).write(AccountView::new_unchecked(raw)) };
    // A duplicate record is the marker byte and 7 bytes of padding.
    // SAFETY: the loader serializes those 8 bytes, and more records or the
    // instruction tail follow them.
    unsafe { cursor.add(8) }
}

/// Materialize the record at `cursor` as slot `slot` and return the start
/// of the next record.
///
/// # Safety
///
/// `cursor` is slot `slot`'s record boundary in an 8-aligned loader input
/// buffer, `slot < MAX`, and slots `0..slot` are initialized.
#[inline(always)]
unsafe fn take_record<'info>(
    cursor: *mut u8,
    slot: usize,
    slots: *mut AccountView<'info>,
) -> *mut u8 {
    // SAFETY: `cursor` is a record boundary, so its first byte is in bounds.
    let marker = unsafe { *cursor };
    #[cfg(kani)]
    let marker = kani_proofs::three_account_frames::materialized_marker(slot, marker);
    if marker == NON_DUP_MARKER {
        // SAFETY: a 0xFF marker opens a canonical record, and slot `slot`
        // is inside the scratch array.
        unsafe { take_canonical(cursor, slots.add(slot)) }
    } else {
        // SAFETY: the caller's contract, forwarded.
        unsafe { take_duplicate(cursor, marker, slot, slots) }
    }
}

/// Read two views without exposing a scratch array to the duplicate resolver.
///
/// # Safety
///
/// The loader input must contain exactly two accounts, with the same
/// lifetime and serialization as in `deserialize_leading_accounts`. When
/// `TABLE` is true, `data` must be the complete instruction in that frame
/// and the SIMD-0449 pointer table must be present.
#[doc(hidden)]
#[inline(always)]
pub unsafe fn account_pair<'info, const TABLE: bool>(
    input: *mut u8,
    data: &'info [u8],
) -> [AccountView<'info>; 2] {
    // SAFETY: the first record starts after the count. It has no earlier
    // slot to duplicate. Host fixtures still check its marker.
    let start = unsafe { input.add(8) };
    if !FIRST_RECORD_IS_CANONICAL {
        // SAFETY: slot zero has a readable marker even in a malformed fixture.
        let marker = unsafe { *start };
        if marker != NON_DUP_MARKER {
            malformed_duplicate_marker(marker, 0);
        }
    }
    // SAFETY: slot zero is a canonical record in the supplied frame.
    let first = unsafe { AccountView::new_unchecked(start.cast()) };
    let second = if TABLE {
        // SAFETY: the caller guarantees two canonical table pointers,
        // including a repeated pointer when slot one duplicates slot zero.
        (unsafe { deserialize_accounts_0449(input, data) })[1].clone()
    } else {
        // SAFETY: a second record follows the first and has a marker byte.
        let next = unsafe { next_record(start, first.data_len()) };
        // SAFETY: the count guarantees slot one is present.
        match unsafe { *next } {
            // SAFETY: the marker identifies a complete, distinct record.
            NON_DUP_MARKER => unsafe { AccountView::new_unchecked(next.cast()) },
            0 => first.clone(),
            marker => malformed_duplicate_marker(marker, 1),
        }
    };
    [first, second]
}

/// The one materializing walk behind every scanning entrypoint.
///
/// Writes views for the leading records until `stop` of them are done or
/// the compile-time bound runs out (`MAX`, and never past slot 253: the
/// 254 materialization clamp the loader encoding sets, see
/// [`deserialize_accounts`]). Returns how many views it wrote and the
/// cursor after the last record it walked.
///
/// The first four slots are unrolled by hand behind compile-time guards,
/// so a declared bound of up to four (`program_entrypoint!(process, 3)`)
/// compiles to straight-line code: one compare per account against `stop`,
/// constant scratch offsets, no slot counter and no back-edge. A duplicate
/// marker, rare because the loader writes one only when an instruction
/// names an account twice, leaves the unrolled prefix and continues in the
/// one loop below, which also serves the slots past four that only a wider
/// bound reaches. So the duplicate path is in the binary once, not once per
/// unrolled slot.
///
/// # Safety
///
/// `cursor` is the first account record of an 8-aligned loader input
/// buffer, and `stop` is at most the number of accounts the loader
/// serialized.
#[inline(always)]
unsafe fn materialize<'info, const MAX: usize>(
    mut cursor: *mut u8,
    stop: usize,
    accounts: &mut [MaybeUninit<AccountView<'info>>; MAX],
) -> (usize, *mut u8) {
    let limit = if MAX < MATERIALIZE_CLAMP {
        MAX
    } else {
        MATERIALIZE_CLAMP
    };
    #[cfg(kani)]
    let stop = kani_proofs::three_account_frames::materialized_count(cursor, stop);
    let slots = accounts.as_mut_ptr() as *mut AccountView<'info>;
    let mut slot = 'canonical: {
        macro_rules! unrolled_slot {
            ($slot:literal, $marker_is_known:expr) => {
                // `limit` is a constant, so for a small bound the first test
                // folds into an unconditional return after the last slot.
                if $slot == limit || $slot == stop {
                    return ($slot, cursor);
                }
                // SAFETY: `$slot < stop <= num_accounts` puts `cursor` on
                // this slot's record boundary.
                #[cfg(not(kani))]
                if !$marker_is_known && unsafe { *cursor } != NON_DUP_MARKER {
                    break 'canonical $slot;
                }
                #[cfg(kani)]
                if !$marker_is_known && {
                    // SAFETY: the same read as above. `cursor` is on this
                    // slot's record boundary.
                    let byte = unsafe { *cursor };
                    #[cfg(kani)]
                    let byte = kani_proofs::three_account_frames::materialized_marker($slot, byte);
                    byte != NON_DUP_MARKER
                } {
                    break 'canonical $slot;
                }
                // SAFETY: a 0xFF marker opens a canonical record, and
                // `$slot < limit <= MAX` indexes the scratch array.
                cursor = unsafe { take_canonical(cursor, slots.add($slot)) };
                #[cfg(kani)]
                {
                    cursor =
                        kani_proofs::three_account_frames::materialized_cursor($slot + 1, cursor);
                }
            };
        }
        unrolled_slot!(0, FIRST_RECORD_IS_CANONICAL);
        unrolled_slot!(1, false);
        unrolled_slot!(2, false);
        unrolled_slot!(3, false);
        4usize
    };
    while slot < limit {
        if slot == stop {
            break;
        }
        // SAFETY: as in the unrolled slots: `slot < stop` puts `cursor` on
        // a record boundary, `slot < limit <= MAX`, earlier slots are set.
        cursor = unsafe { take_record(cursor, slot, slots) };
        #[cfg(kani)]
        {
            cursor = kani_proofs::three_account_frames::materialized_cursor(slot + 1, cursor);
        }
        slot += 1;
    }
    (slot, cursor)
}

/// Views past this many slots are never materialized. Duplicate markers are
/// one byte with 0xFF reserved for canonical records, so markers
/// 0x00..=0xFE address slots 0..=254; materialization stops one below that
/// encoding limit, as it always has, and slot 254 is walked skip-only.
const MATERIALIZE_CLAMP: usize = 254;

/// A canonical record's marker byte (the borrow state it starts in).
const NON_DUP_MARKER: u8 = u8::MAX;

/// Whether the walk may take the first record as canonical without reading
/// its marker.
///
/// The loader writes a duplicate marker only for an account that an earlier
/// record of the same instruction already carries, so the first record never
/// has one. On chain the input always comes from the loader and the marker
/// test is two instructions that cannot fail. A host build can be handed any
/// bytes by a test or a fuzzer, so it keeps the test and traps on a first
/// record that claims to be a duplicate.
pub(crate) const FIRST_RECORD_IS_CANONICAL: bool = cfg!(target_os = "solana");

/// Deserialize the loader input into `AccountView`s.
///
/// Duplicate-account resolution happens here. A duplicate slot reuses the
/// canonical `RuntimeAccount` pointer of the earlier slot it references, and
/// its `original_index` remains the loader slot where it appeared.
///
/// One pass over the account region: [`materialize`] writes a view for each
/// of the first `MAX` records (never past slot 253) with a pointer cursor,
/// and a skip-only walk carries the cursor over any records past the bound
/// to the instruction data and program id. For a declared bound of three
/// the walk is straight-line code, about seven instructions per account.
/// It writes nothing into a record: an account's original data length is
/// recorded later, by the first thing that can change it.
///
/// # Safety
///
/// `input` must point to a valid Solana BPF input buffer.
#[inline(always)]
pub unsafe fn deserialize_accounts<'info, const MAX: usize>(
    input: *mut u8,
    accounts: &mut [MaybeUninit<AccountView<'info>>; MAX],
) -> (&'info Address, usize, &'info [u8]) {
    // SAFETY: `input` points to the head of the Solana BPF input buffer,
    // whose first 8 bytes are the account count. `read_unaligned` reads the
    // u64 without assuming 8-byte pointer alignment.
    let num_accounts = unsafe { core::ptr::read_unaligned(input as *const u64) as usize };
    // SAFETY: the account records start right after the 8-byte count, and
    // `num_accounts` is the loader's own count.
    let (count, mut cursor) = unsafe { materialize::<MAX>(input.add(8), num_accounts, accounts) };

    // Skip-only tail: records past the bound are not materialized, but the
    // cursor must still cross them to reach the instruction data and
    // program id. Only the record's size matters here: a duplicate is 8
    // bytes whatever slot its marker names, and no view is made from it, so
    // nothing can alias. The walk has no side effect, which lets the
    // compiler drop it (and the last materialized record's stride) from a
    // program that never reads its instruction data.
    let mut slot = count;
    while slot < num_accounts {
        // SAFETY: `slot < num_accounts`, so `cursor` sits on a
        // loader-produced record boundary within the input buffer.
        let marker = unsafe { *cursor };
        cursor = if marker == NON_DUP_MARKER {
            // SAFETY: canonical record at a record boundary; its `data_len`
            // header field is in bounds.
            let data_len = unsafe { (*(cursor as *const RuntimeAccount)).data_len } as usize;
            // SAFETY: `cursor` is the canonical record `data_len` describes.
            unsafe { next_record(cursor, data_len) }
        } else {
            // SAFETY: a duplicate record is 8 bytes, and more records or
            // the instruction tail follow it.
            unsafe { cursor.add(8) }
        };
        slot += 1;
    }

    // Instruction tail: u64 LE length prefix, data bytes, 32-byte program id.
    // SAFETY: the walk crossed all `num_accounts` records, so `cursor` is at
    // the 8-byte instruction-data length.
    let ix_data_len = unsafe { core::ptr::read_unaligned(cursor as *const u64) as usize };
    // SAFETY: the loader serializes `ix_data_len` bytes right after the
    // length prefix, then the program id.
    let data = unsafe { cursor.add(8) };
    // SAFETY: those bytes live for the whole invocation, matching the
    // returned lifetime.
    let instruction_data = unsafe { core::slice::from_raw_parts(data as *const u8, ix_data_len) };
    // SAFETY: the 32-byte program id trails the instruction data; `Address`
    // is a transparent `[u8; 32]` with alignment 1, so a reference into the
    // buffer is valid at any offset. Handing out the reference instead of a
    // copy saves a 32-byte stack spill.
    let program_id: &'info Address = unsafe { &*(data.add(ix_data_len) as *const Address) };

    (program_id, count, instruction_data)
}

/// The number of accounts the loader serialized: the first word of the
/// input buffer. The count-exact entrypoint compares it with the matched
/// arm's bound before walking anything, so accounts past the bound are
/// refused instead of silently dropped.
///
/// # Safety
///
/// `input` must point at a loader-serialized input buffer (at least eight
/// readable bytes).
#[inline(always)]
pub unsafe fn loader_account_count(input: *const u8) -> usize {
    // SAFETY: the caller passes the loader input, whose first 8 bytes are
    // the little-endian account count.
    unsafe { core::ptr::read_unaligned(input as *const u64) as usize }
}

/// Materialize at most `MAX` leading account views without walking to the
/// instruction tail.
///
/// For entrypoints that already hold the instruction data and program id
/// (the SIMD-0321 `r2` pointer) and know how many accounts the matched
/// instruction declares: `#[program(profile = "tiny")]` reads the
/// discriminator first and materializes exactly that context's account
/// count. Records past `MAX` are neither materialized nor walked, so the
/// cost is the declared accounts only, and there is no pointer table to
/// size for the transaction maximum. Duplicate markers inside the prefix
/// are resolved exactly as [`deserialize_accounts`] resolves them; a
/// duplicate can only reference an earlier slot, so no reference escapes
/// the materialized prefix. `limit` is the matched instruction's bound (at
/// most `MAX`, the widest bound in the program, so one walk serves every
/// arm); the return value is the number of views written,
/// `min(num_accounts, limit)`, and the caller's context binder enforces its
/// own minimum.
///
/// # Safety
///
/// `input` must point to a valid Solana BPF input buffer.
#[inline(always)]
pub unsafe fn deserialize_leading_accounts<'info, const MAX: usize>(
    input: *mut u8,
    accounts: &mut [MaybeUninit<AccountView<'info>>; MAX],
    limit: usize,
) -> usize {
    // SAFETY: `input` points to the head of the loader input buffer, whose
    // first 8 bytes are the account count.
    let num_accounts = unsafe { core::ptr::read_unaligned(input as *const u64) as usize };
    let stop = if num_accounts > limit {
        limit
    } else {
        num_accounts
    };
    // SAFETY: the records start after the 8-byte count, and `stop` is at
    // most the loader's count.
    let (count, _) = unsafe { materialize::<MAX>(input.add(8), stop, accounts) };
    count
}

/// Fast two-argument deserialize: instruction data and program id are provided
/// directly by the caller (from the SVM's second entrypoint register), so the
/// walk stops at the last materialized account instead of crossing the rest.
///
/// Materializes the same views, with the same 254 clamp, as
/// [`deserialize_accounts`]: this is the `r2` arm of one entrypoint whose
/// null-check fallback is the scanning walk, so the two must report the
/// same `count` for the same input, or the same binary's `accounts.len()`
/// would depend on which arm ran.
///
/// # Safety
///
/// * `input` must point to a valid Solana BPF input buffer.
/// * `ix_data` must point to the instruction data with its length stored as
///   `u64` at offset `-8`.
/// * `program_id` must be the correct program id for this invocation.
#[inline(always)]
pub unsafe fn deserialize_accounts_fast<'info, const MAX: usize>(
    input: *mut u8,
    accounts: &mut [MaybeUninit<AccountView<'info>>; MAX],
    instruction_data: &'info [u8],
    program_id: &'info Address,
) -> (&'info Address, usize, &'info [u8]) {
    // SAFETY: `input` points to the head of the Solana BPF input buffer, whose
    // first 8 bytes are the account count. `read_unaligned` reads the u64
    // without assuming 8-byte pointer alignment.
    let num_accounts = unsafe { core::ptr::read_unaligned(input as *const u64) as usize };
    // SAFETY: the records start after the 8-byte count, and `num_accounts`
    // is the loader's own count.
    let (count, _) = unsafe { materialize::<MAX>(input.add(8), num_accounts, accounts) };
    (program_id, count, instruction_data)
}

// ── SIMD-0449: the pre-computed account-pointer table ────────────────
//
// SIMD-0449 has the runtime append a `[u64; num_accounts]` array of
// account-record pointers to the input, after the instruction tail,
// "regardless of whether it is read or not" and fully backwards
// compatible, programs that keep scanning simply keep paying O(n).
// Each entry is the address of a CANONICAL `RuntimeAccount` record,
// pre-deduplicated by the runtime (a duplicate slot carries the same
// pointer value as the slot it duplicates), so consuming it needs no
// stride walk and no duplicate-marker resolution.
//
// Hopper is uniquely positioned to consume it: `AccountView` is one
// raw `*mut RuntimeAccount` (const-asserted below), so the SIMD's
// `[u64]` array IS a valid `[AccountView]`, resolution becomes a
// single `from_raw_parts`, where an SDK `AccountInfo`
// (`Rc<RefCell<…>>`) must still loop to construct each element.
//
// Table location (per the SIMD, relative to the SIMD-0321 r2
// instruction-data pointer): the instruction tail is
// `[ix_data][program_id: 32]`, and the table starts at the next
// 8-aligned byte after it. The account COUNT stays where it always
// was, the input buffer's first u64.
//
// The runtime feature gate is `ptr9umikaeAS7ZBBp2fsfRhie16F1V2jCKA2y6gXNAK`
// (agave `direct_account_pointers_in_program_input`; NOTE the 2026-04-15
// rekey in agave PR #11934, the original `ptrXWLk…` gate is dead, and the
// same PR pinned each table entry to the account RECORD start, i.e. the
// dup-marker/borrow byte where `RuntimeAccount` begins, which is exactly
// what the overlay below casts). Active on mainnet-beta (slot
// 476,064,000), devnet and testnet on 2026-12-01; `hopper feature-gate`
// reports the state of a cluster. A local validator or test runtime without
// the feature serializes no table.
// These functions are compiled unconditionally (they are inert unless
// called); the `simd-0449` cargo feature only flips
// [`SIMD_0449_TABLE_ENABLED`], which `hopper_fast_entrypoint!` consults to
// select the table path, a `const`, so the untaken branch folds away
// entirely.

/// Whether this build takes its accounts from the SIMD-0449
/// account-pointer table: `simd-0449`, which is a default feature, without
/// `account-walk`. The table is read without a check that it is there.
/// Nothing in the input says whether it is, and reading where it would be
/// faults when it is not. So such a build runs where the SIMD is active,
/// which is all three public clusters on 2026-12-01, Mollusk 0.15 and
/// current test validators, and a runtime that passes `r2` without the
/// table needs `account-walk`.
pub const SIMD_0449_TABLE_ENABLED: bool =
    cfg!(all(feature = "simd-0449", not(feature = "account-walk")));

/// Failure reported by the host/replay SIMD-0449 conformance decoder.
///
/// The on-chain fast path deliberately trusts the loader: the SVM constructs
/// the pointer table and a program cannot alter it before entry. Replay tools,
/// alternate SVMs, fuzzers, and fixture consumers do not get that trust for
/// free, so [`deserialize_accounts_0449_checked`] validates the complete
/// account walk and requires every table entry to equal the canonical record
/// pointer the legacy ABI walk derives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectMappingError {
    /// The input pointer was null.
    NullInput,
    /// Integer arithmetic over the supplied frame bounds overflowed.
    ArithmeticOverflow,
    /// The supplied byte length ends in the middle of an ABI component.
    TruncatedInput,
    /// The frame contains more accounts than the caller-provided output.
    TooManyAccounts { count: usize, capacity: usize },
    /// A duplicate marker did not refer to a strictly earlier slot.
    MalformedDuplicate { slot: usize, duplicate_of: usize },
    /// The caller's instruction-data slice is not the exact slice in `input`.
    InstructionDataMismatch,
    /// The computed pointer table is not aligned to an eight-byte boundary.
    PointerTableMisaligned,
    /// A table entry points outside the supplied input frame.
    PointerOutOfBounds { slot: usize },
    /// A table entry is not aligned like a canonical account record.
    PointerMisaligned { slot: usize },
    /// A table entry is in-bounds but does not name this slot's canonical
    /// account record (including duplicate-slot canonicalization).
    NonCanonicalPointer { slot: usize },
}

#[inline(always)]
fn checked_end(offset: usize, size: usize, input_len: usize) -> Result<usize, DirectMappingError> {
    let end = offset
        .checked_add(size)
        .ok_or(DirectMappingError::ArithmeticOverflow)?;
    if end > input_len {
        return Err(DirectMappingError::TruncatedInput);
    }
    Ok(end)
}

/// Validate and consume a SIMD-0449 account-pointer table.
///
/// This is the conformance/replay companion to
/// [`deserialize_accounts_0449_into`]. It independently walks the legacy
/// account section, validates every record boundary and duplicate marker,
/// pins the caller-provided instruction-data slice to the frame, then checks
/// every direct pointer against the canonical address derived by that walk.
/// Only after all entries pass are `AccountView`s materialized into `accounts`.
///
/// The function is allocation-free and therefore usable by alternate SVM
/// harnesses as well as ordinary host tests. It is intentionally not selected
/// by the on-chain entrypoint: its full O(n) legacy-layout validation would
/// discard SIMD-0449's O(1) pointer-resolution benefit. The production table
/// path reads the table in place and touches no account record.
///
/// # Safety
///
/// `input..input + input_len` must be readable for the duration of the call.
/// `instruction_data` must either point into that same allocation or the
/// function returns [`DirectMappingError::InstructionDataMismatch`].
pub unsafe fn deserialize_accounts_0449_checked<'info, const MAX: usize>(
    input: *mut u8,
    input_len: usize,
    accounts: &mut [MaybeUninit<AccountView<'info>>; MAX],
    instruction_data: &'info [u8],
) -> Result<(Address, usize, &'info [u8]), DirectMappingError> {
    if input.is_null() {
        return Err(DirectMappingError::NullInput);
    }
    checked_end(0, 8, input_len)?;

    let base = input as usize;
    // SAFETY: the first eight bytes were checked above and the caller grants
    // readability for the supplied frame.
    let num_accounts = unsafe { core::ptr::read_unaligned(input as *const u64) as usize };
    if num_accounts > MAX {
        return Err(DirectMappingError::TooManyAccounts {
            count: num_accounts,
            capacity: MAX,
        });
    }

    // One canonical byte offset per loader slot. A duplicate copies the
    // offset of the earlier slot it names.
    let mut canonical_offsets = [0usize; MAX];
    let mut offset = 8usize;
    let mut slot = 0usize;
    while slot < num_accounts {
        checked_end(offset, 1, input_len)?;
        // SAFETY: the marker byte is within the validated frame.
        let marker = unsafe { *input.add(offset) };
        if marker == u8::MAX {
            checked_end(offset, RuntimeAccount::SIZE, input_len)?;
            canonical_offsets[slot] = offset;
            // `data_len` is the final u64 in the 88-byte runtime header.
            // SAFETY: the full header was bounds-checked above.
            let data_len =
                unsafe { core::ptr::read_unaligned(input.add(offset + 80) as *const u64) as usize };
            let body_end = offset
                .checked_add(RuntimeAccount::SIZE)
                .and_then(|v| v.checked_add(data_len))
                .and_then(|v| v.checked_add(MAX_PERMITTED_DATA_INCREASE))
                .ok_or(DirectMappingError::ArithmeticOverflow)?;
            // Canonical records carry padding to eight bytes and an eight-byte
            // rent epoch. Express the alignment without pointer arithmetic so
            // an adversarial length cannot create UB before it is rejected.
            let aligned = body_end
                .checked_add(BPF_ALIGN_OF_U128 - 1)
                .ok_or(DirectMappingError::ArithmeticOverflow)?
                & !(BPF_ALIGN_OF_U128 - 1);
            offset = checked_end(aligned, 8, input_len)?;
        } else {
            let duplicate_of = marker as usize;
            if duplicate_of >= slot {
                return Err(DirectMappingError::MalformedDuplicate { slot, duplicate_of });
            }
            canonical_offsets[slot] = canonical_offsets[duplicate_of];
            offset = checked_end(offset, 8, input_len)?;
        }
        slot += 1;
    }

    // Pin the instruction tail exactly. Supplying an equal byte string from a
    // different allocation is insufficient: the table location is derived
    // from the in-frame r2 slice under SIMD-0321/0449.
    let ix_len_end = checked_end(offset, 8, input_len)?;
    // SAFETY: the length prefix is inside the frame.
    let ix_len = unsafe { core::ptr::read_unaligned(input.add(offset) as *const u64) as usize };
    let ix_offset = ix_len_end;
    let ix_end = checked_end(ix_offset, ix_len, input_len)?;
    if instruction_data.as_ptr() as usize != base + ix_offset || instruction_data.len() != ix_len {
        return Err(DirectMappingError::InstructionDataMismatch);
    }

    let program_end = checked_end(ix_end, 32, input_len)?;
    // SAFETY: the complete 32-byte program id was bounds-checked.
    let program_id = Address::new_from_array(unsafe {
        core::ptr::read_unaligned(input.add(ix_end) as *const [u8; 32])
    });
    let table_offset = program_end
        .checked_add(BPF_ALIGN_OF_U128 - 1)
        .ok_or(DirectMappingError::ArithmeticOverflow)?
        & !(BPF_ALIGN_OF_U128 - 1);
    if !(base + table_offset).is_multiple_of(BPF_ALIGN_OF_U128) {
        return Err(DirectMappingError::PointerTableMisaligned);
    }
    let table_bytes = num_accounts
        .checked_mul(core::mem::size_of::<u64>())
        .ok_or(DirectMappingError::ArithmeticOverflow)?;
    checked_end(table_offset, table_bytes, input_len)?;

    let frame_end = base
        .checked_add(input_len)
        .ok_or(DirectMappingError::ArithmeticOverflow)?;
    slot = 0;
    while slot < num_accounts {
        // SAFETY: the whole table was checked above; read_unaligned keeps the
        // conformance path correct even when the containing allocation has a
        // weaker alignment than the real SVM mapping.
        let pointer = unsafe {
            core::ptr::read_unaligned(input.add(table_offset + slot * 8) as *const u64) as usize
        };
        let pointer_end = pointer
            .checked_add(RuntimeAccount::SIZE)
            .ok_or(DirectMappingError::ArithmeticOverflow)?;
        if pointer < base || pointer_end > frame_end {
            return Err(DirectMappingError::PointerOutOfBounds { slot });
        }
        if pointer % BPF_ALIGN_OF_U128 != 0 {
            return Err(DirectMappingError::PointerMisaligned { slot });
        }
        let expected = base
            .checked_add(canonical_offsets[slot])
            .ok_or(DirectMappingError::ArithmeticOverflow)?;
        if pointer != expected {
            return Err(DirectMappingError::NonCanonicalPointer { slot });
        }
        slot += 1;
    }

    // Materialize only after the full table validates, so a failure never
    // leaves a partially trusted output slice.
    slot = 0;
    while slot < num_accounts {
        let pointer = base + canonical_offsets[slot];
        // SAFETY: this pointer was derived from a bounds-checked canonical
        // header and its corresponding table entry matched exactly.
        let view = unsafe { AccountView::new_unchecked(pointer as *mut RuntimeAccount) };
        accounts[slot] = MaybeUninit::new(view);
        slot += 1;
    }

    Ok((program_id, num_accounts, instruction_data))
}

// Layout precondition for the table cast, checked at compile time: an
// `AccountView` must be exactly one 8-byte pointer for `[u64; n]` to
// reinterpret as `[AccountView; n]`.
const _: () = assert!(
    core::mem::size_of::<AccountView<'static>>() == 8
        && core::mem::align_of::<AccountView<'static>>() == 8,
    "AccountView must stay a single 8-byte pointer for the SIMD-0449 table cast"
);

/// SIMD-0449 direct account resolution: overlay the runtime's appended
/// account-pointer table as a borrowed `[AccountView]`, one address
/// computation and one `from_raw_parts`.
///
/// No account record is read or written, so the cost does not depend on
/// how many accounts the instruction carries. An account's original length
/// is recorded later, by the first thing that can change it.
///
/// # Safety
///
/// * `input` must point to a valid Solana BPF input buffer.
/// * `instruction_data` must be the loader-serialized instruction data
///   for this invocation (as delivered via the SIMD-0321 `r2`
///   register), with the 32-byte program id trailing it.
/// * The SIMD-0449 table MUST actually be present; i.e. the SIMD is
///   active on the executing cluster. Calling this where the runtime
///   did not serialize the table reads unrelated bytes past the
///   program id.
#[inline(always)]
pub unsafe fn deserialize_accounts_0449<'info>(
    input: *mut u8,
    instruction_data: &'info [u8],
) -> &'info [AccountView<'info>] {
    // SAFETY: the input buffer's first 8 bytes are the account count,
    // unchanged by SIMD-0449.
    let num_accounts = unsafe { core::ptr::read_unaligned(input as *const u64) as usize };
    // Table start: first 8-aligned byte after `[ix_data][program_id]`.
    // SAFETY: the instruction and the table belong to this loader frame.
    let table = unsafe { account_table_in_frame::<false>(input, instruction_data) };
    // SAFETY: with the SIMD active, the runtime serialized exactly
    // `num_accounts` pre-deduplicated canonical record pointers at
    // `table`; the layout const-assert above proves `AccountView` is
    // pointer-shaped, and the buffer outlives `'info`.
    unsafe { core::slice::from_raw_parts(table, num_accounts) }
}

/// Resolve the table using the loader pointer that covers the table.
/// The instruction slice supplies its address and length, but its borrow
/// does not extend past the instruction, even for an empty instruction.
///
/// # Safety
///
/// `frame` must carry access to the whole SIMD-0449 table following
/// `instruction_data` and the program ID for this invocation. When
/// `ALIGNED` is true the instruction must start on an eight-byte boundary.
#[inline(always)]
pub unsafe fn account_table_in_frame<'info, const ALIGNED: bool>(
    frame: *const u8,
    instruction_data: &'info [u8],
) -> *const AccountView<'info> {
    // SAFETY: the caller supplies an in-frame instruction and guarantees
    // its alignment when selecting the constant-offset calculation.
    let location = unsafe {
        if ALIGNED {
            aligned_account_table(instruction_data)
        } else {
            account_table(instruction_data)
        }
    };
    frame.with_addr(location.addr()).cast()
}

/// Where the SIMD-0449 account-pointer table starts: the first 8-aligned
/// byte after the instruction data and the program id that trails it.
/// Use this pointer only for its address. For reads, use
/// [`account_table_in_frame`] with the original loader pointer.
///
/// # Safety
///
/// `instruction_data` must be the loader-serialized instruction data of
/// this invocation, and the runtime must have serialized the table.
#[inline(always)]
pub unsafe fn account_table<'info>(instruction_data: &'info [u8]) -> *const AccountView<'info> {
    let end = instruction_data
        .as_ptr()
        .wrapping_add(instruction_data.len() + 32);
    end.map_addr(|addr| (addr + BPF_ALIGN_OF_U128 - 1) & !(BPF_ALIGN_OF_U128 - 1))
        .cast()
}

/// Locate the SIMD-0449 table relative to the aligned instruction start.
/// A known instruction width makes this a constant offset. For reads,
/// use [`account_table_in_frame`] with the original loader pointer.
///
/// # Safety
///
/// The slice must be the complete instruction in a loader frame with the
/// account-pointer table enabled. The aligned loader starts every canonical
/// and duplicate record on an eight-byte boundary, writes the eight-byte
/// instruction length, then the instruction, program ID and table padding.
#[doc(hidden)]
#[inline(always)]
pub unsafe fn aligned_account_table<'info>(
    instruction_data: &'info [u8],
) -> *const AccountView<'info> {
    let offset = (instruction_data.len() + 32 + BPF_ALIGN_OF_U128 - 1) & !(BPF_ALIGN_OF_U128 - 1);
    instruction_data.as_ptr().wrapping_add(offset).cast()
}

/// How many entries of the table an entrypoint with room for `MAX` accounts
/// exposes: the loader's count, under the same 254 clamp as the scanning
/// walk, so one program reports one count for one input whichever way it
/// reads its accounts.
///
/// # Safety
///
/// `input` must point to a valid Solana BPF input buffer.
#[inline(always)]
pub unsafe fn account_table_len<const MAX: usize>(input: *const u8) -> usize {
    // SAFETY: the input buffer starts with the account count.
    let total = unsafe { core::ptr::read_unaligned(input as *const u64) as usize };
    let addressable = if total > 254 { 254 } else { total };
    if addressable > MAX {
        MAX
    } else {
        addressable
    }
}

/// Adapter matching the `deserialize_accounts_fast` shape: copy up to
/// `MAX` table entries into the caller's array (8 bytes per account,
/// a pointer copy, not a record parse) so the existing entrypoint
/// plumbing consumes the table without changing its account storage.
///
/// # Safety
///
/// Same contract as [`deserialize_accounts_0449`]; additionally
/// `program_id` must be the correct program id for this invocation.
#[inline(always)]
pub unsafe fn deserialize_accounts_0449_into<'info, const MAX: usize>(
    input: *mut u8,
    accounts: &mut [MaybeUninit<AccountView<'info>>; MAX],
    instruction_data: &'info [u8],
    program_id: &'info Address,
) -> (&'info Address, usize, &'info [u8]) {
    // SAFETY: forwarded caller contract.
    let table = unsafe { deserialize_accounts_0449(input, instruction_data) };
    // Same 254 materialization clamp as the scanning walk and the r2 fast
    // path: all three are arms of one entrypoint and must report the same
    // `count` for the same input (see `deserialize_accounts_fast`).
    let addressable = if table.len() > 254 { 254 } else { table.len() };
    let count = addressable.min(MAX);
    let mut slot = 0usize;
    while slot < count {
        // SAFETY: `slot < count <= MAX` and `slot < table.len()`.
        unsafe {
            *accounts.get_unchecked_mut(slot) = MaybeUninit::new(table.get_unchecked(slot).clone());
        }
        slot += 1;
    }
    (program_id, count, instruction_data)
}

/// Parse just the instruction tail and account span from the loader input.
///
/// This supports both eager entrypoint parsing and lazy account iteration.
/// The returned frame carries the original account span start so duplicate and
/// canonical-account relationships remain defined at the loader level.
///
/// # Safety
///
/// `input` must point to a valid Solana BPF input buffer.
#[inline(always)]
pub unsafe fn scan_instruction_frame(input: *mut u8) -> RawInstructionFrame {
    // SAFETY: the input contract covers both the walk and its program-id trailer.
    unsafe { materialize_scanned_frame(scan_frame_parts(input)) }
}

/// Account span, instruction range and complete program-ID trailer in the loader input.
type ScannedParts = (*mut u8, usize, &'static [u8], *const [u8; 32]);

/// # Safety
/// The input must satisfy the loader-buffer contract of `scan_instruction_frame`.
#[inline(always)]
unsafe fn scan_frame_parts(input: *mut u8) -> ScannedParts {
    let mut scan = input;

    // SAFETY: `scan` starts at the head of the Solana BPF input buffer, whose
    // first 8 bytes are the account count. `read_unaligned` avoids assuming the
    // pointer is 8-byte aligned.
    let num_accounts = unsafe { core::ptr::read_unaligned(scan as *const u64) as usize };
    // SAFETY: advancing past the 8-byte account-count prefix keeps `scan`
    // within the loader input buffer, at the first account record boundary.
    scan = unsafe { scan.add(8) };
    let accounts_start = scan;

    let mut slot = 0usize;
    while slot < num_accounts {
        // SAFETY: `scan` walks the loader's input buffer record by record,
        // using the loader's own stride, for the `num_accounts` records the
        // loader serialized; the instruction data, its length word, and the
        // program id follow the last record in that buffer.
        let marker = unsafe { *scan };
        if marker == u8::MAX {
            let raw = scan as *const RuntimeAccount;
            // SAFETY: `scan` walks the loader's input buffer record by
            // record, using the loader's own stride, for the `num_accounts`
            // records the loader serialized; the instruction data, its length
            // word, and the program id follow the last record in that buffer.
            let data_len = unsafe { (*raw).data_len as usize };
            let mut step = RuntimeAccount::SIZE + data_len + MAX_PERMITTED_DATA_INCREASE;
            step += unsafe { scan.add(step).align_offset(BPF_ALIGN_OF_U128) };
            step += 8;
            // SAFETY: `scan` walks the loader's input buffer record by
            // record, using the loader's own stride, for the `num_accounts`
            // records the loader serialized; the instruction data, its length
            // word, and the program id follow the last record in that buffer.
            scan = unsafe { scan.add(step) };
        } else {
            let duplicate_of = marker as usize;
            if duplicate_of >= slot {
                malformed_duplicate_marker(marker, slot);
            }
            // SAFETY: Duplicate-account entries are 8-byte slots in the
            // Solana input frame format; scanner bounds are driven by
            // `num_accounts` and validated traversal above.
            scan = unsafe { scan.add(8) };
        }
        slot += 1;
    }

    // SAFETY: `scan` now points at the 8-byte instruction-data length in the
    // Solana BPF input buffer. `read_unaligned` avoids assuming 8-byte pointer
    // alignment of `scan`.
    let data_len = unsafe { core::ptr::read_unaligned(scan as *const u64) as usize };
    scan = unsafe { scan.add(8) };
    let instruction_data = unsafe { core::slice::from_raw_parts(scan as *const u8, data_len) };
    // SAFETY: `scan` walks the loader's input buffer record by record, using
    // the loader's own stride, for the `num_accounts` records the loader
    // serialized; the instruction data, its length word, and the program id
    // follow the last record in that buffer.
    scan = unsafe { scan.add(data_len) };

    (
        accounts_start,
        num_accounts.min(254),
        instruction_data,
        scan.cast(),
    )
}

/// # Safety
/// The final pointer must reference all 32 initialized bytes of a program ID.
#[inline(always)]
unsafe fn materialize_scanned_frame(parts: ScannedParts) -> RawInstructionFrame {
    let (accounts_start, account_count, instruction_data, program_id_ptr) = parts;
    // SAFETY: the final pointer refers to the loader's complete 32-byte ID.
    let program_id = Address::new_from_array(unsafe { *program_id_ptr });
    RawInstructionFrame {
        accounts_start,
        account_count,
        instruction_data,
        program_id,
    }
}

// =====================================================================
// Safe bounds-checked loader-input parser (fuzz and off-chain harness).
// =====================================================================
//
// The primary parser above is a pure-pointer fast path: on-chain it
// consumes an SVM-loaded byte buffer whose layout is guaranteed by the
// loader. Off-chain tools (`hopper dump`, `hopper test`, fuzz harnesses,
// RPC decoders) do **not** have that guarantee. they receive arbitrary
// byte slices. Feeding one to `scan_instruction_frame` would invite OOB
// reads on any short / truncated input.
//
// `parse_instruction_frame_checked` is the safe companion: it walks a
// `&[u8]` using a bounds-checked cursor and returns structured
// `Result<FrameInfo, FrameError>`. It enforces exactly the same
// duplicate-marker well-formedness rules (forward references are
// rejected, not silently-aliased) and the same loader framing (88-byte
// `RuntimeAccount` header, `MAX_PERMITTED_DATA_INCREASE` reserve, u128
// alignment padding, `rent_epoch` tail, instruction_data with u64-LE
// length prefix, 32-byte program id trailer).

/// Hard cap on accounts the safe parser will record slot offsets for.
///
/// Matches Solana's own 256-account cap per instruction. Buffers that
/// declare more than this are rejected with
/// [`FrameError::AccountCountOutOfRange`].
pub const MAX_SAFE_ACCOUNT_SLOTS: usize = 256;

/// Summary of a safely-parsed loader input frame.
///
/// Only metadata is returned. the full `AccountView` construction
/// requires the raw pointer path. This struct is what off-chain tools
/// (and fuzz harnesses) need to verify a buffer is well-formed.
///
/// The `slot_offsets` array is a fixed `[usize; MAX_SAFE_ACCOUNT_SLOTS]`
/// with the first `account_count` entries populated. Remaining entries
/// are zero. Callers can distinguish duplicate vs canonical slots by
/// checking whether `buffer[offset]` equals `0xFF`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    /// Number of accounts the loader would hand to the program.
    pub account_count: usize,
    /// Byte range of the instruction data within the original buffer.
    pub instruction_data_range: core::ops::Range<usize>,
    /// Byte offset of the 32-byte program id within the original buffer.
    pub program_id_offset: usize,
    /// Byte offsets of each account slot, indexable 0..account_count.
    pub slot_offsets: [usize; MAX_SAFE_ACCOUNT_SLOTS],
}

/// Errors returned by the safe parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Buffer ended before the full frame could be parsed.
    UnexpectedEof { needed: usize, at: usize },
    /// Account count exceeds the compiled-in cap (256).
    AccountCountOutOfRange(u64),
    /// Duplicate marker refers to a non-earlier slot (forward ref or self).
    MalformedDuplicateMarker { slot: usize, marker: u8 },
    /// Data length field larger than the remaining buffer.
    DataLenOutOfRange { slot: usize, data_len: u64 },
    /// Arithmetic overflow while computing the next slot offset.
    OffsetOverflow { slot: usize },
}

impl core::fmt::Display for FrameError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnexpectedEof { needed, at } => {
                write!(f, "unexpected EOF: need {needed} bytes at offset {at}")
            }
            Self::AccountCountOutOfRange(n) => {
                write!(f, "account count {n} exceeds cap 256")
            }
            Self::MalformedDuplicateMarker { slot, marker } => {
                write!(
                    f,
                    "malformed duplicate marker at slot {slot}: marker {marker} does not refer to an earlier slot"
                )
            }
            Self::DataLenOutOfRange { slot, data_len } => {
                write!(
                    f,
                    "slot {slot}: data_len {data_len} exceeds remaining buffer"
                )
            }
            Self::OffsetOverflow { slot } => {
                write!(f, "slot {slot}: offset arithmetic overflow")
            }
        }
    }
}

/// Parse a loader-input byte buffer with full bounds checking.
///
/// This is the safe companion to `scan_instruction_frame` /
/// `deserialize_accounts`. It returns `Err` (never panics, never reads
/// out of bounds) for any malformed or truncated input, and preserves
/// the exact same forward-duplicate-marker rejection rule that the
/// pointer parser uses (see `malformed_duplicate_marker`).
///
/// Off-chain tools, fuzz harnesses, and RPC decoders should prefer
/// this function. On-chain entrypoints continue to use the pointer
/// parser for zero-overhead access.
pub fn parse_instruction_frame_checked(buf: &[u8]) -> Result<FrameInfo, FrameError> {
    // Helper: read a u64 LE at `pos`, bumping the cursor. Returns
    // `UnexpectedEof` if the 8 bytes aren't in range.
    fn read_u64_le(buf: &[u8], pos: &mut usize) -> Result<u64, FrameError> {
        let end = pos
            .checked_add(8)
            .ok_or(FrameError::OffsetOverflow { slot: 0 })?;
        let slice = buf.get(*pos..end).ok_or(FrameError::UnexpectedEof {
            needed: 8,
            at: *pos,
        })?;
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(slice);
        *pos = end;
        Ok(u64::from_le_bytes(bytes))
    }

    fn read_u8(buf: &[u8], pos: &mut usize) -> Result<u8, FrameError> {
        let byte = *buf.get(*pos).ok_or(FrameError::UnexpectedEof {
            needed: 1,
            at: *pos,
        })?;
        *pos += 1;
        Ok(byte)
    }

    fn advance(buf: &[u8], pos: &mut usize, n: usize) -> Result<(), FrameError> {
        let end = pos
            .checked_add(n)
            .ok_or(FrameError::OffsetOverflow { slot: 0 })?;
        if end > buf.len() {
            return Err(FrameError::UnexpectedEof {
                needed: n,
                at: *pos,
            });
        }
        *pos = end;
        Ok(())
    }

    let mut pos = 0usize;
    let account_count = read_u64_le(buf, &mut pos)?;
    if account_count > MAX_SAFE_ACCOUNT_SLOTS as u64 {
        return Err(FrameError::AccountCountOutOfRange(account_count));
    }
    let account_count = account_count as usize;

    let mut slot_offsets = [0usize; MAX_SAFE_ACCOUNT_SLOTS];

    // The slot index is load-bearing: it backs the duplicate-marker invariant
    // (`duplicate_of >= slot`) and every `FrameError { slot, .. }` report, so
    // an iterator over values would lose the information the loop exists for.
    #[allow(clippy::needless_range_loop)]
    for slot in 0..account_count {
        // A focused Kani harness can prove this cursor against a known
        // physical boundary before indexing the next symbolic record.
        #[cfg(kani)]
        {
            pos = kani_proofs::three_account_frames::checked_position(buf, slot, pos);
        }
        let slot_start = pos;
        slot_offsets[slot] = slot_start;

        let marker = read_u8(buf, &mut pos)?;
        if marker == u8::MAX {
            // Canonical account: the remaining 87 bytes of RuntimeAccount
            // follow (we already consumed the marker byte).
            advance(buf, &mut pos, RuntimeAccount::SIZE - 1).map_err(|_| {
                FrameError::UnexpectedEof {
                    needed: RuntimeAccount::SIZE - 1,
                    at: pos,
                }
            })?;
            // data_len lives at offset 80 in RuntimeAccount; we read it
            // directly from the slot header. Offset within this slot:
            // borrow_state(1) + flags(3) + resize_delta(4) + address(32) +
            // owner(32) + lamports(8) = 80 -> data_len(8).
            let data_len_pos = slot_start
                .checked_add(80)
                .ok_or(FrameError::OffsetOverflow { slot })?;
            let mut dl_bytes = [0u8; 8];
            let dl_slice =
                buf.get(data_len_pos..data_len_pos + 8)
                    .ok_or(FrameError::UnexpectedEof {
                        needed: 8,
                        at: data_len_pos,
                    })?;
            dl_bytes.copy_from_slice(dl_slice);
            let data_len = u64::from_le_bytes(dl_bytes);

            // data_bytes + realloc reserve + u128 alignment padding + rent_epoch
            let data_sz: usize = (data_len as usize)
                .checked_add(MAX_PERMITTED_DATA_INCREASE)
                .ok_or(FrameError::DataLenOutOfRange { slot, data_len })?;
            advance(buf, &mut pos, data_sz)
                .map_err(|_| FrameError::DataLenOutOfRange { slot, data_len })?;
            let pad = pos.wrapping_neg() & (BPF_ALIGN_OF_U128 - 1);
            advance(buf, &mut pos, pad).map_err(|_| FrameError::UnexpectedEof {
                needed: pad,
                at: pos,
            })?;
            advance(buf, &mut pos, 8)
                .map_err(|_| FrameError::UnexpectedEof { needed: 8, at: pos })?;
        } else {
            // Duplicate marker: must refer to a strictly earlier slot.
            // Duplicate markers may only refer to a previously parsed slot.
            let duplicate_of = marker as usize;
            if duplicate_of >= slot {
                return Err(FrameError::MalformedDuplicateMarker { slot, marker });
            }
            // 7 padding bytes follow the marker.
            advance(buf, &mut pos, 7)
                .map_err(|_| FrameError::UnexpectedEof { needed: 7, at: pos })?;
        }
    }

    #[cfg(kani)]
    {
        pos = kani_proofs::three_account_frames::checked_position(buf, account_count, pos);
    }
    // Instruction data: u64 LE length prefix + bytes.
    let ix_data_len = read_u64_le(buf, &mut pos)? as usize;
    let ix_start = pos;
    advance(buf, &mut pos, ix_data_len).map_err(|_| FrameError::UnexpectedEof {
        needed: ix_data_len,
        at: pos,
    })?;
    let instruction_data_range = ix_start..pos;

    // 32-byte program id trailer.
    let program_id_offset = pos;
    advance(buf, &mut pos, 32).map_err(|_| FrameError::UnexpectedEof {
        needed: 32,
        at: pos,
    })?;

    Ok(FrameInfo {
        account_count,
        instruction_data_range,
        program_id_offset,
        slot_offsets,
    })
}

#[cfg(test)]
mod checked_parser_tests {
    use super::*;

    /// Size of the single-account canonical frame used by tests.
    /// 8 (account_count) + 88 (RuntimeAccount) + 10240 (realloc reserve)
    /// + 0 (already u128-aligned at 10336) + 8 (rent_epoch)
    /// + 8 (ix_data_len) + 32 (program_id) = 10384
    const MINIMAL_FRAME_LEN: usize = 8 + 88 + MAX_PERMITTED_DATA_INCREASE + 8 + 8 + 32;

    /// Build a valid one-canonical-account frame with zero-byte data.
    fn build_minimal_frame() -> [u8; MINIMAL_FRAME_LEN] {
        let mut buf = [0u8; MINIMAL_FRAME_LEN];
        buf[0..8].copy_from_slice(&1u64.to_le_bytes()); // account_count = 1
        buf[8] = 0xFF; // marker = canonical
                       // remaining bytes of RuntimeAccount stay zero
                       // realloc reserve stays zero
                       // rent_epoch zero
                       // ix_data_len = 0 (already zero)
                       // program_id stays zero
        buf
    }

    #[test]
    fn parses_minimal_valid_frame() {
        let buf = build_minimal_frame();
        let frame = parse_instruction_frame_checked(&buf).expect("well-formed");
        assert_eq!(frame.account_count, 1);
        assert_eq!(frame.instruction_data_range.len(), 0);
        assert_eq!(frame.program_id_offset + 32, buf.len());
    }

    #[test]
    fn truncated_header_is_rejected() {
        let buf = [0u8; 4]; // less than 8 bytes = no room for account_count
        let err = parse_instruction_frame_checked(&buf).unwrap_err();
        assert!(matches!(err, FrameError::UnexpectedEof { .. }));
    }

    #[test]
    fn oversized_account_count_is_rejected() {
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&1_000u64.to_le_bytes());
        let err = parse_instruction_frame_checked(&buf).unwrap_err();
        assert!(matches!(err, FrameError::AccountCountOutOfRange(1000)));
    }

    #[test]
    fn forward_duplicate_marker_is_rejected() {
        // 2-account frame where slot 0 is a duplicate of slot 1
        // (forward reference). Must be rejected.
        let mut buf = [0u8; 16];
        buf[0..8].copy_from_slice(&2u64.to_le_bytes());
        buf[8] = 1; // slot 0 marker = 1 (forward ref)
        let err = parse_instruction_frame_checked(&buf).unwrap_err();
        assert!(matches!(
            err,
            FrameError::MalformedDuplicateMarker { slot: 0, marker: 1 }
        ));
    }

    #[test]
    fn self_duplicate_marker_is_rejected() {
        // Slot 0 marker=0 is self-reference: forbidden.
        let mut buf = [0u8; 16];
        buf[0..8].copy_from_slice(&1u64.to_le_bytes());
        buf[8] = 0; // marker = 0, referring to slot 0 itself
        let err = parse_instruction_frame_checked(&buf).unwrap_err();
        assert!(matches!(
            err,
            FrameError::MalformedDuplicateMarker { slot: 0, marker: 0 }
        ));
    }

    #[test]
    fn arbitrary_short_input_never_panics() {
        // Bounds-checking contract: feeding every length from 0..=256
        // bytes of zeroes must never panic or UB.
        let buf = [0u8; 256];
        for len in 0..=256 {
            let _ = parse_instruction_frame_checked(&buf[..len]);
        }
    }

    #[test]
    fn arbitrary_ff_input_never_panics() {
        let buf = [0xFFu8; 256];
        for len in 0..=256 {
            let _ = parse_instruction_frame_checked(&buf[..len]);
        }
    }
}

#[cfg(test)]
mod fused_walk_tests {
    extern crate std;

    use std::vec;
    use std::vec::Vec;

    use super::*;

    /// One account slot description for the frame builder.
    enum Slot {
        /// Canonical account: 0xFF marker, header, `data` bytes, realloc
        /// reserve, alignment padding, rent epoch.
        Fresh { data: Vec<u8>, lamports: u64 },
        /// Duplicate reference: 1 marker byte + 7 padding bytes.
        Dup(u8),
    }

    fn fresh(data_len: usize, lamports: u64) -> Slot {
        Slot::Fresh {
            data: vec![0xABu8; data_len],
            lamports,
        }
    }

    /// 8-aligned loader-input fixture. The `u64` backing guarantees the
    /// base pointer is 8-aligned, matching the loader's `MM_INPUT_START`
    /// guarantee that the fused stride math relies on.
    struct Frame {
        words: Vec<u64>,
    }

    impl Frame {
        fn as_mut_ptr(&mut self) -> *mut u8 {
            self.words.as_mut_ptr() as *mut u8
        }
    }

    /// Serialize a loader input frame exactly per the Solana BPF loader
    /// layout: u64 account count; per canonical account an 88-byte
    /// `RuntimeAccount` header (marker byte 0xFF first), `data_len` data
    /// bytes, `MAX_PERMITTED_DATA_INCREASE` reserve, padding to the next
    /// 8-byte boundary, and an 8-byte rent epoch; per duplicate 8 bytes
    /// (marker + 7 padding); then u64 ix-data length, ix-data bytes, and
    /// the 32-byte program id.
    fn build_frame(slots: &[Slot], ix_data: &[u8], program_id: [u8; 32]) -> Frame {
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&(slots.len() as u64).to_le_bytes());

        for (i, slot) in slots.iter().enumerate() {
            match slot {
                Slot::Fresh { data, lamports } => {
                    let mut header = [0u8; RuntimeAccount::SIZE];
                    header[0] = 0xFF; // canonical marker / borrow_state
                    header[1] = 1; // is_signer
                    header[2] = 1; // is_writable
                                   // address: recognizable per-slot pattern
                    header[8..40].copy_from_slice(&[i as u8 + 1; 32]);
                    // owner
                    header[40..72].copy_from_slice(&[0x55; 32]);
                    // lamports at offset 72
                    header[72..80].copy_from_slice(&lamports.to_le_bytes());
                    // data_len at offset 80
                    header[80..88].copy_from_slice(&(data.len() as u64).to_le_bytes());
                    buf.extend_from_slice(&header);
                    buf.extend_from_slice(data);
                    buf.extend_from_slice(&vec![0u8; MAX_PERMITTED_DATA_INCREASE]);
                    // Pad to the next 8-byte boundary. The base is 8-aligned,
                    // so padding the relative length equals padding the
                    // absolute address; this is the loader's ground truth.
                    while !buf.len().is_multiple_of(BPF_ALIGN_OF_U128) {
                        buf.push(0);
                    }
                    // rent epoch
                    buf.extend_from_slice(&u64::MAX.to_le_bytes());
                }
                Slot::Dup(of) => {
                    buf.push(*of);
                    buf.extend_from_slice(&[0u8; 7]);
                }
            }
        }

        buf.extend_from_slice(&(ix_data.len() as u64).to_le_bytes());
        buf.extend_from_slice(ix_data);
        buf.extend_from_slice(&program_id);

        // Copy into 8-aligned u64 backing.
        let mut words = vec![0u64; buf.len().div_ceil(8)];
        // SAFETY: `words` has at least `buf.len()` bytes of capacity and the
        // regions do not overlap.
        unsafe {
            core::ptr::copy_nonoverlapping(buf.as_ptr(), words.as_mut_ptr() as *mut u8, buf.len());
        }
        Frame { words }
    }

    fn uninit_views<'a, const MAX: usize>() -> [MaybeUninit<AccountView<'a>>; MAX] {
        // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
        // state by definition.
        unsafe { MaybeUninit::uninit().assume_init() }
    }

    const PID: [u8; 32] = [0xC4; 32];

    #[test]
    fn account_pair_matches_walk_and_table() {
        let mut checked = 0;
        for len in 0..=8 {
            for first in 0..=8 {
                for second_len in (0..=8).map(Some).chain(core::iter::once(None)) {
                    let second = match second_len {
                        Some(n) => fresh(n, 7),
                        None => Slot::Dup(0),
                    };
                    let slots = [fresh(first, 3), second];
                    let mut frame = build_frame(&slots, &[0x77; 8][..len], PID);
                    let end = frame.words.len();
                    frame.words.extend([0, 0]);
                    let input = frame.as_mut_ptr();
                    let mut views = uninit_views::<2>();
                    // SAFETY: the fixture contains two records followed by the
                    // instruction. The last two words hold the canonical pointers.
                    unsafe {
                        let count = deserialize_leading_accounts(input, &mut views, 2);
                        assert_eq!(count, 2);
                        let expected = views.map(|v| v.assume_init());
                        let table = input.add(end * 8).cast::<[AccountView<'_>; 2]>();
                        table.write(expected.clone());
                        let (_, _, ix) = deserialize_accounts::<2>(input, &mut uninit_views());
                        let walked = account_pair::<false>(input, ix);
                        let tabled = account_pair::<true>(input, ix);
                        // Both entrypoint paths read the table through the loader pointer.
                        for located in [
                            account_table_in_frame::<false>(input, ix),
                            account_table_in_frame::<true>(input, ix),
                        ] {
                            assert_eq!(located, table.cast::<AccountView<'_>>());
                            assert!(core::slice::from_raw_parts(located, 2) == expected);
                        }
                        assert!(walked == expected && tabled == expected);
                        for (a, b) in [(&walked, &tabled), (&tabled, &walked)] {
                            let shared = a[0].try_borrow().unwrap();
                            let nested = b[0].try_borrow().unwrap();
                            drop(shared);
                            assert!(b[0].check_borrow_mut().is_err());
                            drop(nested);
                            let held = a[0].try_borrow_mut().unwrap();
                            assert!(b[0].check_borrow().is_err());
                            assert_eq!(b[1].check_borrow().is_ok(), second_len.is_some());
                            assert_eq!(b[1].check_borrow_mut().is_ok(), second_len.is_some());
                            drop(held);
                            assert!(b[0].check_borrow_mut().is_ok());
                            assert!(b[1].check_borrow_mut().is_ok());
                        }
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 810);
    }

    #[test]
    #[should_panic(expected = "malformed duplicate marker")]
    fn account_pair_rejects_forward_reference() {
        let mut frame = build_frame(&[fresh(3, 1), Slot::Dup(1)], &[], PID);
        // SAFETY: the second slot is an eight-byte duplicate record.
        // Its self-reference must trap before another header is read.
        unsafe { account_pair::<false>(frame.as_mut_ptr(), &[]) };
    }

    #[test]
    #[should_panic(expected = "malformed duplicate marker")]
    fn account_pair_rejects_duplicate_first_slot() {
        let mut frame = build_frame(&[Slot::Dup(0), Slot::Dup(0)], &[], PID);
        // SAFETY: both slots have readable markers. The first must trap.
        unsafe { account_pair::<false>(frame.as_mut_ptr(), &[]) };
    }

    #[test]
    fn zero_accounts_finds_ix_data_and_program_id() {
        let mut frame = build_frame(&[], &[9, 8, 7], PID);
        let mut views = uninit_views::<4>();
        // SAFETY: `frame` is a well-formed loader-layout buffer with an
        // 8-aligned base.
        let (pid, count, ix) = unsafe { deserialize_accounts::<4>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 0);
        assert_eq!(ix, &[9, 8, 7]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn one_account_materializes_and_finds_tail() {
        let mut frame = build_frame(&[fresh(11, 42)], &[1, 2, 3, 4], PID);
        let mut views = uninit_views::<4>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) = unsafe { deserialize_accounts::<4>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 1);
        // SAFETY: slot 0 was initialized by the parser (count == 1).
        let view = unsafe { views[0].assume_init_ref() };
        assert_eq!(view.data_len(), 11);
        assert_eq!(view.lamports(), 42);
        assert!(view.is_signer());
        assert_eq!(ix, &[1, 2, 3, 4]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn leading_prefix_materializes_only_the_declared_accounts() {
        // Five records, a duplicate of slot 0 among them; only the first
        // three are asked for, and the walk never has to reach the tail.
        let slots = [
            fresh(9, 7),
            Slot::Dup(0),
            fresh(3, 8),
            fresh(5, 9),
            fresh(1, 10),
        ];
        let mut frame = build_frame(&slots, &[0x11], PID);
        let mut views = uninit_views::<3>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let count = unsafe { deserialize_leading_accounts::<3>(frame.as_mut_ptr(), &mut views, 3) };
        assert_eq!(count, 3);
        // SAFETY: the first three slots were initialized (count == 3).
        let (a, b, c) = unsafe {
            (
                views[0].assume_init_ref(),
                views[1].assume_init_ref(),
                views[2].assume_init_ref(),
            )
        };
        assert_eq!(a.data_len(), 9);
        assert_eq!(b.raw_ptr(), a.raw_ptr(), "the duplicate aliases slot 0");
        assert_eq!(c.data_len(), 3);
        assert_eq!(c.lamports(), 8);

        // Fewer accounts than the bound: the count is the loader's, and
        // the caller's binder decides whether that is enough.
        let mut frame = build_frame(&[fresh(2, 1)], &[0x11], PID);
        let mut views = uninit_views::<3>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let count = unsafe { deserialize_leading_accounts::<3>(frame.as_mut_ptr(), &mut views, 3) };
        assert_eq!(count, 1);

        // A narrower arm bound inside the same scratch: only that many.
        let mut frame = build_frame(&slots, &[0x11], PID);
        let mut views = uninit_views::<3>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let count = unsafe { deserialize_leading_accounts::<3>(frame.as_mut_ptr(), &mut views, 2) };
        assert_eq!(count, 2);
    }

    #[test]
    fn exactly_max_accounts() {
        let slots: Vec<Slot> = (0..4).map(|i| fresh(i * 3 + 1, 100 + i as u64)).collect();
        let mut frame = build_frame(&slots, &[0xEE; 5], PID);
        let mut views = uninit_views::<4>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) = unsafe { deserialize_accounts::<4>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 4);
        for (i, view) in views.iter().enumerate() {
            // SAFETY: slots 0..count were initialized by the parser.
            let view = unsafe { view.assume_init_ref() };
            assert_eq!(view.data_len(), i * 3 + 1);
            assert_eq!(view.lamports(), 100 + i as u64);
        }
        assert_eq!(ix, &[0xEE; 5]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn beyond_max_is_skip_only_and_tail_still_found() {
        // MAX = 4, 7 accounts (MAX + 3). The tail accounts get assorted
        // data_len residues so the skip-only stride is exercised too.
        let slots: Vec<Slot> = (0..7).map(|i| fresh(i * 5 + 2, i as u64)).collect();
        let mut frame = build_frame(&slots, &[0xD1, 0xD2], PID);
        let mut views = uninit_views::<4>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) = unsafe { deserialize_accounts::<4>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 4);
        for (i, view) in views.iter().enumerate() {
            // SAFETY: slots 0..count were initialized by the parser.
            let view = unsafe { view.assume_init_ref() };
            assert_eq!(view.data_len(), i * 5 + 2);
        }
        assert_eq!(ix, &[0xD1, 0xD2]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn duplicates_alias_the_canonical_record() {
        let slots = [fresh(9, 7), Slot::Dup(0), fresh(3, 8), Slot::Dup(2)];
        let mut frame = build_frame(&slots, &[0x11], PID);
        let mut views = uninit_views::<8>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (_, count, ix) = unsafe { deserialize_accounts::<8>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 4);
        // SAFETY: slots 0..count were initialized by the parser.
        let (v0, v1, v2, v3) = unsafe {
            (
                views[0].assume_init_ref(),
                views[1].assume_init_ref(),
                views[2].assume_init_ref(),
                views[3].assume_init_ref(),
            )
        };
        assert_eq!(v0.raw_ptr(), v1.raw_ptr(), "dup slot aliases canonical");
        assert_eq!(v2.raw_ptr(), v3.raw_ptr(), "dup slot aliases canonical");
        assert_ne!(v0.raw_ptr(), v2.raw_ptr());
        assert_eq!(v1.data_len(), 9);
        assert_eq!(v3.data_len(), 3);
        assert_eq!(ix, &[0x11]);
    }

    #[test]
    fn duplicate_in_skip_only_tail_advances_eight_bytes() {
        // MAX = 2; slots 2 and 3 (a fresh account and a duplicate) are
        // skip-only. If the duplicate stride were wrong, the ix data would
        // be misread.
        let slots = [fresh(5, 1), fresh(6, 2), fresh(7, 3), Slot::Dup(1)];
        let mut frame = build_frame(&slots, &[0xAA, 0xBB, 0xCC], PID);
        let mut views = uninit_views::<2>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) = unsafe { deserialize_accounts::<2>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 2);
        assert_eq!(ix, &[0xAA, 0xBB, 0xCC]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn every_data_len_alignment_residue_walks_correctly() {
        // data_len 0..=7 covers every alignment residue; 8..=15 repeats them
        // one stride later. All must land the cursor exactly on the ix tail.
        for base in [0usize, 8] {
            let slots: Vec<Slot> = (0..8).map(|r| fresh(base + r, r as u64)).collect();
            let mut frame = build_frame(&slots, &[0x42; 9], PID);
            let mut views = uninit_views::<8>();
            // SAFETY: well-formed 8-aligned loader-layout fixture.
            let (pid, count, ix) =
                unsafe { deserialize_accounts::<8>(frame.as_mut_ptr(), &mut views) };
            assert_eq!(count, 8);
            for (r, view) in views.iter().enumerate() {
                // SAFETY: slots 0..count were initialized by the parser.
                let view = unsafe { view.assume_init_ref() };
                assert_eq!(view.data_len(), base + r);
            }
            assert_eq!(ix, &[0x42; 9]);
            assert_eq!(pid.as_array(), &PID);
        }
    }

    /// Differential test: the folded integer stride must match the old
    /// pointer `align_offset` formula byte-for-byte for every data_len,
    /// given an 8-aligned base (the loader guarantee).
    #[test]
    fn folded_stride_matches_align_offset_formula() {
        // Real 8-aligned base pointer; align_offset is pure address
        // arithmetic, so wrapping_add beyond the allocation is fine.
        let backing = [0u64; 1];
        let base = backing.as_ptr() as *const u8;
        assert_eq!(base as usize % 8, 0, "test base must be 8-aligned");

        for start in [8usize, 96, 10344, 20696] {
            for data_len in 0usize..64 {
                // Reference formula, one step at a time:
                let mut old = start;
                old += RuntimeAccount::SIZE;
                old += data_len + MAX_PERMITTED_DATA_INCREASE;
                old += base.wrapping_add(old).align_offset(BPF_ALIGN_OF_U128);
                old += 8;
                // New folded formula:
                let new = next_record_offset(start, data_len);
                assert_eq!(
                    old, new,
                    "stride mismatch at start={start} data_len={data_len}"
                );
            }
        }
    }

    #[test]
    fn next_record_matches_the_offset_stride() {
        // `next_record` is the offset stride applied to an 8-aligned
        // pointer; for every data-length residue both land on one byte.
        let mut backing = vec![0u64; 5_000];
        let base = backing.as_mut_ptr() as *mut u8;
        for start in [8usize, 96, 10344, 20696] {
            for data_len in 0usize..64 {
                // SAFETY: `start` plus one record's whole stride stays inside
                // the 40,000-byte backing.
                let got = unsafe { next_record(base.add(start), data_len) };
                assert_eq!(
                    got as usize - base as usize,
                    next_record_offset(start, data_len),
                    "start={start} data_len={data_len}"
                );
            }
        }
    }

    #[test]
    fn take_canonical_writes_the_view_and_strides() {
        let mut frame = build_frame(&[fresh(13, 7), fresh(2, 1)], &[], PID);
        let base = frame.as_mut_ptr();
        let mut views = uninit_views::<1>();
        let slots = views.as_mut_ptr() as *mut AccountView<'_>;
        // SAFETY: slot 0's record starts after the 8-byte count, and `views`
        // has one writable slot.
        let next = unsafe { take_canonical(base.add(8), slots) };
        // SAFETY: `take_canonical` wrote slot 0.
        let view = unsafe { views[0].assume_init_ref() };
        assert_eq!(view.raw_ptr() as usize, base as usize + 8);
        assert_eq!(view.original_data_len(), 13);
        assert_eq!(next as usize - base as usize, next_record_offset(8, 13));
    }

    #[test]
    fn take_duplicate_aliases_an_earlier_slot_and_crosses_eight_bytes() {
        let mut frame = build_frame(&[fresh(4, 1), Slot::Dup(0)], &[], PID);
        let base = frame.as_mut_ptr();
        let mut views = uninit_views::<2>();
        let slots = views.as_mut_ptr() as *mut AccountView<'_>;
        // SAFETY: slot 0's record starts after the count; `views` has room.
        let duplicate = unsafe { take_canonical(base.add(8), slots) };
        // SAFETY: slot 0 is initialized, slot 1 is writable, and `duplicate`
        // is slot 1's record.
        let next = unsafe { take_duplicate(duplicate, 0, 1, slots) };
        // SAFETY: both slots were written above.
        let (first, second) = unsafe { (views[0].assume_init_ref(), views[1].assume_init_ref()) };
        assert_eq!(first.raw_ptr(), second.raw_ptr());
        assert_eq!(next as usize, duplicate as usize + 8);
    }

    #[test]
    #[should_panic(expected = "malformed duplicate marker")]
    fn take_duplicate_traps_on_a_marker_that_is_not_earlier() {
        let mut frame = build_frame(&[fresh(4, 1), Slot::Dup(1)], &[], PID);
        let base = frame.as_mut_ptr();
        let mut views = uninit_views::<2>();
        let slots = views.as_mut_ptr() as *mut AccountView<'_>;
        // SAFETY: slot 0's record starts after the count; `views` has room.
        let duplicate = unsafe { take_canonical(base.add(8), slots) };
        // SAFETY: the self-reference is the condition under test; the trap
        // fires before any slot is read.
        let _ = unsafe { take_duplicate(duplicate, 1, 1, slots) };
    }

    #[test]
    fn take_record_follows_the_marker() {
        let mut frame = build_frame(&[fresh(0, 1), Slot::Dup(0), fresh(9, 2)], &[3], PID);
        let base = frame.as_mut_ptr();
        let mut views = uninit_views::<3>();
        let slots = views.as_mut_ptr() as *mut AccountView<'_>;
        // SAFETY: the records start after the count.
        let mut cursor = unsafe { base.add(8) };
        for slot in 0..3 {
            // SAFETY: `cursor` is slot `slot`'s record, `slot < 3`, and the
            // earlier slots were written by earlier iterations.
            cursor = unsafe { take_record(cursor, slot, slots) };
        }
        // SAFETY: all three slots were written.
        let (a, b, c) = unsafe {
            (
                views[0].assume_init_ref(),
                views[1].assume_init_ref(),
                views[2].assume_init_ref(),
            )
        };
        assert_eq!(a.raw_ptr(), b.raw_ptr());
        assert_ne!(a.raw_ptr(), c.raw_ptr());
        assert_eq!(c.original_data_len(), 9);
        // The cursor ends on the instruction-data length word.
        // SAFETY: the walk crossed every record, and the tail follows.
        assert_eq!(
            unsafe { core::ptr::read_unaligned(cursor as *const u64) },
            1
        );
    }

    #[test]
    fn materialize_stops_at_the_count_and_at_the_bound() {
        let slots = [
            fresh(1, 1),
            Slot::Dup(0),
            fresh(3, 3),
            fresh(4, 4),
            fresh(5, 5),
            Slot::Dup(2),
        ];
        let mut frame = build_frame(&slots, &[], PID);
        let base = frame.as_mut_ptr();

        // The count comes first: two of six.
        let mut views = uninit_views::<8>();
        // SAFETY: the records start after the count, and 2 <= 6.
        let (count, _) = unsafe { materialize::<8>(base.add(8), 2, &mut views) };
        assert_eq!(count, 2);

        // The bound comes first: the unrolled prefix returns at three.
        let mut views = uninit_views::<3>();
        // SAFETY: as above; six is the loader's count.
        let (count, cursor) = unsafe { materialize::<3>(base.add(8), 6, &mut views) };
        assert_eq!(count, 3);
        // SAFETY: the cursor sits on the fourth record's marker.
        assert_eq!(unsafe { *cursor }, u8::MAX);

        // All six: a duplicate in the unrolled prefix hands over to the loop,
        // which also takes the slots past four.
        let mut views = uninit_views::<8>();
        // SAFETY: as above.
        let (count, cursor) = unsafe { materialize::<8>(base.add(8), 6, &mut views) };
        assert_eq!(count, 6);
        // SAFETY: all six slots were written.
        let (v0, v1, v2, v5) = unsafe {
            (
                views[0].assume_init_ref(),
                views[1].assume_init_ref(),
                views[2].assume_init_ref(),
                views[5].assume_init_ref(),
            )
        };
        assert_eq!(v0.raw_ptr(), v1.raw_ptr());
        assert_eq!(v2.raw_ptr(), v5.raw_ptr());
        // SAFETY: the walk crossed every record; the length word follows.
        assert_eq!(
            unsafe { core::ptr::read_unaligned(cursor as *const u64) },
            0
        );
    }

    #[test]
    fn huge_data_len_near_region_end() {
        // A single account whose data dwarfs the rest of the frame; the
        // ix tail sits immediately after its (padded) record.
        let big = 100_003usize; // residue 3 to force nonzero padding
        let mut frame = build_frame(&[fresh(big, 5)], &[0x77, 0x66], PID);
        let mut views = uninit_views::<2>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) = unsafe { deserialize_accounts::<2>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 1);
        // SAFETY: slot 0 was initialized by the parser.
        assert_eq!(unsafe { views[0].assume_init_ref() }.data_len(), big);
        assert_eq!(ix, &[0x77, 0x66]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn account_count_clamps_at_254_materialized_slots() {
        // 1 canonical + 259 duplicates = 260 declared accounts. Slots
        // 254..259 must be skip-only even though MAX = 255, because
        // materialized slots clamp at 254; the walk must still reach the tail.
        let mut slots: Vec<Slot> = vec![fresh(4, 9)];
        slots.extend((0..259).map(|_| Slot::Dup(0)));
        let mut frame = build_frame(&slots, &[0x0F; 3], PID);
        let mut views = uninit_views::<255>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) =
            unsafe { deserialize_accounts::<255>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 254);
        assert_eq!(ix, &[0x0F; 3]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    #[should_panic(expected = "malformed duplicate marker")]
    fn forward_duplicate_marker_traps_in_materialize_range() {
        let slots = [fresh(1, 1), Slot::Dup(1)]; // self-reference at slot 1
        let mut frame = build_frame(&slots, &[], PID);
        let mut views = uninit_views::<4>();
        // SAFETY: buffer layout is loader-shaped; the malformed marker is
        // the condition under test and traps before any OOB access.
        let _ = unsafe { deserialize_accounts::<4>(frame.as_mut_ptr(), &mut views) };
    }

    #[test]
    fn forward_duplicate_marker_in_skip_only_tail_is_crossed_not_viewed() {
        // MAX = 1, so slot 1 is skip-only. No view is made from it, so a
        // marker naming a later slot cannot alias anything: the walk crosses
        // its 8 bytes and still finds the instruction tail exactly.
        let slots = [fresh(1, 1), Slot::Dup(5)];
        let mut frame = build_frame(&slots, &[7, 8], PID);
        let mut views = uninit_views::<1>();
        // SAFETY: buffer layout is loader-shaped.
        let (pid, count, ix) = unsafe { deserialize_accounts::<1>(frame.as_mut_ptr(), &mut views) };
        assert_eq!(count, 1);
        assert_eq!(ix, &[7, 8]);
        assert_eq!(pid.as_array(), &PID);
    }

    #[test]
    fn fast_variant_uses_same_stride_and_aliases_duplicates() {
        // `deserialize_accounts_fast` shares `next_record_offset`; verify it
        // still parses mixed-residue accounts and duplicates correctly when
        // ix data and program id are supplied out of band.
        let slots = [fresh(13, 3), Slot::Dup(0), fresh(6, 4)];
        let mut frame = build_frame(&slots, &[0x99], PID);
        let mut views = uninit_views::<4>();
        let ix: &[u8] = &[0x99];
        let program_id = Address::new_from_array(PID);
        // SAFETY: well-formed 8-aligned loader-layout fixture; ix data and
        // program id are supplied directly per the fast-path contract.
        let (pid, count, out_ix) = unsafe {
            deserialize_accounts_fast::<4>(frame.as_mut_ptr(), &mut views, ix, &program_id)
        };
        assert_eq!(count, 3);
        // SAFETY: slots 0..count were initialized by the parser.
        let (v0, v1, v2) = unsafe {
            (
                views[0].assume_init_ref(),
                views[1].assume_init_ref(),
                views[2].assume_init_ref(),
            )
        };
        assert_eq!(v0.raw_ptr(), v1.raw_ptr());
        assert_eq!(v0.data_len(), 13);
        assert_eq!(v2.data_len(), 6);
        assert_eq!(out_ix, ix);
        assert_eq!(pid.as_array(), &PID);
    }

    /// The fused walk and the safe checked parser must agree on where the
    /// instruction tail lives for the same buffer.
    #[test]
    fn fused_walk_agrees_with_checked_parser() {
        let slots = [fresh(7, 1), Slot::Dup(0), fresh(0, 2), fresh(33, 3)];
        let ix_data = [5u8, 4, 3, 2, 1];
        let mut frame = build_frame(&slots, &ix_data, PID);

        let byte_len = frame.words.len() * 8;
        // SAFETY: `words` owns `byte_len` initialized bytes.
        let bytes: &[u8] =
            unsafe { core::slice::from_raw_parts(frame.words.as_ptr() as *const u8, byte_len) };
        let checked = parse_instruction_frame_checked(bytes).expect("well-formed");

        let mut views = uninit_views::<8>();
        // SAFETY: well-formed 8-aligned loader-layout fixture.
        let (pid, count, ix) = unsafe { deserialize_accounts::<8>(frame.as_mut_ptr(), &mut views) };

        assert_eq!(count, checked.account_count);
        assert_eq!(ix, &bytes[checked.instruction_data_range.clone()]);
        assert_eq!(
            pid.as_array().as_slice(),
            &bytes[checked.program_id_offset..checked.program_id_offset + 32]
        );
    }
}

#[cfg(any(kani, test))]
mod proof_fixture;

// =====================================================================
// Kani proof harnesses for the fused entrypoint walk.
// =====================================================================
//
// Three harness families, run by `scripts/kani-native-rawinput.{sh,ps1}`
// (CI job `kani-native-rawinput-proofs`):
//
// (a) **Stride lemma**, `next_record_offset` equals the checked
//     `align_offset`-style formula for *every* offset reachable inside
//     the SBF input region and every `data_len` up to the loader's
//     10 MiB bound, never overflows, always lands 8-aligned, and always
//     makes progress. Pure integer proof over the full bounded range.
//
// (b) **Bounded differential**, for frames with N <= 3 accounts,
//     symbolic marker bytes and bounded symbolic `data_len` fields
//     (record bodies stay concrete zero to keep CBMC tractable), the
//     fused walk's materialized slot pointers, count, instruction-data
//     range, and program id equal what the in-file safe oracle
//     `parse_instruction_frame_checked` reports. The oracle result is
//     *asserted* Ok, never assumed, so a builder/stride bug fails the
//     proof instead of vacuously pruning paths. Because the buffers are
//     real fixed-size allocations, Kani also model-checks every memory
//     access inside the unsafe walk on these paths, against the
//     *allocation* bound: these accept-side buffers retain worst-case
//     padding slack, so it is the assert-based offset equalities (not
//     the allocation edge) that pin the walk's accesses to the oracle's
//     frame layout; the byte-exact frame-boundary memory check lives in
//     family (c).
//
// (c) **Trap-before-OOB**, `#[kani::should_panic]` harnesses over
//     malformed (self/forward) duplicate markers, with backing buffers
//     sized *exactly* to the encoded frame (no worst-case padding), so
//     any access even one byte past the legitimate frame is a CBMC
//     violation. Precisely, each harness proves two things: the
//     `malformed_duplicate_marker` panic is reachable (existential),
//     AND no path in the assumed space has a non-panic failure (OOB
//     access, invalid write, arithmetic overflow). `should_panic` does
//     NOT by itself prove every malformed marker traps. Universal
//     rejection is machine-checked only where stated: the assert-based
//     `oracle_rejects_exactly_the_malformed_markers` proves the safe
//     oracle rejects *every* malformed marker, and the concrete-marker
//     slot-zero sub-harnesses are deterministic (single path), making
//     their trap verdicts universal for those values. Fused-walk
//     universal rejection follows only from the combination of (a),
//     (b), and a structural argument; see the family (c) block comment
//     for the exact semantics and the residual gap.
#[cfg(kani)]
mod kani_proofs {
    use super::proof_fixture::{write_frame, write_two_slot_frame, MAX_DL, MAX_IX, PID_SENTINEL};
    use super::*;

    // ── Model constants ─────────────────────────────────────────────

    /// Base of the SBF input memory region (`solana-sbpf`'s
    /// `ebpf::MM_INPUT_START` = 0x4_0000_0000). This base is 8-aligned,
    /// which is the fact `next_record_offset` relies on to fold the
    /// absolute-address `align_offset` into relative-offset math.
    const MM_INPUT_START: usize = 0x4_0000_0000;

    /// Loader bound on serialized account data (10 MiB).
    const LOADER_MAX_DATA_LEN: usize = 10_485_760;

    /// SBF memory regions are 4 GiB apart, so no byte offset inside the
    /// input region can exceed `u32::MAX`.
    const MAX_REGION_OFFSET: usize = u32::MAX as usize;

    /// Worst-case bytes one canonical record consumes when
    /// `data_len <= MAX_DL` (a duplicate slot consumes 8 < this).
    const RECORD_MAX: usize = next_record_offset(0, MAX_DL);

    /// Buffer bytes covering `n` worst-case records plus the count
    /// prefix, instruction tail, and program-id trailer.
    const fn frame_len(n: usize) -> usize {
        8 + n * RECORD_MAX + 8 + MAX_IX + 32
    }

    /// 8-aligned fixed-size backing buffer, mirroring the loader
    /// guarantee that the input region starts at the 8-aligned
    /// `MM_INPUT_START`.
    #[repr(C, align(8))]
    struct AlignedBuf<const LEN: usize>([u8; LEN]);

    // ── Kani-friendly symbolic values ───────────────────────────────

    /// Symbolic marker constrained to the loader's well-formed set for
    /// slot `i`: canonical (0xFF) or a strictly-earlier slot index.
    fn any_valid_marker(i: usize) -> u8 {
        let m: u8 = kani::any();
        kani::assume(m == u8::MAX || (m as usize) < i);
        m
    }

    /// Symbolic `data_len` bounded to keep the frame inside `RECORD_MAX`.
    fn any_bounded_data_len() -> usize {
        let dl: usize = kani::any();
        kani::assume(dl <= MAX_DL);
        dl
    }

    /// Symbolic instruction-data length bounded by the sentinel size.
    fn any_bounded_ix_len() -> usize {
        let n: usize = kani::any();
        kani::assume(n <= MAX_IX);
        n
    }

    /// Resolve a slot to its canonical record slot by chasing duplicate
    /// markers. Terminates because well-formed markers strictly decrease.
    fn resolve_canonical<const N: usize>(markers: &[u8; N], mut i: usize) -> usize {
        while markers[i] != u8::MAX {
            i = markers[i] as usize;
        }
        i
    }

    // ── Family (a): stride lemma ────────────────────────────────────

    /// For every offset reachable inside the input region and every
    /// loader-permitted `data_len`, the folded integer stride equals the
    /// checked `align_offset`-style formula (computed on the *absolute*
    /// `MM_INPUT_START`-based address), never overflows, stays 8-aligned,
    /// and strictly advances. No unwinding concerns: straight-line
    /// integer math over the full bounded range.
    #[kani::proof]
    fn stride_lemma_matches_checked_align_offset_formula() {
        let offset: usize = kani::any();
        let data_len: usize = kani::any();
        kani::assume(offset <= MAX_REGION_OFFSET);
        kani::assume(data_len <= LOADER_MAX_DATA_LEN);

        // Checked reference: the unfolded cursor advance. Every
        // `checked_add` doubles as the no-overflow proof.
        let unpadded = offset
            .checked_add(RuntimeAccount::SIZE)
            .and_then(|x| x.checked_add(data_len))
            .and_then(|x| x.checked_add(MAX_PERMITTED_DATA_INCREASE))
            .expect("pre-alignment cursor must not overflow");
        // `align_offset`-style padding on the absolute address, exactly
        // what `scan_instruction_frame` computes via `align_offset` and
        // `parse_instruction_frame_checked` via `wrapping_neg`.
        let absolute = MM_INPUT_START
            .checked_add(unpadded)
            .expect("absolute address must not overflow");
        let pad_absolute = absolute.wrapping_neg() & (BPF_ALIGN_OF_U128 - 1);
        // The 8-aligned-base lemma: relative and absolute padding agree.
        let pad_relative = unpadded.wrapping_neg() & (BPF_ALIGN_OF_U128 - 1);
        assert_eq!(pad_absolute, pad_relative);
        let expected = unpadded
            .checked_add(pad_absolute)
            .and_then(|x| x.checked_add(8))
            .expect("aligned cursor must not overflow");

        // Kani's built-in overflow checks cover the unchecked `+` chain
        // inside `next_record_offset` itself.
        let got = next_record_offset(offset, data_len);
        assert_eq!(got, expected);
        assert_eq!(got & (BPF_ALIGN_OF_U128 - 1), 0);
        assert!(got > offset);
    }

    // ── Family (b): bounded differential vs the safe oracle ────────

    /// Accept-side differential body shared by the `deserialize_accounts`
    /// harnesses: build a frame with `N` symbolic well-formed slots,
    /// require the safe oracle to accept it, run the fused walk with
    /// capacity `MAX`, and assert both parsers agree on every observable.
    fn check_fused_walk_against_oracle<const N: usize, const MAX: usize, const LEN: usize>() {
        let mut markers = [0u8; N];
        let mut data_lens = [0usize; N];
        let mut i = 0;
        while i < N {
            markers[i] = any_valid_marker(i);
            data_lens[i] = any_bounded_data_len();
            i += 1;
        }
        let ix_len = any_bounded_ix_len();

        let mut backing = AlignedBuf::<LEN>([0u8; LEN]);
        write_frame::<N>(&mut backing.0, &markers, &data_lens, ix_len);

        assert_frame_agreement::<N, MAX, LEN>(&mut backing, markers, ix_len);
    }

    fn assert_frame_agreement<const N: usize, const MAX: usize, const LEN: usize>(
        backing: &mut AlignedBuf<LEN>,
        markers: [u8; N],
        ix_len: usize,
    ) {
        // Asserted, not assumed: see `write_frame` docs.
        let oracle = parse_instruction_frame_checked(&backing.0)
            .expect("oracle must accept a well-formed loader frame");
        assert_eq!(oracle.account_count, N);
        assert_eq!(oracle.instruction_data_range.len(), ix_len);

        let base = backing.0.as_ptr() as usize;
        // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
        // state by definition.
        let mut views: [MaybeUninit<AccountView<'_>>; MAX] =
            unsafe { MaybeUninit::uninit().assume_init() };
        // SAFETY: `backing` is an 8-aligned loader-layout buffer built by
        // `write_frame` and accepted by the bounds-checked oracle above,
        // satisfying the "valid Solana BPF input buffer" contract; Kani
        // additionally model-checks every memory access inside the walk.
        let (pid, count, ix) =
            unsafe { deserialize_accounts::<MAX>(backing.0.as_mut_ptr(), &mut views) };

        // Count: the fused walk clamps at MAX (the 254 clamp is
        // unreachable for N <= 3).
        let expected_count = if N > MAX { MAX } else { N };
        assert_eq!(count, expected_count);

        // Every materialized slot resolves to exactly the canonical
        // record offset the oracle reported.
        let mut s = 0;
        while s < count {
            let canon = resolve_canonical::<N>(&markers, s);
            // SAFETY: slots `0..count` were initialized by the fused walk.
            let got = unsafe { views[s].assume_init_ref() }.raw_ptr() as usize;
            assert_eq!(got - base, oracle.slot_offsets[canon]);
            s += 1;
        }

        // Instruction-data range agrees (start and length), which also
        // pins the program-id offset: both parsers read it at the end of
        // the instruction data.
        assert_eq!(ix.len(), oracle.instruction_data_range.len());
        assert_eq!(
            ix.as_ptr() as usize - base,
            oracle.instruction_data_range.start
        );
        assert_eq!(oracle.program_id_offset, oracle.instruction_data_range.end);
        if N == 2 {
            // deserialize_accounts borrows the ID from the input. Identical
            // references to this byte array establish equality of all 32 bytes.
            let expected: &[u8; 32] = backing.0
                [oracle.program_id_offset..oracle.program_id_offset + 32]
                .try_into()
                .unwrap();
            assert!(core::ptr::eq(pid.as_array(), expected));
            return;
        }
        // Word-wise program-id equality: four u64 comparisons rather than a
        // 32-byte slice `==` (which lowers to a `memcmp` loop that would
        // force the harness unwind past 32). Reads are scalar; no loop
        // exceeds `unwind(10)`.
        let pid_bytes = pid.as_array();
        let poff = oracle.program_id_offset;
        let mut w = 0;
        while w < 4 {
            let o = w * 8;
            let got = u64::from_le_bytes([
                pid_bytes[o],
                pid_bytes[o + 1],
                pid_bytes[o + 2],
                pid_bytes[o + 3],
                pid_bytes[o + 4],
                pid_bytes[o + 5],
                pid_bytes[o + 6],
                pid_bytes[o + 7],
            ]);
            let want = u64::from_le_bytes([
                backing.0[poff + o],
                backing.0[poff + o + 1],
                backing.0[poff + o + 2],
                backing.0[poff + o + 3],
                backing.0[poff + o + 4],
                backing.0[poff + o + 5],
                backing.0[poff + o + 6],
                backing.0[poff + o + 7],
            ]);
            assert_eq!(got, want);
            w += 1;
        }
    }

    #[kani::proof]
    // 10 suffices: the program id is written and compared a word at a time
    // (see `PID_WORD`), so the harness contains no 32-byte memcpy/memcmp
    // loop, every real loop (skip-tail, materialize, 4-word compares) is
    // <= 9 iterations. A naive 32-byte slice `==` here previously forced
    // the bound past 32 and blew up the SAT formula.
    #[kani::unwind(10)]
    fn differential_zero_accounts() {
        check_fused_walk_against_oracle::<0, 4, { frame_len(0) }>();
    }

    // Separate bounded cases let the model checker constant-fold each frame.
    mod differential_one_canonical_account {
        use super::super::proof_fixture::{one_frame, ONE_FRAME_LEN};
        use super::*;

        fn check<const DATA: usize, const IX: usize>() {
            let mut backing = AlignedBuf(const { one_frame(DATA, IX) });
            assert_frame_agreement::<1, 4, ONE_FRAME_LEN>(&mut backing, [u8::MAX], IX);
        }

        // A larger bound requires adding the corresponding proof cases.
        const _: () = assert!(MAX_DL == 8 && MAX_IX == 8);

        macro_rules! case {
            ($name:ident, $ix:literal) => {
                #[kani::proof]
                #[kani::unwind(10)]
                #[kani::solver(kissat)]
                fn $name() {
                    check::<DATA, $ix>();
                }
            };
        }

        macro_rules! lengths {
            ($name:ident, $length:literal) => {
                mod $name {
                    use super::*;
                    const DATA: usize = $length;
                    case!(ix_0, 0);
                    case!(ix_1, 1);
                    case!(ix_2, 2);
                    case!(ix_3, 3);
                    case!(ix_4, 4);
                    case!(ix_5, 5);
                    case!(ix_6, 6);
                    case!(ix_7, 7);
                    case!(ix_8, 8);
                }
            };
        }
        lengths!(data_0, 0);
        lengths!(data_1, 1);
        lengths!(data_2, 2);
        lengths!(data_3, 3);
        lengths!(data_4, 4);
        lengths!(data_5, 5);
        lengths!(data_6, 6);
        lengths!(data_7, 7);
        lengths!(data_8, 8);
    }

    mod differential_two_accounts_symbolic_markers;

    #[kani::proof]
    #[kani::unwind(10)]
    fn account_pair_keeps_canonical_pointers() {
        let first: usize = kani::any();
        kani::assume(first <= MAX_DL);
        let marker = if kani::any::<bool>() {
            0
        } else {
            NON_DUP_MARKER
        };
        let mut frame = AlignedBuf([0u8; frame_len(2)]);
        frame.0[0] = 2;
        frame.0[8] = NON_DUP_MARKER;
        frame.0[8 + 80] = first as u8;
        // A zero-length body has no padding. Lengths one through eight
        // all put the next marker one word further along.
        let second = if first == 0 {
            frame.0[8 + RECORD_MAX - 8] = marker;
            8 + RECORD_MAX - 8
        } else {
            frame.0[8 + RECORD_MAX] = marker;
            8 + RECORD_MAX
        };
        let input = frame.0.as_mut_ptr();
        // SAFETY: the buffer contains two records with a legal
        // second marker. The walk requires no trailing table.
        let [a, b] = unsafe { account_pair::<false>(input, &[]) };
        let first_ptr = input.wrapping_add(8).cast();
        let next = input.wrapping_add(second).cast();
        assert_eq!(a.raw_ptr(), first_ptr);
        assert_eq!(b.raw_ptr(), if marker == 0 { first_ptr } else { next });
    }

    #[kani::proof]
    #[kani::should_panic]
    fn account_pair_rejects_bad_second_marker() {
        let marker: u8 = kani::any();
        kani::assume(marker > 0 && marker < NON_DUP_MARKER);
        let mut frame = AlignedBuf([0u8; 8 + RECORD_MAX + 8]);
        frame.0[8] = NON_DUP_MARKER;
        frame.0[8 + 80] = MAX_DL as u8;
        frame.0[8 + RECORD_MAX] = marker;
        frame.0[0] = 2;
        // SAFETY: the second marker is in bounds. A forward reference must
        // trap without attempting to read a second canonical record.
        unsafe { account_pair::<false>(frame.0.as_mut_ptr(), &[]) };
    }

    mod differential_three_accounts_symbolic_markers;

    mod differential_skip_only_tail_beyond_max;
    pub(super) mod three_account_frames;

    /// `deserialize_accounts_fast` shares the stride but never scans the
    /// tail; its materialized slots must still match the oracle's.
    mod differential_fast_walk_two_accounts {
        use super::super::proof_fixture::bounded_frame;
        use super::*;

        const N: usize = 2;
        const LEN: usize = frame_len(N);
        const _: () = assert!(MAX_DL == 8);

        fn check<const FIRST: usize, const SECOND: usize, const MARKER: u8>() {
            let markers = [u8::MAX, MARKER];
            let mut backing =
                AlignedBuf::<LEN>(const { bounded_frame([u8::MAX, MARKER], [FIRST, SECOND], 0) });
            let oracle = parse_instruction_frame_checked(&backing.0)
                .expect("oracle must accept a well-formed loader frame");

            let base = backing.0.as_ptr() as usize;
            // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
            // state by definition.
            let mut views: [MaybeUninit<AccountView<'_>>; 4] =
                unsafe { MaybeUninit::uninit().assume_init() };
            static EMPTY_IX: [u8; 0] = [];
            let program_id = Address::new_from_array(PID_SENTINEL);
            // SAFETY: same oracle-validated 8-aligned loader-layout buffer
            // contract as `check_fused_walk_against_oracle`; instruction data
            // and program id are supplied out of band per the fast-path
            // contract and are opaque pass-throughs to this walk.
            let (pid, count, ix) = unsafe {
                deserialize_accounts_fast::<4>(
                    backing.0.as_mut_ptr(),
                    &mut views,
                    &EMPTY_IX,
                    &program_id,
                )
            };
            assert_eq!(count, N);
            assert_eq!(ix.len(), 0);
            // Check every byte in chunks that fit the harness's unwind bound.
            for (actual, expected) in pid
                .as_array()
                .chunks_exact(8)
                .zip(PID_SENTINEL.chunks_exact(8))
            {
                assert_eq!(actual, expected);
            }

            let mut s = 0;
            while s < count {
                let canon = resolve_canonical::<N>(&markers, s);
                // SAFETY: slots `0..count` were initialized by the fast walk.
                let got = unsafe { views[s].assume_init_ref() }.raw_ptr() as usize;
                assert_eq!(got - base, oracle.slot_offsets[canon]);
                s += 1;
            }
        }

        macro_rules! second {
            ($name:ident, $length:literal, $marker:expr) => {
                #[kani::proof]
                #[kani::solver(kissat)]
                #[kani::unwind(10)]
                fn $name() {
                    check::<FIRST, $length, { $marker }>();
                }
            };
        }
        macro_rules! first {
            ($name:ident, $length:literal) => {
                mod $name {
                    use super::*;
                    const FIRST: usize = $length;
                    // A duplicate stores no length or payload.
                    second!(duplicate, 0, 0);
                    second!(canonical_0, 0, u8::MAX);
                    second!(canonical_1, 1, u8::MAX);
                    second!(canonical_2, 2, u8::MAX);
                    second!(canonical_3, 3, u8::MAX);
                    second!(canonical_4, 4, u8::MAX);
                    second!(canonical_5, 5, u8::MAX);
                    second!(canonical_6, 6, u8::MAX);
                    second!(canonical_7, 7, u8::MAX);
                    second!(canonical_8, 8, u8::MAX);
                }
            };
        }
        first!(first_0, 0);
        first!(first_1, 1);
        first!(first_2, 2);
        first!(first_3, 3);
        first!(first_4, 4);
        first!(first_5, 5);
        first!(first_6, 6);
        first!(first_7, 7);
        first!(first_8, 8);
    }

    /// `scan_instruction_frame` (the lazy-path scanner, which still uses
    /// pointer `align_offset` internally) must locate the same account
    /// span and instruction tail as the oracle.
    mod differential_scan_frame_two_accounts;

    // ── Family (c): trap-before-OOB on malformed markers ───────────
    //
    // Proof semantics, stated precisely. `#[kani::should_panic]` is
    // EXISTENTIAL on the panic side: a harness verifies iff
    //   (1) at least one path in the assumed input space panics, and
    //   (2) NO path exhibits a non-panic property failure, an
    //       out-of-bounds read/write, an invalid `accounts[]` write, or
    //       an arithmetic overflow is a verification FAILURE, because
    //       those are not panics.
    // Clause (2) holds on EVERY path; clause (1) alone does NOT prove
    // that every malformed marker traps, a hypothetical path that
    // silently *returned* for some malformed marker would still verify.
    // Universal statements are machine-checked only where noted:
    //   * `oracle_rejects_exactly_the_malformed_markers` is assert-based
    //     (no `should_panic`), so it proves the safe oracle rejects
    //     EVERY malformed marker in the symbolic space;
    //   * the `trap_slot_zero_marker_*` sub-harnesses each fix one
    //     CONCRETE marker, making execution deterministic (one path),
    //     so their `should_panic` verdicts are universal for those
    //     specific marker values;
    //   * "the walk traps on every malformed marker it would turn into a
    //     view, on every path" is NOT established by any single harness
    //     here. It follows in combination: family (b) pins the accept
    //     side to the oracle, the oracle harness pins the reject set, the
    //     stride lemma (a) pins the cursor, and structurally the
    //     materializing walk's only non-trapping branch for a non-0xFF
    //     marker is `duplicate_of < slot`, which the harness assumptions
    //     exclude. That final step is a source-level argument, not a
    //     CBMC check. Records past the bound are never viewed; the
    //     skip-only tail crosses them by size alone, and the
    //     `skip_only_tail_crosses_*` harnesses prove it stays in bounds.
    //
    // Exact allocation, the mechanism every trap harness below uses
    // (this is what makes clause (2) sharp): each backing buffer is
    // sized TO THE BYTE of the encoded malformed frame, with no
    // worst-case padding, so a read or write even one byte past the
    // legitimate frame is a CBMC violation instead of slack absorbed by
    // an oversized allocation. The two-slot frame's length depends on
    // the symbolic `data_len` only through u128 alignment: `dl == 0`
    // needs one 8-byte padding step fewer than `dl` in `1..=MAX_DL`,
    // which all encode to the same length (compile-time-checked below).
    // Each two-slot trap harness is therefore split into exactly two
    // size classes, `_dl0` (concrete `dl = 0`) and `_dl_nonzero`
    // (symbolic `dl` in `1..=MAX_DL`), each with an exactly-sized
    // buffer; together they cover the same `0..=MAX_DL` space the
    // padded originals did. The slot-zero frame has no `data_len` at
    // all, so a single exact size covers it.
    //
    // The `trap_frame_layout_is_exact_*` companions prove, assert-based
    // over the SAME symbolic space, that the builder fills each buffer
    // exactly (`end == LEN`) and never panics while doing so; so a
    // `should_panic` trap harness cannot pass vacuously via a builder
    // panic or leave hidden slack.
    //
    // The trap harnesses themselves are deliberately assertion-free: an
    // `assert!` before the call would itself panic on failure and be
    // masked by `should_panic`.

    /// Exact encoded length of the canonical-then-malformed two-slot
    /// trap frame: 8-byte count prefix, canonical record 0 starting at
    /// offset 8 with `data_len = dl`, 8-byte malformed duplicate slot,
    /// 8-byte instruction-data length (zero, no data bytes), 32-byte
    /// program id.
    const fn trap_frame_len(dl: usize) -> usize {
        next_record_offset(8, dl) + 8 + 8 + 32
    }

    /// Two-slot trap frame length for the `dl = 0` size class.
    const TRAP_LEN_DL0: usize = trap_frame_len(0);
    /// Two-slot trap frame length shared by every `dl` in `1..=MAX_DL`
    /// (u128 alignment folds them all to one size).
    const TRAP_LEN_DL_NONZERO: usize = trap_frame_len(1);
    /// Exact encoded length of the one-slot slot-zero trap frame:
    /// count prefix + 8-byte duplicate slot + ix-len prefix + program id.
    const TRAP_LEN_SLOT_ZERO: usize = 8 + 8 + 8 + 32;

    // Compile-time proof that the two size classes are exhaustive over
    // `0..=MAX_DL`: every nonzero `dl` encodes to `TRAP_LEN_DL_NONZERO`
    // and `dl = 0` is strictly its own (smaller) class.
    const _: () = {
        let mut dl = 1;
        while dl <= MAX_DL {
            assert!(trap_frame_len(dl) == TRAP_LEN_DL_NONZERO);
            dl += 1;
        }
        assert!(TRAP_LEN_DL0 < TRAP_LEN_DL_NONZERO);
    };

    /// Build the canonical-then-malformed two-slot trap frame: slot 0 is
    /// canonical with symbolic `data_len` drawn from `dl_min..=dl_max`
    /// (one exact-size class), slot 1 carries a symbolic malformed
    /// marker (`!= 0xFF`, `>= 1`, i.e. self or forward reference at
    /// slot 1). Returns the buffer and the builder's exclusive end
    /// offset; the `trap_frame_layout_is_exact_*` harnesses assert
    /// `end == LEN` over this same symbolic space.
    fn build_two_slot_trap_frame<const LEN: usize>(
        dl_min: usize,
        dl_max: usize,
    ) -> (AlignedBuf<LEN>, usize) {
        let bad: u8 = kani::any();
        kani::assume(bad != u8::MAX && bad as usize >= 1);
        let dl: usize = kani::any();
        kani::assume(dl >= dl_min && dl <= dl_max);

        let mut backing = AlignedBuf::<LEN>([0u8; LEN]);
        let end = write_two_slot_frame(&mut backing.0, dl_min, dl, bad);
        (backing, end)
    }

    /// Build the one-slot slot-zero trap frame whose sole slot carries
    /// `marker` (symbolic or concrete; the caller guarantees it is not
    /// 0xFF, so the slot encodes as an 8-byte duplicate slot).
    fn build_slot_zero_trap_frame(marker: u8) -> (AlignedBuf<TRAP_LEN_SLOT_ZERO>, usize) {
        let mut backing = AlignedBuf::<TRAP_LEN_SLOT_ZERO>([0u8; TRAP_LEN_SLOT_ZERO]);
        let end = write_frame::<1>(&mut backing.0, &[marker], &[0], 0);
        (backing, end)
    }

    // Assert-based (NOT should_panic) exactness companions: over the
    // same symbolic space as the trap harnesses, the builder terminates
    // without panicking and fills the buffer to exactly `LEN` bytes.
    // These close the two vacuity holes of the trap family: a builder
    // panic masked by `should_panic`, and hidden slack past the frame.

    #[kani::proof]
    #[kani::unwind(10)]
    fn trap_frame_layout_is_exact_dl0() {
        let (_backing, end) = build_two_slot_trap_frame::<TRAP_LEN_DL0>(0, 0);
        assert_eq!(end, TRAP_LEN_DL0);
    }

    #[kani::proof]
    #[kani::unwind(10)]
    fn trap_frame_layout_is_exact_dl_nonzero() {
        let (_backing, end) = build_two_slot_trap_frame::<TRAP_LEN_DL_NONZERO>(1, MAX_DL);
        assert_eq!(end, TRAP_LEN_DL_NONZERO);
    }

    #[kani::proof]
    #[kani::unwind(10)]
    fn trap_frame_layout_is_exact_slot_zero() {
        let marker: u8 = kani::any();
        kani::assume(marker != u8::MAX);
        let (_backing, end) = build_slot_zero_trap_frame(marker);
        assert_eq!(end, TRAP_LEN_SLOT_ZERO);
    }

    /// Shared trap body: run `deserialize_accounts::<MAX>` on one
    /// exact-size malformed two-slot frame class. `MAX >= 2` puts the
    /// malformed slot 1 in the materialize range, where it must trap.
    fn trap_deserialize_two_slot<const MAX: usize, const LEN: usize>(dl_min: usize, dl_max: usize) {
        let (mut backing, _end) = build_two_slot_trap_frame::<LEN>(dl_min, dl_max);
        // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
        // state by definition.
        let mut views: [MaybeUninit<AccountView<'_>>; MAX] =
            unsafe { MaybeUninit::uninit().assume_init() };
        // SAFETY: 8-aligned loader-layout buffer sized exactly to the
        // encoded frame (`trap_frame_layout_is_exact_*`); the malformed
        // marker is the condition under test and must trap before any
        // access past the frame end, Kani checks every access on every
        // path of this harness against that exact allocation boundary.
        let _ = unsafe { deserialize_accounts::<MAX>(backing.0.as_mut_ptr(), &mut views) };
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::should_panic]
    fn trap_fires_on_malformed_marker_in_materialize_range_dl0() {
        trap_deserialize_two_slot::<4, TRAP_LEN_DL0>(0, 0);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::should_panic]
    fn trap_fires_on_malformed_marker_in_materialize_range_dl_nonzero() {
        trap_deserialize_two_slot::<4, TRAP_LEN_DL_NONZERO>(1, MAX_DL);
    }

    // MAX = 1 pushes the malformed slot 1 into the skip-only tail. No view
    // is made there, so the walk crosses the 8-byte record whatever its
    // marker names. Assert-based over the whole symbolic marker space and
    // on the exact-size buffer, so a read one byte past the frame fails the
    // proof.

    /// Shared body: the skip-only tail crosses a malformed slot 1 and lands
    /// on the instruction tail.
    fn skip_tail_crosses_two_slot<const LEN: usize>(dl_min: usize, dl_max: usize) {
        let (mut backing, _end) = build_two_slot_trap_frame::<LEN>(dl_min, dl_max);
        let base = backing.0.as_ptr() as usize;
        // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
        // state by definition.
        let mut views: [MaybeUninit<AccountView<'_>>; 1] =
            unsafe { MaybeUninit::uninit().assume_init() };
        // SAFETY: 8-aligned loader-layout buffer sized exactly to the
        // encoded frame (`trap_frame_layout_is_exact_*`).
        let (_, count, ix) =
            unsafe { deserialize_accounts::<1>(backing.0.as_mut_ptr(), &mut views) };
        assert_eq!(count, 1);
        assert_eq!(ix.len(), 0);
        assert_eq!(ix.as_ptr() as usize - base, LEN - 32);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn skip_only_tail_crosses_malformed_marker_dl0() {
        skip_tail_crosses_two_slot::<TRAP_LEN_DL0>(0, 0);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn skip_only_tail_crosses_malformed_marker_dl_nonzero() {
        skip_tail_crosses_two_slot::<TRAP_LEN_DL_NONZERO>(1, MAX_DL);
    }

    /// Shared trap body for `deserialize_accounts_fast` on one
    /// exact-size malformed two-slot frame class.
    fn trap_fast_walk_two_slot<const LEN: usize>(dl_min: usize, dl_max: usize) {
        let (mut backing, _end) = build_two_slot_trap_frame::<LEN>(dl_min, dl_max);
        // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
        // state by definition.
        let mut views: [MaybeUninit<AccountView<'_>>; 4] =
            unsafe { MaybeUninit::uninit().assume_init() };
        static EMPTY_IX: [u8; 0] = [];
        let program_id = Address::new_from_array(PID_SENTINEL);
        // SAFETY: 8-aligned loader-layout buffer sized exactly to the
        // encoded frame, with out-of-band tail per the fast-path
        // contract; the malformed marker is the condition under test and
        // must trap before any access past the frame end, Kani checks
        // every access on every path against that exact allocation
        // boundary.
        let _ = unsafe {
            deserialize_accounts_fast::<4>(
                backing.0.as_mut_ptr(),
                &mut views,
                &EMPTY_IX,
                &program_id,
            )
        };
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::should_panic]
    fn trap_fires_in_fast_walk_dl0() {
        trap_fast_walk_two_slot::<TRAP_LEN_DL0>(0, 0);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::should_panic]
    fn trap_fires_in_fast_walk_dl_nonzero() {
        trap_fast_walk_two_slot::<TRAP_LEN_DL_NONZERO>(1, MAX_DL);
    }

    /// Shared trap body for `scan_instruction_frame` on one exact-size
    /// malformed two-slot frame class.
    fn trap_scan_frame_two_slot<const LEN: usize>(dl_min: usize, dl_max: usize) {
        let (mut backing, _end) = build_two_slot_trap_frame::<LEN>(dl_min, dl_max);
        // SAFETY: 8-aligned loader-layout buffer sized exactly to the
        // encoded frame; the malformed marker is the condition under test
        // and must trap before any access past the frame end, Kani
        // checks every access on every path against that exact
        // allocation boundary.
        let _ = unsafe { scan_instruction_frame(backing.0.as_mut_ptr()) };
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::should_panic]
    fn trap_fires_in_scan_frame_dl0() {
        trap_scan_frame_two_slot::<TRAP_LEN_DL0>(0, 0);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::should_panic]
    fn trap_fires_in_scan_frame_dl_nonzero() {
        trap_scan_frame_two_slot::<TRAP_LEN_DL_NONZERO>(1, MAX_DL);
    }

    /// Shared body for the slot-zero trap harnesses: slot 0 has no
    /// earlier slot, so every non-canonical marker value is malformed
    /// there. Exact-size buffer, no `data_len` dimension at all.
    fn trap_slot_zero(marker: u8) {
        let (mut backing, _end) = build_slot_zero_trap_frame(marker);
        // SAFETY: an array of `MaybeUninit` is valid in the uninitialized
        // state by definition.
        let mut views: [MaybeUninit<AccountView<'_>>; 4] =
            unsafe { MaybeUninit::uninit().assume_init() };
        // SAFETY: 8-aligned loader-layout buffer sized exactly to the
        // encoded frame (`trap_frame_layout_is_exact_slot_zero`); the
        // malformed marker is the condition under test and must trap
        // before any access past the frame end, Kani checks every
        // access on every path against that exact allocation boundary.
        let _ = unsafe { deserialize_accounts::<4>(backing.0.as_mut_ptr(), &mut views) };
    }

    /// Existential over the full symbolic malformed-marker space at
    /// slot 0 (see the family (c) comment for exactly what that means).
    #[kani::proof]
    #[kani::unwind(10)]
    #[kani::should_panic]
    fn trap_fires_on_any_duplicate_marker_at_slot_zero() {
        let bad: u8 = kani::any();
        kani::assume(bad != u8::MAX);
        trap_slot_zero(bad);
    }

    // Per-concrete-value slot-zero sub-harnesses: with every input byte
    // concrete, execution is deterministic, a single path; so each
    // `should_panic` verdict below is UNIVERSAL for that marker value
    // (the walk provably traps on it), not merely existential.

    #[kani::proof]
    #[kani::unwind(10)]
    #[kani::should_panic]
    fn trap_slot_zero_marker_0x00_self_reference() {
        trap_slot_zero(0x00);
    }

    #[kani::proof]
    #[kani::unwind(10)]
    #[kani::should_panic]
    fn trap_slot_zero_marker_0x01_forward_reference() {
        trap_slot_zero(0x01);
    }

    #[kani::proof]
    #[kani::unwind(10)]
    #[kani::should_panic]
    fn trap_slot_zero_marker_0xfe_max_forward_reference() {
        trap_slot_zero(0xFE);
    }

    /// Oracle side of the rejection story, and the only harness in this
    /// module that machine-checks a UNIVERSAL rejection property: it is
    /// assert-based (no `should_panic`), so over *fully* symbolic
    /// markers for a two-slot frame it proves the safe parser accepts
    /// iff both markers are well-formed, and every rejection is
    /// precisely `MalformedDuplicateMarker`, on every path. Combined
    /// with family (b) (well-formed => both parsers accept, outputs
    /// equal) and the family (c) trap harnesses (existential trap
    /// reachability + no memory-safety failure on any assumed path,
    /// against exact-size buffers), this supports; but note, per the
    /// family (c) comment, does not single-handedly machine-check,
    /// "both reject exactly the same inputs" for the marker dimension.
    mod oracle_rejects_exactly_the_malformed_markers;
}

#[cfg(test)]
mod loader_count_tests {
    #[test]
    fn table_offset_matches_the_aligned_loader_for_every_padding_length() {
        #[repr(align(8))]
        struct Frame([u8; 128]);
        for width in 0..32usize {
            let mut frame = Frame([0; 128]);
            // Zero accounts. The next word is the instruction length,
            // followed by its bytes, the program ID and table padding.
            frame.0[8..16].copy_from_slice(&(width as u64).to_le_bytes());
            let data = &frame.0[16..16 + width];
            // SAFETY: the aligned frame above contains a complete instruction
            // and a zero-entry pointer table following its program ID.
            unsafe {
                assert_eq!(
                    super::aligned_account_table(data),
                    super::account_table(data)
                );
            }
        }
    }

    /// The count-exact entrypoint compares this word with the arm's bound
    /// before walking; it is the loader's first eight bytes, little-endian.
    #[test]
    fn reads_the_leading_count_word() {
        let mut input = [0u8; 16];
        input[0..8].copy_from_slice(&5u64.to_le_bytes());
        // SAFETY: `input` holds the count word and eight more readable bytes.
        assert_eq!(unsafe { super::loader_account_count(input.as_ptr()) }, 5);
        input[0..8].copy_from_slice(&0u64.to_le_bytes());
        // SAFETY: as above.
        assert_eq!(unsafe { super::loader_account_count(input.as_ptr()) }, 0);
    }
}
