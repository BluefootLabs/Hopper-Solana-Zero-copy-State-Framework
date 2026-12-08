//! Where an instruction's accounts are, as far as the manifest says.
//!
//! A caller passes most accounts. The manifest places the rest. An account
//! the program takes at one address has that address in its row, and an
//! account at a program-derived address has its seeds there. The generated
//! clients read those two facts when they are written. A builder that works
//! from the manifest at run time reads them here, so both ask a caller for
//! the same accounts.

use crate::{clientgen, InstructionDescriptor, ProgramManifest, SeedPart};

/// The most seeds an address is derived from, the bump not counted.
const MAX_SEEDS: usize = 15;

/// How a client comes by one account of an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountPlacement {
    /// The caller passes it.
    Asked,
    /// The program takes this address there and no other.
    Fixed([u8; 32]),
    /// The program takes its own address there: the program id the caller
    /// builds the instruction for. Only
    /// [`ProgramManifest::account_placement`] says so, because the fact is
    /// in the instruction's context and not in its row.
    Program,
    /// Its seeds say where it is, and a client can read each of them:
    /// bytes, another account of the instruction, or an integer argument.
    ///
    /// The seeds are the row's, derived under the program itself, or an
    /// address recipe's ([`AddressRecipe`]), which names the program they
    /// are derived under. Only [`ProgramManifest::account_placement`]
    /// reads a recipe, since the recipes are the manifest's and not the
    /// instruction's. [`ProgramManifest::derive_account`] finds either
    /// address, and [`InstructionDescriptor::derive_account`] the row's.
    Derived,
}

/// An address a client finds from more than the account's row holds.
///
/// A row holds seed text, and seed text is derived under the program
/// itself. A manifest document can say more beside its rows, in
/// `addressRecipes`: an address derived under another program, an
/// associated token account for one, or a seed that is an address. This is
/// one of those entries in the form a writer of this crate reads. The
/// command line reads the document and hands them over.
///
/// A manifest carries its recipes in
/// [`ProgramManifest::address_recipes`](crate::ProgramManifest::address_recipes).
///
/// A recipe is for an account whose row places nothing, one that
/// [`InstructionDescriptor::account_placement`] calls
/// [`AccountPlacement::Asked`]. Where the row does place the account, the
/// row is what a writer follows. A recipe is followed when a builder can
/// read all of it: at most fifteen seeds of at most 32 bytes, each account
/// it names an account of the instruction that is always passed, each
/// argument an integer of the width and sign the seed says. One that
/// leads back to its own account, through the accounts it names, has no
/// address to find. Any recipe that is not followed leaves the account
/// with the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressRecipe<'a> {
    /// The instruction, by the name the manifest gives it.
    pub instruction: &'a str,
    /// The account of that instruction the recipe finds.
    pub account: &'a str,
    /// The program the address is derived under.
    pub program: RecipeProgram<'a>,
    /// The seeds in order, the bump not among them.
    pub seeds: &'a [RecipeSeed<'a>],
}

/// The program an [`AddressRecipe`] derives under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipeProgram<'a> {
    /// The program the instruction is built for.
    Executing,
    /// The program at this address.
    Address([u8; 32]),
    /// The program passed as this account of the instruction.
    Account(&'a str),
}

/// One seed of an [`AddressRecipe`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipeSeed<'a> {
    /// These bytes.
    Bytes(&'a [u8]),
    /// The 32 bytes of this address.
    Address([u8; 32]),
    /// The address of this account of the instruction.
    Account(&'a str),
    /// The integer argument at this index of the instruction's arguments,
    /// `bits` wide, in the byte order the seed is written in.
    Integer {
        /// The argument's index.
        argument: usize,
        /// 8, 16, 32, 64 or 128.
        bits: u8,
        /// Whether the integer is signed.
        signed: bool,
        /// Whether the seed is the integer's big-endian bytes.
        big_endian: bool,
    },
}

/// Why [`InstructionDescriptor::derive_account`] has no address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeriveError {
    /// The account is not [`AccountPlacement::Derived`].
    NotDerived,
    /// A seed is the account at this index, and its address was not given.
    MissingAccount(usize),
    /// A seed is the argument at this index, and its bytes were not given
    /// or are not as wide as the integer.
    MissingArgument(usize),
    /// The seeds have no address: more than fifteen of them, one longer
    /// than 32 bytes, or no bump that lands off the curve.
    NoAddress,
}

