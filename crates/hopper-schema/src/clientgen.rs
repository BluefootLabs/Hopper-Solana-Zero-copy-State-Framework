//! # Client Generation Module
//!
//! Generates typed client SDKs from Hopper schema types.
//!
//! The generator operates on the in-memory schema types (`ProgramManifest`,
//! `LayoutManifest`, `InstructionDescriptor`, etc.) and produces source code
//! via `core::fmt::Display` wrappers.
//!
//! ## Supported Languages
//!
//! - **TypeScript**: Full SDK with accounts, instructions, events, types.
//! - **Kotlin**: Android SDK for Solana Mobile, using `@solana/web3.js` patterns
//!   mapped to `com.solana.mobilewalletadapter` and `org.sol4k`.
//! - **Python, Go, C, Rust**: Transport-neutral clients in sibling modules.
//!
//! ## Usage
//!
//! ```text
//! hopper client gen --ts @my-program.manifest.json
//! hopper client gen --kt @my-program.manifest.json
//! hopper client gen --go @my-program.manifest.json
//! hopper client gen --c @my-program.manifest.json
//! ```

use core::fmt;

extern crate alloc;

use crate::placement::{AddressRecipe, RecipeProgram, RecipeSeed};
use crate::roll::{self, Owner, Roll, Spelled};
use crate::{
    ArgDescriptor, ArgEncoding, EventDescriptor, InstructionDescriptor, LayoutManifest,
    ProgramManifest,
};

const HOPPER_HEADER_SIZE: usize = 16;

/// What a writer function writes, as a value that can be formatted. An
/// optional argument uses it to put the encoder of its value's type inside
/// the branch that runs when the value is present.
pub(crate) struct Rendered<F>(pub F);

impl<F: Fn(&mut fmt::Formatter<'_>) -> fmt::Result> fmt::Display for Rendered<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (self.0)(f)
    }
}

pub(crate) fn layout_is_compact(layout: &LayoutManifest) -> bool {
    !layout.is_headered()
}

// ---------------------------------------------------------------------------
// Type Mapping
// ---------------------------------------------------------------------------

/// Map a Hopper canonical type name to a TypeScript type.
fn ts_type(canonical: &str) -> &'static str {
    match canonical_wire_type(canonical) {
        "u8" | "u16" | "u32" | "i8" | "i16" | "i32" => "number",
        "u64" | "u128" | "i64" | "i128" => "bigint",
        "bool" => "boolean",
        "Pubkey" => "PublicKey",
        // `[u8; N]` byte arrays and any unknown type both map to `Uint8Array`.
        _ => "Uint8Array",
    }
}

/// The primitive a vector argument's elements are, named as
/// [`canonical_wire_type`] names it, when the element's type declares one
/// or the manifest spells one, and its width is the element size the
/// encoding declares ([`ArgDescriptor::element_type`]).
///
/// A client then takes each element as the type it gives a fixed argument
/// of that kind: an integer, a boolean, an address. `None` is every other
/// element, a type of the program's own for one. Those stay the element's
/// encoded bytes.
pub(crate) fn vec_element_type(arg: &ArgDescriptor) -> Option<&'static str> {
    let ArgEncoding::BoundedVec { element_size, .. } = arg.encoding else {
        return None;
    };
    let (name, width) = match canonical_wire_type(arg.element_type()?) {
        "u8" => ("u8", 1),
        "i8" => ("i8", 1),
        "bool" => ("bool", 1),
        "u16" => ("u16", 2),
        "i16" => ("i16", 2),
        "u32" => ("u32", 4),
        "i32" => ("i32", 4),
        "u64" => ("u64", 8),
        "i64" => ("i64", 8),
        "u128" => ("u128", 16),
        "i128" => ("i128", 16),
        "Pubkey" => ("Pubkey", 32),
        _ => return None,
    };
    (width == element_size).then_some(name)
}

/// Two instructions that end in a `&[u8]`, for every generator's tests: one
/// that is only the rest of the data, and one with a fixed argument and a
/// string before it.
#[cfg(test)]
pub(crate) static REST_INSTRUCTIONS: [InstructionDescriptor; 2] = {
    const fn instruction(
        name: &'static str,
        tag: u8,
        discriminator: &'static [u8],
        args: &'static [ArgDescriptor],
    ) -> InstructionDescriptor {
        InstructionDescriptor {
            returns: None,
            name,
            tag,
            discriminator,
            args,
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
        }
    }
    static NOTE: [ArgDescriptor; 1] = [ArgDescriptor {
        name: "rest",
        canonical_type: "&[u8]",
        size: 0,
        encoding: ArgEncoding::Rest,
        kind: crate::ArgKind::Undeclared,
    }];
    static LABEL: [ArgDescriptor; 3] = [
        ArgDescriptor {
            name: "amount",
            canonical_type: "u64",
            size: 8,
            encoding: ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        },
        ArgDescriptor {
            name: "name",
            canonical_type: "BoundedStr<'_,12>",
            size: 14,
            encoding: ArgEncoding::BoundedString { max_len: 12 },
            kind: crate::ArgKind::Undeclared,
        },
        ArgDescriptor {
            name: "memo",
            canonical_type: "&[u8]",
            size: 0,
            encoding: ArgEncoding::Rest,
            kind: crate::ArgKind::Undeclared,
        },
    ];
    [
        instruction("note", 3, &[3], &NOTE),
        instruction("label", 7, &[7], &LABEL),
    ]
};

/// One instruction of nothing but vectors, for every generator's tests.
/// Seven spell an element a client has a type for: a 64-bit integer, a
/// signed one, booleans, addresses, a 16-byte integer, a wire integer in a
/// borrowed slice and signed bytes. Then bytes, and an element that is the
/// program's own.
#[cfg(test)]
pub(crate) static VECTOR_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn vector(
        name: &'static str,
        canonical_type: &'static str,
        max_len: u16,
        element_size: u16,
    ) -> ArgDescriptor {
        ArgDescriptor {
            name,
            canonical_type,
            size: 2 + max_len * element_size,
            encoding: ArgEncoding::BoundedVec {
                max_len,
                element_size,
            },
            kind: crate::ArgKind::Undeclared,
        }
    }
    static TALLY: [ArgDescriptor; 9] = [
        vector("weights", "HopperVec<u64,3>", 3, 8),
        vector("deltas", "BoundedVec<i32,3>", 3, 4),
        vector("flags", "HopperVec<bool,3>", 3, 1),
        vector("members", "HopperVec<Address,2>", 2, 32),
        vector("totals", "HopperVec<u128,2>", 2, 16),
        vector("steps", "BoundedSlice<'_,WireU16,4>", 4, 2),
        vector("nudges", "BoundedSlice<'_,i8,4>", 4, 1),
        vector("route", "HopperVec<u8,8>", 8, 1),
        vector("orders", "HopperVec<Order,2>", 2, 10),
    ];
    [InstructionDescriptor {
        returns: None,
        name: "tally",
        tag: 5,
        discriminator: &[5],
        args: &TALLY,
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
    }]
};

/// Four instructions that take accounts after their own, for every
/// generator's tests. `pay_titles` takes up to six `Title` groups and
/// nothing after them. `sign_off` takes exactly three, then one or two
/// witnesses that sign, then up to four accounts the caller passes, and has
/// a compute estimate. `route` has no groups. `reprint` has a group that
/// shares the name `Title` with other accounts, and one whose keys give no
/// name.
#[cfg(test)]
pub(crate) static GROUP_INSTRUCTIONS: [InstructionDescriptor; 4] = {
    const fn account(
        name: &'static str,
        writable: bool,
        signer: bool,
    ) -> crate::GroupAccountDescriptor {
        crate::GroupAccountDescriptor {
            name,
            writable,
            signer,
            variants: &[],
            address: None,
        }
    }
    const fn group(
        name: &'static str,
        group: &'static str,
        accounts: &'static [crate::GroupAccountDescriptor],
        min: u16,
        max: u16,
    ) -> crate::AccountGroupDescriptor {
        crate::AccountGroupDescriptor {
            name,
            group,
            accounts,
            min,
            max,
        }
    }
    const fn takes(
        name: &'static str,
        discriminator: &'static [u8],
        max: u16,
        groups: &'static [crate::AccountGroupDescriptor],
        cu_estimate: u32,
    ) -> InstructionDescriptor {
        InstructionDescriptor {
            returns: None,
            name,
            tag: discriminator[0],
            discriminator,
            args: &[],
            accounts: &PRESS,
            remaining_accounts: Some(crate::RemainingAccountsDescriptor { max, groups }),
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate,
        }
    }
    static PRESS: [crate::AccountEntry; 1] = [crate::AccountEntry {
        name: "press",
        writable: true,
        signer: false,
        layout_ref: "",
        seeds: &[],
        address: None,
        variants: &[],
    }];
    static TITLE: [crate::GroupAccountDescriptor; 2] = [
        account("book", true, false),
        account("author_wallet", true, false),
    ];
    static WITNESS: [crate::GroupAccountDescriptor; 1] = [account("witness", false, true)];
    static PAY: [crate::AccountGroupDescriptor; 1] = [group("titles", "Title", &TITLE, 0, 6)];
    static SIGN_OFF: [crate::AccountGroupDescriptor; 2] = [
        group("titles", "Title", &TITLE, 3, 3),
        group("witnesses", "Witness", &WITNESS, 1, 2),
    ];
    static REPRINT: [crate::AccountGroupDescriptor; 2] = [
        group("titles", "Title", &WITNESS, 0, 2),
        group("proofs", "", &TITLE, 1, 1),
    ];
    [
        takes("pay_titles", &[9], 12, &PAY, 0),
        takes("sign_off", &[10], 12, &SIGN_OFF, 4_000),
        takes("route", &[11], 8, &[], 0),
        takes("reprint", &[12], 4, &REPRINT, 0),
    ]
};

/// One instruction whose addresses are seeded by its arguments, for every
/// generator's tests. `leaf`, `tray` and `rack` are derived: a text, an
/// account and an integer of each width, either end first, and `tray` names
/// `leaf`. The last three are not: an integer behind a type alias in a
/// manifest that does not say what the alias resolves to, a name
/// that is no account of the instruction, and a name that is an account
/// where an argument is called for.
#[cfg(test)]
pub(crate) static SEEDED_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn fixed(name: &'static str, canonical_type: &'static str, size: u16) -> ArgDescriptor {
        ArgDescriptor {
            name,
            canonical_type,
            size,
            encoding: ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }
    }
    const fn account(
        name: &'static str,
        signer: bool,
        seeds: &'static [&'static str],
    ) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable: !signer,
            signer,
            layout_ref: "",
            seeds,
            address: None,
            variants: &[],
        }
    }
    static SHELVE: [ArgDescriptor; 11] = [
        fixed("aisle", "u16", 2),
        fixed("serial", "u64", 8),
        fixed("tilt", "i32", 4),
        fixed("mass", "u128", 16),
        fixed("grade", "u8", 1),
        fixed("nudge", "i8", 1),
        fixed("drift", "i16", 2),
        fixed("count", "u32", 4),
        fixed("delta", "i64", 8),
        fixed("debt", "i128", 16),
        fixed("nonce", "Nonce", 2),
    ];
    static ACCOUNTS: [crate::AccountEntry; 7] = [
        account("clerk", true, &[]),
        account(
            "leaf",
            false,
            &[
                "b\"leaf\"",
                "clerk.address().as_array()",
                "& aisle.to_le_bytes()",
                "& serial.to_be_bytes()",
            ],
        ),
        account(
            "tray",
            false,
            &[
                "leaf",
                "& tilt.to_le_bytes()",
                "& mass.to_be_bytes()",
                "grade.to_le_bytes().as_ref()",
            ],
        ),
        account(
            "rack",
            false,
            &[
                "& nudge.to_be_bytes()",
                "& drift.to_be_bytes()",
                "& count.to_le_bytes()",
                "& delta.to_le_bytes()",
                "& debt.to_le_bytes()",
            ],
        ),
        account("chit", false, &["& nonce.to_le_bytes()"]),
        account("stub", false, &["b\"stub\"", "owner"]),
        account("slip", false, &["& clerk.to_le_bytes()"]),
    ];
    [InstructionDescriptor {
        returns: None,
        name: "shelve",
        tag: 6,
        discriminator: &[6],
        args: &SHELVE,
        accounts: &ACCOUNTS,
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
    }]
};

/// One instruction whose write set is complete and clears an account the
/// manifest marks writable, for every generator's tests. A shop settles
/// its day. The `book` has a byte range and the `till` may have its
/// lamports moved, so both stay writable. The `rules` are in neither, so
/// a client sends them read-only.
#[cfg(test)]
pub(crate) static CLEARED_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn account(name: &'static str, writable: bool, signer: bool) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable,
            signer,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        }
    }
    [InstructionDescriptor {
        returns: None,
        name: "settle",
        tag: 6,
        discriminator: &[6],
        args: &[],
        accounts: &[
            account("book", true, false),
            account("till", true, false),
            account("rules", true, false),
            account("clerk", false, true),
        ],
        remaining_accounts: None,
        capabilities: &[],
        policy_pack: "",
        receipt_expected: false,
        strict_writes: true,
        write_ranges: &[crate::WriteRange::new(0, 16, 8)],
        parametric_write_ranges: &[],
        mutation_complete: true,
        lamport_accounts: &[1],
        cu_estimate: 0,
    }]
};

/// One instruction whose accounts may be left out, for every generator's
/// tests, with the context that says so. A ship comes in to moor. The
/// `pilot` may be left out and is one of two account types, of which one
/// signs. The `almanac` may be left out and is at an address the program
/// fixes. The `berth` is always passed and is derived from the pilot.
#[cfg(test)]
pub(crate) static OPTIONAL_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn account(
        name: &'static str,
        signer: bool,
        seeds: &'static [&'static str],
        address: Option<[u8; 32]>,
        variants: &'static [crate::ChoiceVariant],
    ) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable: !seeds.is_empty(),
            signer,
            layout_ref: "",
            seeds,
            address,
            variants,
        }
    }
    static PILOTS: [crate::ChoiceVariant; 2] = [
        crate::ChoiceVariant {
            name: "Harbour",
            signer: true,
        },
        crate::ChoiceVariant {
            name: "Deckhand",
            signer: false,
        },
    ];
    static MOOR: [crate::AccountEntry; 4] = [
        account("master", true, &[], None, &[]),
        account("pilot", false, &[], None, &PILOTS),
        account("almanac", false, &[], Some([7; 32]), &[]),
        account("berth", false, &["b\"berth\"", "pilot"], None, &[]),
    ];
    [InstructionDescriptor {
        returns: None,
        name: "moor",
        tag: 4,
        discriminator: &[4],
        args: &[],
        accounts: &MOOR,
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
    }]
};

/// The context of [`OPTIONAL_INSTRUCTIONS`]: which of its accounts may be
/// left out.
#[cfg(test)]
pub(crate) static OPTIONAL_CONTEXTS: [crate::accounts::ContextDescriptor; 1] = {
    const fn row(
        name: &'static str,
        signer: bool,
        writable: bool,
        optional: bool,
    ) -> crate::accounts::ContextAccountDescriptor {
        crate::accounts::ContextAccountDescriptor {
            name,
            kind: "UncheckedAccount",
            writable,
            signer,
            layout_ref: "",
            policy_ref: "",
            seeds: &[],
            optional,
            lifecycle: crate::accounts::AccountLifecycle::Existing,
            payer: "",
            init_space: 0,
            has_one: &[],
            expected_address: "",
            expected_owner: "",
            variants: &[],
        }
    }
    static ROWS: [crate::accounts::ContextAccountDescriptor; 4] = [
        row("master", true, false, false),
        row("pilot", false, false, true),
        row("almanac", false, false, true),
        row("berth", false, true, false),
    ];
    [crate::accounts::ContextDescriptor {
        name: "Moor",
        instructions: &["moor"],
        accounts: &ROWS,
        policies: &[],
        receipts_expected: false,
        mutation_classes: &[],
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
    }]
};

/// One instruction whose accounts the manifest's address recipes find,
/// for every generator's tests: [`PRESS_RECIPES`] has the recipes. A
/// grower brings a batch of fruit to the cider press.
///
/// The `basket` is the grower's token account for the fruit and the `vat`
/// is the press house's, both under the token account program. The
/// `cask` is kept by the cellar, a program passed as an account, under
/// the grower and the batch. The `ledger` is the press's own, with the
/// guild's address among its seeds, which its row cannot say. The `tally`
/// is derived from its row, seeded by the basket and declared before it.
/// The `press_house` is derived from its row and declared after the vat
/// it seeds.
#[cfg(test)]
pub(crate) static PRESS_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn account(
        name: &'static str,
        signer: bool,
        writable: bool,
        seeds: &'static [&'static str],
    ) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable,
            signer,
            layout_ref: "",
            seeds,
            address: None,
            variants: &[],
        }
    }
    static ARGS: [ArgDescriptor; 1] = [ArgDescriptor {
        name: "batch",
        canonical_type: "u16",
        size: 2,
        encoding: ArgEncoding::Fixed,
        kind: crate::ArgKind::Scalar(crate::Scalar::U16),
    }];
    static PRESS: [crate::AccountEntry; 9] = [
        account("grower", true, false, &[]),
        account("fruit", false, false, &[]),
        account("tally", false, true, &["b\"tally\"", "basket"]),
        account("basket", false, true, &[]),
        account("cellar", false, false, &[]),
        account("cask", false, true, &[]),
        account("vat", false, true, &[]),
        account("press_house", false, false, &["b\"house\""]),
        account("ledger", false, true, &["b\"ledger\"", "GUILD.as_ref()"]),
    ];
    [InstructionDescriptor {
        returns: None,
        name: "press",
        tag: 6,
        discriminator: &[6],
        args: &ARGS,
        accounts: &PRESS,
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
    }]
};

/// The token account program [`PRESS_RECIPES`] derive under.
#[cfg(test)]
pub(crate) const PRESS_TOKEN_ACCOUNTS: [u8; 32] = [0xA7; 32];
/// The token program that is a seed of a token account.
#[cfg(test)]
pub(crate) const PRESS_TOKENS: [u8; 32] = [0x70; 32];
/// The guild whose address is a seed of the press's ledger.
#[cfg(test)]
pub(crate) const PRESS_GUILD: [u8; 32] = [0x47; 32];

/// The address recipes of [`PRESS_INSTRUCTIONS`]: the basket, the cask,
/// the vat and the ledger.
#[cfg(test)]
pub(crate) static PRESS_RECIPES: [AddressRecipe<'static>; 4] = [
    AddressRecipe {
        instruction: "press",
        account: "basket",
        program: RecipeProgram::Address(PRESS_TOKEN_ACCOUNTS),
        seeds: &[
            RecipeSeed::Account("grower"),
            RecipeSeed::Address(PRESS_TOKENS),
            RecipeSeed::Account("fruit"),
        ],
    },
    AddressRecipe {
        instruction: "press",
        account: "cask",
        program: RecipeProgram::Account("cellar"),
        seeds: &[
            RecipeSeed::Bytes(b"cask"),
            RecipeSeed::Account("grower"),
            RecipeSeed::Integer {
                argument: 0,
                bits: 16,
                signed: false,
                big_endian: true,
            },
        ],
    },
    AddressRecipe {
        instruction: "press",
        account: "vat",
        program: RecipeProgram::Address(PRESS_TOKEN_ACCOUNTS),
        seeds: &[
            RecipeSeed::Account("press_house"),
            RecipeSeed::Address(PRESS_TOKENS),
            RecipeSeed::Account("fruit"),
        ],
    },
    AddressRecipe {
        instruction: "press",
        account: "ledger",
        program: RecipeProgram::Executing,
        seeds: &[
            RecipeSeed::Bytes(b"ledger"),
            RecipeSeed::Address(PRESS_GUILD),
        ],
    },
];

/// One instruction whose seeds name accounts that may be left out and
/// that the builder places, for every generator's tests, with its
/// context. A leadsman takes a sounding. The `lead` is derived from the
/// mate and may be left out, and the `log` is seeded by the lead. The
/// `chart` is at an address the program fixes and may be left out, and
/// the `mark` is seeded by the chart. Left out, either is the program's
/// own address on the wire, and that is the seed the program reads.
#[cfg(test)]
pub(crate) static SOUNDING_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn account(
        name: &'static str,
        signer: bool,
        seeds: &'static [&'static str],
        address: Option<[u8; 32]>,
    ) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable: false,
            signer,
            layout_ref: "",
            seeds,
            address,
            variants: &[],
        }
    }
    static SOUND: [crate::AccountEntry; 5] = [
        account("mate", true, &[], None),
        account("lead", false, &["b\"lead\"", "mate"], None),
        account("log", false, &["b\"log\"", "lead"], None),
        account("chart", false, &[], Some([7; 32])),
        account("mark", false, &["b\"mark\"", "chart"], None),
    ];
    [InstructionDescriptor {
        returns: None,
        name: "sound",
        tag: 5,
        discriminator: &[5],
        args: &[],
        accounts: &SOUND,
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
    }]
};

/// The context of [`SOUNDING_INSTRUCTIONS`]: the lead and the chart may
/// be left out.
#[cfg(test)]
pub(crate) static SOUNDING_CONTEXTS: [crate::accounts::ContextDescriptor; 1] = {
    const fn row(
        name: &'static str,
        signer: bool,
        optional: bool,
    ) -> crate::accounts::ContextAccountDescriptor {
        crate::accounts::ContextAccountDescriptor {
            name,
            kind: "UncheckedAccount",
            writable: false,
            signer,
            layout_ref: "",
            policy_ref: "",
            seeds: &[],
            optional,
            lifecycle: crate::accounts::AccountLifecycle::Existing,
            payer: "",
            init_space: 0,
            has_one: &[],
            expected_address: "",
            expected_owner: "",
            variants: &[],
        }
    }
    static ROWS: [crate::accounts::ContextAccountDescriptor; 5] = [
        row("mate", true, false),
        row("lead", false, true),
        row("log", false, false),
        row("chart", false, true),
        row("mark", false, false),
    ];
    [crate::accounts::ContextDescriptor {
        name: "Sound",
        instructions: &["sound"],
        accounts: &ROWS,
        policies: &[],
        receipts_expected: false,
        mutation_classes: &[],
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
    }]
};

/// One instruction whose seeds name accounts declared after the ones
/// they seed, for every generator's tests. A relay team hands a baton
/// on. The `baton` is seeded by the `leg`, the `leg` by the `team` and
/// the `team` by the captain, and the row lists the baton first. The
/// `mirror` and the `glass` are seeded by each other and the `echo` by
/// itself, so no address can be found for any of the three. The `shade`
/// is seeded by the mirror.
#[cfg(test)]
pub(crate) static RELAY_INSTRUCTIONS: [InstructionDescriptor; 1] = {
    const fn account(
        name: &'static str,
        signer: bool,
        seeds: &'static [&'static str],
    ) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable: false,
            signer,
            layout_ref: "",
            seeds,
            address: None,
            variants: &[],
        }
    }
    static HAND_ON: [crate::AccountEntry; 8] = [
        account("captain", true, &[]),
        account("baton", false, &["b\"baton\"", "leg"]),
        account("leg", false, &["b\"leg\"", "team"]),
        account("team", false, &["b\"team\"", "captain"]),
        account("mirror", false, &["b\"mirror\"", "glass"]),
        account("glass", false, &["b\"glass\"", "mirror"]),
        account("echo", false, &["b\"echo\"", "echo"]),
        account("shade", false, &["b\"shade\"", "mirror"]),
    ];
    [InstructionDescriptor {
        returns: None,
        name: "hand_on",
        tag: 6,
        discriminator: &[6],
        args: &[],
        accounts: &HAND_ON,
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
    }]
};

/// Two instructions with accounts at addresses the program fixes, for
/// every generator's tests. `open` has a payer the caller names, a ledger
/// derived from a text and the token program's address, and the token and
/// System programs. `sweep` has the System program and nothing else, so a
/// client asks for no account at all.
#[cfg(test)]
pub(crate) static FIXED_INSTRUCTIONS: [InstructionDescriptor; 2] = {
    const TOKEN: [u8; 32] = [
        6, 221, 246, 225, 215, 101, 161, 147, 217, 203, 225, 70, 206, 235, 121, 172, 28, 180, 133,
        237, 95, 91, 55, 145, 58, 140, 245, 133, 126, 255, 0, 169,
    ];
    const fn account(
        name: &'static str,
        signer: bool,
        seeds: &'static [&'static str],
        address: Option<[u8; 32]>,
    ) -> crate::AccountEntry {
        crate::AccountEntry {
            name,
            writable: signer || !seeds.is_empty(),
            signer,
            layout_ref: "",
            seeds,
            address,
            variants: &[],
        }
    }
    const fn takes(
        name: &'static str,
        discriminator: &'static [u8],
        accounts: &'static [crate::AccountEntry],
    ) -> InstructionDescriptor {
        InstructionDescriptor {
            returns: None,
            name,
            tag: discriminator[0],
            discriminator,
            args: &[],
            accounts,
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
        }
    }
    static OPEN: [crate::AccountEntry; 4] = [
        account("payer", true, &[], None),
        account("ledger", false, &["b\"ledger\"", "token_program"], None),
        account("token_program", false, &[], Some(TOKEN)),
        account("system_program", false, &[], Some([0; 32])),
    ];
    static SWEEP: [crate::AccountEntry; 1] = [account("system_program", false, &[], Some([0; 32]))];
    [takes("open", &[7], &OPEN), takes("sweep", &[8], &SWEEP)]
};

/// The value type of an `Option<T>` instruction argument, when `arg` is one.
///
/// An optional argument has a fixed size: one byte that is 0 or 1, then the
/// value's bytes, which are zero when it is absent. The TypeScript clients
/// take it as `T | null`, the Python client as `T | None`, Rust as
/// `Option<T>`, Kotlin as `T?`, and Go and C as a pointer that may be nil.
/// All of them write those bytes.
pub(crate) fn option_value_type(arg: &ArgDescriptor) -> Option<&'static str> {
    arg.optional_value_type()
}

/// Where a fixed-size value is written: at a known byte of a fixed layout,
/// or some bytes past the running `offset` of one with a dynamic argument.
#[derive(Clone, Copy)]
enum WriteAt {
    Byte(usize),
    Cursor(usize),
}

impl WriteAt {
    fn plus(self, bytes: usize) -> Self {
        match self {
            Self::Byte(at) => Self::Byte(at + bytes),
            Self::Cursor(past) => Self::Cursor(past + bytes),
        }
    }
}

impl fmt::Display for WriteAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Byte(at) => write!(f, "{at}"),
            Self::Cursor(0) => f.write_str("offset"),
            Self::Cursor(past) => write!(f, "offset + {past}"),
        }
    }
}

/// Write the statements that encode one fixed-size `value` at `at`.
fn write_fixed_value(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    value: &dyn fmt::Display,
    at: WriteAt,
    indent: &str,
    kit: bool,
) -> fmt::Result {
    match canonical_wire_type(canonical) {
        "u8" => writeln!(f, "{indent}data[{at}] = {value};"),
        "i8" => writeln!(f, "{indent}view.setInt8({at}, {value});"),
        "u16" => writeln!(f, "{indent}view.setUint16({at}, {value}, true);"),
        "i16" => writeln!(f, "{indent}view.setInt16({at}, {value}, true);"),
        "u32" => writeln!(f, "{indent}view.setUint32({at}, {value}, true);"),
        "i32" => writeln!(f, "{indent}view.setInt32({at}, {value}, true);"),
        "u64" => writeln!(f, "{indent}view.setBigUint64({at}, {value}, true);"),
        "i64" => writeln!(f, "{indent}view.setBigInt64({at}, {value}, true);"),
        "u128" | "i128" => {
            writeln!(
                f,
                "{indent}view.setBigUint64({at}, {value} & 0xFFFFFFFFFFFFFFFFn, true);"
            )?;
            writeln!(
                f,
                "{indent}view.setBigUint64({}, {value} >> 64n, true);",
                at.plus(8)
            )
        }
        "bool" => writeln!(f, "{indent}data[{at}] = {value} ? 1 : 0;"),
        "Pubkey" if kit => writeln!(f, "{indent}data.set(encodeKitAddress({value}), {at});"),
        "Pubkey" => writeln!(f, "{indent}data.set({value}.toBytes(), {at});"),
        _ => writeln!(f, "{indent}data.set({value}, {at});"),
    }
}

/// Write an optional argument at `at`: the tag and the value when there is
/// one, and nothing when there is not, because the buffer starts as zeros.
fn write_optional_value(
    f: &mut fmt::Formatter<'_>,
    arg: &ArgDescriptor,
    value_type: &str,
    at: WriteAt,
    kit: bool,
) -> fmt::Result {
    let value = format_args!("args.{}", TsIdentifier::Member(arg.name));
    writeln!(f, "  if ({value} !== null) {{")?;
    writeln!(f, "    data[{at}] = 1;")?;
    write_fixed_value(f, value_type, &value, at.plus(1), "    ", kit)?;
    writeln!(f, "  }}")
}

fn write_ts_arg_type(f: &mut fmt::Formatter<'_>, arg: &ArgDescriptor, kit: bool) -> fmt::Result {
    let mapped = |canonical: &str| {
        if kit && canonical_wire_type(canonical) == "Pubkey" {
            "Address"
        } else {
            ts_type(canonical)
        }
    };
    if let Some(value) = option_value_type(arg) {
        return write!(f, "{} | null", mapped(value));
    }
    match arg.encoding {
        ArgEncoding::BoundedString { .. } => write!(f, "string"),
        ArgEncoding::BoundedVec { .. } => {
            let element = arg.element_type().unwrap_or("");
            if element == "u8" {
                write!(f, "Uint8Array")
            } else {
                write!(f, "readonly {}[]", mapped(element))
            }
        }
        ArgEncoding::Fixed => write!(f, "{}", mapped(arg.value_type())),
        // The rest of the data: bytes, as many as the caller has.
        ArgEncoding::Rest => write!(f, "Uint8Array"),
    }
}

/// PascalCase from snake_case or as-is.
fn write_pascal(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    let mut capitalize_next = true;
    for c in name.chars() {
        if c == '_' || c == '-' {
            capitalize_next = true;
        } else if capitalize_next {
            for uc in c.to_uppercase() {
                write!(f, "{}", uc)?;
            }
            capitalize_next = false;
        } else {
            write!(f, "{}", c)?;
        }
    }
    Ok(())
}

/// camelCase from snake_case or as-is.
/// Write `text` as a double-quoted TypeScript string literal, escaping `\` and
/// `"` so seed literals like `b"a\"b"` stay valid in the generated source.
fn write_ts_string(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    write!(f, "\"")?;
    for c in text.chars() {
        match c {
            '\\' => write!(f, "\\\\")?,
            '"' => write!(f, "\\\"")?,
            other => write!(f, "{}", other)?,
        }
    }
    write!(f, "\"")
}

/// Write `text` as a double-quoted Kotlin string literal, escaping `\`, `"`,
/// and `$` (Kotlin string-template sigil) so seed literals stay valid.
fn write_kt_string(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    write!(f, "\"")?;
    for c in text.chars() {
        match c {
            '\\' => write!(f, "\\\\")?,
            '"' => write!(f, "\\\"")?,
            '$' => write!(f, "\\$")?,
            other => write!(f, "{}", other)?,
        }
    }
    write!(f, "\"")
}

/// Whether a seed is one every client writes with no argument: a byte
/// literal, bytes written in hexadecimal, or an account of the instruction.
///
/// A literal whose source spelling contains an escape (`b"a\x01"`) is not:
/// `classify_seed` keeps the source text, and copying it verbatim would
/// derive from the bytes `a\x01` instead of `a` + `0x01`.
///
/// A name has to be an account of this instruction. A bare `owner` reads as
/// an account whatever it is, and a handler may take an address as an
/// argument and seed with it: `seeds = [b"stub", owner]`. A builder that
/// wrote `accounts.owner` for that would not compile.
fn seed_is_plain(ix: &InstructionDescriptor, seed: &str) -> bool {
    match crate::classify_seed(seed) {
        crate::SeedPart::Literal(text) => !text.contains('\\'),
        crate::SeedPart::Bytes(_) => true,
        crate::SeedPart::Account(name) => ix.accounts.iter().any(|account| account.name == name),
        crate::SeedPart::Arg(_) | crate::SeedPart::Unknown(_) => false,
    }
}

/// Whether the TypeScript builder resolves `acc` as a program-derived
/// address. True only when the account has seeds and *every* seed is a byte
/// literal, bytes written in hexadecimal or another account of the
/// instruction ([`seed_is_plain`]). An argument or unknown seed leaves the
/// account caller-provided, so the builder never derives a wrong address.
/// The SDK above the builder derives an argument seed from the address
/// recipe and hands the builder the address. The other generators ask
/// [`account_is_derived`].
///
/// An account whose seeds lead back to it ([`seeds_lead_back`]) has no
/// address a builder can find, and is the caller's to pass.
pub(crate) fn account_is_auto_pda(ix: &InstructionDescriptor, acc: &crate::AccountEntry) -> bool {
    seeds_are_plain(ix, acc) && !seeds_lead_back(ix, acc, seeds_are_plain)
}

/// Whether `acc` has seeds and every one of them is plain
/// ([`seed_is_plain`]).
fn seeds_are_plain(ix: &InstructionDescriptor, acc: &crate::AccountEntry) -> bool {
    acc.is_pda() && acc.seeds.iter().all(|seed| seed_is_plain(ix, seed))
}

/// Whether `acc` has seeds and a builder can read every one of them:
/// plain ([`seed_is_plain`]) or an integer argument of the instruction
/// ([`integer_seed`]).
fn seeds_are_read(ix: &InstructionDescriptor, acc: &crate::AccountEntry) -> bool {
    acc.is_pda()
        && acc
            .seeds
            .iter()
            .all(|seed| seed_is_plain(ix, seed) || integer_seed(ix, seed).is_some())
}

/// Whether the seeds of `acc` lead back to `acc`: one of them names it,
/// or names an account whose own seeds do, through the accounts `found`
/// says a builder would find from their seeds.
///
/// No address can be found for such an account, because its address is a
/// seed of its own: `seeds = [b"left", right]` beside
/// `seeds = [b"right", left]`. A program that declares the pair checks
/// both and no caller can pass it, but a builder still has to compile.
fn seeds_lead_back(
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
    found: fn(&InstructionDescriptor, &crate::AccountEntry) -> bool,
) -> bool {
    fn walk(
        ix: &InstructionDescriptor,
        from: &crate::AccountEntry,
        target: &str,
        found: fn(&InstructionDescriptor, &crate::AccountEntry) -> bool,
        seen: &mut [u64; 4],
    ) -> bool {
        for seed in from.seeds {
            let crate::SeedPart::Account(name) = crate::classify_seed(seed) else {
                continue;
            };
            if name == target {
                return true;
            }
            let Some((at, next)) = ix
                .accounts
                .iter()
                .enumerate()
                .find(|(_, account)| account.name == name)
            else {
                continue;
            };
            // One the caller passes ends the walk: its address is given.
            if !found(ix, next) {
                continue;
            }
            // More accounts than an instruction can take. Nothing is
            // claimed for those.
            let Some(word) = seen.get_mut(at / 64) else {
                return true;
            };
            let bit = 1u64 << (at % 64);
            if *word & bit != 0 {
                continue;
            }
            *word |= bit;
            if walk(ix, next, target, found, seen) {
                return true;
            }
        }
        false
    }
    walk(ix, acc, acc.name, found, &mut [0; 4])
}

/// The accounts of `ix` that `derived` picks, by index, in an order a
/// builder can find them in: each one after every picked account its
/// seeds name.
///
/// A program reads every account before it checks a seed, so a context
/// can declare the log before the flare that seeds it. A builder writes
/// one address after another and cannot. Where the seeds leave a choice
/// the row's order is kept, so a row that declares each account after the
/// ones that seed it comes back as it stands.
pub(crate) fn derive_order(
    ix: &InstructionDescriptor,
    derived: fn(&InstructionDescriptor, &crate::AccountEntry) -> bool,
) -> alloc::vec::Vec<usize> {
    let picked: alloc::vec::Vec<bool> = ix.accounts.iter().map(|acc| derived(ix, acc)).collect();
    let mut placed = alloc::vec![false; picked.len()];
    // Whether every picked account the seeds of `acc` name is placed.
    let ready = |acc: &crate::AccountEntry, placed: &[bool]| {
        acc.seeds
            .iter()
            .all(|seed| match crate::classify_seed(seed) {
                crate::SeedPart::Account(name) => ix
                    .accounts
                    .iter()
                    .zip(picked.iter().zip(placed))
                    .all(|(other, (picked, placed))| other.name != name || !picked || *placed),
                _ => true,
            })
    };
    let mut order = alloc::vec::Vec::with_capacity(picked.len());
    loop {
        let next = ix
            .accounts
            .iter()
            .enumerate()
            .position(|(at, acc)| picked[at] && !placed[at] && ready(acc, &placed));
        match next {
            Some(at) => {
                placed[at] = true;
                order.push(at);
            }
            None => break,
        }
    }
    order
}

/// Whether a group's keys go by the group's own name: it has one, and the
/// first group of that name in the program has the same accounts. Two
/// groups that share a name and differ are told apart by where they sit.
pub(crate) fn group_keys_take_group_name(
    prog: &ProgramManifest,
    group: &crate::AccountGroupDescriptor,
) -> bool {
    if group.group.is_empty() {
        return false;
    }
    prog.instructions
        .iter()
        .flat_map(|ix| ix.typed_groups().iter())
        .find(|other| other.group == group.group)
        .is_none_or(|first| first.accounts == group.accounts)
}

/// Whether `group`, a typed group of `ix`, is the first in the program to
/// go by its keys' name, which is where the interface is written.
pub(crate) fn group_keys_are_new(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
) -> bool {
    if !group_keys_take_group_name(prog, group) {
        return true;
    }
    prog.instructions
        .iter()
        .flat_map(|other_ix| {
            other_ix
                .typed_groups()
                .iter()
                .map(move |other| (other_ix, other))
        })
        .find(|(_, other)| other.group == group.group)
        .is_none_or(|(first_ix, first)| first_ix.name == ix.name && first.name == group.name)
}

/// What a group's keys are named after, for a generator to spell in its
/// own case in front of `Keys`: the group, or the instruction and the
/// field when the group's name cannot be used.
pub(crate) fn group_keys_name_parts(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
) -> (&'static str, &'static str) {
    if group_keys_take_group_name(prog, group) {
        (group.group, "")
    } else {
        (ix.name, group.name)
    }
}

/// `TitleKeys` for a group named `Title`, and the instruction and field in
/// its place when the group's name cannot be used: `ReprintTitlesKeys`.
fn ts_group_keys_name(
    names: &Roll,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
) -> alloc::string::String {
    let (first, second) = group_keys_name_parts(prog, ix, group);
    names.name(
        Owner::group(first, second),
        format_args!(
            "{}{}Keys",
            TsIdentifier::Type(first),
            TsIdentifier::Type(second)
        ),
    )
}

/// An owner's name as TypeScript writes a type, a value and a constant.
fn ts_cases(name: &str) -> [alloc::string::String; 3] {
    let cased = |write: fn(&mut fmt::Formatter<'_>, &str) -> fmt::Result| {
        alloc::format!("{}", Rendered(|f: &mut fmt::Formatter<'_>| write(f, name)))
    };
    [
        cased(write_pascal),
        cased(write_camel),
        cased(write_upper_snake),
    ]
}

/// The names of the web3.js modules, settled. `index.ts` exports every
/// module's names from one place, so the modules are one list of names,
/// and a module written on its own has the names it has beside the
/// others.
fn ts_names(prog: &ProgramManifest) -> Result<Roll, fmt::Error> {
    roll::heard(crate::reserved::TYPESCRIPT_KEPT, &|f, names| {
        write_ts_client(f, prog, names)
    })
}

/// The names of the Kit client, settled.
fn kit_names(prog: &ProgramManifest) -> Result<Roll, fmt::Error> {
    roll::heard(crate::reserved::KIT_KEPT, &|f, names| {
        write!(f, "{}", TsKitClientNamed(prog, names))
    })
}

/// The web3.js bundle: every module, in the order the roll hears them.
fn write_ts_client(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    names: &Roll,
) -> fmt::Result {
    writeln!(f, "=== types.ts ===")?;
    write!(f, "{}", TsTypes(prog))?;
    writeln!(f)?;

    writeln!(f, "=== accounts.ts ===")?;
    write!(f, "{}", TsAccountsNamed(prog, names))?;
    writeln!(f)?;

    writeln!(f, "=== instructions.ts ===")?;
    write!(f, "{}", TsInstructionsNamed(prog, names))?;
    writeln!(f)?;

    writeln!(f, "=== events.ts ===")?;
    write!(f, "{}", TsEventsNamed(prog, names))?;
    writeln!(f)?;

    writeln!(f, "=== index.ts ===")?;
    write!(f, "{}", TsIndex(prog))?;
    writeln!(f)?;
    writeln!(f, "=== transactions.ts ===")?;
    f.write_str(TS_TRANSACTIONS_MODULE)?;
    writeln!(f)?;
    writeln!(f, "=== intents.ts ===")?;
    f.write_str(ts_intents_module())
}

/// What a generated TypeScript client calls an instruction's arguments,
/// its accounts and its builder. The CLI writes modules of its own beside
/// the client's and names these through it, so a use there is spelled as
/// the definition is.
pub struct TsNames(Roll);

impl TsNames {
    /// The names of the web3.js modules.
    pub fn web3(prog: &ProgramManifest) -> Result<Self, fmt::Error> {
        ts_names(prog).map(Self)
    }

    /// The names of the Kit client.
    pub fn kit(prog: &ProgramManifest) -> Result<Self, fmt::Error> {
        kit_names(prog).map(Self)
    }

    fn of(&self, ix: &InstructionDescriptor) -> Spelled<'_> {
        Spelled::new(&self.0, Owner::instruction(ix.name), ts_cases(ix.name))
    }

    /// `DrawArgs`, for an instruction that takes arguments.
    pub fn args(&self, ix: &InstructionDescriptor) -> alloc::string::String {
        self.of(ix).pascal("", "Args")
    }

    /// `DrawAccounts`.
    pub fn accounts(&self, ix: &InstructionDescriptor) -> alloc::string::String {
        self.of(ix).pascal("", "Accounts")
    }

    /// `createDrawInstruction`.
    pub fn builder(&self, ix: &InstructionDescriptor) -> alloc::string::String {
        self.of(ix).pascal("create", "Instruction")
    }

    /// `DrawResolvableAccounts`, which the CLI writes after the Kit client
    /// when it finds addresses for the instruction.
    pub fn resolvable_accounts(&self, ix: &InstructionDescriptor) -> alloc::string::String {
        self.of(ix).pascal("", "ResolvableAccounts")
    }

    /// `resolveDrawAccounts`, written with the type above.
    pub fn resolver(&self, ix: &InstructionDescriptor) -> alloc::string::String {
        self.of(ix).pascal("resolve", "Accounts")
    }

    /// `createDrawInstructionResolved`, the Kit builder that finds the
    /// addresses first.
    pub fn resolving_builder(&self, ix: &InstructionDescriptor) -> alloc::string::String {
        self.of(ix).pascal("create", "InstructionResolved")
    }
}

/// The caller's side of one account group in TypeScript: a key for each
/// account, named as the group's fields are.
fn write_ts_group_keys(
    f: &mut fmt::Formatter<'_>,
    names: &Roll,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
    kit: bool,
) -> fmt::Result {
    writeln!(
        f,
        "/** The accounts of one group of `{}`, in the order the program takes them. */",
        if group.group.is_empty() {
            group.name
        } else {
            group.group
        }
    )?;
    write!(f, "export interface ")?;
    f.write_str(&ts_group_keys_name(names, prog, ix, group))?;
    writeln!(f, " {{")?;
    for account in group.accounts {
        // An account at a fixed address is the builder's to write.
        if group_account_fixed(group, account).is_some() {
            continue;
        }
        let asked = group_asked_variants(group, account);
        write!(f, "  ")?;
        write_camel(f, account.name)?;
        writeln!(
            f,
            ": {};",
            match (kit, account.signer || !asked.is_empty()) {
                (false, _) => "PublicKey",
                (true, true) => "Address | TransactionSigner",
                (true, false) => "Address",
            }
        )?;
        write_ts_variant_field(f, account.name, false, asked)?;
    }
    writeln!(f, "}}")
}

/// The field of an instruction's accounts that takes one run of groups.
fn write_ts_group_field(
    f: &mut fmt::Formatter<'_>,
    names: &Roll,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
) -> fmt::Result {
    write!(f, "  ")?;
    write_camel(f, group.name)?;
    write!(f, ": readonly ")?;
    f.write_str(&ts_group_keys_name(names, prog, ix, group))?;
    writeln!(f, "[];")
}

/// Refuse a wrong number of groups where the instruction is built, by the
/// count the program would refuse it by.
fn write_ts_group_count_check(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
    error: &str,
) -> fmt::Result {
    let check = |f: &mut fmt::Formatter<'_>, test: &str, words: &str, count: u16| {
        write!(f, "  if (accounts.")?;
        write_camel(f, group.name)?;
        write!(
            f,
            ".length {test} {count}) throw new {error}(\"{} accepts {words} {count} ",
            ix.name
        )?;
        write_camel(f, group.name)?;
        writeln!(f, "\");")
    };
    if group.min == group.max {
        return check(f, "!==", "exactly", group.max);
    }
    if group.min > 0 {
        check(f, "<", "at least", group.min)?;
    }
    check(f, ">", "at most", group.max)
}

/// Push the metas of every group passed, each account with the flags its
/// group declares.
fn write_ts_group_metas(
    f: &mut fmt::Formatter<'_>,
    group: &crate::AccountGroupDescriptor,
    kit: bool,
) -> fmt::Result {
    write!(f, "  for (const group of accounts.")?;
    write_camel(f, group.name)?;
    writeln!(f, ") {{")?;
    writeln!(f, "    {}.push(", if kit { "metas" } else { "keys" })?;
    for account in group.accounts {
        let fixed = group_account_fixed(group, account);
        if kit {
            match fixed {
                Some(address) => write!(f, "      kitAccountMeta(address(\"{address}\")")?,
                None => {
                    write!(f, "      kitAccountMeta(group.")?;
                    write_camel(f, account.name)?;
                }
            }
            writeln!(
                f,
                ", programId, {}, {}, false),",
                TsSigns::in_group(group, account),
                account.writable
            )?;
        } else {
            match fixed {
                Some(address) => write!(f, "      {{ pubkey: new PublicKey(\"{address}\")")?,
                None => {
                    write!(f, "      {{ pubkey: group.")?;
                    write_camel(f, account.name)?;
                }
            }
            writeln!(
                f,
                ", isSigner: {}, isWritable: {} }},",
                TsSigns::in_group(group, account),
                account.writable
            )?;
        }
    }
    writeln!(f, "    );")?;
    writeln!(f, "  }}")
}

/// An integer argument of an instruction that is a seed of one of its
/// addresses.
pub(crate) struct IntegerSeed<'a> {
    /// The argument.
    pub arg: &'a ArgDescriptor,
    /// The integer it is, as Rust spells it: `u16`, `i64`.
    pub kind: &'static str,
    /// Its width in bytes.
    pub width: usize,
    /// Whether the seed is its big-endian bytes. The wire is little-endian
    /// either way.
    pub big_endian: bool,
}

/// The integer argument behind a seed spelled `round.to_le_bytes()` or
/// `&round.to_be_bytes()`, when a client can encode it.
///
/// The seed names the argument, and the program macro refuses a context
/// whose arguments differ from the handler's in name or order, so the name
/// finds it. A client knows the bytes when the argument is an integer of
/// its width, which the argument's type declares or the handler spells
/// ([`ArgDescriptor::scalar`]). A name that is also an account of the
/// instruction is not read as either.
pub(crate) fn integer_seed<'a>(
    ix: &'a InstructionDescriptor,
    seed: &str,
) -> Option<IntegerSeed<'a>> {
    let crate::SeedPart::Arg(name) = crate::classify_seed(seed) else {
        return None;
    };
    if ix.accounts.iter().any(|account| account.name == name) {
        return None;
    }
    let arg = ix.args.iter().find(|arg| arg.name == name)?;
    let scalar = arg.scalar().filter(|scalar| scalar.is_integer())?;
    Some(IntegerSeed {
        arg,
        kind: scalar.name(),
        width: usize::from(scalar.size()),
        big_endian: crate::seed_is_big_endian(seed),
    })
}

/// Whether a generated builder derives `acc` itself: every seed is plain
/// ([`seed_is_plain`]) or an integer argument of the instruction
/// ([`integer_seed`]).
///
/// The Rust and Kotlin builders derive these, the Python module does in
/// `account_metas`, and the C header has a function that finds each one.
/// The Go client prints the seeds for a host that derives. The TypeScript
/// builder stays on [`account_is_auto_pda`].
///
/// An account whose seeds lead back to it ([`seeds_lead_back`]) has no
/// address a builder can find, and is the caller's to pass. A builder
/// writes the rest in the order [`derive_order`] gives.
pub(crate) fn account_is_derived(ix: &InstructionDescriptor, acc: &crate::AccountEntry) -> bool {
    seeds_are_read(ix, acc) && !seeds_lead_back(ix, acc, seeds_are_read)
}

/// The address the manifest fixes for `acc`, in base58. The account is at
/// that address whoever calls, so a builder writes it and does not ask.
///
/// A row with seeds has none: the seeds say where the account is.
pub(crate) fn account_fixed_address(acc: &crate::AccountEntry) -> Option<crate::Base58Address> {
    match acc.address {
        Some(address) if !acc.is_pda() => Some(crate::Base58Address(address)),
        _ => None,
    }
}

/// Whether `acc` is the program the instruction is for: the instruction's
/// context pins it to the program id ([`crate::is_executing_program`]),
/// as an `event_cpi` context pins its `event_program`. The name has to be
/// the one account of the context with that name, and an optional account
/// is never one: leaving it out is a second address it can have.
pub(crate) fn account_is_program(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> bool {
    if acc.is_pda() || acc.address.is_some() {
        return false;
    }
    let Some(context) = prog.instruction_context(ix) else {
        return false;
    };
    let mut rows = context.accounts.iter().filter(|row| row.name == acc.name);
    match (rows.next(), rows.next()) {
        (Some(row), None) => !row.optional && crate::is_executing_program(row.expected_address),
        _ => false,
    }
}

/// Whether `acc` may be left out of a call. An account left out is passed
/// as the program's own address, and signs nothing whatever variant is
/// named for it.
pub(crate) fn account_is_optional(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> bool {
    let Some(context) = prog.instruction_context(ix) else {
        return false;
    };
    let mut rows = context.accounts.iter().filter(|row| row.name == acc.name);
    matches!((rows.next(), rows.next()), (Some(row), None) if row.optional)
}

/// What a builder writes for an account it does not ask for and does not
/// derive.
#[derive(Clone, Copy)]
pub(crate) enum Fixed {
    /// The address in the account's row.
    Address(crate::Base58Address),
    /// The program the instruction is for.
    Program,
}

/// The address a builder writes for `acc` without asking: the one the
/// manifest fixes ([`account_fixed_address`]), or the program's own
/// ([`account_is_program`]).
pub(crate) fn account_fixed(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> Option<Fixed> {
    match account_fixed_address(acc) {
        Some(address) => Some(Fixed::Address(address)),
        None if account_is_program(prog, ix, acc) => Some(Fixed::Program),
        None => None,
    }
}

/// Whether a generated builder places `acc` itself: from its seeds
/// ([`account_is_derived`]), from an address recipe of the manifest
/// ([`account_recipe`]) or at an address it writes without asking
/// ([`account_fixed`]). The caller is asked for every other account.
///
/// The Rust and Kotlin builders ask this. The Python module writes the
/// same three into its rows.
pub(crate) fn account_is_placed(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> bool {
    account_is_derived(ix, acc)
        || account_fixed(prog, ix, acc).is_some()
        || account_recipe(prog, ix, acc).is_some()
}

/// Whether exactly one account of `ix` is named `name`.
fn named_once(ix: &InstructionDescriptor, name: &str) -> bool {
    ix.accounts
        .iter()
        .filter(|account| account.name == name)
        .count()
        == 1
}

/// The integer argument behind a recipe's seed, when a client can encode
/// it: the argument at that place is an integer, as wide as the seed says
/// and signed as it says.
pub(crate) fn recipe_integer<'a>(
    ix: &'a InstructionDescriptor,
    seed: &RecipeSeed<'_>,
) -> Option<IntegerSeed<'a>> {
    let RecipeSeed::Integer {
        argument,
        bits,
        signed,
        big_endian,
    } = *seed
    else {
        return None;
    };
    let arg = ix.args.get(argument)?;
    let scalar = arg.scalar().filter(|scalar| scalar.is_integer())?;
    let kind = scalar.name();
    let width = usize::from(scalar.size());
    (width * 8 == usize::from(bits) && kind.starts_with('i') == signed).then_some(IntegerSeed {
        arg,
        kind,
        width,
        big_endian,
    })
}

/// The address recipe of the manifest for `acc`, when it is one a builder
/// can follow.
///
/// The row comes first: an account the row derives
/// ([`account_is_derived`]) or fixes ([`account_fixed`]) has no recipe
/// here. Neither has one that may be left out, one the caller names a
/// variant for, or one that shares its name or its recipe with another.
///
/// The recipe has at most fifteen seeds of at most 32 bytes. Each account
/// it names, as a seed or as the program, is one account of the
/// instruction that is always passed: a seed that may be the program's
/// own address in place of the account is no seed of an address outside
/// the program. Each argument it names is an integer of the width and
/// sign the seed says ([`recipe_integer`]).
fn recipe_that_holds<'p>(
    prog: &'p ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> Option<&'p AddressRecipe<'static>> {
    if prog.address_recipes.is_empty()
        || account_is_derived(ix, acc)
        || account_fixed(prog, ix, acc).is_some()
        || account_is_optional(prog, ix, acc)
        || !account_asked_variants(prog, ix, acc).is_empty()
        || !named_once(ix, acc.name)
    {
        return None;
    }
    let mut recipes = prog
        .address_recipes
        .iter()
        .filter(|recipe| recipe.instruction == ix.name && recipe.account == acc.name);
    let recipe = recipes.next()?;
    if recipes.next().is_some() {
        return None;
    }
    let passed = |name: &str| {
        named_once(ix, name)
            && !ix
                .accounts
                .iter()
                .any(|account| account.name == name && account_is_optional(prog, ix, account))
    };
    let program = match recipe.program {
        RecipeProgram::Executing | RecipeProgram::Address(_) => true,
        RecipeProgram::Account(name) => passed(name),
    };
    let seeds = recipe.seeds.len() <= 15
        && recipe.seeds.iter().all(|seed| match seed {
            RecipeSeed::Bytes(bytes) => bytes.len() <= 32,
            RecipeSeed::Address(_) => true,
            RecipeSeed::Account(name) => passed(name),
            RecipeSeed::Integer { .. } => recipe_integer(ix, seed).is_some(),
        });
    (program && seeds).then_some(recipe)
}

/// The accounts whose addresses a builder reads to find `acc`: the ones
/// `recipe` names, as the program or as a seed, or the ones the row's
/// seeds name when the row derives the account. None for an account the
/// caller passes.
fn accounts_read(
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
    recipe: Option<&AddressRecipe<'static>>,
) -> alloc::vec::Vec<&'static str> {
    match recipe {
        Some(recipe) => {
            let program = match recipe.program {
                RecipeProgram::Account(name) => Some(name),
                RecipeProgram::Executing | RecipeProgram::Address(_) => None,
            };
            program
                .into_iter()
                .chain(recipe.seeds.iter().filter_map(|seed| match *seed {
                    RecipeSeed::Account(name) => Some(name),
                    _ => None,
                }))
                .collect()
        }
        None if account_is_derived(ix, acc) => acc
            .seeds
            .iter()
            .filter_map(|seed| match crate::classify_seed(seed) {
                crate::SeedPart::Account(name) => Some(name),
                _ => None,
            })
            .collect(),
        None => alloc::vec::Vec::new(),
    }
}

/// Whether `recipe`, the one that holds for `acc`, leads back to `acc`:
/// it names `acc`, or names an account a builder would find from an
/// address that does, through a row's seeds or through another recipe.
///
/// Such an address is a seed of its own and no builder can find it. The
/// rows are settled before any recipe is read
/// ([`account_is_derived`]), so the recipe is what gives way: its
/// account stays with the caller, and a row that names that account
/// derives from the key the caller passes.
fn recipe_leads_back(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
    recipe: &AddressRecipe<'static>,
) -> bool {
    fn walk(
        prog: &ProgramManifest,
        ix: &InstructionDescriptor,
        read: &[&str],
        target: &str,
        seen: &mut [u64; 4],
    ) -> bool {
        for name in read {
            if *name == target {
                return true;
            }
            let Some((at, next)) = ix
                .accounts
                .iter()
                .enumerate()
                .find(|(_, account)| account.name == *name)
            else {
                continue;
            };
            // More accounts than an instruction can take. Nothing is
            // claimed for those.
            let Some(word) = seen.get_mut(at / 64) else {
                return true;
            };
            let bit = 1u64 << (at % 64);
            if *word & bit != 0 {
                continue;
            }
            *word |= bit;
            let further = accounts_read(ix, next, recipe_that_holds(prog, ix, next));
            if walk(prog, ix, &further, target, seen) {
                return true;
            }
        }
        false
    }
    walk(
        prog,
        ix,
        &accounts_read(ix, acc, Some(recipe)),
        acc.name,
        &mut [0; 4],
    )
}

/// The address recipe of the manifest that finds `acc`, an account of
/// `ix` its row does not place: an associated token account, an address
/// derived under another program, one with an address among its seeds
/// ([`crate::placement::AddressRecipe`]).
///
/// A recipe is read when it holds ([`recipe_that_holds`]) and does not
/// lead back to its own account ([`recipe_leads_back`]). Any other
/// leaves the account with the caller, so a builder never writes an
/// address the program would refuse.
///
/// The Rust and Kotlin builders derive these, the Python module does in
/// `account_metas`, the C and Go clients have functions that find each one, and
/// the Codama IDL hands them over as defaults. The TypeScript clients
/// read the document's recipes above their builders.
pub(crate) fn account_recipe<'p>(
    prog: &'p ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> Option<&'p AddressRecipe<'static>> {
    let recipe = recipe_that_holds(prog, ix, acc)?;
    (!recipe_leads_back(prog, ix, acc, recipe)).then_some(recipe)
}

/// Seed operands shared by client backends that lower an address to native code.
pub(crate) enum AddressOperand<'a> {
    Bytes(alloc::borrow::Cow<'a, [u8]>),
    Account(&'a str),
    Integer(IntegerSeed<'a>),
}

/// Normalize a validated row or recipe once, preserving the seed order and byte order.
pub(crate) fn address_operands<'a>(
    ix: &'a InstructionDescriptor,
    account: &'a crate::AccountEntry,
    recipe: Option<&'a AddressRecipe<'static>>,
) -> Option<alloc::vec::Vec<AddressOperand<'a>>> {
    use crate::placement::RecipeSeed;
    use alloc::borrow::Cow;
    match recipe {
        Some(recipe) => recipe
            .seeds
            .iter()
            .map(|seed| {
                Some(match seed {
                    RecipeSeed::Bytes(bytes) => AddressOperand::Bytes(Cow::Borrowed(*bytes)),
                    RecipeSeed::Address(key) => AddressOperand::Bytes(Cow::Borrowed(&key[..])),
                    RecipeSeed::Account(name) => AddressOperand::Account(name),
                    RecipeSeed::Integer { .. } => {
                        AddressOperand::Integer(recipe_integer(ix, seed)?)
                    }
                })
            })
            .collect(),
        None => account
            .seeds
            .iter()
            .map(|seed| {
                Some(match crate::classify_seed(seed) {
                    crate::SeedPart::Literal(text) => {
                        AddressOperand::Bytes(Cow::Borrowed(text.as_bytes()))
                    }
                    crate::SeedPart::Bytes(hex) => {
                        AddressOperand::Bytes(Cow::Owned(crate::seed_hex_bytes(hex).collect()))
                    }
                    crate::SeedPart::Account(name) => AddressOperand::Account(name),
                    crate::SeedPart::Arg(_) => AddressOperand::Integer(integer_seed(ix, seed)?),
                    crate::SeedPart::Unknown(_) => return None,
                })
            })
            .collect(),
    }
}

/// The accounts of `ix` a builder finds, by index, in an order it can
/// find them in: the ones their rows derive ([`account_is_derived`]) and
/// the ones a recipe finds ([`account_recipe`]), each after every found
/// account it reads.
///
/// With no recipe in the manifest this is
/// [`derive_order`]`(ix, account_is_derived)`. Where the seeds leave a
/// choice the row's order is kept.
pub(crate) fn find_order(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
) -> alloc::vec::Vec<usize> {
    // What each found account reads, and `None` for one that is passed.
    let read: alloc::vec::Vec<Option<alloc::vec::Vec<&str>>> = ix
        .accounts
        .iter()
        .map(|acc| {
            let recipe = account_recipe(prog, ix, acc);
            (recipe.is_some() || account_is_derived(ix, acc))
                .then(|| accounts_read(ix, acc, recipe))
        })
        .collect();
    let mut placed = alloc::vec![false; read.len()];
    let mut order = alloc::vec::Vec::with_capacity(read.len());
    loop {
        let next = read.iter().zip(&placed).position(|(names, done)| {
            !*done
                && names.as_ref().is_some_and(|names| {
                    names.iter().all(|name| {
                        ix.accounts.iter().zip(read.iter().zip(&placed)).all(
                            |(other, (found, done))| {
                                other.name != *name || found.is_none() || *done
                            },
                        )
                    })
                })
        });
        match next {
            Some(at) => {
                if let Some(done) = placed.get_mut(at) {
                    *done = true;
                }
                order.push(at);
            }
            None => break,
        }
    }
    order
}

/// The variants a builder asks its caller to choose between for `acc`:
/// [`crate::AccountEntry::asked_variants`], for an account the caller
/// passes. A derived or fixed account is not passed, and an instruction
/// that already has an account named `<name>_as` keeps that name.
///
/// A generated accounts type has a field beside the account for it, named
/// after the account with `As` or `_as`. A tool that wraps a generated
/// builder reads the same rule here.
pub fn account_asked_variants(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> &'static [crate::ChoiceVariant] {
    let taken = |name: &str| name.strip_suffix("_as") == Some(acc.name);
    if acc.is_pda()
        || account_fixed(prog, ix, acc).is_some()
        || ix.accounts.iter().any(|other| taken(other.name))
        || ix.typed_groups().iter().any(|group| taken(group.name))
    {
        return &[];
    }
    acc.asked_variants()
}

/// The same for an account of an account group.
pub fn group_asked_variants(
    group: &crate::AccountGroupDescriptor,
    account: &crate::GroupAccountDescriptor,
) -> &'static [crate::ChoiceVariant] {
    let taken = |name: &str| name.strip_suffix("_as") == Some(account.name);
    if group.accounts.iter().any(|other| taken(other.name)) {
        return &[];
    }
    crate::ChoiceVariant::asked(account.signer, account.variants)
}

/// The address a builder writes for `account` of `group` without asking,
/// in base58: [`crate::AccountGroupDescriptor::fixed_address`], which has
/// the rule.
pub(crate) fn group_account_fixed(
    group: &crate::AccountGroupDescriptor,
    account: &crate::GroupAccountDescriptor,
) -> Option<crate::Base58Address> {
    group.fixed_address(account).map(crate::Base58Address)
}

/// How a TypeScript builder writes an account's signer flag: the flag its
/// row carries, or a test of the variant the caller named.
struct TsSigns {
    /// What holds the field: `accounts`, or `group` inside a group.
    owner: &'static str,
    name: &'static str,
    signer: bool,
    asked: &'static [crate::ChoiceVariant],
}

impl TsSigns {
    fn of(prog: &ProgramManifest, ix: &InstructionDescriptor, acc: &crate::AccountEntry) -> Self {
        Self {
            owner: "accounts",
            name: acc.name,
            signer: acc.signer,
            asked: account_asked_variants(prog, ix, acc),
        }
    }

    fn in_group(
        group: &crate::AccountGroupDescriptor,
        account: &crate::GroupAccountDescriptor,
    ) -> Self {
        Self {
            owner: "group",
            name: account.name,
            signer: account.signer,
            asked: group_asked_variants(group, account),
        }
    }
}

impl fmt::Display for TsSigns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.asked.is_empty() {
            return write!(f, "{}", self.signer);
        }
        let signing = self.asked.iter().filter(|variant| variant.signer);
        let several = signing.clone().count() > 1;
        if several {
            write!(f, "(")?;
        }
        for (i, variant) in signing.enumerate() {
            if i > 0 {
                write!(f, " || ")?;
            }
            write!(f, "{}.", self.owner)?;
            write_camel(f, self.name)?;
            write!(f, "As === \"{}\"", variant.name)?;
        }
        if several {
            write!(f, ")")?;
        }
        Ok(())
    }
}

/// The field that names the variant an account is passed as, written after
/// the account's own field. Nothing when no variant is asked for.
fn write_ts_variant_field(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    optional: bool,
    asked: &[crate::ChoiceVariant],
) -> fmt::Result {
    if asked.is_empty() {
        return Ok(());
    }
    write!(f, "  /** Which variant `")?;
    write_camel(f, name)?;
    writeln!(f, "` is passed as. One that signs makes it a signer. */")?;
    write!(f, "  ")?;
    write_camel(f, name)?;
    write!(f, "As{}: ", if optional { "?" } else { "" })?;
    for (i, variant) in asked.iter().enumerate() {
        if i > 0 {
            write!(f, " | ")?;
        }
        write!(f, "\"{}\"", variant.name)?;
    }
    writeln!(f, ";")
}

/// Write a human-readable summary of an account's classified PDA seeds, e.g.
/// `vault: literal "vault", account authority, arg round as u64
/// little-endian`. The dependency-free generators (Go / Python / C, which
/// carry no PDA-derivation crypto) emit this as a comment so a host using a
/// real Solana SDK knows exactly what to derive.
pub(crate) fn write_seed_plan(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> fmt::Result {
    write!(f, "{}:", acc.name)?;
    for (i, seed) in acc.seeds.iter().enumerate() {
        write!(f, "{}", if i == 0 { " " } else { ", " })?;
        match crate::classify_seed(seed) {
            crate::SeedPart::Literal(text) => write!(f, "literal \"{}\"", text)?,
            crate::SeedPart::Bytes(digits) => write!(f, "bytes 0x{}", digits)?,
            crate::SeedPart::Account(name) => write!(f, "account {}", name)?,
            crate::SeedPart::Arg(name) => match integer_seed(ix, seed) {
                Some(integer) => write!(
                    f,
                    "arg {} as {} {}-endian",
                    name,
                    integer.kind,
                    if integer.big_endian { "big" } else { "little" }
                )?,
                None => write!(f, "arg {}", name)?,
            },
            crate::SeedPart::Unknown(expr) => write!(f, "expr {}", expr)?,
        }
    }
    Ok(())
}

/// The bytes of a recipe's seed as text, when they are text every
/// language spells the same way between quotes: letters, digits and
/// `_-.:/ `, and at least one of them. A builder writes such a seed as a
/// string, the way a row's literal reads, and any other seed byte by
/// byte.
pub(crate) fn plain_seed_text(bytes: &[u8]) -> Option<&str> {
    let plain = !bytes.is_empty()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:/ ".contains(byte));
    if plain {
        core::str::from_utf8(bytes).ok()
    } else {
        None
    }
}

/// The same summary for an account an address recipe finds
/// ([`account_recipe`]): its seeds, then the program they are derived
/// under when that is not the program itself, e.g. `vault: account owner,
/// address TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA, account mint, under
/// ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL`.
pub(crate) fn write_recipe_plan(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    recipe: &AddressRecipe<'_>,
) -> fmt::Result {
    write!(f, "{}:", recipe.account)?;
    for (i, seed) in recipe.seeds.iter().enumerate() {
        write!(f, "{}", if i == 0 { " " } else { ", " })?;
        match seed {
            RecipeSeed::Bytes(bytes) => match plain_seed_text(bytes) {
                Some(text) => write!(f, "literal \"{}\"", text)?,
                None => {
                    write!(f, "bytes 0x")?;
                    for byte in *bytes {
                        write!(f, "{byte:02x}")?;
                    }
                }
            },
            RecipeSeed::Address(address) => {
                write!(f, "address {}", crate::Base58Address(*address))?;
            }
            RecipeSeed::Account(name) => write!(f, "account {}", name)?,
            RecipeSeed::Integer { argument, .. } => match recipe_integer(ix, seed) {
                Some(integer) => write!(
                    f,
                    "arg {} as {} {}-endian",
                    integer.arg.name,
                    integer.kind,
                    if integer.big_endian { "big" } else { "little" }
                )?,
                None => write!(f, "arg {}", argument)?,
            },
        }
    }
    let join = if recipe.seeds.is_empty() { " " } else { ", " };
    match recipe.program {
        RecipeProgram::Executing => Ok(()),
        RecipeProgram::Address(address) => {
            write!(f, "{join}under {}", crate::Base58Address(address))
        }
        RecipeProgram::Account(name) => write!(f, "{join}under account {}", name),
    }
}

fn write_camel(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    let mut capitalize_next = false;
    let mut first = true;
    for c in name.chars() {
        if c == '_' || c == '-' {
            capitalize_next = true;
        } else if capitalize_next {
            for uc in c.to_uppercase() {
                write!(f, "{}", uc)?;
            }
            capitalize_next = false;
        } else if first {
            for lc in c.to_lowercase() {
                write!(f, "{}", lc)?;
            }
            first = false;
        } else {
            write!(f, "{}", c)?;
        }
    }
    Ok(())
}

/// `name` in camel case.
fn camel_case(name: &str) -> alloc::string::String {
    alloc::format!(
        "{}",
        Rendered(|f: &mut fmt::Formatter<'_>| write_camel(f, name))
    )
}

/// What a generated TypeScript function calls the local it binds for each
/// of `names`, in their order: the name in camel case, unless that is a
/// word the language keeps or one the generated functions use themselves
/// (`data`, `view`, `accounts`). Such a name takes underscores after it
/// until it is none of the others.
///
/// A property is never escaped: any word is a legal one.
pub fn typescript_locals<'a>(
    names: impl Iterator<Item = &'a str>,
) -> alloc::vec::Vec<alloc::string::String> {
    let camels: alloc::vec::Vec<alloc::string::String> = names.map(camel_case).collect();
    camels
        .iter()
        .map(|name| crate::reserved::typescript_local(name, &camels))
        .collect()
}

/// Render a name using the same conventions as the generated TypeScript SDK.
pub enum TsIdentifier<'a> {
    Type(&'a str),
    Member(&'a str),
}

impl fmt::Display for TsIdentifier<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Type(name) => write_pascal(f, name),
            Self::Member(name) => write_camel(f, name),
        }
    }
}

// ---------------------------------------------------------------------------
// TypeScript Accounts
// ---------------------------------------------------------------------------

/// Generates `accounts.ts` content from a `ProgramManifest`.
pub struct TsAccounts<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for TsAccounts<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", TsAccountsNamed(self.0, &ts_names(self.0)?))
    }
}

/// `accounts.ts`, written with the names the modules settled on.
struct TsAccountsNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for TsAccountsNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;

        writeln!(f, "// Auto-generated by hopper client gen --ts")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(f, "import {{ PublicKey }} from \"@solana/web3.js\";")?;
        writeln!(f)?;

        write_ts_accounts(f, prog, self.1, false)
    }
}

fn write_ts_accounts(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    names: &Roll,
    kit: bool,
) -> fmt::Result {
    // Header/compact account constants
    writeln!(f, "/** Hopper account header size in bytes. */")?;
    writeln!(f, "export const HEADER_SIZE = {};", HOPPER_HEADER_SIZE)?;
    writeln!(
        f,
        "/** Compact account body starts immediately after the discriminator byte. */"
    )?;
    writeln!(f, "export const COMPACT_BODY_OFFSET = 1;")?;
    writeln!(f)?;
    // Offset of the 8-byte LAYOUT_ID fingerprint within the
    // Hopper header. Clients read bytes [4, 12) to assert the
    // account matches the expected layout before decoding.
    writeln!(
        f,
        "/** Byte offset of the 8-byte layout fingerprint in a Hopper account header. */"
    )?;
    writeln!(f, "export const LAYOUT_ID_OFFSET = 4;")?;
    writeln!(f, "/** Byte length of the layout fingerprint. */")?;
    writeln!(f, "export const LAYOUT_ID_LENGTH = 8;")?;
    writeln!(f)?;
    writeln!(
        f,
        "export type AccountEncoding = \"headered\" | \"compact\"{};",
        if prog.layouts.iter().any(|m| m.has_tag0()) {
            " | \"bare\""
        } else {
            ""
        }
    )?;
    writeln!(f)?;
    writeln!(f, "export interface LayoutIdentity {{")?;
    writeln!(f, "  name: string;")?;
    writeln!(f, "  encoding: AccountEncoding;")?;
    writeln!(f, "  disc: number;")?;
    writeln!(f, "  size: number;")?;
    writeln!(f, "  hasDynamicTail: boolean;")?;
    writeln!(f, "  layoutId: string;")?;
    writeln!(f, "}}")?;
    writeln!(f)?;
    writeln!(
        f,
        "export function layoutFingerprint(layout: LayoutIdentity): string {{"
    )?;
    writeln!(f, "  return layout.layoutId;")?;
    writeln!(f, "}}")?;
    writeln!(f)?;
    // Generic layout-fingerprint verifier. Used by every
    // per-layout `assertXxxLayout(data)` generated below.
    writeln!(f, "/**")?;
    writeln!(
        f,
        " * Raise if `data` is not a Hopper account encoding the expected layout."
    )?;
    writeln!(f, " *")?;
    writeln!(
        f,
        " * Reads the eight-byte LAYOUT_ID at the offset for this layout"
    )?;
    writeln!(
        f,
        " * and compares it with `expectedHex` (16 lowercase hex chars)."
    )?;
    writeln!(
        f,
        " * This is the client-side complement to the runtime check `load::<T>()` runs"
    )?;
    writeln!(
        f,
        " * before handing out a typed Ref. Mismatch means the on-chain program was"
    )?;
    writeln!(
        f,
        " * upgraded with a different ABI than the client was generated against."
    )?;
    writeln!(f, " */")?;
    writeln!(
        f,
        "export function assertLayoutId(data: Uint8Array, expectedHex: string): void {{"
    )?;
    let has_short = prog.layouts.iter().any(|m| m.has_short_header());
    if has_short {
        writeln!(f, "  let minimum = HEADER_SIZE;")?;
        writeln!(f, "  switch (expectedHex.toLowerCase()) {{")?;
        for layout in prog.layouts.iter().filter(|m| m.has_short_header()) {
            write!(f, "    case '")?;
            for byte in layout.layout_id {
                write!(f, "{byte:02x}")?;
            }
            writeln!(f, "': minimum = {}; break;", layout.header_len())?;
        }
        writeln!(f, "  }}")?;
        writeln!(
            f,
            "  const idOffset = minimum <= 12 ? minimum - 8 : LAYOUT_ID_OFFSET;"
        )?;
        writeln!(
            f,
            "  if (data.length < minimum) throw new Error('Hopper account too short');"
        )?;
    } else {
        writeln!(f, "  if (data.length < HEADER_SIZE) {{")?;
        writeln!(
            f,
            "    throw new Error(`Hopper account too short: ${{data.length}} < ${{HEADER_SIZE}}`);"
        )?;
        writeln!(f, "  }}")?;
    }
    writeln!(f, "  let actualHex = \"\";")?;
    writeln!(f, "  for (let i = 0; i < LAYOUT_ID_LENGTH; i++) {{")?;
    let id_offset = if has_short {
        "idOffset"
    } else {
        "LAYOUT_ID_OFFSET"
    };
    writeln!(
        f,
        "    actualHex += data[{id_offset} + i].toString(16).padStart(2, \"0\");"
    )?;
    writeln!(f, "  }}")?;
    writeln!(f, "  if (actualHex !== expectedHex.toLowerCase()) {{")?;
    writeln!(f, "    throw new Error(")?;
    writeln!(f, "      `Hopper layout mismatch: account header reports ${{actualHex}}, expected ${{expectedHex}}`,")?;
    writeln!(f, "    );")?;
    writeln!(f, "  }}")?;
    writeln!(f, "}}")?;
    writeln!(f)?;

    writeln!(f, "/**")?;
    writeln!(
        f,
        " * Raise if `data` is not a compact Hopper account for `layout`."
    )?;
    writeln!(f, " *")?;
    writeln!(
        f,
        " * Compact accounts do not store the 8-byte LAYOUT_ID in account data;"
    )?;
    writeln!(
        f,
        " * the fingerprint is carried by the manifest/IDL and exposed through"
    )?;
    writeln!(
        f,
        " * `layoutFingerprint(layout)` while the hot-path bytes prove disc + size policy."
    )?;
    writeln!(f, " */")?;
    writeln!(
        f,
        "export function assertCompactLayout(data: Uint8Array, layout: LayoutIdentity): void {{"
    )?;
    writeln!(f, "  if (data.length < layout.size) {{")?;
    writeln!(f, "    throw new Error(`Hopper compact account too short for ${{layout.name}}: ${{data.length}} < ${{layout.size}}`);")?;
    writeln!(f, "  }}")?;
    writeln!(
        f,
        "  if (!layout.hasDynamicTail && data.length !== layout.size) {{"
    )?;
    writeln!(f, "    throw new Error(`Hopper compact account size mismatch for ${{layout.name}}: ${{data.length}} !== ${{layout.size}}`);")?;
    writeln!(f, "  }}")?;
    writeln!(f, "  if (data[0] !== layout.disc) {{")?;
    writeln!(f, "    throw new Error(`Hopper compact discriminator mismatch for ${{layout.name}}: ${{data[0]}} !== ${{layout.disc}}`);")?;
    writeln!(f, "  }}")?;
    writeln!(f, "}}")?;
    writeln!(f)?;

    for layout in prog.layouts.iter() {
        let n = Spelled::new(names, Owner::layout(layout.name), ts_cases(layout.name));
        // Interface
        write!(f, "export interface ")?;
        f.write_str(&n.pascal("", ""))?;
        writeln!(f, " {{")?;
        for field in layout.fields.iter() {
            write!(f, "  ")?;
            write_camel(f, field.name)?;
            let ty = if kit && canonical_wire_type(field.value_type()) == "Pubkey" {
                "Address"
            } else {
                ts_type(field.value_type())
            };
            writeln!(f, ": {ty};")?;
        }
        writeln!(f, "}}")?;
        writeln!(f)?;

        // Layout fingerprint constant (hex). Pairs with the
        // runtime's `T::LAYOUT_ID` so the client and the program
        // agree on the ABI byte-for-byte.
        write!(f, "export const ")?;
        f.write_str(&n.upper("", "_LAYOUT_ID"))?;
        write!(f, " = \"")?;
        for b in layout.layout_id.iter() {
            write!(f, "{:02x}", b)?;
        }
        writeln!(f, "\";")?;
        writeln!(f)?;

        write!(f, "export const ")?;
        f.write_str(&n.upper("", "_SIZE"))?;
        writeln!(f, " = {};", layout.total_size)?;
        write!(f, "export const ")?;
        f.write_str(&n.upper("", "_ACCOUNT_ENCODING"))?;
        writeln!(
            f,
            ": AccountEncoding = \"{}\";",
            if layout.has_tag0() {
                "bare"
            } else if layout_is_compact(layout) {
                "compact"
            } else {
                "headered"
            }
        )?;
        writeln!(f)?;

        // Discriminator constant
        write!(f, "export const ")?;
        f.write_str(&n.upper("", "_DISC"))?;
        writeln!(f, " = {};", layout.disc)?;
        writeln!(f)?;

        write!(f, "export const ")?;
        f.write_str(&n.upper("", "_LAYOUT"))?;
        writeln!(f, ": LayoutIdentity = {{")?;
        writeln!(f, "  name: \"{}\",", layout.name)?;
        write!(f, "  encoding: ")?;
        f.write_str(&n.upper("", "_ACCOUNT_ENCODING"))?;
        writeln!(f, ",")?;
        write!(f, "  disc: ")?;
        f.write_str(&n.upper("", "_DISC"))?;
        writeln!(f, ",")?;
        write!(f, "  size: ")?;
        f.write_str(&n.upper("", "_SIZE"))?;
        writeln!(f, ",")?;
        writeln!(f, "  hasDynamicTail: {},", layout.has_dynamic_tail)?;
        write!(f, "  layoutId: ")?;
        f.write_str(&n.upper("", "_LAYOUT_ID"))?;
        writeln!(f, ",")?;
        writeln!(f, "}};")?;
        writeln!(f)?;

        // Per-layout assertion helper. Thin wrapper over
        // the headered or compact assertion for convenience at call sites.
        write!(f, "export function ")?;
        f.write_str(&n.pascal("assert", "Layout"))?;
        writeln!(f, "(data: Uint8Array): void {{")?;
        if layout.has_tag0() {
            let size = n.upper("", "_SIZE");
            writeln!(f, "  if (data.length !== {size}) throw new Error(`Hopper account size mismatch for {}: ${{data.length}} !== ${{{size}}}`);", layout.name)?;
            if let Some(tag) = layout.final_tag() {
                writeln!(f, "  if (data[{size} - 1] !== {tag}) throw new Error(\"Hopper final tag mismatch for {}\");", layout.name)?;
                if layout.kept_bump_offset().is_some() {
                    writeln!(f, "  if (data[{size} - 2] === 0) throw new Error(\"Hopper retained bump is zero for {}\");", layout.name)?;
                }
            }
        } else if layout_is_compact(layout) {
            write!(f, "  assertCompactLayout(data, ")?;
            f.write_str(&n.upper("", "_LAYOUT"))?;
            writeln!(f, ");")?;
        } else {
            write!(f, "  assertLayoutId(data, ")?;
            f.write_str(&n.upper("", "_LAYOUT_ID"))?;
            writeln!(f, ");")?;
            if layout.has_tag9() {
                writeln!(f, "  if ((data[0] & 0x{:02x}) !== {}) throw new Error(\"Hopper packed tag mismatch\");",layout.tag9_mask(),layout.initial_tag() & layout.tag9_mask())?;
            } else {
                let version = if layout.has_packed_epoch() {
                    // Epoch zero and one differ only in bit 6. Keep bit 7
                    // in the comparison to reject epochs two and three.
                    "(data[1] & 0xbf)"
                } else {
                    "data[1]"
                };
                writeln!(
                f,
                "  if (data[0] !== {} || {version} !== {}) throw new Error(\"Hopper discriminator or version mismatch\");",
                layout.disc, layout.version
            )?;
            }
        }
        writeln!(f, "}}")?;
        writeln!(f)?;

        // Decoder
        write!(f, "export function ")?;
        f.write_str(&n.pascal("decode", ""))?;
        writeln!(f, "(data: Uint8Array): ")?;
        write!(f, "  ")?;
        f.write_str(&n.pascal("", ""))?;
        writeln!(f, " {{")?;
        write!(f, "  ")?;
        f.write_str(&n.pascal("assert", "Layout"))?;
        writeln!(f, "(data);")?;
        writeln!(f, "  if (data.length < {}) {{", layout.total_size)?;
        writeln!(
            f,
            "    throw new Error(`Data too small for {}: ${{data.length}} < {}`);",
            layout.name, layout.total_size
        )?;
        writeln!(f, "  }}")?;
        writeln!(
            f,
            "  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);"
        )?;
        if kit {
            writeln!(f, "  void view;")?;
        }

        writeln!(f, "  return {{")?;
        for field in layout.fields.iter() {
            let offset = field.offset as usize;
            let end = offset + field.size as usize;
            write!(f, "    ")?;
            write_camel(f, field.name)?;
            write!(f, ": ")?;
            write_ts_decode_expr(f, field.value_type(), offset, end, kit)?;
            writeln!(f, ",")?;
        }
        writeln!(f, "  }};")?;
        writeln!(f, "}}")?;
        writeln!(f)?;
        if kit {
            let fetch = n.pascal("fetch", "");
            let fetch_maybe = n.pascal("fetchMaybe", "");
            let fetch_all = n.pascal("fetchAll", "");
            let decode = n.pascal("decode", "");
            writeln!(
                f,
                "export function {fetch}(rpc: Rpc<GetAccountInfoApi>, account: Address, programId: Address, config?: FetchAccountConfig) {{"
            )?;
            writeln!(
                f,
                "  return fetchKitAccount(rpc, account, programId, {decode}, config);"
            )?;
            writeln!(f, "}}")?;
            writeln!(
                f,
                "export function {fetch_maybe}(rpc: Rpc<GetAccountInfoApi>, account: Address, programId: Address, config?: FetchAccountConfig) {{"
            )?;
            writeln!(
                f,
                "  return fetchMaybeKitAccount(rpc, account, programId, {decode}, config);"
            )?;
            writeln!(f, "}}")?;
            writeln!(
                f,
                "export function {fetch_all}(rpc: Rpc<GetMultipleAccountsApi>, accounts: readonly Address[], programId: Address, config?: FetchAccountsConfig) {{"
            )?;
            writeln!(
                f,
                "  return fetchKitAccounts(rpc, accounts, programId, {decode}, config);"
            )?;
            writeln!(f, "}}")?;
            writeln!(f)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// TypeScript Instructions
// ---------------------------------------------------------------------------

/// Generates `instructions.ts` content from a `ProgramManifest`.
pub struct TsInstructions<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for TsInstructions<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", TsInstructionsNamed(self.0, &ts_names(self.0)?))
    }
}

/// `instructions.ts`, written with the names the modules settled on.
struct TsInstructionsNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for TsInstructionsNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        let names = self.1;

        writeln!(f, "// Auto-generated by hopper client gen --ts")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(
            f,
            "import {{ AccountMeta, PublicKey, TransactionInstruction }} from \"@solana/web3.js\";"
        )?;
        writeln!(f, "import {{ Buffer }} from \"buffer\";")?;
        writeln!(f)?;

        if prog
            .instructions
            .iter()
            .filter_map(|ix| prog.instruction_context(ix))
            .any(|ctx| ctx.accounts.iter().any(|role| role.optional))
        {
            writeln!(f, "{}", include_str!("clientgen/optional_plans.ts"))?;
        }
        for ix in prog.instructions.iter() {
            let n = Spelled::new(names, Owner::instruction(ix.name), ts_cases(ix.name));
            // Args interface
            let ctx = prog.instruction_context(ix);
            let optional = |idx: usize| ctx.is_some_and(|c| c.accounts[idx].optional);
            let has_optional = ctx.is_some_and(|c| c.accounts.iter().any(|a| a.optional));
            if !ix.args.is_empty() {
                write!(f, "export interface ")?;
                f.write_str(&n.pascal("", "Args"))?;
                writeln!(f, " {{")?;
                for arg in ix.args.iter() {
                    write!(f, "  ")?;
                    write_camel(f, arg.name)?;
                    write!(f, ": ")?;
                    write_ts_arg_type(f, arg, false)?;
                    writeln!(f, ";")?;
                }
                writeln!(f, "}}")?;
                writeln!(f)?;
            }

            // An account is auto-resolved as a PDA only when *every* seed is a
            // byte literal or another account reference. Any arg/unknown seed
            // falls back to caller-provided so the client never derives a wrong
            // address from a seed it cannot encode.
            let is_auto_pda = |acc: &crate::AccountEntry| account_is_auto_pda(ix, acc);
            // An account at an address the program fixes is written by the
            // builder. An optional one is still asked for: leaving it out is
            // a second address it can have.
            let is_fixed = |idx: usize, acc: &crate::AccountEntry| {
                !optional(idx) && account_fixed(prog, ix, acc).is_some()
            };

            // The keys of each account group the instruction takes, written
            // once for a group several instructions take.
            let groups = ix.typed_groups();
            let free = ix.free_remaining();
            for group in groups {
                if group_keys_are_new(prog, ix, group) {
                    write_ts_group_keys(f, names, prog, ix, group, false)?;
                    writeln!(f)?;
                }
            }

            // Accounts interface: only caller-provided accounts. PDAs are
            // derived in the builder, so callers never pass (or mis-derive) them.
            write!(f, "export interface ")?;
            f.write_str(&n.pascal("", "Accounts"))?;
            writeln!(f, " {{")?;
            for (idx, acc) in ix.accounts.iter().enumerate() {
                if (is_auto_pda(acc) && !optional(idx)) || is_fixed(idx, acc) {
                    continue;
                }
                write!(f, "  ")?;
                write_camel(f, acc.name)?;
                if optional(idx) {
                    // An auto-derived PDA keeps its previous default. Explicit
                    // null omits it. Other optional roles default to absence.
                    writeln!(
                        f,
                        "?: {};",
                        if is_auto_pda(acc) {
                            "null"
                        } else {
                            "PublicKey | null"
                        }
                    )?;
                } else {
                    writeln!(f, ": PublicKey;")?;
                }
                write_ts_variant_field(
                    f,
                    acc.name,
                    optional(idx),
                    account_asked_variants(prog, ix, acc),
                )?;
            }
            for group in groups {
                write_ts_group_field(f, names, prog, ix, group)?;
            }
            writeln!(f, "}}")?;
            writeln!(f)?;

            // Builder function
            write!(f, "export function ")?;
            f.write_str(&n.pascal("create", "Instruction"))?;
            writeln!(f, "(")?;
            if !ix.args.is_empty() {
                write!(f, "  args: ")?;
                f.write_str(&n.pascal("", "Args"))?;
                writeln!(f, ",")?;
            }
            write!(
                f,
                "  {}: ",
                if has_optional {
                    "inputAccounts"
                } else {
                    "accounts"
                }
            )?;
            f.write_str(&n.pascal("", "Accounts"))?;
            writeln!(f, ",")?;
            writeln!(f, "  programId: PublicKey,")?;
            if free.is_some() {
                writeln!(f, "  remainingAccounts: readonly AccountMeta[] = [],")?;
            }
            writeln!(f, "): TransactionInstruction {{")?;
            // What the builder calls each account it places. One named as
            // the builder names its own (`data`, `view`), or as a word the
            // language keeps, is set apart from it.
            let placed = typescript_locals(ix.accounts.iter().map(|acc| acc.name));
            if has_optional {
                writeln!(f, "  const accounts = {{ ...inputAccounts,")?;
                for (idx, acc) in ix.accounts.iter().enumerate() {
                    if optional(idx) && !is_auto_pda(acc) {
                        write!(f, "    ")?;
                        write_camel(f, acc.name)?;
                        write!(f, ": inputAccounts.")?;
                        write_camel(f, acc.name)?;
                        writeln!(f, " ?? programId,")?;
                    }
                }
                writeln!(f, "  }};")?;
                writeln!(f, "  const optionalMeta = (pubkey: PublicKey, isSigner: boolean, isWritable: boolean) => pubkey.equals(programId) ? {{ pubkey, isSigner: false, isWritable: false }} : {{ pubkey, isSigner, isWritable }};")?;
            }

            if let Some(free) = free {
                writeln!(
                    f,
                    "  if (remainingAccounts.length > {free}) throw new Error(\"{} accepts at most {free} remaining accounts\");",
                    ix.name,
                )?;
            }
            for group in groups {
                write_ts_group_count_check(f, ix, group, "Error")?;
            }

            // An address the program fixes, before the derived ones: it can
            // be a seed of one of them.
            let mut wrote_fixed = false;
            for (idx, acc) in ix.accounts.iter().enumerate() {
                let Some(fixed) = account_fixed(prog, ix, acc).filter(|_| is_fixed(idx, acc))
                else {
                    continue;
                };
                if !wrote_fixed {
                    writeln!(f, "  // Addresses the program fixes.")?;
                    wrote_fixed = true;
                }
                write!(f, "  const {}", placed[idx])?;
                match fixed {
                    Fixed::Address(address) => writeln!(f, " = new PublicKey(\"{address}\");")?,
                    // The program itself, which the caller already passes.
                    Fixed::Program => writeln!(f, " = programId;")?,
                }
            }
            if wrote_fixed {
                writeln!(f)?;
            }

            // Resolve program-derived addresses from their on-chain seeds, so
            // the caller supplies only the accounts it actually owns.
            if ix.accounts.iter().any(&is_auto_pda) {
                writeln!(
                    f,
                    "  // Program-derived addresses, resolved from on-chain seeds."
                )?;
                // Each after the ones that seed it, wherever the
                // context declares them.
                for idx in derive_order(ix, account_is_auto_pda) {
                    let acc = &ix.accounts[idx];
                    write!(f, "  const [{}] = ", placed[idx])?;
                    if optional(idx) {
                        write!(f, "accounts.")?;
                        write_camel(f, acc.name)?;
                        write!(f, " === null ? [programId] : ")?;
                    }
                    writeln!(f, "PublicKey.findProgramAddressSync(")?;
                    write!(f, "    [")?;
                    for (i, seed) in acc.seeds.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        match crate::classify_seed(seed) {
                            crate::SeedPart::Literal(text) => {
                                write!(f, "Buffer.from(")?;
                                write_ts_string(f, text)?;
                                write!(f, ")")?;
                            }
                            crate::SeedPart::Bytes(digits) => {
                                write!(f, "Buffer.from(\"{}\", \"hex\")", digits)?;
                            }
                            crate::SeedPart::Account(name) => {
                                // Reference the local when the seed points at
                                // another PDA or at a fixed address; otherwise
                                // the caller-provided account.
                                let refs_pda =
                                    ix.accounts.iter().enumerate().position(|(at, a)| {
                                        a.name == name && (is_auto_pda(a) || is_fixed(at, a))
                                    });
                                match refs_pda {
                                    Some(at) => write!(f, "{}", placed[at])?,
                                    None => {
                                        write!(f, "accounts.")?;
                                        write_camel(f, name)?;
                                    }
                                }
                                write!(f, ".toBuffer()")?;
                            }
                            crate::SeedPart::Arg(_) | crate::SeedPart::Unknown(_) => {
                                // Unreachable: is_auto_pda rejects these.
                            }
                        }
                    }
                    writeln!(f, "],")?;
                    writeln!(f, "    programId,")?;
                    writeln!(f, "  );")?;
                }
                writeln!(f)?;
            }

            write_ts_instruction_data(f, ix, false)?;

            writeln!(f)?;

            // Build keys array. PDA accounts use their derived local; provided
            // accounts come from the `accounts` argument.
            writeln!(f, "  const keys: AccountMeta[] = [")?;
            for (idx, acc) in ix.accounts.iter().enumerate() {
                if optional(idx) {
                    write!(f, "    optionalMeta(")?;
                    if is_auto_pda(acc) {
                        write!(f, "{}", placed[idx])?;
                    } else {
                        write!(f, "accounts.")?;
                        write_camel(f, acc.name)?;
                    }
                    writeln!(
                        f,
                        ", {}, {}),",
                        TsSigns::of(prog, ix, acc),
                        ix.effective_writable(idx, acc.writable)
                    )?;
                    continue;
                }
                if is_auto_pda(acc) || is_fixed(idx, acc) {
                    write!(f, "    {{ pubkey: {}", placed[idx])?;
                } else {
                    write!(f, "    {{ pubkey: accounts.")?;
                    write_camel(f, acc.name)?;
                }
                // `effective_writable` passes through
                // unless the instruction is `mutation_complete`
                // (strict_writes + declared lamport dimension); when
                // complete, an account with neither a data range nor
                // lamport permission is provably untouched and is demoted
                // to read-only. Never promotes.
                writeln!(
                    f,
                    ", isSigner: {}, isWritable: {} }},",
                    TsSigns::of(prog, ix, acc),
                    ix.effective_writable(idx, acc.writable)
                )?;
            }
            writeln!(f, "  ];")?;
            // Groups first, in the order the context declares them, then
            // what the caller passes by hand.
            for group in groups {
                write_ts_group_metas(f, group, false)?;
            }
            if free.is_some() {
                writeln!(f, "  keys.push(...remainingAccounts);")?;
            }
            writeln!(f)?;
            writeln!(
                f,
                "  return new TransactionInstruction({{ keys, programId, data: Buffer.from(data.buffer) }});"
            )?;
            writeln!(f, "}}")?;
            writeln!(f)?;

            if let Some(context) = ctx.filter(|_| has_optional) {
                write!(f, "const ")?;
                f.write_str(&n.snake("", "OptionalSlots"))?;
                write!(f, " = {{")?;
                for (slot, role) in context
                    .accounts
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.optional)
                {
                    write!(f, "[\"")?;
                    write_camel(f, role.name)?;
                    write!(f, "\"]: {slot},")?;
                }
                writeln!(f, "}} as const;")?;
                write!(f, "export function ")?;
                f.write_str(&n.pascal("create", "AccountPlans"))?;
                write!(f, "(omissions: readonly (readonly (keyof typeof ")?;
                f.write_str(&n.snake("", "OptionalSlots"))?;
                write!(f, ")[])[], ...input: Parameters<typeof ")?;
                f.write_str(&n.pascal("create", "Instruction"))?;
                writeln!(f, ">) {{")?;
                write!(f, "  return buildAccountPlans(")?;
                write_ts_string(f, ix.name)?;
                write!(f, ", ")?;
                f.write_str(&n.pascal("create", "Instruction"))?;
                write!(f, "(...input), ")?;
                f.write_str(&n.snake("", "OptionalSlots"))?;
                writeln!(f, ", omissions);")?;
                writeln!(f, "}}\n")?;
            }
            // Generate the compute-budget companion only when the
            // descriptor publishes a measured CU upper bound; an unknown
            // estimate (0) emits nothing, so unmeasured programs keep the
            // exact output used when compute-budget metadata was absent. The requested limit is the published
            // bound plus a 10% margin, clamped to the 1.4M runtime cap.
            // the margin only ever raises the limit, never shrinks it, so an
            // honest estimate cannot fail the transaction.
            if let (Some(budget), Some(request)) =
                (ix.cu_budget_with_margin(), ix.cu_budget_with_request())
            {
                write!(f, "/** Measured CU upper bound for `")?;
                write_camel(f, ix.name)?;
                writeln!(f, "` (author-published, conservative). */")?;
                write!(f, "export const ")?;
                f.write_str(&n.upper("", "_CU_ESTIMATE"))?;
                writeln!(f, " = {};", ix.cu_estimate)?;
                writeln!(f)?;
                write!(f, "/**\n * Compute units to request for `")?;
                write_camel(f, ix.name)?;
                writeln!(f, "`: the measured bound plus a 10% margin.")?;
                writeln!(
                    f,
                    " * A version 1 transaction states this in its header (see `v1Limits`)."
                )?;
                writeln!(f, " */")?;
                write!(f, "export const ")?;
                f.write_str(&n.upper("", "_CU_LIMIT"))?;
                writeln!(f, " = {};", budget)?;
                writeln!(f)?;
                write!(f, "/**\n * Like `")?;
                f.write_str(&n.pascal("create", "Instruction"))?;
                writeln!(f, "`, but prepends a")?;
                writeln!(
                    f,
                    " * `SetComputeUnitLimit({})` (estimate + 10% margin + the 150 units",
                    request
                )?;
                writeln!(f, " * that instruction itself costs) so the")?;
                writeln!(
                    f,
                    " * transaction requests only the CU it was measured to need."
                )?;
                writeln!(
                    f,
                    " * For legacy and version 0 transactions. A version 1 transaction"
                )?;
                writeln!(
                    f,
                    " * ignores this instruction and runs with the limits in its header,"
                )?;
                write!(f, " * so use `")?;
                f.write_str(&n.upper("", "_CU_LIMIT"))?;
                writeln!(f, "` with `v1Limits` there.")?;
                writeln!(f, " */")?;
                write!(f, "export function ")?;
                f.write_str(&n.pascal("create", "InstructionWithBudget"))?;
                writeln!(f, "(")?;
                if !ix.args.is_empty() {
                    write!(f, "  args: ")?;
                    f.write_str(&n.pascal("", "Args"))?;
                    writeln!(f, ",")?;
                }
                write!(f, "  accounts: ")?;
                f.write_str(&n.pascal("", "Accounts"))?;
                writeln!(f, ",")?;
                writeln!(f, "  programId: PublicKey,")?;
                if free.is_some() {
                    writeln!(f, "  remainingAccounts: readonly AccountMeta[] = [],")?;
                }
                writeln!(f, "): TransactionInstruction[] {{")?;
                writeln!(f, "  const budgetData = new Uint8Array(5);")?;
                writeln!(f, "  budgetData[0] = 2; // SetComputeUnitLimit")?;
                writeln!(
                    f,
                    "  new DataView(budgetData.buffer).setUint32(1, {}, true);",
                    request
                )?;
                writeln!(f, "  const budgetIx = new TransactionInstruction({{")?;
                writeln!(f, "    keys: [],")?;
                writeln!(
                    f,
                    "    programId: new PublicKey(\"ComputeBudget111111111111111111111111111111\"),"
                )?;
                writeln!(f, "    data: Buffer.from(budgetData.buffer),")?;
                writeln!(f, "  }});")?;
                write!(
                    f,
                    "  return [budgetIx, {}",
                    n.pascal("create", "Instruction")
                )?;
                let rest = if free.is_some() {
                    ", remainingAccounts"
                } else {
                    ""
                };
                if ix.args.is_empty() {
                    writeln!(f, "(accounts, programId{rest})];")?;
                } else {
                    writeln!(f, "(args, accounts, programId{rest})];")?;
                }
                writeln!(f, "}}")?;
                writeln!(f)?;
            }
        }

        // What a version 1 transaction has to state. Emitted with the
        // budgets, so a program that publishes no estimate keeps its output.
        if prog.instructions.iter().any(|ix| ix.cu_estimate > 0) {
            writeln!(
                f,
                "/** The limits a version 1 transaction states in its message header. */"
            )?;
            writeln!(f, "export interface V1Limits {{")?;
            writeln!(f, "  computeUnitLimit: number;")?;
            writeln!(f, "  loadedAccountsDataSizeLimit: number;")?;
            writeln!(f, "}}")?;
            writeln!(f)?;
            writeln!(f, "/**")?;
            writeln!(f, " * Header limits for a version 1 transaction.")?;
            writeln!(f, " *")?;
            writeln!(
                f,
                " * A version 1 message carries its limits in the header. A limit that is"
            )?;
            writeln!(
                f,
                " * left out is zero, not a default, and a ComputeBudget instruction does"
            )?;
            writeln!(
                f,
                " * not change it, so a transaction without both limits fails."
            )?;
            writeln!(f, " *")?;
            writeln!(
                f,
                " * `cuLimits` has one entry per instruction: the `*_CU_LIMIT` constants"
            )?;
            writeln!(
                f,
                " * above, plus what any other instruction in the transaction needs."
            )?;
            writeln!(
                f,
                " * `accountDataLengths` has the data length of every account the"
            )?;
            writeln!(
                f,
                " * transaction loads: each account key once, programs included, and the"
            )?;
            writeln!(
                f,
                " * program data account of each upgradeable program. The runtime counts"
            )?;
            writeln!(
                f,
                " * 64 bytes on top of each. Ask the RPC node for the lengths; they are"
            )?;
            writeln!(f, " * not in the program's manifest.")?;
            writeln!(f, " */")?;
            writeln!(f, "export function v1Limits(")?;
            writeln!(f, "  cuLimits: readonly number[],")?;
            writeln!(f, "  accountDataLengths: readonly number[],")?;
            writeln!(f, "): V1Limits {{")?;
            writeln!(
                f,
                "  const units = cuLimits.reduce((sum, limit) => sum + limit, 0);"
            )?;
            writeln!(
                f,
                "  const loaded = accountDataLengths.reduce((sum, length) => sum + length + 64, 0);"
            )?;
            writeln!(f, "  return {{")?;
            writeln!(
                f,
                "    computeUnitLimit: Math.min(units, {}),",
                crate::MAX_COMPUTE_UNIT_LIMIT
            )?;
            writeln!(
                f,
                "    loadedAccountsDataSizeLimit: Math.min(loaded, 64 * 1024 * 1024),"
            )?;
            writeln!(f, "  }};")?;
            writeln!(f, "}}")?;
            writeln!(f)?;
        }

        // One decoder per instruction that returns a value. The caller
        // passes the return data of a simulation or of the CPI, after
        // checking that this program is the one that set it.
        for ix in prog.instructions.iter() {
            let Some(returned) = ix.returns else {
                continue;
            };
            let n = Spelled::new(names, Owner::instruction(ix.name), ts_cases(ix.name));
            let canonical = canonical_wire_type(returned.value_type());
            let size = usize::from(returned.size);
            write!(f, "/** Decode the value `{}` returns", ix.name)?;
            writeln!(f, " from the instruction's return data. */")?;
            write!(f, "export function ")?;
            f.write_str(&n.pascal("decode", "Return"))?;
            writeln!(f, "(data: Uint8Array): {} {{", ts_type(canonical))?;
            writeln!(f, "  if (data.length !== {size}) {{")?;
            writeln!(
                f,
                "    throw new Error(`{} returns {size} bytes, got ${{data.length}}`);",
                ix.name
            )?;
            writeln!(f, "  }}")?;
            writeln!(
                f,
                "  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);"
            )?;
            writeln!(f, "  void view;")?;
            write!(f, "  return ")?;
            write_decode_expr(f, canonical, 0, size)?;
            writeln!(f, ";")?;
            writeln!(f, "}}")?;
            writeln!(f)?;
        }

        Ok(())
    }
}

/// The type a client reads a returned value as: the name of the scalar
/// the row is, when the row's size is that scalar's, and the empty name,
/// which every client reads as bytes, for anything else. A row that names
/// an integer its size does not hold is read as bytes and never past them.
pub(crate) fn returned_read_type(returned: &crate::ArgDescriptor) -> &'static str {
    returned.scalar().map_or("", crate::Scalar::name)
}

/// Canonical primitive behind a named wire field or argument. Wire
/// integers and addresses have the same byte encoding as their primitives.
pub(crate) fn canonical_wire_type(canonical: &str) -> &str {
    match canonical {
        "WireU16" => "u16",
        "WireU32" => "u32",
        "WireU64" => "u64",
        "WireU128" => "u128",
        "WireI16" => "i16",
        "WireI32" => "i32",
        "WireI64" => "i64",
        "WireI128" => "i128",
        "WireBool" => "bool",
        "Address" | "Pubkey" => "Pubkey",
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Solana Kit client
// ---------------------------------------------------------------------------

/// Generate a standalone Kit 8 client with explicit account addresses,
/// shared instruction codecs and transaction-v1 construction.
pub struct TsKitClient<'a>(pub &'a ProgramManifest);

impl fmt::Display for TsKitClient<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        roll::settled(f, crate::reserved::KIT_KEPT, |f, names| {
            write!(f, "{}", TsKitClientNamed(prog, names))
        })
    }
}

/// The Kit client, written with the names it settled on.
struct TsKitClientNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for TsKitClientNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(include_str!("clientgen/kit.ts"))?;
        let prog = self.0;
        let names = self.1;
        writeln!(f)?;
        write_ts_accounts(f, prog, names, true)?;
        for ix in prog.instructions {
            let n = Spelled::new(names, Owner::instruction(ix.name), ts_cases(ix.name));
            // The CLI writes these three after the client when it finds
            // addresses for the instruction. They are names of this file
            // all the same, so the roll hears them here.
            let _ = (
                n.pascal("", "ResolvableAccounts"),
                n.pascal("resolve", "Accounts"),
                n.pascal("create", "InstructionResolved"),
            );
            let ctx = prog.instruction_context(ix);
            let optional = |idx: usize| {
                ctx.and_then(|c| c.accounts.get(idx))
                    .is_some_and(|role| role.optional)
            };
            if !ix.args.is_empty() {
                write!(f, "\nexport interface ")?;
                f.write_str(&n.pascal("", "Args"))?;
                writeln!(f, " {{")?;
                for arg in ix.args {
                    write!(f, "  ")?;
                    write_camel(f, arg.name)?;
                    write!(f, ": ")?;
                    write_ts_arg_type(f, arg, true)?;
                    writeln!(f, ";")?;
                }
                writeln!(f, "}}")?;
            }
            let groups = ix.typed_groups();
            let free = ix.free_remaining();
            for group in groups {
                if group_keys_are_new(prog, ix, group) {
                    writeln!(f)?;
                    write_ts_group_keys(f, names, prog, ix, group, true)?;
                }
            }
            // An account at an address the program fixes is written by the
            // builder. An optional one is still asked for.
            let fixed = |idx: usize, acc: &crate::AccountEntry| {
                account_fixed(prog, ix, acc).filter(|_| !optional(idx))
            };
            write!(f, "\nexport interface ")?;
            f.write_str(&n.pascal("", "Accounts"))?;
            writeln!(f, " {{")?;
            for (idx, acc) in ix.accounts.iter().enumerate() {
                if fixed(idx, acc).is_some() {
                    continue;
                }
                write!(f, "  ")?;
                write_camel(f, acc.name)?;
                write!(
                    f,
                    "{}: {}",
                    if optional(idx) { "?" } else { "" },
                    if acc.signer || !account_asked_variants(prog, ix, acc).is_empty() {
                        "Address | TransactionSigner"
                    } else {
                        "Address"
                    }
                )?;
                if optional(idx) {
                    write!(f, " | null")?;
                }
                writeln!(f, ";")?;
                write_ts_variant_field(
                    f,
                    acc.name,
                    optional(idx),
                    account_asked_variants(prog, ix, acc),
                )?;
            }
            for group in groups {
                write_ts_group_field(f, names, prog, ix, group)?;
            }
            writeln!(f, "}}")?;
            write!(f, "\nexport function ")?;
            f.write_str(&n.pascal("create", "Instruction"))?;
            writeln!(f, "(")?;
            if !ix.args.is_empty() {
                write!(f, "  args: ")?;
                f.write_str(&n.pascal("", "Args"))?;
                writeln!(f, ",")?;
            }
            let asks = ix
                .accounts
                .iter()
                .enumerate()
                .any(|(idx, acc)| fixed(idx, acc).is_none());
            write!(
                f,
                "  {}: ",
                if !asks && groups.is_empty() {
                    "_accounts"
                } else {
                    "accounts"
                }
            )?;
            f.write_str(&n.pascal("", "Accounts"))?;
            writeln!(f, ",")?;
            writeln!(f, "  programId: Address,")?;
            if free.is_some() {
                writeln!(f, "  remainingAccounts: readonly AccountMeta[] = [],")?;
            }
            writeln!(f, "): Instruction {{")?;
            if let Some(free) = free {
                writeln!(f, "  if (remainingAccounts.length > {free}) throw new RangeError(\"Too many remaining accounts\");")?;
            }
            for group in groups {
                write_ts_group_count_check(f, ix, group, "RangeError")?;
            }
            write_ts_instruction_data(f, ix, true)?;
            writeln!(f, "  const metas: AccountMeta[] = [")?;
            for (idx, acc) in ix.accounts.iter().enumerate() {
                match fixed(idx, acc) {
                    Some(Fixed::Address(address)) => {
                        write!(f, "    kitAccountMeta(address(\"{address}\")")?
                    }
                    // The program itself, which the caller already passes.
                    Some(Fixed::Program) => write!(f, "    kitAccountMeta(programId")?,
                    None => {
                        write!(f, "    kitAccountMeta(accounts.")?;
                        write_camel(f, acc.name)?;
                    }
                }
                writeln!(
                    f,
                    ", programId, {}, {}, {}),",
                    TsSigns::of(prog, ix, acc),
                    ix.effective_writable(idx, acc.writable),
                    optional(idx)
                )?;
            }
            writeln!(f, "  ];")?;
            for group in groups {
                write_ts_group_metas(f, group, true)?;
            }
            if free.is_some() {
                writeln!(f, "  metas.push(...remainingAccounts);")?;
            }
            writeln!(
                f,
                "  return {{ programAddress: address(programId), accounts: metas, data }};"
            )?;
            writeln!(f, "}}")?;
            if let Some(budget) = ix.cu_budget_with_margin() {
                write!(f, "\nexport const ")?;
                f.write_str(&n.upper("", "_CU_LIMIT"))?;
                writeln!(f, " = {budget};")?;
            }
            if let Some(returned) = ix.returns {
                let canonical = canonical_wire_type(returned.value_type());
                let size = usize::from(returned.size);
                let ty = if canonical == "Pubkey" {
                    "Address"
                } else {
                    ts_type(canonical)
                };
                writeln!(
                    f,
                    "\nexport function {}(data: Uint8Array): {ty} {{",
                    n.pascal("decode", "Return")
                )?;
                writeln!(f, "  if (data.length !== {size}) throw new RangeError(\"Incorrect return data length\");")?;
                writeln!(
                    f,
                    "  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);"
                )?;
                writeln!(f, "  void view;")?;
                write!(f, "  return ")?;
                if canonical == "Pubkey" {
                    write!(f, "getAddressDecoder().decode(data)")?;
                } else {
                    write_decode_expr(f, canonical, 0, size)?;
                }
                writeln!(f, ";")?;
                writeln!(f, "}}")?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// TypeScript Events
// ---------------------------------------------------------------------------

/// Generates `events.ts` content from a `ProgramManifest`.
pub struct TsEvents<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for TsEvents<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", TsEventsNamed(self.0, &ts_names(self.0)?))
    }
}

/// `events.ts`, written with the names the modules settled on.
struct TsEventsNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for TsEventsNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        let names = self.1;

        writeln!(f, "// Auto-generated by hopper client gen --ts")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(f, "import {{ PublicKey }} from \"@solana/web3.js\";")?;
        writeln!(f)?;

        write_ts_touch_map_decoder(f)?;

        if prog.events.is_empty() {
            writeln!(f, "// No events defined for this program.")?;
            return Ok(());
        }

        for event in prog.events.iter() {
            let n = Spelled::new(names, Owner::event(event.name), ts_cases(event.name));
            // Interface
            write!(f, "export interface ")?;
            f.write_str(&n.pascal("", "Event"))?;
            writeln!(f, " {{")?;
            for field in event.fields.iter() {
                write!(f, "  ")?;
                write_camel(f, field.name)?;
                writeln!(f, ": {};", ts_type(field.value_type()))?;
            }
            writeln!(f, "}}")?;
            writeln!(f)?;

            // Discriminator constant
            write!(f, "export const ")?;
            f.write_str(&n.upper("", "_EVENT_DISC"))?;
            writeln!(f, " = {};", event.tag)?;
            write!(f, "export const ")?;
            f.write_str(&n.upper("", "_EVENT_DATA_LEN"))?;
            writeln!(f, " = {};", event_data_size(event))?;
            writeln!(f)?;

            // Decoder
            write!(f, "export function ")?;
            f.write_str(&n.pascal("decode", "Event"))?;
            writeln!(f, "(data: Uint8Array): ")?;
            write!(f, "  ")?;
            f.write_str(&n.pascal("", "Event"))?;
            writeln!(f, " {{")?;
            write!(f, "  if (data.length < ")?;
            f.write_str(&n.upper("", "_EVENT_DATA_LEN"))?;
            writeln!(f, ") {{")?;
            write!(
                f,
                "    throw new Error(`Hopper event too short: ${{data.length}} < ${{"
            )?;
            f.write_str(&n.upper("", "_EVENT_DATA_LEN"))?;
            writeln!(f, "}}`);")?;
            writeln!(f, "  }}")?;
            write!(f, "  if (data[0] !== ")?;
            f.write_str(&n.upper("", "_EVENT_DISC"))?;
            writeln!(f, ") {{")?;
            write!(
                f,
                "    throw new Error(`Hopper event tag mismatch: ${{data[0]}} !== ${{"
            )?;
            f.write_str(&n.upper("", "_EVENT_DISC"))?;
            writeln!(f, "}}`);")?;
            writeln!(f, "  }}")?;
            writeln!(
                f,
                "  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);"
            )?;

            writeln!(f, "  return {{")?;
            for field in event.fields.iter() {
                let offset = field.offset as usize + 1;
                let end = offset + field.size as usize;
                write!(f, "    ")?;
                write_camel(f, field.name)?;
                write!(f, ": ")?;
                write_decode_expr(f, field.value_type(), offset, end)?;
                writeln!(f, ",")?;
            }
            writeln!(f, "  }};")?;
            writeln!(f, "}}")?;
            writeln!(f)?;
        }

        Ok(())
    }
}

/// Emit the Hopper touch-map decoder into `events.ts`.
///
/// Touch maps are the runtime's self-describing state-effect records
/// (`touch-map` feature): one `sol_log_data` payload per instruction,
/// wire format v1 as documented in `hopper-runtime/src/segment_borrow.rs`
/// (magic `0x7A`, version `0x01`, flags, count, then 9-byte records).
/// The generated helper is a pure function so indexers can decode
/// `Program data:` payloads without the Hopper CLI; it returns `null`
/// on wrong magic/version or a length that violates `4 + 9 * count`.
fn write_ts_touch_map_decoder(f: &mut fmt::Formatter<'_>) -> fmt::Result {
    writeln!(
        f,
        "/** One touched byte range from a Hopper touch map (wire format v1). */"
    )?;
    writeln!(f, "export interface HopperTouchRecord {{")?;
    writeln!(
        f,
        "  /** Account index into the emitting instruction's account list. */"
    )?;
    writeln!(f, "  slot: number;")?;
    writeln!(f, "  /** Byte offset within the account data. */")?;
    writeln!(f, "  offset: number;")?;
    writeln!(f, "  /** Byte length of the touched range. */")?;
    writeln!(f, "  size: number;")?;
    writeln!(f, "  /** True for a write, false for a read. */")?;
    writeln!(f, "  write: boolean;")?;
    writeln!(f, "}}")?;
    writeln!(f)?;
    writeln!(
        f,
        "/** A decoded Hopper touch map: an instruction's self-described state effects. */"
    )?;
    writeln!(f, "export interface HopperTouchMap {{")?;
    writeln!(f, "  version: number;")?;
    writeln!(
        f,
        "  /** True when the on-chain log overflowed: the map is PARTIAL. */"
    )?;
    writeln!(f, "  overflowed: boolean;")?;
    writeln!(
        f,
        "  /** True when the encoder skipped a range it could not represent. */"
    )?;
    writeln!(f, "  recordsSkipped: boolean;")?;
    writeln!(f, "  records: HopperTouchRecord[];")?;
    writeln!(f, "}}")?;
    writeln!(f)?;
    writeln!(f, "export const HOPPER_TOUCH_MAP_MAGIC = 0x7a;")?;
    writeln!(f, "export const HOPPER_TOUCH_MAP_VERSION = 0x01;")?;
    writeln!(f)?;
    writeln!(f, "/**")?;
    writeln!(
        f,
        " * Decode a Hopper touch map from a `Program data:` payload."
    )?;
    writeln!(f, " *")?;
    writeln!(
        f,
        " * Pure function; returns null unless the magic, version, and exact-length"
    )?;
    writeln!(
        f,
        " * equation (length === 4 + 9 * count) all hold, so other log payloads"
    )?;
    writeln!(
        f,
        " * (Anchor events, receipts) are never misread as touch maps."
    )?;
    writeln!(f, " */")?;
    writeln!(
        f,
        "export function decodeHopperTouchMap(data: Uint8Array): HopperTouchMap | null {{"
    )?;
    writeln!(f, "  if (data.length < 4) return null;")?;
    writeln!(
        f,
        "  if (data[0] !== HOPPER_TOUCH_MAP_MAGIC || data[1] !== HOPPER_TOUCH_MAP_VERSION) return null;"
    )?;
    writeln!(f, "  const flags = data[2];")?;
    writeln!(f, "  const count = data[3];")?;
    writeln!(f, "  if (data.length !== 4 + count * 9) return null;")?;
    writeln!(
        f,
        "  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);"
    )?;
    writeln!(f, "  const records: HopperTouchRecord[] = [];")?;
    writeln!(f, "  for (let i = 0; i < count; i++) {{")?;
    writeln!(f, "    const base = 4 + i * 9;")?;
    writeln!(f, "    const packed = view.getUint32(base + 1, true);")?;
    writeln!(f, "    records.push({{")?;
    writeln!(f, "      slot: data[base],")?;
    writeln!(f, "      offset: packed & 0x7fffffff,")?;
    writeln!(f, "      size: view.getUint32(base + 5, true),")?;
    writeln!(f, "      write: (packed & 0x80000000) !== 0,")?;
    writeln!(f, "    }});")?;
    writeln!(f, "  }}")?;
    writeln!(f, "  return {{")?;
    writeln!(f, "    version: data[1],")?;
    writeln!(f, "    overflowed: (flags & 0x01) !== 0,")?;
    writeln!(f, "    recordsSkipped: (flags & 0x02) !== 0,")?;
    writeln!(f, "    records,")?;
    writeln!(f, "  }};")?;
    writeln!(f, "}}")?;
    writeln!(f)
}

// ---------------------------------------------------------------------------
// TypeScript Types
// ---------------------------------------------------------------------------

/// Generates `types.ts` content (shared type aliases).
pub struct TsTypes<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for TsTypes<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;

        writeln!(f, "// Auto-generated by hopper client gen --ts")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(f, "import {{ PublicKey }} from \"@solana/web3.js\";")?;
        writeln!(f)?;
        writeln!(f, "/** Hopper account header (16 bytes). */")?;
        writeln!(f, "export interface HopperHeader {{")?;
        writeln!(f, "  disc: number;")?;
        writeln!(f, "  version: number;")?;
        writeln!(f, "  flags: number;")?;
        writeln!(f, "  layoutId: Uint8Array;")?;
        writeln!(f, "  schemaEpoch: number;")?;
        writeln!(f, "}}")?;
        writeln!(f)?;
        writeln!(f, "const HEADER_SIZE = 16;")?;
        writeln!(f, "const LAYOUT_ID_OFFSET = 4;")?;
        writeln!(f, "const LAYOUT_ID_LENGTH = 8;")?;
        writeln!(f)?;
        writeln!(
            f,
            "/** Decode an account header using the declared layout IDs. */"
        )?;
        writeln!(
            f,
            "export function decodeHeader(data: Uint8Array): HopperHeader {{"
        )?;
        for layout in prog.layouts.iter().filter(|m| m.has_short_header()) {
            let disc = if layout.has_tag9() && !layout.has_seeded_tag9() {
                "(data[0] & 7)"
            } else {
                "data[0]"
            };
            let version = if layout.has_seeded_tag9() {
                "1"
            } else if layout.has_tag9() {
                "((data[0] >>> 3) & 7)"
            } else if layout.has_packed_epoch() {
                "(data[1] & 63)"
            } else {
                "data[1]"
            };
            write!(
                f,
                "  if (data.length >= {} && {disc} === {} && {version} === {}",
                layout.header_len(),
                layout.disc,
                layout.version
            )?;
            for (i, byte) in layout.layout_id.iter().enumerate() {
                write!(f, " && data[{}] === {byte}", i + layout.layout_id_offset())?;
            }
            writeln!(f, ") {{")?;
            let epoch = if layout.has_tag9() {
                "data[0] >>> 6"
            } else if layout.has_packed_epoch() {
                "data[1] >>> 6"
            } else if layout.has_epoch8() {
                "data[2]"
            } else {
                "data[2] | (data[3] << 8)"
            };
            writeln!(f, "    return {{ disc: {disc}, version: {version}, flags: 0, layoutId: data.slice({}, {}), schemaEpoch: {epoch} }};",layout.layout_id_offset(),layout.header_prefix_len())?;
            writeln!(f, "  }}")?;
        }
        writeln!(f, "  if (data.length < HEADER_SIZE) {{")?;
        writeln!(
            f,
            "    throw new Error(`Hopper account too short: ${{data.length}} < ${{HEADER_SIZE}}`);"
        )?;
        writeln!(f, "  }}")?;
        writeln!(
            f,
            "  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);"
        )?;
        writeln!(f, "  return {{")?;
        writeln!(f, "    disc: data[0],")?;
        writeln!(f, "    version: data[1],")?;
        writeln!(f, "    flags: view.getUint16(2, true),")?;
        writeln!(
            f,
            "    layoutId: data.slice(LAYOUT_ID_OFFSET, LAYOUT_ID_OFFSET + LAYOUT_ID_LENGTH),"
        )?;
        writeln!(f, "    schemaEpoch: view.getUint32(12, true),")?;
        writeln!(f, "  }};")?;
        writeln!(f, "}}")?;
        writeln!(f)?;
        writeln!(
            f,
            "/** All account discriminators for {} v{}. */",
            prog.name, prog.version
        )?;
        writeln!(f, "export const Discriminators = {{")?;
        for layout in prog.layouts.iter() {
            write!(f, "  ")?;
            write_pascal(f, layout.name)?;
            writeln!(f, ": {},", layout.disc)?;
        }
        writeln!(f, "}} as const;")?;

        // The program's declared errors, when it lists any. A failed
        // transaction reports `Custom(code)`; this turns the code back into
        // the name and message the program author wrote.
        if !prog.errors.is_empty() {
            writeln!(f)?;
            writeln!(
                f,
                "/** Errors {} v{} declares, by custom error code. */",
                prog.name, prog.version
            )?;
            writeln!(f, "export const ProgramErrors = {{")?;
            for error in prog.errors.iter() {
                write!(f, "  {}: {{ name: ", error.code)?;
                write_ts_string(f, error.name)?;
                write!(f, ", msg: ")?;
                write_ts_string(f, error.doc)?;
                if !error.invariant.is_empty() {
                    write!(f, ", invariant: ")?;
                    write_ts_string(f, error.invariant)?;
                }
                writeln!(f, " }},")?;
            }
            writeln!(f, "}} as const;")?;
            writeln!(f)?;
            writeln!(
                f,
                "/** The declared error for a custom error code, or undefined when the program declares none for it. */"
            )?;
            writeln!(
                f,
                "export function describeError(code: number): {{ name: string; msg: string; invariant?: string }} | undefined {{"
            )?;
            writeln!(
                f,
                "  return (ProgramErrors as Record<number, {{ name: string; msg: string; invariant?: string }}>)[code];"
            )?;
            writeln!(f, "}}")?;
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// TypeScript Index
// ---------------------------------------------------------------------------

/// Generates `index.ts` content (re-exports).
pub struct TsIndex<'a>(pub &'a ProgramManifest);

/// Compiled message decoding and ordered account-lock scheduling for `transactions.ts`.
pub const TS_TRANSACTIONS_MODULE: &str = include_str!("clientgen/transactions.ts");

/// Canonical signed-intent codec emitted with the TypeScript SDK.
pub fn ts_intents_module() -> &'static str {
    include_str!("clientgen/intents.ts")
}

impl<'a> fmt::Display for TsIndex<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;

        writeln!(f, "// Auto-generated by hopper client gen --ts")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(f, "export * from \"./types\";")?;
        writeln!(f, "export * from \"./accounts\";")?;
        writeln!(f, "export * from \"./instructions\";")?;
        writeln!(f, "export * from \"./events\";")?;
        writeln!(f, "export * as hopperIntents from \"./intents\";")?;
        writeln!(f, "export {{ bindAccountFact, findAccountFact, linkAccountFacts, planAccountTable, scheduleTransactions, type AccountFactBinding, type AccountFactBodyLayout, type AccountFactExpectation, type AccountFactStep, type AccountFactTree, type AccountFactTreeBinding, type TransactionScheduleInput }} from \"./transactions\";")?;
        writeln!(f)?;
        f.write_str(include_str!("clientgen/transaction_plans.ts"))
    }
}

// ---------------------------------------------------------------------------
// Full Client Generator
// ---------------------------------------------------------------------------

/// Generates all TypeScript client files for a program and writes them
/// using newline separators with file markers.
///
/// Output format:
/// ```text
/// === accounts.ts ===
/// <contents>
/// === instructions.ts ===
/// <contents>
/// === events.ts ===
/// <contents>
/// === types.ts ===
/// <contents>
/// === index.ts ===
/// <contents>
/// === transactions.ts ===
/// <contents>
/// === intents.ts ===
/// <contents>
/// ```
pub struct TsClientGen<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for TsClientGen<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        roll::settled(f, crate::reserved::TYPESCRIPT_KEPT, |f, names| {
            write_ts_client(f, prog, names)
        })
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn write_upper_snake(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    for c in name.chars() {
        if c == '-' || c == ' ' {
            write!(f, "_")?;
        } else {
            for uc in c.to_uppercase() {
                write!(f, "{}", uc)?;
            }
        }
    }
    Ok(())
}

fn write_decode_expr(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    offset: usize,
    end: usize,
) -> fmt::Result {
    write_ts_decode_expr(f, canonical, offset, end, false)
}

fn write_ts_decode_expr(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    offset: usize,
    end: usize,
    kit: bool,
) -> fmt::Result {
    match canonical_wire_type(canonical) {
        "u8" => write!(f, "data[{}]", offset),
        "i8" => write!(f, "view.getInt8({})", offset),
        "u16" => write!(f, "view.getUint16({}, true)", offset),
        "i16" => write!(f, "view.getInt16({}, true)", offset),
        "u32" => write!(f, "view.getUint32({}, true)", offset),
        "i32" => write!(f, "view.getInt32({}, true)", offset),
        "u64" => write!(f, "view.getBigUint64({}, true)", offset),
        "i64" => write!(f, "view.getBigInt64({}, true)", offset),
        "u128" => {
            write!(
                f,
                "view.getBigUint64({}, true) | (view.getBigUint64({}, true) << 64n)",
                offset,
                offset + 8
            )
        }
        "i128" => {
            write!(
                f,
                "(view.getBigInt64({}, true) << 64n) | view.getBigUint64({}, true)",
                offset + 8,
                offset
            )
        }
        "bool" => write!(f, "data[{}] !== 0", offset),
        "Pubkey" if kit => write!(
            f,
            "getAddressDecoder().decode(data.subarray({}, {}))",
            offset, end
        ),
        "Pubkey" => write!(f, "new PublicKey(data.slice({}, {}))", offset, end),
        _ => write!(f, "data.slice({}, {})", offset, end),
    }
}

// DataView truncates or wraps invalid integers. Reject such values at the
// SDK boundary so the signed operand agrees with the caller's input.
fn write_integer_guard(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    value: impl fmt::Display,
    indent: &str,
) -> fmt::Result {
    let canonical = canonical_wire_type(canonical);
    match ts_type(canonical) {
        "number" => {
            let bits: u32 = canonical[1..].parse().expect("known numeric wire type");
            let (min, max) = if canonical.starts_with('i') {
                (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
            } else {
                (0, (1i64 << bits) - 1)
            };
            writeln!(f, "{indent}if (!Number.isInteger({value}) || {value} < {min} || {value} > {max}) throw new RangeError(\"{value} must fit {canonical}\");")
        }
        "bigint" => {
            let check = if canonical.starts_with('i') {
                "asIntN"
            } else {
                "asUintN"
            };
            let bits = &canonical[1..];
            writeln!(f, "{indent}if (typeof {value} !== 'bigint' || BigInt.{check}({bits}, {value}) !== {value}) throw new RangeError(\"{value} must fit {canonical}\");")
        }
        _ => Ok(()),
    }
}

/// Emit the same instruction bytes for both TypeScript backends.
fn write_ts_instruction_data(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    kit: bool,
) -> fmt::Result {
    // Fixed opaque layouts and byte arrays must occupy their declared
    // width. A short value would otherwise be silently zero-padded;
    // a long value could overwrite a following argument.
    for arg in ix.args.iter() {
        if let Some(value_type) = option_value_type(arg) {
            // The same checks, on the value, when there is one.
            let value = format_args!("args.{}", TsIdentifier::Member(arg.name));
            let width = arg.size - 1;
            match ts_type(value_type) {
                "number" | "bigint" => {
                    writeln!(f, "  if ({value} !== null) {{")?;
                    write_integer_guard(f, value_type, value, "    ")?;
                    writeln!(f, "  }}")?;
                }
                "Uint8Array" => writeln!(
                    f,
                    "  if ({value} !== null && {value}.length !== {width}) throw new Error(\"{} must encode exactly {width} bytes\");",
                    arg.name
                )?,
                _ => {}
            }
            continue;
        }
        if arg.encoding == ArgEncoding::Fixed {
            write_integer_guard(
                f,
                arg.value_type(),
                format_args!("args.{}", TsIdentifier::Member(arg.name)),
                "  ",
            )?;
        }
        if arg.encoding == ArgEncoding::Fixed && ts_type(arg.value_type()) == "Uint8Array" {
            write!(f, "  if (args.")?;
            write_camel(f, arg.name)?;
            writeln!(
                f,
                ".length !== {}) throw new Error(\"{} must encode exactly {} bytes\");",
                arg.size, arg.name, arg.size
            )?;
        }
    }

    // Build instruction data
    if ix.args.iter().any(|arg| arg.fixed_size().is_none()) {
        for arg in ix.args.iter() {
            match arg.encoding {
                ArgEncoding::BoundedVec {
                    max_len,
                    element_size,
                } => {
                    write!(f, "  if (args.")?;
                    write_camel(f, arg.name)?;
                    writeln!(
                        f,
                        ".length > {}) throw new Error(\"{} exceeds its bounded capacity of {}\");",
                        max_len, arg.name, max_len
                    )?;
                    let element = arg.element_type().unwrap_or("");
                    if ts_type(element) == "Uint8Array" {
                        write!(f, "  for (const value of args.")?;
                        write_camel(f, arg.name)?;
                        writeln!(f, ") {{")?;
                        writeln!(f, "    if (value.length !== {}) throw new Error(\"{} element has the wrong encoded size\");", element_size, arg.name)?;
                        writeln!(f, "  }}")?;
                    }
                }
                ArgEncoding::BoundedString { max_len } => {
                    write!(f, "  const ")?;
                    write_camel(f, arg.name)?;
                    write!(f, "Bytes = new TextEncoder().encode(args.")?;
                    write_camel(f, arg.name)?;
                    writeln!(f, ");")?;
                    write!(f, "  if (")?;
                    write_camel(f, arg.name)?;
                    writeln!(f, "Bytes.length > {}) throw new Error(\"{} exceeds its bounded UTF-8 capacity of {} bytes\");", max_len, arg.name, max_len)?;
                }
                ArgEncoding::Fixed | ArgEncoding::Rest => {}
            }
        }
        write!(
            f,
            "  const data = new Uint8Array({}",
            ix.discriminator.len()
        )?;
        for arg in ix.args.iter() {
            match arg.encoding {
                ArgEncoding::Fixed => write!(f, " + {}", arg.size)?,
                ArgEncoding::BoundedVec { element_size, .. } => {
                    write!(f, " + 2 + args.")?;
                    write_camel(f, arg.name)?;
                    write!(f, ".length * {}", element_size)?;
                }
                ArgEncoding::BoundedString { .. } => {
                    write!(f, " + 2 + ")?;
                    write_camel(f, arg.name)?;
                    write!(f, "Bytes.length")?;
                }
                ArgEncoding::Rest => {
                    write!(f, " + args.")?;
                    write_camel(f, arg.name)?;
                    write!(f, ".length")?;
                }
            }
        }
        writeln!(f, ");")?;
        writeln!(f, "  const view = new DataView(data.buffer);")?;
        writeln!(
            f,
            "  data.set({:?}); // instruction discriminator",
            ix.discriminator
        )?;
        writeln!(f, "  let offset = {};", ix.discriminator.len())?;
        for arg in ix.args.iter() {
            write_encode_dynamic_expr(f, arg, kit)?;
        }
    } else {
        let data_size = instruction_data_size(ix);
        writeln!(f, "  const data = new Uint8Array({});", data_size)?;
        writeln!(f, "  const view = new DataView(data.buffer);")?;
        writeln!(
            f,
            "  data.set({:?}); // instruction discriminator",
            ix.discriminator
        )?;

        let mut offset = ix.discriminator.len();
        for arg in ix.args.iter() {
            match option_value_type(arg) {
                Some(value) => write_optional_value(f, arg, value, WriteAt::Byte(offset), kit)?,
                None => write_encode_expr(f, arg.value_type(), arg.name, offset, kit)?,
            }
            offset += arg.size as usize;
        }
    }

    if kit {
        writeln!(f, "  void view;")?;
    }
    Ok(())
}

fn write_encode_expr(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    name: &str,
    offset: usize,
    kit: bool,
) -> fmt::Result {
    match canonical_wire_type(canonical) {
        "u8" => {
            write!(f, "  data[{}] = args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ";")
        }
        "i8" => {
            write!(f, "  view.setInt8({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ");")
        }
        "u16" => {
            write!(f, "  view.setUint16({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ", true);")
        }
        "i16" => {
            write!(f, "  view.setInt16({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ", true);")
        }
        "u32" => {
            write!(f, "  view.setUint32({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ", true);")
        }
        "i32" => {
            write!(f, "  view.setInt32({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ", true);")
        }
        "u64" => {
            write!(f, "  view.setBigUint64({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ", true);")
        }
        "i64" => {
            write!(f, "  view.setBigInt64({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, ", true);")
        }
        "u128" | "i128" => {
            write!(f, "  view.setBigUint64({}, args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, " & 0xFFFFFFFFFFFFFFFFn, true);")?;
            write!(f, "  view.setBigUint64({}, args.", offset + 8)?;
            write_camel(f, name)?;
            writeln!(f, " >> 64n, true);")
        }
        "bool" => {
            write!(f, "  data[{}] = args.", offset)?;
            write_camel(f, name)?;
            writeln!(f, " ? 1 : 0;")
        }
        "Pubkey" => {
            if kit {
                write!(f, "  data.set(encodeKitAddress(args.")?;
                write_camel(f, name)?;
                writeln!(f, "), {});", offset)
            } else {
                write!(f, "  data.set(args.")?;
                write_camel(f, name)?;
                writeln!(f, ".toBytes(), {});", offset)
            }
        }
        _ => {
            write!(f, "  data.set(args.")?;
            write_camel(f, name)?;
            writeln!(f, ", {});", offset)
        }
    }
}

fn write_encode_dynamic_expr(
    f: &mut fmt::Formatter<'_>,
    arg: &ArgDescriptor,
    kit: bool,
) -> fmt::Result {
    let mut arg_ref = alloc::string::String::from("args.");
    // `write_camel` writes to a formatter, not a String. Argument names emitted
    // by the program macro are Rust identifiers today, so snake_case -> camel
    // is reproduced locally for cursor-based expressions.
    let mut upper = false;
    for ch in arg.name.chars() {
        if ch == '_' || ch == '-' {
            upper = true;
        } else if upper {
            arg_ref.extend(ch.to_uppercase());
            upper = false;
        } else {
            arg_ref.push(ch);
        }
    }

    match arg.encoding {
        ArgEncoding::BoundedString { .. } => {
            let bytes = &arg_ref[5..];
            writeln!(f, "  view.setUint16(offset, {}Bytes.length, true);", bytes)?;
            writeln!(f, "  offset += 2;")?;
            writeln!(f, "  data.set({}Bytes, offset);", bytes)?;
            writeln!(f, "  offset += {}Bytes.length;", bytes)
        }
        ArgEncoding::BoundedVec { element_size, .. } => {
            let element = arg.element_type().unwrap_or("");
            writeln!(f, "  view.setUint16(offset, {}.length, true);", arg_ref)?;
            writeln!(f, "  offset += 2;")?;
            if element == "u8" {
                writeln!(f, "  if (!({arg_ref} instanceof Uint8Array)) {{")?;
                writeln!(
                    f,
                    "    for (const value of {arg_ref} as readonly number[]) {{"
                )?;
                write_integer_guard(f, element, "value", "      ")?;
                writeln!(f, "    }}\n  }}")?;
                writeln!(f, "  data.set({}, offset);", arg_ref)?;
                return writeln!(f, "  offset += {}.length;", arg_ref);
            }
            writeln!(f, "  for (const value of {}) {{", arg_ref)?;
            write_integer_guard(f, element, "value", "    ")?;
            match canonical_wire_type(element) {
                "i8" => writeln!(f, "    view.setInt8(offset, value);")?,
                "u16" => writeln!(f, "    view.setUint16(offset, value, true);")?,
                "i16" => writeln!(f, "    view.setInt16(offset, value, true);")?,
                "u32" => writeln!(f, "    view.setUint32(offset, value, true);")?,
                "i32" => writeln!(f, "    view.setInt32(offset, value, true);")?,
                "u64" => writeln!(f, "    view.setBigUint64(offset, value, true);")?,
                "i64" => writeln!(f, "    view.setBigInt64(offset, value, true);")?,
                "u128" | "i128" => {
                    writeln!(
                        f,
                        "    view.setBigUint64(offset, value & 0xFFFFFFFFFFFFFFFFn, true);"
                    )?;
                    writeln!(f, "    view.setBigUint64(offset + 8, value >> 64n, true);")?;
                }
                "bool" => writeln!(f, "    data[offset] = value ? 1 : 0;")?,
                "Pubkey" if kit => writeln!(f, "    data.set(encodeKitAddress(value), offset);")?,
                "Pubkey" => writeln!(f, "    data.set(value.toBytes(), offset);")?,
                _ => writeln!(f, "    data.set(value, offset);")?,
            }
            writeln!(f, "    offset += {};", element_size)?;
            writeln!(f, "  }}")
        }
        // No count: the bytes run to the end of the data.
        ArgEncoding::Rest => {
            writeln!(f, "  data.set({arg_ref}, offset);")?;
            writeln!(f, "  offset += {arg_ref}.length;")
        }
        ArgEncoding::Fixed => {
            if let Some(value) = option_value_type(arg) {
                write_optional_value(f, arg, value, WriteAt::Cursor(0), kit)?;
                return writeln!(f, "  offset += {};", arg.size);
            }
            match canonical_wire_type(arg.value_type()) {
                "u8" => writeln!(f, "  data[offset] = {};", arg_ref)?,
                "i8" => writeln!(f, "  view.setInt8(offset, {});", arg_ref)?,
                "u16" => writeln!(f, "  view.setUint16(offset, {}, true);", arg_ref)?,
                "i16" => writeln!(f, "  view.setInt16(offset, {}, true);", arg_ref)?,
                "u32" => writeln!(f, "  view.setUint32(offset, {}, true);", arg_ref)?,
                "i32" => writeln!(f, "  view.setInt32(offset, {}, true);", arg_ref)?,
                "u64" => writeln!(f, "  view.setBigUint64(offset, {}, true);", arg_ref)?,
                "i64" => writeln!(f, "  view.setBigInt64(offset, {}, true);", arg_ref)?,
                "u128" | "i128" => {
                    writeln!(
                        f,
                        "  view.setBigUint64(offset, {} & 0xFFFFFFFFFFFFFFFFn, true);",
                        arg_ref
                    )?;
                    writeln!(
                        f,
                        "  view.setBigUint64(offset + 8, {} >> 64n, true);",
                        arg_ref
                    )?;
                }
                "bool" => writeln!(f, "  data[offset] = {} ? 1 : 0;", arg_ref)?,
                "Pubkey" if kit => {
                    writeln!(f, "  data.set(encodeKitAddress({}), offset);", arg_ref)?
                }
                "Pubkey" => writeln!(f, "  data.set({}.toBytes(), offset);", arg_ref)?,
                _ => writeln!(f, "  data.set({}, offset);", arg_ref)?,
            }
            writeln!(f, "  offset += {};", arg.size)
        }
    }
}

pub(crate) fn instruction_data_size(ix: &InstructionDescriptor) -> usize {
    let mut size = ix.discriminator.len();
    for arg in ix.args.iter() {
        size += arg.size as usize;
    }
    size
}

fn event_data_size(event: &EventDescriptor) -> usize {
    1 + event
        .fields
        .iter()
        .map(|field| field.offset as usize + field.size as usize)
        .max()
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Kotlin Type Mapping
// ---------------------------------------------------------------------------

/// Map a Hopper canonical type name to a Kotlin type. A wire integer is its
/// primitive and an `Address` is a `PublicKey`, as in the other clients.
fn kt_type(canonical: &str) -> &str {
    match canonical_wire_type(canonical) {
        "u8" => "UByte",
        "i8" => "Byte",
        "u16" => "UShort",
        "i16" => "Short",
        "u32" => "UInt",
        "i32" => "Int",
        "u64" => "ULong",
        "i64" => "Long",
        "u128" | "i128" => "ByteArray",
        "bool" => "Boolean",
        "Pubkey" => "PublicKey",
        // `[u8; N]` byte arrays and any unknown type both map to `ByteArray`.
        _ => "ByteArray",
    }
}

/// An integer argument as a seed, for sol4k, which takes each seed as a
/// `PublicKey` over its bytes. A 16-byte integer is already its
/// little-endian bytes in this client.
fn write_kt_integer_seed(f: &mut fmt::Formatter<'_>, seed: &IntegerSeed<'_>) -> fmt::Result {
    let (put, cast) = match seed.kind {
        "u8" | "i8" => {
            write!(f, "PublicKey(byteArrayOf(args.")?;
            write_kt_member(f, seed.arg.name)?;
            return write!(f, "{}))", if seed.kind == "u8" { ".toByte()" } else { "" });
        }
        "u16" => ("putShort", ".toShort()"),
        "i16" => ("putShort", ""),
        "u32" => ("putInt", ".toInt()"),
        "i32" => ("putInt", ""),
        "u64" => ("putLong", ".toLong()"),
        "i64" => ("putLong", ""),
        _ => {
            write!(f, "PublicKey(args.")?;
            write_kt_member(f, seed.arg.name)?;
            return write!(
                f,
                "{})",
                if seed.big_endian {
                    ".reversedArray()"
                } else {
                    ""
                }
            );
        }
    };
    write!(
        f,
        "PublicKey(ByteBuffer.allocate({}).order(ByteOrder.{}).{}(args.",
        seed.width,
        if seed.big_endian {
            "BIG_ENDIAN"
        } else {
            "LITTLE_ENDIAN"
        },
        put
    )?;
    write_kt_member(f, seed.arg.name)?;
    write!(f, "{}).array())", cast)
}

/// Write PascalCase (used for Kotlin classes/interfaces).
fn write_kt_pascal(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    write_pascal(f, name)
}

/// Write camelCase (used for Kotlin properties/functions).
fn write_kt_camel(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    write_camel(f, name)
}

/// A program's name as a member of generated Kotlin: a property, and the
/// same property behind a dot or as a named argument. A word Kotlin keeps
/// goes in backticks (`` `object` ``).
fn write_kt_member(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    f.write_str(&crate::reserved::kotlin_member(&camel_case(name)))
}

/// What a generated Kotlin function calls the local it binds for each of
/// `names`, in their order. One named as the function names its own
/// (`data`, `offset`) is set apart from it and from the others.
fn kotlin_locals<'a>(
    names: impl Iterator<Item = &'a str>,
) -> alloc::vec::Vec<alloc::string::String> {
    let camels: alloc::vec::Vec<alloc::string::String> = names.map(camel_case).collect();
    camels
        .iter()
        .map(|name| crate::reserved::kotlin_local(name, &camels))
        .collect()
}

/// Write SCREAMING_SNAKE_CASE for constants.
fn write_kt_const(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    write_upper_snake(f, name)
}

fn write_kt_decode_expr(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    offset: usize,
    end: usize,
) -> fmt::Result {
    match canonical_wire_type(canonical) {
        "u8" => write!(f, "data[{}].toUByte()", offset),
        "i8" => write!(f, "data[{}]", offset),
        "u16" => write!(
            f,
            "ByteBuffer.wrap(data, {}, 2).order(ByteOrder.LITTLE_ENDIAN).short.toUShort()",
            offset
        ),
        "i16" => write!(
            f,
            "ByteBuffer.wrap(data, {}, 2).order(ByteOrder.LITTLE_ENDIAN).short",
            offset
        ),
        "u32" => write!(
            f,
            "ByteBuffer.wrap(data, {}, 4).order(ByteOrder.LITTLE_ENDIAN).int.toUInt()",
            offset
        ),
        "i32" => write!(
            f,
            "ByteBuffer.wrap(data, {}, 4).order(ByteOrder.LITTLE_ENDIAN).int",
            offset
        ),
        "u64" => write!(
            f,
            "ByteBuffer.wrap(data, {}, 8).order(ByteOrder.LITTLE_ENDIAN).long.toULong()",
            offset
        ),
        "i64" => write!(
            f,
            "ByteBuffer.wrap(data, {}, 8).order(ByteOrder.LITTLE_ENDIAN).long",
            offset
        ),
        "u128" | "i128" => write!(f, "data.copyOfRange({}, {})", offset, end),
        "bool" => write!(f, "data[{}] != 0.toByte()", offset),
        "Pubkey" => write!(f, "PublicKey(data.copyOfRange({}, {}))", offset, end),
        _ => write!(f, "data.copyOfRange({}, {})", offset, end),
    }
}

/// Write one fixed-size argument at `offset`, which is a byte number for an
/// instruction of fixed length and an expression on the running `offset` for
/// one that carries a string or a vector.
fn write_kt_encode_expr(
    f: &mut fmt::Formatter<'_>,
    canonical: &str,
    name: &str,
    offset: &dyn fmt::Display,
) -> fmt::Result {
    match canonical_wire_type(canonical) {
        "u8" => {
            write!(f, "    data[{}] = args.", offset)?;
            write_kt_member(f, name)?;
            writeln!(f, ".toByte()")
        }
        "i8" => {
            write!(f, "    data[{}] = args.", offset)?;
            write_kt_member(f, name)?;
            writeln!(f)
        }
        "u16" => {
            write!(
                f,
                "    ByteBuffer.wrap(data, {}, 2).order(ByteOrder.LITTLE_ENDIAN).putShort(args.",
                offset
            )?;
            write_kt_member(f, name)?;
            writeln!(f, ".toShort())")
        }
        "i16" => {
            write!(
                f,
                "    ByteBuffer.wrap(data, {}, 2).order(ByteOrder.LITTLE_ENDIAN).putShort(args.",
                offset
            )?;
            write_kt_member(f, name)?;
            writeln!(f, ")")
        }
        "u32" => {
            write!(
                f,
                "    ByteBuffer.wrap(data, {}, 4).order(ByteOrder.LITTLE_ENDIAN).putInt(args.",
                offset
            )?;
            write_kt_member(f, name)?;
            writeln!(f, ".toInt())")
        }
        "i32" => {
            write!(
                f,
                "    ByteBuffer.wrap(data, {}, 4).order(ByteOrder.LITTLE_ENDIAN).putInt(args.",
                offset
            )?;
            write_kt_member(f, name)?;
            writeln!(f, ")")
        }
        "u64" => {
            write!(
                f,
                "    ByteBuffer.wrap(data, {}, 8).order(ByteOrder.LITTLE_ENDIAN).putLong(args.",
                offset
            )?;
            write_kt_member(f, name)?;
            writeln!(f, ".toLong())")
        }
        "i64" => {
            write!(
                f,
                "    ByteBuffer.wrap(data, {}, 8).order(ByteOrder.LITTLE_ENDIAN).putLong(args.",
                offset
            )?;
            write_kt_member(f, name)?;
            writeln!(f, ")")
        }
        "bool" => {
            write!(f, "    data[{}] = if (args.", offset)?;
            write_kt_member(f, name)?;
            writeln!(f, ") 1.toByte() else 0.toByte()")
        }
        "Pubkey" => {
            write!(f, "    args.")?;
            write_kt_member(f, name)?;
            // sol4k spells a key's bytes `bytes()`.
            writeln!(f, ".bytes().copyInto(data, {})", offset)
        }
        _ => {
            write!(f, "    args.")?;
            write_kt_member(f, name)?;
            writeln!(f, ".copyInto(data, {})", offset)
        }
    }
}

/// The element of a vector argument that Kotlin takes as a list of values:
/// `List<ULong>`, `List<Boolean>`, `List<PublicKey>`. One-byte integers stay
/// a `ByteArray`, which is what an array of them is in Kotlin, and an
/// element with no Kotlin type of its own stays its encoded bytes.
fn kt_vec_element(arg: &ArgDescriptor) -> Option<&'static str> {
    vec_element_type(arg)
        .filter(|element| !matches!(kt_type(element), "ByteArray" | "UByte" | "Byte"))
}

/// One fixed-size argument, optional or not. `at` is where it starts and
/// `value_at` the byte after an optional's tag.
fn write_kt_fixed_arg(
    f: &mut fmt::Formatter<'_>,
    arg: &ArgDescriptor,
    at: &dyn fmt::Display,
    value_at: &dyn fmt::Display,
) -> fmt::Result {
    let Some(value) = option_value_type(arg) else {
        return write_kt_encode_expr(f, arg.value_type(), arg.name, at);
    };
    // The tag, then the value. The array starts as zeros, which is what an
    // absent value is.
    let field = alloc::format!(
        "args.{}",
        Rendered(|f: &mut fmt::Formatter<'_>| write_kt_member(f, arg.name))
    );
    let present = alloc::format!(
        "{}",
        Rendered(|f: &mut fmt::Formatter<'_>| write_kt_encode_expr(f, value, arg.name, value_at))
    );
    writeln!(f, "    {field}?.let {{ present ->")?;
    writeln!(f, "        data[{at}] = 1.toByte()")?;
    for line in present.lines() {
        writeln!(f, "    {}", line.replace(field.as_str(), "present"))?;
    }
    writeln!(f, "    }}")
}

/// The data of an instruction that carries a string, a vector or the rest
/// of the data as bytes. Its length depends on the arguments, so the bounds
/// are checked first, the array is sized from them, and every argument is
/// written at a running `offset`.
fn write_kt_dynamic_data(f: &mut fmt::Formatter<'_>, ix: &InstructionDescriptor) -> fmt::Result {
    let camel = |name: &str| {
        alloc::format!(
            "{}",
            Rendered(|f: &mut fmt::Formatter<'_>| write_kt_camel(f, name))
        )
    };
    // The argument behind `args.`: a word Kotlin keeps goes in backticks.
    // `<name>Bytes` is no word of the language.
    let member = |name: &str| {
        alloc::format!(
            "{}",
            Rendered(|f: &mut fmt::Formatter<'_>| write_kt_member(f, name))
        )
    };
    // The bytes that are there whatever the arguments hold: the
    // discriminator, the fixed arguments and each two-byte count.
    let mut fixed = ix.discriminator.len();
    let mut sized = alloc::string::String::new();
    for arg in ix.args.iter() {
        let name = camel(arg.name);
        let spelled = member(arg.name);
        match arg.encoding {
            ArgEncoding::Fixed => fixed += arg.size as usize,
            ArgEncoding::BoundedString { max_len } => {
                fixed += 2;
                writeln!(
                    f,
                    "    val {name}Bytes = args.{spelled}.toByteArray(Charsets.UTF_8)"
                )?;
                writeln!(
                    f,
                    "    require({name}Bytes.size <= {max_len}) {{ \"{} is longer than {max_len} bytes\" }}",
                    arg.name
                )?;
                sized.push_str(&alloc::format!(" + {name}Bytes.size"));
            }
            ArgEncoding::BoundedVec {
                max_len,
                element_size,
            } => {
                fixed += 2;
                writeln!(
                    f,
                    "    require(args.{spelled}.size <= {max_len}) {{ \"{} holds more than {max_len} elements\" }}",
                    arg.name
                )?;
                if element_size == 1 {
                    sized.push_str(&alloc::format!(" + args.{spelled}.size"));
                    continue;
                }
                if kt_vec_element(arg).is_some() {
                    // A list of values: each one is its type's width.
                    sized.push_str(&alloc::format!(" + args.{spelled}.size * {element_size}"));
                    continue;
                }
                writeln!(
                    f,
                    "    require(args.{spelled}.all {{ it.size == {element_size} }}) {{ \"every element of {} is {element_size} bytes\" }}",
                    arg.name
                )?;
                sized.push_str(&alloc::format!(" + args.{spelled}.size * {element_size}"));
            }
            // No count and no bound: the bytes themselves.
            ArgEncoding::Rest => sized.push_str(&alloc::format!(" + args.{spelled}.size")),
        }
    }
    writeln!(f, "    val data = ByteArray({fixed}{sized})")?;
    for (i, byte) in ix.discriminator.iter().enumerate() {
        writeln!(
            f,
            "    data[{i}] = {byte}.toByte() // instruction discriminator"
        )?;
    }
    // The cursor moves between arguments, so one argument needs no `var`.
    let last = ix.args.len().saturating_sub(1);
    writeln!(
        f,
        "    {} offset = {}",
        if last == 0 { "val" } else { "var" },
        ix.discriminator.len()
    )?;
    for (index, arg) in ix.args.iter().enumerate() {
        let name = camel(arg.name);
        let spelled = member(arg.name);
        let advance = match arg.encoding {
            ArgEncoding::Fixed => {
                write_kt_fixed_arg(f, arg, &"offset", &"offset + 1")?;
                alloc::format!("{}", arg.size)
            }
            ArgEncoding::BoundedString { .. } => {
                writeln!(
                    f,
                    "    ByteBuffer.wrap(data, offset, 2).order(ByteOrder.LITTLE_ENDIAN).putShort({name}Bytes.size.toShort())"
                )?;
                writeln!(f, "    {name}Bytes.copyInto(data, offset + 2)")?;
                alloc::format!("2 + {name}Bytes.size")
            }
            ArgEncoding::BoundedVec { element_size, .. } => {
                writeln!(
                    f,
                    "    ByteBuffer.wrap(data, offset, 2).order(ByteOrder.LITTLE_ENDIAN).putShort(args.{spelled}.size.toShort())"
                )?;
                if let Some(element) = kt_vec_element(arg) {
                    // Each value where its index puts it, written the way
                    // a fixed argument of the type is.
                    let at = if element_size == 1 {
                        alloc::string::String::from("offset + 2 + index")
                    } else {
                        alloc::format!("offset + 2 + index * {element_size}")
                    };
                    let field = alloc::format!("args.{spelled}");
                    let write = alloc::format!(
                        "{}",
                        Rendered(|f: &mut fmt::Formatter<'_>| write_kt_encode_expr(
                            f, element, arg.name, &at
                        ))
                    );
                    writeln!(f, "    {field}.forEachIndexed {{ index, element ->")?;
                    for line in write.lines() {
                        writeln!(f, "    {}", line.replace(field.as_str(), "element"))?;
                    }
                    writeln!(f, "    }}")?;
                    if element_size == 1 {
                        alloc::format!("2 + args.{spelled}.size")
                    } else {
                        alloc::format!("2 + args.{spelled}.size * {element_size}")
                    }
                } else if element_size == 1 {
                    writeln!(f, "    args.{spelled}.copyInto(data, offset + 2)")?;
                    alloc::format!("2 + args.{spelled}.size")
                } else {
                    writeln!(
                        f,
                        "    args.{spelled}.forEachIndexed {{ index, element -> element.copyInto(data, offset + 2 + index * {element_size}) }}"
                    )?;
                    alloc::format!("2 + args.{spelled}.size * {element_size}")
                }
            }
            ArgEncoding::Rest => {
                writeln!(f, "    args.{spelled}.copyInto(data, offset)")?;
                alloc::format!("args.{spelled}.size")
            }
        };
        if index != last {
            writeln!(f, "    offset += {advance}")?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Kotlin Accounts
// ---------------------------------------------------------------------------

/// Generates Kotlin data classes and decoders for account layouts.
pub struct KtAccounts<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for KtAccounts<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", KtAccountsNamed(self.0, &kt_names(self.0)?))
    }
}

/// `Accounts.kt`, written with the names the whole client settled on.
struct KtAccountsNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for KtAccountsNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        let names = self.1;

        writeln!(f, "// Auto-generated by hopper client gen --kt")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(
            f,
            "package hopper.generated.{}",
            prog.name.replace('-', "_")
        )?;
        writeln!(f)?;
        writeln!(f, "import org.sol4k.PublicKey")?;
        writeln!(f, "import java.nio.ByteBuffer")?;
        writeln!(f, "import java.nio.ByteOrder")?;
        writeln!(f)?;

        // Hopper header layout constants. The 16-byte header carries the
        // 8-byte LAYOUT_ID at bytes [4, 12). Clients compare this against
        // the compiled-in per-layout constant before decoding, which is
        // the client-side complement to the runtime's `load::<T>()`
        // fingerprint check.
        writeln!(f, "/** Hopper account header size in bytes. */")?;
        writeln!(f, "const val HEADER_SIZE: Int = {}", HOPPER_HEADER_SIZE)?;
        writeln!(
            f,
            "/** Compact account body starts immediately after the discriminator byte. */"
        )?;
        writeln!(f, "const val COMPACT_BODY_OFFSET: Int = 1")?;
        writeln!(
            f,
            "/** Byte offset of the 8-byte layout fingerprint in a Hopper header. */"
        )?;
        writeln!(f, "const val LAYOUT_ID_OFFSET: Int = 4")?;
        writeln!(f, "/** Byte length of the layout fingerprint. */")?;
        writeln!(f, "const val LAYOUT_ID_LENGTH: Int = 8")?;
        writeln!(f)?;

        writeln!(
            f,
            "enum class AccountEncoding {{ Headered, Compact{} }}",
            if prog.layouts.iter().any(|m| m.has_tag0()) {
                ", Bare"
            } else {
                ""
            }
        )?;
        writeln!(f)?;
        writeln!(f, "data class LayoutIdentity(")?;
        writeln!(f, "    val name: String,")?;
        writeln!(f, "    val encoding: AccountEncoding,")?;
        writeln!(f, "    val disc: Int,")?;
        writeln!(f, "    val size: Int,")?;
        writeln!(f, "    val hasDynamicTail: Boolean,")?;
        writeln!(f, "    val layoutId: String,")?;
        writeln!(f, ")")?;
        writeln!(f)?;
        writeln!(
            f,
            "fun layoutFingerprint(layout: LayoutIdentity): String = layout.layoutId"
        )?;
        writeln!(f)?;

        writeln!(
            f,
            "class LayoutMismatchException(expected: String, actual: String) :"
        )?;
        writeln!(f, "    RuntimeException(\"Hopper layout mismatch: account header reports $actual, expected $expected\")")?;
        writeln!(f)?;

        writeln!(f, "/**")?;
        writeln!(
            f,
            " * Raise if `data` is not a Hopper account encoding the expected layout."
        )?;
        writeln!(f, " *")?;
        writeln!(
            f,
            " * Reads the eight-byte LAYOUT_ID at the offset for this layout"
        )?;
        writeln!(
            f,
            " * and compares it with `expectedHex` (16 lowercase hex chars)."
        )?;
        writeln!(
            f,
            " * Mismatch means the on-chain program was upgraded with a different ABI"
        )?;
        writeln!(f, " * than the client was generated against.")?;
        writeln!(f, " */")?;
        writeln!(
            f,
            "fun assertLayoutId(data: ByteArray, expectedHex: String) {{"
        )?;
        let has_short = prog.layouts.iter().any(|m| m.has_short_header());
        if has_short {
            writeln!(f, "    val minimum = when (expectedHex.lowercase()) {{")?;
            for layout in prog.layouts.iter().filter(|m| m.has_short_header()) {
                write!(f, "        \"")?;
                for byte in layout.layout_id {
                    write!(f, "{byte:02x}")?;
                }
                writeln!(f, "\" -> {}", layout.header_len())?;
            }
            writeln!(f, "        else -> HEADER_SIZE")?;
            writeln!(f, "    }}")?;
            writeln!(
                f,
                "    val idOffset = if (minimum <= 12) minimum - 8 else LAYOUT_ID_OFFSET"
            )?;
            writeln!(
                f,
                "    require(data.size >= minimum) {{ \"Hopper account too short\" }}"
            )?;
        } else {
            writeln!(f, "    if (data.size < HEADER_SIZE) {{")?;
            writeln!(f, "        throw RuntimeException(\"Hopper account too short: ${{data.size}} < $HEADER_SIZE\")")?;
            writeln!(f, "    }}")?;
        }
        writeln!(f, "    val sb = StringBuilder(LAYOUT_ID_LENGTH * 2)")?;
        writeln!(f, "    for (i in 0 until LAYOUT_ID_LENGTH) {{")?;
        let id_offset = if has_short {
            "idOffset"
        } else {
            "LAYOUT_ID_OFFSET"
        };
        writeln!(
            f,
            "        val byte = data[{id_offset} + i].toInt() and 0xFF"
        )?;
        writeln!(f, "        sb.append(String.format(\"%02x\", byte))")?;
        writeln!(f, "    }}")?;
        writeln!(f, "    val actualHex = sb.toString()")?;
        writeln!(f, "    if (actualHex != expectedHex.lowercase()) {{")?;
        writeln!(
            f,
            "        throw LayoutMismatchException(expectedHex, actualHex)"
        )?;
        writeln!(f, "    }}")?;
        writeln!(f, "}}")?;
        writeln!(f)?;

        writeln!(f, "/**")?;
        writeln!(
            f,
            " * Raise if `data` is not a compact Hopper account for `layout`."
        )?;
        writeln!(
            f,
            " * Compact accounts carry only discriminator + body; the layout fingerprint"
        )?;
        writeln!(
            f,
            " * comes from manifest/IDL metadata through `layoutFingerprint(layout)`."
        )?;
        writeln!(f, " */")?;
        writeln!(
            f,
            "fun assertCompactLayout(data: ByteArray, layout: LayoutIdentity) {{"
        )?;
        writeln!(f, "    if (data.size < layout.size) {{")?;
        writeln!(f, "        throw RuntimeException(\"Hopper compact account too short for ${{layout.name}}: ${{data.size}} < ${{layout.size}}\")")?;
        writeln!(f, "    }}")?;
        writeln!(
            f,
            "    if (!layout.hasDynamicTail && data.size != layout.size) {{"
        )?;
        writeln!(f, "        throw RuntimeException(\"Hopper compact account size mismatch for ${{layout.name}}: ${{data.size}} != ${{layout.size}}\")")?;
        writeln!(f, "    }}")?;
        writeln!(f, "    val actualDisc = data[0].toInt() and 0xFF")?;
        writeln!(f, "    if (actualDisc != layout.disc) {{")?;
        writeln!(f, "        throw RuntimeException(\"Hopper compact discriminator mismatch for ${{layout.name}}: $actualDisc != ${{layout.disc}}\")")?;
        writeln!(f, "    }}")?;
        writeln!(f, "}}")?;
        writeln!(f)?;

        for layout in prog.layouts.iter() {
            let n = Spelled::new(names, Owner::layout(layout.name), kt_cases(layout.name));
            // Data class
            writeln!(f, "data class {}(", n.pascal("", ""))?;
            for (i, field) in layout.fields.iter().enumerate() {
                write!(f, "    val ")?;
                write_kt_member(f, field.name)?;
                write!(f, ": {}", kt_type(field.value_type()))?;
                if i + 1 < layout.fields.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, ")")?;
            writeln!(f)?;

            // Layout fingerprint constant (hex). Pairs with the
            // runtime's `T::LAYOUT_ID` so the client and the program
            // agree on the ABI byte-for-byte.
            write!(f, "const val {}: String = \"", n.upper("", "_LAYOUT_ID"))?;
            for b in layout.layout_id.iter() {
                write!(f, "{:02x}", b)?;
            }
            writeln!(f, "\"")?;
            writeln!(f)?;

            writeln!(
                f,
                "const val {}: Int = {}",
                n.upper("", "_SIZE"),
                layout.total_size
            )?;
            writeln!(
                f,
                "val {}: AccountEncoding = AccountEncoding.{}",
                n.upper("", "_ACCOUNT_ENCODING"),
                if layout.has_tag0() {
                    "Bare"
                } else if layout_is_compact(layout) {
                    "Compact"
                } else {
                    "Headered"
                }
            )?;
            writeln!(f)?;

            // Discriminator constant
            writeln!(
                f,
                "const val {}: Byte = {}",
                n.upper("", "_DISC"),
                layout.disc
            )?;
            writeln!(f)?;

            writeln!(
                f,
                "val {}: LayoutIdentity = LayoutIdentity(",
                n.upper("", "_LAYOUT")
            )?;
            writeln!(f, "    name = \"{}\",", layout.name)?;
            writeln!(f, "    encoding = {},", n.upper("", "_ACCOUNT_ENCODING"))?;
            writeln!(f, "    disc = {}.toInt() and 0xFF,", n.upper("", "_DISC"))?;
            writeln!(f, "    size = {},", n.upper("", "_SIZE"))?;
            writeln!(
                f,
                "    hasDynamicTail = {},",
                if layout.has_dynamic_tail {
                    "true"
                } else {
                    "false"
                }
            )?;
            writeln!(f, "    layoutId = {},", n.upper("", "_LAYOUT_ID"))?;
            writeln!(f, ")")?;
            writeln!(f)?;

            // Per-layout assertion helper. Thin wrapper over
            // the headered or compact assertion.
            writeln!(
                f,
                "fun {}(data: ByteArray) {{",
                n.pascal("assert", "Layout")
            )?;
            if layout.has_tag0() {
                let size = n.upper("", "_SIZE");
                writeln!(f, "    require(data.size == {size}) {{ \"Hopper account size mismatch for {}\" }}", layout.name)?;
                if let Some(tag) = layout.final_tag() {
                    writeln!(f, "    require((data[{size} - 1].toInt() and 0xFF) == {tag}) {{ \"Hopper final tag mismatch for {}\" }}", layout.name)?;
                    if layout.kept_bump_offset().is_some() {
                        writeln!(f, "    require(data[{size} - 2].toInt() != 0) {{ \"Hopper retained bump is zero for {}\" }}", layout.name)?;
                    }
                }
            } else if layout_is_compact(layout) {
                writeln!(
                    f,
                    "    assertCompactLayout(data, {})",
                    n.upper("", "_LAYOUT")
                )?;
            } else {
                writeln!(f, "    assertLayoutId(data, {})", n.upper("", "_LAYOUT_ID"))?;
                if layout.has_tag9() {
                    writeln!(
                        f,
                        "    require((data[0].toInt() and {}) == {})",
                        layout.tag9_mask(),
                        layout.initial_tag() & layout.tag9_mask()
                    )?;
                }
            }
            writeln!(f, "}}")?;
            writeln!(f)?;

            // Decoder
            writeln!(
                f,
                "fun {}(data: ByteArray): {} {{",
                n.pascal("decode", ""),
                n.pascal("", "")
            )?;
            writeln!(f, "    {}(data)", n.pascal("assert", "Layout"))?;
            writeln!(
                f,
                "    require(data.size >= {}) {{ \"Data too small for {}\" }}",
                layout.total_size, layout.name
            )?;

            let bound = kotlin_locals(layout.fields.iter().map(|field| field.name));
            for (field, local) in layout.fields.iter().zip(&bound) {
                let offset = field.offset as usize;
                let end = offset + field.size as usize;
                write!(f, "    val {local} = ")?;
                write_kt_decode_expr(f, field.value_type(), offset, end)?;
                writeln!(f)?;
            }

            writeln!(f, "    return {}(", n.pascal("", ""))?;
            for (i, (field, local)) in layout.fields.iter().zip(&bound).enumerate() {
                write!(f, "        ")?;
                write_kt_member(f, field.name)?;
                write!(f, " = {local}")?;
                if i + 1 < layout.fields.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "    )")?;
            writeln!(f, "}}")?;
            writeln!(f)?;
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Kotlin Instructions
// ---------------------------------------------------------------------------

/// `TitleKeys`: the class that holds one group's addresses in Kotlin.
fn kt_group_keys_name(
    names: &Roll,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
) -> alloc::string::String {
    let (first, second) = group_keys_name_parts(prog, ix, group);
    names.name(
        Owner::group(first, second),
        format_args!("{}{}Keys", kt_pascal(first), kt_pascal(second)),
    )
}

/// A name in the case Kotlin writes a type in.
fn kt_pascal(name: &str) -> alloc::string::String {
    alloc::format!(
        "{}",
        Rendered(|f: &mut fmt::Formatter<'_>| write_kt_pascal(f, name))
    )
}

/// An owner's name as Kotlin writes a type, a property and a constant.
fn kt_cases(name: &str) -> [alloc::string::String; 3] {
    let cased = |write: fn(&mut fmt::Formatter<'_>, &str) -> fmt::Result| {
        alloc::format!("{}", Rendered(|f: &mut fmt::Formatter<'_>| write(f, name)))
    };
    [
        cased(write_kt_pascal),
        cased(write_kt_camel),
        cased(write_kt_const),
    ]
}

/// The enum of the variants an account may be passed as.
fn kt_variant_enum_name(names: &Roll, parts: [&'static str; 3]) -> alloc::string::String {
    names.name(
        Owner::choice(parts),
        format_args!(
            "{}{}{}Variant",
            kt_pascal(parts[0]),
            kt_pascal(parts[1]),
            kt_pascal(parts[2])
        ),
    )
}

/// The names of the whole Kotlin client, settled. The four files are one
/// package, so a file written on its own has the names it has in the
/// bundle.
fn kt_names(prog: &ProgramManifest) -> Result<Roll, fmt::Error> {
    roll::heard(crate::reserved::KOTLIN_KEPT, &|f, names| {
        write_kt_client(f, prog, names, "")
    })
}

/// The bundle: every file, in the order the roll hears them.
fn write_kt_client(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    names: &Roll,
    snapshots: &str,
) -> fmt::Result {
    writeln!(f, "=== Types.kt ===")?;
    write!(f, "{}", KtTypes(prog))?;
    writeln!(f)?;

    writeln!(f, "=== Accounts.kt ===")?;
    write!(f, "{}", KtAccountsNamed(prog, names))?;
    f.write_str(snapshots)?;
    writeln!(f)?;

    writeln!(f, "=== Instructions.kt ===")?;
    write!(f, "{}", KtInstructionsNamed(prog, names))?;
    writeln!(f)?;

    writeln!(f, "=== Events.kt ===")?;
    write!(f, "{}", KtEventsNamed(prog, names))
}

/// Refuse a wrong number of groups where the instruction is built, in the
/// words the TypeScript builders use.
fn write_kt_group_count_check(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
) -> fmt::Result {
    let check = |f: &mut fmt::Formatter<'_>, test: &str, words: &str, count: u16| {
        write!(f, "    require(accounts.")?;
        write_kt_member(f, group.name)?;
        write!(
            f,
            ".size {test} {count}) {{ \"{} accepts {words} {count} ",
            ix.name
        )?;
        write_kt_camel(f, group.name)?;
        writeln!(f, "\" }}")
    };
    if group.min == group.max {
        return check(f, "==", "exactly", group.max);
    }
    if group.min > 0 {
        check(f, ">=", "at least", group.min)?;
    }
    check(f, "<=", "at most", group.max)
}

/// What the enum of an asked choice is named after, for a generator to
/// spell in its own case in front of `Variant`: the instruction and the
/// account.
pub(crate) fn account_variant_name_parts(
    ix: &InstructionDescriptor,
    acc: &crate::AccountEntry,
) -> [&'static str; 3] {
    [ix.name, "", acc.name]
}

/// The same for an account of a group: what the group's keys are named
/// after, and the field.
pub(crate) fn group_variant_name_parts(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &crate::AccountGroupDescriptor,
    account: &crate::GroupAccountDescriptor,
) -> [&'static str; 3] {
    let (first, second) = group_keys_name_parts(prog, ix, group);
    [first, second, account.name]
}

/// How a Kotlin builder writes an account's signer flag: the flag its row
/// carries, or a test of the variant the caller named. An account that is
/// left out never gets here: the builder writes the program's address for
/// it, which signs nothing.
struct KtSigns {
    /// What holds the field: `accounts`, or `group` inside a group.
    owner: &'static str,
    name: &'static str,
    signer: bool,
    asked: &'static [crate::ChoiceVariant],
    /// The enum of its variants.
    variant: alloc::string::String,
}

impl KtSigns {
    fn of(
        names: &Roll,
        prog: &ProgramManifest,
        ix: &InstructionDescriptor,
        acc: &crate::AccountEntry,
    ) -> Self {
        Self {
            owner: "accounts",
            name: acc.name,
            signer: acc.signer,
            asked: account_asked_variants(prog, ix, acc),
            variant: kt_variant_enum_name(names, account_variant_name_parts(ix, acc)),
        }
    }

    fn in_group(
        names: &Roll,
        prog: &ProgramManifest,
        ix: &InstructionDescriptor,
        group: &crate::AccountGroupDescriptor,
        account: &crate::GroupAccountDescriptor,
    ) -> Self {
        Self {
            owner: "group",
            name: account.name,
            signer: account.signer,
            asked: group_asked_variants(group, account),
            variant: kt_variant_enum_name(
                names,
                group_variant_name_parts(prog, ix, group, account),
            ),
        }
    }
}

impl fmt::Display for KtSigns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.asked.is_empty() {
            return write!(f, "{}", self.signer);
        }
        let signing = self.asked.iter().filter(|variant| variant.signer);
        let several = signing.clone().count() > 1;
        if several {
            write!(f, "(")?;
        }
        for (i, variant) in signing.enumerate() {
            if i > 0 {
                write!(f, " || ")?;
            }
            write!(f, "{}.", self.owner)?;
            write_kt_camel(f, self.name)?;
            write!(f, "As == {}.{}", self.variant, variant.name)?;
        }
        if several {
            write!(f, ")")?;
        }
        Ok(())
    }
}

/// The enum of the variants a caller chooses between. Nothing when no
/// variant is asked for.
fn write_kt_variant_enum(
    f: &mut fmt::Formatter<'_>,
    names: &Roll,
    named: [&'static str; 3],
    asked: &[crate::ChoiceVariant],
) -> fmt::Result {
    if asked.is_empty() {
        return Ok(());
    }
    writeln!(
        f,
        "/** The account types `{}` may be passed as. */",
        named[2]
    )?;
    write!(f, "enum class {} {{ ", kt_variant_enum_name(names, named))?;
    for (i, variant) in asked.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{}", variant.name)?;
    }
    writeln!(f, " }}")?;
    writeln!(f)
}

/// The property that names the variant an account is passed as, written
/// after the account's own. Nothing when no variant is asked for.
fn write_kt_variant_field(
    f: &mut fmt::Formatter<'_>,
    names: &Roll,
    name: &str,
    named: [&'static str; 3],
    asked: &[crate::ChoiceVariant],
) -> fmt::Result {
    if asked.is_empty() {
        return Ok(());
    }
    write!(f, "    /** Which variant `")?;
    write_kt_camel(f, name)?;
    writeln!(f, "` is passed as. One that signs makes it a signer. */")?;
    write!(f, "    val ")?;
    write_kt_camel(f, name)?;
    writeln!(f, "As: {},", kt_variant_enum_name(names, named))
}

/// Generates Kotlin instruction builders from a `ProgramManifest`.
pub struct KtInstructions<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for KtInstructions<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", KtInstructionsNamed(self.0, &kt_names(self.0)?))
    }
}

/// `Instructions.kt`, written with the names the whole client settled on.
struct KtInstructionsNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for KtInstructionsNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        let names = self.1;

        writeln!(f, "// Auto-generated by hopper client gen --kt")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(
            f,
            "package hopper.generated.{}",
            prog.name.replace('-', "_")
        )?;
        writeln!(f)?;
        writeln!(f, "import org.sol4k.PublicKey")?;
        writeln!(f, "import org.sol4k.AccountMeta")?;
        writeln!(f, "import org.sol4k.instruction.BaseInstruction")?;
        writeln!(f, "import org.sol4k.instruction.Instruction")?;
        writeln!(f, "import java.nio.ByteBuffer")?;
        writeln!(f, "import java.nio.ByteOrder")?;
        writeln!(f)?;

        for ix in prog.instructions.iter() {
            let n = Spelled::new(names, Owner::instruction(ix.name), kt_cases(ix.name));
            // Args data class
            if !ix.args.is_empty() {
                writeln!(f, "data class {}(", n.pascal("", "Args"))?;
                for (i, arg) in ix.args.iter().enumerate() {
                    write!(f, "    val ")?;
                    write_kt_member(f, arg.name)?;
                    match arg.encoding {
                        ArgEncoding::BoundedString { .. } => write!(f, ": String")?,
                        // A list of values when the manifest spells an
                        // element Kotlin has a type for. Otherwise one-byte
                        // elements are a byte string and wider ones a list,
                        // each element its encoded bytes.
                        ArgEncoding::BoundedVec { element_size, .. } => {
                            match (kt_vec_element(arg), element_size) {
                                (Some(element), _) => write!(f, ": List<{}>", kt_type(element))?,
                                (None, 1) => write!(f, ": ByteArray")?,
                                (None, _) => write!(f, ": List<ByteArray>")?,
                            }
                        }
                        // The rest of the data, as many bytes as there are.
                        ArgEncoding::Rest => write!(f, ": ByteArray")?,
                        ArgEncoding::Fixed => match option_value_type(arg) {
                            // Nullable: `null` is the absent value.
                            Some(value) => write!(f, ": {}?", kt_type(value))?,
                            None => write!(f, ": {}", kt_type(arg.value_type()))?,
                        },
                    }
                    if i + 1 < ix.args.len() {
                        writeln!(f, ",")?;
                    } else {
                        writeln!(f)?;
                    }
                }
                writeln!(f, ")")?;
                writeln!(f)?;
            }

            // The account groups a caller passes by name, and the remaining
            // accounts left for it to pass one by one.
            let groups = ix.typed_groups();
            let free = ix.free_remaining();

            // The keys of each group, written once for a group several
            // instructions take.
            for group in groups {
                if !group_keys_are_new(prog, ix, group) {
                    continue;
                }
                writeln!(
                    f,
                    "/** The accounts of one group of `{}`, in the order the program takes them. */",
                    if group.group.is_empty() {
                        group.name
                    } else {
                        group.group
                    }
                )?;
                writeln!(
                    f,
                    "data class {}(",
                    kt_group_keys_name(names, prog, ix, group)
                )?;
                for account in group.accounts {
                    // An account at a fixed address is the builder's to
                    // write.
                    if group_account_fixed(group, account).is_some() {
                        continue;
                    }
                    write!(f, "    val ")?;
                    write_kt_member(f, account.name)?;
                    writeln!(f, ": PublicKey,")?;
                    write_kt_variant_field(
                        f,
                        names,
                        account.name,
                        group_variant_name_parts(prog, ix, group, account),
                        group_asked_variants(group, account),
                    )?;
                }
                writeln!(f, ")")?;
                writeln!(f)?;
                for account in group.accounts {
                    write_kt_variant_enum(
                        f,
                        names,
                        group_variant_name_parts(prog, ix, group, account),
                        group_asked_variants(group, account),
                    )?;
                }
            }

            // The variants of each choice the caller names.
            for acc in ix.accounts.iter() {
                write_kt_variant_enum(
                    f,
                    names,
                    account_variant_name_parts(ix, acc),
                    account_asked_variants(prog, ix, acc),
                )?;
            }

            // Accounts data class: only caller-provided accounts. PDAs are
            // derived in the builder, so callers never pass (or mis-derive) them.
            if !groups.is_empty()
                || ix.accounts.iter().any(|acc| {
                    !account_is_placed(prog, ix, acc) || account_is_optional(prog, ix, acc)
                })
            {
                write!(f, "data ")?;
            }
            writeln!(f, "class {}(", n.pascal("", "Accounts"))?;
            for (i, acc) in ix.accounts.iter().enumerate() {
                let optional = account_is_optional(prog, ix, acc);
                // Whether an account that may be left out is passed is the
                // caller's to say, also when the builder finds its address.
                if account_is_placed(prog, ix, acc) {
                    if optional {
                        write!(f, "    /** Whether `")?;
                        write_kt_camel(f, acc.name)?;
                        writeln!(
                            f,
                            "` is passed. The builder finds its address. `false` leaves it out: the program's own address takes its place. */"
                        )?;
                        write!(f, "    val ")?;
                        write_kt_member(f, acc.name)?;
                        writeln!(f, ": Boolean = true,")?;
                    }
                    continue;
                }
                if optional {
                    writeln!(
                        f,
                        "    /** `null` leaves it out: the program's own address takes its place. */"
                    )?;
                }
                write!(f, "    val ")?;
                write_kt_member(f, acc.name)?;
                write!(f, ": PublicKey{}", if optional { "? = null" } else { "" })?;
                let asked = account_asked_variants(prog, ix, acc);
                if i + 1 < ix.accounts.len() || !groups.is_empty() || !asked.is_empty() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
                write_kt_variant_field(
                    f,
                    names,
                    acc.name,
                    account_variant_name_parts(ix, acc),
                    asked,
                )?;
            }
            for group in groups {
                write!(f, "    val ")?;
                write_kt_member(f, group.name)?;
                writeln!(f, ": List<{}>,", kt_group_keys_name(names, prog, ix, group))?;
            }
            writeln!(f, ")")?;
            writeln!(f)?;

            // Builder function
            writeln!(f, "fun {}(", n.pascal("create", "Instruction"))?;
            if !ix.args.is_empty() {
                writeln!(f, "    args: {},", n.pascal("", "Args"))?;
            }
            writeln!(f, "    accounts: {},", n.pascal("", "Accounts"))?;
            writeln!(f, "    programId: PublicKey,")?;
            if free.is_some() {
                writeln!(f, "    remainingAccounts: List<AccountMeta> = emptyList(),")?;
            }
            writeln!(f, "): Instruction {{")?;

            // A count the program would refuse is refused here.
            for group in groups {
                write_kt_group_count_check(f, ix, group)?;
            }
            if let Some(free) = free {
                writeln!(
                    f,
                    "    require(remainingAccounts.size <= {free}) {{ \"{} accepts at most {free} remaining accounts\" }}",
                    ix.name
                )?;
            }

            // What the builder calls each account it places. One named
            // as the builder names its own (`data`, `keys`) is set apart
            // from it.
            let placed = kotlin_locals(ix.accounts.iter().map(|acc| acc.name));

            // An address the program fixes, before the derived ones: it can
            // be a seed of one of them.
            if ix
                .accounts
                .iter()
                .any(|acc| account_fixed(prog, ix, acc).is_some())
            {
                writeln!(f, "    // Addresses the program fixes.")?;
                for (acc, local) in ix.accounts.iter().zip(&placed) {
                    let Some(fixed) = account_fixed(prog, ix, acc) else {
                        continue;
                    };
                    write!(f, "    val {local}")?;
                    match fixed {
                        Fixed::Address(address) => writeln!(f, " = PublicKey(\"{address}\")")?,
                        // The program itself, which the caller already passes.
                        Fixed::Program => writeln!(f, " = programId")?,
                    }
                }
                writeln!(f)?;
            }

            // Resolve program-derived addresses from their on-chain seeds,
            // and the ones an address recipe finds from its own.
            let found = find_order(prog, ix);
            if !found.is_empty() {
                writeln!(
                    f,
                    "    // Program-derived addresses, resolved from on-chain seeds."
                )?;
                // What a seed that names an account reads: the builder's
                // own value for one it places, the caller's key for any
                // other.
                let write_account = |f: &mut fmt::Formatter<'_>, name: &str| -> fmt::Result {
                    let refs_pda = ix
                        .accounts
                        .iter()
                        .position(|a| a.name == name && account_is_placed(prog, ix, a));
                    // An account that is left out is the program's
                    // address on the wire, and that is the seed the
                    // program reads.
                    let left_out = ix
                        .accounts
                        .iter()
                        .any(|a| a.name == name && account_is_optional(prog, ix, a));
                    match refs_pda {
                        // One the builder places is still the program's
                        // when the caller's flag leaves it out.
                        Some(at) if left_out => {
                            write!(f, "if (accounts.")?;
                            write_kt_member(f, name)?;
                            write!(f, ") {} else programId", placed[at])
                        }
                        Some(at) => write!(f, "{}", placed[at]),
                        None if left_out => {
                            write!(f, "(accounts.")?;
                            write_kt_member(f, name)?;
                            write!(f, " ?: programId)")
                        }
                        None => {
                            write!(f, "accounts.")?;
                            write_kt_member(f, name)
                        }
                    }
                };
                let write_bytes = |f: &mut fmt::Formatter<'_>,
                                   bytes: &mut dyn Iterator<Item = u8>|
                 -> fmt::Result {
                    write!(f, "PublicKey(byteArrayOf(")?;
                    for (n, byte) in bytes.enumerate() {
                        if n > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "0x{:02x}.toByte()", byte)?;
                    }
                    write!(f, "))")
                };
                // Each after the ones that seed it, wherever the
                // context declares them.
                for at in found {
                    let (acc, local) = (&ix.accounts[at], &placed[at]);
                    let recipe = account_recipe(prog, ix, acc);
                    writeln!(f, "    val {local} = PublicKey.findProgramAddress(")?;
                    writeln!(f, "        listOf(")?;
                    match recipe {
                        None => {
                            for (i, seed) in acc.seeds.iter().enumerate() {
                                let comma = if i + 1 < acc.seeds.len() { "," } else { "" };
                                write!(f, "            ")?;
                                match crate::classify_seed(seed) {
                                    crate::SeedPart::Literal(text) => {
                                        write!(f, "PublicKey(")?;
                                        write_kt_string(f, text)?;
                                        write!(f, ".toByteArray(Charsets.UTF_8))")?;
                                    }
                                    crate::SeedPart::Bytes(digits) => {
                                        write_bytes(f, &mut crate::seed_hex_bytes(digits))?;
                                    }
                                    crate::SeedPart::Account(name) => write_account(f, name)?,
                                    crate::SeedPart::Arg(_) => {
                                        if let Some(integer) = integer_seed(ix, seed) {
                                            write_kt_integer_seed(f, &integer)?;
                                        }
                                    }
                                    crate::SeedPart::Unknown(_) => {}
                                }
                                writeln!(f, "{}", comma)?;
                            }
                        }
                        // The seeds a recipe gives, under the program it
                        // names.
                        Some(recipe) => {
                            for (i, seed) in recipe.seeds.iter().enumerate() {
                                let comma = if i + 1 < recipe.seeds.len() { "," } else { "" };
                                write!(f, "            ")?;
                                match seed {
                                    RecipeSeed::Bytes(bytes) => match plain_seed_text(bytes) {
                                        Some(text) => {
                                            write!(f, "PublicKey(")?;
                                            write_kt_string(f, text)?;
                                            write!(f, ".toByteArray(Charsets.UTF_8))")?;
                                        }
                                        None => write_bytes(f, &mut bytes.iter().copied())?,
                                    },
                                    RecipeSeed::Address(address) => {
                                        write!(
                                            f,
                                            "PublicKey(\"{}\")",
                                            crate::Base58Address(*address)
                                        )?;
                                    }
                                    RecipeSeed::Account(name) => write_account(f, name)?,
                                    RecipeSeed::Integer { .. } => {
                                        if let Some(integer) = recipe_integer(ix, seed) {
                                            write_kt_integer_seed(f, &integer)?;
                                        }
                                    }
                                }
                                writeln!(f, "{}", comma)?;
                            }
                        }
                    }
                    writeln!(f, "        ),")?;
                    match recipe.map(|recipe| recipe.program) {
                        None | Some(RecipeProgram::Executing) => {
                            writeln!(f, "        programId,")?;
                        }
                        Some(RecipeProgram::Address(address)) => {
                            writeln!(
                                f,
                                "        PublicKey(\"{}\"),",
                                crate::Base58Address(address)
                            )?;
                        }
                        Some(RecipeProgram::Account(name)) => {
                            write!(f, "        ")?;
                            write_account(f, name)?;
                            writeln!(f, ",")?;
                        }
                    }
                    writeln!(f, "    ).publicKey")?;
                }
                writeln!(f)?;
            }

            if ix.args.iter().any(|arg| arg.encoding != ArgEncoding::Fixed) {
                write_kt_dynamic_data(f, ix)?;
            } else {
                let data_size = instruction_data_size(ix);
                writeln!(f, "    val data = ByteArray({})", data_size)?;
                for (i, byte) in ix.discriminator.iter().enumerate() {
                    writeln!(
                        f,
                        "    data[{i}] = {byte}.toByte() // instruction discriminator"
                    )?;
                }

                let mut offset = ix.discriminator.len();
                for arg in ix.args.iter() {
                    write_kt_fixed_arg(f, arg, &offset, &(offset + 1))?;
                    offset += arg.size as usize;
                }
            }

            writeln!(f)?;
            writeln!(
                f,
                "    val keys = {}<AccountMeta>(",
                if groups.is_empty() && free.is_none() {
                    "listOf"
                } else {
                    "mutableListOf"
                }
            )?;
            for (idx, (acc, local)) in ix.accounts.iter().zip(&placed).enumerate() {
                // An account a complete write set clears goes read-only,
                // as it does in every client.
                let writable = ix.effective_writable(idx, acc.writable);
                // An account that is left out is the program's own address,
                // which signs nothing and is not written.
                let left_out = "AccountMeta(programId, signer = false, writable = false)";
                if account_is_optional(prog, ix, acc) {
                    if account_is_placed(prog, ix, acc) {
                        write!(f, "        if (accounts.")?;
                        write_kt_member(f, acc.name)?;
                        write!(f, ") AccountMeta({local}")?;
                    } else {
                        write!(f, "        accounts.")?;
                        write_kt_member(f, acc.name)?;
                        write!(f, "?.let {{ AccountMeta(it")?;
                    }
                    write!(
                        f,
                        ", signer = {}, writable = {})",
                        KtSigns::of(names, prog, ix, acc),
                        writable
                    )?;
                    if account_is_placed(prog, ix, acc) {
                        writeln!(f, " else {left_out},")?;
                    } else {
                        writeln!(f, " }} ?: {left_out},")?;
                    }
                    continue;
                }
                if account_is_placed(prog, ix, acc) {
                    write!(f, "        AccountMeta({local}")?;
                } else {
                    write!(f, "        AccountMeta(accounts.")?;
                    write_kt_member(f, acc.name)?;
                }
                writeln!(
                    f,
                    ", signer = {}, writable = {}),",
                    KtSigns::of(names, prog, ix, acc),
                    writable
                )?;
            }
            writeln!(f, "    )")?;
            // Groups first, in the order the context declares them, each
            // account with the flags its group declares. Then what the
            // caller passes by hand.
            for group in groups {
                write!(f, "    for (group in accounts.")?;
                write_kt_member(f, group.name)?;
                writeln!(f, ") {{")?;
                for account in group.accounts {
                    match group_account_fixed(group, account) {
                        Some(address) => {
                            write!(f, "        keys.add(AccountMeta(PublicKey(\"{address}\")")?
                        }
                        None => {
                            write!(f, "        keys.add(AccountMeta(group.")?;
                            write_kt_member(f, account.name)?;
                        }
                    }
                    writeln!(
                        f,
                        ", signer = {}, writable = {}))",
                        KtSigns::in_group(names, prog, ix, group, account),
                        account.writable
                    )?;
                }
                writeln!(f, "    }}")?;
            }
            if free.is_some() {
                writeln!(f, "    keys.addAll(remainingAccounts)")?;
            }
            writeln!(f)?;
            writeln!(f, "    return BaseInstruction(data, keys, programId)")?;
            writeln!(f, "}}")?;
            writeln!(f)?;

            // The decoder for the value the handler returns. The caller
            // passes the return data of a simulation, after checking that
            // this program is the one that set it.
            if let Some(returned) = ix.returns {
                let size = usize::from(returned.size);
                let canonical = returned_read_type(&returned);
                writeln!(
                    f,
                    "/** The value `{}` returns, from the instruction's return data. */",
                    ix.name
                )?;
                writeln!(
                    f,
                    "fun {}(data: ByteArray): {} {{",
                    n.pascal("decode", "Return"),
                    kt_type(canonical)
                )?;
                writeln!(
                    f,
                    "    require(data.size == {size}) {{ \"{} returns {size} bytes, got ${{data.size}}\" }}",
                    ix.name
                )?;
                write!(f, "    return ")?;
                write_kt_decode_expr(f, canonical, 0, size)?;
                writeln!(f)?;
                writeln!(f, "}}")?;
                writeln!(f)?;
            }
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Kotlin Events
// ---------------------------------------------------------------------------

/// Generates Kotlin event data classes and decoders.
pub struct KtEvents<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for KtEvents<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", KtEventsNamed(self.0, &kt_names(self.0)?))
    }
}

/// `Events.kt`, written with the names the whole client settled on.
struct KtEventsNamed<'a>(&'a ProgramManifest, &'a Roll);

impl fmt::Display for KtEventsNamed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        let names = self.1;

        writeln!(f, "// Auto-generated by hopper client gen --kt")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(
            f,
            "package hopper.generated.{}",
            prog.name.replace('-', "_")
        )?;
        writeln!(f)?;
        writeln!(f, "import org.sol4k.PublicKey")?;
        writeln!(f, "import java.nio.ByteBuffer")?;
        writeln!(f, "import java.nio.ByteOrder")?;
        writeln!(f)?;

        if prog.events.is_empty() {
            writeln!(f, "// No events defined for this program.")?;
            return Ok(());
        }

        for event in prog.events.iter() {
            let n = Spelled::new(names, Owner::event(event.name), kt_cases(event.name));
            writeln!(f, "data class {}(", n.pascal("", "Event"))?;
            for (i, field) in event.fields.iter().enumerate() {
                write!(f, "    val ")?;
                write_kt_member(f, field.name)?;
                write!(f, ": {}", kt_type(field.value_type()))?;
                if i + 1 < event.fields.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, ")")?;
            writeln!(f)?;

            writeln!(
                f,
                "const val {}: Byte = {}",
                n.upper("", "_EVENT_DISC"),
                event.tag
            )?;
            writeln!(
                f,
                "const val {}: Int = {}",
                n.upper("", "_EVENT_DATA_LEN"),
                event_data_size(event)
            )?;
            writeln!(f)?;

            writeln!(
                f,
                "fun {}(data: ByteArray): {} {{",
                n.pascal("decode", "Event"),
                n.pascal("", "Event")
            )?;
            writeln!(
                f,
                "    require(data.size >= {}) {{ \"Data too small for {} event\" }}",
                n.upper("", "_EVENT_DATA_LEN"),
                event.name
            )?;
            writeln!(
                f,
                "    require(data[0] == {}) {{ \"Event tag mismatch\" }}",
                n.upper("", "_EVENT_DISC")
            )?;

            let bound = kotlin_locals(event.fields.iter().map(|field| field.name));
            for (field, local) in event.fields.iter().zip(&bound) {
                let offset = field.offset as usize + 1;
                let end = offset + field.size as usize;
                write!(f, "    val {local} = ")?;
                write_kt_decode_expr(f, field.value_type(), offset, end)?;
                writeln!(f)?;
            }

            writeln!(f, "    return {}(", n.pascal("", "Event"))?;
            for (i, (field, local)) in event.fields.iter().zip(&bound).enumerate() {
                write!(f, "        ")?;
                write_kt_member(f, field.name)?;
                write!(f, " = {local}")?;
                if i + 1 < event.fields.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "    )")?;
            writeln!(f, "}}")?;
            writeln!(f)?;
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Kotlin Types
// ---------------------------------------------------------------------------

/// Generates Kotlin header type and discriminator constants.
pub struct KtTypes<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for KtTypes<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;

        writeln!(f, "// Auto-generated by hopper client gen --kt")?;
        writeln!(f, "// Program: {} v{}", prog.name, prog.version)?;
        writeln!(f, "// DO NOT EDIT")?;
        writeln!(f)?;
        writeln!(
            f,
            "package hopper.generated.{}",
            prog.name.replace('-', "_")
        )?;
        writeln!(f)?;
        writeln!(f, "import java.nio.ByteBuffer")?;
        writeln!(f, "import java.nio.ByteOrder")?;
        writeln!(f)?;
        writeln!(f, "/** Hopper account header (16 bytes). */")?;
        writeln!(f, "data class HopperHeader(")?;
        writeln!(f, "    val disc: UByte,")?;
        writeln!(f, "    val version: UByte,")?;
        writeln!(f, "    val flags: UShort,")?;
        writeln!(f, "    val layoutId: ByteArray,")?;
        writeln!(f, "    val schemaEpoch: UInt")?;
        writeln!(f, ")")?;
        writeln!(f)?;
        writeln!(f, "private const val TYPES_HEADER_SIZE: Int = 16")?;
        writeln!(f, "private const val TYPES_LAYOUT_ID_OFFSET: Int = 4")?;
        writeln!(f, "private const val TYPES_LAYOUT_ID_LENGTH: Int = 8")?;
        writeln!(f)?;
        writeln!(
            f,
            "/** Decode an account header using the declared layout IDs. */"
        )?;
        writeln!(f, "fun decodeHeader(data: ByteArray): HopperHeader {{")?;
        for layout in prog.layouts.iter().filter(|m| m.has_short_header()) {
            let disc = if layout.has_tag9() && !layout.has_seeded_tag9() {
                "(data[0].toInt() and 7)"
            } else {
                "data[0].toInt()"
            };
            let version = if layout.has_seeded_tag9() {
                "1"
            } else if layout.has_tag9() {
                "((data[0].toInt() ushr 3) and 7)"
            } else if layout.has_packed_epoch() {
                "(data[1].toInt() and 63)"
            } else {
                "data[1].toInt()"
            };
            write!(
                f,
                "    if (data.size >= {} && {disc} == {} && {version} == {}",
                layout.header_len(),
                layout.disc as i8,
                layout.version as i8
            )?;
            for (i, byte) in layout.layout_id.iter().enumerate() {
                write!(
                    f,
                    " && data[{}].toInt() == {}",
                    i + layout.layout_id_offset(),
                    *byte as i8
                )?;
            }
            writeln!(f, ") {{")?;
            if layout.has_tag9() {
                writeln!(f, "        val epoch = data[0].toUByte().toUInt() shr 6")?;
            } else if layout.has_packed_epoch() {
                writeln!(f, "        val epoch = data[1].toUByte().toUInt() shr 6")?;
            } else if layout.has_epoch8() {
                writeln!(f, "        val epoch = data[2].toUByte().toUInt()")?;
            } else {
                writeln!(f, "        val epoch = ByteBuffer.wrap(data, 2, 2).order(ByteOrder.LITTLE_ENDIAN).short.toUShort().toUInt()")?;
            }
            writeln!(f, "        return HopperHeader({disc}.toUByte(), {version}.toUByte(), 0u.toUShort(), data.copyOfRange({}, {}), epoch)",layout.layout_id_offset(),layout.header_prefix_len())?;
            writeln!(f, "    }}")?;
        }
        writeln!(
            f,
            "    require(data.size >= TYPES_HEADER_SIZE) {{ \"Data too small for header\" }}"
        )?;
        writeln!(f, "    return HopperHeader(")?;
        writeln!(f, "        disc = data[0].toUByte(),")?;
        writeln!(f, "        version = data[1].toUByte(),")?;
        writeln!(
            f,
            "        flags = ByteBuffer.wrap(data, 2, 2).order(ByteOrder.LITTLE_ENDIAN).short.toUShort(),"
        )?;
        writeln!(
            f,
            "        layoutId = data.copyOfRange(TYPES_LAYOUT_ID_OFFSET, TYPES_LAYOUT_ID_OFFSET + TYPES_LAYOUT_ID_LENGTH),"
        )?;
        writeln!(
            f,
            "        schemaEpoch = ByteBuffer.wrap(data, 12, 4).order(ByteOrder.LITTLE_ENDIAN).int.toUInt()"
        )?;
        writeln!(f, "    )")?;
        writeln!(f, "}}")?;
        writeln!(f)?;
        writeln!(
            f,
            "/** All account discriminators for {} v{}. */",
            prog.name, prog.version
        )?;
        writeln!(f, "object Discriminators {{")?;
        for layout in prog.layouts.iter() {
            write!(f, "    const val ")?;
            write_kt_const(f, layout.name)?;
            writeln!(f, ": Byte = {}", layout.disc)?;
        }
        writeln!(f, "}}")?;

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Full Kotlin Client Generator
// ---------------------------------------------------------------------------

/// Generates all Kotlin client files for a program.
///
/// Output format uses file markers like the TypeScript generator:
/// ```text
/// === Types.kt ===
/// <contents>
/// === Accounts.kt ===
/// <contents>
/// === Instructions.kt ===
/// <contents>
/// === Events.kt ===
/// <contents>
/// ```
pub struct KtClientGen<'a>(pub &'a ProgramManifest);

impl fmt::Display for KtClientGen<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        KtWithSnapshots(self.0, "").fmt(f)
    }
}

pub(crate) struct KtWithSnapshots<'a>(pub(crate) &'a ProgramManifest, pub(crate) &'a str);
impl fmt::Display for KtWithSnapshots<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        roll::settled(f, crate::reserved::KOTLIN_KEPT, |f, names| {
            write_kt_client(f, prog, names, self.1)
        })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use crate::{
        AccountEntry, ArgDescriptor, EventDescriptor, FieldDescriptor, FieldIntent, LayoutManifest,
    };
    use alloc::string::ToString;

    /// web3.js 1.99.0 has a version 1 message of its own, so a version
    /// number no longer says whose message it is. With the test on the
    /// number, the module did not type-check against that release and
    /// refused its message. `scripts/test-typescript-sdk-types.cjs` runs
    /// the module; this keeps the test on the shape.
    #[test]
    fn the_transactions_module_tells_a_kit_message_by_its_shape() {
        assert!(TS_TRANSACTIONS_MODULE.contains("return \"staticAccounts\" in message;"));
        assert_eq!(
            TS_TRANSACTIONS_MODULE.matches("!isKitV1(message)").count(),
            2
        );
        assert!(!TS_TRANSACTIONS_MODULE.contains("message.version"));
    }

    #[test]
    fn escaped_literal_seeds_stay_caller_provided() {
        // The instruction of the test manifest has an `authority`.
        let m = test_manifest();
        let ix = &m.instructions[0];
        assert!(ix.accounts.iter().any(|a| a.name == "authority"));
        let plain = AccountEntry {
            name: "vault",
            seeds: &["b\"vault\"", "authority"],
            ..AccountEntry::PROVIDED
        };
        assert!(account_is_auto_pda(ix, &plain));
        assert!(account_is_derived(ix, &plain));

        // A name that is no account of the instruction is not one a client
        // can write, whatever the text makes it look like.
        let stranger = AccountEntry {
            name: "vault",
            seeds: &["b\"vault\"", "owner"],
            ..AccountEntry::PROVIDED
        };
        assert!(!account_is_auto_pda(ix, &stranger));
        assert!(!account_is_derived(ix, &stranger));

        // Source text `b"a\x01"` is two bytes on chain; copying the spelling
        // would derive from four.
        let escaped = AccountEntry {
            name: "vault",
            seeds: &["b\"a\\x01\""],
            ..AccountEntry::PROVIDED
        };
        assert!(!account_is_auto_pda(ix, &escaped));
        assert!(!account_is_derived(ix, &escaped));
    }

    fn test_manifest() -> ProgramManifest {
        static FIELDS: &[FieldDescriptor] = &[
            FieldDescriptor {
                name: "authority",
                canonical_type: "Pubkey",
                size: 32,
                offset: 16,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "amount",
                canonical_type: "u64",
                size: 8,
                offset: 48,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "is_active",
                canonical_type: "bool",
                size: 1,
                offset: 56,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
        ];

        static LAYOUTS: &[LayoutManifest] = &[LayoutManifest {
            name: "vault",
            disc: 1,
            version: 1,
            layout_id: [0xAA, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44],
            total_size: 64,
            has_dynamic_tail: false,
            field_count: 3,
            fields: FIELDS,
        }];

        static ARGS: &[ArgDescriptor] = &[ArgDescriptor {
            name: "amount",
            canonical_type: "u64",
            size: 8,
            encoding: crate::ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }];

        static ACCOUNTS: &[AccountEntry] = &[
            AccountEntry {
                name: "authority",
                writable: false,
                signer: true,
                layout_ref: "",
                seeds: &[],
                address: None,
                variants: &[],
            },
            AccountEntry {
                name: "vault",
                writable: true,
                signer: false,
                layout_ref: "vault",
                seeds: &["b\"vault\"", "authority.key().as_ref()"],
                address: None,
                variants: &[],
            },
        ];

        static INSTRUCTIONS: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 0,
            discriminator: &[0],
            args: ARGS,
            accounts: ACCOUNTS,
            remaining_accounts: None,
            capabilities: &["write"],
            policy_pack: "standard",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];

        static EVENT_FIELDS: &[FieldDescriptor] = &[
            FieldDescriptor {
                name: "depositor",
                canonical_type: "Pubkey",
                size: 32,
                offset: 0,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "amount",
                canonical_type: "u64",
                size: 8,
                offset: 32,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
        ];

        static EVENTS: &[EventDescriptor] = &[EventDescriptor {
            name: "deposit_event",
            tag: 0,
            fields: EVENT_FIELDS,
        }];

        ProgramManifest {
            errors: &[],
            name: "test_vault",
            version: "0.1.0",
            description: "A test vault program",
            layouts: LAYOUTS,
            layout_metadata: &[],
            instructions: INSTRUCTIONS,
            events: EVENTS,
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    fn compact_manifest() -> ProgramManifest {
        static FIELDS: &[FieldDescriptor] = &[
            FieldDescriptor {
                name: "authority",
                canonical_type: "Pubkey",
                size: 32,
                offset: 1,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "balance",
                canonical_type: "u64",
                size: 8,
                offset: 33,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
        ];

        static LAYOUTS: &[LayoutManifest] = &[LayoutManifest {
            name: "compact_vault",
            disc: 7,
            version: 1,
            layout_id: [0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80],
            total_size: 41,
            has_dynamic_tail: false,
            field_count: 2,
            fields: FIELDS,
        }];

        ProgramManifest {
            errors: &[],
            name: "compact_vault_program",
            version: "0.1.0",
            description: "A compact account manifest",
            layouts: LAYOUTS,
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    fn dynamic_compact_manifest() -> ProgramManifest {
        let fixed = compact_manifest();
        let dynamic_layout = LayoutManifest {
            has_dynamic_tail: true,
            ..fixed.layouts[0]
        };
        ProgramManifest {
            errors: &[],
            layouts: alloc::boxed::Box::leak(alloc::boxed::Box::new([dynamic_layout])),
            ..fixed
        }
    }

    #[test]
    fn ts_accounts_generates_interface() {
        let m = test_manifest();
        let output = TsAccounts(&m).to_string();
        assert!(output.contains("export interface Vault {"));
        assert!(output.contains("authority: PublicKey;"));
        assert!(output.contains("amount: bigint;"));
        assert!(output.contains("isActive: boolean;"));
    }

    #[test]
    fn ts_accounts_generates_decoder() {
        let m = test_manifest();
        let output = TsAccounts(&m).to_string();
        assert!(output.contains("export function decodeVault(data: Uint8Array)"));
        assert!(output.contains("export function decodeVault(data: Uint8Array): \n  Vault {\n  assertVaultLayout(data);"));
        assert!(
            output.contains("throw new Error(`Data too small for vault: ${data.length} < 64`);")
        );
        assert!(output.contains("new PublicKey(data.slice(16, 48))"));
        assert!(output.contains("amount: view.getBigUint64(48, true),"));
        assert!(output.contains("data[56] !== 0"));
    }

    #[test]
    fn ts_accounts_generates_discriminator() {
        let m = test_manifest();
        let output = TsAccounts(&m).to_string();
        assert!(output.contains("export const VAULT_DISC = 1;"));
    }

    #[test]
    fn kit_client_uses_native_addresses_and_shared_instruction_encoding() {
        let manifest = test_manifest();
        let output = TsKitClient(&manifest).to_string();
        assert!(output.contains("from \"@solana/kit\""));
        assert!(!output.contains("@solana/web3.js"));
        assert!(!output.contains("Buffer.from"));
        assert!(output.contains("export function createDepositInstruction("));
        assert!(output.contains("authority: Address | TransactionSigner;"));
        assert!(output.contains("vault: Address;"));
        assert!(output.contains("view.setBigUint64(1, args.amount, true);"));
        assert!(output.contains("kitAccountMeta(accounts.vault, programId, false, true, false)"));
        assert!(output.contains("createV1Message"));
        assert!(output.contains("compareV1TransactionPlans"));
        assert!(output.contains("export function decodeVault(data: Uint8Array)"));
        assert!(output.contains("authority: getAddressDecoder().decode(data.subarray(16, 48))"));
        assert!(output.contains("amount: view.getBigUint64(48, true)"));
        assert!(output.contains("Hopper discriminator or version mismatch"));
        assert!(output.contains("export function fetchVault("));
        assert!(output.contains("export function fetchMaybeVault("));
        assert!(output.contains("export function fetchAllVault("));
        assert!(output.contains("prepareEstimatedV1Transaction"));
    }

    #[test]
    fn named_wire_types_map_to_primitives_in_typescript() {
        assert_eq!(ts_type("WireU64"), "bigint");
        assert_eq!(ts_type("WireI128"), "bigint");
        assert_eq!(ts_type("WireBool"), "boolean");
        assert_eq!(ts_type("Address"), "PublicKey");
        assert_eq!(ts_type("UnknownLayout"), "Uint8Array");
    }

    #[test]
    fn ts_instructions_generates_builder() {
        let m = test_manifest();
        let output = TsInstructions(&m).to_string();
        assert!(output.contains("export interface DepositArgs {"));
        assert!(output.contains("data: Buffer.from(data.buffer)"));
        assert!(output.contains("export interface DepositAccounts {"));
        assert!(output.contains("export function createDepositInstruction("));
        assert!(output.contains("data.set([0]); // instruction discriminator"));
        assert!(output.contains("view.setBigUint64(1, args.amount, true);"));
    }

    #[test]
    fn ts_instructions_account_meta() {
        let m = test_manifest();
        let output = TsInstructions(&m).to_string();
        // `authority` is caller-provided; `vault` is a PDA, so its key comes
        // from the derived local, not `accounts.vault`.
        assert!(output.contains("accounts.authority, isSigner: true, isWritable: false"));
        assert!(output.contains("pubkey: vault, isSigner: false, isWritable: true"));
        assert!(!output.contains("accounts.vault"));
    }

    #[test]
    fn ts_instructions_auto_derives_pda_accounts() {
        let m = test_manifest();
        let output = TsInstructions(&m).to_string();

        // The PDA account is dropped from the caller-facing interface...
        assert!(output.contains("export interface DepositAccounts {"));
        assert!(output.contains("  authority: PublicKey;"));
        assert!(!output.contains("  vault: PublicKey;"));

        // ...and derived in the builder from its on-chain seeds: the literal
        // `b"vault"` and the `authority` account's address.
        assert!(output.contains("const [vault] = PublicKey.findProgramAddressSync("));
        assert!(output.contains("[Buffer.from(\"vault\"), accounts.authority.toBuffer()],"));
        assert!(output.contains("    programId,"));
    }

    #[test]
    fn ts_events_generates_decoder() {
        let m = test_manifest();
        let output = TsEvents(&m).to_string();
        assert!(output.contains("export interface DepositEventEvent {"));
        assert!(output.contains("export function decodeDepositEventEvent(data: Uint8Array)"));
        assert!(output.contains("DEPOSIT_EVENT_EVENT_DISC = 0;"));
        assert!(output.contains("DEPOSIT_EVENT_EVENT_DATA_LEN = 41;"));
        assert!(output.contains("data[0] !== DEPOSIT_EVENT_EVENT_DISC"));
        assert!(output.contains("new PublicKey(data.slice(1, 33))"));
        assert!(output.contains("view.getBigUint64(33, true)"));
    }

    #[test]
    fn ts_events_emits_touch_map_decoder() {
        let m = test_manifest();
        let output = TsEvents(&m).to_string();
        // Wire-format constants (v1: magic 0x7A, version 0x01).
        assert!(output.contains("export const HOPPER_TOUCH_MAP_MAGIC = 0x7a;"));
        assert!(output.contains("export const HOPPER_TOUCH_MAP_VERSION = 0x01;"));
        // Pure, versioned decoder returning null on any mismatch.
        assert!(output.contains(
            "export function decodeHopperTouchMap(data: Uint8Array): HopperTouchMap | null {"
        ));
        assert!(output.contains(
            "if (data[0] !== HOPPER_TOUCH_MAP_MAGIC || data[1] !== HOPPER_TOUCH_MAP_VERSION) return null;"
        ));
        // Exact-length equation guards against misreading other payloads.
        assert!(output.contains("if (data.length !== 4 + count * 9) return null;"));
        // Record decode: packed u32 LE, top bit = write, low 31 = offset.
        assert!(output.contains("const packed = view.getUint32(base + 1, true);"));
        assert!(output.contains("offset: packed & 0x7fffffff,"));
        assert!(output.contains("write: (packed & 0x80000000) !== 0,"));
        assert!(output.contains("size: view.getUint32(base + 5, true),"));
        // Honesty flags surface in the decoded shape.
        assert!(output.contains("overflowed: (flags & 0x01) !== 0,"));
        assert!(output.contains("recordsSkipped: (flags & 0x02) !== 0,"));
    }

    #[test]
    fn ts_touch_map_decoder_is_emitted_even_without_events() {
        let m = compact_manifest();
        let output = TsEvents(&m).to_string();
        assert!(output.contains("export function decodeHopperTouchMap"));
        assert!(output.contains("// No events defined for this program."));
    }

    #[test]
    fn short_headers_in_mixed_clients_use_their_own_epoch_offset() {
        const SHORT: LayoutManifest = LayoutManifest {
            name: "Short",
            disc: 93,
            version: 1,
            layout_id: [0xf3; 8],
            total_size: 13,
            has_dynamic_tail: false,
            field_count: 1,
            fields: &[FieldDescriptor {
                name: "value",
                canonical_type: "u8",
                size: 1,
                offset: 12,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            }],
        };
        let mut m = test_manifest();
        const WIDE: LayoutManifest = LayoutManifest {
            name: "Wide",
            disc: 1,
            layout_id: [0x44; 8],
            total_size: 17,
            fields: &[FieldDescriptor {
                name: "value",
                canonical_type: "u8",
                size: 1,
                offset: 16,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            }],
            ..SHORT
        };
        const ONE_BYTE_EPOCH: LayoutManifest = LayoutManifest {
            name: "Flag",
            layout_id: [0xa1; 8],
            total_size: 12,
            fields: &[FieldDescriptor {
                offset: 11,
                ..SHORT.fields[0]
            }],
            ..SHORT
        };
        const PACKED: LayoutManifest = LayoutManifest {
            name: "Packed",
            layout_id: [0x77; 8],
            total_size: 11,
            fields: &[FieldDescriptor {
                offset: 10,
                ..SHORT.fields[0]
            }],
            ..SHORT
        };
        const TAGGED: LayoutManifest = LayoutManifest {
            name: "Tagged",
            disc: 1,
            version: 1,
            layout_id: [0x78; 8],
            total_size: 10,
            fields: &[FieldDescriptor {
                offset: 9,
                ..SHORT.fields[0]
            }],
            ..SHORT
        };
        const SEEDED: LayoutManifest = LayoutManifest {
            name: "Seeded",
            disc: crate::SEEDED_DISC,
            layout_id: [0x79; 8],
            ..TAGGED
        };
        m.layouts = &[SHORT, WIDE, ONE_BYTE_EPOCH, PACKED, TAGGED, SEEDED];
        assert!(TsAccounts(&m)
            .to_string()
            .contains("(data[0] & 0xff) !== 93"));
        assert!(KtAccounts(&m).to_string().contains("and 255) == 93"));
        assert!(crate::go_client::GoClientGen(&m)
            .to_string()
            .contains("data[0]&0xff != 93"));
        assert!(crate::rust_client::RsClientGen(&m)
            .to_string()
            .contains("data[0] & 0xff != 93"));
        assert!(crate::c_client::CClientGen(&m)
            .to_string()
            .contains("data[0] & 0xffu) != 93u"));
        assert!(crate::python_client::PyAccounts(&m)
            .to_string()
            .contains("buf[0] & 0xff) != 93"));
        let mut bytes = [0; 16];
        bytes[..9].copy_from_slice(&SEEDED.header_prefix()[..9]);
        assert_eq!(m.identify_from_data(&bytes).unwrap().name, "Seeded");
        let mut one = test_manifest();
        one.layouts = &[SEEDED];
        bytes[1] ^= 1;
        assert!(one.identify_from_data(&bytes).is_none());
        assert!(TsAccounts(&m)
            .to_string()
            .contains("(data[0] & 0xbf) !== 9"));
        assert!(TsTypes(&m).to_string().contains("data.slice(1, 9)"));
        assert!(KtTypes(&m).to_string().contains("data.copyOfRange(1, 9)"));
        assert!(crate::go_client::GoClientGen(&m)
            .to_string()
            .contains("data[1:9]"));
        assert!(crate::rust_client::RsClientGen(&m)
            .to_string()
            .contains("&data[1..9]"));
        assert!(crate::c_client::CClientGen(&m)
            .to_string()
            .contains("memcmp(data + 1u"));
        assert!(crate::python_client::PyAccounts(&m)
            .to_string()
            .contains("buf[1:9]"));
        let go = crate::go_client::GoClientGen(&m).to_string();
        assert!(go.contains("data[3:11]"));
        assert!(go.contains("data[4:12]"));
        let rust = crate::rust_client::RsClientGen(&m).to_string();
        assert!(rust.contains("&data[3..11]"));
        assert!(rust.contains("&data[4..12]"));
        let c = crate::c_client::CClientGen(&m).to_string();
        assert!(c.contains("data_len < 11u"));
        assert!(c.contains("data_len < 12u"));
        assert!(c.contains("memcmp(data + 3u"));
        assert!(crate::python_client::PyAccounts(&m)
            .to_string()
            .contains("buf[3:11]"));
        let ts = TsTypes(&m).to_string();
        let kt = KtTypes(&m).to_string();
        assert!(go.contains("data[2:10]"));
        assert!(rust.contains("&data[2..10]"));
        assert!(c.contains("memcmp(data + 2u"));
        assert!(crate::python_client::PyAccounts(&m)
            .to_string()
            .contains("buf[2:10]"));
        assert!(ts.contains("data.slice(2, 10)"));
        assert!(ts.contains("version: (data[1] & 63)"));
        assert!(ts.contains("schemaEpoch: data[1] >>> 6"));
        assert!(kt.contains("data.copyOfRange(2, 10)"));
        assert!(kt.contains("(data[1].toInt() and 63).toUByte()"));
        assert!(kt.contains("toUInt() shr 6"));
        assert!(ts.contains("data.slice(3, 11)"));
        assert!(kt.contains("data.copyOfRange(3, 11)"));
        assert!(ts.contains("data[11] === 243"));
        assert!(ts.contains("schemaEpoch: data[2] | (data[3] << 8)"));
        assert!(ts.contains("schemaEpoch: view.getUint32(12, true)"));
        assert!(kt.contains("data[11].toInt() == -13"));
        assert!(kt.contains("data, 2, 2"));
        assert!(kt.contains("data, 12, 4"));
        let accounts = TsAccounts(&m).to_string();
        assert!(accounts.contains("'f3f3f3f3f3f3f3f3'"));
        assert!(accounts.contains("data[0] !== 93 || (data[1] & 0xbf) !== 1"));
        assert!(accounts.contains("data[0] !== 93 || data[1] !== 1"));
        assert!(KtAccounts(&m)
            .to_string()
            .contains("\"f3f3f3f3f3f3f3f3\" -> 12"));
    }

    #[test]
    fn ts_types_generates_header() {
        let m = test_manifest();
        let output = TsTypes(&m).to_string();
        assert!(output.contains("export interface HopperHeader {"));
        assert!(output.contains("export function decodeHeader(data: Uint8Array)"));
        assert!(output.contains("flags: view.getUint16(2, true),"));
        assert!(output.contains(
            "layoutId: data.slice(LAYOUT_ID_OFFSET, LAYOUT_ID_OFFSET + LAYOUT_ID_LENGTH),"
        ));
        assert!(output.contains("schemaEpoch: view.getUint32(12, true),"));
        assert!(output.contains("Vault: 1,"));
    }

    #[test]
    fn ts_decode_header_and_assert_layout_id_share_offset() {
        let m = test_manifest();
        let accounts = TsAccounts(&m).to_string();
        let types = TsTypes(&m).to_string();
        assert!(accounts.contains("export const LAYOUT_ID_OFFSET = 4;"));
        assert!(accounts.contains("data[LAYOUT_ID_OFFSET + i]"));
        assert!(types.contains("const LAYOUT_ID_OFFSET = 4;"));
        assert!(types.contains("data.slice(LAYOUT_ID_OFFSET, LAYOUT_ID_OFFSET + LAYOUT_ID_LENGTH)"));
        assert!(!types.contains("data.slice(2, 10)"));
    }

    #[test]
    fn ts_index_reexports_all() {
        let m = test_manifest();
        let output = TsIndex(&m).to_string();
        assert!(output.contains("export * from \"./types\";"));
        assert!(output.contains("export * from \"./accounts\";"));
        assert!(output.contains("export * from \"./instructions\";"));
        assert!(output.contains("export * from \"./events\";"));
        assert!(output.contains("export * as hopperIntents from \"./intents\";"));
    }

    #[test]
    fn ts_full_client_gen_has_all_sections() {
        let m = test_manifest();
        let output = TsClientGen(&m).to_string();
        assert!(output.contains("=== types.ts ==="));
        assert!(output.contains("=== accounts.ts ==="));
        assert!(output.contains("=== instructions.ts ==="));
        assert!(output.contains("=== events.ts ==="));
        assert!(output.contains("=== index.ts ==="));
        assert!(output.contains("=== intents.ts ==="));
        assert!(output.ends_with(ts_intents_module()));
    }

    #[test]
    fn ts_accounts_emits_layout_id_constants_and_assertion_helpers() {
        let m = test_manifest();
        let output = TsAccounts(&m).to_string();
        // Generic helper and offset constants are always present.
        assert!(output.contains("export const LAYOUT_ID_OFFSET = 4;"));
        assert!(output.contains("export const LAYOUT_ID_LENGTH = 8;"));
        assert!(output.contains(
            "export function assertLayoutId(data: Uint8Array, expectedHex: string): void"
        ));
        // Per-layout const + assertion with the real 16-hex-char id.
        assert!(output.contains("export const VAULT_LAYOUT_ID = \"aabbccdd11223344\";"));
        assert!(output.contains("export function assertVaultLayout(data: Uint8Array): void"));
        assert!(output.contains("assertLayoutId(data, VAULT_LAYOUT_ID);"));
    }

    #[test]
    fn ts_accounts_uses_manifest_fingerprint_for_compact_layouts() {
        let m = compact_manifest();
        let output = TsAccounts(&m).to_string();
        assert!(output.contains(
            "export const COMPACT_VAULT_ACCOUNT_ENCODING: AccountEncoding = \"compact\";"
        ));
        assert!(output.contains("export const COMPACT_VAULT_LAYOUT_ID = \"1020304050607080\";"));
        assert!(output.contains("export const COMPACT_VAULT_SIZE = 41;"));
        assert!(output.contains("export const COMPACT_VAULT_DISC = 7;"));
        assert!(output.contains("export const COMPACT_VAULT_LAYOUT: LayoutIdentity = {"));
        assert!(output.contains("hasDynamicTail: false,"));
        assert!(output.contains("if (data.length < layout.size)"));
        assert!(output.contains("if (!layout.hasDynamicTail && data.length !== layout.size)"));
        assert!(output.contains("assertCompactLayout(data, COMPACT_VAULT_LAYOUT);"));
        assert!(output.contains("layoutFingerprint(layout)"));
        assert!(output.contains("new PublicKey(data.slice(1, 33))"));
        assert!(output.contains("view.getBigUint64(33, true)"));
        assert!(!output.contains("assertLayoutId(data, COMPACT_VAULT_LAYOUT_ID);"));
    }

    #[test]
    fn ts_accounts_mark_dynamic_compact_size_as_minimum() {
        let output = TsAccounts(&dynamic_compact_manifest()).to_string();
        assert!(output.contains("hasDynamicTail: true,"));
        assert!(output.contains("if (data.length < layout.size)"));
        assert!(output.contains("if (!layout.hasDynamicTail && data.length !== layout.size)"));
        assert!(output.contains("if (data[0] !== layout.disc)"));
    }

    #[test]
    fn ts_assert_layout_id_handles_short_buffer_check() {
        let m = test_manifest();
        let output = TsAccounts(&m).to_string();
        // The guard explicitly rejects buffers shorter than the
        // header so callers cannot accidentally trust a truncated
        // slice.
        assert!(output.contains("if (data.length < HEADER_SIZE)"));
        assert!(output.contains("throw new Error"));
    }

    #[test]
    fn ts_data_size_calculation() {
        static ARGS: &[ArgDescriptor] = &[
            ArgDescriptor {
                name: "amount",
                canonical_type: "u64",
                size: 8,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "bump",
                canonical_type: "u8",
                size: 1,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        let ix = InstructionDescriptor {
            returns: None,
            name: "test",
            tag: 0,
            discriminator: &[0],
            args: ARGS,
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
        };
        // 1 (disc) + 8 (u64) + 1 (u8) = 10
        assert_eq!(instruction_data_size(&ix), 10);
    }

    const fn instruction_with(args: &'static [ArgDescriptor]) -> InstructionDescriptor {
        InstructionDescriptor {
            returns: None,
            name: "tune",
            tag: 4,
            discriminator: &[4],
            args,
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
        }
    }

    #[test]
    fn ts_optional_arguments_are_a_value_or_null_at_a_fixed_offset() {
        static ARGS: &[ArgDescriptor] = &[
            ArgDescriptor {
                name: "every",
                canonical_type: "Option<u64>",
                size: 9,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "is_lit",
                canonical_type: "Option<bool>",
                size: 2,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "next_keeper",
                canonical_type: "Option<Address>",
                size: 33,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "code",
                canonical_type: "Option<[u8;4]>",
                size: 5,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "total",
                canonical_type: "Option<WireU128>",
                size: 17,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "level",
                canonical_type: "u8",
                size: 1,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static IX: &[InstructionDescriptor] = &[instruction_with(ARGS)];
        let mut manifest = test_manifest();
        manifest.instructions = IX;

        let web3 = TsInstructions(&manifest).to_string();
        // The types: the value's own type, or null.
        assert!(web3.contains("every: bigint | null;"), "{web3}");
        assert!(web3.contains("isLit: boolean | null;"));
        assert!(web3.contains("nextKeeper: PublicKey | null;"));
        assert!(web3.contains("code: Uint8Array | null;"));
        assert!(web3.contains("total: bigint | null;"));
        // The checks apply to a value that is there.
        assert!(web3.contains(
            "  if (args.every !== null) {\n    if (typeof args.every !== 'bigint' || BigInt.asUintN(64, args.every) !== args.every)"
        ));
        assert!(web3.contains(
            "if (args.code !== null && args.code.length !== 4) throw new Error(\"code must encode exactly 4 bytes\");"
        ));
        assert!(!web3.contains("args.every.length"));
        // 1 + 9 + 2 + 33 + 5 + 17 + 1 bytes whatever is present.
        assert!(web3.contains("const data = new Uint8Array(68);"));
        // A tag and the value when present, and the zeros the buffer starts
        // with when absent. Every later argument keeps its offset.
        assert!(web3.contains(
            "  if (args.every !== null) {\n    data[1] = 1;\n    view.setBigUint64(2, args.every, true);\n  }\n"
        ));
        assert!(web3.contains(
            "  if (args.isLit !== null) {\n    data[10] = 1;\n    data[11] = args.isLit ? 1 : 0;\n  }\n"
        ));
        assert!(web3.contains(
            "  if (args.nextKeeper !== null) {\n    data[12] = 1;\n    data.set(args.nextKeeper.toBytes(), 13);\n  }\n"
        ));
        assert!(web3.contains(
            "  if (args.code !== null) {\n    data[45] = 1;\n    data.set(args.code, 46);\n  }\n"
        ));
        assert!(web3.contains(
            "    data[50] = 1;\n    view.setBigUint64(51, args.total & 0xFFFFFFFFFFFFFFFFn, true);\n    view.setBigUint64(59, args.total >> 64n, true);\n"
        ));
        assert!(web3.contains("  data[67] = args.level;"));

        let kit = TsKitClient(&manifest).to_string();
        assert!(kit.contains("nextKeeper: Address | null;"));
        assert!(kit.contains("    data.set(encodeKitAddress(args.nextKeeper), 13);"));
        assert!(kit.contains("every: bigint | null;"));
    }

    #[test]
    fn ts_optional_arguments_follow_a_string_by_the_running_offset() {
        static ARGS: &[ArgDescriptor] = &[
            ArgDescriptor {
                name: "label",
                canonical_type: "BoundedStr<'_,8>",
                size: 10,
                encoding: crate::ArgEncoding::BoundedString { max_len: 8 },
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "every",
                canonical_type: "Option<u128>",
                size: 17,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "text",
                canonical_type: "&str",
                size: 65_535,
                encoding: crate::ArgEncoding::BoundedString { max_len: 65_533 },
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static IX: &[InstructionDescriptor] = &[instruction_with(ARGS)];
        let mut manifest = test_manifest();
        manifest.instructions = IX;

        let output = TsInstructions(&manifest).to_string();
        assert!(output.contains("label: string;"));
        assert!(output.contains("every: bigint | null;"));
        assert!(output.contains("text: string;"));
        assert!(output.contains(
            "const data = new Uint8Array(1 + 2 + labelBytes.length + 17 + 2 + textBytes.length);"
        ));
        assert!(output.contains(
            "  if (args.every !== null) {\n    data[offset] = 1;\n    view.setBigUint64(offset + 1, args.every & 0xFFFFFFFFFFFFFFFFn, true);\n    view.setBigUint64(offset + 9, args.every >> 64n, true);\n  }\n  offset += 17;\n"
        ));
    }

    #[test]
    fn ts_bounded_vector_and_remaining_accounts_are_encoded_exactly() {
        static ARGS: &[ArgDescriptor] = &[
            ArgDescriptor {
                name: "route_data",
                canonical_type: "HopperVec<u8,MAX_ROUTE_DATA>",
                size: 514,
                encoding: crate::ArgEncoding::BoundedVec {
                    max_len: 512,
                    element_size: 1,
                },
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "route_meta_flags",
                canonical_type: "[u8;MAX_ROUTE_ACCOUNTS]",
                size: 32,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "execute_intent",
            tag: 6,
            discriminator: &[6],
            args: ARGS,
            accounts: &[],
            remaining_accounts: Some(crate::RemainingAccountsDescriptor {
                max: 32,
                groups: &[],
            }),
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
        let mut manifest = test_manifest();
        manifest.instructions = IX;
        let output = TsInstructions(&manifest).to_string();

        assert!(output.contains("remainingAccounts: readonly AccountMeta[] = []"));
        assert!(output.contains("remainingAccounts.length > 32"));
        assert!(output.contains("keys.push(...remainingAccounts)"));
        assert!(output.contains("args.routeData.length > 512"));
        assert!(output.contains("1 + 2 + args.routeData.length * 1 + 32"));
        assert!(output.contains("view.setUint16(offset, args.routeData.length, true)"));
        assert!(output.contains("data.set(args.routeMetaFlags, offset)"));
    }

    static TITLE: &[crate::GroupAccountDescriptor] = &[
        crate::GroupAccountDescriptor {
            name: "book",
            writable: true,
            signer: false,
            variants: &[],
            address: None,
        },
        crate::GroupAccountDescriptor {
            name: "author_wallet",
            writable: true,
            signer: false,
            variants: &[],
            address: None,
        },
    ];
    static WITNESS: &[crate::GroupAccountDescriptor] = &[crate::GroupAccountDescriptor {
        name: "witness",
        writable: false,
        signer: true,
        variants: &[],
        address: None,
    }];

    /// An instruction with one account of its own, `press`, and the
    /// remaining accounts it is given.
    fn grouped(
        name: &'static str,
        remaining: crate::RemainingAccountsDescriptor,
    ) -> InstructionDescriptor {
        static ACCOUNTS: &[crate::AccountEntry] = &[crate::AccountEntry {
            name: "press",
            writable: true,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        }];
        InstructionDescriptor {
            returns: None,
            name,
            tag: 9,
            discriminator: &[9],
            args: &[],
            accounts: ACCOUNTS,
            remaining_accounts: Some(remaining),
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

    fn manifest_of(instructions: alloc::vec::Vec<InstructionDescriptor>) -> ProgramManifest {
        let mut manifest = test_manifest();
        manifest.instructions = alloc::boxed::Box::leak(instructions.into_boxed_slice());
        manifest
    }

    /// The cider press with its recipes.
    fn press() -> ProgramManifest {
        let mut manifest = test_manifest();
        manifest.instructions = &PRESS_INSTRUCTIONS;
        manifest.contexts = &[];
        manifest.address_recipes = &PRESS_RECIPES;
        manifest
    }

    /// The press with `change` made to its recipes.
    fn press_with(
        change: impl FnOnce(&mut alloc::vec::Vec<AddressRecipe<'static>>),
    ) -> ProgramManifest {
        let mut recipes = PRESS_RECIPES.to_vec();
        change(&mut recipes);
        let mut manifest = press();
        manifest.address_recipes = alloc::boxed::Box::leak(recipes.into_boxed_slice());
        manifest
    }

    /// The press with a context that lets `absent` be left out.
    fn press_without(absent: &'static str) -> ProgramManifest {
        let rows: alloc::vec::Vec<crate::accounts::ContextAccountDescriptor> = PRESS_INSTRUCTIONS
            [0]
        .accounts
        .iter()
        .map(|account| crate::accounts::ContextAccountDescriptor {
            name: account.name,
            kind: "UncheckedAccount",
            writable: account.writable,
            signer: account.signer,
            layout_ref: "",
            policy_ref: "",
            seeds: account.seeds,
            optional: account.name == absent,
            lifecycle: crate::accounts::AccountLifecycle::Existing,
            payer: "",
            init_space: 0,
            has_one: &[],
            expected_address: "",
            expected_owner: "",
            variants: &[],
        })
        .collect();
        let context = crate::accounts::ContextDescriptor {
            name: "Press",
            instructions: &["press"],
            accounts: alloc::boxed::Box::leak(rows.into_boxed_slice()),
            policies: &[],
            receipts_expected: false,
            mutation_classes: &[],
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
        };
        let mut manifest = press();
        manifest.contexts = alloc::boxed::Box::leak(alloc::boxed::Box::new([context]));
        manifest
    }

    /// The accounts of the press a recipe finds.
    fn found_by_recipe(manifest: &ProgramManifest) -> alloc::vec::Vec<&'static str> {
        let ix = &manifest.instructions[0];
        ix.accounts
            .iter()
            .filter(|account| account_recipe(manifest, ix, account).is_some())
            .map(|account| account.name)
            .collect()
    }

    /// A recipe places the account its row leaves to the caller: a token
    /// account, an address under a program passed as an account, one
    /// with an address among its seeds. A builder writes each after the
    /// accounts it reads, a row's and a recipe's alike.
    #[test]
    fn a_recipe_finds_the_account_its_row_does_not_place() {
        let manifest = press();
        let ix = &manifest.instructions[0];
        assert_eq!(
            found_by_recipe(&manifest),
            ["basket", "cask", "vat", "ledger"]
        );
        let placed = |manifest: &ProgramManifest| -> alloc::vec::Vec<&'static str> {
            ix.accounts
                .iter()
                .filter(|account| account_is_placed(manifest, ix, account))
                .map(|account| account.name)
                .collect()
        };
        assert_eq!(
            placed(&manifest),
            ["tally", "basket", "cask", "vat", "press_house", "ledger"]
        );
        // The basket before the tally it seeds, the press house before
        // the vat it seeds, and the rest as the row has them.
        assert_eq!(find_order(&manifest, ix), [3, 2, 5, 7, 6, 8]);

        // With no recipe the rows are all there is, in the order they
        // always had.
        let mut bare = manifest;
        bare.address_recipes = &[];
        assert!(found_by_recipe(&bare).is_empty());
        assert_eq!(placed(&bare), ["tally", "press_house"]);
        assert_eq!(find_order(&bare, ix), derive_order(ix, account_is_derived));
        assert_eq!(find_order(&bare, ix), [2, 7]);
    }

    /// The Kotlin builder derives a recipe's address under the program
    /// the recipe names: a token account under the token account
    /// program, the cask under the cellar the caller passes.
    #[test]
    fn kt_derives_a_recipe_address_under_the_program_it_names() {
        let manifest = press();
        let out = KtClientGen(&manifest).to_string();
        let tokens = crate::Base58Address(PRESS_TOKENS);
        let token_accounts = crate::Base58Address(PRESS_TOKEN_ACCOUNTS);
        let guild = crate::Base58Address(PRESS_GUILD);
        assert!(
            out.contains(
                "data class PressAccounts(\n    val grower: PublicKey,\n    val fruit: PublicKey,\n    val cellar: PublicKey,\n)\n"
            ),
            "{out}"
        );
        let basket = alloc::format!(
            "    val basket = PublicKey.findProgramAddress(\n        listOf(\n            accounts.grower,\n            PublicKey(\"{tokens}\"),\n            accounts.fruit\n        ),\n        PublicKey(\"{token_accounts}\"),\n    ).publicKey\n"
        );
        let tally = "    val tally = PublicKey.findProgramAddress(\n        listOf(\n            PublicKey(\"tally\".toByteArray(Charsets.UTF_8)),\n            basket\n        ),\n        programId,\n    ).publicKey\n";
        let cask = "    val cask = PublicKey.findProgramAddress(\n        listOf(\n            PublicKey(\"cask\".toByteArray(Charsets.UTF_8)),\n            accounts.grower,\n            PublicKey(ByteBuffer.allocate(2).order(ByteOrder.BIG_ENDIAN).putShort(args.batch.toShort()).array())\n        ),\n        accounts.cellar,\n    ).publicKey\n";
        let house = "    val pressHouse = PublicKey.findProgramAddress(\n        listOf(\n            PublicKey(\"house\".toByteArray(Charsets.UTF_8))\n        ),\n        programId,\n    ).publicKey\n";
        let vat = alloc::format!(
            "    val vat = PublicKey.findProgramAddress(\n        listOf(\n            pressHouse,\n            PublicKey(\"{tokens}\"),\n            accounts.fruit\n        ),\n        PublicKey(\"{token_accounts}\"),\n    ).publicKey\n"
        );
        let ledger = alloc::format!(
            "    val ledger = PublicKey.findProgramAddress(\n        listOf(\n            PublicKey(\"ledger\".toByteArray(Charsets.UTF_8)),\n            PublicKey(\"{guild}\")\n        ),\n        programId,\n    ).publicKey\n"
        );
        let at = [&basket[..], tally, cask, house, &vat[..], &ledger[..]]
            .map(|text| out.find(text).unwrap_or_else(|| panic!("{text}\n{out}")));
        assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{at:?}\n{out}");
        assert!(
            out.contains(
                "        AccountMeta(tally, signer = false, writable = true),\n        AccountMeta(basket, signer = false, writable = true),\n        AccountMeta(accounts.cellar, signer = false, writable = false),\n        AccountMeta(cask, signer = false, writable = true),\n        AccountMeta(vat, signer = false, writable = true),\n        AccountMeta(pressHouse, signer = false, writable = false),\n        AccountMeta(ledger, signer = false, writable = true),\n"
            ),
            "{out}"
        );

        // Bytes that are not text are written byte by byte.
        static ODD: [RecipeSeed<'static>; 1] = [RecipeSeed::Bytes(&[0, 0xff, b'"'])];
        let odd = KtClientGen(&press_with(|recipes| recipes[3].seeds = &ODD)).to_string();
        assert!(
            odd.contains(
                "    val ledger = PublicKey.findProgramAddress(\n        listOf(\n            PublicKey(byteArrayOf(0x00.toByte(), 0xff.toByte(), 0x22.toByte()))\n        ),\n        programId,\n    ).publicKey\n"
            ),
            "{odd}"
        );

        // With no recipe the caller is asked for the four.
        let mut bare = manifest;
        bare.address_recipes = &[];
        let bare = KtClientGen(&bare).to_string();
        assert!(
            bare.contains(
                "data class PressAccounts(\n    val grower: PublicKey,\n    val fruit: PublicKey,\n    val basket: PublicKey,\n    val cellar: PublicKey,\n    val cask: PublicKey,\n    val vat: PublicKey,\n    val ledger: PublicKey\n)\n"
            ),
            "{bare}"
        );
        assert!(bare.contains(house), "{bare}");
    }

    /// A recipe a builder cannot read all of leaves its account with the
    /// caller, and so does one the manifest gives twice. The others are
    /// still read.
    #[test]
    fn a_recipe_that_does_not_hold_leaves_its_account_asked() {
        static SIXTEEN: [RecipeSeed<'static>; 16] = [RecipeSeed::Bytes(b"s"); 16];
        static LONG: [RecipeSeed<'static>; 1] = [RecipeSeed::Bytes(&[7; 33])];
        static STRANGER: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("orchard")];
        static WIDE: [RecipeSeed<'static>; 1] = [RecipeSeed::Integer {
            argument: 0,
            bits: 32,
            signed: false,
            big_endian: false,
        }];
        static SIGNED: [RecipeSeed<'static>; 1] = [RecipeSeed::Integer {
            argument: 0,
            bits: 16,
            signed: true,
            big_endian: false,
        }];
        static ABSENT: [RecipeSeed<'static>; 1] = [RecipeSeed::Integer {
            argument: 1,
            bits: 16,
            signed: false,
            big_endian: false,
        }];
        for seeds in [&SIXTEEN[..], &LONG, &STRANGER, &WIDE, &SIGNED, &ABSENT] {
            let manifest = press_with(|recipes| recipes[0].seeds = seeds);
            assert_eq!(
                found_by_recipe(&manifest),
                ["cask", "vat", "ledger"],
                "{seeds:?}"
            );
        }
        // Fifteen seeds of 32 bytes are an address.
        static FIFTEEN: [RecipeSeed<'static>; 15] = [RecipeSeed::Bytes(&[7; 32]); 15];
        let manifest = press_with(|recipes| recipes[0].seeds = &FIFTEEN);
        assert_eq!(
            found_by_recipe(&manifest),
            ["basket", "cask", "vat", "ledger"]
        );

        // A program that is no account of the instruction.
        let manifest = press_with(|recipes| recipes[1].program = RecipeProgram::Account("vault"));
        assert_eq!(found_by_recipe(&manifest), ["basket", "vat", "ledger"]);
        // Two recipes for one account say two things.
        let manifest = press_with(|recipes| recipes.push(recipes[1]));
        assert_eq!(found_by_recipe(&manifest), ["basket", "vat", "ledger"]);
        // A recipe for another instruction is not this one's.
        let manifest = press_with(|recipes| recipes[2].instruction = "rack");
        assert_eq!(found_by_recipe(&manifest), ["basket", "cask", "ledger"]);
        // The row comes first: one that derives its account keeps it.
        let manifest = press_with(|recipes| recipes[3].account = "tally");
        assert_eq!(found_by_recipe(&manifest), ["basket", "cask", "vat"]);
        let ix = &manifest.instructions[0];
        assert!(account_is_derived(ix, &ix.accounts[2]));
    }

    /// An account that may be left out is the program's own address when
    /// it is, and that is no seed of an address another program keeps.
    /// A recipe that reads such an account is not followed, and neither
    /// is a recipe for one.
    #[test]
    fn a_recipe_gives_way_to_an_account_that_may_be_left_out() {
        // The fruit seeds both token accounts.
        assert_eq!(found_by_recipe(&press_without("fruit")), ["cask", "ledger"]);
        // The cellar is the program the cask is derived under.
        assert_eq!(
            found_by_recipe(&press_without("cellar")),
            ["basket", "vat", "ledger"]
        );
        // The basket itself: leaving it out is the caller's to say.
        let manifest = press_without("basket");
        assert_eq!(found_by_recipe(&manifest), ["cask", "vat", "ledger"]);
        // The tally's row still derives from whatever the basket is.
        let ix = &manifest.instructions[0];
        assert!(account_is_derived(ix, &ix.accounts[2]));
        assert_eq!(find_order(&manifest, ix), [2, 5, 7, 6, 8]);
    }

    /// An address that is a seed of its own has no address to find. The
    /// rows are settled first, so the recipe gives way: its account is
    /// passed, and the row that names it derives from the key passed.
    #[test]
    fn a_recipe_that_leads_back_to_its_account_is_not_followed() {
        // The basket seeded by the tally, whose row is seeded by the
        // basket.
        static BY_TALLY: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("tally")];
        let manifest = press_with(|recipes| recipes[0].seeds = &BY_TALLY);
        assert_eq!(found_by_recipe(&manifest), ["cask", "vat", "ledger"]);
        let ix = &manifest.instructions[0];
        assert!(account_is_derived(ix, &ix.accounts[2]));
        assert_eq!(find_order(&manifest, ix), [2, 5, 7, 6, 8]);

        // The cask seeded by the vat and the vat by the cask.
        static BY_VAT: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("vat")];
        static BY_CASK: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("cask")];
        let manifest = press_with(|recipes| {
            recipes[1].seeds = &BY_VAT;
            recipes[2].seeds = &BY_CASK;
        });
        assert_eq!(found_by_recipe(&manifest), ["basket", "ledger"]);

        // A recipe that names its own account, as a seed or as the
        // program.
        let manifest = press_with(|recipes| recipes[1].seeds = &BY_CASK);
        assert_eq!(found_by_recipe(&manifest), ["basket", "vat", "ledger"]);
        let manifest = press_with(|recipes| recipes[1].program = RecipeProgram::Account("cask"));
        assert_eq!(found_by_recipe(&manifest), ["basket", "vat", "ledger"]);

        // One that only reads a found account is followed, after it.
        let manifest = press_with(|recipes| recipes[1].seeds = &BY_VAT);
        assert_eq!(
            found_by_recipe(&manifest),
            ["basket", "cask", "vat", "ledger"]
        );
        assert_eq!(
            find_order(&manifest, &manifest.instructions[0]),
            [3, 2, 7, 6, 5, 8]
        );
    }

    /// An account a call may leave out is nullable, or a flag when the
    /// builder finds its address. Left out, it is the program's address,
    /// which signs nothing and is not written.
    /// What a complete write set clears goes read-only in web3.js, Kit
    /// and Kotlin alike. What it writes or pays stays writable.
    #[test]
    fn a_cleared_account_goes_read_only() {
        let mut manifest = test_manifest();
        manifest.instructions = &CLEARED_INSTRUCTIONS;
        manifest.contexts = &[];
        let web3 = TsInstructions(&manifest).to_string();
        assert!(
            web3.contains(
                "    { pubkey: accounts.book, isSigner: false, isWritable: true },\n    { pubkey: accounts.till, isSigner: false, isWritable: true },\n    { pubkey: accounts.rules, isSigner: false, isWritable: false },\n"
            ),
            "{web3}"
        );
        let kit = TsKitClient(&manifest).to_string();
        assert!(
            kit.contains(
                "    kitAccountMeta(accounts.till, programId, false, true, false),\n    kitAccountMeta(accounts.rules, programId, false, false, false),\n"
            ),
            "{kit}"
        );
        let kotlin = KtInstructions(&manifest).to_string();
        assert!(
            kotlin.contains(
                "        AccountMeta(accounts.book, signer = false, writable = true),\n        AccountMeta(accounts.till, signer = false, writable = true),\n        AccountMeta(accounts.rules, signer = false, writable = false),\n"
            ),
            "{kotlin}"
        );

        // Without the lamport half the set is not complete, and nothing
        // is cleared.
        static PARTIAL: [InstructionDescriptor; 1] = [InstructionDescriptor {
            mutation_complete: false,
            lamport_accounts: &[],
            ..CLEARED_INSTRUCTIONS[0]
        }];
        manifest.instructions = &PARTIAL;
        let kotlin = KtInstructions(&manifest).to_string();
        assert!(
            kotlin.contains(
                "        AccountMeta(accounts.rules, signer = false, writable = true),\n"
            ),
            "{kotlin}"
        );
    }

    #[test]
    fn kt_an_account_may_be_left_out() {
        let mut manifest = test_manifest();
        manifest.instructions = &OPTIONAL_INSTRUCTIONS;
        manifest.contexts = &OPTIONAL_CONTEXTS;
        let out = KtInstructions(&manifest).to_string();
        assert!(
            out.contains(
                "data class MoorAccounts(\n    val master: PublicKey,\n    /** `null` leaves it out: the program's own address takes its place. */\n    val pilot: PublicKey? = null,\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("    val pilotAs: MoorPilotVariant,\n"),
            "{out}"
        );
        assert!(out.contains("    val almanac: Boolean = true,\n"), "{out}");
        // The berth is derived from the pilot, or from the program when
        // there is none.
        assert!(
            out.contains("            (accounts.pilot ?: programId)\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "        accounts.pilot?.let { AccountMeta(it, signer = accounts.pilotAs == MoorPilotVariant.Harbour, writable = false) } ?: AccountMeta(programId, signer = false, writable = false),\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "        if (accounts.almanac) AccountMeta(almanac, signer = false, writable = false) else AccountMeta(programId, signer = false, writable = false),\n"
            ),
            "{out}"
        );
        // The address is no longer what says an account was left out.
        assert!(!out.contains("!= programId"), "{out}");
    }

    /// A builder finds each derived account after the ones that seed it,
    /// though the row lists the baton before the leg and the leg before
    /// the team.
    #[test]
    fn derived_accounts_are_written_after_the_accounts_that_seed_them() {
        let ix = &RELAY_INSTRUCTIONS[0];
        // captain 0, baton 1, leg 2, team 3, mirror 4, glass 5, echo 6,
        // shade 7.
        assert_eq!(derive_order(ix, account_is_derived), [3, 2, 1, 7]);
        assert_eq!(derive_order(ix, account_is_auto_pda), [3, 2, 1, 7]);
        // A row that is already in order comes back as it stands.
        let sound = &SOUNDING_INSTRUCTIONS[0];
        assert_eq!(derive_order(sound, account_is_derived), [1, 2, 4]);

        let mut manifest = test_manifest();
        manifest.instructions = &RELAY_INSTRUCTIONS;
        let after = |out: &str, names: [&str; 3]| {
            let at = names.map(|text| out.find(text).unwrap_or_else(|| panic!("{text}\n{out}")));
            assert!(at[0] < at[1] && at[1] < at[2], "{at:?}\n{out}");
        };
        let kotlin = KtInstructions(&manifest).to_string();
        after(
            &kotlin,
            [
                "    val team = PublicKey.findProgramAddress(",
                "    val leg = PublicKey.findProgramAddress(",
                "    val baton = PublicKey.findProgramAddress(",
            ],
        );
        let web3 = TsInstructions(&manifest).to_string();
        after(
            &web3,
            [
                "  const [team] = PublicKey.findProgramAddressSync(",
                "  const [leg] = PublicKey.findProgramAddressSync(",
                "  const [baton] = PublicKey.findProgramAddressSync(",
            ],
        );
    }

    /// An account seeded by itself, or by one that it seeds, has no
    /// address a builder can find. The caller passes it, and an account
    /// it seeds is found from what the caller passed.
    #[test]
    fn an_account_whose_seeds_lead_back_to_it_is_asked_for() {
        let ix = &RELAY_INSTRUCTIONS[0];
        let derived: alloc::vec::Vec<(&str, bool, bool)> = ix
            .accounts
            .iter()
            .map(|acc| {
                (
                    acc.name,
                    account_is_derived(ix, acc),
                    account_is_auto_pda(ix, acc),
                )
            })
            .collect();
        assert_eq!(
            derived,
            [
                ("captain", false, false),
                ("baton", true, true),
                ("leg", true, true),
                ("team", true, true),
                ("mirror", false, false),
                ("glass", false, false),
                ("echo", false, false),
                ("shade", true, true),
            ]
        );

        let mut manifest = test_manifest();
        manifest.instructions = &RELAY_INSTRUCTIONS;
        let kotlin = KtInstructions(&manifest).to_string();
        for asked in [
            "    val mirror: PublicKey,\n",
            "    val glass: PublicKey,\n",
            "    val echo: PublicKey,\n",
            // The shade is found from the mirror the caller passed.
            "            PublicKey(\"shade\".toByteArray(Charsets.UTF_8)),\n            accounts.mirror\n",
        ] {
            assert!(kotlin.contains(asked), "{asked}\n{kotlin}");
        }
        for found in ["mirror", "glass", "echo"] {
            let line = alloc::format!("    val {found} = PublicKey.findProgramAddress(");
            assert!(!kotlin.contains(&line), "{line}\n{kotlin}");
        }
        let web3 = TsInstructions(&manifest).to_string();
        for asked in [
            "  mirror: PublicKey;\n",
            "  glass: PublicKey;\n",
            "  echo: PublicKey;\n",
        ] {
            assert!(web3.contains(asked), "{asked}\n{web3}");
        }
        assert!(
            web3.contains("[Buffer.from(\"shade\"), accounts.mirror.toBuffer()],"),
            "{web3}"
        );
        assert!(!web3.contains("const [mirror]"), "{web3}");
    }

    /// A seed that names an account the builder places, and that the
    /// caller's flag leaves out, is the program's address: that is what
    /// the program reads in the account's slot.
    #[test]
    fn kt_a_seed_names_a_placed_account_that_is_left_out() {
        let mut manifest = test_manifest();
        manifest.instructions = &SOUNDING_INSTRUCTIONS;
        manifest.contexts = &SOUNDING_CONTEXTS;
        let out = KtInstructions(&manifest).to_string();
        for seed in [
            "            PublicKey(\"log\".toByteArray(Charsets.UTF_8)),\n            if (accounts.lead) lead else programId\n",
            "            PublicKey(\"mark\".toByteArray(Charsets.UTF_8)),\n            if (accounts.chart) chart else programId\n",
            // The lead's own seed is an account the caller always passes.
            "            PublicKey(\"lead\".toByteArray(Charsets.UTF_8)),\n            accounts.mate\n",
        ] {
            assert!(out.contains(seed), "{seed}\n{out}");
        }
    }

    /// A builder asks which variant is passed only where that decides who
    /// signs, and never under a name the instruction already uses.
    #[test]
    fn a_variant_is_asked_for_only_where_it_decides_who_signs() {
        const fn variant(name: &'static str, signer: bool) -> crate::ChoiceVariant {
            crate::ChoiceVariant { name, signer }
        }
        const fn row(
            name: &'static str,
            signer: bool,
            variants: &'static [crate::ChoiceVariant],
        ) -> crate::AccountEntry {
            crate::AccountEntry {
                name,
                writable: false,
                signer,
                layout_ref: "",
                seeds: &[],
                address: None,
                variants,
            }
        }
        static MIXED: &[crate::ChoiceVariant] = &[
            variant("Captain", true),
            variant("Mate", true),
            variant("Log", false),
        ];
        static QUIET: &[crate::ChoiceVariant] = &[variant("Log", false), variant("Chart", false)];
        static ACCOUNTS: &[crate::AccountEntry] = &[
            // Two variants sign and one does not: asked.
            row("watch", false, MIXED),
            // No variant signs: the address says everything.
            row("chart", false, QUIET),
            // The field signs on its own, whichever variant is passed.
            row("helm", true, MIXED),
            // Derived: the caller does not pass it.
            crate::AccountEntry {
                seeds: &["b\"deck\""],
                ..row("deck", false, MIXED)
            },
            // `pilot_as` is an account of the instruction already.
            row("pilot", false, MIXED),
            row("pilot_as", false, &[]),
        ];
        let manifest = manifest_of(alloc::vec![InstructionDescriptor {
            accounts: ACCOUNTS,
            remaining_accounts: None,
            ..grouped(
                "stand_watch",
                crate::RemainingAccountsDescriptor {
                    max: 0,
                    groups: &[],
                },
            )
        }]);
        let ix = &manifest.instructions[0];
        let asked = |account: &crate::AccountEntry| account_asked_variants(&manifest, ix, account);
        assert_eq!(asked(&ix.accounts[0]), MIXED);
        for account in &ix.accounts[1..] {
            assert!(asked(account).is_empty(), "{}", account.name);
        }

        // Several variants that sign are one test.
        let web3 = TsInstructions(&manifest).to_string();
        assert!(
            web3.contains("  watchAs: \"Captain\" | \"Mate\" | \"Log\";\n"),
            "{web3}"
        );
        assert!(
            web3.contains(
                "{ pubkey: accounts.watch, isSigner: (accounts.watchAs === \"Captain\" || accounts.watchAs === \"Mate\"), isWritable: false },\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains("{ pubkey: accounts.helm, isSigner: true, isWritable: false },\n"),
            "{web3}"
        );
        for absent in ["chartAs", "helmAs", "deckAs"] {
            assert!(!web3.contains(absent), "{absent}\n{web3}");
        }
        // `pilotAs` is the account, a key, and `pilot` asks nothing.
        assert!(web3.contains("  pilotAs: PublicKey;\n"), "{web3}");
        assert_eq!(web3.matches("pilotAs:").count(), 1, "{web3}");

        let kotlin = KtInstructions(&manifest).to_string();
        assert!(
            kotlin.contains("enum class StandWatchWatchVariant { Captain, Mate, Log }\n"),
            "{kotlin}"
        );
        assert!(
            kotlin.contains(
                "signer = (accounts.watchAs == StandWatchWatchVariant.Captain || accounts.watchAs == StandWatchWatchVariant.Mate), writable = false),\n"
            ),
            "{kotlin}"
        );
        assert_eq!(
            kotlin.matches("enum class StandWatch").count(),
            1,
            "{kotlin}"
        );

        let rust = crate::rust_client::RsClientGen(&manifest).to_string();
        assert!(
            rust.contains(
                "matches!(accounts.watch_as, StandWatchWatchVariant::Captain | StandWatchWatchVariant::Mate)"
            ),
            "{rust}"
        );
        assert_eq!(rust.matches("pub enum StandWatch").count(), 1, "{rust}");

        let c = crate::c_client::CClientGen(&manifest).to_string();
        assert!(
            c.contains(
                "    out[0].is_signer = accounts->watch_as == HOPPER_STAND_WATCH_WATCH_CAPTAIN || accounts->watch_as == HOPPER_STAND_WATCH_WATCH_MATE;\n"
            ),
            "{c}"
        );
        assert!(c.contains("    out[2].is_signer = true;\n"), "{c}");

        let python = crate::python_client::PyInstructions(&manifest).to_string();
        assert!(
            python.contains("\"variants\": {\"Captain\": True, \"Mate\": True, \"Log\": False}"),
            "{python}"
        );
        assert_eq!(python.matches("\"variants\": {").count(), 1, "{python}");
    }

    #[test]
    fn ts_account_groups_are_asked_for_by_name() {
        static GROUPS: &[crate::AccountGroupDescriptor] = &[crate::AccountGroupDescriptor {
            name: "titles",
            group: "Title",
            accounts: TITLE,
            min: 0,
            max: 6,
        }];
        let manifest = manifest_of(alloc::vec![grouped(
            "pay_titles",
            crate::RemainingAccountsDescriptor {
                max: 12,
                groups: GROUPS,
            },
        )]);

        let web3 = TsInstructions(&manifest).to_string();
        assert!(
            web3.contains(
                "export interface TitleKeys {\n  book: PublicKey;\n  authorWallet: PublicKey;\n}\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains(
                "export interface PayTitlesAccounts {\n  press: PublicKey;\n  titles: readonly TitleKeys[];\n}\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains(
                "  if (accounts.titles.length > 6) throw new Error(\"pay_titles accepts at most 6 titles\");\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains(
                "  for (const group of accounts.titles) {\n    keys.push(\n      { pubkey: group.book, isSigner: false, isWritable: true },\n      { pubkey: group.authorWallet, isSigner: false, isWritable: true },\n    );\n  }\n"
            ),
            "{web3}"
        );
        // The groups take every remaining account, so none is left to pass
        // by hand.
        assert!(!web3.contains("remainingAccounts"), "{web3}");

        let kit = TsKitClient(&manifest).to_string();
        assert!(
            kit.contains(
                "export interface TitleKeys {\n  book: Address;\n  authorWallet: Address;\n}\n"
            ),
            "{kit}"
        );
        assert!(
            kit.contains("  press: Address;\n  titles: readonly TitleKeys[];\n}\n"),
            "{kit}"
        );
        assert!(
            kit.contains(
                "  if (accounts.titles.length > 6) throw new RangeError(\"pay_titles accepts at most 6 titles\");\n"
            ),
            "{kit}"
        );
        assert!(
            kit.contains(
                "  for (const group of accounts.titles) {\n    metas.push(\n      kitAccountMeta(group.book, programId, false, true, false),\n      kitAccountMeta(group.authorWallet, programId, false, true, false),\n    );\n  }\n"
            ),
            "{kit}"
        );
        assert!(!kit.contains("remainingAccounts"), "{kit}");
    }

    #[test]
    fn ts_group_array_takes_its_count_and_leaves_the_rest_to_the_caller() {
        static SIGN_OFF: &[crate::AccountGroupDescriptor] = &[
            crate::AccountGroupDescriptor {
                name: "titles",
                group: "Title",
                accounts: TITLE,
                min: 3,
                max: 3,
            },
            crate::AccountGroupDescriptor {
                name: "witnesses",
                group: "Witness",
                accounts: WITNESS,
                min: 1,
                max: 2,
            },
        ];
        static PAY: &[crate::AccountGroupDescriptor] = &[crate::AccountGroupDescriptor {
            name: "titles",
            group: "Title",
            accounts: TITLE,
            min: 0,
            max: 6,
        }];
        // Three titles of two accounts, two witnesses of one, and four
        // accounts after them.
        let manifest = manifest_of(alloc::vec![
            grouped(
                "sign_off",
                crate::RemainingAccountsDescriptor {
                    max: 12,
                    groups: SIGN_OFF,
                },
            ),
            grouped(
                "pay_titles",
                crate::RemainingAccountsDescriptor {
                    max: 12,
                    groups: PAY,
                },
            ),
        ]);

        let web3 = TsInstructions(&manifest).to_string();
        // One interface for a group two instructions take.
        assert_eq!(web3.matches("export interface TitleKeys {").count(), 1);
        assert!(
            web3.contains(
                "  press: PublicKey;\n  titles: readonly TitleKeys[];\n  witnesses: readonly WitnessKeys[];\n}\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains(
                "  if (accounts.titles.length !== 3) throw new Error(\"sign_off accepts exactly 3 titles\");\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains(
                "  if (accounts.witnesses.length < 1) throw new Error(\"sign_off accepts at least 1 witnesses\");\n  if (accounts.witnesses.length > 2) throw new Error(\"sign_off accepts at most 2 witnesses\");\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains(
                "  if (remainingAccounts.length > 4) throw new Error(\"sign_off accepts at most 4 remaining accounts\");\n"
            ),
            "{web3}"
        );
        // Titles, then witnesses, then what the caller passes by hand.
        let titles = web3.find("for (const group of accounts.titles)").unwrap();
        let witnesses = web3
            .find("for (const group of accounts.witnesses)")
            .unwrap();
        let rest = web3.find("keys.push(...remainingAccounts);").unwrap();
        assert!(titles < witnesses && witnesses < rest, "{web3}");
        assert!(
            web3.contains("      { pubkey: group.witness, isSigner: true, isWritable: false },\n"),
            "{web3}"
        );

        let kit = TsKitClient(&manifest).to_string();
        assert_eq!(kit.matches("export interface TitleKeys {").count(), 1);
        assert!(
            kit.contains(
                "export interface WitnessKeys {\n  witness: Address | TransactionSigner;\n}\n"
            ),
            "{kit}"
        );
        assert!(
            kit.contains("      kitAccountMeta(group.witness, programId, true, false, false),\n"),
            "{kit}"
        );
        assert!(
            kit.contains(
                "  if (accounts.titles.length !== 3) throw new RangeError(\"sign_off accepts exactly 3 titles\");\n"
            ),
            "{kit}"
        );
        assert!(kit.contains("  if (remainingAccounts.length > 4)"), "{kit}");
        let witnesses = kit.find("for (const group of accounts.witnesses)").unwrap();
        let rest = kit.find("metas.push(...remainingAccounts);").unwrap();
        assert!(witnesses < rest, "{kit}");
    }

    #[test]
    fn ts_groups_that_share_a_name_and_differ_are_named_where_they_sit() {
        static FIRST: &[crate::AccountGroupDescriptor] = &[crate::AccountGroupDescriptor {
            name: "titles",
            group: "Title",
            accounts: TITLE,
            min: 0,
            max: 2,
        }];
        // The same name on other accounts, and keys that do not say what
        // their group is called.
        static SECOND: &[crate::AccountGroupDescriptor] = &[
            crate::AccountGroupDescriptor {
                name: "titles",
                group: "Title",
                accounts: WITNESS,
                min: 0,
                max: 2,
            },
            crate::AccountGroupDescriptor {
                name: "proofs",
                group: "",
                accounts: TITLE,
                min: 1,
                max: 1,
            },
        ];
        let manifest = manifest_of(alloc::vec![
            grouped(
                "pay_titles",
                crate::RemainingAccountsDescriptor {
                    max: 4,
                    groups: FIRST,
                },
            ),
            grouped(
                "reprint",
                crate::RemainingAccountsDescriptor {
                    max: 4,
                    groups: SECOND,
                },
            ),
        ]);
        for output in [
            TsInstructions(&manifest).to_string(),
            TsKitClient(&manifest).to_string(),
        ] {
            assert_eq!(output.matches("export interface TitleKeys {").count(), 1);
            assert!(
                output.contains("export interface ReprintTitlesKeys {\n  witness: "),
                "{output}"
            );
            assert!(
                output.contains("export interface ReprintProofsKeys {\n  book: "),
                "{output}"
            );
            assert!(
                output.contains(
                    "  titles: readonly ReprintTitlesKeys[];\n  proofs: readonly ReprintProofsKeys[];\n"
                ),
                "{output}"
            );
        }
    }

    #[test]
    fn ts_groups_that_do_not_say_their_accounts_stay_remaining_accounts() {
        // Keys written by hand publish a count and nothing else, so there is
        // nothing to ask for by name.
        static GROUPS: &[crate::AccountGroupDescriptor] = &[crate::AccountGroupDescriptor {
            name: "titles",
            group: "",
            accounts: &[],
            min: 0,
            max: 6,
        }];
        let manifest = manifest_of(alloc::vec![grouped(
            "pay_titles",
            crate::RemainingAccountsDescriptor {
                max: 12,
                groups: GROUPS,
            },
        )]);
        let web3 = TsInstructions(&manifest).to_string();
        assert!(!web3.contains("Keys {"), "{web3}");
        assert!(web3.contains("remainingAccounts.length > 12"), "{web3}");
        assert!(web3.contains("keys.push(...remainingAccounts);"), "{web3}");
        let kit = TsKitClient(&manifest).to_string();
        assert!(!kit.contains("Keys {"), "{kit}");
        assert!(kit.contains("remainingAccounts.length > 12"), "{kit}");
    }

    #[test]
    fn ts_budgeted_builder_passes_remaining_accounts_on() {
        let mut ix = grouped(
            "route",
            crate::RemainingAccountsDescriptor {
                max: 8,
                groups: &[],
            },
        );
        ix.cu_estimate = 4_000;
        let web3 = TsInstructions(&manifest_of(alloc::vec![ix])).to_string();
        assert!(
            web3.contains(
                "export function createRouteInstructionWithBudget(\n  accounts: RouteAccounts,\n  programId: PublicKey,\n  remainingAccounts: readonly AccountMeta[] = [],\n): TransactionInstruction[] {\n"
            ),
            "{web3}"
        );
        assert!(
            web3.contains("createRouteInstruction(accounts, programId, remainingAccounts)];"),
            "{web3}"
        );
    }

    // Apply strict_writes account demotion in the TypeScript builder.

    // Three caller-provided (non-PDA) accounts so each appears verbatim in the
    // generated `keys` array: authority (read-only signer), vault (written),
    // config (Sealevel-writable but with no declared byte range).
    static WR_ACCTS: &[AccountEntry] = &[
        AccountEntry {
            name: "authority",
            writable: false,
            signer: true,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "config",
            writable: true,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
    ];
    static WR_RANGES: &[crate::WriteRange] = &[crate::WriteRange::new(1, 16, 8)];

    fn wr_manifest(strict: bool) -> ProgramManifest {
        static STRICT_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 0,
            discriminator: &[0],
            args: &[],
            accounts: WR_ACCTS,
            remaining_accounts: None,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: true,
            write_ranges: WR_RANGES,
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        static LOOSE_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 0,
            discriminator: &[0],
            args: &[],
            accounts: WR_ACCTS,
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
        ProgramManifest {
            errors: &[],
            name: "vault_prog",
            version: "1.0.0",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: if strict { STRICT_IX } else { LOOSE_IX },
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    #[test]
    fn ts_strict_writes_preserves_declared_writability() {
        // Demotion on data-range absence is unsound (lamport-writable
        // accounts carry no data range), so the client preserves the
        // declared flag: a Sealevel-writable account stays writable even
        // under a strict_writes instruction that declares no range for it.
        let out = TsInstructions(&wr_manifest(true)).to_string();
        assert!(out.contains("pubkey: accounts.vault, isSigner: false, isWritable: true"));
        assert!(out.contains("pubkey: accounts.config, isSigner: false, isWritable: true"));
    }

    #[test]
    fn ts_non_strict_instruction_keeps_declared_writable() {
        // Identical accounts, but a non-strict instruction: config keeps its
        // declared writable flag used by manifests without write-range metadata.
        let out = TsInstructions(&wr_manifest(false)).to_string();
        assert!(out.contains("pubkey: accounts.config, isSigner: false, isWritable: true"));
    }

    // Generate the compute-budget companion.

    fn cu_manifest(estimate: u32) -> ProgramManifest {
        static CU_IX_SET: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 0,
            discriminator: &[0],
            args: &[],
            accounts: WR_ACCTS,
            remaining_accounts: None,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 10_000,
        }];
        static CU_IX_UNSET: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 0,
            discriminator: &[0],
            args: &[],
            accounts: WR_ACCTS,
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
        ProgramManifest {
            errors: &[],
            name: "vault_prog",
            version: "1.0.0",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: if estimate > 0 { CU_IX_SET } else { CU_IX_UNSET },
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    #[test]
    fn ts_cu_estimate_generates_budget_companion() {
        let out = TsInstructions(&cu_manifest(10_000)).to_string();
        // The raw measured bound is exported verbatim...
        assert!(out.contains("export const DEPOSIT_CU_ESTIMATE = 10000;"));
        // ...and the companion prepends SetComputeUnitLimit(estimate + 10%).
        assert!(out.contains("export function createDepositInstructionWithBudget("));
        assert!(out.contains("budgetData[0] = 2; // SetComputeUnitLimit"));
        assert!(out.contains("data: Buffer.from(budgetData.buffer)"));
        // 10,000 measured, 1,000 margin, 150 for the budget instruction.
        assert!(out.contains("new DataView(budgetData.buffer).setUint32(1, 11150, true);"));
        assert!(out.contains("ComputeBudget111111111111111111111111111111"));
        assert!(out.contains("return [budgetIx, createDepositInstruction(accounts, programId)];"));
        // The plain builder is still generated unchanged.
        assert!(out.contains("export function createDepositInstruction("));
    }

    /// A version 1 transaction ignores ComputeBudget instructions, and a
    /// limit its header leaves out is zero. The client exports the padded
    /// limit as a number and a helper that produces both header limits.
    #[test]
    fn ts_cu_estimate_also_states_what_a_v1_header_needs() {
        let out = TsInstructions(&cu_manifest(10_000)).to_string();
        assert!(out.contains("export const DEPOSIT_CU_LIMIT = 11000;"));
        assert!(out.contains("ignores this instruction and runs with the limits in its header"));
        assert!(out.contains("export interface V1Limits {"));
        assert!(out.contains("export function v1Limits("));
        assert!(out.contains("computeUnitLimit: Math.min(units, 1400000),"));
        assert!(out.contains("(sum, length) => sum + length + 64, 0)"));
        assert!(out.contains("loadedAccountsDataSizeLimit: Math.min(loaded, 64 * 1024 * 1024),"));
        assert_eq!(out.matches("export function v1Limits(").count(), 1);

        let unmeasured = TsInstructions(&cu_manifest(0)).to_string();
        assert!(!unmeasured.contains("CU_LIMIT"));
        assert!(!unmeasured.contains("v1Limits"));
    }

    #[test]
    fn ts_unknown_cu_estimate_emits_no_budget_code() {
        // 0 = unmeasured: output must be byte-identical to output without compute-budget metadata
        // behavior: no constant, companion, or Compute Budget Program id.
        let out = TsInstructions(&cu_manifest(0)).to_string();
        assert!(!out.contains("CU_ESTIMATE"));
        assert!(!out.contains("WithBudget"));
        assert!(!out.contains("ComputeBudget111111111111111111111111111111"));
    }

    // -- Kotlin generator tests --

    #[test]
    fn kt_accounts_generates_data_class() {
        let m = test_manifest();
        let output = KtAccounts(&m).to_string();
        assert!(output.contains("data class Vault("));
        assert!(output.contains("val authority: PublicKey"));
        assert!(output.contains("val amount: ULong"));
        assert!(output.contains("val isActive: Boolean"));
    }

    #[test]
    fn kt_accounts_generates_decoder() {
        let m = test_manifest();
        let output = KtAccounts(&m).to_string();
        assert!(output.contains("fun decodeVault(data: ByteArray): Vault {"));
        assert!(output.contains("PublicKey(data.copyOfRange(16, 48))"));
        assert!(output.contains("ByteBuffer.wrap(data, 48, 8)"));
        assert!(output.contains("data[56] != 0.toByte()"));
    }

    #[test]
    fn kt_accounts_generates_discriminator() {
        let m = test_manifest();
        let output = KtAccounts(&m).to_string();
        assert!(output.contains("const val VAULT_DISC: Byte = 1"));
    }

    #[test]
    fn kt_accounts_emits_layout_id_constants_and_assertion_helpers() {
        let m = test_manifest();
        let output = KtAccounts(&m).to_string();
        // Generic helper and offset constants are always present.
        assert!(output.contains("const val HEADER_SIZE: Int = 16"));
        assert!(output.contains("const val LAYOUT_ID_OFFSET: Int = 4"));
        assert!(output.contains("const val LAYOUT_ID_LENGTH: Int = 8"));
        assert!(output.contains("fun assertLayoutId(data: ByteArray, expectedHex: String) {"));
        // Per-layout const + assertion with the real 16-hex-char id.
        assert!(output.contains("const val VAULT_LAYOUT_ID: String = \"aabbccdd11223344\""));
        assert!(output.contains("fun assertVaultLayout(data: ByteArray) {"));
        assert!(output.contains("assertLayoutId(data, VAULT_LAYOUT_ID)"));
        // Decoder calls the assertion first so a mismatched account
        // fails with LayoutMismatchException instead of decoding garbage.
        assert!(output
            .contains("fun decodeVault(data: ByteArray): Vault {\n    assertVaultLayout(data)"));
    }

    #[test]
    fn kt_accounts_uses_manifest_fingerprint_for_compact_layouts() {
        let m = compact_manifest();
        let output = KtAccounts(&m).to_string();
        assert!(output.contains(
            "val COMPACT_VAULT_ACCOUNT_ENCODING: AccountEncoding = AccountEncoding.Compact"
        ));
        assert!(output.contains("const val COMPACT_VAULT_LAYOUT_ID: String = \"1020304050607080\""));
        assert!(output.contains("const val COMPACT_VAULT_SIZE: Int = 41"));
        assert!(output.contains("const val COMPACT_VAULT_DISC: Byte = 7"));
        assert!(output.contains("val COMPACT_VAULT_LAYOUT: LayoutIdentity = LayoutIdentity("));
        assert!(output.contains("hasDynamicTail = false,"));
        assert!(output.contains("if (data.size < layout.size)"));
        assert!(output.contains("if (!layout.hasDynamicTail && data.size != layout.size)"));
        assert!(output.contains("assertCompactLayout(data, COMPACT_VAULT_LAYOUT)"));
        assert!(output
            .contains("fun layoutFingerprint(layout: LayoutIdentity): String = layout.layoutId"));
        assert!(output.contains("PublicKey(data.copyOfRange(1, 33))"));
        assert!(output.contains("ByteBuffer.wrap(data, 33, 8)"));
        assert!(!output.contains("assertLayoutId(data, COMPACT_VAULT_LAYOUT_ID)"));
    }

    #[test]
    fn kt_accounts_mark_dynamic_compact_size_as_minimum() {
        let output = KtAccounts(&dynamic_compact_manifest()).to_string();
        assert!(output.contains("hasDynamicTail = true,"));
        assert!(output.contains("if (data.size < layout.size)"));
        assert!(output.contains("if (!layout.hasDynamicTail && data.size != layout.size)"));
        assert!(output.contains("if (actualDisc != layout.disc)"));
    }

    /// An optional argument is nullable in Kotlin and takes the same bytes
    /// either way: the tag, then the value or zeros.
    #[test]
    fn kt_an_optional_argument_is_nullable() {
        static ARGS: [ArgDescriptor; 3] = [
            ArgDescriptor {
                name: "every",
                canonical_type: "Option<u64>",
                size: 9,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "delegate",
                canonical_type: "Option<Pubkey>",
                size: 33,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "slot",
                canonical_type: "u8",
                size: 1,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static IX: [crate::InstructionDescriptor; 1] = [crate::InstructionDescriptor {
            returns: None,
            name: "tune",
            tag: 4,
            discriminator: &[4],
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
        let mut m = test_manifest();
        m.instructions = &IX;
        let output = KtInstructions(&m).to_string();
        assert!(output.contains("    val every: ULong?,"), "{output}");
        assert!(output.contains("    val delegate: PublicKey?,"), "{output}");
        assert!(output.contains("    val slot: UByte"), "{output}");
        assert!(
            output.contains("    args.every?.let { present ->\n        data[1] = 1.toByte()\n"),
            "{output}"
        );
        assert!(output.contains("putLong(present.toLong())"), "{output}");
        assert!(
            output.contains("    args.delegate?.let { present ->\n        data[10] = 1.toByte()\n"),
            "{output}"
        );
        assert!(
            output.contains("    data[43] = args.slot.toByte()"),
            "{output}"
        );
        assert!(!output.contains("args.every."), "{output}");
    }

    /// A string and a vector make the data's length depend on the arguments:
    /// the bounds are checked, the array is sized from them and the arguments
    /// are written at a cursor. 48 is the discriminator, the nine bytes of
    /// the optional, three two-byte counts and the 32-byte address.
    #[test]
    fn kt_strings_and_vectors_are_encoded() {
        static ARGS: [ArgDescriptor; 5] = [
            ArgDescriptor {
                name: "every",
                canonical_type: "Option<u64>",
                size: 9,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "name",
                canonical_type: "BoundedStr<'_,30>",
                size: 32,
                encoding: crate::ArgEncoding::BoundedString { max_len: 30 },
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "marks",
                // An element of the program's own: its encoded bytes.
                canonical_type: "HopperVec<Mark,4>",
                size: 34,
                encoding: crate::ArgEncoding::BoundedVec {
                    max_len: 4,
                    element_size: 8,
                },
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "route",
                canonical_type: "HopperVec<u8,16>",
                size: 18,
                encoding: crate::ArgEncoding::BoundedVec {
                    max_len: 16,
                    element_size: 1,
                },
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "owner",
                canonical_type: "Address",
                size: 32,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static IX: [crate::InstructionDescriptor; 1] = [crate::InstructionDescriptor {
            returns: None,
            name: "tune",
            tag: 4,
            discriminator: &[4],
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
        let mut m = test_manifest();
        m.instructions = &IX;
        let output = KtInstructions(&m).to_string();
        assert!(output.contains("    val name: String,"), "{output}");
        assert!(
            output.contains("    val marks: List<ByteArray>,"),
            "{output}"
        );
        assert!(output.contains("    val route: ByteArray,"), "{output}");
        assert!(output.contains("    val owner: PublicKey\n"), "{output}");
        assert!(
            output.contains(
                "    val nameBytes = args.name.toByteArray(Charsets.UTF_8)\n    \
                 require(nameBytes.size <= 30) { \"name is longer than 30 bytes\" }\n"
            ),
            "{output}"
        );
        assert!(
            output.contains("    require(args.marks.all { it.size == 8 }) { \"every element of marks is 8 bytes\" }\n"),
            "{output}"
        );
        assert!(
            output.contains(
                "    val data = ByteArray(48 + nameBytes.size + args.marks.size * 8 + args.route.size)\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    var offset = 1\n    args.every?.let { present ->\n        data[offset] = 1.toByte()\n"
            ),
            "{output}"
        );
        assert!(
            output.contains("    offset += 2 + nameBytes.size\n"),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.route.copyInto(data, offset + 2)\n    offset += 2 + args.route.size\n"
            ),
            "{output}"
        );
        // sol4k spells a key's bytes `bytes()`. The last argument moves no cursor.
        assert!(
            output.contains("    args.owner.bytes().copyInto(data, offset)\n\n"),
            "{output}"
        );
        assert!(
            !output.contains("UnsupportedOperationException"),
            "{output}"
        );
    }

    /// A trailing `&[u8]` is the rest of the data: bytes of any length,
    /// appended with no count. Both TypeScript clients size the buffer from
    /// it and write it at the cursor.
    #[test]
    fn ts_the_rest_of_the_data_is_appended() {
        let mut m = test_manifest();
        m.instructions = &REST_INSTRUCTIONS;
        for output in [TsInstructions(&m).to_string(), TsKitClient(&m).to_string()] {
            assert!(output.contains("  rest: Uint8Array;"), "{output}");
            assert!(output.contains("  memo: Uint8Array;"), "{output}");
            assert!(
                output.contains("  const data = new Uint8Array(1 + args.rest.length);\n"),
                "{output}"
            );
            assert!(
                output.contains("  let offset = 1;\n  data.set(args.rest, offset);\n"),
                "{output}"
            );
            assert!(
                output.contains(
                    "  const data = new Uint8Array(1 + 8 + 2 + nameBytes.length + args.memo.length);\n"
                ),
                "{output}"
            );
            assert!(
                output.contains("  offset += nameBytes.length;\n  data.set(args.memo, offset);\n"),
                "{output}"
            );
            // The old output: a fixed argument of no bytes.
            assert!(!output.contains("must encode exactly 0 bytes"), "{output}");
        }
    }

    /// The same two instructions in Kotlin. One argument needs no moving
    /// cursor, and the bytes go in with no count before them.
    #[test]
    fn kt_the_rest_of_the_data_is_appended() {
        let mut m = test_manifest();
        m.instructions = &REST_INSTRUCTIONS;
        let output = KtInstructions(&m).to_string();
        assert!(output.contains("    val rest: ByteArray\n"), "{output}");
        assert!(output.contains("    val memo: ByteArray\n"), "{output}");
        assert!(
            output.contains(
                "    val data = ByteArray(1 + args.rest.size)\n    \
                 data[0] = 3.toByte() // instruction discriminator\n    \
                 val offset = 1\n    args.rest.copyInto(data, offset)\n\n"
            ),
            "{output}"
        );
        assert!(
            output.contains("    val data = ByteArray(11 + nameBytes.size + args.memo.size)\n"),
            "{output}"
        );
        assert!(
            output.contains(
                "    offset += 2 + nameBytes.size\n    args.memo.copyInto(data, offset)\n\n"
            ),
            "{output}"
        );
    }

    /// An address is derived when every seed is one a client can write: a
    /// text, bytes, an account of the instruction, or an integer argument
    /// the handler spells. Anything else leaves the account to the caller.
    #[test]
    fn an_address_seeded_by_an_integer_argument_is_derived() {
        let ix = &SEEDED_INSTRUCTIONS[0];
        let derived = |name: &str| {
            let account = ix.accounts.iter().find(|a| a.name == name).unwrap();
            account_is_derived(ix, account)
        };
        assert!(derived("leaf"));
        assert!(derived("tray"));
        assert!(derived("rack"));
        // `Nonce` is an alias, and this manifest has the name and nothing
        // about the integer behind it.
        assert!(!derived("chit"));
        // The same argument in a manifest that says what it resolves to.
        let nonce = ix.args.iter().find(|arg| arg.name == "nonce").unwrap();
        assert!(integer_seed(ix, "& nonce.to_le_bytes()").is_none());
        let declared: &'static [ArgDescriptor] = alloc::boxed::Box::leak(
            ix.args
                .iter()
                .map(|arg| ArgDescriptor {
                    kind: if arg.name == "nonce" {
                        crate::ArgKind::Scalar(crate::Scalar::U16)
                    } else {
                        arg.kind
                    },
                    ..*arg
                })
                .collect::<alloc::vec::Vec<_>>()
                .into_boxed_slice(),
        );
        let resolved = InstructionDescriptor {
            args: declared,
            ..*ix
        };
        let chit = ix.accounts.iter().find(|a| a.name == "chit").unwrap();
        assert!(account_is_derived(&resolved, chit));
        let seed = integer_seed(&resolved, "& nonce.to_le_bytes()").unwrap();
        assert_eq!(
            (
                seed.arg.canonical_type,
                seed.kind,
                seed.width,
                seed.big_endian
            ),
            (nonce.canonical_type, "u16", 2, false)
        );
        // An address or a boolean has no integer bytes to seed with.
        let keyed = InstructionDescriptor {
            args: alloc::boxed::Box::leak(alloc::boxed::Box::new([ArgDescriptor {
                name: "nonce",
                canonical_type: "Keeper",
                size: 32,
                encoding: ArgEncoding::Fixed,
                kind: crate::ArgKind::Scalar(crate::Scalar::Address),
            }])),
            ..*ix
        };
        assert!(integer_seed(&keyed, "& nonce.to_le_bytes()").is_none());
        // `owner` is no account of this instruction.
        assert!(!derived("stub"));
        // `clerk` is an account. Its bytes as an integer mean nothing here.
        assert!(!derived("slip"));
        // A signer with no seeds is passed, as ever.
        assert!(!derived("clerk"));

        // The rule the TypeScript builder keeps takes no argument seed.
        for name in ["leaf", "tray", "rack"] {
            let account = ix.accounts.iter().find(|a| a.name == name).unwrap();
            assert!(!account_is_auto_pda(ix, account), "{name}");
        }

        let seed = integer_seed(ix, "& serial.to_be_bytes()").unwrap();
        assert_eq!(
            (seed.arg.name, seed.kind, seed.width, seed.big_endian),
            ("serial", "u64", 8, true)
        );
        let seed = integer_seed(ix, "grade.to_le_bytes().as_ref()").unwrap();
        assert_eq!(
            (seed.arg.name, seed.kind, seed.width, seed.big_endian),
            ("grade", "u8", 1, false)
        );
        assert!(integer_seed(ix, "& nonce.to_le_bytes()").is_none());
        assert!(integer_seed(ix, "& absent.to_le_bytes()").is_none());
        assert!(integer_seed(ix, "& clerk.to_le_bytes()").is_none());
        assert!(integer_seed(ix, "clerk").is_none());

        // A spelling that disagrees with the argument's size is not trusted.
        static WIDE: [ArgDescriptor; 1] = [ArgDescriptor {
            name: "aisle",
            canonical_type: "u16",
            size: 4,
            encoding: ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }];
        let mut wide = SEEDED_INSTRUCTIONS[0];
        wide.args = &WIDE;
        assert!(integer_seed(&wide, "& aisle.to_le_bytes()").is_none());
    }

    /// Kotlin writes each integer seed in the byte order the program does.
    /// sol4k takes a seed as a `PublicKey` over its bytes.
    #[test]
    fn kt_derives_an_address_seeded_by_integer_arguments() {
        let mut m = test_manifest();
        m.instructions = &SEEDED_INSTRUCTIONS;
        let output = KtInstructions(&m).to_string();
        assert!(
            output.contains(
                "    val leaf = PublicKey.findProgramAddress(\n        \
                 listOf(\n            \
                 PublicKey(\"leaf\".toByteArray(Charsets.UTF_8)),\n            \
                 accounts.clerk,\n            \
                 PublicKey(ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(args.aisle.toShort()).array()),\n            \
                 PublicKey(ByteBuffer.allocate(8).order(ByteOrder.BIG_ENDIAN).putLong(args.serial.toLong()).array())\n        \
                 ),\n        \
                 programId,\n    \
                 ).publicKey\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    val tray = PublicKey.findProgramAddress(\n        \
                 listOf(\n            \
                 leaf,\n            \
                 PublicKey(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(args.tilt).array()),\n            \
                 PublicKey(args.mass.reversedArray()),\n            \
                 PublicKey(byteArrayOf(args.grade.toByte()))\n        \
                 ),\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    val rack = PublicKey.findProgramAddress(\n        \
                 listOf(\n            \
                 PublicKey(byteArrayOf(args.nudge)),\n            \
                 PublicKey(ByteBuffer.allocate(2).order(ByteOrder.BIG_ENDIAN).putShort(args.drift).array()),\n            \
                 PublicKey(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(args.count.toInt()).array()),\n            \
                 PublicKey(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(args.delta).array()),\n            \
                 PublicKey(args.debt)\n        \
                 ),\n"
            ),
            "{output}"
        );
        // The caller passes what is left, and nothing that is derived.
        assert!(
            output.contains(
                "data class ShelveAccounts(\n    \
                 val clerk: PublicKey,\n    \
                 val chit: PublicKey,\n    \
                 val stub: PublicKey,\n    \
                 val slip: PublicKey\n\
                 )\n"
            ),
            "{output}"
        );
        for line in [
            "        AccountMeta(leaf, signer = false, writable = true),\n",
            "        AccountMeta(tray, signer = false, writable = true),\n",
            "        AccountMeta(rack, signer = false, writable = true),\n",
            "        AccountMeta(accounts.chit, signer = false, writable = true),\n",
        ] {
            assert!(output.contains(line), "{line}\n{output}");
        }
        assert!(!output.contains("val chit = PublicKey.findProgramAddress("));
        assert!(!output.contains("val stub = PublicKey.findProgramAddress("));
        assert!(!output.contains("val slip = PublicKey.findProgramAddress("));
    }

    /// The TypeScript builder takes an address seeded by an argument from
    /// its caller. The SDK above it derives the address from the recipe.
    #[test]
    fn ts_builder_takes_an_argument_seeded_address() {
        let mut m = test_manifest();
        m.instructions = &SEEDED_INSTRUCTIONS;
        let output = TsInstructions(&m).to_string();
        for line in [
            "  leaf: PublicKey;",
            "  tray: PublicKey;",
            "  rack: PublicKey;",
            // A seed that names no account of the instruction.
            "  stub: PublicKey;",
        ] {
            assert!(output.contains(line), "{line}\n{output}");
        }
        assert!(!output.contains("findProgramAddressSync"), "{output}");
    }

    /// A vector's element is typed when the manifest spells a primitive or
    /// an address of the width the encoding declares, and only then.
    #[test]
    fn a_vector_element_is_typed_when_the_manifest_spells_it() {
        let element = |canonical_type: &'static str, element_size: u16| {
            vec_element_type(&ArgDescriptor {
                name: "values",
                canonical_type,
                size: 2 + 4 * element_size,
                encoding: ArgEncoding::BoundedVec {
                    max_len: 4,
                    element_size,
                },
                kind: crate::ArgKind::Undeclared,
            })
        };
        assert_eq!(element("HopperVec<u64,4>", 8), Some("u64"));
        assert_eq!(element("BoundedVec<i128, 4>", 16), Some("i128"));
        assert_eq!(element("HopperVec<Address,4>", 32), Some("Pubkey"));
        assert_eq!(element("HopperVec<bool,4>", 1), Some("bool"));
        assert_eq!(element("HopperVec<u8,4>", 1), Some("u8"));
        // A borrowed slice has a lifetime first. A wire integer is its
        // primitive.
        assert_eq!(element("BoundedSlice<'_,WireU16,4>", 2), Some("u16"));
        assert_eq!(element("BoundedSlice<'a, WireI64, 4>", 8), Some("i64"));
        assert_eq!(element("BoundedSlice<'_,i8,4>", 1), Some("i8"));
        // An alias hides the element from the spelling, and a program's
        // own type has none.
        assert_eq!(element("Quantities", 2), None);
        assert_eq!(element("Orders<'a>", 10), None);
        assert_eq!(element("HopperVec<Order,4>", 10), None);
        assert_eq!(element("HopperVec<[u8;8],4>", 8), None);
        // A spelling that disagrees with the declared width is not trusted.
        assert_eq!(element("HopperVec<u64,4>", 4), None);
        // What the element's type declares is read before the spelling,
        // so an alias hides nothing in a manifest that carries it.
        let declared = |canonical_type: &'static str, element_size: u16, scalar: crate::Scalar| {
            vec_element_type(&ArgDescriptor {
                name: "values",
                canonical_type,
                size: 2 + 4 * element_size,
                encoding: ArgEncoding::BoundedVec {
                    max_len: 4,
                    element_size,
                },
                kind: crate::ArgKind::Scalar(scalar),
            })
        };
        assert_eq!(declared("Quantities", 2, crate::Scalar::U16), Some("u16"));
        assert_eq!(
            declared("Members", 32, crate::Scalar::Address),
            Some("Pubkey")
        );
        assert_eq!(declared("Flags<'a>", 1, crate::Scalar::Bool), Some("bool"));
        assert_eq!(
            declared("HopperVec<Step,4>", 8, crate::Scalar::I64),
            Some("i64")
        );
        assert_eq!(declared("Quantities", 4, crate::Scalar::U16), None);
        // Only a vector has elements.
        assert_eq!(
            vec_element_type(&ArgDescriptor {
                name: "amount",
                canonical_type: "u64",
                size: 8,
                encoding: ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            }),
            None
        );
    }

    /// Kotlin takes a list of values for an element it has a type for, and
    /// writes each the way a fixed argument of the type is written. Bytes,
    /// signed or not, are a `ByteArray`. A 16-byte integer and the program's
    /// own element stay lists of bytes.
    #[test]
    fn kt_vector_elements_are_typed() {
        let mut m = test_manifest();
        m.instructions = &VECTOR_INSTRUCTIONS;
        let output = KtInstructions(&m).to_string();
        assert!(
            output.contains(
                "data class TallyArgs(\n    \
                 val weights: List<ULong>,\n    \
                 val deltas: List<Int>,\n    \
                 val flags: List<Boolean>,\n    \
                 val members: List<PublicKey>,\n    \
                 val totals: List<ByteArray>,\n    \
                 val steps: List<UShort>,\n    \
                 val nudges: ByteArray,\n    \
                 val route: ByteArray,\n    \
                 val orders: List<ByteArray>\n)"
            ),
            "{output}"
        );
        // A value has its type's width: only the bytes forms are measured.
        assert!(!output.contains("args.weights.all"), "{output}");
        assert!(!output.contains("args.flags.all"), "{output}");
        assert!(
            output.contains("    require(args.totals.all { it.size == 16 })"),
            "{output}"
        );
        assert!(
            output.contains("    require(args.orders.all { it.size == 10 })"),
            "{output}"
        );
        assert!(
            output.contains(
                "    val data = ByteArray(19 + args.weights.size * 8 + args.deltas.size * 4 + \
                 args.flags.size + args.members.size * 32 + args.totals.size * 16 + \
                 args.steps.size * 2 + args.nudges.size + args.route.size + args.orders.size * 10)\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.weights.forEachIndexed { index, element ->\n        \
                 ByteBuffer.wrap(data, offset + 2 + index * 8, 8).order(ByteOrder.LITTLE_ENDIAN).putLong(element.toLong())\n    \
                 }\n    offset += 2 + args.weights.size * 8\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.deltas.forEachIndexed { index, element ->\n        \
                 ByteBuffer.wrap(data, offset + 2 + index * 4, 4).order(ByteOrder.LITTLE_ENDIAN).putInt(element)\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.flags.forEachIndexed { index, element ->\n        \
                 data[offset + 2 + index] = if (element) 1.toByte() else 0.toByte()\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.members.forEachIndexed { index, element ->\n        \
                 element.bytes().copyInto(data, offset + 2 + index * 32)\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.steps.forEachIndexed { index, element ->\n        \
                 ByteBuffer.wrap(data, offset + 2 + index * 2, 2).order(ByteOrder.LITTLE_ENDIAN).putShort(element.toShort())\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    args.totals.forEachIndexed { index, element -> element.copyInto(data, offset + 2 + index * 16) }\n"
            ),
            "{output}"
        );
        assert!(
            output.contains("    args.route.copyInto(data, offset + 2)\n"),
            "{output}"
        );
        assert!(
            output.contains("    args.nudges.copyInto(data, offset + 2)\n"),
            "{output}"
        );
    }

    /// TypeScript typed a spelled element before the other clients did. The
    /// same instruction, so the six agree on what each vector takes.
    #[test]
    fn ts_vector_elements_are_typed() {
        let mut m = test_manifest();
        m.instructions = &VECTOR_INSTRUCTIONS;
        let output = TsInstructions(&m).to_string();
        for line in [
            "  weights: readonly bigint[];",
            "  deltas: readonly number[];",
            "  flags: readonly boolean[];",
            "  members: readonly PublicKey[];",
            "  totals: readonly bigint[];",
            "  steps: readonly number[];",
            "  nudges: readonly number[];",
            "  route: Uint8Array;",
            "  orders: readonly Uint8Array[];",
        ] {
            assert!(output.contains(line), "{line}\n{output}");
        }
    }

    /// Hopper's wire integers and addresses are typed, not raw bytes.
    #[test]
    fn kt_wire_types_are_typed() {
        assert_eq!(kt_type("WireU64"), "ULong");
        assert_eq!(kt_type("WireI32"), "Int");
        assert_eq!(kt_type("WireBool"), "Boolean");
        assert_eq!(kt_type("Address"), "PublicKey");
        assert_eq!(kt_type("[u8; 4]"), "ByteArray");
        let decode = alloc::format!(
            "{}",
            Rendered(|f: &mut fmt::Formatter<'_>| write_kt_decode_expr(f, "Address", 56, 88))
        );
        assert_eq!(decode, "PublicKey(data.copyOfRange(56, 88))");
        let decode = alloc::format!(
            "{}",
            Rendered(|f: &mut fmt::Formatter<'_>| write_kt_decode_expr(f, "WireU64", 16, 24))
        );
        assert!(decode.ends_with(".long.toULong()"), "{decode}");
    }

    #[test]
    fn kt_instructions_generates_builder() {
        let m = test_manifest();
        let output = KtInstructions(&m).to_string();
        assert!(output.contains("data class DepositArgs("));
        assert!(output.contains("data class DepositAccounts("));
        assert!(output.contains("fun createDepositInstruction("));
        assert!(output.contains("data[0] = 0.toByte() // instruction discriminator"));
    }

    #[test]
    fn kt_instructions_account_meta() {
        let m = test_manifest();
        let output = KtInstructions(&m).to_string();
        assert!(output.contains("signer = true, writable = false"));
        assert!(output.contains("signer = false, writable = true"));
    }

    #[test]
    fn kt_instructions_auto_derives_pda_accounts() {
        let m = test_manifest();
        let output = KtInstructions(&m).to_string();

        // The PDA account is dropped from the caller-facing data class...
        assert!(output.contains("data class DepositAccounts("));
        assert!(output.contains("val authority: PublicKey"));
        assert!(!output.contains("val vault: PublicKey"));

        // ...and derived in the builder from its on-chain seeds via sol4k.
        assert!(output.contains("val vault = PublicKey.findProgramAddress("));
        assert!(output.contains("PublicKey(\"vault\".toByteArray(Charsets.UTF_8))"));
        assert!(output.contains("accounts.authority"));
        assert!(output.contains(").publicKey"));

        // The PDA key uses the derived local, not accounts.vault.
        assert!(output.contains("AccountMeta(vault, signer = false, writable = true)"));
        assert!(!output.contains("accounts.vault"));
    }

    #[test]
    fn kt_account_groups_are_asked_for_by_name() {
        let mut manifest = test_manifest();
        manifest.instructions = &GROUP_INSTRUCTIONS;
        let output = KtInstructions(&manifest).to_string();

        // One class for a group two instructions take.
        assert_eq!(
            output.matches("data class TitleKeys(").count(),
            1,
            "{output}"
        );
        assert!(
            output.contains(
                "data class TitleKeys(\n    val book: PublicKey,\n    val authorWallet: PublicKey,\n)\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "data class PayTitlesAccounts(\n    val press: PublicKey,\n    val titles: List<TitleKeys>,\n)\n"
            ),
            "{output}"
        );
        // The groups take every remaining account, so none is left to pass
        // by hand.
        assert!(
            output.contains(
                "fun createPayTitlesInstruction(\n    accounts: PayTitlesAccounts,\n    programId: PublicKey,\n): Instruction {\n    require(accounts.titles.size <= 6) { \"pay_titles accepts at most 6 titles\" }\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "    val keys = mutableListOf<AccountMeta>(\n        AccountMeta(accounts.press, signer = false, writable = true),\n    )\n    for (group in accounts.titles) {\n        keys.add(AccountMeta(group.book, signer = false, writable = true))\n        keys.add(AccountMeta(group.authorWallet, signer = false, writable = true))\n    }\n"
            ),
            "{output}"
        );
        // An exact count, a range, and four accounts after both.
        assert!(
            output.contains(
                "    programId: PublicKey,\n    remainingAccounts: List<AccountMeta> = emptyList(),\n): Instruction {\n    require(accounts.titles.size == 3) { \"sign_off accepts exactly 3 titles\" }\n    require(accounts.witnesses.size >= 1) { \"sign_off accepts at least 1 witnesses\" }\n    require(accounts.witnesses.size <= 2) { \"sign_off accepts at most 2 witnesses\" }\n    require(remainingAccounts.size <= 4) { \"sign_off accepts at most 4 remaining accounts\" }\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "        keys.add(AccountMeta(group.witness, signer = true, writable = false))\n    }\n    keys.addAll(remainingAccounts)\n"
            ),
            "{output}"
        );
        // Remaining accounts with no groups in front of them.
        assert!(
            output.contains(
                "    require(remainingAccounts.size <= 8) { \"route accepts at most 8 remaining accounts\" }\n"
            ),
            "{output}"
        );
        // A name that cannot be the group's is where the group sits.
        assert!(
            output.contains("data class ReprintTitlesKeys(\n    val witness: PublicKey,\n)\n"),
            "{output}"
        );
        assert!(
            output.contains(
                "    val titles: List<ReprintTitlesKeys>,\n    val proofs: List<ReprintProofsKeys>,\n)\n"
            ),
            "{output}"
        );
    }

    #[test]
    fn kt_builder_with_no_remaining_accounts_is_what_it_was() {
        let output = KtInstructions(&test_manifest()).to_string();
        assert!(
            output.contains("    val keys = listOf<AccountMeta>(\n"),
            "{output}"
        );
        assert!(!output.contains("mutableListOf"), "{output}");
        assert!(!output.contains("remainingAccounts"), "{output}");
        assert!(!output.contains("require("), "{output}");
    }

    #[test]
    fn kt_events_generates_decoder() {
        let m = test_manifest();
        let output = KtEvents(&m).to_string();
        assert!(output.contains("data class DepositEventEvent("));
        assert!(output.contains("fun decodeDepositEventEvent(data: ByteArray)"));
        assert!(output.contains("DEPOSIT_EVENT_EVENT_DISC: Byte = 0"));
        assert!(output.contains("DEPOSIT_EVENT_EVENT_DATA_LEN: Int = 41"));
        assert!(output.contains("data[0] == DEPOSIT_EVENT_EVENT_DISC"));
        assert!(output.contains("PublicKey(data.copyOfRange(1, 33))"));
        assert!(output.contains("ByteBuffer.wrap(data, 33, 8)"));
    }

    #[test]
    fn kt_types_generates_header() {
        let m = test_manifest();
        let output = KtTypes(&m).to_string();
        assert!(output.contains("data class HopperHeader("));
        assert!(output.contains("fun decodeHeader(data: ByteArray): HopperHeader {"));
        assert!(output.contains(
            "flags = ByteBuffer.wrap(data, 2, 2).order(ByteOrder.LITTLE_ENDIAN).short.toUShort(),"
        ));
        assert!(output.contains("layoutId = data.copyOfRange(TYPES_LAYOUT_ID_OFFSET, TYPES_LAYOUT_ID_OFFSET + TYPES_LAYOUT_ID_LENGTH),"));
        assert!(output.contains("schemaEpoch = ByteBuffer.wrap(data, 12, 4).order(ByteOrder.LITTLE_ENDIAN).int.toUInt()"));
        assert!(!output.contains("data.copyOfRange(2, 10)"));
        assert!(output.contains("VAULT: Byte = 1"));
    }

    #[test]
    fn kt_full_client_gen_has_all_sections() {
        let m = test_manifest();
        let output = KtClientGen(&m).to_string();
        assert!(output.contains("=== Types.kt ==="));
        assert!(output.contains("=== Accounts.kt ==="));
        assert!(output.contains("=== Instructions.kt ==="));
        assert!(output.contains("=== Events.kt ==="));
    }

    const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
    const SYSTEM_PROGRAM: &str = "11111111111111111111111111111111";

    fn fixed_manifest() -> ProgramManifest {
        let mut manifest = test_manifest();
        manifest.instructions = &FIXED_INSTRUCTIONS;
        manifest
    }

    #[test]
    fn a_row_with_seeds_has_no_fixed_address() {
        let open = &FIXED_INSTRUCTIONS[0];
        let system = &open.accounts[3];
        assert_eq!(
            account_fixed_address(system).map(|address| address.to_string()),
            Some(SYSTEM_PROGRAM.to_string())
        );
        let manifest = fixed_manifest();
        assert!(account_is_placed(&manifest, open, system));
        assert!(!account_is_derived(open, system));
        // The payer is neither derived nor fixed.
        assert!(!account_is_placed(&manifest, open, &open.accounts[0]));
        // Seeds say where an account is, whatever else the row carries.
        let both = crate::AccountEntry {
            address: Some([0; 32]),
            ..open.accounts[1]
        };
        assert!(account_fixed_address(&both).is_none());
        assert!(account_is_derived(open, &both));
    }

    #[test]
    fn ts_writes_a_fixed_address_and_does_not_ask_for_it() {
        let out = TsInstructions(&fixed_manifest()).to_string();
        // The caller names the payer. The ledger is derived and the two
        // programs are where the manifest says.
        assert!(
            out.contains("export interface OpenAccounts {\n  payer: PublicKey;\n}\n"),
            "{out}"
        );
        assert!(
            out.contains(&alloc::format!(
                "  // Addresses the program fixes.\n  const tokenProgram = new PublicKey(\"{TOKEN_PROGRAM}\");\n  const systemProgram = new PublicKey(\"{SYSTEM_PROGRAM}\");\n\n"
            )),
            "{out}"
        );
        // A fixed address can seed a derived one, and is read from the
        // builder's own constant.
        assert!(out.contains("tokenProgram.toBuffer()],\n"), "{out}");
        assert!(
            out.contains("    { pubkey: tokenProgram, isSigner: false, isWritable: false },\n"),
            "{out}"
        );
        assert!(
            out.contains("    { pubkey: systemProgram, isSigner: false, isWritable: false },\n"),
            "{out}"
        );
        assert!(!out.contains("accounts.tokenProgram"), "{out}");
        assert!(!out.contains("accounts.systemProgram"), "{out}");
        // An instruction whose every account is fixed asks for none.
        assert!(
            out.contains("export interface SweepAccounts {\n}\n"),
            "{out}"
        );
    }

    #[test]
    fn ts_without_a_fixed_address_is_what_it_was() {
        let out = TsInstructions(&test_manifest()).to_string();
        assert!(!out.contains("Addresses the program fixes"), "{out}");
    }

    #[test]
    fn kit_writes_a_fixed_address_and_does_not_ask_for_it() {
        let out = TsKitClient(&fixed_manifest()).to_string();
        // The base builder asks for the ledger: the resolving wrapper
        // derives it.
        assert!(
            out.contains(
                "export interface OpenAccounts {\n  payer: Address | TransactionSigner;\n  ledger: Address;\n}\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(&alloc::format!(
                "    kitAccountMeta(address(\"{TOKEN_PROGRAM}\"), programId, false, false, false),\n    kitAccountMeta(address(\"{SYSTEM_PROGRAM}\"), programId, false, false, false),\n"
            )),
            "{out}"
        );
        assert!(!out.contains("accounts.systemProgram"), "{out}");
        // Nothing to read from the accounts of `sweep`.
        assert!(
            out.contains("export interface SweepAccounts {\n}\n"),
            "{out}"
        );
        assert!(out.contains("  _accounts: SweepAccounts,\n"), "{out}");
    }

    #[test]
    fn kt_writes_a_fixed_address_and_does_not_ask_for_it() {
        let out = KtInstructions(&fixed_manifest()).to_string();
        assert!(
            out.contains("data class OpenAccounts(\n    val payer: PublicKey,\n)\n"),
            "{out}"
        );
        assert!(
            out.contains(&alloc::format!(
                "    // Addresses the program fixes.\n    val tokenProgram = PublicKey(\"{TOKEN_PROGRAM}\")\n    val systemProgram = PublicKey(\"{SYSTEM_PROGRAM}\")\n\n"
            )),
            "{out}"
        );
        // The ledger's seed is the builder's own value.
        assert!(
            out.contains("            tokenProgram\n        ),\n"),
            "{out}"
        );
        assert!(
            out.contains("        AccountMeta(tokenProgram, signer = false, writable = false),\n"),
            "{out}"
        );
        assert!(
            out.contains("        AccountMeta(systemProgram, signer = false, writable = false),\n"),
            "{out}"
        );
        assert!(!out.contains("accounts.tokenProgram"), "{out}");
        assert!(!out.contains("accounts.systemProgram"), "{out}");
        // A class with no property cannot be a data class.
        assert!(out.contains("\nclass SweepAccounts(\n)\n"), "{out}");
    }

    /// A program whose layouts are named as types the Kotlin files
    /// import, write for themselves and take from Kotlin, as a function
    /// of theirs, and as the classes of an instruction and an event.
    fn kt_shadowing_manifest() -> ProgramManifest {
        const fn named(name: &'static str, disc: u8) -> LayoutManifest {
            LayoutManifest {
                name,
                disc,
                version: 1,
                layout_id: [disc, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44],
                total_size: 24,
                has_dynamic_tail: false,
                field_count: 1,
                fields: &ONE_FIELD,
            }
        }
        static ONE_FIELD: [FieldDescriptor; 1] = [FieldDescriptor {
            name: "label",
            canonical_type: "u64",
            size: 8,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        }];
        static LAYOUTS: [LayoutManifest; 8] = [
            named("HopperHeader", 1),
            named("LayoutIdentity", 2),
            named("Discriminators", 3),
            named("String", 4),
            named("Compact", 5),
            named("DepositAccounts", 6),
            named("DepositEventEvent", 7),
            named("vault", 8),
        ];
        let mut manifest = test_manifest();
        manifest.layouts = &LAYOUTS;
        manifest
    }

    /// What the Kotlin files import and what they declare at the top of
    /// the package, in the order they are written.
    fn kt_top_level_names(out: &str) -> alloc::vec::Vec<alloc::string::String> {
        let ident = |text: &str| -> alloc::string::String {
            text.chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect()
        };
        let mut names = alloc::vec::Vec::new();
        for line in out.lines() {
            let line = line.strip_prefix("private ").unwrap_or(line);
            if let Some(path) = line.strip_prefix("import ") {
                names.push(path.rsplit('.').next().unwrap().to_string());
            } else if let Some(rest) = [
                "const val ",
                "val ",
                "fun ",
                "data class ",
                "enum class ",
                "class ",
                "object ",
            ]
            .iter()
            .find_map(|word| line.strip_prefix(word))
            {
                names.push(ident(rest));
            }
        }
        names
    }

    /// The four files are one package, and a package declares a name
    /// once. A layout named as an instruction's arguments are, or as a
    /// type the files import, did not compile.
    #[test]
    fn kt_two_names_of_one_spelling_are_set_apart() {
        let out = KtClientGen(&crate::roll::crowded()).to_string();
        for line in [
            // A layout named as the instruction's arguments are. The
            // layout was first to ask.
            "data class StakeArgs(\n    val count: UInt\n)\n",
            "fun decodeStakeArgs(data: ByteArray): StakeArgs {\n",
            "data class StakeArgs_(\n    val amount: ULong\n)\n",
            "    args: StakeArgs_,\n",
            // Layouts named as types the files import.
            "data class Instruction_(\n",
            "fun decodeInstruction(data: ByteArray): Instruction_ {\n",
            "    return Instruction_(\n",
            "data class PublicKey_(\n",
            "data class AccountMeta_(\n",
            "    val owner: PublicKey,\n",
            // A layout whose size and decoder are named as the header's.
            "const val HEADER_SIZE: Int = 16\n",
            "const val HEADER_SIZE_: Int = 20\n",
            "    size = HEADER_SIZE_,\n",
            "fun decodeHeader(data: ByteArray): HopperHeader {\n",
            "fun decodeHeader_(data: ByteArray): Header {\n",
            // Nothing is in the way of these.
            "data class Stake(\n",
            "data class Header(\n",
            "const val STAKE_DISC: Byte = 7\n",
            "data class StakeAccounts(\n",
            "fun createStakeInstruction(\n",
            "data class StakeEvent(\n",
            "const val STAKE_EVENT_DISC: Byte = 5\n",
            "fun decodeStakeEvent(data: ByteArray): StakeEvent {\n",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
        // A file on its own has the names the whole client has.
        let accounts = KtAccounts(&crate::roll::crowded()).to_string();
        assert!(
            accounts.contains("data class Instruction_(\n"),
            "{accounts}"
        );
        let instructions = KtInstructions(&crate::roll::crowded()).to_string();
        assert!(
            instructions.contains("data class StakeArgs_(\n"),
            "{instructions}"
        );
        assert!(
            !instructions.contains("data class StakeArgs(\n"),
            "{instructions}"
        );
    }

    /// A class of the package comes before Kotlin's own of its name. A
    /// layout called `String` was the type of every `String` the files
    /// wrote, and one called `HopperHeader` was declared twice.
    #[test]
    fn kt_a_class_does_not_take_a_name_the_files_use() {
        let out = KtClientGen(&kt_shadowing_manifest()).to_string();
        for line in [
            "data class HopperHeader(\n    val disc: UByte,\n",
            "data class HopperHeader_(\n    val label: ULong\n)\n",
            "fun decodeHopperHeader(data: ByteArray): HopperHeader_ {\n",
            "data class LayoutIdentity_(\n",
            "val LAYOUTIDENTITY_LAYOUT: LayoutIdentity = LayoutIdentity(\n",
            "data class Discriminators_(\n",
            "object Discriminators {\n",
            "data class String_(\n",
            "const val STRING_LAYOUT_ID: String = \"04bbccdd11223344\"\n",
            // The assertion every compact layout calls keeps its name.
            "fun assertCompactLayout(data: ByteArray, layout: LayoutIdentity) {\n",
            "fun assertCompactLayout_(data: ByteArray) {\n",
            "    assertCompactLayout_(data)\n",
            // A layout named as the instruction's accounts are, and one
            // named as the event's class is.
            "data class DepositAccounts(\n    val label: ULong\n)\n",
            "data class DepositAccounts_(\n",
            "    accounts: DepositAccounts_,\n",
            "data class DepositEventEvent(\n    val label: ULong\n)\n",
            "data class DepositEventEvent_(\n",
            "fun decodeDepositEventEvent(data: ByteArray): DepositEventEvent {\n",
            "fun decodeDepositEventEvent_(data: ByteArray): DepositEventEvent_ {\n",
            // A constant is the name in capitals, and the two differ there.
            "const val DEPOSITEVENTEVENT_DISC: Byte = 7\n",
            "const val DEPOSIT_EVENT_EVENT_DISC: Byte = 0\n",
            "data class Vault(\n",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
    }

    /// Every name the files import or declare at the top is one they keep
    /// for themselves or one the roll gave, and none of the program's is
    /// declared twice.
    #[test]
    fn kt_every_top_level_name_is_kept_or_given_by_the_roll() {
        let kept = crate::reserved::KOTLIN_KEPT;
        let mut optional = test_manifest();
        optional.instructions = &OPTIONAL_INSTRUCTIONS;
        optional.contexts = &OPTIONAL_CONTEXTS;
        let mut groups = test_manifest();
        groups.instructions = &GROUP_INSTRUCTIONS;
        let manifests = [
            test_manifest(),
            compact_manifest(),
            dynamic_compact_manifest(),
            optional,
            groups,
            fixed_manifest(),
            kt_shadowing_manifest(),
            crate::roll::crowded(),
        ];
        for manifest in &manifests {
            let out = KtClientGen(manifest).to_string();
            let given = kt_names(manifest).unwrap().written();
            let declared = kt_top_level_names(&out);
            assert!(declared.len() > 30, "{out}");
            for (at, name) in declared.iter().enumerate() {
                let is_kept = kept.contains(&name.as_str());
                assert!(
                    is_kept || given.contains(name),
                    "`{name}` in {} is neither kept nor on the roll",
                    manifest.name
                );
                assert!(
                    is_kept || !declared[..at].contains(name),
                    "`{name}` is declared twice in {}\n{out}",
                    manifest.name
                );
            }
            for name in kept {
                assert!(
                    !given.iter().any(|given| given == name),
                    "`{name}` is kept and was given"
                );
            }
        }
    }

    /// What TypeScript binds at the top of a module, in the order it is
    /// written: what it imports, what it declares, and what it exports
    /// from another module by name.
    fn ts_top_level_names(out: &str) -> alloc::vec::Vec<alloc::string::String> {
        let ident = |text: &str| -> alloc::string::String {
            text.chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                .collect()
        };
        // `type Name`, `Name as Other` and `Name` inside braces.
        let listed = |names: &mut alloc::vec::Vec<alloc::string::String>, list: &str| {
            for part in list.split(',') {
                let part = part.trim();
                let part = part.strip_prefix("type ").unwrap_or(part);
                let bound = part.rsplit(" as ").next().unwrap().trim();
                if !bound.is_empty() {
                    names.push(ident(bound));
                }
            }
        };
        let mut names = alloc::vec::Vec::new();
        let mut open = false;
        for line in out.lines() {
            if open {
                match line.split_once('}') {
                    Some((list, _)) => {
                        listed(&mut names, list);
                        open = false;
                    }
                    None => listed(&mut names, line),
                }
                continue;
            }
            let from_other = line.starts_with("import ")
                || line.starts_with("export * as ")
                || line.starts_with("export {")
                || line.starts_with("export type {");
            if from_other {
                match line.split_once('{') {
                    Some((_, rest)) => match rest.split_once('}') {
                        Some((list, _)) => listed(&mut names, list),
                        None => {
                            listed(&mut names, rest);
                            open = true;
                        }
                    },
                    // `import * as name from ..`, and the same exported.
                    None => {
                        let bound = line.split(" from ").next().unwrap();
                        names.push(ident(bound.rsplit(' ').next().unwrap()));
                    }
                }
                continue;
            }
            let mut rest = line;
            for word in ["export ", "declare ", "abstract ", "async "] {
                rest = rest.strip_prefix(word).unwrap_or(rest);
            }
            if let Some(name) = [
                "const ",
                "let ",
                "function ",
                "class ",
                "interface ",
                "type ",
                "enum ",
            ]
            .iter()
            .find_map(|word| rest.strip_prefix(word))
            {
                names.push(ident(name));
            }
        }
        names
    }

    /// The names `index.ts` puts in one place, as one text: the four
    /// modules it exports whole, and of the index itself the lines that
    /// export. What it imports or declares for its own use is out of
    /// every other module's sight, and so is `transactions.ts` but for
    /// the names the index lists.
    fn ts_modules(manifest: &ProgramManifest) -> alloc::string::String {
        let out = TsClientGen(manifest).to_string();
        let index = out.find("=== index.ts ===").unwrap();
        let end = out.find("=== transactions.ts ===").unwrap();
        let mut modules = out[..index].to_string();
        for line in out[index..end].lines() {
            let whole = line.starts_with("export *") && !line.starts_with("export * as ");
            if line.starts_with("export ") && !whole {
                modules.push_str(line);
                modules.push('\n');
            }
        }
        modules
    }

    fn roll_fixtures() -> [ProgramManifest; 8] {
        let mut optional = test_manifest();
        optional.instructions = &OPTIONAL_INSTRUCTIONS;
        optional.contexts = &OPTIONAL_CONTEXTS;
        let mut groups = test_manifest();
        groups.instructions = &GROUP_INSTRUCTIONS;
        [
            test_manifest(),
            compact_manifest(),
            dynamic_compact_manifest(),
            optional,
            groups,
            fixed_manifest(),
            kt_shadowing_manifest(),
            crate::roll::crowded(),
        ]
    }

    /// Every name a client binds at the top is one it keeps for itself or
    /// one the roll gave, and none of the program's is bound twice.
    fn assert_names_are_kept_or_given(
        manifest: &ProgramManifest,
        out: &str,
        kept: &[&str],
        given: &[alloc::string::String],
    ) {
        let bound = ts_top_level_names(out);
        assert!(bound.len() > 30, "{out}");
        for (at, name) in bound.iter().enumerate() {
            let is_kept = kept.contains(&name.as_str());
            assert!(
                is_kept || given.contains(name),
                "`{name}` in {} is neither kept nor on the roll\n{out}",
                manifest.name
            );
            assert!(
                is_kept || !bound[..at].contains(name),
                "`{name}` is bound twice in {}\n{out}",
                manifest.name
            );
        }
        for name in kept {
            assert!(
                !given.iter().any(|given| given == name),
                "`{name}` is kept and was given"
            );
        }
    }

    #[test]
    fn ts_every_top_level_name_is_kept_or_given_by_the_roll() {
        for manifest in &roll_fixtures() {
            assert_names_are_kept_or_given(
                manifest,
                &ts_modules(manifest),
                crate::reserved::TYPESCRIPT_KEPT,
                &ts_names(manifest).unwrap().written(),
            );
        }
    }

    #[test]
    fn kit_every_top_level_name_is_kept_or_given_by_the_roll() {
        for manifest in &roll_fixtures() {
            assert_names_are_kept_or_given(
                manifest,
                &TsKitClient(manifest).to_string(),
                crate::reserved::KIT_KEPT,
                &kit_names(manifest).unwrap().written(),
            );
        }
    }

    /// `index.ts` exports every module's names from one place, and a
    /// name two modules export is an error there. A layout named as an
    /// instruction's arguments are, or as a type a module imports, did
    /// not compile.
    #[test]
    fn ts_two_names_of_one_spelling_are_set_apart() {
        let out = TsClientGen(&crate::roll::crowded()).to_string();
        for line in [
            // A layout named as the instruction's arguments are. The
            // layout was first to ask.
            "export interface StakeArgs {\n  count: number;\n}\n",
            "export interface StakeArgs_ {\n  amount: bigint;\n}\n",
            "  args: StakeArgs_,\n",
            // Layouts named as types a module imports.
            "export interface PublicKey_ {\n",
            "export interface AccountMeta_ {\n",
            "export interface Stake {\n  owner: PublicKey;\n",
            // A layout whose size and decoder are named as the header's.
            "export const HEADER_SIZE = 16;\n",
            "export const HEADER_SIZE_ = 20;\n",
            "export function decodeHeader(data: Uint8Array): HopperHeader {\n",
            "export function decodeHeader_(data: Uint8Array): \n  Header {\n",
            // Nothing is in the way of these. web3.js has no type called
            // `Instruction`.
            "export interface Instruction {\n",
            "export interface Header {\n",
            "export const STAKE_DISC = 7;\n",
            "export interface StakeAccounts {\n",
            "export function createStakeInstruction(\n",
            "export interface StakeEvent {\n",
            "export const STAKE_EVENT_DISC = 5;\n",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
        // A module on its own has the names it has beside the others.
        let instructions = TsInstructions(&crate::roll::crowded()).to_string();
        assert!(
            instructions.contains("export interface StakeArgs_ {\n"),
            "{instructions}"
        );
        assert!(
            !instructions.contains("export interface StakeArgs {\n"),
            "{instructions}"
        );
    }

    /// The Kit client is one file, and it imports `Instruction` and
    /// `AccountMeta`. It has no `PublicKey`, so a layout may be one.
    #[test]
    fn kit_two_names_of_one_spelling_are_set_apart() {
        let out = TsKitClient(&crate::roll::crowded()).to_string();
        for line in [
            "export interface StakeArgs {\n  count: number;\n}\n",
            "\nexport interface StakeArgs_ {\n  amount: bigint;\n}\n",
            "  args: StakeArgs_,\n",
            "export interface Instruction_ {\n",
            "export function decodeInstruction(data: Uint8Array): \n  Instruction_ {\n",
            "export interface AccountMeta_ {\n",
            "export const HEADER_SIZE = 16;\n",
            "export const HEADER_SIZE_ = 20;\n",
            "export interface PublicKey {\n",
            "export interface Stake {\n",
            "export function fetchStake(rpc: Rpc<GetAccountInfoApi>, account: Address, programId: Address, config?: FetchAccountConfig) {\n",
            "\nexport function createStakeInstruction(\n",
            "): Instruction {\n",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
        // The CLI writes three more names for an instruction after the
        // client, and asks for them here.
        let names = TsNames::kit(&crate::roll::crowded()).unwrap();
        let stake = &crate::roll::crowded().instructions[0];
        assert_eq!(names.args(stake), "StakeArgs_");
        assert_eq!(names.accounts(stake), "StakeAccounts");
        assert_eq!(names.builder(stake), "createStakeInstruction");
        assert_eq!(names.resolvable_accounts(stake), "StakeResolvableAccounts");
        assert_eq!(names.resolver(stake), "resolveStakeAccounts");
        assert_eq!(
            names.resolving_builder(stake),
            "createStakeInstructionResolved"
        );
    }
}
