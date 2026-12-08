//! # Manifest-driven instruction builder
//!
//! Turns a `ProgramManifest` + named instruction + typed args into a raw
//! instruction shape `(program_id, data, accounts)` ready to be handed to any
//! Solana client crate (solana-sdk, magic-block, anchor-client, etc.) for
//! transaction assembly.
//!
//! The entire point: the on-chain program's manifest IS the off-chain IDL.
//! There is no "regenerate the TypeScript types after you redeploy" step,
//! because the source of truth is compiled into the program.
//!
//! # What the caller passes
//!
//! The builder asks for what the manifest cannot place, the way a generated
//! client does:
//!
//! - An account the program takes at one address has that address in its
//!   row, and the builder writes it.
//! - An account at a program-derived address is found from its seeds, when
//!   each seed is bytes, another account of the instruction or an integer
//!   argument. A seed that is a constant by name is bytes in the rows of
//!   `program_manifest()` and a name in the static, so build from the
//!   function.
//! - An account under another program, a wallet's token account for one,
//!   is found from the manifest's address recipes. `program_manifest()`
//!   has the program's own and the static has none.
//! - Every other account comes from [`InstructionBuilder::account`], in the
//!   manifest's order, or from [`InstructionBuilder::named`], in any order.
//! - Account groups come a group at a time from
//!   [`InstructionBuilder::group`], and anything after them from
//!   [`InstructionBuilder::remaining`].
//!
//! A count the program would refuse is refused by
//! [`InstructionBuilder::build`]: too few or too many groups, a group that
//! is not whole, more remaining accounts than the handler takes.
//!
//! ```ignore
//! let deposit = InstructionBuilder::new(program_manifest(), PROGRAM_ID, "deposit")?
//!     .arg(&amount.to_le_bytes())
//!     .named("depositor", depositor)
//!     .build()?;
//! ```
//!
//! # Design notes
//!
//! - **Single source of truth**: no separate `.json` IDL file that drifts.
//! - **Zero serde**: args are written to a byte vec and tested against the
//!   `ArgDescriptor` size and encoding declarations in the manifest. A fixed
//!   argument has to be its size exactly. A string or a vector is its
//!   two-byte count and then its elements, within the bound. A trailing
//!   `&[u8]` is the rest of the data, any number of bytes.

#![cfg(feature = "builder")]

extern crate alloc;

use alloc::vec::Vec;
use hopper_schema::{
    AccountPlacement, ArgDescriptor, ArgEncoding, DeriveError, InstructionDescriptor,
    ProgramManifest,
};

/// A Solana-compatible account meta. Re-defined locally so this crate does
/// not pull in `solana-program` or `solana-sdk`. Consumers downshift to their
/// preferred SDK's `AccountMeta` after construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountMeta {
    /// 32-byte Solana public key.
    pub pubkey: [u8; 32],
    /// Account must sign the tx.
    pub is_signer: bool,
    /// Account is writable.
    pub is_writable: bool,
}

impl AccountMeta {
    /// An account with the flags given.
    pub const fn new(pubkey: [u8; 32], is_signer: bool, is_writable: bool) -> Self {
        Self {
            pubkey,
            is_signer,
            is_writable,
        }
    }
}

/// One built instruction ready for submission.
#[derive(Debug, Clone)]
pub struct BuiltInstruction {
    /// Program id (32 bytes).
    pub program_id: [u8; 32],
    /// Instruction data.
    pub data: Vec<u8>,
    /// Ordered account metas.
    pub accounts: Vec<AccountMeta>,
}

/// Builder error surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildError {
    /// No instruction by that name in the manifest.
    UnknownInstruction,
    /// Caller supplied a different number of args than the manifest declares.
    ArgCountMismatch {
        /// Expected count.
        expected: usize,
        /// Actual count.
        got: usize,
    },
    /// One of the caller's arg byte slices was the wrong size.
    ArgSizeMismatch {
        /// Which arg index.
        index: usize,
        /// Expected size from manifest.
        expected: u16,
        /// Actual size from caller.
        got: usize,
    },
    /// One of the caller's arg byte slices is not what its encoding says:
    /// a string or a vector whose two-byte count is missing, is past the
    /// manifest's bound or does not match the bytes after it, a string that
    /// is not UTF-8, or bytes after an argument that takes the rest.
    ArgEncodingMismatch {
        /// Which arg index.
        index: usize,
    },
    /// [`InstructionBuilder::account`] was called a different number of
    /// times than the instruction has accounts to ask for.
    AccountCountMismatch {
        /// How many accounts the manifest does not place and no
        /// [`InstructionBuilder::named`] call gave.
        expected: usize,
        /// How many came in order.
        got: usize,
    },
    /// A [`InstructionBuilder::named`] or [`InstructionBuilder::absent`]
    /// call names no account of the instruction.
    UnknownAccount {
        /// Which of those calls, counted from 0.
        index: usize,
    },
    /// An account was named twice.
    AccountGivenTwice {
        /// The account's place in the manifest.
        index: usize,
    },
    /// The program takes one address for this account, and another was
    /// passed.
    FixedAccountMismatch {
        /// The account's place in the manifest.
        index: usize,
    },
    /// [`InstructionBuilder::absent`] named an account the program always
    /// takes.
    AccountNotOptional {
        /// The account's place in the manifest.
        index: usize,
    },
    /// The account's seeds have no address: an argument one of them names
    /// is not in the call, or no bump lands off the curve.
    AccountNotDerived {
        /// The account's place in the manifest.
        index: usize,
    },
    /// A [`InstructionBuilder::group`] call names no account group of the
    /// instruction.
    UnknownGroup {
        /// Which `group` call, counted from 0.
        index: usize,
    },
    /// A [`InstructionBuilder::group`] call passed part of a group, or more
    /// than one.
    GroupSizeMismatch {
        /// Which `group` call, counted from 0.
        index: usize,
        /// How many accounts of one group a caller passes: the ones the
        /// group does not fix the address of.
        expected: usize,
        /// How many were passed.
        got: usize,
    },
    /// A [`InstructionBuilder::group`] call passed a whole group, and the
    /// program takes another address for one of its accounts.
    GroupFixedAccountMismatch {
        /// Which `group` call, counted from 0.
        index: usize,
        /// The account's place in the group.
        account: usize,
    },
    /// Fewer groups than the program takes, or more.
    GroupCountMismatch {
        /// Which account group of the instruction, counted from 0.
        group: usize,
        /// The fewest it takes.
        min: u16,
        /// The most.
        max: u16,
        /// How many were passed.
        got: usize,
    },
    /// More remaining accounts than the handler takes.
    RemainingCountMismatch {
        /// The most it takes after its groups. 0 when it takes none.
        max: u16,
        /// How many were passed.
        got: usize,
    },
    /// A [`InstructionBuilder::signer`] call names an address the
    /// instruction does not pass.
    UnknownSigner {
        /// Which `signer` call, counted from 0.
        index: usize,
    },
    /// A [`InstructionBuilder::passed_as`] call names an account the
    /// instruction does not have, or a variant its choice does not have.
    UnknownVariant {
        /// Which `passed_as` call, counted from 0.
        index: usize,
    },
}