impl ProgramManifest {
    /// How a client comes by the account at `index` of `ix`, an instruction
    /// of this manifest: what [`InstructionDescriptor::account_placement`]
    /// says, and two things the row alone does not. An account the
    /// instruction's context pins to the program itself is
    /// [`AccountPlacement::Program`], which is the `event_program` of an
    /// `event_cpi` context. An account the row leaves to the caller and an
    /// address recipe of this manifest finds is
    /// [`AccountPlacement::Derived`]: an associated token account, or an
    /// address under another program ([`AddressRecipe`] has the rule).
    pub fn account_placement(&self, ix: &InstructionDescriptor, index: usize) -> AccountPlacement {
        match ix.accounts.get(index) {
            Some(account) if clientgen::account_is_program(self, ix, account) => {
                AccountPlacement::Program
            }
            Some(account) if clientgen::account_recipe(self, ix, account).is_some() => {
                AccountPlacement::Derived
            }
            _ => ix.account_placement(index),
        }
    }

    /// The canonical address of the derived account at `index` of `ix`,
    /// an instruction of this manifest: the one its row's seeds give under
    /// `program_id` ([`InstructionDescriptor::derive_account`]), or the
    /// one an address recipe gives under the program the recipe names.
    ///
    /// `accounts` and `arguments` are as
    /// [`InstructionDescriptor::derive_account`] takes them. A recipe
    /// under a program that is an account of the instruction waits for
    /// that account's address like any seed:
    /// [`DeriveError::MissingAccount`] names it.
    pub fn derive_account(
        &self,
        ix: &InstructionDescriptor,
        index: usize,
        program_id: &[u8; 32],
        accounts: &[Option<[u8; 32]>],
        arguments: &[&[u8]],
    ) -> Result<[u8; 32], DeriveError> {
        let recipe = ix
            .accounts
            .get(index)
            .and_then(|account| clientgen::account_recipe(self, ix, account));
        let Some(recipe) = recipe else {
            return ix.derive_account(index, program_id, accounts, arguments);
        };
        let known = |name: &str| -> Result<[u8; 32], DeriveError> {
            let at = ix
                .accounts
                .iter()
                .position(|account| account.name == name)
                .ok_or(DeriveError::NotDerived)?;
            accounts
                .get(at)
                .copied()
                .flatten()
                .ok_or(DeriveError::MissingAccount(at))
        };
        let program = match recipe.program {
            RecipeProgram::Executing => *program_id,
            RecipeProgram::Address(address) => address,
            RecipeProgram::Account(name) => known(name)?,
        };

        let mut bytes = [[0u8; 32]; MAX_SEEDS];
        let mut lens = [0usize; MAX_SEEDS];
        for ((slot, len), seed) in bytes.iter_mut().zip(lens.iter_mut()).zip(recipe.seeds) {
            *len = match *seed {
                RecipeSeed::Bytes(given) => {
                    slot.get_mut(..given.len())
                        .ok_or(DeriveError::NoAddress)?
                        .copy_from_slice(given);
                    given.len()
                }
                RecipeSeed::Address(address) => {
                    *slot = address;
                    slot.len()
                }
                RecipeSeed::Account(name) => {
                    *slot = known(name)?;
                    slot.len()
                }
                RecipeSeed::Integer {
                    argument,
                    big_endian,
                    ..
                } => {
                    let integer =
                        clientgen::recipe_integer(ix, seed).ok_or(DeriveError::NotDerived)?;
                    let wire = arguments
                        .get(argument)
                        .filter(|wire| wire.len() == integer.width)
                        .ok_or(DeriveError::MissingArgument(argument))?;
                    let seed = slot
                        .get_mut(..integer.width)
                        .ok_or(DeriveError::NoAddress)?;
                    seed.copy_from_slice(wire);
                    if big_endian {
                        seed.reverse();
                    }
                    integer.width
                }
            };
        }
        found(&bytes, &lens, recipe.seeds.len(), &program)
    }

