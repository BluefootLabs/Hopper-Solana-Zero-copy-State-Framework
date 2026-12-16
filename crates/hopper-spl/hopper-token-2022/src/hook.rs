//! Token-2022 transfer-hook `ExtraAccountMetaList` parsing and resolution.
//!
//! When a Token-2022 mint carries the `TransferHook` extension, every
//! transfer CPIs into the hook program's `Execute` instruction, and the
//! caller must append the *extra accounts* the hook needs. Those extra
//! accounts are described by an `ExtraAccountMetaList` stored in a PDA
//! (`["extra-account-metas", mint]`) owned by the hook program.
//!
//! This module provides Hopper's `no_std`, zero-allocation resolver. It
//! unpacks the TLV-encoded list and resolves each entry into a concrete
//! `(address, is_signer, is_writable)` so a program can build a correct
//! transfer-with-hook CPI without pulling in `spl-tlv-account-resolution`.
//!
//! # Wire format
//!
//! The extra-account-metas account data is:
//!
//! ```text
//! [0..8]    ExtraAccountMetaList TLV type discriminator (8 bytes)
//! [8..12]   TLV value length (u32 LE)
//! [12..16]  entry count (u32 LE, the PodSlice length)
//! [16..]    `count` × 35-byte ExtraAccountMeta entries
//! ```
//!
//! Each 35-byte `ExtraAccountMeta` is `discriminator: u8`,
//! `address_config: [u8; 32]`, `is_signer: u8`, `is_writable: u8`.
//!
//! # Coverage
//!
//! Resolution supports the seed kinds that derive purely from the
//! instruction data and already-known account keys: `Literal`,
//! `InstructionData`, and `AccountKey`. It also supports literal-pubkey (disc `0`),
//! this-program PDA (disc `1`), and external-program PDA (disc `>= 128`)
//! entries. `AccountData` seeds (disc-`4`) and the
//! pubkey-from-account-data entry (disc `2`) require reading other
//! accounts' bytes and return [`HookError::UnsupportedSeed`] so the
//! caller can resolve them explicitly rather than silently producing a
//! wrong account list.

use hopper_runtime::pda::{find_program_address, try_find_program_address};
use hopper_runtime::Address;

/// PDA seed prefix for the extra-account-metas account.
pub const EXTRA_ACCOUNT_METAS_SEED: &[u8] = b"extra-account-metas";

/// First eight bytes of SHA-256("spl-transfer-hook-interface:execute").
pub const EXECUTE_DISCRIMINATOR: [u8; 8] = [105, 37, 101, 197, 75, 251, 102, 26];

/// Size in bytes of one packed `ExtraAccountMeta` entry.
pub const EXTRA_ACCOUNT_META_SIZE: usize = 35;

/// Byte offset where the entry count (PodSlice length) begins.
const COUNT_OFFSET: usize = 12;

/// Byte offset where the first entry begins.
const ENTRIES_OFFSET: usize = 16;

/// Top-bit threshold separating local discriminators (`0..=2`) from
/// external-program-index discriminators (`>= 128`).
const U8_TOP_BIT: u8 = 128;

/// Maximum seeds in a single PDA derivation (Solana's limit is 16).
pub const MAX_PDA_SEEDS: usize = 16;

/// Errors returned while parsing or resolving an extra-account-meta list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookError {
    /// No transfer-hook Execute list was found in the TLV data.
    InvalidDiscriminator,
    /// No viable off-curve address was found for the supplied seeds.
    InvalidSeeds,
    /// The account data was shorter than the declared structure.
    Truncated,
    /// The declared entry count does not fit the buffer.
    BadCount,
    /// An `address_config` seed referenced an out-of-range index.
    IndexOutOfRange,
    /// A seed kind that needs another account's data (disc-`2` /
    /// `AccountData`); resolve it explicitly.
    UnsupportedSeed,
    /// No room for the bump within [`MAX_PDA_SEEDS`].
    TooManySeeds,
    /// More resolved accounts than the caller's output buffer holds.
    OutputFull,
}

