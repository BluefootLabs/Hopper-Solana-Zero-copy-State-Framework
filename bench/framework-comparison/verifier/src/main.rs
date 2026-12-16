//! Measures the compute units a compiled SBF program spends on one instruction
//! flow, and proves the flow still works.
//!
//! The hello and counter contracts follow Pina's framework_verifier
//! (aa81c8d1d5816bb932832adce1c5550cd74b6782). Each call runs once
//! on Mollusk 0.18.1 and Agave 4.5.0 at the December 14 cluster rent rate.
//! Every counter must be rent exempt after creation, including programs
//! that receive the rent amount through `--initialize-quotes-rent`.
//!
//! Usage:
//!
//! ```text
//! framework-verifier --so <PATH> --program-id <BASE58> --case <hello|counter>
//!                    [--hello-data <HEX>] [--hello-accounts <1..=64>] [--expect-log <TEXT>]
//!                    [--initialize-data <HEX>] [--increment-data <HEX>]
//!                    [--initialize-takes-bump] [--initialize-quotes-rent]
//!                    [--account-size <N>] [--account-discriminator <HEX>]
//!                    [--bump-offset <N>] [--count-offset <N>]
//!                    [--counter-seed <HEX>] [--bump-absent] [--final-tag]
//! ```
//!
//! The counter's account layout is described on the command line rather than
//! assumed, because the frameworks disagree: Pina, Pinocchio, Quasar and the
//! Hopper substrate store a one-byte discriminator then the bump then the
//! count; Anchor prefixes an eight-byte discriminator and pads for alignment;
//! Hopper's macro fixtures carry a nine-byte header with the full layout
//! ID, or no header at all. A counter with no header that is bound to its
//! address derives from a first seed that ends in the layout ID
//! (`--counter-seed`). One that stores its seeds keeps no bump
//! (`--bump-absent`) and closes with a tag byte (`--final-tag`).
//!
//! Output is one JSON object on stdout. A non-zero exit means the program
//! failed functionally, which the driver treats as a measurement error rather
//! than a result: a fast number from a program that errors out is meaningless.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use mollusk_svm::program::keyed_account_for_system_program;
use mollusk_svm::program::loader_keys::LOADER_V3;
use mollusk_svm::result::InstructionResult;
use mollusk_svm::Mollusk;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_svm_log_collector::LogCollector;

/// Seed byte string the counter PDA is derived from. It must match the seed
/// declared in every counter fixture, because the verifier derives the PDA the
/// program will be handed.
const COUNTER_SEED: &[u8] = b"counter";

/// Fixed authority, so every framework is charged for the same PDA derivation
/// instead of a different bump search.
const AUTHORITY_SEED: [u8; 32] = [1; 32];

