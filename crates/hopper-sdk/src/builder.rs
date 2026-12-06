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
//! # Design notes
//!
//! - **Single source of truth**: no separate `.json` IDL file that drifts.
//! - **Layout-id-verified account lookups**: if a caller supplies an account
//!   for a slot whose `layout_ref` names a layout in the manifest, the
//!   builder can validate on construction that the passed-in account bytes
//!   match the expected fingerprint.
//! - **Zero serde**: args are written to a byte vec and tested against the
//!   `ArgDescriptor` size and encoding declarations in the manifest. A fixed
//!   argument has to be its size exactly. A string or a vector is its
//!   two-byte count and then its elements, within the bound. A trailing
//!   `&[u8]` is the rest of the data, any number of bytes.

#![cfg(feature = "builder")]

extern crate alloc;

use alloc::vec::Vec;
use hopper_schema::{ArgDescriptor, ArgEncoding, InstructionDescriptor, ProgramManifest};

/// A Solana-compatible account meta. Re-defined locally so this crate does
/// not pull in `solana-program` or `solana-sdk`. Consumers downshift to their
/// preferred SDK's `AccountMeta` after construction.
#[derive(Debug, Clone, Copy)]
pub struct AccountMeta {
    /// 32-byte Solana public key.
    pub pubkey: [u8; 32],
    /// Account must sign the tx.
    pub is_signer: bool,
    /// Account is writable.
    pub is_writable: bool,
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
    /// Caller supplied a different number of accounts than the manifest
    /// declares for this instruction.
    AccountCountMismatch {
        /// Expected count.
        expected: usize,
        /// Actual count.
        got: usize,
    },
}

/// Fluent builder over a manifest + one instruction.
#[derive(Debug)]
pub struct InstructionBuilder<'a> {
    program_id: [u8; 32],
    ix: &'a InstructionDescriptor,
    args: Vec<&'a [u8]>,
    accounts: Vec<[u8; 32]>,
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
            ix,
            args: Vec::with_capacity(ix.args.len()),
            accounts: Vec::with_capacity(ix.accounts.len()),
        })
    }

    /// Add one arg's encoded bytes. Order must match the manifest. A string
    /// or a vector includes its two-byte little-endian count. A trailing
    /// `&[u8]` is the bytes alone.
    pub fn arg(mut self, bytes: &'a [u8]) -> Self {
        self.args.push(bytes);
        self
    }

    /// Add one account pubkey. Order must match the manifest.
    pub fn account(mut self, pubkey: [u8; 32]) -> Self {
        self.accounts.push(pubkey);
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
        if self.accounts.len() != self.ix.accounts.len() {
            return Err(BuildError::AccountCountMismatch {
                expected: self.ix.accounts.len(),
                got: self.accounts.len(),
            });
        }

        // Data layout: the discriminator, which can be longer than one
        // byte, then each argument's bytes in order.
        let discriminator = self.ix.discriminator_bytes();
        let mut data_len: usize = discriminator.len();
        let mut i = 0;
        while i < self.args.len() {
            let last = i + 1 == self.args.len();
            check_arg(i, &self.ix.args[i], self.args[i], last)?;
            data_len += self.args[i].len();
            i += 1;
        }

        let mut data = Vec::with_capacity(data_len);
        data.extend_from_slice(discriminator);
        for a in &self.args {
            data.extend_from_slice(a);
        }

        let mut metas = Vec::with_capacity(self.accounts.len());
        let mut i = 0;
        while i < self.accounts.len() {
            let entry = &self.ix.accounts[i];
            metas.push(AccountMeta {
                pubkey: self.accounts[i],
                is_signer: entry.signer,
                is_writable: entry.writable,
            });
            i += 1;
        }

        Ok(BuiltInstruction {
            program_id: self.program_id,
            data,
            accounts: metas,
        })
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
            },
            AccountEntry {
                name: "authority",
                writable: false,
                signer: true,
                layout_ref: "",
                seeds: &[],
                address: None,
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
}
