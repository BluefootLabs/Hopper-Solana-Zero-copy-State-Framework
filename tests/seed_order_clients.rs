#![cfg(feature = "proc-macros")]

//! A seed that names an account declared after it.
//!
//! A chain of beacons along a coast. The watch at a station lights a
//! flare. The flare is at an address its beacon gives it, the beacon at
//! an address the station and the beacon's number give it, and the night
//! log has a page for the flare. The context names what the handler looks
//! at first: the log, then the flare, then the beacon.
//!
//! A program reads every account before it checks a seed, so the order
//! the fields are declared in does not matter to it. It does matter to a
//! builder that finds the three addresses: the beacon has to be found
//! before the flare, and the flare before the log.

use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// A station on the coast.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 87, version = 1)]
pub struct Station {
    /// Who keeps watch there.
    pub watch: Address,
    /// The number of the last beacon lit.
    pub lit: WireU32,
    /// How many flares the station has lit.
    pub count: WireU32,
}

#[derive(Accounts)]
#[instruction(number: u16)]
pub struct Light<'info> {
    /// Whoever keeps watch.
    pub watch: Signer<'info>,
    #[account(mut, has_one = watch)]
    pub station: StateMut<'info, Station>,
    /// The page of the night log the flare goes on.
    #[account(seeds = [b"log", flare], bump)]
    pub log: UncheckedAccount<'info>,
    /// The flare, at an address its beacon gives it.
    #[account(seeds = [b"flare", beacon], bump)]
    pub flare: UncheckedAccount<'info>,
    /// The beacon with this number at this station.
    #[account(seeds = [b"beacon", station, &number.to_be_bytes()], bump)]
    pub beacon: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
pub mod coast {
    use super::*;

    /// Light the flare of one beacon.
    #[instruction(0, ctx_args = 1)]
    pub fn light(ctx: Ctx<Light>, number: u16) -> ProgramResult {
        let station = &mut ctx.accounts.station;
        let count = station.count.get();
        station.count.set(count + 1);
        station.lit.set(u32::from(number));
        Ok(())
    }
}

hopper::program_manifest! {
    program = coast,
    name = "coast",
    version = "0.1.0",
    layouts = [Station],
}