fn main() {
    let arguments = Arguments::parse();

    let elf = fs::read(&arguments.so)
        .unwrap_or_else(|error| fail(&format!("read {}: {error}", arguments.so)));
    let program_id: Pubkey = arguments
        .program_id
        .parse()
        .unwrap_or_else(|error| fail(&format!("bad program id: {error}")));

    let mollusk = load(&elf, &program_id);
    let mut steps = Vec::new();
    let mut allocation = None;

    match arguments.case.as_str() {
        "hello" => {
            let mut accounts = Vec::new();
            let mut metas = Vec::new();
            for index in 1..=arguments.hello_accounts {
                let key = Pubkey::new_from_array([index; 32]);
                metas.push(AccountMeta::new_readonly(key, index == 1));
                accounts.push((
                    key,
                    Account {
                        lamports: 1_000_000,
                        data: vec![],
                        owner: solana_sdk_ids::system_program::id(),
                        executable: false,
                        rent_epoch: 0,
                    },
                ));
            }
            let instruction = Instruction::new_with_bytes(program_id, &arguments.hello_data, metas);
            let result = process(&mollusk, &instruction, &accounts);
            steps.push(step(
                "hello",
                &result,
                &logs(&mollusk),
                &arguments.expect_log,
            ));
            require_ok(&result, "hello");
        }
        "counter" => {
            // A program whose address carries its layout fingerprint ends the
            // seed word with it; the row passes the whole first seed.
            let first_seed: &[u8] = if arguments.counter_seed.is_empty() {
                COUNTER_SEED
            } else {
                &arguments.counter_seed
            };
            let (counter, bump) =
                Pubkey::find_program_address(&[first_seed, AUTHORITY_SEED.as_ref()], &program_id);
            let authority = Pubkey::new_from_array(AUTHORITY_SEED);

            // `initialize` takes the bump as its only argument after the
            // discriminator, so a framework can pass it without re-deriving.
            // Frameworks that derive their own bump from the declared seeds
            // (Quasar, Anchor) read no bump from the instruction.
            let mut initialize_data = arguments.initialize_data.clone();
            if arguments.initialize_takes_bump {
                initialize_data.push(bump);
            }
            // A program that funds the account with the caller's figure is
            // handed the rent-exempt minimum for the declared size, which is
            // what a client reads from `getMinimumBalanceForRentExemption`.
            let rent_exempt_minimum = mollusk.rent().minimum_balance(arguments.account_size);
            if arguments.initialize_quotes_rent {
                initialize_data.extend_from_slice(&rent_exempt_minimum.to_le_bytes());
            }

            let initialize_result = process(
                &mollusk,
                &Instruction::new_with_bytes(
                    program_id,
                    &initialize_data,
                    vec![
                        AccountMeta::new(authority, true),
                        // The counter is a PDA: the program signs for it through
                        // `invoke_signed`, so it is not a transaction signer.
                        AccountMeta::new(counter, false),
                        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
                    ],
                ),
                &[
                    (
                        authority,
                        Account {
                            lamports: 1_000_000_000,
                            data: vec![],
                            owner: solana_sdk_ids::system_program::id(),
                            executable: false,
                            rent_epoch: 0,
                        },
                    ),
                    (counter, Account::default()),
                    keyed_account_for_system_program(),
                ],
            );
            // `initialize` is proven by the account it leaves behind; the
            // expected-log check belongs to the single-instruction case.
            steps.push(step("initialize", &initialize_result, &logs(&mollusk), ""));
            require_ok(&initialize_result, "initialize");

            let stored = |key: &Pubkey| {
                initialize_result
                    .resulting_accounts
                    .iter()
                    .find(|(candidate, _)| candidate == key)
                    .map(|(_, account)| account.clone())
                    .unwrap_or_else(|| fail(&format!("{key} missing after initialize")))
            };
            let counter_account = stored(&counter);
            let authority_account = stored(&authority);
            verify_counter_state(&counter_account, &arguments, bump);
            allocation = Some((counter_account.data.len(), rent_exempt_minimum));
            // The runtime refuses a transaction that leaves a new account
            // below rent exemption. That test runs when the transaction
            // ends, and one Mollusk instruction is not a transaction, so it
            // is made here, for every program.
            if counter_account.lamports < rent_exempt_minimum {
                fail(&format!(
                    "counter account holds {} lamports, below the rent-exempt minimum {rent_exempt_minimum}",
                    counter_account.lamports
                ));
            }

            // `increment` re-derives the PDA from the stored bump, so it runs
            // against a fresh VM holding the post-initialize accounts.
            let increment_mollusk = load(&elf, &program_id);
            let increment_result = process(
                &increment_mollusk,
                &Instruction::new_with_bytes(
                    program_id,
                    &arguments.increment_data,
                    vec![
                        AccountMeta::new_readonly(authority, true),
                        AccountMeta::new(counter, false),
                    ],
                ),
                &[
                    (authority, authority_account),
                    (counter, counter_account.clone()),
                ],
            );
            steps.push(step(
                "increment",
                &increment_result,
                &logs(&increment_mollusk),
                "",
            ));
            require_ok(&increment_result, "increment");
            verify_counter_value(&increment_result, &counter, &arguments);
        }
        other => fail(&format!("unknown case {other:?}")),
    }

    for step in &steps {
        if !step.ok {
            fail(&format!("{} did not complete successfully", step.name));
        }
    }
    println!("{}", render(&elf, &arguments, &steps, allocation));
}

/// Command line for one measurement run.
struct Arguments {
    so: String,
    program_id: String,
    case: String,
    hello_data: Vec<u8>,
    hello_accounts: u8,
    initialize_data: Vec<u8>,
    increment_data: Vec<u8>,
    initialize_takes_bump: bool,
    initialize_quotes_rent: bool,
    expect_log: String,
    account_size: usize,
    account_discriminator: Vec<u8>,
    bump_offset: usize,
    count_offset: usize,
    counter_seed: Vec<u8>,
    bump_absent: bool,
    final_tag: bool,
}

