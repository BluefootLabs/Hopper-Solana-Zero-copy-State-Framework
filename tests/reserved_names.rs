#![cfg(feature = "proc-macros")]

//! Names a client's language keeps for itself.
//!
//! A lost property office enters what is handed in, and it uses the words
//! such an office uses. A find comes `from` someone. It is an `object` of
//! some `class`, it goes in the `register`, and the clerk writes down how
//! `long` to keep it and `when` it was found.
//!
//! Every one of those is a plain name in Rust and a keyword somewhere else:
//! `from` and `pass` in Python, `object`, `when` and `package` in Kotlin,
//! `register`, `long`, `signed` and `short` in C, `class`, `new`, `default`
//! and `case` in C++ and JavaScript. Three more, `data`, `offset` and
//! `len`, are names a generated function has for its own variables.
//!
//! The program is written with them and runs with them. Each client gets a
//! spelling its language compiles, and a caller that builds from the
//! manifest still names every account and argument as the program does.

use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// The office's record of what lies on which shelf.
pub const RECORDS: Address = Address::new_from_array([0x5c; 32]);

/// A thing on a shelf.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 47, version = 1)]
pub struct Find {
    /// Who handed it in.
    pub from: Address,
    /// How long the office keeps it, in days.
    pub long: WireU64,
    /// When it was found.
    pub when: WireI64,
    /// The page of the register it is entered on.
    pub register: WireU32,
    /// What it is, by the office's list.
    pub object: WireU16,
    /// How far along the shelf it lies.
    pub offset: WireU16,
    /// How many letters the clerk wrote on its label.
    pub len: u8,
    /// The carriage class it was found in.
    pub class: u8,
    /// Whether the finder signed the register.
    pub signed: WireBool,
    /// The label.
    pub data: [u8; 8],
}

/// A find, entered in the register.
#[hopper::event(tag = 0x4c)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Entered {
    pub from: Address,
    pub object: WireU16,
    pub offset: WireU16,
    pub long: WireU64,
}

#[derive(Accounts)]
#[instruction(long: u64)]
pub struct Enter<'info> {
    /// Who hands the find in.
    pub from: Signer<'info>,
    /// The find's own account.
    #[account(mut)]
    pub object: StateMut<'info, Find>,
    /// The office's record of every shelf, at one address.
    #[account(address = RECORDS)]
    pub data: UncheckedAccount<'info>,
    /// The shelf a find goes on when nothing says otherwise. There is one
    /// for each length of keeping.
    #[account(seeds = [b"shelf", &long.to_le_bytes()], bump)]
    pub default: UncheckedAccount<'info>,
    /// The finder's new slip, derived from who they are.
    #[account(seeds = [b"slip", from], bump)]
    pub new: UncheckedAccount<'info>,
    /// What the find came wrapped in, when it came wrapped.
    pub package: Option<UncheckedAccount<'info>>,
}

/// One find in a case, and who handed it in.
#[derive(AccountGroup)]
pub struct Tagged<'info> {
    #[account(mut)]
    pub object: StateMut<'info, Find>,
    /// The account the find names.
    #[account(address = object.from)]
    pub from: UncheckedAccount<'info>,
}

/// A case holds two finds.
#[derive(Accounts)]
pub struct Sort<'info> {
    pub clerk: Signer<'info>,
    pub case: [Tagged<'info>; 2],
}

#[hopper::program(entrypoint = false)]
pub mod lost_property {
    use super::*;

    /// Enter a find in the register.
    #[instruction(0, ctx_args = 1)]
    #[allow(clippy::too_many_arguments)]
    pub fn enter(
        ctx: Ctx<Enter>,
        long: u64,
        when: i64,
        pass: u32,
        class: u8,
        signed: bool,
        short: BoundedStr<'_, 8>,
    ) -> ProgramResult {
        let from = *ctx.accounts.from.address();
        let wrapped = ctx.accounts.package.is_some();
        let label = short.as_str().as_bytes();
        let find = &mut ctx.accounts.object;
        find.from = from;
        find.long.set(long);
        find.when.set(when);
        find.register.set(pass);
        find.object.set(u16::from(wrapped));
        find.len = label.len() as u8;
        find.class = class;
        find.signed = WireBool::new(signed);
        find.data[..label.len()].copy_from_slice(label);
        Ok(())
    }

