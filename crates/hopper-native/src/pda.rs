//! PDA (Program Derived Address) helpers.
//!
//! Direct syscall-based PDA creation and derivation. No external dependencies.

use crate::account_view::AccountView;
use crate::address::{Address, MAX_SEEDS, MAX_SEED_LEN};
use crate::error::ProgramError;

#[cfg(target_os = "solana")]
const CURVE25519_EDWARDS: u64 = 0;
#[cfg(target_os = "solana")]
const PDA_MARKER_BYTES: &[u8; 21] = crate::address::PDA_MARKER;

/// The PDA hash of `seeds` (every seed the caller passes, a bump included
/// if there is one), `program_id`, and the marker. Off chain and in
/// `const` evaluation; on chain the same bytes go through `sol_sha256`.
const fn pda_hash(seeds: &[&[u8]], bump: Option<u8>, program_id: &Address) -> [u8; 32] {
    let mut hasher = crate::sha256::ConstSha256::new();
    let mut i = 0;
    while i < seeds.len() {
        hasher = hasher.update(seeds[i]);
        i += 1;
    }
    if let Some(bump) = bump {
        hasher = hasher.update(&[bump]);
    }
    hasher
        .update(program_id.as_array())
        .update(crate::address::PDA_MARKER)
        .finalize()
}

/// The canonical program-derived address of `seeds` under `program_id`
/// and its bump, found at compile time.
///
/// This is `find_program_address` as a `const fn`: bumps 255 down to 0,
/// the first whose hash is not a point of the ed25519 curve. The seeds
/// may be any `const` expressions (a declared program id, another
/// constant address), not only literals. A program that knows its seeds
/// at build time pays nothing on chain for the search and stores no bump:
///
/// ```ignore
/// const CONFIG: (Address, u8) = find_program_address_const(&[b"config"], &crate::ID);
/// ```
///
/// Panics (a compile error in a `const`) on 16 or more seeds, a seed
/// longer than 32 bytes, or when no bump yields an address off the curve.
pub const fn find_program_address_const(seeds: &[&[u8]], program_id: &Address) -> (Address, u8) {
    assert!(
        seeds.len() < MAX_SEEDS,
        "a PDA takes at most 15 seeds plus its bump"
    );
    let mut i = 0;
    while i < seeds.len() {
        assert!(
            seeds[i].len() <= MAX_SEED_LEN,
            "a PDA seed is at most 32 bytes"
        );
        i += 1;
    }
    let mut bump = u8::MAX;
    loop {
        let hash = pda_hash(seeds, Some(bump), program_id);
        if !crate::curve25519::is_on_curve(&hash) {
            return (Address::new_from_array(hash), bump);
        }
        assert!(bump != 0, "no bump yields an address off the curve");
        bump -= 1;
    }
}

/// SHA-based paths must accept exactly the seed domain that the PDA signing
/// syscall accepts. A helper which appends a bump reserves one of the 16 slots.
#[inline(always)]
fn validate_seeds(seeds: &[&[u8]], max_count: usize) -> Result<(), ProgramError> {
    if seeds.len() > max_count || seeds.iter().any(|seed| seed.len() > MAX_SEED_LEN) {
        return Err(ProgramError::InvalidSeeds);
    }
    Ok(())
}

