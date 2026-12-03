//! Cryptographic hash functions via Solana syscalls.
//!
//! Hopper wraps Solana's hash syscalls with safe, zero-alloc APIs. Each wrapper
//! hands the `&[&[u8]]` straight to the syscall (its in-memory shape is
//! the `(ptr, len)` array the runtime reads), writes the digest into an
//! uninitialized output buffer, and returns without inspecting a result
//! code: the Agave hash syscalls return zero or abort the transaction
//! (compute exhaustion, an unmapped slice), so there is no error value to
//! branch on. Off-chain, `sha256` runs the const implementation in
//! [`crate::sha256`], Keccak-256 and feature-enabled SHA-512 run streaming
//! reference implementations, and BLAKE3 remains a documented zero stub.
//!
//! Availability depends on the target cluster. In the 2026-10-07 devnet
//! function probe, BLAKE3 calls failed at runtime despite successful deployment;
//! SHA-256 and Keccak calls executed. Host stubs cannot establish availability.

use crate::error::ProgramError;
#[cfg(not(target_os = "solana"))]
mod host_hash;
#[cfg(target_os = "solana")]
use core::mem::MaybeUninit;

/// SHA-256 hash output: 32 bytes.
pub type Sha256Hash = [u8; 32];

/// Keccak-256 hash output: 32 bytes.
pub type Keccak256Hash = [u8; 32];

/// BLAKE3 hash output: 32 bytes.
pub type Blake3Hash = [u8; 32];

/// SHA-512 hash output: 64 bytes.
#[cfg(feature = "sha512-syscall")]
pub type Sha512Hash = [u8; 64];

/// Maximum number of byte slices one hash syscall accepts: the runtime's
/// `sha256_max_slices` (Agave `execution_budget.rs`), which applies to
/// every hash syscall. Beyond it the syscall aborts the transaction, so the
/// wrappers refuse first with `InvalidArgument`. (An earlier release capped
/// this at 16 and called that the runtime limit; it was not.)
pub const MAX_HASH_SEGMENTS: usize = 20_000;

#[cfg(target_os = "solana")]
macro_rules! hash_syscall {
    ($syscall:ident, $inputs:expr, $out:expr) => {{
        // The syscall reads `inputs.len()` (ptr, len) pairs of 8-byte
        // words, exactly the in-memory shape of a `&[&[u8]]` on the SBF
        // target, so the slice is handed over directly instead of being
        // repacked through a staging buffer.
        const _: () = assert!(core::mem::size_of::<&[u8]>() == 16);
        // SAFETY: `$inputs` is `$inputs.len()` slice descriptors the
        // runtime translates; `$out` is a writable buffer of the digest's
        // exact length that the syscall fills completely before returning
        // (it returns zero or aborts the transaction, never a partial
        // write with an error code).
        unsafe {
            crate::syscalls::$syscall(
                $inputs.as_ptr() as *const u8,
                $inputs.len() as u64,
                $out.as_mut_ptr() as *mut u8,
            );
        }
    }};
}

/// Compute SHA-256 over one or more byte slices.
///
/// The Solana `sol_sha256` syscall accepts a vector of (ptr, len) pairs,
/// so multi-part hashing is done in a single syscall without concatenation.
/// Off-chain this runs the const SHA-256 in [`crate::sha256`], so host
/// tests see the real digest.
///
/// # Example
///
/// ```ignore
/// let hash = sha256(&[b"hello", b" world"])?;
/// ```
#[inline]
pub fn sha256(inputs: &[&[u8]]) -> Result<Sha256Hash, ProgramError> {
    if inputs.len() > MAX_HASH_SEGMENTS {
        return Err(ProgramError::InvalidArgument);
    }
    #[cfg(target_os = "solana")]
    {
        let mut result = MaybeUninit::<Sha256Hash>::uninit();
        hash_syscall!(sol_sha256, inputs, result);
        // SAFETY: the syscall wrote all 32 bytes (see `hash_syscall!`).
        Ok(unsafe { result.assume_init() })
    }
    #[cfg(not(target_os = "solana"))]
    {
        let mut hasher = crate::sha256::ConstSha256::new();
        let mut i = 0;
        while i < inputs.len() {
            hasher = hasher.update(inputs[i]);
            i += 1;
        }
        Ok(hasher.finalize())
    }
}

