//! Rent-exemption helpers.
//!
//! Solana's rent model charges accounts for storage on a per-byte-year
//! basis. An account that holds at least
//! `(data_len + ACCOUNT_STORAGE_OVERHEAD) * LAMPORTS_PER_BYTE_YEAR *
//! EXEMPTION_THRESHOLD` lamports is *rent-exempt* and never loses
//! balance to rent collection.
//!
//! This module exposes two things:
//!
//! 1. [`minimum_balance`] - a pure snapshot calculation using the launch-era
//!    constants (`lamports_per_byte_year = 3480`, `exemption_threshold = 2
//!    years`, `account_storage_overhead = 128 bytes`). It is useful for host
//!    tests and fixed-config calculations, but is not authoritative after an
//!    on-chain rent reprice.
//!
//! 2. [`check_rent_exempt`] - the runtime guard backing the
//!    `#[account(rent_exempt = enforce)]` field keyword emitted by
//!    `#[hopper::context]`. Compares `account.lamports()` to the live Rent
//!    sysvar minimum and returns
//!    `ProgramError::AccountNotRentExempt` (a builtin variant mapping
//!    to Solana's canonical code) on failure.
//!
//! The enforcement path deliberately reads `sol_get_rent_sysvar`. Rent is a
//! runtime-owned parameter, so a safety gate must fail closed if that read
//! fails rather than accepting an account against stale constants.

use crate::account::AccountView;
use crate::error::ProgramError;
use crate::ProgramResult;

/// Lamports charged per byte of account storage per year.
///
/// Launch-era snapshot. SIMD-0194 moved the full effective price into the
/// first Rent-sysvar field, and SIMD-0437 began repricing it in September
/// 2026. Runtime decisions must use [`minimum_balance_live`].
pub const LAMPORTS_PER_BYTE_YEAR: u64 = 3_480;

/// Years of rent an account must prepay to be exempt.
///
/// Launch-era snapshot. SIMD-0194 deprecated the threshold and changed its
/// live wire marker to `1.0`; this constant exists only for the paired legacy
/// calculation below.
pub const EXEMPTION_THRESHOLD_YEARS: u64 = 2;

/// Fixed per-account storage overhead the cluster charges on top of
/// user data. 128 bytes (header + metadata).
pub const ACCOUNT_STORAGE_OVERHEAD: u64 = 128;

/// Minimum lamport balance for an account with `data_len` bytes of data under
/// Solana's launch-era rent snapshot.
///
/// `(data_len + 128) * 3480 * 2` - constant-folded at the call site
/// when `data_len` is a `const`.
#[inline]
pub const fn minimum_balance(data_len: usize) -> u64 {
    (data_len as u64 + ACCOUNT_STORAGE_OVERHEAD)
        * LAMPORTS_PER_BYTE_YEAR
        * EXEMPTION_THRESHOLD_YEARS
}

/// Rent-exempt minimum read from the **live** Rent sysvar on-chain.
/// Host tests use the compile-time snapshot because no runtime sysvar exists.
///
/// Use this for value-bearing decisions, funding a new account, the
/// realloc top-up; so that if the cluster ever re-governs the rent
/// parameters, Hopper charges the live amount rather than a stale
/// hard-coded one. An on-chain sysvar read failure is returned to the caller;
/// value-bearing checks must not silently fall back to stale constants.
#[inline]
pub fn minimum_balance_live(data_len: usize) -> Result<u64, ProgramError> {
    #[cfg(target_os = "solana")]
    {
        Ok(live_rent()?.minimum_balance(data_len))
    }
    #[cfg(not(target_os = "solana"))]
    {
        Ok(minimum_balance(data_len))
    }
}

/// [`minimum_balance_live`] for an instruction that asks once.
///
/// Reads the Rent sysvar and keeps nothing. The cache behind
/// `minimum_balance_live` pays for itself from the second read on; an
/// instruction that creates one account and does nothing else with rent
/// only pays for filling it. `#[derive(Accounts)]` calls this from `init`
/// when the context has no other field that needs the rent.
#[inline]
pub fn minimum_balance_once(data_len: usize) -> Result<u64, ProgramError> {
    #[cfg(target_os = "solana")]
    {
        Ok(hopper_native::sysvar::get_rent()?.minimum_balance(data_len))
    }
    #[cfg(not(target_os = "solana"))]
    {
        Ok(minimum_balance(data_len))
    }
}