/// Create a program-derived address from seeds and a program ID.
///
/// Returns `Err(InvalidSeeds)` if the derived address falls on the
/// ed25519 curve (not a valid PDA), or if more than [`MAX_SEEDS`] seeds
/// are supplied (matching upstream `Pubkey::create_program_address`
/// semantics, never silently truncating the seed set).
#[inline(always)]
pub fn create_program_address(
    seeds: &[&[u8]],
    program_id: &Address,
) -> Result<Address, ProgramError> {
    validate_seeds(seeds, MAX_SEEDS)?;
    #[cfg(target_os = "solana")]
    {
        // The syscall reads `seeds.len()` (ptr, len) pairs of 8-byte words,
        // which is exactly the in-memory shape of a `&[&[u8]]` on the SBF
        // target (the same layout the Solana SDK and pinocchio hand over).
        // Passing the slice directly replaces the zero-filled 256-byte
        // staging buffer and repack loop the wrapper used to run before
        // every derivation; measured 2026-09-21 on the framework-comparison
        // counter at ~70 CU per call above the syscall's own charge.
        const _: () = assert!(core::mem::size_of::<&[u8]>() == 16);
        // Uninitialized: the syscall writes all 32 bytes on success, and
        // zero-filling first cost four stores it then overwrote.
        let mut result = core::mem::MaybeUninit::<Address>::uninit();
        // SAFETY: `seeds` is a live `&[&[u8]]` whose SBF layout is the
        // (pointer, length) array the syscall reads (the size is asserted
        // above); `program_id` is 32 readable bytes and `result` 32 writable
        // ones.
        let rc = unsafe {
            crate::syscalls::sol_create_program_address(
                seeds.as_ptr() as *const u8,
                seeds.len() as u64,
                program_id.as_array().as_ptr(),
                result.as_mut_ptr() as *mut u8,
            )
        };
        if rc == 0 {
            // SAFETY: a zero return means the syscall wrote the whole
            // address, and every byte pattern is a valid `Address`.
            Ok(unsafe { result.assume_init() })
        } else {
            Err(ProgramError::InvalidSeeds)
        }
    }
    #[cfg(not(target_os = "solana"))]
    {
        // Off chain: the same hash and the same curve rejection the
        // syscall applies.
        let hash = pda_hash(seeds, None, program_id);
        if crate::curve25519::is_on_curve(&hash) {
            Err(ProgramError::InvalidSeeds)
        } else {
            Ok(Address::new_from_array(hash))
        }
    }
}

/// Whether `expected` is the address `seeds` derive under `program_id`,
/// by the same derivation as [`create_program_address`], which refuses an
/// address on the curve.
///
/// On chain the derived address is compared where the syscall wrote it.
/// Returning it first, as `create_program_address` does, made the caller
/// copy all 32 bytes to a second place before the comparison: 88 bytes of
/// every program that creates an account at a derived address, measured
/// 2026-12-13.
#[inline(always)]
pub fn verify_program_address_checked(
    seeds: &[&[u8]],
    program_id: &Address,
    expected: &Address,
) -> Result<(), ProgramError> {
    #[cfg(target_os = "solana")]
    {
        validate_seeds(seeds, MAX_SEEDS)?;
        let mut derived = core::mem::MaybeUninit::<Address>::uninit();
        // SAFETY: the contract `create_program_address` relies on. `seeds`
        // has the (pointer, length) layout the syscall reads, `program_id`
        // is 32 readable bytes and `derived` 32 writable ones.
        let rc = unsafe {
            crate::syscalls::sol_create_program_address(
                seeds.as_ptr() as *const u8,
                seeds.len() as u64,
                program_id.as_array().as_ptr(),
                derived.as_mut_ptr() as *mut u8,
            )
        };
        // SAFETY: a zero return means the syscall wrote the whole address,
        // and the reference is only formed on that branch.
        if rc == 0 && crate::address::address_eq(unsafe { derived.assume_init_ref() }, expected) {
            Ok(())
        } else {
            Err(ProgramError::InvalidSeeds)
        }
    }
    #[cfg(not(target_os = "solana"))]
    {
        match create_program_address(seeds, program_id) {
            Ok(derived) if derived == *expected => Ok(()),
            _ => Err(ProgramError::InvalidSeeds),
        }
    }
}

/// Find a program-derived address and its bump seed.
///
/// Iterates bump seeds 255..=0 until a valid PDA is found.
///
/// # Panics
///
/// Panics if no viable bump exists, 16 or more base seeds are supplied,
/// or a seed exceeds 32 bytes. The bump occupies the final seed slot,
/// matching upstream `Pubkey::find_program_address` semantics.
/// Silently returning a placeholder here would hand callers the all-zero
/// address, the System Program, as if it were their PDA. Use
/// [`based_try_find_program_address`] for the fallible variant.
///
/// `#[inline(always)]` is deliberate: outlining the sibling
/// `verify_pda_sha256_loop` was measured on 2026-07-09 at only −88 bytes
/// of release `.text` for +44..+73 CU on every benched vault row, the
/// call boundary defeats LLVM's per-call-site specialization of the seed
/// staging and bump loop. The size answer to PDA duplication is
/// `bump = stored` (one hash, no search), not outlining the search.
#[inline(always)]
pub fn find_program_address(seeds: &[&[u8]], program_id: &Address) -> (Address, u8) {
    match based_try_find_program_address(seeds, program_id) {
        Ok(found) => found,
        Err(_) => panic!("hopper: unable to find a viable program address bump seed"),
    }
}