/// Compute SHA-256 over a single byte slice.
#[inline]
pub fn sha256_single(input: &[u8]) -> Result<Sha256Hash, ProgramError> {
    sha256(&[input])
}

/// Compute Keccak-256 over one or more byte slices.
///
/// Same multi-part API as `sha256`. Keccak-256 is the hash function used
/// by Ethereum's `keccak256()` and by Solana's secp256k1 precompile.
/// Off-chain the same digest is computed by the host reference sponge,
/// including the original Keccak domain suffix rather than SHA3's suffix.
#[inline]
pub fn keccak256(inputs: &[&[u8]]) -> Result<Keccak256Hash, ProgramError> {
    if inputs.len() > MAX_HASH_SEGMENTS {
        return Err(ProgramError::InvalidArgument);
    }
    #[cfg(target_os = "solana")]
    {
        let mut result = MaybeUninit::<Keccak256Hash>::uninit();
        hash_syscall!(sol_keccak256, inputs, result);
        // SAFETY: the syscall wrote all 32 bytes (see `hash_syscall!`).
        Ok(unsafe { result.assume_init() })
    }
    #[cfg(not(target_os = "solana"))]
    {
        Ok(host_hash::keccak256(inputs))
    }
}

/// Compute Keccak-256 over a single byte slice.
#[inline]
pub fn keccak256_single(input: &[u8]) -> Result<Keccak256Hash, ProgramError> {
    keccak256(&[input])
}

/// Compute BLAKE3 over one or more byte slices.
///
/// Off-chain there is no BLAKE3 implementation in this crate, so the
/// result is all zeros.
#[inline]
pub fn blake3(inputs: &[&[u8]]) -> Result<Blake3Hash, ProgramError> {
    if inputs.len() > MAX_HASH_SEGMENTS {
        return Err(ProgramError::InvalidArgument);
    }
    #[cfg(target_os = "solana")]
    {
        let mut result = MaybeUninit::<Blake3Hash>::uninit();
        hash_syscall!(sol_blake3, inputs, result);
        // SAFETY: the syscall wrote all 32 bytes (see `hash_syscall!`).
        Ok(unsafe { result.assume_init() })
    }
    #[cfg(not(target_os = "solana"))]
    {
        let _ = inputs;
        Ok([0u8; 32])
    }
}

/// Compute BLAKE3 over a single byte slice.
#[inline]
pub fn blake3_single(input: &[u8]) -> Result<Blake3Hash, ProgramError> {
    blake3(&[input])
}