impl Arguments {
    fn parse() -> Self {
        let mut arguments = Arguments {
            so: String::new(),
            program_id: String::new(),
            case: "hello".to_owned(),
            hello_data: Vec::new(),
            hello_accounts: 1,
            initialize_data: Vec::new(),
            increment_data: Vec::new(),
            initialize_takes_bump: false,
            initialize_quotes_rent: false,
            expect_log: String::new(),
            account_size: 0,
            account_discriminator: Vec::new(),
            bump_offset: 0,
            count_offset: 0,
            counter_seed: Vec::new(),
            bump_absent: false,
            final_tag: false,
        };

        let mut argv = std::env::args().skip(1);
        while let Some(flag) = argv.next() {
            let mut value = || {
                argv.next()
                    .unwrap_or_else(|| fail(&format!("{flag} needs a value")))
            };
            match flag.as_str() {
                "--so" => arguments.so = value(),
                "--program-id" => arguments.program_id = value(),
                "--case" => arguments.case = value(),
                "--hello-data" => arguments.hello_data = decode_hex(&value()),
                "--hello-accounts" => {
                    arguments.hello_accounts = value()
                        .parse::<u8>()
                        .ok()
                        .filter(|n| (1..=64).contains(n))
                        .unwrap_or_else(|| fail("--hello-accounts needs an integer in 1..=64"));
                }
                "--initialize-data" => arguments.initialize_data = decode_hex(&value()),
                "--increment-data" => arguments.increment_data = decode_hex(&value()),
                "--initialize-takes-bump" => arguments.initialize_takes_bump = true,
                "--initialize-quotes-rent" => arguments.initialize_quotes_rent = true,
                "--expect-log" => arguments.expect_log = value(),
                "--account-size" => arguments.account_size = parse_usize(&value(), flag.as_str()),
                "--account-discriminator" => arguments.account_discriminator = decode_hex(&value()),
                "--bump-offset" => arguments.bump_offset = parse_usize(&value(), flag.as_str()),
                "--count-offset" => arguments.count_offset = parse_usize(&value(), flag.as_str()),
                "--counter-seed" => arguments.counter_seed = decode_hex(&value()),
                "--bump-absent" => arguments.bump_absent = true,
                "--final-tag" => arguments.final_tag = true,
                other => fail(&format!("unknown flag {other:?}")),
            }
        }

        if arguments.so.is_empty() || arguments.program_id.is_empty() {
            fail("--so and --program-id are required");
        }
        if arguments.case == "counter" && arguments.account_size == 0 {
            fail("the counter case needs --account-size and the account layout offsets");
        }
        arguments
    }
}

/// One measured instruction.
struct Step {
    name: &'static str,
    compute_units: u64,
    ok: bool,
}

fn step(
    name: &'static str,
    result: &InstructionResult,
    program_logs: &[String],
    expect_log: &str,
) -> Step {
    let mut ok = result.program_result.is_ok();
    // `HOPPER_BENCH_LOGS=1` prints every program log line, which is how a
    // run instrumented with `sol_log_compute_units` is read segment by
    // segment.
    if !ok || std::env::var_os("HOPPER_BENCH_LOGS").is_some() {
        for line in program_logs {
            eprintln!("{line}");
        }
    }
    // A program that returns success without doing its job would otherwise be
    // measured as a fast, valid result.
    if ok && !expect_log.is_empty() {
        let found = program_logs.iter().any(|line| line.contains(expect_log));
        if !found {
            ok = false;
            eprintln!("framework-verifier: {name} did not log {expect_log:?}; logs:");
            for line in program_logs {
                eprintln!("  {line}");
            }
        }
    }
    Step {
        name,
        compute_units: result.compute_units_consumed,
        ok,
    }
}

fn render(
    elf: &[u8],
    arguments: &Arguments,
    steps: &[Step],
    allocation: Option<(usize, u64)>,
) -> String {
    let instructions = steps
        .iter()
        .map(|step| {
            format!(
                "{{\"name\":\"{}\",\"compute_units\":{},\"ok\":{}}}",
                step.name, step.compute_units, step.ok
            )
        })
        .collect::<Vec<_>>()
        .join(",");

    let layout = allocation.map_or_else(String::new, |(bytes, rent)| {
        format!(",\"account_size\":{bytes},\"minimum_lamports\":{rent}")
    });
    format!(
        "{{\"case\":\"{}\",\"program_id\":\"{}\",\"bytes\":{},\"instructions\":[{}]{layout}}}",
        arguments.case,
        arguments.program_id,
        elf.len(),
        instructions
    )
}