/// The program-derived address for `seeds` and `bump` under `program_id`,
/// computed with the const SHA-256 so it can be evaluated at compile time.
///
/// This is the hash half of `create_program_address` (seeds, bump, program
/// id, the `ProgramDerivedAddress` marker) without the curve rejection, so
/// callers must pass the canonical bump their client obtained from
/// `find_program_address`; a bump the runtime would skip because its hash
/// lands on the ed25519 curve is not detected here. Static seeds hashed
/// once at compile time turn a runtime PDA check into a 32-byte compare.
/// Panics on 16 or more base seeds or a seed longer than 32 bytes. The bump
/// occupies one of the runtime's 16 seed slots. In a const expression the
/// refusal is a compilation error.
pub const fn program_address_const(seeds: &[&[u8]], bump: u8, program_id: &Address) -> Address {
    assert!(
        seeds.len() < MAX_SEEDS,
        "a PDA takes at most 15 seeds plus its bump"
    );
    let mut hasher = crate::sha256::ConstSha256::new();
    let mut i = 0;
    while i < seeds.len() {
        assert!(
            seeds[i].len() <= crate::address::MAX_SEED_LEN,
            "a PDA seed is at most 32 bytes"
        );
        hasher = hasher.update(seeds[i]);
        i += 1;
    }
    let hash = hasher
        .update(&[bump])
        .update(program_id.as_array())
        .update(crate::address::PDA_MARKER)
        .finalize();
    Address::new_from_array(hash)
}

/// Verify that an expected address matches the PDA hash for the provided seeds.
///
/// The seeds slice must already include the bump byte.
/// This checks hash equality only. It does not establish curve membership,
/// canonicality, account ownership, or an account's initialization history.
#[inline(always)]
pub fn verify_program_address(
    seeds: &[&[u8]],
    program_id: &Address,
    expected: &Address,
) -> Result<(), ProgramError> {
    verify_program_address_impl::<false>(seeds, program_id, expected)
}

/// Same hash and seed validation as `verify_program_address`. A caller
/// that just compared the program ID word by word can reuse the loads.
#[doc(hidden)]
#[inline(always)]
pub fn verify_program_address_after_owner(
    seeds: &[&[u8]],
    program_id: &Address,
    expected: &Address,
) -> Result<(), ProgramError> {
    verify_program_address_impl::<true>(seeds, program_id, expected)
}

#[inline(always)]
fn verify_program_address_impl<const AFTER_OWNER: bool>(
    seeds: &[&[u8]],
    program_id: &Address,
    expected: &Address,
) -> Result<(), ProgramError> {
    validate_seeds(seeds, MAX_SEEDS)?;

    #[cfg(target_os = "solana")]
    {
        if let Some((&[bump], base)) = seeds.split_last() {
            let mut suffix = [0u8; 33];
            suffix[0] = *bump;
            if AFTER_OWNER {
                // Match the four word reads used by address_eq so an inlined
                // owner guard can supply these values without another ID load.
                let (words, _) = program_id.as_array().as_chunks::<8>();
                let (slots, _) = suffix[1..].as_chunks_mut::<8>();
                for (slot, word) in slots.iter_mut().zip(words) {
                    *slot = *word;
                }
            } else {
                suffix[1..].copy_from_slice(program_id.as_ref());
            }
            check_pda_digest(base, &suffix, expected)
        } else {
            check_pda_digest(seeds, program_id.as_ref(), expected)
        }
    }
    #[cfg(not(target_os = "solana"))]
    {
        if pda_hash(seeds, None, program_id) == *expected.as_array() {
            Ok(())
        } else {
            Err(ProgramError::InvalidSeeds)
        }
    }
}