/// The rent `added` more bytes of account data cost, read once and kept
/// nowhere. The storage overhead every account pays is not part of it.
#[inline(always)]
pub fn added_rent_once(added: usize) -> Result<u64, ProgramError> {
    #[cfg(target_os = "solana")]
    {
        let rent = hopper_native::sysvar::get_rent()?;
        let product = (added as u64).wrapping_mul(rent.lamports_per_byte_year);
        Ok(scale_once(product, rent.exemption_threshold.to_bits()))
    }
    #[cfg(not(target_os = "solana"))]
    {
        Ok(minimum_balance(added).saturating_sub(minimum_balance(0)))
    }
}

/// One rent read for an account created with a PDA signature. Keep the
/// fallback and the prefunded balance in the same frame as the CPI.
#[doc(hidden)]
#[inline(always)]
pub fn minimum_balance_once_signed(data_len: usize) -> Result<u64, ProgramError> {
    #[cfg(target_os = "solana")]
    {
        let rent = hopper_native::sysvar::get_rent()?;
        let product = ACCOUNT_STORAGE_OVERHEAD
            .saturating_add(data_len as u64)
            .wrapping_mul(rent.lamports_per_byte_year);
        Ok(scale_once(product, rent.exemption_threshold.to_bits()))
    }
    #[cfg(not(target_os = "solana"))]
    {
        minimum_balance_once(data_len)
    }
}

#[cfg(any(target_os = "solana", test, kani))]
#[inline(always)]
fn scale_once(product: u64, bits: u64) -> u64 {
    if bits == THRESHOLD_ONE_BITS {
        return product;
    }
    crate::utils::hint::cold_path();
    // Rotating the top bit into bit zero keeps the overflow check on
    // the doubled value. An exact double is always even.
    let doubled = product.rotate_left(1);
    if bits > THRESHOLD_TWO_BITS || doubled & 1 != 0 {
        u64::MAX
    } else {
        doubled
    }
}

#[cfg(kani)]
#[kani::proof]
fn local_rent_scale_matches_native() {
    let product: u64 = kani::any();
    let bits: u64 = kani::any();
    assert_eq!(
        scale_once(product, bits),
        hopper_native::sysvar::scale_by_exemption_threshold(product, bits)
    );
}

/// Bit patterns of the two thresholds a cluster has stored, the ones
/// `hopper_native::sysvar::scale_by_exemption_threshold` matches: `1.0`,
/// which every public cluster stores today, and the launch-era `2.0`.
const THRESHOLD_ONE_BITS: u64 = 0x3FF0_0000_0000_0000;
const THRESHOLD_TWO_BITS: u64 = 0x4000_0000_0000_0000;

/// What a shrink from `old_len` bytes to `len` sends back from an account
/// that holds `lamports`.
///
/// It is the minimum for `old_len` less the minimum for `len`, and never
/// more than the account holds above the second. Rent is a rate times a
/// length, so the two minimums differ by the rate times the bytes dropped.
///
/// The work is done in the units `Rent::minimum_balance` scales: the
/// byte-year product, before the threshold leaves it alone or doubles it.
/// The threshold is read once, as a shift, and the balance is brought down
/// to those units instead of two products being brought up. Nothing here
/// can pass `u64::MAX`, so nothing has to saturate.
#[inline(always)]
fn freed_rent(rate: u64, threshold_bits: u64, len: u64, old_len: u64, lamports: u64) -> u64 {
    // Above `2.0`, and every negative or NaN pattern, which compare higher
    // still: the minimum is `u64::MAX`, nothing is spare and nothing moves.
    if threshold_bits > THRESHOLD_TWO_BITS {
        return 0;
    }
    if old_len <= len {
        return 0;
    }
    // `1.0` leaves the product alone. Anything else up to `2.0` doubles it.
    let shift = u32::from(threshold_bits != THRESHOLD_ONE_BITS);
    // An account's data is at most 10 MiB, so the sum cannot wrap. The
    // products wrap where `Rent::minimum_balance` wraps.
    let floor = ACCOUNT_STORAGE_OVERHEAD
        .wrapping_add(len)
        .wrapping_mul(rate);
    let freed = old_len.wrapping_sub(len).wrapping_mul(rate);
    let held = lamports >> shift;
    if held < floor {
        // Under the minimum for `len`, a minimum that doubles past
        // `u64::MAX` included.
        return 0;
    }
    if freed > held.wrapping_sub(floor) {
        // More was freed than is spare: everything above the minimum goes.
        // `floor <= held`, so scaling it back stays at or under `lamports`.
        lamports.wrapping_sub(floor << shift)
    } else {
        // At most what is spare, so scaling it cannot wrap.
        freed << shift
    }
}

