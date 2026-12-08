#![cfg(feature = "proc-macros")]

use hopper::hopper_runtime::{BoundedString, BoundedVec};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

#[hopper::unit_enum]
pub enum Side {
    Bid = 1,
    Ask = 7,
}

#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Order {
    pub side: OptionByte<EnumByte<Side>>,
    pub amount: WireU64,
}

type Orders<'a> = BoundedSlice<'a, Order, 4>;
type Label = BoundedString<16>;
type Quantities = BoundedVec<u16, 4>;
type Nonce = u16;
type Salt = [u8; 3];

// The arguments of `file`. Not one is spelled as what it is.
type Page = u32;
type Keeper = Address;
type Sealed = bool;
type Shift = i64;
type Cap = Option<u64>;
type Marks<'a> = BoundedSlice<'a, WireU16, 3>;
type Pages = BoundedVec<Page, 2>;

#[derive(Accounts)]
pub struct Authorized<'info> {
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct WithTicket<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"ticket", authority.address().as_array()], bump)]
    pub ticket: UncheckedAccount<'info>,
}

/// Two addresses seeded by what the call carries. A leaf is the
/// authority's, on a shelf, under a serial. The tray under it is seeded by
/// the leaf and three more integers. Between them the seeds take a 16-bit
/// and a 64-bit integer, a signed one, a 16-byte one and a single byte,
/// some little-endian and some big-endian.
#[derive(Accounts)]
#[instruction(shelf: u16, serial: u64, tilt: i32, mass: u128, grade: u8)]
pub struct Shelved<'info> {
    pub authority: Signer<'info>,
    #[account(
        seeds = [
            b"leaf",
            authority.address().as_array(),
            &shelf.to_le_bytes(),
            &serial.to_be_bytes(),
        ],
        bump
    )]
    pub leaf: UncheckedAccount<'info>,
    #[account(
        seeds = [
            leaf.address().as_array(),
            &tilt.to_le_bytes(),
            &mass.to_be_bytes(),
            &grade.to_le_bytes(),
        ],
        bump
    )]
    pub tray: UncheckedAccount<'info>,
}

/// A stub seeded by an address the call carries. `owner` is an argument
/// and no account of this context, though the seed is spelled the way an
/// account's address is.
#[derive(Accounts)]
#[instruction(owner: Address)]
pub struct Claimed<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"stub", owner], bump)]
    pub stub: UncheckedAccount<'info>,
}

/// A folder seeded by a page number, which this context spells through a
/// type alias as the handler does.
#[derive(Accounts)]
#[instruction(page: Page)]
pub struct Filed<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"folder", &page.to_be_bytes()], bump)]
    pub folder: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
mod batches {
    use super::*;

    #[instruction(0)]
    pub fn submit(_ctx: Ctx<Authorized>, orders: Orders<'_>, nonce: u16) -> ProgramResult {
        if orders.len() == 2 && orders.as_slice()[1].amount.get() == 99 && nonce == 513 {
            Ok(())
        } else {
            Err(ProgramError::Custom(7001))
        }
    }

    #[instruction(discriminator = [1, 254, 0, 127, 31, 32, 128, 255])]
    pub fn bytes(
        _ctx: Ctx<Authorized>,
        bytes: BoundedSlice<'_, u8, 8>,
        note: BoundedString<16>,
    ) -> ProgramResult {
        if bytes.as_slice() == [42, 99] && note.as_str()? == "ok" {
            Ok(())
        } else {
            Err(ProgramError::InvalidInstructionData)
        }
    }

    #[instruction(discriminator = [1, 254, 0, 127, 31, 32, 128, 254])]
    pub fn fixed_nonce(_ctx: Ctx<WithTicket>, nonce: u16) -> ProgramResult {
        if nonce == 513 {
            Ok(())
        } else {
            Err(ProgramError::InvalidInstructionData)
        }
    }

    #[instruction(2)]
    pub fn aliases(
        _ctx: Ctx<Authorized>,
        quantities: Quantities,
        label: Label,
        nonce: Nonce,
        salt: Salt,
    ) -> ProgramResult {
        if quantities.as_slice() == [7, 11]
            && label.as_str()? == "é"
            && nonce == 513
            && salt == [1, 2, 3]
        {
            Ok(())
        } else {
            Err(ProgramError::InvalidInstructionData)
        }
    }

    /// A fixed argument, then every byte that is left, with no count.
    #[instruction(3)]
    pub fn attach(_ctx: Ctx<Authorized>, nonce: u16, body: &[u8]) -> ProgramResult {
        if nonce == 513 && body == [9, 0, 255] {
            Ok(())
        } else {
            Err(ProgramError::Custom(7003))
        }
    }

    /// Vectors that spell their element. Every generated client takes the
    /// element's own type for these, and the bytes it sends are the ones
    /// this handler reads. One call carries every kind of element, so a
    /// client check compares one byte string.
    #[allow(clippy::too_many_arguments)]
    #[instruction(4)]
    pub fn tally(
        _ctx: Ctx<Authorized>,
        weights: BoundedVec<u64, 3>,
        deltas: BoundedVec<i32, 3>,
        flags: BoundedVec<bool, 3>,
        members: BoundedVec<Address, 2>,
        totals: BoundedVec<u128, 2>,
        steps: BoundedSlice<'_, WireU16, 4>,
        nudges: BoundedSlice<'_, i8, 4>,
    ) -> ProgramResult {
        let steps = steps.as_slice();
        if weights.as_slice() == [1, u64::MAX]
            && deltas.as_slice() == [-2, i32::MAX]
            && flags.as_slice() == [true, false, true]
            && members.as_slice() == [Address::new([8; 32]), Address::new([9; 32])]
            && totals.as_slice() == [1u128 << 100]
            && steps.len() == 2
            && steps[0].get() == 513
            && steps[1].get() == 7
            && nudges.as_slice() == [-1, 127]
        {
            Ok(())
        } else {
            Err(ProgramError::Custom(7004))
        }
    }

    /// Addresses seeded by the arguments. The context has refused any
    /// other pair of accounts by the time this runs.
    #[instruction(5, ctx_args = 5)]
    pub fn shelve(
        _ctx: Ctx<Shelved>,
        shelf: u16,
        serial: u64,
        tilt: i32,
        mass: u128,
        grade: u8,
    ) -> ProgramResult {
        if (shelf, serial, tilt, mass, grade) == SHELVED {
            Ok(())
        } else {
            Err(ProgramError::Custom(7005))
        }
    }

    /// An address seeded by an address argument.
    #[instruction(6, ctx_args = 1)]
    pub fn claim(_ctx: Ctx<Claimed>, owner: Address) -> ProgramResult {
        if owner == Address::new([7; 32]) {
            Ok(())
        } else {
            Err(ProgramError::Custom(7006))
        }
    }