/// Derive the extra-account-metas PDA for a mint under a hook program.
#[inline]
pub fn extra_account_metas_pda(mint: &Address, hook_program: &Address) -> (Address, u8) {
    find_program_address(&[EXTRA_ACCOUNT_METAS_SEED, mint.as_array()], hook_program)
}

/// One resolved extra account, ready to add to a CPI instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedHookAccount {
    /// Resolved account address.
    pub address: Address,
    /// Whether the hook requires this account as a signer.
    pub is_signer: bool,
    /// Whether the hook requires this account writable.
    pub is_writable: bool,
}

/// Inputs needed to resolve the full list of extra keys for one Execute list
/// snapshot, given the hook program and the five base Execute account keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExecuteKeyRequirements {
    /// At least one PDA seed reads a byte of the little-endian transfer amount.
    pub amount: bool,
    /// An address recipe reads account data through an account index.
    pub account_data: bool,
}

/// A single packed `ExtraAccountMeta` entry, borrowed from the list data.
#[derive(Clone, Copy, Debug)]
pub struct ExtraAccountMeta<'a> {
    /// Entry discriminator (`0` literal, `1` PDA, `>= 128` external PDA).
    pub discriminator: u8,
    /// 32-byte address or packed seed configuration.
    pub address_config: &'a [u8; 32],
    /// Signer flag.
    pub is_signer: bool,
    /// Writable flag.
    pub is_writable: bool,
}

/// Zero-copy view over an `ExtraAccountMetaList`.
#[derive(Clone, Copy, Debug)]
pub struct ExtraAccountMetaList<'a> {
    entries: &'a [u8],
    count: usize,
}

impl<'a> ExtraAccountMetaList<'a> {
    /// Unpack the list from raw extra-account-metas account data.
    ///
    /// Selects the first Execute entry by its stable SPL discriminator.
    /// Other TLV entries may precede it. The list's count must fit inside
    /// its declared value length, not merely inside the account's bytes.
    /// This parser does not establish the account's owner or PDA identity.
    #[inline]
    pub fn unpack(data: &'a [u8]) -> Result<Self, HookError> {
        let mut remaining = data;
        let data = loop {
            if remaining.is_empty() || remaining.starts_with(&[0; 8]) {
                return Err(HookError::InvalidDiscriminator);
            }
            if remaining.len() < 12 {
                return Err(HookError::Truncated);
            }
            let value_len = u32::from_le_bytes(remaining[8..12].try_into().unwrap()) as usize;
            let end = 12usize.checked_add(value_len).ok_or(HookError::Truncated)?;
            let entry = remaining.get(..end).ok_or(HookError::Truncated)?;
            if entry[..8] == EXECUTE_DISCRIMINATOR {
                break entry;
            }
            remaining = &remaining[end..];
        };
        if data.len() < ENTRIES_OFFSET {
            return Err(HookError::BadCount);
        }
        let count = u32::from_le_bytes([
            data[COUNT_OFFSET],
            data[COUNT_OFFSET + 1],
            data[COUNT_OFFSET + 2],
            data[COUNT_OFFSET + 3],
        ]) as usize;
        let needed = count
            .checked_mul(EXTRA_ACCOUNT_META_SIZE)
            .and_then(|n| n.checked_add(ENTRIES_OFFSET))
            .ok_or(HookError::BadCount)?;
        if data.len() < needed {
            return Err(HookError::BadCount);
        }
        Ok(Self {
            entries: &data[ENTRIES_OFFSET..needed],
            count,
        })
    }