/// Hash the caller-validated seed slices followed by the fixed suffix and marker.
#[cfg(target_os = "solana")]
#[inline(always)]
fn check_pda_digest(
    seeds: &[&[u8]],
    suffix: &[u8],
    expected: &Address,
) -> Result<(), ProgramError> {
    let mut inputs = [core::mem::MaybeUninit::<&[u8]>::uninit(); MAX_SEEDS + 2];
    for (entry, seed) in inputs.iter_mut().zip(seeds) {
        entry.write(seed);
    }
    let count = seeds.len();
    inputs[count].write(suffix);
    inputs[count + 1].write(PDA_MARKER_BYTES);
    let mut digest = core::mem::MaybeUninit::<Address>::uninit();
    // SAFETY: the first count + 2 initialized descriptors and their bytes remain live until
    // the syscall returns. Address is transparent over its 32 digest bytes.
    unsafe {
        crate::syscalls::sol_sha256(
            inputs.as_ptr().cast(),
            (count + 2) as u64,
            digest.as_mut_ptr().cast(),
        );
    }
    // SAFETY: sol_sha256 initialized the whole output before returning.
    if unsafe { digest.assume_init_ref() } == expected {
        Ok(())
    } else {
        Err(ProgramError::InvalidSeeds)
    }
}

/// Find a valid PDA by hashing seeds directly and checking curve validity.
///
/// This avoids the `sol_try_find_program_address` syscall and substantially
/// reduces the per-attempt CU cost on SBF.
#[inline(always)]
pub fn based_try_find_program_address(
    seeds: &[&[u8]],
    program_id: &Address,
) -> Result<(Address, u8), ProgramError> {
    validate_seeds(seeds, MAX_SEEDS - 1)?;

    first_viable_bump(seeds, -1, program_id).ok_or(ProgramError::InvalidSeeds)
}

/// Refuse `bump` unless it is the canonical bump of `seeds`: the highest
/// one that derives an address.
///
/// `seeds` are the seeds without the bump. The caller shows by other means
/// that `bump` itself derives a valid address; at creation the System
/// program's signature check does. What is left to show is that no higher
/// bump derives one. For a bump of 255, which about half of all seed sets
/// have, that is nothing. Otherwise it is one hash and one curve test for
/// each bump from 255 down to `bump + 1`, and on average one such bump.
///
/// A creation that stores the bump it was given accepts any off-curve bump
/// unless this runs, and then one set of seeds has an account at up to 128
/// addresses.
#[inline(always)]
pub fn require_canonical_bump(
    seeds: &[&[u8]],
    bump: u8,
    program_id: &Address,
) -> Result<(), ProgramError> {
    if bump == u8::MAX {
        return Ok(());
    }
    validate_seeds(seeds, MAX_SEEDS - 1)?;
    if first_viable_bump(seeds, i64::from(bump), program_id).is_some() {
        return Err(ProgramError::InvalidSeeds);
    }
    Ok(())
}

/// Search candidates strictly above `above`; -1 includes bump zero. Both callers
/// validate the original Solana seed count and each seed's length first.
#[inline(always)]
fn first_viable_bump(seeds: &[&[u8]], above: i64, program_id: &Address) -> Option<(Address, u8)> {
    #[cfg(target_os = "solana")]
    {
        use core::mem::MaybeUninit;

        // The candidate changes between synchronous hash calls. Keep its input
        // descriptor stable and point the others at their original bytes.
        #[derive(Clone, Copy)]
        #[repr(C)]
        struct HashInput {
            bytes: *const u8,
            len: u64,
        }
        const _: () = assert!(core::mem::size_of::<HashInput>() == 16);
        #[repr(C)]
        struct BumpAndProgram {
            bump: core::cell::Cell<u8>,
            program: [u8; 32],
        }
        const _: () = assert!(core::mem::size_of::<BumpAndProgram>() == 33);
        let suffix = BumpAndProgram {
            bump: core::cell::Cell::new(0),
            program: *program_id.as_array(),
        };
        let mut inputs = [MaybeUninit::<HashInput>::uninit(); MAX_SEEDS + 2];
        for (entry, seed) in inputs.iter_mut().zip(seeds) {
            entry.write(HashInput {
                bytes: seed.as_ptr(),
                len: seed.len() as u64,
            });
        }
        inputs[seeds.len()].write(HashInput {
            bytes: core::ptr::from_ref(&suffix).cast(),
            len: 33,
        });
        inputs[seeds.len() + 1].write(HashInput {
            bytes: PDA_MARKER_BYTES.as_ptr(),
            len: PDA_MARKER_BYTES.len() as u64,
        });

        let mut hash = MaybeUninit::<[u8; 32]>::uninit();
        let mut candidate = i64::from(u8::MAX);
        while candidate > above {
            suffix.bump.set(candidate as u8);
            // SAFETY: the first seeds.len() + 2 C-layout descriptors point at
            // live, initialized bytes. The syscall reads them synchronously
            // and writes the entire 32-byte digest before returning.
            unsafe {
                crate::syscalls::sol_sha256(
                    inputs.as_ptr().cast(),
                    (seeds.len() + 2) as u64,
                    hash.as_mut_ptr().cast(),
                );
            }
            // SAFETY: the hash syscall initialized exactly the 32 bytes the
            // curve syscall reads. Its result pointer is unused by this syscall.
            let off_curve = unsafe {
                crate::syscalls::sol_curve_validate_point(
                    CURVE25519_EDWARDS,
                    hash.as_ptr().cast(),
                    core::ptr::null_mut(),
                )
            } != 0;
            if off_curve {
                // SAFETY: sol_sha256 wrote the whole digest on this iteration.
                return Some((
                    Address::new_from_array(unsafe { hash.assume_init() }),
                    candidate as u8,
                ));
            }
            candidate -= 1;
        }
        None
    }
    #[cfg(not(target_os = "solana"))]
    {
        for candidate in ((above + 1)..=i64::from(u8::MAX)).rev() {
            let hash = pda_hash(seeds, Some(candidate as u8), program_id);
            if !crate::curve25519::is_on_curve(&hash) {
                return Some((Address::new_from_array(hash), candidate as u8));
            }
        }
        None
    }
}