/// The rate and the threshold bits [`live_rent`] cached, or zeros when
/// nothing in this instruction has read the rent yet.
#[inline(always)]
fn cached_rent_terms() -> (u64, u64) {
    #[cfg(target_os = "solana")]
    {
        let cache = (hopper_native::HEAP_START_ADDRESS + hopper_native::RENT_CACHE_HEAP_OFFSET)
            as *const RentCache;
        // SAFETY: the location `live_rent` reads and writes: inside the
        // reserved heap scratch, which the VM maps and zeroes for every
        // invocation and nothing else touches, and 8-aligned. A program
        // runs on one thread and this only reads two words.
        unsafe { ((*cache).lamports_per_byte_year, (*cache).threshold_bits) }
    }
    #[cfg(not(target_os = "solana"))]
    {
        (
            LAMPORTS_PER_BYTE_YEAR,
            (EXEMPTION_THRESHOLD_YEARS as f64).to_bits(),
        )
    }
}

/// Send the rent a shrink freed from `account` back to `payer`.
///
/// Call it after the length changed: `old_len` is the length the account
/// had, and the function trusts it. The refund is the minimum for that
/// length less the minimum for the length it has now, and never more than
/// the account holds above the second. Both caps matter. The first keeps
/// lamports the account holds for another reason, a deposit or a prize,
/// with the account. The second keeps an account that was short of its old
/// minimum from being taken below its new one.
///
/// `payer` has to be writable and does not have to sign: it is credited. A
/// payer that is the account itself gets nothing moved. The caller has
/// already established that the program may debit `account`, and that
/// `payer` is who the rent belongs to.
///
/// `StateMut::resize_paid_by` and a context's `realloc` do this for the
/// accounts they shrink. This is for a handler that called `resize` itself.
#[inline]
pub fn return_freed_rent(
    account: &AccountView<'_>,
    payer: &AccountView<'_>,
    old_len: usize,
) -> ProgramResult {
    // Fills the cache the shared body reads.
    live_rent()?;
    return_freed_rent_cached(account, payer, old_len)
}

/// [`return_freed_rent`] for a caller that has already read the rent in
/// this instruction with [`minimum_balance_live`] or [`live_rent`].
///
/// One copy per program. It takes the rate from the cache that read filled
/// and never reads the sysvar. `StateMut::resize_paid_by` and a context's
/// `realloc` both ask for the new minimum before they shrink, so they call
/// this one.
///
/// Called before any such read it finds a rate of zero, works out that
/// nothing was freed and returns `Ok(())` with no lamports moved: the rent
/// stays in the account. That is also the right answer on a cluster whose
/// rate is zero.
#[doc(hidden)]
#[inline(never)]
pub fn return_freed_rent_cached(
    account: &AccountView<'_>,
    payer: &AccountView<'_>,
    old_len: usize,
) -> ProgramResult {
    let (rate, threshold_bits) = cached_rent_terms();
    let refund = freed_rent(
        rate,
        threshold_bits,
        account.data_len() as u64,
        old_len as u64,
        account.lamports(),
    );
    if refund != 0 {
        crate::lamports::transfer_lamports(account, payer, refund)?;
    }
    Ok(())
}