    /// Number of extra accounts in the list.
    #[inline]
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the list is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Borrow the `i`-th entry.
    #[inline]
    pub fn get(&self, i: usize) -> Option<ExtraAccountMeta<'a>> {
        if i >= self.count {
            return None;
        }
        let base = i * EXTRA_ACCOUNT_META_SIZE;
        let bytes = &self.entries[base..base + EXTRA_ACCOUNT_META_SIZE];
        // SAFETY: slice is exactly 35 bytes; bytes 1..33 are the config.
        let address_config: &[u8; 32] = bytes[1..33].try_into().ok()?;
        Some(ExtraAccountMeta {
            discriminator: bytes[0],
            address_config,
            is_signer: bytes[33] != 0,
            is_writable: bytes[34] != 0,
        })
    }

    /// Inspect which runtime inputs the SPL key recipes read. An Execute
    /// instruction contains its eight-byte discriminator followed by a u64
    /// amount. Its base keys are source, mint, destination, authority and the
    /// validation account. Later entries may depend on earlier keys, so the
    /// union covers the complete list, including those transitive dependencies.
    /// This analyzes recipes only. Validate the list account's identity and
    /// ownership first. A transfer also requires valid accounts and privileges.
    pub fn execute_key_requirements(&self) -> Result<ExecuteKeyRequirements, HookError> {
        let mut requirements = ExecuteKeyRequirements::default();
        for i in 0..self.len() {
            let entry = self.get(i).ok_or(HookError::Truncated)?;
            let prior_key = |index: usize| {
                if index < 5 + i {
                    Ok(())
                } else {
                    Err(HookError::IndexOutOfRange)
                }
            };
            match entry.discriminator {
                0 => continue,
                1 => {}
                2 => {
                    match entry.address_config[0] {
                        // A 32-byte pubkey cannot fit in 16 bytes of Execute data.
                        1 => return Err(HookError::IndexOutOfRange),
                        2 => {
                            prior_key(usize::from(entry.address_config[1]))?;
                            requirements.account_data = true;
                        }
                        _ => return Err(HookError::UnsupportedSeed),
                    }
                    continue;
                }
                disc @ U8_TOP_BIT.. => prior_key(usize::from(disc - U8_TOP_BIT))?,
                _ => return Err(HookError::UnsupportedSeed),
            }
            visit_pda_seeds(entry.address_config, |_, seed| {
                match seed {
                    HookSeed::Literal(_) => {}
                    HookSeed::Instruction { start, len } => {
                        if start + len > 16 {
                            return Err(HookError::IndexOutOfRange);
                        }
                        requirements.amount |= len != 0 && start + len > 8;
                    }
                    HookSeed::Key(index) => prior_key(index)?,
                    HookSeed::AccountData(index) => {
                        prior_key(index)?;
                        requirements.account_data = true;
                    }
                }
                Ok(())
            })?;
        }
        Ok(requirements)
    }

    /// Resolve every entry into concrete `(address, signer, writable)`
    /// metas, appending them to `out`.
    ///
    /// `instruction_data` is the hook `Execute` instruction data (used by
    /// `InstructionData` seeds). `known` is the list of accounts already
    /// fixed by the transfer-hook interface (source, mint, destination,
    /// authority, …) followed by any metas resolved so far, entries can
    /// reference earlier-resolved accounts by index, exactly as the SPL
    /// resolver allows.
    ///
    /// Returns the number of accounts appended.
    /// On an error, the output's visible contents are unchanged.
    pub fn resolve_into<const MAX: usize>(
        &self,
        out: &mut HookAccountBuf<MAX>,
        instruction_data: &[u8],
        hook_program: &Address,
        known: &[Address],
    ) -> Result<usize, HookError> {
        let start = out.len();
        let result = (|| {
            for i in 0..self.count {
                let entry = self.get(i).ok_or(HookError::Truncated)?;
                // Earlier-resolved entries are addressable by index too.
                let resolved =
                    self.resolve_entry(&entry, instruction_data, hook_program, known, out)?;
                out.push(resolved)?;
            }
            Ok(out.len() - start)
        })();
        if result.is_err() {
            out.len = start;
        }
        result
    }

    fn resolve_entry<const MAX: usize>(
        &self,
        entry: &ExtraAccountMeta<'a>,
        instruction_data: &[u8],
        hook_program: &Address,
        known: &[Address],
        resolved_so_far: &HookAccountBuf<MAX>,
    ) -> Result<ResolvedHookAccount, HookError> {
        let disc = entry.discriminator;
        if disc == 0 {
            // Literal pubkey stored directly in address_config.
            return Ok(ResolvedHookAccount {
                address: Address::new_from_array(*entry.address_config),
                is_signer: entry.is_signer,
                is_writable: entry.is_writable,
            });
        }
        if (2..U8_TOP_BIT).contains(&disc) {
            // Disc 2 needs a separate pubkey-data resolver. Reserved
            // discriminators must never underflow the external index.
            return Err(HookError::UnsupportedSeed);
        }

        // PDA cases: build the seed slices from the packed config.
        let mut seed_refs: [&[u8]; MAX_PDA_SEEDS] = [&[]; MAX_PDA_SEEDS];
        let n = visit_pda_seeds(entry.address_config, |i, seed| {
            seed_refs[i] = match seed {
                HookSeed::Literal(bytes) => bytes,
                HookSeed::Instruction { start, len } => instruction_data
                    .get(start..start + len)
                    .ok_or(HookError::IndexOutOfRange)?,
                HookSeed::Key(index) => address_at(index, known, resolved_so_far)?.as_array(),
                HookSeed::AccountData(_) => return Err(HookError::UnsupportedSeed),
            };
            Ok(())
        })?;

        let program = if disc == 1 {
            hook_program
        } else {
            // disc >= 128: external PDA off the account at (disc - 128).
            let idx = (disc - U8_TOP_BIT) as usize;
            address_at(idx, known, resolved_so_far)?
        };

        let seeds = seed_refs.get(..n).ok_or(HookError::InvalidSeeds)?;
        let (address, _bump) =
            try_find_program_address(seeds, program).map_err(|_| HookError::InvalidSeeds)?;
        Ok(ResolvedHookAccount {
            address,
            is_signer: entry.is_signer,
            is_writable: entry.is_writable,
        })
    }
}