/// The manifest a builder reads. It is shown by the program's name.
#[derive(Clone, Copy)]
struct Manifest<'a>(&'a ProgramManifest);

impl core::fmt::Debug for Manifest<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("ProgramManifest")
            .field(&self.0.name)
            .finish()
    }
}

/// Fluent builder over a manifest + one instruction.
#[derive(Debug)]
pub struct InstructionBuilder<'a> {
    program_id: [u8; 32],
    // The address recipes are the manifest's, not the instruction's.
    manifest: Manifest<'a>,
    ix: &'a InstructionDescriptor,
    // Whether each declared account is one the program can do without.
    optional: Vec<bool>,
    // How the caller comes by each declared account.
    placements: Vec<AccountPlacement>,
    args: Vec<&'a [u8]>,
    accounts: Vec<[u8; 32]>,
    // `None` is an optional account left out.
    named: Vec<(&'a str, Option<[u8; 32]>)>,
    groups: Vec<(&'a str, Vec<[u8; 32]>)>,
    remaining: Vec<AccountMeta>,
    signers: Vec<[u8; 32]>,
    // An account, and the variant of its choice it is passed as.
    variants: Vec<(&'a str, &'a str)>,
}

impl<'a> InstructionBuilder<'a> {
    /// Locate `ix_name` in the manifest and return a builder for it.
    pub fn new(
        manifest: &'a ProgramManifest,
        program_id: [u8; 32],
        ix_name: &str,
    ) -> Result<Self, BuildError> {
        let ix = find_instruction(manifest, ix_name).ok_or(BuildError::UnknownInstruction)?;
        Ok(Self {
            program_id,
            manifest: Manifest(manifest),
            ix,
            placements: (0..ix.accounts.len())
                .map(|index| manifest.account_placement(ix, index))
                .collect(),
            optional: match manifest.instruction_context(ix) {
                Some(context) => context.accounts.iter().map(|a| a.optional).collect(),
                None => Vec::new(),
            },
            args: Vec::with_capacity(ix.args.len()),
            accounts: Vec::with_capacity(ix.accounts.len()),
            named: Vec::new(),
            groups: Vec::new(),
            remaining: Vec::new(),
            signers: Vec::new(),
            variants: Vec::new(),
        })
    }

    /// The accounts [`account`](Self::account) supplies, in order: the ones
    /// the manifest does not place.
    pub fn asked_accounts(&self) -> Vec<&'static str> {
        self.ix
            .accounts
            .iter()
            .zip(&self.placements)
            .filter(|(_, placement)| **placement == AccountPlacement::Asked)
            .map(|(account, _)| account.name)
            .collect()
    }

    /// Add one arg's encoded bytes. Order must match the manifest. A string
    /// or a vector includes its two-byte little-endian count. A trailing
    /// `&[u8]` is the bytes alone.
    pub fn arg(mut self, bytes: &'a [u8]) -> Self {
        self.args.push(bytes);
        self
    }

    /// Add the next account the manifest does not place, in the manifest's
    /// order: [`asked_accounts`](Self::asked_accounts) lists them. An
    /// account given by [`named`](Self::named) is skipped.
    ///
    /// Passing every account of the instruction this way works too. An
    /// address given for a derived account is then used as it is, and one
    /// given for a fixed account has to be the address the program takes.
    pub fn account(mut self, pubkey: [u8; 32]) -> Self {
        self.accounts.push(pubkey);
        self
    }

    /// Give the account the manifest calls `name`, wherever it comes in the
    /// order. A derived account can be given this way, which is how a
    /// caller passes an address at a bump that is not the canonical one.
    pub fn named(mut self, name: &'a str, pubkey: [u8; 32]) -> Self {
        self.named.push((name, Some(pubkey)));
        self
    }

    /// Leave out the optional account the manifest calls `name`. The
    /// program's own address goes in its place, read-only and unsigned,
    /// which is how a Hopper program is told an account is not there.
    pub fn absent(mut self, name: &'a str) -> Self {
        self.named.push((name, None));
        self
    }

    /// Add one group to the account-group field `field`: its addresses in
    /// the order the group declares them. Call it once for each group. The
    /// groups of a field go in the order they are added, and the fields in
    /// the order the program declares them.
    ///
    /// An account the group fixes the address of is left out, and the
    /// builder writes it. Passing every account of the group works too,
    /// and the fixed one then has to be the address the program takes.
    pub fn group(mut self, field: &'a str, addresses: &[[u8; 32]]) -> Self {
        self.groups.push((field, addresses.to_vec()));
        self
    }

    /// Add one account after the declared accounts and the groups, with the
    /// flags the caller gives it.
    pub fn remaining(mut self, account: AccountMeta) -> Self {
        self.remaining.push(account);
        self
    }

    /// Make `pubkey` sign wherever the instruction passes it. The manifest
    /// already marks the accounts that always sign. This is for one that
    /// signs in some calls: a field that is a choice between a signer and
    /// an account that does not sign.
    pub fn signer(mut self, pubkey: [u8; 32]) -> Self {
        self.signers.push(pubkey);
        self
    }

    /// Say which variant an account that is a choice is passed as:
    /// `passed_as("approver", "Harbormaster")`. The manifest publishes the
    /// variants of a `OneOf` field, each with whether it signs, and the
    /// account signs in this call when the variant named does. An account
    /// no variant is named for keeps the flag its field declares.
    pub fn passed_as(mut self, name: &'a str, variant: &'a str) -> Self {
        self.variants.push((name, variant));
        self
    }

    /// Finalize into a `BuiltInstruction`, validating shape.
    pub fn build(self) -> Result<BuiltInstruction, BuildError> {
        if self.args.len() != self.ix.args.len() {
            return Err(BuildError::ArgCountMismatch {
                expected: self.ix.args.len(),
                got: self.args.len(),
            });
        }

        // Data layout: the discriminator, which can be longer than one
        // byte, then each argument's bytes in order.
        let discriminator = self.ix.discriminator_bytes();
        let mut data_len: usize = discriminator.len();
        for (index, (arg, bytes)) in self.ix.args.iter().zip(&self.args).enumerate() {
            let last = index + 1 == self.args.len();
            check_arg(index, arg, bytes, last)?;
            data_len += bytes.len();
        }

        let mut data = Vec::with_capacity(data_len);
        data.extend_from_slice(discriminator);
        for a in &self.args {
            data.extend_from_slice(a);
        }

        let mut metas = self.declared_metas()?;
        // The variant a choice is passed as says whether it signs. An
        // optional account left out is the program's address, and signs
        // nothing.
        for (index, (name, variant)) in self.variants.iter().enumerate() {
            let chosen = self
                .ix
                .accounts
                .iter()
                .position(|account| account.name == *name)
                .and_then(|at| {
                    let account = &self.ix.accounts[at];
                    let named = account.variants.iter().find(|v| v.name == *variant)?;
                    Some((at, account.signer || named.signer))
                });
            let Some((at, signs)) = chosen else {
                return Err(BuildError::UnknownVariant { index });
            };
            let left_out = self.optional(at) && metas[at].pubkey == self.program_id;
            metas[at].is_signer = signs && !left_out;
        }
        self.push_group_metas(&mut metas)?;

        let room = self.ix.free_remaining().unwrap_or(0);
        if self.remaining.len() > usize::from(room) {
            return Err(BuildError::RemainingCountMismatch {
                max: room,
                got: self.remaining.len(),
            });
        }
        metas.extend_from_slice(&self.remaining);

        for (index, signer) in self.signers.iter().enumerate() {
            let mut passed = false;
            for meta in metas.iter_mut().filter(|meta| meta.pubkey == *signer) {
                meta.is_signer = true;
                passed = true;
            }
            if !passed {
                return Err(BuildError::UnknownSigner { index });
            }
        }

        Ok(BuiltInstruction {
            program_id: self.program_id,
            data,
            accounts: metas,
        })
    }

    /// How the caller comes by the account at `index`.
    fn placement(&self, index: usize) -> AccountPlacement {
        self.placements
            .get(index)
            .copied()
            .unwrap_or(AccountPlacement::Asked)
    }

    /// Whether the program can be told the account at `index` is not there.
    fn optional(&self, index: usize) -> bool {
        self.optional.get(index).copied().unwrap_or(false)
    }

    /// The address of each declared account, then its meta.
    fn declared_metas(&self) -> Result<Vec<AccountMeta>, BuildError> {
        let ix = self.ix;
        let mut placed: Vec<Option<[u8; 32]>> = alloc::vec![None; ix.accounts.len()];

        // By name first: those leave the order.
        for (call, (name, pubkey)) in self.named.iter().enumerate() {
            let index = ix
                .accounts
                .iter()
                .position(|account| account.name == *name)
                .ok_or(BuildError::UnknownAccount { index: call })?;
            let slot = &mut placed[index];
            if slot.is_some() {
                return Err(BuildError::AccountGivenTwice { index });
            }
            *slot = Some(match pubkey {
                Some(pubkey) => *pubkey,
                None if self.optional(index) => self.program_id,
                None => return Err(BuildError::AccountNotOptional { index }),
            });
        }

        // Then in order: the accounts the manifest does not place, or
        // every account that is left.
        let open = || (0..ix.accounts.len()).filter(|index| placed[*index].is_none());
        let asked = || open().filter(|index| self.placement(*index) == AccountPlacement::Asked);
        let slots: Vec<usize> = if self.accounts.len() == asked().count() {
            asked().collect()
        } else if self.accounts.len() == open().count() {
            open().collect()
        } else {
            return Err(BuildError::AccountCountMismatch {
                expected: asked().count(),
                got: self.accounts.len(),
            });
        };
        for (index, pubkey) in slots.into_iter().zip(&self.accounts) {
            placed[index] = Some(*pubkey);
        }

        // An address the program fixes and the program's own, before the
        // derived ones: either can be a seed of one of them.
        for (index, slot) in placed.iter_mut().enumerate() {
            let fixed = match self.placement(index) {
                AccountPlacement::Fixed(address) => Some(address),
                AccountPlacement::Program => Some(self.program_id),
                AccountPlacement::Asked | AccountPlacement::Derived => None,
            };
            if let Some(address) = fixed {
                match *slot {
                    Some(passed) if passed != address => {
                        return Err(BuildError::FixedAccountMismatch { index });
                    }
                    _ => *slot = Some(address),
                }
            }
        }

        // A derived account can be a seed of another, so go round until
        // nothing more is found.
        loop {
            let mut found = false;
            let mut waiting = None;
            for index in 0..placed.len() {
                if placed[index].is_some() {
                    continue;
                }
                let derived = self.manifest.0.derive_account(
                    ix,
                    index,
                    &self.program_id,
                    &placed,
                    &self.args,
                );
                match derived {
                    Ok(address) => {
                        placed[index] = Some(address);
                        found = true;
                    }
                    Err(DeriveError::MissingAccount(_)) => waiting = waiting.or(Some(index)),
                    Err(_) => return Err(BuildError::AccountNotDerived { index }),
                }
            }
            match waiting {
                None => break,
                Some(index) if !found => return Err(BuildError::AccountNotDerived { index }),
                Some(_) => {}
            }
        }

        let mut metas = Vec::with_capacity(placed.len() + self.remaining.len());
        for (index, (entry, pubkey)) in ix.accounts.iter().zip(&placed).enumerate() {
            let pubkey = pubkey.ok_or(BuildError::AccountNotDerived { index })?;
            // An optional account at the program's own address is one the
            // caller left out.
            let there = !(self.optional(index) && pubkey == self.program_id);
            metas.push(AccountMeta {
                pubkey,
                is_signer: there && entry.signer,
                // An account the instruction declares it cannot touch goes
                // read-only, as in every generated client.
                is_writable: there && ix.effective_writable(index, entry.writable),
            });
        }
        Ok(metas)
    }

    /// The groups, in the order the program declares their fields, each
    /// account with the flags its group declares.
    fn push_group_metas(&self, metas: &mut Vec<AccountMeta>) -> Result<(), BuildError> {
        let declared = self.ix.typed_groups();
        // Each call's group in full: what was passed, and the address the
        // group fixes wherever the caller left the account out.
        let mut whole_groups: Vec<(&str, Vec<[u8; 32]>)> = Vec::with_capacity(self.groups.len());
        for (index, (field, addresses)) in self.groups.iter().enumerate() {
            let group = declared
                .iter()
                .find(|group| group.name == *field)
                .ok_or(BuildError::UnknownGroup { index })?;
            let short = BuildError::GroupSizeMismatch {
                index,
                expected: group.asked_len(),
                got: addresses.len(),
            };
            let whole = addresses.len() == group.accounts.len();
            if !whole && addresses.len() != group.asked_len() {
                return Err(short);
            }
            let mut given = addresses.iter().copied();
            let mut filled = Vec::with_capacity(group.accounts.len());
            for (account, row) in group.accounts.iter().enumerate() {
                let fixed = group.fixed_address(row);
                let pubkey = match fixed {
                    Some(address) if !whole => address,
                    _ => given.next().ok_or(short)?,
                };
                if fixed.is_some_and(|address| address != pubkey) {
                    return Err(BuildError::GroupFixedAccountMismatch { index, account });
                }
                filled.push(pubkey);
            }
            whole_groups.push((*field, filled));
        }
        for (at, group) in declared.iter().enumerate() {
            let passed = || {
                whole_groups
                    .iter()
                    .filter(|(field, _)| *field == group.name)
            };
            let got = passed().count();
            if got < usize::from(group.min) || got > usize::from(group.max) {
                return Err(BuildError::GroupCountMismatch {
                    group: at,
                    min: group.min,
                    max: group.max,
                    got,
                });
            }
            for (_, addresses) in passed() {
                for (pubkey, account) in addresses.iter().zip(group.accounts) {
                    metas.push(AccountMeta {
                        pubkey: *pubkey,
                        is_signer: account.signer,
                        is_writable: account.writable,
                    });
                }
            }
        }
        Ok(())
    }
}

