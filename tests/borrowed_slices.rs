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
}

hopper::program_manifest! { program = batches }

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
    // A vector that spells its element is typed in every client. An alias
    // (`Orders`, `Quantities`) hides the element, so those stay bytes.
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
    assert!(rust.contains("    pub quantities: Vec<[u8; 2]>,\n"));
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