enum HookSeed<'a> {
    Literal(&'a [u8]),
    Instruction { start: usize, len: usize },
    Key(usize),
    AccountData(usize),
}

/// Decode the official packed seed form once for dependency analysis and
/// resolution. A zero tag ends the sequence, as in SPL's unpack_address_config.
fn visit_pda_seeds<'a>(
    config: &'a [u8; 32],
    mut visit: impl FnMut(usize, HookSeed<'a>) -> Result<(), HookError>,
) -> Result<usize, HookError> {
    let mut tail = &config[..];
    let mut n = 0;
    while let Some((&tag, fields)) = tail.split_first() {
        if tag == 0 {
            break;
        }
        if n >= MAX_PDA_SEEDS - 1 {
            return Err(HookError::TooManySeeds);
        }
        let (seed, remaining) = match (tag, fields) {
            (1, [len, bytes @ ..]) => {
                let (literal, rest) = bytes
                    .split_at_checked(usize::from(*len))
                    .ok_or(HookError::Truncated)?;
                (HookSeed::Literal(literal), rest)
            }
            (2, [start, len, rest @ ..]) => {
                let len = usize::from(*len);
                if len > hopper_runtime::pda::MAX_SEED_LEN {
                    return Err(HookError::UnsupportedSeed);
                }
                (
                    HookSeed::Instruction {
                        start: usize::from(*start),
                        len,
                    },
                    rest,
                )
            }
            (3, [index, rest @ ..]) => (HookSeed::Key(usize::from(*index)), rest),
            (4, [index, _offset, len, rest @ ..]) => {
                if usize::from(*len) > hopper_runtime::pda::MAX_SEED_LEN {
                    return Err(HookError::UnsupportedSeed);
                }
                (HookSeed::AccountData(usize::from(*index)), rest)
            }
            (1..=4, _) => return Err(HookError::Truncated),
            _ => return Err(HookError::UnsupportedSeed),
        };
        visit(n, seed)?;
        n += 1;
        tail = remaining;
    }
    Ok(n)
}

/// Look up a resolved address by index across the fixed `known` accounts
/// and the metas resolved so far (which follow them).
fn address_at<'r, const MAX: usize>(
    index: usize,
    known: &'r [Address],
    resolved_so_far: &'r HookAccountBuf<MAX>,
) -> Result<&'r Address, HookError> {
    if index < known.len() {
        Ok(&known[index])
    } else {
        resolved_so_far
            .as_slice()
            .get(index - known.len())
            .map(|m| &m.address)
            .ok_or(HookError::IndexOutOfRange)
    }
}

