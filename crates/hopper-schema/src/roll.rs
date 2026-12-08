//! The names a client writes at the top of its module.
//!
//! A generated client is one flat list of names: a constant for each
//! layout's size, a struct for each instruction's arguments, a function
//! that decodes each event. Every one is spelled from a name the program
//! chose, and two can come out the same. A layout `Stake` and an
//! instruction `stake` both want `STAKE_DISC`. A field `total` wants
//! `VAULT_TOTAL_SIZE`, which is the size of the vault. A layout called
//! `Instruction` wants the name the client imports from its SDK.
//!
//! A writer asks the [`Roll`] for each of those names and says whose it
//! is. It writes the client twice. The first time the roll only listens,
//! and the text goes nowhere. Then the roll is settled:
//!
//! - a name one owner asks for, and the client does not keep for itself,
//!   is written as asked, so a program with nothing in the way gets the
//!   client it always got;
//! - of several owners asking for one name, the first to ask has it, and
//!   each later one takes underscores until its name is nobody's;
//! - a name the client keeps for itself is never given: the owner takes
//!   the underscores.
//!
//! The second time the writer is given the settled names, at the
//! definition and at every use.

extern crate alloc;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::{self, Write as _};

/// Whose name it is. Two owners asking for one spelling have to be told
/// apart. One owner asking twice is a definition and a use of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    kind: Kind,
    name: &'static str,
    part: &'static str,
    more: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Layout,
    Field,
    Instruction,
    Account,
    Group,
    Choice,
    Event,
    Program,
}

impl Owner {
    /// What a layout writes for itself: its struct, its decoder, its size.
    pub(crate) fn layout(name: &'static str) -> Self {
        Self {
            kind: Kind::Layout,
            name,
            part: "",
            more: "",
        }
    }

    /// What a layout writes for one of its fields.
    pub(crate) fn field_of(layout: &'static str, field: &'static str) -> Self {
        Self {
            kind: Kind::Field,
            name: layout,
            part: field,
            more: "",
        }
    }

    /// What an instruction writes for itself: its builder, its arguments,
    /// its accounts.
    pub(crate) fn instruction(name: &'static str) -> Self {
        Self {
            kind: Kind::Instruction,
            name,
            part: "",
            more: "",
        }
    }

    /// What is written for one account group. `scope` is the instruction
    /// when the group's name is spelled from it, and empty when one name
    /// serves every instruction that takes the group.
    pub(crate) fn group(scope: &'static str, group: &'static str) -> Self {
        Self {
            kind: Kind::Group,
            name: scope,
            part: group,
            more: "",
        }
    }

    /// What is written for the choice an account is one of: the three
    /// names its type is spelled from.
    pub(crate) fn choice(parts: [&'static str; 3]) -> Self {
        Self {
            kind: Kind::Choice,
            name: parts[0],
            part: parts[1],
            more: parts[2],
        }
    }

    /// What an instruction writes for one of its accounts.
    pub(crate) fn account(instruction: &'static str, account: &'static str) -> Self {
        Self {
            kind: Kind::Account,
            name: instruction,
            part: account,
            more: "",
        }
    }

    /// What is written once for the whole program.
    pub(crate) fn program() -> Self {
        Self {
            kind: Kind::Program,
            name: "",
            part: "",
            more: "",
        }
    }

    /// What an event writes for itself.
    pub(crate) fn event(name: &'static str) -> Self {
        Self {
            kind: Kind::Event,
            name,
            part: "",
            more: "",
        }
    }
}

struct Asked {
    owner: Owner,
    wanted: String,
    written: String,
}

/// Every top-level name one client writes for the program.
pub(crate) struct Roll {
    /// What the client names whatever the program is: its imports, its
    /// own helpers, and the names of the language its text uses bare.
    kept: &'static [&'static str],
    asked: RefCell<Vec<Asked>>,
    /// Where each spelling was asked for, by place in `asked`.
    places: RefCell<BTreeMap<String, Vec<usize>>>,
}