const PROGRAM: Address = Address::new_from_array([11; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const WATCH: Address = Address::new_from_array([1; 32]);
const STATION: Address = Address::new_from_array([0x50; 32]);
const BODY: usize = HEADER_LEN;
const NUMBER: u16 = 0x0207;

fn beacon() -> Address {
    LightKeys::find_beacon(&PROGRAM, &STATION, NUMBER).0
}

fn flare() -> Address {
    LightKeys::find_flare(&PROGRAM, &beacon()).0
}

fn log_page() -> Address {
    LightKeys::find_log(&PROGRAM, &flare()).0
}

fn shore() -> std::vec::Vec<AccountFixture> {
    let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
    let mut data = vec![0u8; Station::LEN];
    write_header(
        &mut data,
        Station::DISC,
        Station::VERSION,
        &Station::LAYOUT_ID,
    )
    .unwrap();
    data[BODY..BODY + 32].copy_from_slice(WATCH.as_array());
    vec![
        plain(PROGRAM),
        plain(WATCH),
        plain(beacon()),
        plain(flare()),
        plain(log_page()),
        // A page that belongs to no flare.
        plain(STRAY),
        AccountFixture::with_data(STATION, PROGRAM, 1_000_000, data),
    ]
}

const STRAY: Address = Address::new_from_array([0x66; 32]);

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    coast::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn run<const A: usize, const D: usize>(instruction: &Built<A, D>) -> hopper_svm::ProcessResult {
    HopperSvm::new().process_built(instruction, &shore(), drive)
}

/// The program's own builder, with the log page given.
fn light(log: Address) -> Built<5, 3> {
    let keys = LightKeys {
        watch: WATCH,
        station: STATION,
        log,
        flare: flare(),
        beacon: beacon(),
    };
    coast::ix::light(&PROGRAM, keys, NUMBER)
}

/// The program checks the log against the flare and the flare against
/// the beacon, though each is declared before the one that seeds it.
#[test]
fn the_program_takes_a_seed_declared_after_the_account_it_seeds() {
    let result = run(&light(log_page()));
    assert_eq!(result.program_result, Ok(()), "{result:?}");
    let station = result
        .resulting_accounts
        .iter()
        .find(|account| account.address == STATION)
        .expect("the station was passed");
    assert_eq!(
        station.data[BODY + 32..BODY + 36],
        u32::from(NUMBER).to_le_bytes()
    );

    let wrong = run(&light(STRAY));
    assert!(wrong.program_result.is_err(), "{wrong:?}");
}

/// A caller that builds from the manifest passes the watch and the
/// station, and the other three are found in the order the seeds need.
#[test]
fn a_builder_working_from_the_manifest_finds_the_three() {
    use hopper_sdk::builder::InstructionBuilder;

    const NUMBER_BYTES: [u8; 2] = NUMBER.to_le_bytes();
    let key = |address: Address| *address.as_array();
    let built = InstructionBuilder::new(program_manifest(), key(PROGRAM), "light")
        .unwrap()
        .arg(&NUMBER_BYTES)
        .account(key(WATCH))
        .account(key(STATION))
        .build()
        .unwrap();
    let own = light(log_page());
    assert_eq!(built.data, own.data());
    let built: std::vec::Vec<_> = built
        .accounts
        .iter()
        .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
        .collect();
    let own: std::vec::Vec<_> = own
        .accounts()
        .iter()
        .map(|meta| (key(meta.address), meta.is_signer, meta.is_writable))
        .collect();
    assert_eq!(built, own);
}

/// A builder writes one address after another, so it finds the beacon
/// first, then the flare, then the log. The accounts still go out in the
/// order the context declares them.
#[test]
fn a_generated_builder_finds_each_address_after_the_ones_that_seed_it() {
    use hopper::hopper_schema::clientgen::{KtClientGen, TsClientGen};
    use hopper::hopper_schema::rust_client::RsClientGen;

    let manifest = program_manifest();
    // Each piece of text, after the one before it.
    let in_turn = |client: &str, pieces: &[&str]| {
        let mut from = 0;
        for piece in pieces {
            let at = client[from..]
                .find(piece)
                .unwrap_or_else(|| panic!("{piece}\n{client}"));
            from += at + piece.len();
        }
    };

    let rust = RsClientGen(manifest).to_string();
    in_turn(
        &rust,
        &[
            "    let (beacon, _) = Pubkey::find_program_address(\n        \
             &[&b\"beacon\"[..], accounts.station.as_ref(), &args.number.to_be_bytes()[..]],\n",
            "    let (flare, _) = Pubkey::find_program_address(\n        \
             &[&b\"flare\"[..], beacon.as_ref()],\n",
            "    let (log, _) = Pubkey::find_program_address(\n        \
             &[&b\"log\"[..], flare.as_ref()],\n",
            "        AccountMeta::new_readonly(log, false),\n        \
             AccountMeta::new_readonly(flare, false),\n        \
             AccountMeta::new_readonly(beacon, false),\n",
        ],
    );

    let kotlin = KtClientGen(manifest).to_string();
    in_turn(
        &kotlin,
        &[
            "    val beacon = PublicKey.findProgramAddress(\n",
            "    val flare = PublicKey.findProgramAddress(\n        listOf(\n            \
             PublicKey(\"flare\".toByteArray(Charsets.UTF_8)),\n            beacon\n",
            "    val log = PublicKey.findProgramAddress(\n        listOf(\n            \
             PublicKey(\"log\".toByteArray(Charsets.UTF_8)),\n            flare\n",
            "        AccountMeta(log, signer = false, writable = false),\n        \
             AccountMeta(flare, signer = false, writable = false),\n        \
             AccountMeta(beacon, signer = false, writable = false),\n",
        ],
    );

    // The web3.js builder asks for the beacon, whose seed is an argument,
    // and finds the other two from it.
    let web3 = TsClientGen(manifest).to_string();
    in_turn(
        &web3,
        &[
            "  const [flare] = PublicKey.findProgramAddressSync(\n    \
             [Buffer.from(\"flare\"), accounts.beacon.toBuffer()],\n",
            "  const [log] = PublicKey.findProgramAddressSync(\n    \
             [Buffer.from(\"log\"), flare.toBuffer()],\n",
            "    { pubkey: log, isSigner: false, isWritable: false },\n    \
             { pubkey: flare, isSigner: false, isWritable: false },\n    \
             { pubkey: accounts.beacon, isSigner: false, isWritable: false },\n",
        ],
    );
}