/// Verify that an account's address matches a PDA derived from the given seeds.
///
/// Returns `Ok(())` if the account address matches the derived PDA,
/// or `Err(InvalidSeeds)` if it does not.
#[inline(always)]
pub fn verify_pda(
    account: &AccountView<'_>,
    seeds: &[&[u8]],
    program_id: &Address,
) -> Result<(), ProgramError> {
    let expected = create_program_address(seeds, program_id)?;
    if account.address() == &expected {
        Ok(())
    } else {
        Err(ProgramError::InvalidSeeds)
    }
}

/// Verify a PDA with an explicit bump seed appended to the seeds.
///
/// Appends `&[bump]` to the end of the seed list before verifying via
/// SHA-256 (~200 CU). This is substantially cheaper than the syscall-based
/// `create_program_address` approach (~1500 CU).
///
/// Returns `Err(InvalidSeeds)` for 16 or more base seeds or a seed longer
/// than 32 bytes. The bump counts toward the 16-seed runtime limit.
///
/// # Bump canonicalization
///
/// `bump` must be the **canonical** bump for these seeds, the one
/// `find_program_address` returns and the program stored at init. Passing
/// an attacker-supplied bump (e.g. straight from instruction data) lets
/// multiple addresses verify for the same logical seed set, the classic
/// bump-canonicalization vulnerability. Prefer
/// [`verify_pda_from_stored_bump`], which reads the bump the account
/// itself recorded.
#[inline]
pub fn verify_pda_with_bump(
    account: &AccountView<'_>,
    seeds: &[&[u8]],
    bump: u8,
    program_id: &Address,
) -> Result<(), ProgramError> {
    validate_seeds(seeds, MAX_SEEDS - 1)?;
    // Build a seed list with the bump appended.
    // Stack-allocated: at most 15 base seeds plus the bump.
    let mut full_seeds: [&[u8]; MAX_SEEDS] = [&[]; MAX_SEEDS];
    let num = seeds.len();
    let mut i = 0;
    while i < num {
        full_seeds[i] = seeds[i];
        i += 1;
    }
    let bump_bytes = [bump];
    full_seeds[num] = &bump_bytes;

    verify_program_address(&full_seeds[..num + 1], program_id, account.address())
}