/// What `payer` still has to send for an account to hold `target`
/// lamports: all of it for an account with no balance, the difference for
/// one that was sent lamports before it was created, nothing for one that
/// already holds enough.
///
/// The empty account is the usual case and costs one branch. The
/// subtraction is out of line.
#[inline(always)]
pub fn funding_shortfall(target: u64, current: u64) -> u64 {
    if current == 0 {
        return target;
    }
    prefunded_shortfall(target, current)
}

#[cold]
#[inline(never)]
fn prefunded_shortfall(target: u64, current: u64) -> u64 {
    target.saturating_sub(current)
}

/// A single PDA creation can keep the balance calculation beside the
/// signed CPI. Programs with several creators share the cold call instead.
#[doc(hidden)]
#[inline(always)]
pub fn pda_funding_shortfall(target: u64, current: u64) -> u64 {
    if current == 0 {
        return target;
    }
    crate::utils::hint::cold_path();
    if current >= target {
        // Keep the comparison as a branch on sBPF. A saturating subtract
        // materializes a separate overflow flag on this target.
        #[cfg(target_os = "solana")]
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release);
        return 0;
    }
    target.wrapping_sub(current)
}

#[cfg(kani)]
#[kani::proof]
fn funding_shortfall_never_overcharges() {
    let target: u64 = kani::any();
    let current: u64 = kani::any();
    let due = funding_shortfall(target, current);
    assert_eq!(pda_funding_shortfall(target, current), due);
    if current >= target {
        assert_eq!(due, 0);
    } else {
        assert_eq!(current + due, target);
    }
}

/// Per-invocation cache of the Rent sysvar, in the reserved heap scratch
/// (`hopper_native::RENT_CACHE_HEAP_OFFSET`). All-zero is the empty cache,
/// which is what the VM's zeroed heap gives every invocation; a CPI callee
/// runs in its own VM with its own heap, so no state crosses frames.
#[cfg(target_os = "solana")]
#[repr(C)]
struct RentCache {
    /// Nonzero once loaded: the rate is the loaded flag, so the hot path is
    /// one load and one branch. (A cluster whose rate is zero would read
    /// the sysvar on every call, which is still correct.)
    lamports_per_byte_year: u64,
    threshold_bits: u64,
    burn_percent: u64,
    _spare: u64,
}

#[cfg(target_os = "solana")]
const _: () = assert!(core::mem::size_of::<RentCache>() == hopper_native::RENT_CACHE_BYTES);

/// The live Rent sysvar, read once per invocation.
///
/// The first call reads the sysvar (110 CU through `sol_get_sysvar`) and
/// stores it in the reserved heap scratch; every later call in the same
/// invocation is one load and a branch. An instruction that creates two
/// accounts, tops one up, and checks another's exemption used to pay for
/// four syscalls; it now pays for one. Off-chain this is the documented
/// launch snapshot (3,480 lamports per byte-year at threshold 2.0), the
/// same values [`minimum_balance`] uses.
#[inline]
pub fn live_rent() -> Result<hopper_native::sysvar::Rent, ProgramError> {
    #[cfg(target_os = "solana")]
    {
        let cache = (hopper_native::HEAP_START_ADDRESS + hopper_native::RENT_CACHE_HEAP_OFFSET)
            as *mut RentCache;
        // SAFETY: SBF execution is single-threaded; the cache lies inside
        // `HEAP_RUNTIME_RESERVED`, a range the bump allocator never hands
        // out and that the gate store and touch log stop short of
        // (const-asserted at their definitions); the VM zeroes the heap on
        // every invocation and all-zero is the empty cache; the address is
        // 8-aligned (a multiple of 32 above the 8-aligned heap start).
        unsafe {
            let rate = (*cache).lamports_per_byte_year;
            if rate != 0 {
                return Ok(hopper_native::sysvar::Rent {
                    lamports_per_byte_year: rate,
                    exemption_threshold: f64::from_bits((*cache).threshold_bits),
                    burn_percent: (*cache).burn_percent as u8,
                });
            }
            let rent = hopper_native::sysvar::get_rent()?;
            (*cache).threshold_bits = rent.exemption_threshold.to_bits();
            (*cache).burn_percent = rent.burn_percent as u64;
            // The rate last: it is the loaded flag.
            (*cache).lamports_per_byte_year = rent.lamports_per_byte_year;
            Ok(rent)
        }
    }
    #[cfg(not(target_os = "solana"))]
    {
        Ok(hopper_native::sysvar::Rent {
            lamports_per_byte_year: LAMPORTS_PER_BYTE_YEAR,
            exemption_threshold: EXEMPTION_THRESHOLD_YEARS as f64,
            burn_percent: 50,
        })
    }
}