    /// Every argument behind a type alias: an integer that seeds the
    /// folder, an address, a boolean, a signed integer, an optional value
    /// spelled as an alias and one whose value is an alias, and two
    /// vectors. The manifest has the names the handler wrote. What each
    /// argument is comes from its type, and every client is given that.
    #[allow(clippy::too_many_arguments)]
    #[instruction(7, ctx_args = 1)]
    pub fn file(
        _ctx: Ctx<Filed>,
        page: Page,
        keeper: Keeper,
        sealed: Sealed,
        shift: Shift,
        cap: Cap,
        since: Option<Page>,
        marks: Marks<'_>,
        pages: Pages,
    ) -> ProgramResult {
        let marks = marks.as_slice();
        if page == FILED_PAGE
            && keeper == Address::new([7; 32])
            && sealed
            && shift == -5
            && cap == Some(u64::MAX - 1)
            && since.is_none()
            && marks.len() == 2
            && marks[0].get() == 513
            && marks[1].get() == 7
            && pages.as_slice() == [1, 0x0A0B_0C0D]
        {
            Ok(())
        } else {
            Err(ProgramError::Custom(7007))
        }
    }
}

hopper::program_manifest! { program = batches }

/// The arguments of the one `shelve` call the handler accepts.
const SHELVED: (u16, u64, i32, u128, u8) = (513, 0x0102_0304_0506_0708, -2, 1 << 100, 7);

/// The data of that call: the tag, then each argument little-endian, as
/// every argument is on the wire whichever end its seed puts first.
fn shelve_payload() -> std::vec::Vec<u8> {
    let (shelf, serial, tilt, mass, grade) = SHELVED;
    let mut input = vec![5];
    input.extend_from_slice(&shelf.to_le_bytes());
    input.extend_from_slice(&serial.to_le_bytes());
    input.extend_from_slice(&tilt.to_le_bytes());
    input.extend_from_slice(&mass.to_le_bytes());
    input.push(grade);
    input
}

/// The page of the one `file` call the handler accepts.
const FILED_PAGE: Page = 0x0102_0304;

/// The data of that call. `scripts/test-borrowed-slice-clients.py` requires
/// these bytes from each generated client, built from typed values.
fn file_payload() -> std::vec::Vec<u8> {
    let mut input = vec![7];
    input.extend_from_slice(&FILED_PAGE.to_le_bytes());
    input.extend_from_slice(&[7; 32]);
    input.push(1);
    input.extend_from_slice(&(-5i64).to_le_bytes());
    input.push(1);
    input.extend_from_slice(&(u64::MAX - 1).to_le_bytes());
    input.extend_from_slice(&[0; 5]);
    input.extend_from_slice(&[2, 0, 1, 2, 7, 0]);
    input.extend_from_slice(&[2, 0]);
    input.extend_from_slice(&1u32.to_le_bytes());
    input.extend_from_slice(&0x0A0B_0C0Du32.to_le_bytes());
    input
}

fn payload() -> std::vec::Vec<u8> {
    let mut input = vec![0, 2, 0, 1, 1];
    input.extend_from_slice(&42u64.to_le_bytes());
    input.extend_from_slice(&[1, 7]);
    input.extend_from_slice(&99u64.to_le_bytes());
    input.extend_from_slice(&513u16.to_le_bytes());
    input
}

/// The data of one `tally` call: what a client sends for the values the
/// handler checks. `scripts/test-borrowed-slice-clients.py` requires these
/// bytes from each generated client.
fn tally_payload() -> std::vec::Vec<u8> {
    let mut input = vec![4];
    input.extend_from_slice(&[2, 0]);
    input.extend_from_slice(&1u64.to_le_bytes());
    input.extend_from_slice(&u64::MAX.to_le_bytes());
    input.extend_from_slice(&[2, 0]);
    input.extend_from_slice(&(-2i32).to_le_bytes());
    input.extend_from_slice(&i32::MAX.to_le_bytes());
    input.extend_from_slice(&[3, 0, 1, 0, 1]);
    input.extend_from_slice(&[2, 0]);
    input.extend_from_slice(&[8; 32]);
    input.extend_from_slice(&[9; 32]);
    input.extend_from_slice(&[1, 0]);
    input.extend_from_slice(&(1u128 << 100).to_le_bytes());
    input.extend_from_slice(&[2, 0, 1, 2, 7, 0]);
    input.extend_from_slice(&[2, 0, 255, 127]);
    input
}

#[test]
fn borrowed_sequences_compose_and_validate_before_account_binding() {
    let program = Address::new([9; 32]);
    let signer =
        AccountFixture::new(Address::new([8; 32]), Address::new([0; 32]), 1_000_000, 0).signer();
    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    let run = |data: &[u8], account: AccountFixture| {
        HopperSvm::new()
            .process_instruction(program, data, &[account], drive)
            .program_result
    };
    let valid = payload();
    assert_eq!(run(&valid, signer.clone()), Ok(()));
    let (ticket, _) =
        hopper::hopper_runtime::pda::try_find_program_address(&[b"ticket", &[8; 32]], &program)
            .unwrap();
    let ticket = AccountFixture::new(ticket, Address::new([0; 32]), 1, 0);
    assert_eq!(
        HopperSvm::new()
            .process_instruction(
                program,
                &[1, 254, 0, 127, 31, 32, 128, 254, 1, 2],
                &[signer.clone(), ticket],
                drive
            )
            .program_result,
        Ok(())
    );
    assert_eq!(
        run(
            &[1, 254, 0, 127, 31, 32, 128, 255, 2, 0, 42, 99, 2, 0, 111, 107],
            signer.clone()
        ),
        Ok(())
    );
    for end in 0..valid.len() {
        assert_eq!(
            run(&valid[..end], signer.clone()),
            Err(ProgramError::InvalidInstructionData)
        );
    }
    let mut extra = valid.clone();
    extra.push(0);
    assert_eq!(
        run(&extra, signer.clone()),
        Err(ProgramError::InvalidInstructionData)
    );
    for tag in 0..=255 {
        let mut malformed = valid.clone();
        malformed[14] = tag;
        let expected = if matches!(tag, 1 | 7) {
            Ok(())
        } else {
            Err(ProgramError::InvalidInstructionData)
        };
        assert_eq!(run(&malformed, signer.clone()), expected);
    }
    let mut unsigned = signer;
    unsigned.is_signer = false;
    assert_eq!(
        run(&valid, unsigned.clone()),
        Err(ProgramError::MissingRequiredSignature)
    );
    let mut malformed = valid;
    malformed[13] = 2;
    assert_eq!(
        run(&malformed, unsigned),
        Err(ProgramError::InvalidInstructionData)
    );
}