/// Verify that an address matches a PDA derived from the given seeds.
///
/// Unlike `verify_pda` which takes an `AccountView`, this accepts a raw
/// `Address` reference directly. Useful when validating addresses outside
/// of the account parsing flow (e.g. instruction data, cross-program reads).
///
/// The seeds slice must already include the bump byte (like
/// `verify_program_address`). Uses SHA-256 verify-only path (~200 CU)
/// instead of the full `find_program_address` (~1500 CU).
///
/// The included bump must be the **canonical** one for the seed set (see
/// [`verify_pda_with_bump`]'s bump-canonicalization note): verifying with
/// an attacker-supplied bump lets multiple addresses pass for the same
/// logical seeds.
///
/// Returns `Ok(())` if the address matches the derived PDA,
/// or `Err(InvalidSeeds)` if it does not.
#[inline]
pub fn verify_pda_strict(
    expected: &Address,
    seeds: &[&[u8]],
    program_id: &Address,
) -> Result<(), ProgramError> {
    verify_program_address(seeds, program_id, expected)
}

/// Find the bump seed for a known PDA address, skipping curve validation.
///
/// This is a hash-match search, not canonical derivation or an off-curve
/// proof. Mere presence in a transaction or existence on chain does not
/// establish either property. The caller must establish the required PDA
/// provenance separately. Use [`based_try_find_program_address`] and compare
/// its result when a canonical address is required.
///
/// Returns the bump seed, or `Err(InvalidSeeds)` if no bump produces a match.
#[inline(always)]
pub fn find_bump_for_address(
    seeds: &[&[u8]],
    program_id: &Address,
    expected: &Address,
) -> Result<u8, ProgramError> {
    validate_seeds(seeds, MAX_SEEDS - 1)?;

    #[cfg(target_os = "solana")]
    {
        let n = seeds.len();
        let mut slices = core::mem::MaybeUninit::<[&[u8]; MAX_SEEDS + 2]>::uninit();
        let slice_ptr = slices.as_mut_ptr() as *mut &[u8];

        let mut i = 0;
        while i < n {
            // SAFETY: `validate_seeds` bounded `n`, so every index written is
            // inside the `MAX_SEEDS + 2` descriptor array; `write`
            // initializes a slot without reading the uninitialized memory it
            // replaces.
            unsafe { slice_ptr.add(i).write(seeds[i]) };
            i += 1;
        }
        // SAFETY: `validate_seeds` bounded `n`, so every index written is
        // inside the `MAX_SEEDS + 2` descriptor array; `write` initializes a
        // slot without reading the uninitialized memory it replaces.
        unsafe {
            slice_ptr.add(n + 1).write(program_id.as_ref());
            slice_ptr.add(n + 2).write(PDA_MARKER_BYTES.as_slice());
        }

        let mut hash = core::mem::MaybeUninit::<[u8; 32]>::uninit();
        let mut bump: u64 = u8::MAX as u64;

        loop {
            let bump_seed = [bump as u8];
            // SAFETY: n <= MAX_SEEDS - 1. Install this iteration's immutable
            // seed before constructing the initialized prefix. No shared
            // seed reference is reused after its backing byte changes.
            unsafe {
                slice_ptr
                    .add(n)
                    .write(core::slice::from_raw_parts(bump_seed.as_ptr(), 1))
            };
            let input = unsafe { core::slice::from_raw_parts(slice_ptr, n + 3) };

            // SAFETY: All descriptors and input bytes remain live through the
            // synchronous call, which fills the 32-byte hash output.
            unsafe {
                crate::syscalls::sol_sha256(
                    input as *const _ as *const u8,
                    input.len() as u64,
                    hash.as_mut_ptr() as *mut u8,
                );
            }

            // Address-match shortcut: skip curve check entirely.
            // Matching this address does not establish canonicality or
            // curve membership; those are separate caller obligations.
            // SAFETY: `sol_sha256` wrote all 32 bytes of `hash` in this
            // iteration, and `Address` is `#[repr(transparent)]` over `[u8;
            // 32]`.
            let derived = unsafe { &*(hash.as_ptr() as *const Address) };
            if derived == expected {
                return Ok(bump as u8);
            }

            if bump == 0 {
                break;
            }
            bump -= 1;
        }

        Err(ProgramError::InvalidSeeds)
    }
    #[cfg(not(target_os = "solana"))]
    {
        // The same hash-match search as on chain: no curve check.
        let mut bump = u8::MAX;
        loop {
            if pda_hash(seeds, Some(bump), program_id) == *expected.as_array() {
                return Ok(bump);
            }
            if bump == 0 {
                return Err(ProgramError::InvalidSeeds);
            }
            bump -= 1;
        }
    }
}