/// Assert that `account` holds enough lamports to be rent-exempt for
/// its current data length. Used by the `#[account(rent_exempt =
/// enforce)]` constraint lowering in `hopper-derive`.
///
/// Returns `ProgramError::AccountNotRentExempt` on underrun (builtin
/// index 14 in Hopper's error ABI, matching Solana's canonical
/// `AccountNotRentExempt` code).
#[inline]
pub fn check_rent_exempt(account: &AccountView<'_>) -> ProgramResult {
    let data_len = account.data_len();
    let required = minimum_balance_live(data_len)?;
    if account.lamports() >= required {
        Ok(())
    } else {
        Err(ProgramError::AccountNotRentExempt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_rent_read_matches_every_threshold_boundary() {
        for bits in [
            0,
            THRESHOLD_ONE_BITS - 1,
            THRESHOLD_ONE_BITS,
            THRESHOLD_ONE_BITS + 1,
            THRESHOLD_TWO_BITS,
            THRESHOLD_TWO_BITS + 1,
            u64::MAX,
        ] {
            for product in [0, 1, u64::MAX / 2, 1 << 63, u64::MAX] {
                assert_eq!(
                    scale_once(product, bits),
                    hopper_native::sysvar::scale_by_exemption_threshold(product, bits)
                );
            }
        }
    }

    #[test]
    fn prefunding_preserves_every_lamport_above_the_target() {
        let balances = [0, 1, 2, u32::MAX as u64, 1 << 63, u64::MAX - 1, u64::MAX];
        for target in balances {
            for current in balances {
                let due = target.saturating_sub(current);
                assert_eq!(funding_shortfall(target, current), due);
                assert_eq!(pda_funding_shortfall(target, current), due);
            }
        }
    }

    /// The refund as it was first written: two scaled amounts and a
    /// saturating difference.
    fn refund_from_the_two_minimums(
        rate: u64,
        threshold: f64,
        len: u64,
        old_len: u64,
        lamports: u64,
    ) -> u64 {
        let rent = hopper_native::sysvar::Rent {
            lamports_per_byte_year: rate,
            exemption_threshold: threshold,
            burn_percent: 50,
        };
        let needed = rent.minimum_balance(len as usize);
        let freed = hopper_native::sysvar::scale_by_exemption_threshold(
            old_len.saturating_sub(len).wrapping_mul(rate),
            threshold.to_bits(),
        );
        let spare = lamports.saturating_sub(needed);
        freed.min(spare)
    }

    #[test]
    fn the_threshold_patterns_are_the_ones_the_scaling_matches() {
        use hopper_native::sysvar::scale_by_exemption_threshold as scale;
        assert_eq!(1.0f64.to_bits(), THRESHOLD_ONE_BITS);
        assert_eq!(2.0f64.to_bits(), THRESHOLD_TWO_BITS);
        assert_eq!(scale(7, THRESHOLD_ONE_BITS), 7);
        assert_eq!(scale(7, THRESHOLD_TWO_BITS), 14);
        assert_eq!(scale(7, THRESHOLD_TWO_BITS - 1), 14);
        assert_eq!(scale(7, THRESHOLD_TWO_BITS + 1), u64::MAX);
    }

    #[test]
    fn freed_rent_matches_the_two_minimums() {
        const TEN_MIB: u64 = 10 * 1024 * 1024;
        let thresholds = [1.0f64, 2.0, 1.5, 0.0, 3.0, f64::NAN, -0.0, -1.0];
        let rates = [0u64, 1, 3_480, 5_080, 1 << 40];
        let lens = [0u64, 1, 16, 1_000, TEN_MIB - 8, TEN_MIB];
        let drops = [0u64, 1, 8, 232, 4_096, TEN_MIB];
        let mut cases = 0u32;
        for threshold in thresholds {
            for rate in rates {
                let rent = hopper_native::sysvar::Rent {
                    lamports_per_byte_year: rate,
                    exemption_threshold: threshold,
                    burn_percent: 50,
                };
                for len in lens {
                    for drop in drops {
                        let old_len = len + drop;
                        let needed = rent.minimum_balance(len as usize);
                        let freed = rent
                            .minimum_balance(old_len as usize)
                            .saturating_sub(needed);
                        let balances = [
                            0,
                            needed.saturating_sub(1),
                            needed,
                            needed.saturating_add(1),
                            needed.saturating_add(9),
                            needed.saturating_add(freed),
                            needed.saturating_add(freed).saturating_add(5_000),
                            needed.saturating_add(freed).saturating_sub(1),
                            u64::MAX - 1,
                            u64::MAX,
                        ];
                        for lamports in balances {
                            let bits = threshold.to_bits();
                            assert_eq!(
                                freed_rent(rate, bits, len, old_len, lamports),
                                refund_from_the_two_minimums(
                                    rate, threshold, len, old_len, lamports
                                ),
                                "rate {rate} threshold {threshold} len {len} \
                                 old_len {old_len} lamports {lamports}",
                            );
                            // A length that did not drop frees nothing.
                            assert_eq!(freed_rent(rate, bits, old_len, len, lamports), 0);
                            cases += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 8 * 5 * 6 * 6 * 10);
    }

    #[test]
    fn a_refund_at_the_live_threshold_is_the_rate_times_the_bytes_dropped() {
        // What every public cluster stores: the whole price in the rate,
        // threshold 1.0.
        let rate = 5_080u64;
        let needed = (128 + 40) * rate;
        let freed = 24 * rate;
        let at = |lamports| freed_rent(rate, THRESHOLD_ONE_BITS, 40, 64, lamports);
        assert_eq!(at(needed + freed), freed);
        // A deposit on top stays in the account.
        assert_eq!(at(needed + freed + 5_000), freed);
        // Short of its old minimum, it gives back what it has above the new.
        assert_eq!(at(needed + 9), 9);
        assert_eq!(at(needed), 0);
        assert_eq!(at(needed - 1), 0);
        // The launch-era threshold doubles both sides.
        let at = |lamports| freed_rent(rate, THRESHOLD_TWO_BITS, 40, 64, lamports);
        assert_eq!(at(2 * needed + 2 * freed), 2 * freed);
        assert_eq!(at(2 * needed + 9), 9);
        // A threshold no cluster stores moves nothing.
        assert_eq!(freed_rent(rate, 3.0f64.to_bits(), 40, 64, u64::MAX), 0);
    }

    #[test]
    fn minimum_balance_matches_launch_snapshot() {
        // Historical empty-account minimum before SIMD-0437:
        // (0 + 128) * 3480 * 2 = 890,880 lamports.
        assert_eq!(minimum_balance(0), 890_880);
    }

    #[test]
    fn minimum_balance_scales_linearly() {
        let base = minimum_balance(0);
        let with_100 = minimum_balance(100);
        let with_200 = minimum_balance(200);
        // Adding 100 bytes adds 100 * 3480 * 2 = 696_000 lamports.
        assert_eq!(with_100 - base, 696_000);
        assert_eq!(with_200 - with_100, 696_000);
    }

    #[test]
    fn minimum_balance_on_typical_vault_state() {
        // 56-byte account (16-byte Hopper header + 40-byte body, as
        // used by the parity vault and the transfer-hook vault).
        // (56 + 128) * 3480 * 2 = 1_280_640 lamports = ~0.00128 SOL.
        assert_eq!(minimum_balance(56), 1_280_640);
    }

    #[test]
    fn host_live_minimum_uses_the_documented_snapshot() {
        assert_eq!(minimum_balance_live(56), Ok(minimum_balance(56)));
    }
}