    /// This manifest with `program_id` written into the row of each
    /// account that is the program itself, as a fixed address. For a tool
    /// that knows which program it calls and reads rows only.
    #[doc(hidden)]
    pub fn with_program_accounts(self, program_id: [u8; 32]) -> Self {
        extern crate alloc;
        let mut fixed = alloc::vec::Vec::new();
        for ix in self.instructions {
            for account in ix.accounts {
                if clientgen::account_is_program(&self, ix, account) {
                    fixed.push((ix.name, account.name, program_id));
                }
            }
        }
        self.with_account_addresses(&fixed)
    }
}

impl InstructionDescriptor {
    /// How a client comes by the account at `index`. An index past the
    /// instruction's accounts is [`AccountPlacement::Asked`].
    ///
    /// A row with an address is fixed. A row with seeds is derived when
    /// every seed is a byte literal with no escape in it, bytes written in
    /// hexadecimal, another account of the instruction or an integer
    /// argument. A seed that is a constant by name, or any other
    /// expression, leaves the account to the caller: its value is not in
    /// the row. A program's `program_manifest()` writes the bytes of each
    /// constant into its rows, and there such an account is derived.
    ///
    /// A seed can name an account the row lists later:
    /// [`derive_account`](Self::derive_account) waits for that one. An
    /// account whose seeds lead back to it, through itself or through an
    /// account it seeds, has no address to find and is asked for.
    pub fn account_placement(&self, index: usize) -> AccountPlacement {
        let Some(account) = self.accounts.get(index) else {
            return AccountPlacement::Asked;
        };
        if let Some(address) = clientgen::account_fixed_address(account) {
            return AccountPlacement::Fixed(address.0);
        }
        if clientgen::account_is_derived(self, account) {
            AccountPlacement::Derived
        } else {
            AccountPlacement::Asked
        }
    }

    /// The canonical address of the derived account at `index` under
    /// `program_id`: the one the first bump from 255 down gives.
    ///
    /// `accounts` holds the address of each account of the instruction that
    /// is known so far, in the manifest's order. `arguments` holds each
    /// argument's wire bytes, in the manifest's order. A seed that is an
    /// integer argument is its little-endian wire bytes, turned round when
    /// the seed is spelled `to_be_bytes()`.
    pub fn derive_account(
        &self,
        index: usize,
        program_id: &[u8; 32],
        accounts: &[Option<[u8; 32]>],
        arguments: &[&[u8]],
    ) -> Result<[u8; 32], DeriveError> {
        if self.account_placement(index) != AccountPlacement::Derived {
            return Err(DeriveError::NotDerived);
        }
        let entry = self.accounts.get(index).ok_or(DeriveError::NotDerived)?;
        if entry.seeds.len() > MAX_SEEDS {
            return Err(DeriveError::NoAddress);
        }

        let mut bytes = [[0u8; 32]; MAX_SEEDS];
        let mut lens = [0usize; MAX_SEEDS];
        for ((slot, len), seed) in bytes.iter_mut().zip(lens.iter_mut()).zip(entry.seeds) {
            *len = match crate::classify_seed(seed) {
                SeedPart::Literal(text) => {
                    let text = text.as_bytes();
                    slot.get_mut(..text.len())
                        .ok_or(DeriveError::NoAddress)?
                        .copy_from_slice(text);
                    text.len()
                }
                SeedPart::Bytes(digits) => {
                    let mut count = 0;
                    for byte in crate::seed_hex_bytes(digits) {
                        *slot.get_mut(count).ok_or(DeriveError::NoAddress)? = byte;
                        count += 1;
                    }
                    count
                }
                SeedPart::Account(name) => {
                    let at = self
                        .accounts
                        .iter()
                        .position(|account| account.name == name)
                        .ok_or(DeriveError::NotDerived)?;
                    *slot = accounts
                        .get(at)
                        .copied()
                        .flatten()
                        .ok_or(DeriveError::MissingAccount(at))?;
                    slot.len()
                }
                SeedPart::Arg(_) => {
                    let integer =
                        clientgen::integer_seed(self, seed).ok_or(DeriveError::NotDerived)?;
                    let at = self
                        .args
                        .iter()
                        .position(|arg| arg.name == integer.arg.name)
                        .ok_or(DeriveError::NotDerived)?;
                    let wire = arguments
                        .get(at)
                        .filter(|wire| wire.len() == integer.width)
                        .ok_or(DeriveError::MissingArgument(at))?;
                    let seed = slot
                        .get_mut(..integer.width)
                        .ok_or(DeriveError::NoAddress)?;
                    seed.copy_from_slice(wire);
                    if integer.big_endian {
                        seed.reverse();
                    }
                    integer.width
                }
                SeedPart::Unknown(_) => return Err(DeriveError::NotDerived),
            };
        }

        found(&bytes, &lens, entry.seeds.len(), program_id)
    }
}