/// Read the bump byte directly from account data at a known offset.
///
/// Used with `BUMP_OFFSET` from `hopper_layout!` types to read the stored
/// bump without any derivation. Combined with `verify_program_address`,
/// the total PDA verification cost is ~200 CU vs ~1500 CU for
/// `find_program_address`.
///
/// Returns `Err(AccountDataTooSmall)` if the account data is shorter than
/// `bump_offset + 1`.
#[inline(always)]
pub fn read_bump_from_account(
    account: &AccountView<'_>,
    bump_offset: usize,
) -> Result<u8, ProgramError> {
    let data = account.try_borrow()?;
    if data.len() <= bump_offset {
        return Err(ProgramError::AccountDataTooSmall);
    }
    Ok(data[bump_offset])
}

/// Verify a PDA using the bump stored in account data (cheapest path).
///
/// Reads the bump at `bump_offset`, appends it to seeds, then uses
/// SHA-256 verify-only. Total cost: ~200 CU vs ~1500 CU.
///
/// This is the optimal PDA verification path and should be the default
/// for Hopper programs that store bumps in their account layout.
#[inline]
pub fn verify_pda_from_stored_bump(
    account: &AccountView<'_>,
    seeds: &[&[u8]],
    bump_offset: usize,
    program_id: &Address,
) -> Result<(), ProgramError> {
    validate_seeds(seeds, MAX_SEEDS - 1)?;
    let bump = read_bump_from_account(account, bump_offset)?;

    let mut full_seeds: [&[u8]; MAX_SEEDS] = [&[]; MAX_SEEDS];
    let num = seeds.len();
    let mut i = 0;
    while i < num {
        full_seeds[i] = seeds[i];
        i += 1;
    }
    let bump_bytes = [bump];
    full_seeds[num] = &bump_bytes;

    verify_program_address(&full_seeds[..num + 1], program_id, account.address())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn const_pda_accepts_fifteen_base_seeds() {
        let id = Address::new_from_array([91; 32]);
        let fifteen: [&[u8]; 15] = [&[]; 15];
        assert_eq!(
            program_address_const(&fifteen, 255, &id),
            program_address_const(&[], 255, &id)
        );
    }

    #[test]
    #[should_panic(expected = "at most 15 seeds plus its bump")]
    fn const_pda_reserves_the_bump_slot() {
        let seeds: [&[u8]; 16] = [&[]; 16];
        program_address_const(&seeds, 255, &Address::new_from_array([91; 32]));
    }

    #[test]
    #[should_panic(expected = "at most 32 bytes")]
    fn const_pda_rejects_oversized_seeds() {
        program_address_const(&[&[0; 33]], 255, &Address::new_from_array([91; 32]));
    }

    #[test]
    fn the_checked_verify_accepts_only_the_derived_off_curve_address() {
        let id = Address::new_from_array([91; 32]);
        let seed: &[u8] = b"ledger";
        let (address, bump) = find_program_address(&[seed], &id);
        let bump = [bump];
        assert_eq!(
            verify_program_address_checked(&[seed, &bump], &id, &address),
            Ok(())
        );
        // Any other address, and any other program.
        let other = Address::new_from_array([7; 32]);
        assert_eq!(
            verify_program_address_checked(&[seed, &bump], &id, &other),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            verify_program_address_checked(&[seed, &bump], &other, &address),
            Err(ProgramError::InvalidSeeds)
        );
        // A bump whose hash lands on the curve derives nothing, so even
        // that hash is refused.
        let on_curve = (0..=u8::MAX)
            .rev()
            .find(|candidate| create_program_address(&[seed, &[*candidate]], &id).is_err())
            .expect("some bump of this seed is on the curve");
        let hash = Address::new_from_array(pda_hash(&[seed, &[on_curve]], None, &id));
        assert_eq!(
            verify_program_address_checked(&[seed, &[on_curve]], &id, &hash),
            Err(ProgramError::InvalidSeeds)
        );
        // More seeds than an address takes.
        let many: [&[u8]; MAX_SEEDS + 1] = [&[]; MAX_SEEDS + 1];
        assert_eq!(
            verify_program_address_checked(&many, &id, &address),
            Err(ProgramError::InvalidSeeds)
        );
    }
}