/// Compute SHA-512 over one or more byte slices through the `sol_sha512`
/// syscall (feature gate `s512oDwgx8hjMnaQjXfqqrZroVj4HvC6TkN3iSSWXCh`,
/// `enable_sha512_syscall`).
///
/// Bound only under the `sha512-syscall` cargo feature, because a program
/// that references the symbol fails to load on a cluster where the gate is
/// inactive (`Unresolved symbol`), and on 2026-12-01 the gate was active on
/// devnet and testnet and pending on mainnet-beta. Query the target cluster
/// (`hopper feature-gate`) before enabling it for a deployment. Off-chain
/// the host reference implementation computes the same SHA-512 digest.
#[cfg(feature = "sha512-syscall")]
#[inline]
pub fn sha512(inputs: &[&[u8]]) -> Result<Sha512Hash, ProgramError> {
    if inputs.len() > MAX_HASH_SEGMENTS {
        return Err(ProgramError::InvalidArgument);
    }
    #[cfg(target_os = "solana")]
    {
        let mut result = MaybeUninit::<Sha512Hash>::uninit();
        hash_syscall!(sol_sha512, inputs, result);
        // SAFETY: the syscall wrote all 64 bytes (see `hash_syscall!`).
        Ok(unsafe { result.assume_init() })
    }
    #[cfg(not(target_os = "solana"))]
    {
        Ok(host_hash::sha512(inputs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &[u8] = b"";

    #[test]
    fn sha256_off_chain_is_the_const_digest() {
        assert_eq!(
            sha256(&[b"abc"]).unwrap(),
            crate::sha256::sha256(b"abc"),
            "single segment"
        );
        assert_eq!(
            sha256(&[b"global:", b"initialize"]).unwrap(),
            crate::sha256::sha256(b"global:initialize"),
            "segments hash as one stream"
        );
        assert_eq!(sha256_single(b"").unwrap(), crate::sha256::sha256(b""));
    }

    #[test]
    fn keccak_matches_known_answers_and_segment_boundaries() {
        let data: [u8; 273] = core::array::from_fn(|i| i as u8);
        let cases = [
            (
                0,
                [
                    0xc5, 0xd2, 0x46, 0x01, 0x86, 0xf7, 0x23, 0x3c, 0x92, 0x7e, 0x7d, 0xb2, 0xdc,
                    0xc7, 0x03, 0xc0, 0xe5, 0x00, 0xb6, 0x53, 0xca, 0x82, 0x27, 0x3b, 0x7b, 0xfa,
                    0xd8, 0x04, 0x5d, 0x85, 0xa4, 0x70,
                ],
            ),
            (
                135,
                [
                    0xcb, 0xdf, 0xd9, 0xde, 0xe5, 0xfa, 0xad, 0x38, 0x18, 0xd6, 0xb0, 0x6f, 0x95,
                    0xa2, 0x19, 0xfd, 0x29, 0x0b, 0x0e, 0x17, 0x06, 0xf6, 0xa8, 0x2e, 0x5a, 0x59,
                    0x5b, 0x9c, 0xe9, 0xfa, 0xca, 0x62,
                ],
            ),
            (
                136,
                [
                    0x7c, 0xe7, 0x59, 0xf1, 0xab, 0x7f, 0x9c, 0xe4, 0x37, 0x71, 0x99, 0x70, 0xc2,
                    0x6b, 0x0a, 0x66, 0xff, 0x11, 0xfe, 0x3e, 0x38, 0xe1, 0x7d, 0xf8, 0x9c, 0xf5,
                    0xd2, 0x9c, 0x7d, 0x7f, 0x80, 0x7e,
                ],
            ),
            (
                137,
                [
                    0xac, 0x73, 0xd4, 0xfa, 0xe6, 0x8b, 0x84, 0x53, 0xf7, 0x64, 0x00, 0x7c, 0x1a,
                    0x20, 0xce, 0x95, 0x99, 0x41, 0x87, 0x86, 0x1f, 0x0c, 0x32, 0x27, 0xa3, 0xa8,
                    0xe9, 0x9a, 0x73, 0xa3, 0xb1, 0xdb,
                ],
            ),
            (
                273,
                [
                    0x4f, 0x70, 0x72, 0x89, 0xa9, 0xc3, 0xcc, 0xd0, 0xc4, 0xa5, 0x1f, 0x2f, 0x17,
                    0x33, 0x9f, 0x5d, 0xd1, 0x71, 0xd3, 0x71, 0xc0, 0x4f, 0xf7, 0x78, 0x3b, 0x73,
                    0x5b, 0x5b, 0x22, 0x68, 0x2e, 0xaf,
                ],
            ),
        ];
        for (len, expected) in cases {
            let input = &data[..len];
            assert_eq!(keccak256(&[input]), Ok(expected), "length {len}");
            for split in 0..=len {
                assert_eq!(
                    keccak256(&[&input[..split], b"", &input[split..]]),
                    Ok(expected),
                    "length {len}, split {split}"
                );
            }
        }
    }

    #[cfg(feature = "sha512-syscall")]
    #[test]
    fn sha512_matches_known_answers_and_segment_boundaries() {
        let data: [u8; 273] = core::array::from_fn(|i| i as u8);
        let cases = [
            (
                0,
                [
                    0xcf, 0x83, 0xe1, 0x35, 0x7e, 0xef, 0xb8, 0xbd, 0xf1, 0x54, 0x28, 0x50, 0xd6,
                    0x6d, 0x80, 0x07, 0xd6, 0x20, 0xe4, 0x05, 0x0b, 0x57, 0x15, 0xdc, 0x83, 0xf4,
                    0xa9, 0x21, 0xd3, 0x6c, 0xe9, 0xce, 0x47, 0xd0, 0xd1, 0x3c, 0x5d, 0x85, 0xf2,
                    0xb0, 0xff, 0x83, 0x18, 0xd2, 0x87, 0x7e, 0xec, 0x2f, 0x63, 0xb9, 0x31, 0xbd,
                    0x47, 0x41, 0x7a, 0x81, 0xa5, 0x38, 0x32, 0x7a, 0xf9, 0x27, 0xda, 0x3e,
                ],
            ),
            (
                111,
                [
                    0xa1, 0xa1, 0x11, 0x44, 0x9b, 0x19, 0x8d, 0x9b, 0x1f, 0x53, 0x8b, 0xad, 0x7f,
                    0x3f, 0xc1, 0x02, 0x2b, 0x3a, 0x5b, 0x1a, 0x5e, 0x90, 0xa0, 0xbc, 0x86, 0x0d,
                    0xe8, 0x51, 0x27, 0x46, 0xcb, 0xc3, 0x15, 0x99, 0xe6, 0xc8, 0x34, 0xde, 0x3a,
                    0x32, 0x35, 0x32, 0x7a, 0xf0, 0xb5, 0x1f, 0xf5, 0x7b, 0xf7, 0xac, 0xf1, 0x97,
                    0x4a, 0x73, 0x01, 0x4d, 0x9c, 0x39, 0x53, 0x81, 0x2e, 0xdc, 0x7c, 0x8d,
                ],
            ),
            (
                112,
                [
                    0xc5, 0xfb, 0xd7, 0x31, 0xd1, 0x9d, 0x2a, 0xe1, 0x18, 0x0f, 0x00, 0x1b, 0xe7,
                    0x2c, 0x2c, 0x1a, 0xab, 0xa1, 0xd7, 0xb0, 0x94, 0xb3, 0x74, 0x88, 0x80, 0xe2,
                    0x45, 0x93, 0xb8, 0xe1, 0x17, 0xa7, 0x50, 0xe1, 0x1c, 0x1b, 0xd8, 0x67, 0xcc,
                    0x2f, 0x96, 0xda, 0xce, 0x8c, 0x8b, 0x74, 0xab, 0xd2, 0xd5, 0xc4, 0xf2, 0x36,
                    0xbe, 0x44, 0x4e, 0x77, 0xd3, 0x0d, 0x19, 0x16, 0x17, 0x40, 0x70, 0xb9,
                ],
            ),
            (
                127,
                [
                    0xea, 0xb8, 0x96, 0x74, 0xfe, 0xaa, 0x34, 0xe2, 0x7a, 0xeb, 0xee, 0xff, 0x3c,
                    0x0a, 0x4d, 0x70, 0x07, 0x0b, 0xb8, 0x72, 0xd5, 0xe9, 0xf1, 0x86, 0xcf, 0x1d,
                    0xbb, 0xde, 0xe5, 0x17, 0xb6, 0xe3, 0x57, 0x24, 0xd6, 0x29, 0xff, 0x02, 0x5a,
                    0x5b, 0x07, 0x18, 0x5e, 0x91, 0x1a, 0xda, 0x7e, 0x3c, 0x8a, 0xcf, 0x83, 0x0a,
                    0xa0, 0xe4, 0xf7, 0x17, 0x77, 0xbd, 0x2d, 0x44, 0xf5, 0x04, 0xf7, 0xf0,
                ],
            ),
            (
                128,
                [
                    0x1d, 0xff, 0xd5, 0xe3, 0xad, 0xb7, 0x1d, 0x45, 0xd2, 0x24, 0x59, 0x39, 0x66,
                    0x55, 0x21, 0xae, 0x00, 0x1a, 0x31, 0x7a, 0x03, 0x72, 0x0a, 0x45, 0x73, 0x2b,
                    0xa1, 0x90, 0x0c, 0xa3, 0xb8, 0x35, 0x1f, 0xc5, 0xc9, 0xb4, 0xca, 0x51, 0x3e,
                    0xba, 0x6f, 0x80, 0xbc, 0x7b, 0x1d, 0x1f, 0xda, 0xd4, 0xab, 0xd1, 0x34, 0x91,
                    0xcb, 0x82, 0x4d, 0x61, 0xb0, 0x8d, 0x8c, 0x0e, 0x15, 0x61, 0xb3, 0xf7,
                ],
            ),
            (
                129,
                [
                    0x1d, 0x9d, 0xa5, 0x7f, 0xbb, 0xda, 0xb0, 0x9a, 0xfb, 0x35, 0x06, 0xab, 0x2d,
                    0x22, 0x3d, 0x06, 0x10, 0x9d, 0x65, 0xc1, 0xc8, 0xad, 0x19, 0x7f, 0x50, 0x13,
                    0x8f, 0x71, 0x4b, 0xc4, 0xc3, 0xf2, 0xfe, 0x57, 0x87, 0x92, 0x26, 0x39, 0xc6,
                    0x80, 0xac, 0xad, 0x1c, 0x65, 0x1f, 0x95, 0x59, 0x90, 0x42, 0x59, 0x54, 0xce,
                    0x2c, 0xba, 0x0c, 0x5c, 0xc8, 0x3f, 0x26, 0x67, 0xd8, 0x78, 0xeb, 0x0f,
                ],
            ),
            (
                257,
                [
                    0xb0, 0x0a, 0xd2, 0x13, 0x42, 0x98, 0x8b, 0x64, 0xec, 0x9a, 0x44, 0xcd, 0x80,
                    0x0a, 0x8f, 0x02, 0x2a, 0x3f, 0xbc, 0xc0, 0x18, 0xb9, 0x5b, 0x87, 0xd3, 0x5d,
                    0x80, 0x13, 0x4f, 0x7e, 0x47, 0xf6, 0xdb, 0x8e, 0x69, 0xb2, 0xd7, 0x93, 0x01,
                    0x12, 0x14, 0x02, 0xb2, 0xcd, 0xb0, 0x29, 0xe3, 0xe5, 0x92, 0xa5, 0x31, 0x28,
                    0xcb, 0x54, 0xa6, 0x48, 0xe7, 0xdd, 0x24, 0x0a, 0xc1, 0x16, 0x2c, 0xb2,
                ],
            ),
        ];
        for (len, expected) in cases {
            let input = &data[..len];
            assert_eq!(sha512(&[input]), Ok(expected), "length {len}");
            for split in 0..=len {
                assert_eq!(
                    sha512(&[&input[..split], b"", &input[split..]]),
                    Ok(expected),
                    "length {len}, split {split}"
                );
            }
        }
    }

    #[test]
    fn keccak_abc_uses_the_original_domain() {
        assert_eq!(
            keccak256(&[b"a", b"bc"]),
            Ok([
                0x4e, 0x03, 0x65, 0x7a, 0xea, 0x45, 0xa9, 0x4f, 0xc7, 0xd4, 0x7b, 0xa8, 0x26, 0xc8,
                0xd6, 0x67, 0xc0, 0xd1, 0xe6, 0xe3, 0x3a, 0x64, 0xa0, 0x36, 0xec, 0x44, 0xf5, 0x8f,
                0xa1, 0x2d, 0x6c, 0x45
            ])
        );
    }

    static AT_LIMIT: [&[u8]; MAX_HASH_SEGMENTS] = [EMPTY; MAX_HASH_SEGMENTS];
    static PAST_LIMIT: [&[u8]; MAX_HASH_SEGMENTS + 1] = [EMPTY; MAX_HASH_SEGMENTS + 1];

    #[test]
    fn wrappers_accept_the_runtime_slice_limit() {
        assert_eq!(sha256(&AT_LIMIT[..]), Ok(crate::sha256::sha256(b"")));
        assert_eq!(keccak256(&AT_LIMIT[..]), keccak256(&[b""]));
        #[cfg(feature = "sha512-syscall")]
        assert_eq!(sha512(&AT_LIMIT[..]), sha512(&[b""]));
        assert_eq!(blake3(&AT_LIMIT[..]), Ok([0; 32]));
    }

    #[test]
    fn wrappers_refuse_beyond_the_runtime_slice_limit() {
        assert_eq!(sha256(&PAST_LIMIT[..]), Err(ProgramError::InvalidArgument));
        assert_eq!(
            keccak256(&PAST_LIMIT[..]),
            Err(ProgramError::InvalidArgument)
        );
        assert_eq!(blake3(&PAST_LIMIT[..]), Err(ProgramError::InvalidArgument));
        #[cfg(feature = "sha512-syscall")]
        assert_eq!(sha512(&PAST_LIMIT[..]), Err(ProgramError::InvalidArgument));
    }
}