/// The canonical address `program` derives from the first `count` of
/// `bytes`, each cut to its length in `lens`.
fn found(
    bytes: &[[u8; 32]; MAX_SEEDS],
    lens: &[usize; MAX_SEEDS],
    count: usize,
    program: &[u8; 32],
) -> Result<[u8; 32], DeriveError> {
    let mut seeds: [&[u8]; MAX_SEEDS] = [&[]; MAX_SEEDS];
    for ((seed, slot), len) in seeds.iter_mut().zip(bytes.iter()).zip(lens) {
        *seed = slot.get(..*len).ok_or(DeriveError::NoAddress)?;
    }
    let seeds = seeds.get(..count).ok_or(DeriveError::NoAddress)?;
    let program = hopper_runtime::address::Address::new_from_array(*program);
    hopper_runtime::pda::try_find_program_address(seeds, &program)
        .map(|(address, _)| *address.as_array())
        .map_err(|_| DeriveError::NoAddress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AccountEntry, ArgDescriptor, ArgEncoding, ArgKind, Scalar};

    const fn account(name: &'static str, seeds: &'static [&'static str]) -> AccountEntry {
        AccountEntry {
            name,
            writable: false,
            signer: false,
            layout_ref: "",
            seeds,
            address: None,
            variants: &[],
        }
    }

    static ARGS: [ArgDescriptor; 2] = [
        ArgDescriptor {
            name: "round",
            canonical_type: "u32",
            size: 4,
            encoding: ArgEncoding::Fixed,
            kind: ArgKind::Scalar(Scalar::U32),
        },
        ArgDescriptor {
            name: "note",
            canonical_type: "[u8;3]",
            size: 3,
            encoding: ArgEncoding::Fixed,
            kind: ArgKind::Undeclared,
        },
    ];

    static ACCOUNTS: [AccountEntry; 7] = [
        account("keeper", &[]),
        AccountEntry {
            address: Some([7; 32]),
            ..account("registry", &[])
        },
        account("ledger", &["b\"ledger\"", "keeper", "registry.key()"]),
        account("page", &["0x70616765", "ledger", "round.to_be_bytes()"]),
        account("line", &["b\"line\"", "&round.to_le_bytes()"]),
        account("stamp", &["STAMP_SEED", "keeper"]),
        account("margin", &["b\"margin\"", "note.to_le_bytes()"]),
    ];

    fn instruction() -> InstructionDescriptor {
        InstructionDescriptor {
            returns: None,
            name: "file",
            tag: 0,
            discriminator: &[0],
            args: &ARGS,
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
        }
    }

    const PROGRAM: [u8; 32] = [9; 32];
    const KEEPER: [u8; 32] = [3; 32];

    fn find(seeds: &[&[u8]]) -> [u8; 32] {
        let program = hopper_runtime::address::Address::new_from_array(PROGRAM);
        let (address, _) = hopper_runtime::pda::find_program_address(seeds, &program);
        *address.as_array()
    }

    /// The manifest places what its recipes describe, each under the
    /// program the recipe names, and a builder that goes round finds all
    /// of them from the three accounts nothing places.
    #[test]
    fn the_manifest_finds_what_a_recipe_describes() {
        use crate::clientgen::{
            PRESS_GUILD, PRESS_INSTRUCTIONS, PRESS_RECIPES, PRESS_TOKENS, PRESS_TOKEN_ACCOUNTS,
        };
        use AccountPlacement::{Asked, Derived};

        let manifest = ProgramManifest {
            instructions: &PRESS_INSTRUCTIONS,
            address_recipes: &PRESS_RECIPES,
            ..ProgramManifest::empty()
        };
        let ix = &manifest.instructions[0];
        let under = |seeds: &[&[u8]], program: &[u8; 32]| -> [u8; 32] {
            let program = hopper_runtime::address::Address::new_from_array(*program);
            let (address, _) = hopper_runtime::pda::find_program_address(seeds, &program);
            *address.as_array()
        };
        let (grower, fruit, cellar) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        let basket = under(&[&grower, &PRESS_TOKENS, &fruit], &PRESS_TOKEN_ACCOUNTS);
        let tally = under(&[b"tally", &basket], &PROGRAM);
        let cask = under(&[b"cask", &grower, &[0x02, 0x07]], &cellar);
        let house = under(&[b"house"], &PROGRAM);
        let vat = under(&[&house, &PRESS_TOKENS, &fruit], &PRESS_TOKEN_ACCOUNTS);
        let ledger = under(&[b"ledger", &PRESS_GUILD], &PROGRAM);

        // The manifest reads its recipes. A row alone says less.
        let placed: [AccountPlacement; 9] =
            core::array::from_fn(|index| manifest.account_placement(ix, index));
        assert_eq!(
            placed,
            [Asked, Asked, Derived, Derived, Asked, Derived, Derived, Derived, Derived]
        );
        let by_row: [AccountPlacement; 9] =
            core::array::from_fn(|index| ix.account_placement(index));
        assert_eq!(
            by_row,
            [Asked, Asked, Derived, Asked, Asked, Asked, Asked, Derived, Asked]
        );

        let batch = 0x0207u16.to_le_bytes();
        let arguments: [&[u8]; 1] = [&batch];
        let mut known: [Option<[u8; 32]>; 9] = [None; 9];
        known[0] = Some(grower);
        known[1] = Some(fruit);
        known[4] = Some(cellar);
        // The tally waits for the basket and the vat for the press house.
        assert_eq!(
            manifest.derive_account(ix, 2, &PROGRAM, &known, &arguments),
            Err(DeriveError::MissingAccount(3))
        );
        assert_eq!(
            manifest.derive_account(ix, 6, &PROGRAM, &known, &arguments),
            Err(DeriveError::MissingAccount(7))
        );
        for _ in 0..2 {
            for index in 0..known.len() {
                if known[index].is_some() {
                    continue;
                }
                if let Ok(address) =
                    manifest.derive_account(ix, index, &PROGRAM, &known, &arguments)
                {
                    known[index] = Some(address);
                }
            }
        }
        assert_eq!(
            known,
            [grower, fruit, tally, basket, cellar, cask, vat, house, ledger].map(Some)
        );

        // The row alone has no address for an account a recipe places.
        assert_eq!(
            ix.derive_account(3, &PROGRAM, &known, &arguments),
            Err(DeriveError::NotDerived)
        );
        // The cask is under the cellar and seeded by the batch.
        let mut no_cellar = known;
        no_cellar[4] = None;
        assert_eq!(
            manifest.derive_account(ix, 5, &PROGRAM, &no_cellar, &arguments),
            Err(DeriveError::MissingAccount(4))
        );
        assert_eq!(
            manifest.derive_account(ix, 5, &PROGRAM, &known, &[]),
            Err(DeriveError::MissingArgument(0))
        );
        // A token account is where it is whatever program calls. The
        // ledger is the program's own and moves with it.
        let other = [12u8; 32];
        assert_eq!(
            manifest.derive_account(ix, 3, &other, &known, &arguments),
            Ok(basket)
        );
        assert_ne!(
            manifest.derive_account(ix, 8, &other, &known, &arguments),
            Ok(ledger)
        );
        // An account nothing places has no address to find.
        assert_eq!(
            manifest.derive_account(ix, 0, &PROGRAM, &known, &arguments),
            Err(DeriveError::NotDerived)
        );
    }

    #[test]
    fn a_row_is_asked_fixed_or_derived() {
        let ix = instruction();
        assert_eq!(ix.account_placement(0), AccountPlacement::Asked);
        assert_eq!(ix.account_placement(1), AccountPlacement::Fixed([7; 32]));
        assert_eq!(ix.account_placement(2), AccountPlacement::Derived);
        assert_eq!(ix.account_placement(3), AccountPlacement::Derived);
        assert_eq!(ix.account_placement(4), AccountPlacement::Derived);
        // A constant by name has no value in the row, and an argument that
        // is not an integer has no bytes a client can be sure of.
        assert_eq!(ix.account_placement(5), AccountPlacement::Asked);
        assert_eq!(ix.account_placement(6), AccountPlacement::Asked);
        assert_eq!(ix.account_placement(7), AccountPlacement::Asked);
    }

    #[test]
    fn a_derived_account_is_where_its_seeds_put_it() {
        let ix = instruction();
        let round = 0x0102_0304u32.to_le_bytes();
        let arguments: [&[u8]; 2] = [&round, &[1, 2, 3]];
        let mut known = [None; 7];
        known[0] = Some(KEEPER);
        known[1] = Some([7; 32]);

        let ledger = ix.derive_account(2, &PROGRAM, &known, &arguments).unwrap();
        assert_eq!(ledger, find(&[b"ledger", &KEEPER, &[7; 32]]));

        // The page is seeded by the ledger, so it waits for it.
        assert_eq!(
            ix.derive_account(3, &PROGRAM, &known, &arguments),
            Err(DeriveError::MissingAccount(2))
        );
        known[2] = Some(ledger);
        // Hexadecimal bytes, a derived account and the big end first.
        assert_eq!(
            ix.derive_account(3, &PROGRAM, &known, &arguments),
            Ok(find(&[b"page", &ledger, &[1, 2, 3, 4]]))
        );
        // The wire bytes as they are.
        assert_eq!(
            ix.derive_account(4, &PROGRAM, &known, &arguments),
            Ok(find(&[b"line", &[4, 3, 2, 1]]))
        );
    }

    /// A seed can name an account the row lists later, and the address is
    /// found once that one is known. An account whose seeds lead back to
    /// it has no address to find, and is asked for.
    #[test]
    fn a_seed_names_an_account_the_row_lists_later() {
        use AccountPlacement::{Asked, Derived};
        // captain, baton, leg, team, mirror, glass, echo, shade.
        let ix = &crate::clientgen::RELAY_INSTRUCTIONS[0];
        let want = [
            Asked, Derived, Derived, Derived, Asked, Asked, Asked, Derived,
        ];
        for (index, placement) in want.iter().enumerate() {
            assert_eq!(ix.account_placement(index), *placement, "{index}");
        }

        let mut known = [None; 8];
        known[0] = Some(KEEPER);
        // The baton waits for the leg, and the leg for the team.
        assert_eq!(
            ix.derive_account(1, &PROGRAM, &known, &[]),
            Err(DeriveError::MissingAccount(2))
        );
        assert_eq!(
            ix.derive_account(2, &PROGRAM, &known, &[]),
            Err(DeriveError::MissingAccount(3))
        );
        let team = ix.derive_account(3, &PROGRAM, &known, &[]).unwrap();
        assert_eq!(team, find(&[b"team", &KEEPER]));
        known[3] = Some(team);
        let leg = ix.derive_account(2, &PROGRAM, &known, &[]).unwrap();
        known[2] = Some(leg);
        assert_eq!(
            ix.derive_account(1, &PROGRAM, &known, &[]),
            Ok(find(&[b"baton", &leg]))
        );

        // The mirror and the glass seed each other, and the echo itself.
        for index in [4, 5, 6] {
            assert_eq!(
                ix.derive_account(index, &PROGRAM, &known, &[]),
                Err(DeriveError::NotDerived),
                "{index}"
            );
        }
        // The shade is found from the mirror the caller passed.
        known[4] = Some([8; 32]);
        assert_eq!(
            ix.derive_account(7, &PROGRAM, &known, &[]),
            Ok(find(&[b"shade", &[8; 32]]))
        );
    }

    #[test]
    fn an_account_that_cannot_be_derived_says_why() {
        let ix = instruction();
        let known = [Some(KEEPER); 7];
        let round = 5u32.to_le_bytes();
        for index in [0, 1, 5, 6, 7] {
            assert_eq!(
                ix.derive_account(index, &PROGRAM, &known, &[&round, &[0; 3]]),
                Err(DeriveError::NotDerived),
                "{index}"
            );
        }
        // No argument, and one of the wrong width.
        assert_eq!(
            ix.derive_account(4, &PROGRAM, &known, &[]),
            Err(DeriveError::MissingArgument(0))
        );
        assert_eq!(
            ix.derive_account(4, &PROGRAM, &known, &[&[5, 0], &[0; 3]]),
            Err(DeriveError::MissingArgument(0))
        );
        // A literal too long to be a seed.
        static LONG: [AccountEntry; 1] = [account(
            "long",
            &["b\"a seed of more than thirty-two bytes\""],
        )];
        let mut long = instruction();
        long.accounts = &LONG;
        assert_eq!(long.account_placement(0), AccountPlacement::Derived);
        assert_eq!(
            long.derive_account(0, &PROGRAM, &[None], &[]),
            Err(DeriveError::NoAddress)
        );
    }

    #[test]
    fn the_event_authority_seed_and_the_program_itself_are_read_from_their_spelling() {
        use crate::{classify_seed, is_executing_program};
        // As a context row prints the path, and as source spells it.
        for seed in [
            ":: hopper :: __runtime :: cpi_event :: EVENT_AUTHORITY_SEED",
            "::hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED",
        ] {
            assert_eq!(
                classify_seed(seed),
                SeedPart::Literal("__hopper_event_authority"),
                "{seed}"
            );
        }
        assert_eq!(
            "__hopper_event_authority".as_bytes(),
            hopper_runtime::cpi_event::EVENT_AUTHORITY_SEED
        );
        // Any other constant has no value in the row.
        assert_eq!(
            classify_seed("my_crate::EVENT_AUTHORITY_SEED"),
            SeedPart::Unknown("my_crate::EVENT_AUTHORITY_SEED")
        );

        assert!(is_executing_program("* ctx.program_id()"));
        assert!(is_executing_program("*ctx.program_id()"));
        assert!(is_executing_program("ctx . program_id ()"));
        for other in [
            "",
            "pilot",
            "crate::ID",
            "*ctx.accounts.program_id()",
            "program_id",
        ] {
            assert!(!is_executing_program(other), "{other}");
        }
    }
}