impl Roll {
    pub(crate) fn new(kept: &'static [&'static str]) -> Self {
        Self {
            kept,
            asked: RefCell::new(Vec::new()),
            places: RefCell::new(BTreeMap::new()),
        }
    }

    /// The name `owner` writes where it wants `wanted`. Before the roll is
    /// settled that is `wanted` itself.
    pub(crate) fn name(&self, owner: Owner, wanted: impl fmt::Display) -> String {
        let wanted = wanted.to_string();
        let mut asked = self.asked.borrow_mut();
        let mut places = self.places.borrow_mut();
        let at = places.entry(wanted.clone()).or_default();
        if let Some(&place) = at.iter().find(|&&place| asked[place].owner == owner) {
            return asked[place].written.clone();
        }
        at.push(asked.len());
        asked.push(Asked {
            owner,
            written: wanted.clone(),
            wanted: wanted.clone(),
        });
        wanted
    }

    /// Gives every owner its name. See the module's rules.
    pub(crate) fn settle(&self) {
        let mut asked = self.asked.borrow_mut();
        let places = self.places.borrow();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut open = Vec::new();
        for (place, name) in asked.iter().enumerate() {
            let alone = places.get(&name.wanted).is_some_and(|at| at.len() == 1);
            if alone && !self.keeps(&name.wanted) {
                taken.insert(name.wanted.clone());
            } else {
                open.push(place);
            }
        }
        for place in open {
            let mut written = asked[place].wanted.clone();
            while self.keeps(&written) || taken.contains(&written) {
                written.push('_');
            }
            taken.insert(written.clone());
            asked[place].written = written;
        }
    }

    fn keeps(&self, name: &str) -> bool {
        self.kept.contains(&name)
    }

    /// Every name as written, in the order first asked.
    #[cfg(test)]
    pub(crate) fn written(&self) -> Vec<String> {
        self.asked
            .borrow()
            .iter()
            .map(|name| name.written.clone())
            .collect()
    }
}

/// One owner's names. A client spells the program's name for the owner
/// in three cases and writes each top-level name around one of them.
pub(crate) struct Spelled<'r> {
    names: &'r Roll,
    owner: Owner,
    cases: [String; 3],
}

impl<'r> Spelled<'r> {
    /// `cases` is the owner's name as a type, as a function and as a
    /// constant: `DrawTicket`, `draw_ticket`, `DRAW_TICKET`.
    pub(crate) fn new(names: &'r Roll, owner: Owner, cases: [String; 3]) -> Self {
        Self {
            names,
            owner,
            cases,
        }
    }

    fn around(&self, case: usize, prefix: &str, suffix: &str) -> String {
        self.names.name(
            self.owner,
            format_args!("{prefix}{}{suffix}", self.cases[case]),
        )
    }

    /// The name around the type's spelling: `DrawTicketArgs` for `Args`.
    pub(crate) fn pascal(&self, prefix: &str, suffix: &str) -> String {
        self.around(0, prefix, suffix)
    }

    /// The name around the function's spelling: `decode_draw_ticket_args`
    /// for `decode_` and `_args`.
    pub(crate) fn snake(&self, prefix: &str, suffix: &str) -> String {
        self.around(1, prefix, suffix)
    }

    /// The name around the constant's spelling: `DRAW_TICKET_DATA_LEN` for
    /// `_DATA_LEN`.
    pub(crate) fn upper(&self, prefix: &str, suffix: &str) -> String {
        self.around(2, prefix, suffix)
    }
}

/// Text that goes nowhere: the first of the two times a client is written.
struct Unwritten;

impl fmt::Write for Unwritten {
    fn write_str(&mut self, _: &str) -> fmt::Result {
        Ok(())
    }
}

struct Listening<'r, W>(&'r W, &'r Roll);

impl<W> fmt::Display for Listening<'_, W>
where
    W: Fn(&mut fmt::Formatter<'_>, &Roll) -> fmt::Result,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (self.0)(f, self.1)
    }
}