#[test]
fn sequence_metadata_follows_aliases_and_clients_keep_variable_width() {
    use hopper::hopper_schema::{clientgen::TsInstructions, rust_client::RsClientGen, ArgEncoding};
    let args = |name: &str| {
        PROGRAM_MANIFEST
            .instructions
            .iter()
            .find(|ix| ix.name == name)
            .unwrap()
            .args
    };
    let argument = &args("submit")[0];
    assert_eq!(argument.size, 42);
    assert_eq!(
        argument.encoding,
        ArgEncoding::BoundedVec {
            max_len: 4,
            element_size: 10
        }
    );
    assert_eq!(argument.fixed_size(), None);
    let ts = TsInstructions(&PROGRAM_MANIFEST).to_string();
    let rust = RsClientGen(&PROGRAM_MANIFEST).to_string();
    let python =
        hopper::hopper_schema::python_client::PyInstructions(&PROGRAM_MANIFEST).to_string();
    let go = hopper::hopper_schema::go_client::GoClientGen(&PROGRAM_MANIFEST).to_string();
    let c = hopper::hopper_schema::c_client::CClientGen(&PROGRAM_MANIFEST).to_string();
    let kotlin = hopper::hopper_schema::clientgen::KtInstructions(&PROGRAM_MANIFEST).to_string();
    use hopper::hopper_schema::codama::{CodamaJsonFromManifest, IdlJsonFromManifest};
    for projection in [
        CodamaJsonFromManifest(&PROGRAM_MANIFEST).to_string(),
        IdlJsonFromManifest(&PROGRAM_MANIFEST).to_string(),
    ] {
        for last in [254, 255] {
            assert!(projection.contains(&format!(
                "\"discriminatorBytes\": [1, 254, 0, 127, 31, 32, 128, {last}]"
            )));
        }
    }
    assert!(ts.contains("orders: readonly Uint8Array[]"));
    assert!(ts.contains("value.length !== 10"));
    assert!(ts.contains("bytes: Uint8Array"));
    assert!(rust.contains("orders: Vec<[u8; 10]>"));
    // A vector of integers, booleans or addresses is typed in every
    // client, spelled or behind an alias (`Quantities`). `Orders` is a
    // vector of a struct of the program's own, and stays bytes.
    assert_eq!(
        args("tally")
            .iter()
            .map(|arg| arg.canonical_type)
            .collect::<std::vec::Vec<_>>(),
        [
            "BoundedVec<u64,3>",
            "BoundedVec<i32,3>",
            "BoundedVec<bool,3>",
            "BoundedVec<Address,2>",
            "BoundedVec<u128,2>",
            "BoundedSlice<'_,WireU16,4>",
            "BoundedSlice<'_,i8,4>"
        ]
    );
    assert!(ts.contains(
        "  weights: readonly bigint[];\n  deltas: readonly number[];\n  flags: readonly boolean[];\n  members: readonly PublicKey[];\n  totals: readonly bigint[];\n  steps: readonly number[];\n  nudges: readonly number[];\n"
    ));
    assert!(rust.contains(
        "    pub weights: Vec<u64>,\n    pub deltas: Vec<i32>,\n    pub flags: Vec<bool>,\n    pub members: Vec<Pubkey>,\n    pub totals: Vec<u128>,\n    pub steps: Vec<u16>,\n    pub nudges: Vec<i8>,\n"
    ));
    assert!(rust.contains("    pub quantities: Vec<u16>,\n"));
    assert!(python.contains(
        "def build_tally(weights: list[int], deltas: list[int], flags: list[bool], members: list[bytes], totals: list[int], steps: list[int], nudges: list[int]) -> bytes:"
    ));
    assert!(go.contains(
        "\tWeights []uint64\n\tDeltas []int32\n\tFlags []bool\n\tMembers []Pubkey\n\tTotals [][16]byte\n\tSteps []uint16\n\tNudges []int8\n"
    ));
    assert!(c.contains("    const uint64_t *weights; /* weights_count elements, at most 3 */\n"));
    assert!(
        c.contains("    const HopperPubkey *members; /* members_count elements, at most 2 */\n")
    );
    assert!(c.contains("    const int8_t *nudges; /* nudges_count elements, at most 4 */\n"));
    assert!(kotlin.contains(
        "    val weights: List<ULong>,\n    val deltas: List<Int>,\n    val flags: List<Boolean>,\n    val members: List<PublicKey>,\n    val totals: List<ByteArray>,\n    val steps: List<UShort>,\n    val nudges: ByteArray\n"
    ));
    assert!(rust.contains("Result<Instruction, ClientError>"));
    assert!(rust.contains("offset != data.len()"));
    let aliases = args("aliases");
    assert_eq!(
        aliases
            .iter()
            .map(|arg| arg.size)
            .collect::<std::vec::Vec<_>>(),
        [10, 18, 2, 3]
    );
    assert_eq!(
        aliases[0].encoding,
        ArgEncoding::BoundedVec {
            max_len: 4,
            element_size: 2
        }
    );
    assert_eq!(
        aliases[1].encoding,
        ArgEncoding::BoundedString { max_len: 16 }
    );
    // A trailing `&[u8]` is published as the rest of the data, with no
    // size, and every client takes bytes for it. It used to be a fixed
    // argument of no bytes, which no client could send anything in.
    let attach = args("attach");
    assert_eq!(attach[1].canonical_type, "&[u8]");
    assert_eq!(attach[1].encoding, ArgEncoding::Rest);
    assert_eq!((attach[1].size, attach[1].fixed_size()), (0, None));
    assert!(ts.contains("  body: Uint8Array;"));
    assert!(ts.contains("  const data = new Uint8Array(1 + 2 + args.body.length);\n"));
    assert!(rust.contains("    pub body: Vec<u8>,\n"));
    assert!(python.contains("def build_attach(nonce: int, body: bytes) -> bytes:"));
    assert!(go.contains("\tNonce uint16\n\tBody []byte\n"));
    assert!(go.contains("\tdata := make([]byte, 3 + len(args.Body))\n"));
    assert!(c.contains("    const uint8_t *body; /* body_len bytes, the rest of the instruction data */\n    size_t body_len;\n"));
    assert!(c.contains("    const size_t need = 3u + args->body_len;\n"));
    assert!(kotlin.contains("    val nonce: UShort,\n    val body: ByteArray\n"));
    assert!(kotlin.contains("    val data = ByteArray(3 + args.body.size)\n"));
    for projection in [
        CodamaJsonFromManifest(&PROGRAM_MANIFEST).to_string(),
        IdlJsonFromManifest(&PROGRAM_MANIFEST).to_string(),
    ] {
        assert!(
            projection.contains(
                "{ \"name\": \"body\", \"type\": \"&[u8]\", \"size\": 0, \"encoding\": \"rest\" }"
            ),
            "{projection}"
        );
    }
    // A vector of one-byte elements is a byte string in every client.
    assert!(rust.contains("bytes: Vec<u8>"));
    assert!(python.contains("def build_bytes(bytes: bytes, note: str)"));
    // Go, C and Kotlin build the three instructions with a vector or a
    // string. They used to refuse them.
    assert!(!go.contains("bounded instruction arguments require"));
    assert!(!c.contains("return HOPPER_CLIENT_UNSUPPORTED_ENCODING;"));
    assert!(!kotlin.contains("UnsupportedOperationException"));
    assert!(go.contains("\tOrders [][10]byte\n"));
    assert!(go.contains("\tBytes []byte\n\tNote string\n"));
    assert!(go.contains("\tdata := make([]byte, 5 + len(args.Orders)*10)\n"));
    assert!(c.contains(
        "    const uint8_t *orders; /* orders_count elements of 10 bytes, at most 4 */\n    size_t orders_count;\n"
    ));
    assert!(c.contains("    const size_t need = 5u + args->orders_count * 10u;\n"));
    assert!(c.contains("    const char *note; /* UTF-8, note_len bytes, at most 16 */\n"));
    assert!(kotlin.contains("    val orders: List<ByteArray>,\n"));
    assert!(kotlin.contains("    val bytes: ByteArray,\n    val note: String\n"));
    assert!(kotlin.contains("    val data = ByteArray(5 + args.orders.size * 10)\n"));
    assert!(go.contains("const FixedNonceDataLen = 10"));
    assert!(c.contains("#define HOPPER_FIXED_NONCE_DATA_LEN 10u"));
    assert!(kotlin.contains("val data = ByteArray(10)"));
    for (i, byte) in [1, 254, 0, 127, 31, 32, 128, 254].iter().enumerate() {
        assert!(go.contains(&format!("data[{i}] = {byte}\n")));
        assert!(c.contains(&format!("out[{i}] = {byte}u;")));
        assert!(kotlin.contains(&format!("data[{i}] = {byte}.toByte()")));
    }
    if let Ok(output) = std::env::var("HOPPER_SLICE_CLIENT_OUT") {
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(std::path::Path::new(&output).join("instructions.ts"), ts).unwrap();
        std::fs::write(std::path::Path::new(&output).join("client.rs"), rust).unwrap();
        std::fs::write(
            std::path::Path::new(&output).join("instructions.py"),
            python,
        )
        .unwrap();
        std::fs::write(std::path::Path::new(&output).join("client.go"), go).unwrap();
        std::fs::write(std::path::Path::new(&output).join("client.h"), c).unwrap();
        std::fs::write(
            std::path::Path::new(&output).join("instructions.kt"),
            kotlin,
        )
        .unwrap();
    }
}