/// Test one argument's bytes against what the manifest says it is.
fn check_arg(
    index: usize,
    arg: &ArgDescriptor,
    bytes: &[u8],
    last: bool,
) -> Result<(), BuildError> {
    let mismatch = BuildError::ArgEncodingMismatch { index };
    // A bounded argument starts with its count.
    let counted = || match bytes {
        [low, high, elements @ ..] => Ok((u16::from_le_bytes([*low, *high]), elements)),
        _ => Err(mismatch),
    };
    match arg.encoding {
        ArgEncoding::Fixed => {
            if bytes.len() != arg.size as usize {
                return Err(BuildError::ArgSizeMismatch {
                    index,
                    expected: arg.size,
                    got: bytes.len(),
                });
            }
        }
        ArgEncoding::BoundedString { max_len } => {
            let (count, text) = counted()?;
            if count > max_len
                || text.len() != count as usize
                || core::str::from_utf8(text).is_err()
            {
                return Err(mismatch);
            }
        }
        ArgEncoding::BoundedVec {
            max_len,
            element_size,
        } => {
            let (count, elements) = counted()?;
            // `element_size` is the most one element takes. An element with
            // a length of its own can take less, so it is a ceiling here.
            if count > max_len || elements.len() > count as usize * element_size as usize {
                return Err(mismatch);
            }
        }
        // Every byte that is left: any number of them, and nothing after.
        ArgEncoding::Rest => {
            if !last {
                return Err(mismatch);
            }
        }
    }
    Ok(())
}