/// Fixed-capacity, zero-alloc accumulator for resolved hook accounts.
#[derive(Clone, Copy, Debug)]
pub struct HookAccountBuf<const MAX: usize> {
    items: [ResolvedHookAccount; MAX],
    len: usize,
}

impl<const MAX: usize> Default for HookAccountBuf<MAX> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const MAX: usize> HookAccountBuf<MAX> {
    /// An empty buffer.
    #[inline]
    pub const fn new() -> Self {
        Self {
            items: [ResolvedHookAccount {
                address: Address::new_from_array([0u8; 32]),
                is_signer: false,
                is_writable: false,
            }; MAX],
            len: 0,
        }
    }

    /// Number of resolved accounts collected.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no accounts have been collected.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Append one resolved account.
    #[inline]
    pub fn push(&mut self, item: ResolvedHookAccount) -> Result<(), HookError> {
        if self.len >= MAX {
            return Err(HookError::OutputFull);
        }
        self.items[self.len] = item;
        self.len += 1;
        Ok(())
    }

    /// The collected accounts as a slice.
    #[inline]
    pub fn as_slice(&self) -> &[ResolvedHookAccount] {
        &self.items[..self.len]
    }
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec as std_vec;

    /// Build a minimal extra-account-metas buffer with `entries` 35-byte
    /// records already laid out.
    fn build(entries: &[[u8; EXTRA_ACCOUNT_META_SIZE]]) -> std_vec::Vec<u8> {
        let mut buf = std_vec::Vec::new();
        buf.extend_from_slice(&EXECUTE_DISCRIMINATOR);
        let value_len = 4 + entries.len() * EXTRA_ACCOUNT_META_SIZE;
        buf.extend_from_slice(&(value_len as u32).to_le_bytes());
        buf.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for e in entries {
            buf.extend_from_slice(e);
        }
        buf
    }