/// The handler gets every byte after the fixed argument, whatever their
/// number, and none of them is a count.
#[test]
fn the_rest_of_the_data_reaches_the_handler() {
    let program = Address::new([9; 32]);
    let signer = AccountFixture::new(Address::new([8; 32]), Address::new([0; 32]), 1, 0).signer();
    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    let run = |data: &[u8]| {
        HopperSvm::new()
            .process_instruction(program, data, std::slice::from_ref(&signer), drive)
            .program_result
    };
    assert_eq!(run(&[3, 1, 2, 9, 0, 255]), Ok(()));
    // An empty body and a longer one both decode. The handler is what
    // refuses them, with its own error.
    assert_eq!(run(&[3, 1, 2]), Err(ProgramError::Custom(7003)));
    assert_eq!(
        run(&[3, 1, 2, 9, 0, 255, 0]),
        Err(ProgramError::Custom(7003))
    );
    // The fixed argument before it still has to be whole.
    assert_eq!(run(&[3, 1]), Err(ProgramError::InvalidInstructionData));
}

/// The handler reads each element as its type from the bytes a client
/// sends for it, and refuses the same bytes cut short, a boolean that is
/// neither 0 nor 1 and a count past its bound.
#[test]
fn spelled_vector_elements_reach_the_handler() {
    let program = Address::new([9; 32]);
    let signer = AccountFixture::new(Address::new([8; 32]), Address::new([0; 32]), 1, 0).signer();
    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    let run = |data: &[u8]| {
        HopperSvm::new()
            .process_instruction(program, data, std::slice::from_ref(&signer), drive)
            .program_result
    };
    let valid = tally_payload();
    assert_eq!(valid.len(), 128);
    assert_eq!(run(&valid), Ok(()));
    for end in 0..valid.len() {
        assert_eq!(
            run(&valid[..end]),
            Err(ProgramError::InvalidInstructionData)
        );
    }
    // The flags start at byte 31: the tag, 18 bytes of weights, 10 of
    // deltas and their own count.
    assert_eq!(valid[29..34], [3, 0, 1, 0, 1]);
    let mut flag = valid.clone();
    flag[32] = 2;
    assert_eq!(run(&flag), Err(ProgramError::InvalidInstructionData));
    // Another value is the handler's to refuse.
    let mut weight = valid.clone();
    weight[3] = 2;
    assert_eq!(run(&weight), Err(ProgramError::Custom(7004)));
    // Four weights where three is the bound.
    let mut crowded = vec![4, 4, 0];
    crowded.extend_from_slice(&[0; 32]);
    crowded.extend_from_slice(&valid[19..]);
    assert_eq!(run(&crowded), Err(ProgramError::InvalidInstructionData));
}

#[test]
fn aliased_owned_arguments_follow_the_same_dispatch_contract() {
    let program = Address::new([9; 32]);
    let signer = AccountFixture::new(Address::new([8; 32]), Address::new([0; 32]), 1, 0).signer();
    let input = [2, 2, 0, 7, 0, 11, 0, 2, 0, 0xc3, 0xa9, 1, 2, 1, 2, 3];
    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    assert_eq!(
        HopperSvm::new()
            .process_instruction(program, &input, std::slice::from_ref(&signer), drive)
            .program_result,
        Ok(())
    );
    for end in 0..input.len() {
        assert_eq!(
            HopperSvm::new()
                .process_instruction(program, &input[..end], std::slice::from_ref(&signer), drive)
                .program_result,
            Err(ProgramError::InvalidInstructionData)
        );
    }
    let mut invalid_utf8 = input;
    invalid_utf8[9] = 0xff;
    let mut unsigned = signer;
    unsigned.is_signer = false;
    assert_eq!(
        HopperSvm::new()
            .process_instruction(program, &invalid_utf8, &[unsigned], drive)
            .program_result,
        Err(ProgramError::InvalidInstructionData)
    );
}