fn find_instruction<'a>(m: &'a ProgramManifest, name: &str) -> Option<&'a InstructionDescriptor> {
    let mut i = 0;
    while i < m.instructions.len() {
        if m.instructions[i].name == name {
            return Some(&m.instructions[i]);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use hopper_schema::{AccountEntry, ArgDescriptor, InstructionDescriptor, ProgramManifest};

    fn sample_manifest() -> ProgramManifest {
        static ARGS: [ArgDescriptor; 2] = [
            ArgDescriptor {
                name: "amount",
                canonical_type: "u64",
                size: 8,
                encoding: hopper_schema::ArgEncoding::Fixed,
                kind: hopper_schema::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "bump",
                canonical_type: "u8",
                size: 1,
                encoding: hopper_schema::ArgEncoding::Fixed,
                kind: hopper_schema::ArgKind::Undeclared,
            },
        ];
        static ACCTS: [AccountEntry; 2] = [
            AccountEntry {
                name: "vault",
                writable: true,
                signer: false,
                layout_ref: "Vault",
                seeds: &[],
                address: None,
                variants: &[],
            },
            AccountEntry {
                name: "authority",
                writable: false,
                signer: true,
                layout_ref: "",
                seeds: &[],
                address: None,
                variants: &[],
            },
        ];
        static IX: [InstructionDescriptor; 1] = [InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 3,
            discriminator: &[3],
            args: &ARGS,
            accounts: &ACCTS,
            remaining_accounts: None,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        ProgramManifest {
            errors: &[],
            name: "test",
            version: "0",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: &IX,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    #[test]
    fn builds_a_valid_ix() {
        let m = sample_manifest();
        let amount = 42u64.to_le_bytes();
        let bump = [254u8];
        let vault = [1u8; 32];
        let auth = [2u8; 32];
        let ix = InstructionBuilder::new(&m, [9u8; 32], "deposit")
            .unwrap()
            .arg(&amount)
            .arg(&bump)
            .account(vault)
            .account(auth)
            .build()
            .unwrap();
        assert_eq!(ix.program_id, [9u8; 32]);
        assert_eq!(ix.data.len(), 1 + 8 + 1);
        assert_eq!(ix.data[0], 3);
        assert_eq!(ix.accounts.len(), 2);
        assert!(ix.accounts[0].is_writable);
        assert!(ix.accounts[1].is_signer);
    }

    #[test]
    fn rejects_mismatched_arg_size() {
        let m = sample_manifest();
        let amount_wrong = [1u8; 4];
        let bump = [0u8; 1];
        let err = InstructionBuilder::new(&m, [0u8; 32], "deposit")
            .unwrap()
            .arg(&amount_wrong)
            .arg(&bump)
            .account([0u8; 32])
            .account([0u8; 32])
            .build()
            .unwrap_err();
        assert!(matches!(
            err,
            BuildError::ArgSizeMismatch {
                index: 0,
                expected: 8,
                got: 4
            }
        ));
    }

    /// A string, a vector and a trailing byte slice behind an eight-byte
    /// discriminator: the whole discriminator goes in, a string shorter than
    /// its bound is taken, and the rest is any number of bytes.
    #[test]
    fn builds_every_encoding_behind_a_long_discriminator() {
        static ARGS: [ArgDescriptor; 4] = [
            ArgDescriptor {
                name: "nonce",
                canonical_type: "u16",
                size: 2,
                encoding: hopper_schema::ArgEncoding::Fixed,
                kind: hopper_schema::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "name",
                canonical_type: "BoundedStr<'_,12>",
                size: 14,
                encoding: hopper_schema::ArgEncoding::BoundedString { max_len: 12 },
                kind: hopper_schema::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "marks",
                canonical_type: "HopperVec<u64,4>",
                size: 34,
                encoding: hopper_schema::ArgEncoding::BoundedVec {
                    max_len: 4,
                    element_size: 8,
                },
                kind: hopper_schema::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "body",
                canonical_type: "&[u8]",
                size: 0,
                encoding: hopper_schema::ArgEncoding::Rest,
                kind: hopper_schema::ArgKind::Undeclared,
            },
        ];
        static IX: [InstructionDescriptor; 1] = [InstructionDescriptor {
            returns: None,
            name: "attach",
            tag: 1,
            discriminator: &[1, 254, 0, 127, 31, 32, 128, 255],
            args: &ARGS,
            accounts: &[],
            remaining_accounts: None,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        let mut m = sample_manifest();
        m.instructions = &IX;
        let build = |name: &[u8], marks: &[u8], body: &[u8]| {
            InstructionBuilder::new(&m, [9u8; 32], "attach")
                .unwrap()
                .arg(&[1, 2])
                .arg(name)
                .arg(marks)
                .arg(body)
                .build()
        };

        let mut one_mark = vec![1, 0];
        one_mark.extend_from_slice(&7u64.to_le_bytes());
        let ix = build(&[2, 0, b'o', b'k'], &one_mark, &[9, 0, 255]).unwrap();
        let mut expected = vec![1, 254, 0, 127, 31, 32, 128, 255, 1, 2, 2, 0, b'o', b'k'];
        expected.extend_from_slice(&one_mark);
        expected.extend_from_slice(&[9, 0, 255]);
        assert_eq!(ix.data, expected);

        // Empty values: two counts of zero and no rest.
        let ix = build(&[0, 0], &[0, 0], &[]).unwrap();
        assert_eq!(ix.data.len(), 8 + 2 + 2 + 2);
        // The rest has no bound of its own.
        assert_eq!(build(&[0, 0], &[0, 0], &[7; 300]).unwrap().data.len(), 314);

        let refused = |index| Err(BuildError::ArgEncodingMismatch { index });
        // No count, a count past the bound, a count that is not the length,
        // and bytes that are not UTF-8.
        assert_eq!(build(&[2], &[0, 0], &[]).map(|_| ()), refused(1));
        assert_eq!(
            build(
                &[13, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                &[0, 0],
                &[]
            )
            .map(|_| ()),
            refused(1)
        );
        assert_eq!(
            build(&[3, 0, b'o', b'k'], &[0, 0], &[]).map(|_| ()),
            refused(1)
        );
        assert_eq!(build(&[1, 0, 0xff], &[0, 0], &[]).map(|_| ()), refused(1));
        // Five elements where four fit, and more bytes than the count holds.
        assert_eq!(build(&[0, 0], &[5, 0], &[]).map(|_| ()), refused(2));
        assert_eq!(build(&[0, 0], &[0, 0, 1], &[]).map(|_| ()), refused(2));
    }

    #[test]
    fn rejects_unknown_instruction() {
        let m = sample_manifest();
        let err = InstructionBuilder::new(&m, [0u8; 32], "withdraw").unwrap_err();
        assert_eq!(err, BuildError::UnknownInstruction);
    }

    // ----- accounts the manifest places, groups and remaining accounts -----

    use hopper_schema::placement::{AddressRecipe, RecipeProgram, RecipeSeed};
    use hopper_schema::{
        AccountGroupDescriptor, GroupAccountDescriptor, RemainingAccountsDescriptor,
    };

    const PROGRAM: [u8; 32] = [9; 32];
    const CLERK: [u8; 32] = [1; 32];
    const ARCHIVE: [u8; 32] = [7; 32];

    const fn row(
        name: &'static str,
        writable: bool,
        signer: bool,
        seeds: &'static [&'static str],
    ) -> AccountEntry {
        AccountEntry {
            name,
            writable,
            signer,
            layout_ref: "",
            seeds,
            address: None,
            variants: &[],
        }
    }

    fn manifest_of(instruction: InstructionDescriptor) -> ProgramManifest {
        let mut manifest = sample_manifest();
        manifest.instructions = std::vec![instruction].leak();
        manifest
    }

    fn instruction(
        accounts: &'static [AccountEntry],
        remaining_accounts: Option<RemainingAccountsDescriptor>,
    ) -> InstructionDescriptor {
        static ROUND: [ArgDescriptor; 1] = [ArgDescriptor {
            name: "round",
            canonical_type: "u16",
            size: 2,
            encoding: hopper_schema::ArgEncoding::Fixed,
            kind: hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::U16),
        }];
        InstructionDescriptor {
            returns: None,
            name: "file",
            tag: 4,
            discriminator: &[4],
            args: &ROUND,
            accounts,
            remaining_accounts,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }
    }

    fn find(seeds: &[&[u8]]) -> [u8; 32] {
        let program = hopper_runtime::address::Address::new_from_array(PROGRAM);
        *hopper_runtime::pda::find_program_address(seeds, &program)
            .0
            .as_array()
    }

    /// A clerk files a page. The folder is derived from the clerk and the
    /// archive, the archive is at one address, and the page is derived from
    /// the folder and the round.
    static FILE: [AccountEntry; 5] = [
        row("clerk", true, true, &[]),
        row(
            "page",
            true,
            false,
            &["b\"page\"", "folder", "round.to_le_bytes()"],
        ),
        row("folder", true, false, &["b\"folder\"", "clerk", "archive"]),
        AccountEntry {
            address: Some(ARCHIVE),
            ..row("archive", false, false, &[])
        },
        row("witness", false, false, &[]),
    ];

    fn file(manifest: &ProgramManifest) -> InstructionBuilder<'_> {
        InstructionBuilder::new(manifest, PROGRAM, "file")
            .unwrap()
            .arg(&[3, 0])
    }

    #[test]
    fn the_builder_asks_for_what_the_manifest_does_not_place() {
        let manifest = manifest_of(instruction(&FILE, None));
        let witness = [5; 32];
        assert_eq!(file(&manifest).asked_accounts(), ["clerk", "witness"]);

        let built = file(&manifest)
            .account(CLERK)
            .account(witness)
            .build()
            .unwrap();
        let folder = find(&[b"folder", &CLERK, &ARCHIVE]);
        let page = find(&[b"page", &folder, &[3, 0]]);
        assert_eq!(
            built.accounts,
            [
                AccountMeta::new(CLERK, true, true),
                AccountMeta::new(page, false, true),
                AccountMeta::new(folder, false, true),
                AccountMeta::new(ARCHIVE, false, false),
                AccountMeta::new(witness, false, false),
            ]
        );
        assert_eq!(built.data, [4, 3, 0]);

        // By name, in any order, and the two ways together.
        let named = file(&manifest)
            .named("witness", witness)
            .named("clerk", CLERK)
            .build()
            .unwrap();
        assert_eq!(named.accounts, built.accounts);
        let mixed = file(&manifest)
            .named("witness", witness)
            .account(CLERK)
            .build()
            .unwrap();
        assert_eq!(mixed.accounts, built.accounts);

        // Every account in order, as a caller wrote before the manifest
        // placed any. An address given for a derived account is used.
        let other_page = [0x33; 32];
        let whole = file(&manifest)
            .account(CLERK)
            .account(other_page)
            .account(folder)
            .account(ARCHIVE)
            .account(witness)
            .build()
            .unwrap();
        assert_eq!(whole.accounts[1].pubkey, other_page);
        assert_eq!(whole.accounts[2..], built.accounts[2..]);
        // So is one given by name.
        let stored_bump = file(&manifest)
            .named("page", other_page)
            .account(CLERK)
            .account(witness)
            .build()
            .unwrap();
        assert_eq!(stored_bump.accounts, whole.accounts);
    }

    /// A clerk files a page under seal. The `wallet` is the clerk's token
    /// account for the `fee`, under the token account program. The `seal`
    /// is kept by the `registry`, a program passed as an account, under
    /// the clerk and the round. No row can say either.
    static SEALED: [AccountEntry; 5] = [
        row("clerk", true, true, &[]),
        row("fee", false, false, &[]),
        row("wallet", true, false, &[]),
        row("registry", false, false, &[]),
        row("seal", true, false, &[]),
    ];
    const TOKEN_ACCOUNTS: [u8; 32] = [0xA7; 32];
    const TOKENS: [u8; 32] = [0x70; 32];
    static SEALED_RECIPES: [AddressRecipe<'static>; 2] = [
        AddressRecipe {
            instruction: "file",
            account: "wallet",
            program: RecipeProgram::Address(TOKEN_ACCOUNTS),
            seeds: &[
                RecipeSeed::Account("clerk"),
                RecipeSeed::Address(TOKENS),
                RecipeSeed::Account("fee"),
            ],
        },
        AddressRecipe {
            instruction: "file",
            account: "seal",
            program: RecipeProgram::Account("registry"),
            seeds: &[
                RecipeSeed::Bytes(b"seal"),
                RecipeSeed::Account("clerk"),
                RecipeSeed::Integer {
                    argument: 0,
                    bits: 16,
                    signed: false,
                    big_endian: false,
                },
            ],
        },
    ];

    /// An address recipe of the manifest places an account no row does,
    /// under the program the recipe names. The builder stops asking for
    /// it and finds it.
    #[test]
    fn the_builder_finds_what_a_recipe_describes() {
        let mut manifest = manifest_of(instruction(&SEALED, None));
        let (fee, registry) = ([5; 32], [6; 32]);
        assert_eq!(
            file(&manifest).asked_accounts(),
            ["clerk", "fee", "wallet", "registry", "seal"]
        );

        manifest.address_recipes = &SEALED_RECIPES;
        assert_eq!(
            file(&manifest).asked_accounts(),
            ["clerk", "fee", "registry"]
        );
        let built = file(&manifest)
            .account(CLERK)
            .account(fee)
            .account(registry)
            .build()
            .unwrap();
        let under = |seeds: &[&[u8]], program: [u8; 32]| -> [u8; 32] {
            let program = hopper_runtime::address::Address::new_from_array(program);
            *hopper_runtime::pda::find_program_address(seeds, &program)
                .0
                .as_array()
        };
        let wallet = under(&[&CLERK, &TOKENS, &fee], TOKEN_ACCOUNTS);
        let seal = under(&[b"seal", &CLERK, &[3, 0]], registry);
        assert_eq!(
            built.accounts,
            [
                AccountMeta::new(CLERK, true, true),
                AccountMeta::new(fee, false, false),
                AccountMeta::new(wallet, false, true),
                AccountMeta::new(registry, false, false),
                AccountMeta::new(seal, false, true),
            ]
        );

        // An address the caller gives for one of them is used, and the
        // other is still found.
        let other = [0x33; 32];
        let named = file(&manifest)
            .named("wallet", other)
            .account(CLERK)
            .account(fee)
            .account(registry)
            .build()
            .unwrap();
        assert_eq!(named.accounts[2].pubkey, other);
        assert_eq!(named.accounts[4], built.accounts[4]);
    }

    #[test]
    fn an_account_the_program_would_refuse_is_refused() {
        let manifest = manifest_of(instruction(&FILE, None));
        let refused = |builder: InstructionBuilder<'_>| builder.build().map(|_| ()).unwrap_err();

        // One account where two are asked for, and four where five are all.
        assert_eq!(
            refused(file(&manifest).account(CLERK)),
            BuildError::AccountCountMismatch {
                expected: 2,
                got: 1
            }
        );
        assert_eq!(
            refused(file(&manifest).named("clerk", CLERK)),
            BuildError::AccountCountMismatch {
                expected: 1,
                got: 0
            }
        );
        // The archive is at one address.
        assert_eq!(
            refused(
                file(&manifest)
                    .named("archive", [8; 32])
                    .account(CLERK)
                    .account([5; 32])
            ),
            BuildError::FixedAccountMismatch { index: 3 }
        );
        assert_eq!(
            refused(
                file(&manifest)
                    .named("clerk", CLERK)
                    .named("usher", CLERK)
                    .account([5; 32])
            ),
            BuildError::UnknownAccount { index: 1 }
        );
        assert_eq!(
            refused(
                file(&manifest)
                    .named("clerk", CLERK)
                    .named("clerk", CLERK)
                    .account([5; 32])
            ),
            BuildError::AccountGivenTwice { index: 0 }
        );
        // Nothing in the manifest says the witness can be left out.
        assert_eq!(
            refused(file(&manifest).absent("witness").account(CLERK)),
            BuildError::AccountNotOptional { index: 4 }
        );
        assert_eq!(
            refused(
                file(&manifest)
                    .account(CLERK)
                    .account([5; 32])
                    .signer([6; 32])
            ),
            BuildError::UnknownSigner { index: 0 }
        );
        assert_eq!(
            refused(
                file(&manifest)
                    .account(CLERK)
                    .account([5; 32])
                    .remaining(AccountMeta::new([6; 32], false, false))
            ),
            BuildError::RemainingCountMismatch { max: 0, got: 1 }
        );

        // Two accounts that are each a seed of the other have no address to
        // find, so the builder asks for both, as every client does.
        static RING: [AccountEntry; 3] = [
            row("left", false, false, &["b\"left\"", "right"]),
            row("right", false, false, &["b\"right\"", "left"]),
            row("tail", false, false, &["b\"tail\"", "left"]),
        ];
        let ring = manifest_of(instruction(&RING, None));
        assert_eq!(
            refused(file(&ring)),
            BuildError::AccountCountMismatch {
                expected: 2,
                got: 0
            }
        );
        assert_eq!(
            refused(file(&ring).named("right", [4; 32])),
            BuildError::AccountCountMismatch {
                expected: 1,
                got: 0
            }
        );
        // What one of them seeds is found from the address passed.
        let built = file(&ring)
            .account([3; 32])
            .account([4; 32])
            .build()
            .unwrap();
        assert_eq!(built.accounts[0].pubkey, [3; 32]);
        assert_eq!(built.accounts[1].pubkey, [4; 32]);
        assert_eq!(built.accounts[2].pubkey, find(&[b"tail", &[3; 32]]));
    }

    /// A desk takes two stamps, then up to three couriers, then up to two
    /// accounts the handler reads by hand.
    static STAMP: [GroupAccountDescriptor; 2] = [
        GroupAccountDescriptor {
            name: "pad",
            writable: true,
            signer: false,
            variants: &[],
            address: None,
        },
        GroupAccountDescriptor {
            name: "holder",
            writable: false,
            signer: false,
            variants: &[],
            address: None,
        },
    ];
    static COURIER: [GroupAccountDescriptor; 1] = [GroupAccountDescriptor {
        name: "satchel",
        writable: true,
        signer: false,
        variants: &[],
        address: None,
    }];
    static GROUPS: [AccountGroupDescriptor; 2] = [
        AccountGroupDescriptor {
            name: "stamps",
            group: "Stamp",
            accounts: &STAMP,
            min: 2,
            max: 2,
        },
        AccountGroupDescriptor {
            name: "couriers",
            group: "Courier",
            accounts: &COURIER,
            min: 0,
            max: 3,
        },
    ];
    static DESK: [AccountEntry; 1] = [row("clerk", false, true, &[])];

    fn desk() -> ProgramManifest {
        manifest_of(instruction(
            &DESK,
            Some(RemainingAccountsDescriptor {
                max: 2 * 2 + 3 + 2,
                groups: &GROUPS,
            }),
        ))
    }

    #[test]
    fn groups_go_by_field_and_remaining_accounts_after_them() {
        let manifest = desk();
        let holder = [0x21; 32];
        let built = file(&manifest)
            .account(CLERK)
            // The fields go in the program's order whatever order the
            // calls come in.
            .group("couriers", &[[0x30; 32]])
            .group("stamps", &[[0x20; 32], holder])
            .group("stamps", &[[0x22; 32], [0x23; 32]])
            .group("couriers", &[[0x31; 32]])
            .remaining(AccountMeta::new([0x40; 32], false, true))
            // The holder of the first stamp signs in this call.
            .signer(holder)
            .build()
            .unwrap();
        assert_eq!(
            built.accounts,
            [
                AccountMeta::new(CLERK, true, false),
                AccountMeta::new([0x20; 32], false, true),
                AccountMeta::new(holder, true, false),
                AccountMeta::new([0x22; 32], false, true),
                AccountMeta::new([0x23; 32], false, false),
                AccountMeta::new([0x30; 32], false, true),
                AccountMeta::new([0x31; 32], false, true),
                AccountMeta::new([0x40; 32], false, true),
            ]
        );
    }

    #[test]
    fn a_count_the_program_would_refuse_is_refused() {
        let manifest = desk();
        let stamp = [[0x20; 32], [0x21; 32]];
        let two_stamps = || {
            file(&manifest)
                .account(CLERK)
                .group("stamps", &stamp)
                .group("stamps", &stamp)
        };
        let refused = |builder: InstructionBuilder<'_>| builder.build().map(|_| ()).unwrap_err();
        assert!(two_stamps().build().is_ok());

        // One stamp where the program takes two, and three.
        assert_eq!(
            refused(file(&manifest).account(CLERK).group("stamps", &stamp)),
            BuildError::GroupCountMismatch {
                group: 0,
                min: 2,
                max: 2,
                got: 1
            }
        );
        assert_eq!(
            refused(two_stamps().group("stamps", &stamp)),
            BuildError::GroupCountMismatch {
                group: 0,
                min: 2,
                max: 2,
                got: 3
            }
        );
        // A fourth courier.
        let mut crowded = two_stamps();
        for _ in 0..4 {
            crowded = crowded.group("couriers", &[[0x30; 32]]);
        }
        assert_eq!(
            refused(crowded),
            BuildError::GroupCountMismatch {
                group: 1,
                min: 0,
                max: 3,
                got: 4
            }
        );
        // Half a stamp, and a field the program does not have.
        assert_eq!(
            refused(two_stamps().group("stamps", &[[0x20; 32]])),
            BuildError::GroupSizeMismatch {
                index: 2,
                expected: 2,
                got: 1
            }
        );
        assert_eq!(
            refused(two_stamps().group("seals", &stamp)),
            BuildError::UnknownGroup { index: 2 }
        );
        // Two accounts after the groups, and not a third.
        let extra = AccountMeta::new([0x40; 32], false, false);
        assert!(two_stamps()
            .remaining(extra)
            .remaining(extra)
            .build()
            .is_ok());
        assert_eq!(
            refused(
                two_stamps()
                    .remaining(extra)
                    .remaining(extra)
                    .remaining(extra)
            ),
            BuildError::RemainingCountMismatch { max: 2, got: 3 }
        );

        // Groups that do not say what their accounts are go one by one.
        static BARE: [AccountGroupDescriptor; 1] = [AccountGroupDescriptor {
            name: "stamps",
            group: "",
            accounts: &[],
            min: 0,
            max: 2,
        }];
        let bare = manifest_of(instruction(
            &DESK,
            Some(RemainingAccountsDescriptor {
                max: 4,
                groups: &BARE,
            }),
        ));
        let by_hand = || {
            let mut builder = file(&bare).account(CLERK);
            for _ in 0..4 {
                builder = builder.remaining(extra);
            }
            builder
        };
        assert_eq!(by_hand().build().unwrap().accounts.len(), 5);
        assert_eq!(
            refused(by_hand().remaining(extra)),
            BuildError::RemainingCountMismatch { max: 4, got: 5 }
        );
        assert_eq!(
            refused(by_hand().group("stamps", &stamp)),
            BuildError::UnknownGroup { index: 0 }
        );
    }

    /// A locker is its chest and its warder, and between them the registry
    /// every locker is entered in.
    #[test]
    fn an_account_a_group_fixes_is_written_for_each_group() {
        const REGISTRY: [u8; 32] = [0x55; 32];
        const fn account(
            name: &'static str,
            writable: bool,
            address: Option<[u8; 32]>,
        ) -> GroupAccountDescriptor {
            GroupAccountDescriptor {
                name,
                writable,
                signer: false,
                variants: &[],
                address,
            }
        }
        static LOCKER: [GroupAccountDescriptor; 3] = [
            account("chest", true, None),
            account("registry", false, Some(REGISTRY)),
            account("warder", false, None),
        ];
        static LOCKERS: [AccountGroupDescriptor; 1] = [AccountGroupDescriptor {
            name: "lockers",
            group: "Locker",
            accounts: &LOCKER,
            min: 1,
            max: 2,
        }];
        let manifest = manifest_of(instruction(
            &DESK,
            Some(RemainingAccountsDescriptor {
                max: 6,
                groups: &LOCKERS,
            }),
        ));
        let refused = |builder: InstructionBuilder<'_>| builder.build().map(|_| ()).unwrap_err();
        let one = || file(&manifest).account(CLERK);

        let built = one()
            // The chest and the warder are all a locker is asked for.
            .group("lockers", &[[0x20; 32], [0x21; 32]])
            // All three work too, with the registry the program takes.
            .group("lockers", &[[0x30; 32], REGISTRY, [0x31; 32]])
            .build()
            .unwrap();
        assert_eq!(
            built.accounts,
            [
                AccountMeta::new(CLERK, true, false),
                AccountMeta::new([0x20; 32], false, true),
                AccountMeta::new(REGISTRY, false, false),
                AccountMeta::new([0x21; 32], false, false),
                AccountMeta::new([0x30; 32], false, true),
                AccountMeta::new(REGISTRY, false, false),
                AccountMeta::new([0x31; 32], false, false),
            ]
        );

        // All three with another registry is refused before it is sent.
        assert_eq!(
            refused(
                one()
                    .group("lockers", &[[0x20; 32], [0x21; 32]])
                    .group("lockers", &[[0x30; 32], [0x56; 32], [0x31; 32]])
            ),
            BuildError::GroupFixedAccountMismatch {
                index: 1,
                account: 1
            }
        );
        // One account is part of a locker, and four is more than one.
        for got in [1, 4] {
            assert_eq!(
                refused(one().group("lockers", &std::vec![[0x20; 32]; got])),
                BuildError::GroupSizeMismatch {
                    index: 0,
                    expected: 2,
                    got
                }
            );
        }
        // The count is of lockers, whichever way each was passed.
        assert_eq!(
            refused(one()),
            BuildError::GroupCountMismatch {
                group: 0,
                min: 1,
                max: 2,
                got: 0
            }
        );
    }

    /// An instruction that declares everything it writes: an account it
    /// declares writable and never touches goes read-only.
    #[test]
    fn an_account_the_instruction_cannot_touch_goes_read_only() {
        static PAIR: [AccountEntry; 2] = [
            row("written", true, false, &[]),
            row("untouched", true, false, &[]),
        ];
        static RANGES: [hopper_schema::WriteRange; 1] = [hopper_schema::WriteRange {
            account_index: 0,
            offset: 16,
            size: 8,
        }];
        let mut complete = instruction(&PAIR, None);
        let loose = manifest_of(complete);
        complete.strict_writes = true;
        complete.mutation_complete = true;
        complete.write_ranges = &RANGES;
        let complete = manifest_of(complete);

        let writable = |manifest: &ProgramManifest| {
            let built = file(manifest)
                .account([1; 32])
                .account([2; 32])
                .build()
                .unwrap();
            [built.accounts[0].is_writable, built.accounts[1].is_writable]
        };
        assert_eq!(writable(&loose), [true, true]);
        assert_eq!(writable(&complete), [true, false]);
    }
}