/// Runs `write` for the roll to hear every name it asks for, and settles
/// the roll. `write` must ask for the same names each time it runs.
pub(crate) fn heard<W>(kept: &'static [&'static str], write: &W) -> Result<Roll, fmt::Error>
where
    W: Fn(&mut fmt::Formatter<'_>, &Roll) -> fmt::Result,
{
    let roll = Roll::new(kept);
    write!(Unwritten, "{}", Listening(write, &roll))?;
    roll.settle();
    Ok(roll)
}

/// Writes a client with its names settled: once unheard for the roll,
/// once into `f`.
pub(crate) fn settled<W>(
    f: &mut fmt::Formatter<'_>,
    kept: &'static [&'static str],
    write: W,
) -> fmt::Result
where
    W: Fn(&mut fmt::Formatter<'_>, &Roll) -> fmt::Result,
{
    let roll = heard(kept, &write)?;
    write(f, &roll)
}

/// A program whose names crowd each other and the clients: a layout and
/// an instruction of one name, a field named `total`, a layout named like
/// the instruction's argument struct, and layouts named like things a
/// client imports or defines for itself.
#[cfg(test)]
pub(crate) fn crowded() -> crate::ProgramManifest {
    use crate::{
        AccountEntry, ArgDescriptor, ArgEncoding, ArgKind, EventDescriptor, FieldDescriptor,
        FieldIntent, InstructionDescriptor, LayoutManifest, ProgramManifest,
    };

    const fn column(
        name: &'static str,
        ty: &'static str,
        offset: u16,
        size: u16,
    ) -> FieldDescriptor {
        FieldDescriptor {
            name,
            canonical_type: ty,
            size,
            offset,
            intent: FieldIntent::Counter,
            kind: ArgKind::Undeclared,
        }
    }

    const fn layout(
        name: &'static str,
        disc: u8,
        total_size: usize,
        fields: &'static [FieldDescriptor],
    ) -> LayoutManifest {
        LayoutManifest {
            name,
            version: 1,
            disc,
            layout_id: [disc, 2, 3, 4, 5, 6, 7, 8],
            total_size,
            has_dynamic_tail: false,
            field_count: fields.len(),
            fields,
        }
    }

    static STAKE_FIELDS: [FieldDescriptor; 2] = [
        column("owner", "Address", 16, 32),
        column("total", "u64", 48, 8),
    ];
    static ONE_FIELD: [FieldDescriptor; 1] = [column("count", "u32", 16, 4)];
    static LAYOUTS: [LayoutManifest; 6] = [
        layout("Stake", 7, 56, &STAKE_FIELDS),
        layout("Instruction", 8, 20, &ONE_FIELD),
        layout("StakeArgs", 9, 20, &ONE_FIELD),
        layout("Header", 10, 20, &ONE_FIELD),
        layout("PublicKey", 11, 20, &ONE_FIELD),
        layout("AccountMeta", 12, 20, &ONE_FIELD),
    ];
    static ARGS: [ArgDescriptor; 1] = [ArgDescriptor {
        name: "amount",
        canonical_type: "u64",
        size: 8,
        encoding: ArgEncoding::Fixed,
        kind: ArgKind::Undeclared,
    }];
    static ACCOUNTS: [AccountEntry; 2] = [
        AccountEntry {
            name: "stake",
            writable: true,
            signer: false,
            layout_ref: "Stake",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "owner",
            writable: false,
            signer: true,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
    ];
    static INSTRUCTIONS: [InstructionDescriptor; 1] = [InstructionDescriptor {
        returns: None,
        name: "stake",
        tag: 3,
        discriminator: &[3],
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
    }];
    static EVENT_FIELDS: [FieldDescriptor; 1] = [column("amount", "u64", 1, 8)];
    static EVENTS: [EventDescriptor; 1] = [EventDescriptor {
        name: "stake",
        tag: 5,
        fields: &EVENT_FIELDS,
    }];

    ProgramManifest {
        errors: &[],
        name: "crowd",
        version: "0.1.0",
        description: "names in each other's way",
        layouts: &LAYOUTS,
        layout_metadata: &[],
        instructions: &INSTRUCTIONS,
        events: &EVENTS,
        policies: &[],
        compatibility_pairs: &[],
        tooling_hints: &[],
        contexts: &[],
        address_recipes: &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    const KEPT: &[&str] = &["Instruction", "HEADER_SIZE"];

    fn settle(asks: &[(Owner, &str)]) -> Roll {
        let roll = Roll::new(KEPT);
        for (owner, wanted) in asks {
            assert_eq!(roll.name(*owner, wanted), *wanted);
        }
        roll.settle();
        roll
    }

    /// A name nothing is in the way of is written as asked, at the
    /// definition and at each use.
    #[test]
    fn a_name_alone_is_written_as_asked() {
        let drum = Owner::layout("Drum");
        let roll = settle(&[(drum, "Drum"), (drum, "DRUM_DISC"), (drum, "Drum")]);
        assert_eq!(roll.written(), ["Drum", "DRUM_DISC"]);
        assert_eq!(roll.name(drum, "Drum"), "Drum");
        assert_eq!(roll.name(drum, "DRUM_DISC"), "DRUM_DISC");
    }

    /// The first owner to ask has the name. The layout is written before
    /// the instruction, so the layout's constant keeps its spelling.
    #[test]
    fn of_two_owners_the_first_has_the_name() {
        let (layout, instruction) = (Owner::layout("Stake"), Owner::instruction("stake"));
        let roll = settle(&[
            (layout, "STAKE_DISC"),
            (layout, "Stake"),
            (instruction, "STAKE_DISC"),
            (instruction, "StakeArgs"),
        ]);
        assert_eq!(roll.name(layout, "STAKE_DISC"), "STAKE_DISC");
        assert_eq!(roll.name(instruction, "STAKE_DISC"), "STAKE_DISC_");
        assert_eq!(roll.name(layout, "Stake"), "Stake");
        assert_eq!(roll.name(instruction, "StakeArgs"), "StakeArgs");
    }

    /// A field's constant can be the layout's own.
    #[test]
    fn a_field_is_not_its_layout() {
        let (vault, total) = (Owner::layout("Vault"), Owner::field_of("Vault", "total"));
        let roll = settle(&[
            (vault, "VAULT_TOTAL_SIZE"),
            (total, "VAULT_TOTAL_OFFSET"),
            (total, "VAULT_TOTAL_SIZE"),
        ]);
        assert_eq!(roll.name(vault, "VAULT_TOTAL_SIZE"), "VAULT_TOTAL_SIZE");
        assert_eq!(roll.name(total, "VAULT_TOTAL_SIZE"), "VAULT_TOTAL_SIZE_");
        assert_eq!(roll.name(total, "VAULT_TOTAL_OFFSET"), "VAULT_TOTAL_OFFSET");
    }

    /// A name the client keeps is never given, and the owner asking first
    /// takes an underscore like any other.
    #[test]
    fn a_kept_name_is_never_given() {
        let (layout, header) = (Owner::layout("Instruction"), Owner::layout("Header"));
        let roll = settle(&[
            (layout, "Instruction"),
            (layout, "INSTRUCTION_SIZE"),
            (header, "HEADER_SIZE"),
        ]);
        assert_eq!(roll.name(layout, "Instruction"), "Instruction_");
        assert_eq!(roll.name(layout, "INSTRUCTION_SIZE"), "INSTRUCTION_SIZE");
        assert_eq!(roll.name(header, "HEADER_SIZE"), "HEADER_SIZE_");
    }

    /// An underscore never lands on a name somebody asked for outright:
    /// that owner had nothing in its way, and keeps it.
    #[test]
    fn an_underscore_does_not_take_a_name_asked_for() {
        let (first, second, third) = (
            Owner::layout("Pool"),
            Owner::instruction("pool"),
            Owner::event("pool_"),
        );
        let roll = settle(&[(first, "POOL"), (second, "POOL"), (third, "POOL_")]);
        assert_eq!(roll.name(first, "POOL"), "POOL");
        assert_eq!(roll.name(third, "POOL_"), "POOL_");
        assert_eq!(roll.name(second, "POOL"), "POOL__");
    }

    /// Two groups of one name under two instructions are two owners.
    #[test]
    fn owners_of_one_name_and_two_kinds_differ() {
        assert_ne!(Owner::layout("draw"), Owner::instruction("draw"));
        assert_ne!(
            Owner::group("pay", "titles"),
            Owner::group("sign", "titles")
        );
        assert_ne!(Owner::field_of("Vault", "total"), Owner::layout("Vault"));
        assert_ne!(
            Owner::choice(["settle", "approver", ""]),
            Owner::choice(["settle", "", "approver"])
        );
        assert_eq!(Owner::event("Paid"), Owner::event("Paid"));
    }

    /// The writer runs twice, and the second time it has the names.
    #[test]
    fn a_client_is_written_once_with_its_names_settled() {
        struct Client;
        impl fmt::Display for Client {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                settled(f, KEPT, |f, roll: &Roll| {
                    let layout = Owner::layout("Instruction");
                    let call = Owner::instruction("instruction");
                    writeln!(f, "struct {};", roll.name(layout, "Instruction"))?;
                    writeln!(f, "const {};", roll.name(layout, "INSTRUCTION_DISC"))?;
                    writeln!(f, "const {};", roll.name(call, "INSTRUCTION_DISC"))?;
                    writeln!(f, "fn decode() -> {};", roll.name(layout, "Instruction"))
                })
            }
        }
        assert_eq!(
            Client.to_string(),
            "struct Instruction_;\nconst INSTRUCTION_DISC;\nconst INSTRUCTION_DISC_;\nfn decode() -> Instruction_;\n"
        );
    }
}