/// An address seeded by an integer argument is one the generated clients
/// derive. The program accepts the pair of addresses pinned here and no
/// other, and `scripts/test-borrowed-slice-clients.py` requires the same
/// two from the Rust and Kotlin builders.
#[test]
fn addresses_seeded_by_integer_arguments_are_derived_by_the_clients() {
    let program = Address::new([9; 32]);
    let authority = Address::new([8; 32]);
    let (shelf, serial, tilt, mass, grade) = SHELVED;
    let find = |seeds: &[&[u8]]| {
        hopper::hopper_runtime::pda::try_find_program_address(seeds, &program)
            .unwrap()
            .0
    };
    let leaf = find(&[
        b"leaf",
        authority.as_array(),
        &shelf.to_le_bytes(),
        &serial.to_be_bytes(),
    ]);
    let tray = find(&[
        leaf.as_array(),
        &tilt.to_le_bytes(),
        &mass.to_be_bytes(),
        &grade.to_le_bytes(),
    ]);
    assert_eq!(base58(leaf.as_array()), LEAF, "leaf");
    assert_eq!(base58(tray.as_array()), TRAY, "tray");
    // The ticket the client checks have always pinned, printed the same way.
    let ticket = find(&[b"ticket", authority.as_array()]);
    assert_eq!(
        base58(ticket.as_array()),
        "F4LuPk6qNxetWSjwpqmr6KXhNjqxTHDj15JMHGGo58gv"
    );

    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    let run = |data: &[u8], leaf: Address, tray: Address| {
        let signer = AccountFixture::new(authority, Address::new([0; 32]), 1_000_000, 0).signer();
        let plain = |address| AccountFixture::new(address, Address::new([0; 32]), 1, 0);
        HopperSvm::new()
            .process_instruction(program, data, &[signer, plain(leaf), plain(tray)], drive)
            .program_result
    };
    let valid = shelve_payload();
    assert_eq!(valid.len(), 32);
    assert_eq!(run(&valid, leaf, tray), Ok(()));
    // Either address anywhere else is refused, and so is the pair swapped.
    let elsewhere = Address::new([4; 32]);
    assert_eq!(
        run(&valid, elsewhere, tray),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(&valid, leaf, elsewhere),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(run(&valid, tray, leaf), Err(ProgramError::InvalidSeeds));
    // The seeds are the arguments: another shelf is another leaf, and the
    // leaf that was right for 513 is refused for 514.
    let mut moved = valid.clone();
    moved[1] = 2;
    assert_eq!(run(&moved, leaf, tray), Err(ProgramError::InvalidSeeds));
    let other_leaf = find(&[
        b"leaf",
        authority.as_array(),
        &514u16.to_le_bytes(),
        &serial.to_be_bytes(),
    ]);
    let other_tray = find(&[
        other_leaf.as_array(),
        &tilt.to_le_bytes(),
        &mass.to_be_bytes(),
        &grade.to_le_bytes(),
    ]);
    // Derived for the call that was sent, so the context lets it through
    // and the handler turns down the shelf.
    assert_eq!(
        run(&moved, other_leaf, other_tray),
        Err(ProgramError::Custom(7005))
    );
    // A seed is the bytes in the order the program wrote them. The serial
    // little-endian is another address.
    let wrong_end = find(&[
        b"leaf",
        authority.as_array(),
        &shelf.to_le_bytes(),
        &serial.to_le_bytes(),
    ]);
    assert_ne!(wrong_end, leaf);
    assert_eq!(
        run(&valid, wrong_end, tray),
        Err(ProgramError::InvalidSeeds)
    );
    for end in 0..valid.len() {
        assert_eq!(
            run(&valid[..end], leaf, tray),
            Err(ProgramError::InvalidInstructionData),
            "{end}"
        );
    }

    // What the manifest carries: the seeds as the context spells them.
    let ix = PROGRAM_MANIFEST
        .instructions
        .iter()
        .find(|ix| ix.name == "shelve")
        .unwrap();
    let seed_text = |name: &str| {
        ix.accounts
            .iter()
            .find(|account| account.name == name)
            .unwrap()
            .seeds
    };
    use hopper::hopper_schema::{classify_seed, seed_is_big_endian, SeedPart};
    assert_eq!(
        seed_text("leaf")
            .iter()
            .map(|seed| (classify_seed(seed), seed_is_big_endian(seed)))
            .collect::<std::vec::Vec<_>>(),
        [
            (SeedPart::Literal("leaf"), false),
            (SeedPart::Account("authority"), false),
            (SeedPart::Arg("shelf"), false),
            (SeedPart::Arg("serial"), true),
        ],
        "{:?}",
        seed_text("leaf")
    );
    assert_eq!(
        seed_text("tray")
            .iter()
            .map(|seed| (classify_seed(seed), seed_is_big_endian(seed)))
            .collect::<std::vec::Vec<_>>(),
        [
            (SeedPart::Account("leaf"), false),
            (SeedPart::Arg("tilt"), false),
            (SeedPart::Arg("mass"), true),
            (SeedPart::Arg("grade"), false),
        ],
        "{:?}",
        seed_text("tray")
    );

    // The Rust builder derives both and asks the caller for the signer.
    let rust = hopper::hopper_schema::rust_client::RsClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        rust.contains("pub struct ShelveAccounts {\n    pub authority: Pubkey,\n}\n"),
        "{rust}"
    );
    assert!(
        rust.contains(
            "&[&b\"leaf\"[..], accounts.authority.as_ref(), \
             &args.shelf.to_le_bytes()[..], &args.serial.to_be_bytes()[..]],"
        ),
        "{rust}"
    );
    assert!(
        rust.contains(
            "&[leaf.as_ref(), &args.tilt.to_le_bytes()[..], \
             &args.mass.to_be_bytes()[..], &args.grade.to_le_bytes()[..]],"
        ),
        "{rust}"
    );
    // So does the Kotlin builder.
    let kotlin = hopper::hopper_schema::clientgen::KtInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        kotlin.contains("data class ShelveAccounts(\n    val authority: PublicKey,\n)\n"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains(
            "PublicKey(ByteBuffer.allocate(8).order(ByteOrder.BIG_ENDIAN)\
             .putLong(args.serial.toLong()).array())"
        ),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("PublicKey(args.mass.reversedArray()),"),
        "{kotlin}"
    );
    // Python and C find both and say what they find them from. Go carries
    // no derivation and says what to derive.
    let python =
        hopper::hopper_schema::python_client::PyInstructions(&PROGRAM_MANIFEST).to_string();
    let go = hopper::hopper_schema::go_client::GoClientGen(&PROGRAM_MANIFEST).to_string();
    let c = hopper::hopper_schema::c_client::CClientGen(&PROGRAM_MANIFEST).to_string();
    for plan in [&python, &go, &c] {
        assert!(
            plan.contains(
                "PDA leaf: literal \"leaf\", account authority, \
                 arg shelf as u16 little-endian, arg serial as u64 big-endian"
            ),
            "{plan}"
        );
        assert!(
            plan.contains(
                "PDA tray: account leaf, arg tilt as i32 little-endian, \
                 arg mass as u128 big-endian, arg grade as u8 little-endian"
            ),
            "{plan}"
        );
    }
    // The C header has a function for each and one that fills both in,
    // the leaf before the tray it seeds.
    assert!(
        c.contains(
            "static inline HopperClientError hopper_shelve_find_leaf(\
             const HopperShelveAccounts *accounts, const HopperShelveArgs *args, \
             const HopperPubkey *program_id, HopperPubkey *out, uint8_t *bump) {\n"
        ),
        "{c}"
    );
    assert!(
        c.contains(
            "    found = hopper_shelve_find_leaf(accounts, args, program_id, &accounts->leaf, NULL);\n    \
             if (found != HOPPER_CLIENT_OK) return found;\n    \
             found = hopper_shelve_find_tray(accounts, args, program_id, &accounts->tray, NULL);\n"
        ),
        "{c}"
    );
    assert!(
        c.contains(
            "static inline size_t hopper_shelve_account_metas(\
             const HopperShelveAccounts *accounts, \
             HopperAccountMeta out[HOPPER_SHELVE_ACCOUNT_COUNT]) {\n"
        ),
        "{c}"
    );
    // The TypeScript builder takes both from its caller. The SDK above it
    // derives them from the address recipes.
    let ts = hopper::hopper_schema::clientgen::TsInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        ts.contains(
            "export interface ShelveAccounts {\n  authority: PublicKey;\n  \
             leaf: PublicKey;\n  tray: PublicKey;\n}\n"
        ),
        "{ts}"
    );
    let mut recipes = std::vec::Vec::new();
    batches::__hopper_visit_address_recipes(&mut |instruction, recipe| {
        if instruction == "shelve" {
            recipes.push(recipe.to_owned());
        }
    });
    assert_eq!(recipes.len(), 2, "{recipes:?}");
    assert!(
        recipes[0].contains("{\"argument\":1,\"endian\":\"be\",\"type\":\"u64\"}")
            || recipes[0].contains("{\"argument\":1,\"type\":\"u64\",\"endian\":\"be\"}"),
        "{recipes:?}"
    );
}