fn load(elf: &[u8], program_id: &Pubkey) -> Mollusk {
    let mut mollusk = Mollusk::default();
    mollusk.sysvars_mut().rent.lamports_per_byte = 2_575;
    mollusk.add_program_with_loader_and_elf(program_id, &LOADER_V3, elf);
    mollusk.logger = Some(Rc::new(RefCell::new(LogCollector::default())));
    mollusk
}

fn process(
    mollusk: &Mollusk,
    instruction: &Instruction,
    accounts: &[(Pubkey, Account)],
) -> InstructionResult {
    mollusk.process_instruction(instruction, accounts)
}

fn logs(mollusk: &Mollusk) -> Vec<String> {
    mollusk
        .logger
        .as_ref()
        .map(|logger| logger.borrow().get_recorded_content().to_vec())
        .unwrap_or_default()
}

/// Asserts `initialize` left the account the layout describes: the expected
/// discriminator, the bump the program was given, and a zeroed count.
fn verify_counter_state(account: &Account, arguments: &Arguments, bump: u8) {
    let expected = format!(
        "discriminator {}, size {}, bump at {}, count at {}",
        to_hex(&arguments.account_discriminator),
        arguments.account_size,
        arguments.bump_offset,
        arguments.count_offset
    );
    if account.data.len() != arguments.account_size {
        fail(&format!(
            "counter account is {} bytes, expected {expected}",
            account.data.len()
        ));
    }
    if !account.data.starts_with(&arguments.account_discriminator) {
        fail(&format!(
            "counter account is {:02x?}, expected {expected}",
            account.data
        ));
    }
    if !arguments.bump_absent && account.data[arguments.bump_offset] != bump {
        fail(&format!(
            "counter account stores bump {:02x}, expected {bump:02x}; {expected}",
            account.data[arguments.bump_offset]
        ));
    }
    // The tag is the high bit and six bits of the layout ID, so the
    // byte before the top is clear whatever the ID is.
    if arguments.final_tag && account.data.last().map(|tag| tag & 0xc0) != Some(0x80) {
        fail(&format!(
            "counter account does not close with a final tag: {:02x?}; {expected}",
            account.data.last()
        ));
    }
    if stored_count(account, arguments) != 0 {
        fail(&format!(
            "counter is not zeroed after initialize; {expected}"
        ));
    }
}

/// Asserts `increment` stored exactly one on top of the initialized count.
fn verify_counter_value(result: &InstructionResult, counter: &Pubkey, arguments: &Arguments) {
    let Some((_, account)) = result
        .resulting_accounts
        .iter()
        .find(|(candidate, _)| candidate == counter)
    else {
        fail("counter account missing after increment");
    };
    let stored = stored_count(account, arguments);
    if stored != 1 {
        fail(&format!("counter is {stored} after increment, expected 1"));
    }
}

/// Reads the little-endian count from wherever the layout puts it.
fn stored_count(account: &Account, arguments: &Arguments) -> u64 {
    let end = arguments.count_offset + 8;
    let bytes: [u8; 8] = account
        .data
        .get(arguments.count_offset..end)
        .unwrap_or_else(|| fail("counter account is too short to hold its count field"))
        .try_into()
        .expect("slice of eight bytes");
    u64::from_le_bytes(bytes)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn require_ok(result: &InstructionResult, name: &str) {
    if result.program_result.is_err() {
        fail(&format!("{name} failed: {:?}", result.program_result));
    }
}

fn parse_usize(input: &str, flag: &str) -> usize {
    input
        .parse()
        .unwrap_or_else(|error| fail(&format!("{flag} needs a number: {error}")))
}

fn decode_hex(input: &str) -> Vec<u8> {
    let digits: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if !digits.len().is_multiple_of(2) {
        fail(&format!("hex string has an odd length: {input:?}"));
    }
    digits
        .chunks(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).unwrap_or_else(|error| fail(&format!("{error}")));
            u8::from_str_radix(text, 16).unwrap_or_else(|error| fail(&format!("{error}")))
        })
        .collect()
}

fn fail(message: &str) -> ! {
    eprintln!("framework-verifier: {message}");
    std::process::exit(1);
}