    #[test]
    fn unpacks_count_and_literal_entry() {
        let mut entry = [0u8; EXTRA_ACCOUNT_META_SIZE];
        entry[0] = 0; // literal
        entry[1..33].copy_from_slice(&[7u8; 32]);
        entry[33] = 0;
        entry[34] = 1; // writable
        let data = build(&[entry]);

        let list = ExtraAccountMetaList::unpack(&data).unwrap();
        assert_eq!(list.len(), 1);

        let mut out = HookAccountBuf::<8>::new();
        let program = Address::new_from_array([9u8; 32]);
        let n = list.resolve_into(&mut out, &[], &program, &[]).unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            out.as_slice()[0].address,
            Address::new_from_array([7u8; 32])
        );
        assert!(out.as_slice()[0].is_writable);
        assert!(!out.as_slice()[0].is_signer);
    }

    #[test]
    fn rejects_truncated_buffer() {
        assert_eq!(
            ExtraAccountMetaList::unpack(&[0u8; 4]).unwrap_err(),
            HookError::Truncated
        );
    }

    #[test]
    fn rejects_count_overrunning_buffer() {
        let mut data = build(&[]);
        data[COUNT_OFFSET..COUNT_OFFSET + 4].copy_from_slice(&100u32.to_le_bytes());
        assert_eq!(
            ExtraAccountMetaList::unpack(&data).unwrap_err(),
            HookError::BadCount
        );
    }

    #[test]
    fn account_data_seed_is_unsupported() {
        let mut entry = [0u8; EXTRA_ACCOUNT_META_SIZE];
        entry[0] = 1; // PDA off this program
        entry[1] = 4; // AccountData seed kind
        entry[2] = 0;
        entry[3] = 0;
        entry[4] = 8;
        let data = build(&[entry]);
        let list = ExtraAccountMetaList::unpack(&data).unwrap();
        let mut out = HookAccountBuf::<4>::new();
        let program = Address::new_from_array([1u8; 32]);
        assert_eq!(
            list.resolve_into(&mut out, &[], &program, &[]).unwrap_err(),
            HookError::UnsupportedSeed
        );
    }

    #[test]
    fn selects_execute_and_never_reads_entries_past_its_tlv_length() {
        let entry = [0; EXTRA_ACCOUNT_META_SIZE];
        let data = build(&[entry]);
        let mut prefixed = std::vec![9; 8];
        prefixed.extend_from_slice(&3u32.to_le_bytes());
        prefixed.extend_from_slice(&[1, 2, 3]);
        prefixed.extend_from_slice(&data);
        assert_eq!(ExtraAccountMetaList::unpack(&prefixed).unwrap().len(), 1);
        let mut bad = data.clone();
        bad[8..12].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(
            ExtraAccountMetaList::unpack(&bad).unwrap_err(),
            HookError::BadCount
        );
        bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            ExtraAccountMetaList::unpack(&bad).unwrap_err(),
            HookError::Truncated
        );
        let mut wrong = data;
        wrong[..8].fill(9);
        assert_eq!(
            ExtraAccountMetaList::unpack(&wrong).unwrap_err(),
            HookError::InvalidDiscriminator
        );
    }

    #[test]
    fn failed_resolution_preserves_existing_output() {
        for disc in 2..128 {
            let mut bad = [0; EXTRA_ACCOUNT_META_SIZE];
            bad[0] = disc;
            let data = build(&[[0; EXTRA_ACCOUNT_META_SIZE], bad]);
            let list = ExtraAccountMetaList::unpack(&data).unwrap();
            let mut out = HookAccountBuf::<3>::new();
            let existing = ResolvedHookAccount {
                address: Address::new_from_array([7; 32]),
                is_signer: false,
                is_writable: true,
            };
            out.push(existing).unwrap();
            assert_eq!(
                list.resolve_into(&mut out, &[], &Address::default(), &[]),
                Err(HookError::UnsupportedSeed)
            );
            assert_eq!(out.as_slice(), &[existing]);
        }
        let data = build(&[[0; EXTRA_ACCOUNT_META_SIZE]; 2]);
        let list = ExtraAccountMetaList::unpack(&data).unwrap();
        let mut out = HookAccountBuf::<1>::new();
        assert_eq!(
            list.resolve_into(&mut out, &[], &Address::default(), &[]),
            Err(HookError::OutputFull)
        );
        assert!(out.is_empty());
    }

    #[test]
    fn malformed_seed_shapes_return_errors_instead_of_panicking() {
        let mut entry = [0; EXTRA_ACCOUNT_META_SIZE];
        entry[0] = 1;
        entry[1..5].copy_from_slice(&[2, 0, 33, 0]);
        let data = build(&[entry]);
        let list = ExtraAccountMetaList::unpack(&data).unwrap();
        assert_eq!(
            list.resolve_into(
                &mut HookAccountBuf::<1>::new(),
                &[0; 33],
                &Address::default(),
                &[]
            ),
            Err(HookError::UnsupportedSeed)
        );
        for seed in entry[1..33].as_chunks_mut::<2>().0 {
            seed.copy_from_slice(&[3, 0]);
        }
        let data = build(&[entry]);
        let list = ExtraAccountMetaList::unpack(&data).unwrap();
        assert_eq!(
            list.resolve_into(
                &mut HookAccountBuf::<1>::new(),
                &[],
                &Address::default(),
                &[Address::default()]
            ),
            Err(HookError::TooManySeeds)
        );
    }

    fn entry(disc: u8, config: &[u8]) -> [u8; EXTRA_ACCOUNT_META_SIZE] {
        let mut raw = [0; EXTRA_ACCOUNT_META_SIZE];
        raw[0] = disc;
        raw[1..1 + config.len()].copy_from_slice(config);
        raw
    }

    #[test]
    fn execute_amount_changes_only_the_key_using_it_in_official_fixture() {
        // Recipes and privileges from SPL Transfer Hook interface/src/onchain.rs,
        // setup_validation_data (commit 0704c667a3).
        let mut metas = [
            entry(0, &[2; 32]),
            entry(0, &[3; 32]),
            entry(1, &[3, 0, 3, 2, 3, 4]),
            entry(1, &[2, 8, 8, 3, 2, 3, 5, 3, 7]),
        ];
        metas[0][33] = 1;
        metas[1][33] = 1;
        metas[2][34] = 1;
        metas[3][34] = 1;
        let bytes = build(&metas);
        let list = ExtraAccountMetaList::unpack(&bytes).unwrap();
        assert_eq!(
            list.execute_key_requirements(),
            Ok(ExecuteKeyRequirements {
                amount: true,
                account_data: false
            })
        );
        let known = core::array::from_fn::<_, 5, _>(|i| Address::from([i as u8 + 10; 32]));
        let program = Address::from([42; 32]);
        let keys = |amount: u64| {
            let mut data = [0; 16];
            data[..8].copy_from_slice(&EXECUTE_DISCRIMINATOR);
            data[8..].copy_from_slice(&amount.to_le_bytes());
            let mut out = HookAccountBuf::<4>::new();
            list.resolve_into(&mut out, &data, &program, &known)
                .unwrap();
            out
        };
        let a = keys(100);
        let b = keys(101);
        assert_eq!(&a.as_slice()[..3], &b.as_slice()[..3]);
        // Independent expected PDAs from web3.js 1.98.4 findProgramAddressSync
        // using the four SPL recipes above and the same base keys.
        for (account, expected) in [
            (
                a.as_slice()[2],
                "44Sf7BsEEkWVRtuYGayMGF9t6gmZoQ8AezaGfgUPvCQ7",
            ),
            (
                a.as_slice()[3],
                "2Pyr1SMxjUaTWUWh1std3z2rMZE8YC4kZ3EVjK7iVmDy",
            ),
            (
                b.as_slice()[3],
                "GUmLe7vD7xYkY7ysghUyHQND998p9C8NgBV7MYCdZmtn",
            ),
        ] {
            assert_eq!(
                *account.address.as_array(),
                expected
                    .parse::<solana_pubkey::Pubkey>()
                    .unwrap()
                    .to_bytes()
            );
        }
        let base = build(&metas[..3]);
        assert_eq!(
            ExtraAccountMetaList::unpack(&base)
                .unwrap()
                .execute_key_requirements(),
            Ok(ExecuteKeyRequirements::default())
        );
    }

    #[test]
    fn checks_forward_refs_and_execute_boundaries_before_reporting_dependencies() {
        let requirements = |entries: &[[u8; EXTRA_ACCOUNT_META_SIZE]]| {
            ExtraAccountMetaList::unpack(&build(entries))
                .unwrap()
                .execute_key_requirements()
        };
        for (start, len, expected) in [
            (0, 8, false),
            (7, 2, true),
            (8, 0, false),
            (15, 1, true),
            (16, 0, false),
        ] {
            assert_eq!(
                requirements(&[entry(1, &[2, start, len])]).unwrap().amount,
                expected
            );
        }
        let data_only = ExecuteKeyRequirements {
            amount: false,
            account_data: true,
        };
        assert_eq!(requirements(&[entry(2, &[2, 0, 255])]), Ok(data_only));
        assert_eq!(requirements(&[entry(1, &[4, 4, 255, 32])]), Ok(data_only));
        // Entry 6 reads account data from the PDA at index 5. Entry 7
        // derives a PDA under the program key obtained from entry 6.
        let mixed = [
            entry(1, &[2, 8, 8]),
            entry(2, &[2, 5, 0]),
            entry(128 + 6, &[3, 5]),
        ];
        assert_eq!(
            requirements(&mixed),
            Ok(ExecuteKeyRequirements {
                amount: true,
                account_data: true
            })
        );
        for bad in [
            entry(1, &[3, 5]),
            entry(1, &[4, 5, 0, 1]),
            entry(2, &[2, 5, 0]),
            entry(128 + 5, &[]),
            entry(1, &[2, 16, 1]),
            entry(2, &[1, 0]),
        ] {
            assert_eq!(requirements(&[bad]), Err(HookError::IndexOutOfRange));
        }
        for bad in [
            entry(3, &[]),
            entry(2, &[99]),
            entry(1, &[4, 0, 0, 33]),
            entry(1, &[9]),
        ] {
            assert_eq!(
                requirements(&[entry(1, &[2, 8, 1]), bad]),
                Err(HookError::UnsupportedSeed)
            );
        }
    }
}