/// A seed can name an argument that is an address. No client derives that
/// account: the manifest's seed text reads as an account, and the
/// instruction has no account of that name. Each builder takes it from the
/// caller. `scripts/test-borrowed-slice-clients.py` compiles the Rust and
/// Kotlin clients with this instruction in them.
#[test]
fn a_seed_that_names_an_argument_leaves_the_account_to_the_caller() {
    let program = Address::new([9; 32]);
    let authority = Address::new([8; 32]);
    let owner = [7u8; 32];
    let (stub, _) =
        hopper::hopper_runtime::pda::try_find_program_address(&[b"stub", &owner], &program)
            .unwrap();
    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    let run = |data: &[u8], stub: Address| {
        let signer = AccountFixture::new(authority, Address::new([0; 32]), 1_000_000, 0).signer();
        let stub = AccountFixture::new(stub, Address::new([0; 32]), 1, 0);
        HopperSvm::new()
            .process_instruction(program, data, &[signer, stub], drive)
            .program_result
    };
    let valid = [&[6][..], &owner].concat();
    assert_eq!(run(&valid, stub), Ok(()));
    assert_eq!(
        run(&valid, Address::new([4; 32])),
        Err(ProgramError::InvalidSeeds)
    );
    // The stub of another owner is that owner's, and the handler says no.
    let other = [&[6][..], &[5u8; 32]].concat();
    assert_eq!(run(&other, stub), Err(ProgramError::InvalidSeeds));

    let ix = PROGRAM_MANIFEST
        .instructions
        .iter()
        .find(|ix| ix.name == "claim")
        .unwrap();
    use hopper::hopper_schema::{classify_seed, SeedPart};
    assert_eq!(
        ix.accounts[1]
            .seeds
            .iter()
            .map(|seed| classify_seed(seed))
            .collect::<std::vec::Vec<_>>(),
        [SeedPart::Literal("stub"), SeedPart::Account("owner")],
        "{:?}",
        ix.accounts[1].seeds
    );
    assert!(ix.accounts.iter().all(|account| account.name != "owner"));

    let rust = hopper::hopper_schema::rust_client::RsClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        rust.contains(
            "pub struct ClaimAccounts {\n    pub authority: Pubkey,\n    pub stub: Pubkey,\n}\n"
        ),
        "{rust}"
    );
    assert!(!rust.contains("let (stub, _)"), "{rust}");
    assert!(!rust.contains("accounts.owner"), "{rust}");
    let kotlin = hopper::hopper_schema::clientgen::KtInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        kotlin.contains(
            "data class ClaimAccounts(\n    val authority: PublicKey,\n    val stub: PublicKey\n)\n"
        ),
        "{kotlin}"
    );
    assert!(!kotlin.contains("accounts.owner"), "{kotlin}");
    let ts = hopper::hopper_schema::clientgen::TsInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        ts.contains(
            "export interface ClaimAccounts {\n  authority: PublicKey;\n  stub: PublicKey;\n}\n"
        ),
        "{ts}"
    );
    assert!(!ts.contains("accounts.owner"), "{ts}");
    // Nothing to print for a host either.
    for plan in [
        hopper::hopper_schema::python_client::PyInstructions(&PROGRAM_MANIFEST).to_string(),
        hopper::hopper_schema::go_client::GoClientGen(&PROGRAM_MANIFEST).to_string(),
        hopper::hopper_schema::c_client::CClientGen(&PROGRAM_MANIFEST).to_string(),
    ] {
        assert!(!plan.contains("PDA stub"), "{plan}");
    }
}