    /// Move every find in the case along its shelf.
    #[instruction(1)]
    pub fn sort(ctx: Ctx<Sort>, offset: u16) -> ProgramResult {
        for tagged in ctx.accounts.case.iter_mut() {
            let at = tagged.object.offset.get();
            tagged.object.offset.set(at + offset);
        }
        Ok(())
    }
}

hopper::program_manifest! {
    program = lost_property,
    name = "lost_property",
    version = "0.1.0",
    layouts = [Find],
    events = [Entered],
}

const PROGRAM: Address = Address::new_from_array([9; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const FINDER: Address = Address::new_from_array([1; 32]);
const CLERK: Address = Address::new_from_array([2; 32]);
const WRAPPING: Address = Address::new_from_array([3; 32]);
const STRANGER: Address = Address::new_from_array([4; 32]);
const BODY: usize = HEADER_LEN;

/// What a caller enters: ninety days, found five seconds before the clock
/// started, rail pass 7,301, second class, signed for, an umbrella.
const LONG: u64 = 90;
const ENTER_ARGS: [&[u8]; 6] = [
    &LONG.to_le_bytes(),
    &(-5i64).to_le_bytes(),
    &7_301u32.to_le_bytes(),
    &[2],
    &[1],
    b"\x08\x00umbrella",
];

/// The account of find `n`.
const fn find(n: u8) -> Address {
    Address::new_from_array([0x20 + n; 32])
}

/// An empty find. With `from`, a find that someone handed in.
fn find_at(n: u8, from: Option<Address>) -> AccountFixture {
    let mut data = vec![0u8; Find::LEN];
    write_header(&mut data, Find::DISC, Find::VERSION, &Find::LAYOUT_ID).unwrap();
    if let Some(from) = from {
        data[BODY..BODY + 32].copy_from_slice(from.as_array());
    }
    AccountFixture::with_data(find(n), PROGRAM, 1_000_000, data)
}

/// Every account a test may name. The built instruction decides who signs
/// and what is written.
fn office() -> std::vec::Vec<AccountFixture> {
    let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
    vec![
        plain(FINDER),
        plain(CLERK),
        plain(WRAPPING),
        plain(STRANGER),
        plain(RECORDS),
        plain(default_shelf()),
        plain(new_slip()),
        // What a package left out is passed as.
        plain(PROGRAM),
        find_at(1, None),
        find_at(2, Some(FINDER)),
        find_at(3, Some(STRANGER)),
    ]
}

fn default_shelf() -> Address {
    hopper::pda::find_program_address(&[b"shelf", &LONG.to_le_bytes()], &PROGRAM).0
}

fn new_slip() -> Address {
    hopper::pda::find_program_address(&[b"slip", FINDER.as_array()], &PROGRAM).0
}

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    lost_property::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn run<const A: usize, const D: usize>(instruction: &Built<A, D>) -> hopper_svm::ProcessResult {
    HopperSvm::new().process_built(instruction, &office(), drive)
}

/// What the office wrote on the find at `address`.
fn written(result: &hopper_svm::ProcessResult, address: Address) -> Find {
    let account = result
        .resulting_accounts
        .iter()
        .find(|account| account.address == address)
        .expect("the find was passed");
    let body = &account.data[BODY..];
    let word = |at: usize, len: usize| &body[at..at + len];
    Find {
        from: Address::new_from_array(word(0, 32).try_into().unwrap()),
        long: WireU64::new(u64::from_le_bytes(word(32, 8).try_into().unwrap())),
        when: WireI64::new(i64::from_le_bytes(word(40, 8).try_into().unwrap())),
        register: WireU32::new(u32::from_le_bytes(word(48, 4).try_into().unwrap())),
        object: WireU16::new(u16::from_le_bytes(word(52, 2).try_into().unwrap())),
        offset: WireU16::new(u16::from_le_bytes(word(54, 2).try_into().unwrap())),
        len: body[56],
        class: body[57],
        signed: WireBool::new(body[58] != 0),
        data: word(59, 8).try_into().unwrap(),
    }
}

/// The program's own builder, for a find that came wrapped or did not.
fn enter(package: Option<Address>) -> Built<6, 33> {
    let keys = EnterKeys {
        from: FINDER,
        object: find(1),
        data: RECORDS,
        default: EnterKeys::find_default(&PROGRAM, LONG).0,
        new: EnterKeys::find_new(&PROGRAM, &FINDER).0,
        package,
    };
    let short = BoundedStr::<8>::new("umbrella").unwrap();
    lost_property::ix::enter(&PROGRAM, keys, LONG, -5, 7_301, 2, true, short)
}

/// The program's own builder, for a case of two finds.
fn sort(first: (u8, Address), second: (u8, Address), offset: u16) -> Built<5, 3> {
    let tagged = |(n, from): (u8, Address)| TaggedKeys {
        object: find(n),
        from,
    };
    let keys = SortKeys {
        clerk: CLERK,
        case: [tagged(first), tagged(second)],
    };
    lost_property::ix::sort(&PROGRAM, keys, offset)
}

#[test]
fn the_program_runs_with_the_names_it_was_written_with() {
    // The context's own finders, for the shelf and the slip.
    assert_eq!(EnterKeys::find_default(&PROGRAM, LONG).0, default_shelf());
    assert_eq!(EnterKeys::find_new(&PROGRAM, &FINDER).0, new_slip());

    let result = run(&enter(Some(WRAPPING)));
    assert_eq!(result.program_result, Ok(()));
    let find = written(&result, find(1));
    assert_eq!(find.from, FINDER);
    assert_eq!(find.long.get(), 90);
    assert_eq!(find.when.get(), -5);
    assert_eq!(find.register.get(), 7_301);
    assert_eq!(find.object.get(), 1);
    assert_eq!((find.len, find.class), (8, 2));
    assert!(find.signed.get());
    assert_eq!(&find.data, b"umbrella");

    // Left out, the package is the program's own address.
    let bare = enter(None);
    assert_eq!(bare.accounts()[5].address, PROGRAM);
    let result = run(&bare);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(written(&result, self::find(1)).object.get(), 0);
}

#[test]
fn a_group_and_its_accounts_run_by_their_names() {
    let result = run(&sort((2, FINDER), (3, STRANGER), 3));
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(written(&result, find(2)).offset.get(), 3);
    assert_eq!(written(&result, find(3)).offset.get(), 3);

    // `from` is the account the find names, and no other.
    let result = run(&sort((2, FINDER), (3, FINDER), 3));
    assert_eq!(result.program_result, Err(ProgramError::InvalidAccountData));
}

/// A caller that builds from the manifest names an account, a group and an
/// argument as the program spells them. No escape is part of the interface.
#[test]
fn a_builder_working_from_the_manifest_takes_the_programs_names() {
    use hopper_sdk::builder::{AccountMeta, InstructionBuilder};

    let manifest = program_manifest();
    let key = |address: Address| *address.as_array();
    let same = |built: &[AccountMeta], own: &[hopper::ix::Meta]| {
        built.len() == own.len()
            && built.iter().zip(own).all(|(built, own)| {
                (built.pubkey, built.is_signer, built.is_writable)
                    == (key(own.address), own.is_signer, own.is_writable)
            })
    };
    let enter_from_rows = || {
        ENTER_ARGS.iter().fold(
            InstructionBuilder::new(manifest, key(PROGRAM), "enter").unwrap(),
            |builder, bytes| builder.arg(bytes),
        )
    };
    // The record is at its address, and the shelf and the slip are derived
    // from an argument and from an account.
    assert_eq!(
        enter_from_rows().asked_accounts(),
        ["from", "object", "package"]
    );

    let built = enter_from_rows()
        .named("package", key(WRAPPING))
        .named("object", key(find(1)))
        .named("from", key(FINDER))
        .build()
        .unwrap();
    let own = enter(Some(WRAPPING));
    assert_eq!(built.data, own.data());
    assert!(same(&built.accounts, own.accounts()), "{built:?}");

    let built = enter_from_rows()
        .named("from", key(FINDER))
        .named("object", key(find(1)))
        .absent("package")
        .build()
        .unwrap();
    assert!(same(&built.accounts, enter(None).accounts()), "{built:?}");

    let built = InstructionBuilder::new(manifest, key(PROGRAM), "sort")
        .unwrap()
        .arg(&[3, 0])
        .named("clerk", key(CLERK))
        .group("case", &[key(find(2)), key(FINDER)])
        .group("case", &[key(find(3)), key(STRANGER)])
        .build()
        .unwrap();
    let own = sort((2, FINDER), (3, STRANGER), 3);
    assert_eq!(built.data, own.data());
    assert!(same(&built.accounts, own.accounts()), "{built:?}");
}

/// What each generated client spells. A member is escaped where the word is
/// a keyword of the language. A variable of a generated function is also
/// kept clear of the function's own.
#[test]
fn every_client_gets_a_spelling_its_language_compiles() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{KtClientGen, TsClientGen, TsKitClient};
    use hopper::hopper_schema::python_client::PyClientGen;
    use hopper::hopper_schema::rust_client::RsClientGen;

    let manifest = program_manifest();
    let has = |client: &str, text: &str| assert!(client.contains(text), "{text}\n\n{client}");
    let lacks = |client: &str, text: &str| assert!(!client.contains(text), "{text}\n\n{client}");
    let records = "7DYCAhqwQSKqqL1h8V1XmY1BTcMWxrASQYKNMy87jeg3";

    // Rust has none of these words. The builder holds the instruction data
    // in `data` and a decoder walks with `offset`, so the account and the
    // fields of those names are bound one underscore away, and the struct
    // a caller reads still says `data` and `offset`.
    let rust = RsClientGen(manifest).to_string();
    has(&rust, "    pub from: Pubkey,\n    pub long: u64,\n");
    has(&rust, "    let data_ = Pubkey::new_from_array([92, 92, ");
    has(&rust, "        AccountMeta::new_readonly(data_, false),\n");
    has(&rust, "        offset: offset_,\n");
    has(&rust, "        data: data_,\n");
    has(
        &rust,
        "    let (default, _) = Pubkey::find_program_address(\n",
    );
    lacks(&rust, "r#");

    // C keeps `long`, `register`, `signed`, `short`, `default` and `case`,
    // and C++ keeps `class` and `new`. `from` and `object` are free.
    let c = CClientGen(manifest).to_string();
    has(&c, "    HopperPubkey from;\n    uint64_t long_;\n");
    has(&c, "    uint32_t register_;\n");
    has(&c, "    uint8_t class_;\n    bool signed_;\n");
    has(&c, "    out->register_ = hopper_read_le_u32(data + 64);\n");
    // What is made from a name is made from the name the program wrote.
    has(
        &c,
        "    const char *short_; /* UTF-8, short_len bytes, at most 8 */\n    size_t short_len;\n",
    );
    has(
        &c,
        "    HopperPubkey default_;\n    HopperPubkey new_;\n    const HopperPubkey *package; /* NULL \
         leaves it out */\n",
    );
    has(&c, "    HopperTaggedKeys case_[2];\n");
    has(&c, "        out[at].pubkey = accounts->case_[i].object;\n");

    // Python keeps `from`, `pass` and `class`. `len` is no keyword, and a
    // decoder calls it, so the field is read into `len_` and still called
    // `len` on the dataclass.
    let python = PyClientGen(manifest).to_string();
    has(&python, "    from_: bytes\n");
    has(&python, "    class_: int\n");
    has(
        &python,
        "        len_ = struct.unpack_from(\"<B\", buf, 72)[0]\n",
    );
    has(
        &python,
        "        return cls(from_=from_, long=long, when=when, register=register, object=object, \
         offset=offset, len=len_, class_=class_, signed=signed, data=data)\n",
    );
    has(
        &python,
        "def build_enter(long: int, when: int, pass_: int, class_: int, signed: bool, short: str) \
         -> bytes:\n",
    );
    has(
        &python,
        "    _hopper_args = (long, when, pass_, class_, signed, short, )\n",
    );
    // The rows a caller looks an account up in keep the program's name.
    has(&python, "    (\"from\", {");

    // Kotlin quotes `when`, `object`, `class` and `package`, as a property
    // and as a variable. `data` and `offset` are its builder's own.
    let kotlin = KtClientGen(manifest).to_string();
    has(&kotlin, "    val `when`: Long,\n");
    has(&kotlin, "    val `class`: UByte,\n");
    has(
        &kotlin,
        "    val `object`: PublicKey,\n    /** `null` leaves it out: the program's own address takes \
         its place. */\n    val `package`: PublicKey? = null\n",
    );
    has(
        &kotlin,
        &format!("    val data_ = PublicKey(\"{records}\")\n"),
    );
    has(
        &kotlin,
        "        AccountMeta(data_, signer = false, writable = false),\n",
    );
    has(&kotlin, ".putLong(args.`when`)\n");
    has(&kotlin, "    val data_ = data.copyOfRange(75, 83)\n");
    has(&kotlin, "        offset = offset_,\n");
    has(
        &kotlin,
        "        keys.add(AccountMeta(group.`object`, signer = false, writable = true))\n",
    );

    // In TypeScript a property may be any word, so an interface says what
    // the program says. A variable may not: the record and the slip are
    // written by the builder, which binds them one underscore away.
    let web3 = TsClientGen(manifest).to_string();
    has(
        &web3,
        "export interface EnterAccounts {\n  from: PublicKey;\n  object: PublicKey;\n  default: \
         PublicKey;\n  package?: PublicKey | null;\n}\n",
    );
    has(
        &web3,
        &format!("  const data_ = new PublicKey(\"{records}\");\n"),
    );
    has(
        &web3,
        "  const [new_] = PublicKey.findProgramAddressSync(\n",
    );
    has(
        &web3,
        "    { pubkey: data_, isSigner: false, isWritable: false },\n    { pubkey: \
         accounts.default, isSigner: false, isWritable: false },\n    { pubkey: new_, isSigner: \
         false, isWritable: false },\n",
    );
    has(&web3, "  case: readonly TaggedKeys[];\n");
    has(&web3, "  for (const group of accounts.case) {\n");

    // The Kit client binds no account to a variable of its own.
    let kit = TsKitClient(manifest).to_string();
    has(
        &kit,
        "  default: Address;\n  new: Address;\n  package?: Address | null;\n",
    );
    has(
        &kit,
        "    kitAccountMeta(accounts.new, programId, false, false, false),\n",
    );
    for escaped in ["data_", "new_", "default_", "case_", "class_"] {
        lacks(&kit, escaped);
    }
}

// The other way round. A chess club's program has a `match`, a `move` and
// its `type`, the `ref` who watches the board and the player's own account,
// `self`. Its interface is read here from a manifest, and every one of
// those is a word Rust keeps.
hopper::declare_program!(chess_club, "tests/fixtures/reserved_words_manifest.json");

/// A keyword of Rust in a called program's interface is written raw, which
/// reads as the same name. `self` has no raw form and takes an underscore.
#[test]
fn a_called_program_may_use_the_words_rust_keeps() {
    assert_eq!(chess_club::role::r#move::r#match, 0);
    assert_eq!(chess_club::role::r#move::self_, 1);
    assert_eq!(chess_club::role::r#move::r#ref, 2);

    let program_id = Address::new_from_array([7; 32]);
    let accounts = chess_club::MoveAccounts {
        r#match: Address::new_from_array([1; 32]),
        self_: Address::new_from_array([2; 32]),
        r#ref: Address::new_from_array([3; 32]),
    };
    let args = chess_club::MoveArgs {
        r#type: 2,
        r#move: 0x0c1c,
        r#final: true,
        r#match: 41,
    };
    let built = chess_club::r#move(&program_id, &accounts, args);
    assert_eq!(built.data, [3, 2, 0x1c, 0x0c, 1, 41, 0, 0, 0]);
    assert_eq!(built.accounts.len(), 3);
    assert_eq!(built.accounts[0].address, &accounts.r#match);
    assert!(built.accounts[0].is_writable && built.accounts[1].is_signer);

    // The typed call holds the accounts and the arguments in one struct,
    // so the argument that shares a name with an account is `match_arg`.
    fn arguments(call: &chess_club::cpi::Move<'_>) -> (u8, u16, bool, u32) {
        (call.r#type, call.r#move, call.r#final, call.match_arg)
    }
    let _ = arguments;
}