/// A type alias hides nothing from a client. The manifest keeps the
/// handler's spelling and carries, beside it, what each argument resolves
/// to, read from the argument's type. The program accepts the one call
/// pinned here, and `scripts/test-borrowed-slice-clients.py` requires its
/// bytes, and its folder, from the generated clients.
#[test]
fn arguments_behind_type_aliases_are_typed_in_every_client() {
    use hopper::hopper_schema::{ArgDescriptor, ArgKind, InstructionDescriptor, Scalar};
    let program = Address::new([9; 32]);
    let authority = Address::new([8; 32]);
    let find = |page: u32| {
        hopper::hopper_runtime::pda::try_find_program_address(
            &[b"folder", &page.to_be_bytes()],
            &program,
        )
        .unwrap()
        .0
    };
    let folder = find(FILED_PAGE);
    assert_eq!(base58(folder.as_array()), FOLDER, "folder");

    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        batches::process_instruction(&mut Context::new(id, accounts, data))
    }
    let run = |data: &[u8], folder: Address| {
        let signer = AccountFixture::new(authority, Address::new([0; 32]), 1_000_000, 0).signer();
        let folder = AccountFixture::new(folder, Address::new([0; 32]), 1, 0);
        HopperSvm::new()
            .process_instruction(program, data, &[signer, folder], drive)
            .program_result
    };
    let valid = file_payload();
    assert_eq!(valid.len(), 76);
    assert_eq!(run(&valid, folder), Ok(()));
    assert_eq!(
        run(&valid, Address::new([4; 32])),
        Err(ProgramError::InvalidSeeds)
    );
    // The page is the seed: the next page has another folder, and the
    // handler turns the page down once the context has let it through.
    let mut moved = valid.clone();
    moved[1] = 5;
    assert_eq!(run(&moved, folder), Err(ProgramError::InvalidSeeds));
    assert_eq!(
        run(&moved, find(FILED_PAGE + 1)),
        Err(ProgramError::Custom(7007))
    );
    // Every other argument is read as what its alias is. One bit of the
    // boolean, the signed integer, the present value, the absent value's
    // tag and an element of each vector is another call, and the handler
    // turns each one down.
    for at in [37, 38, 47, 55, 62, 68] {
        let mut other = valid.clone();
        other[at] ^= 1;
        assert_eq!(run(&other, folder), Err(ProgramError::Custom(7007)), "{at}");
    }
    // A boolean is 0 or 1, and an absent value is zeros.
    for (at, byte) in [(37, 2), (46, 2), (56, 1)] {
        let mut other = valid.clone();
        other[at] = byte;
        assert_eq!(
            run(&other, folder),
            Err(ProgramError::InvalidInstructionData),
            "{at}"
        );
    }
    for end in 0..valid.len() {
        assert_eq!(
            run(&valid[..end], folder),
            Err(ProgramError::InvalidInstructionData),
            "{end}"
        );
    }

    // The manifest: the handler's spelling, and the kind beside it.
    let ix = PROGRAM_MANIFEST
        .instructions
        .iter()
        .find(|ix| ix.name == "file")
        .unwrap();
    assert_eq!(
        ix.args
            .iter()
            .map(|arg| (arg.canonical_type, arg.kind))
            .collect::<std::vec::Vec<_>>(),
        [
            ("Page", ArgKind::Scalar(Scalar::U32)),
            ("Keeper", ArgKind::Scalar(Scalar::Address)),
            ("Sealed", ArgKind::Scalar(Scalar::Bool)),
            ("Shift", ArgKind::Scalar(Scalar::I64)),
            ("Cap", ArgKind::Optional(Scalar::U64)),
            ("Option<Page>", ArgKind::Optional(Scalar::U32)),
            ("Marks<'_>", ArgKind::Scalar(Scalar::U16)),
            ("Pages", ArgKind::Scalar(Scalar::U32)),
        ]
    );
    assert_eq!(
        ix.args
            .iter()
            .map(|arg| (
                arg.value_type(),
                arg.optional_value_type(),
                arg.element_type()
            ))
            .collect::<std::vec::Vec<_>>(),
        [
            ("u32", None, None),
            ("Address", None, None),
            ("bool", None, None),
            ("i64", None, None),
            ("Cap", Some("u64"), None),
            ("Option<Page>", Some("u32"), None),
            ("Marks<'_>", None, Some("u16")),
            ("Pages", None, Some("u32")),
        ]
    );
    // A type that declares nothing keeps its spelling: a string, three
    // bytes, a struct of the program's own, the rest of the data.
    let kinds = |name: &str| {
        PROGRAM_MANIFEST
            .instructions
            .iter()
            .find(|ix| ix.name == name)
            .unwrap()
            .args
            .iter()
            .map(|arg| arg.kind)
            .collect::<std::vec::Vec<_>>()
    };
    assert_eq!(
        kinds("aliases"),
        [
            ArgKind::Scalar(Scalar::U16),
            ArgKind::Undeclared,
            ArgKind::Scalar(Scalar::U16),
            ArgKind::Undeclared
        ]
    );
    assert_eq!(
        kinds("submit"),
        [ArgKind::Undeclared, ArgKind::Scalar(Scalar::U16)]
    );
    assert_eq!(
        kinds("attach"),
        [ArgKind::Scalar(Scalar::U16), ArgKind::Undeclared]
    );

    use hopper::hopper_schema::codama::{CodamaJsonFromManifest, IdlJsonFromManifest};
    for projection in [
        CodamaJsonFromManifest(&PROGRAM_MANIFEST).to_string(),
        IdlJsonFromManifest(&PROGRAM_MANIFEST).to_string(),
    ] {
        for row in [
            "{ \"name\": \"page\", \"type\": \"Page\", \"size\": 4, \"encoding\": \"fixed\", \"resolved\": \"u32\" }",
            "{ \"name\": \"keeper\", \"type\": \"Keeper\", \"size\": 32, \"encoding\": \"fixed\", \"resolved\": \"Address\" }",
            "{ \"name\": \"cap\", \"type\": \"Cap\", \"size\": 9, \"encoding\": \"fixed\", \"resolved\": \"Option<u64>\" }",
            "{ \"name\": \"since\", \"type\": \"Option<Page>\", \"size\": 5, \"encoding\": \"fixed\", \"resolved\": \"Option<u32>\" }",
            "{ \"name\": \"marks\", \"type\": \"Marks<'_>\", \"size\": 8, \"encoding\": \"boundedVec\", \"maxLen\": 3, \"elementSize\": 2, \"resolved\": \"BoundedVec<u16,3>\" }",
            "{ \"name\": \"salt\", \"type\": \"Salt\", \"size\": 3, \"encoding\": \"fixed\" }",
            // A spelling that says it already carries no second copy. A
            // program with no alias writes the manifest it wrote before.
            "{ \"name\": \"shelf\", \"type\": \"u16\", \"size\": 2, \"encoding\": \"fixed\" }",
            "{ \"name\": \"owner\", \"type\": \"Address\", \"size\": 32, \"encoding\": \"fixed\" }",
            "{ \"name\": \"steps\", \"type\": \"BoundedSlice<'_,WireU16,4>\", \"size\": 10, \"encoding\": \"boundedVec\", \"maxLen\": 4, \"elementSize\": 2 }",
        ] {
            assert!(projection.contains(row), "{row}\n{projection}");
        }
    }

    let rust = hopper::hopper_schema::rust_client::RsClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        rust.contains(
            "pub struct FileArgs {\n    pub page: u32,\n    pub keeper: Pubkey,\n    \
             pub sealed: bool,\n    pub shift: i64,\n    pub cap: Option<u64>,\n    \
             pub since: Option<u32>,\n    pub marks: Vec<u16>,\n    pub pages: Vec<u32>,\n}\n"
        ),
        "{rust}"
    );
    // The folder is derived from the page, so the caller passes the signer.
    assert!(
        rust.contains("pub struct FileAccounts {\n    pub authority: Pubkey,\n}\n"),
        "{rust}"
    );
    assert!(
        rust.contains("&[&b\"folder\"[..], &args.page.to_be_bytes()[..]],"),
        "{rust}"
    );
    assert!(
        rust.contains(
            "pub struct AliasesArgs {\n    pub quantities: Vec<u16>,\n    pub label: String,\n    \
             pub nonce: u16,\n    pub salt: [u8; 3],\n}\n"
        ),
        "{rust}"
    );
    let ts = hopper::hopper_schema::clientgen::TsInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        ts.contains(
            "export interface FileArgs {\n  page: number;\n  keeper: PublicKey;\n  \
             sealed: boolean;\n  shift: bigint;\n  cap: bigint | null;\n  \
             since: number | null;\n  marks: readonly number[];\n  pages: readonly number[];\n}\n"
        ),
        "{ts}"
    );
    let kotlin = hopper::hopper_schema::clientgen::KtInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        kotlin.contains(
            "data class FileArgs(\n    val page: UInt,\n    val keeper: PublicKey,\n    \
             val sealed: Boolean,\n    val shift: Long,\n    val cap: ULong?,\n    \
             val since: UInt?,\n    val marks: List<UShort>,\n    val pages: List<UInt>\n)\n"
        ),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("data class FileAccounts(\n    val authority: PublicKey,\n)\n"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains(
            "PublicKey(ByteBuffer.allocate(4).order(ByteOrder.BIG_ENDIAN)\
             .putInt(args.page.toInt()).array())"
        ),
        "{kotlin}"
    );
    let python =
        hopper::hopper_schema::python_client::PyInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        python.contains(
            "def build_file(page: int, keeper: bytes, sealed: bool, shift: int, \
             cap: \"int | None\", since: \"int | None\", marks: list[int], pages: list[int]) -> bytes:"
        ),
        "{python}"
    );
    let go = hopper::hopper_schema::go_client::GoClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        go.contains(
            "\tPage uint32\n\tKeeper Pubkey\n\tSealed bool\n\tShift int64\n\tCap *uint64\n\t\
             Since *uint32\n\tMarks []uint16\n\tPages []uint32\n"
        ),
        "{go}"
    );
    let c = hopper::hopper_schema::c_client::CClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        c.contains(
            "    uint32_t page;\n    HopperPubkey keeper;\n    bool sealed;\n    int64_t shift;\n"
        ),
        "{c}"
    );
    assert!(
        c.contains("    const uint16_t *marks; /* marks_count elements, at most 3 */\n"),
        "{c}"
    );
    for plan in [&python, &go, &c] {
        assert!(
            plan.contains("PDA folder: literal \"folder\", arg page as u32 big-endian"),
            "{plan}"
        );
    }

    // The TypeScript SDK and the Kit client derive from the address
    // recipes. The context wrote the page's type as an alias, and the
    // export named the integer.
    let mut recipes = std::vec::Vec::new();
    batches::__hopper_visit_address_recipes(&mut |instruction, recipe| {
        if instruction == "file" {
            recipes.push(recipe.to_owned());
        }
    });
    assert_eq!(recipes.len(), 1, "{recipes:?}");
    assert!(
        recipes[0].contains("{\"argument\":0,\"endian\":\"be\",\"type\":\"u32\"}"),
        "{recipes:?}"
    );

    // The same instruction as a manifest written before the kind existed
    // describes it: the spelling alone. Every alias is bytes, and the
    // folder is one more account for the caller to find.
    let spelled: &'static [ArgDescriptor] = std::boxed::Box::leak(
        ix.args
            .iter()
            .map(|arg| ArgDescriptor {
                kind: ArgKind::Undeclared,
                ..*arg
            })
            .collect::<std::vec::Vec<_>>()
            .into_boxed_slice(),
    );
    let before: &'static [InstructionDescriptor] =
        std::boxed::Box::leak(std::boxed::Box::new([InstructionDescriptor {
            args: spelled,
            ..*ix
        }]));
    let before = hopper::hopper_schema::ProgramManifest {
        instructions: before,
        ..PROGRAM_MANIFEST
    };
    let rust = hopper::hopper_schema::rust_client::RsClientGen(&before).to_string();
    assert!(
        rust.contains(
            "pub struct FileArgs {\n    pub page: [u8; 4],\n    pub keeper: [u8; 32],\n    \
             pub sealed: [u8; 1],\n    pub shift: [u8; 8],\n    pub cap: [u8; 9],\n    \
             pub since: Option<[u8; 4]>,\n    pub marks: Vec<[u8; 2]>,\n    pub pages: Vec<[u8; 4]>,\n}\n"
        ),
        "{rust}"
    );
    assert!(
        rust.contains(
            "pub struct FileAccounts {\n    pub authority: Pubkey,\n    pub folder: Pubkey,\n}\n"
        ),
        "{rust}"
    );
}

/// The folder of the `file` call, under the same program.
const FOLDER: &str = "FoTV9TAqL5shCjqMshp5jsVEdCqPcLctnJfKCGHL6Wft";

/// An address the way every client prints one.
fn base58(bytes: &[u8; 32]) -> std::string::String {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    // The digits, least significant first.
    let mut digits: std::vec::Vec<u8> = std::vec::Vec::new();
    for &byte in bytes {
        let mut carry = u32::from(byte);
        for digit in digits.iter_mut() {
            carry += u32::from(*digit) << 8;
            *digit = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let zeros = bytes.iter().take_while(|&&byte| byte == 0).count();
    core::iter::repeat_n('1', zeros)
        .chain(
            digits
                .iter()
                .rev()
                .map(|&digit| char::from(ALPHABET[usize::from(digit)])),
        )
        .collect()
}

/// The two addresses of the `shelve` call, under the program and authority
/// every check of this fixture uses.
const LEAF: &str = "3N57yy7wTA8ZcwsEGvx2jAHxveVzWUGwkzccJZ8rCs8n";
const TRAY: &str = "Gu3QvPSFsryc5tYu5GXpgsnR9Pzmdmo2C8YM4En1w636";
