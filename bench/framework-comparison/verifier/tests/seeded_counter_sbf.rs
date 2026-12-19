//! The seeded counter, compiled, against the things a stored seed has to
//! refuse.
//!
//! `counter/hopper-seeded` declares its seeds on the account and compares
//! them on `increment` where `counter/hopper` hashes. These tests run the
//! compiled program and show that the comparison refuses what the hash
//! refused: another signer, an account at an address the seeds do not
//! derive, an account this program does not own, and an account of another
//! layout. They also show that creation still proves the address the old
//! way when the System program's signature check cannot.
//!
//! Build the fixture first and point the test at it:
//!
//! ```text
//! cargo build-sbf --arch v3 \
//!     --manifest-path bench/framework-comparison/programs/counter/hopper-seeded/Cargo.toml \
//!     --sbf-out-dir <dir>
//! HOPPER_SEEDED_COUNTER_SBF=<dir>/counter_hopper_seeded.so \
//!     cargo test -p hopper-framework-verifier --test seeded_counter_sbf -- --ignored
//! ```
//!
//! `HOPPER_QUOTED_COUNTER_SBF` does the same for `counter/hopper-quoted`,
//! whose `initialize` is told the balance to create the account with.

#[path = "support/layout_bits.rs"]
mod layout_bits;

use mollusk_svm::program::keyed_account_for_system_program;
use mollusk_svm::program::loader_keys::LOADER_V3;
use mollusk_svm::result::InstructionResult;
use mollusk_svm::Mollusk;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const SEED: &[u8] = b"counter";
/// Header, count, then the stored seeds: authority and bump.
const HEADER: usize = if cfg!(feature = "wide-header") {
    16
} else if cfg!(feature = "header12") {
    12
} else if cfg!(feature = "header11") {
    11
} else if cfg!(feature = "header10") {
    10
} else {
    9
};
const COUNTER_LEN: usize = HEADER + 8 + 32 + 1;
const COUNT_AT: usize = HEADER;
const AUTHORITY_AT: usize = HEADER + 8;
const BUMP_AT: usize = HEADER + 40;
/// The discriminator every layout that declares its seeds carries.
const SEEDED_DISC: u8 = 0x5D;

struct Harness {
    mollusk: Mollusk,
    program: Pubkey,
}

impl Harness {
    fn new(variable: &str) -> Self {
        let path = std::env::var(variable)
            .unwrap_or_else(|_| panic!("set {variable} to the compiled fixture"));
        let elf = std::fs::read(&path).unwrap_or_else(|error| panic!("read {path}: {error}"));
        let program = Pubkey::new_from_array([0xc7; 32]);
        let mut mollusk = Mollusk::default();
        mollusk.sysvars_mut().rent.lamports_per_byte = 2_575;
        mollusk.add_program_with_loader_and_elf(&program, &LOADER_V3, &elf);
        Self { mollusk, program }
    }

    fn counter_of(&self, authority: &Pubkey) -> (Pubkey, u8) {
        Pubkey::find_program_address(&[SEED, authority.as_ref()], &self.program)
    }

    fn rent(&self) -> u64 {
        self.mollusk.rent().minimum_balance(COUNTER_LEN)
    }

    fn initialize(
        &self,
        authority: Pubkey,
        counter: (Pubkey, Account),
        counter_signs: bool,
        data: &[u8],
    ) -> InstructionResult {
        let counter_meta = if counter_signs {
            AccountMeta::new(counter.0, true)
        } else {
            AccountMeta::new(counter.0, false)
        };
        self.mollusk.process_instruction(
            &Instruction::new_with_bytes(
                self.program,
                data,
                vec![
                    AccountMeta::new(authority, true),
                    counter_meta,
                    AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
                ],
            ),
            &[
                (authority, wallet()),
                counter,
                keyed_account_for_system_program(),
            ],
        )
    }

    fn increment(&self, authority: Pubkey, counter: (Pubkey, Account)) -> InstructionResult {
        self.mollusk.process_instruction(
            &Instruction::new_with_bytes(
                self.program,
                &[1],
                vec![
                    AccountMeta::new_readonly(authority, true),
                    AccountMeta::new(counter.0, false),
                ],
            ),
            &[(authority, wallet()), counter],
        )
    }

    /// The account `initialize` leaves for `authority`.
    fn created(&self, authority: Pubkey) -> (Pubkey, Account) {
        let (counter, bump) = self.counter_of(&authority);
        let result = self.initialize(authority, (counter, Account::default()), false, &[0, bump]);
        assert_eq!(result.raw_result, Ok(()));
        (counter, result.get_account(&counter).unwrap().clone())
    }
}

fn wallet() -> Account {
    Account {
        lamports: 1_000_000_000,
        ..Account::default()
    }
}

fn count(account: &Account) -> u64 {
    u64::from_le_bytes(account.data[COUNT_AT..COUNT_AT + 8].try_into().unwrap())
}

#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn creation_stores_the_seeds_it_was_signed_with() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, bump) = h.counter_of(&authority);
    let (created_at, account) = h.created(authority);

    assert_eq!(created_at, address);
    assert_eq!(account.owner, h.program);
    assert_eq!(account.data.len(), COUNTER_LEN);
    assert_eq!(account.data[0], SEEDED_DISC);
    assert_eq!(
        &account.data[AUTHORITY_AT..AUTHORITY_AT + 32],
        authority.as_ref()
    );
    assert_eq!(account.data[BUMP_AT], bump);
    assert_eq!(count(&account), 0);
    assert!(account.lamports >= h.rent());
}

#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn the_authority_it_was_created_for_updates_it_without_a_hash() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, account) = h.created(authority);

    let result = h.increment(authority, (address, account));
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(count(result.get_account(&address).unwrap()), 1);
    // One SHA-256 over these seeds costs 147 compute units by itself.
    assert!(
        result.compute_units_consumed < 250,
        "{} CU",
        result.compute_units_consumed
    );
    println!(
        "seeded counter update: {} CU",
        result.compute_units_consumed
    );
}

#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn another_signer_is_refused() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let stranger = Pubkey::new_from_array([2; 32]);
    let (address, account) = h.created(authority);

    let result = h.increment(stranger, (address, account.clone()));
    assert_eq!(result.raw_result, Err(InstructionError::InvalidSeeds));

    // Every byte of the stored authority counts, not a prefix of it.
    for byte in [0, 7, 8, 16, 24, 31] {
        let mut near = authority.to_bytes();
        near[byte] ^= 0x80;
        let result = h.increment(Pubkey::new_from_array(near), (address, account.clone()));
        assert_eq!(
            result.raw_result,
            Err(InstructionError::InvalidSeeds),
            "byte {byte}"
        );
    }
}

/// The stranger's own counter is at the stranger's address. Passing the
/// first authority's counter at that address, or the stranger's counter
/// under the first authority, is refused either by the comparison or
/// because the runtime hands the program the account the address names.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn each_authority_reaches_only_its_own_counter() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let first = Pubkey::new_from_array([1; 32]);
    let second = Pubkey::new_from_array([2; 32]);
    let (first_at, first_account) = h.created(first);
    let (second_at, second_account) = h.created(second);
    assert_ne!(first_at, second_at);

    assert_eq!(
        h.increment(first, (second_at, second_account.clone()))
            .raw_result,
        Err(InstructionError::InvalidSeeds)
    );
    assert_eq!(
        h.increment(second, (first_at, first_account)).raw_result,
        Err(InstructionError::InvalidSeeds)
    );
    assert_eq!(
        h.increment(second, (second_at, second_account)).raw_result,
        Ok(())
    );
}

/// The stored seeds mean something only in an account this program created.
/// The same bytes under another owner, or under this program with another
/// layout's header, never reach the comparison.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn the_same_bytes_elsewhere_are_not_a_counter() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, account) = h.created(authority);

    let mut foreign = account.clone();
    foreign.owner = Pubkey::new_from_array([9; 32]);
    assert!(h
        .increment(authority, (address, foreign))
        .raw_result
        .is_err());

    for byte in match HEADER {
        16 => 12..16,
        12 => 2..4,
        11 => 2..3,
        10 => 1..2,
        _ => 0..1,
    } {
        let mut invalid_epoch = account.clone();
        invalid_epoch.data[byte] ^= if HEADER <= 10 { 0x80 } else { 2 };
        assert_eq!(
            h.increment(authority, (address, invalid_epoch)).raw_result,
            Err(InstructionError::InvalidAccountData),
            "schema epoch byte {byte}"
        );
    }

    // Discriminator, version, each byte of the layout fingerprint.
    let end = HEADER.min(12);
    if HEADER == 9 {
        for tag in 0..=u8::MAX {
            if tag == SEEDED_DISC {
                continue;
            }
            let mut other = account.clone();
            other.data[0] = tag;
            assert_eq!(
                h.increment(authority, (address, other)).raw_result,
                Err(InstructionError::InvalidAccountData),
                "tag {tag:#04x}"
            );
        }
    }
    let controls = (0..(end - 8).min(2)).map(|byte| (byte, 1));
    for (byte, mask) in controls.chain(layout_bits::header_mutations(HEADER)) {
        let mut other_layout = account.clone();
        other_layout.data[byte] ^= mask;
        assert_eq!(
            h.increment(authority, (address, other_layout)).raw_result,
            Err(InstructionError::InvalidAccountData),
            "header byte {byte}, mask {mask:#04x}"
        );
    }

    let mut short = account.clone();
    short.data.truncate(COUNTER_LEN - 1);
    assert!(h.increment(authority, (address, short)).raw_result.is_err());

    let mut unsigned = account;
    unsigned.data[COUNT_AT] = 5;
    let result = h.mollusk.process_instruction(
        &Instruction::new_with_bytes(
            h.program,
            &[1],
            vec![
                AccountMeta::new_readonly(authority, false),
                AccountMeta::new(address, false),
            ],
        ),
        &[(authority, wallet()), (address, unsigned)],
    );
    assert_eq!(
        result.raw_result,
        Err(InstructionError::MissingRequiredSignature)
    );
}

/// The bump is the last byte of the account and is never zero. A counter
/// that was cut short and grew back still has its header, and from the cut
/// to the end it reads zero. Wherever the cut fell inside the stored seeds,
/// the bump went with it, and the update refuses the account instead of
/// comparing against zeros.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn a_counter_whose_seeds_were_cut_off_is_refused() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, account) = h.created(authority);
    assert_ne!(account.data[BUMP_AT], 0);

    for cut in [AUTHORITY_AT, AUTHORITY_AT + 1, AUTHORITY_AT + 31, BUMP_AT] {
        let mut regrown = account.clone();
        regrown.data[cut..].fill(0);
        // Whoever the seeds now spell out, the account is not theirs.
        let mut spelled = [0u8; 32];
        spelled.copy_from_slice(&regrown.data[AUTHORITY_AT..AUTHORITY_AT + 32]);
        for signer in [authority, Pubkey::new_from_array(spelled)] {
            assert_eq!(
                h.increment(signer, (address, regrown.clone())).raw_result,
                Err(InstructionError::InvalidSeeds),
                "cut at {cut}"
            );
        }
    }
}

/// With `any_bump` the caller chooses the bump, and zero is the one choice
/// creation refuses: a stored bump of zero is what a wiped seed block reads
/// as. Nothing is lost by it. Every other bump that derives an address is
/// still open, and the canonical bump is zero for no address anyone will
/// meet.
#[test]
#[ignore = "requires compiled HOPPER_QUOTED_COUNTER_SBF fixture"]
fn no_account_is_created_at_bump_zero() {
    let h = Harness::new("HOPPER_QUOTED_COUNTER_SBF");
    let rent = h.rent();
    let mut tried = 0;
    for seed in 1u8..=40 {
        let authority = Pubkey::new_from_array([seed; 32]);
        let at_bump = |bump: u8| {
            Pubkey::create_program_address(&[SEED, authority.as_ref(), &[bump]], &h.program).ok()
        };
        let Some(at_zero) = at_bump(0) else {
            continue;
        };
        let mut data = vec![0, 0];
        data.extend_from_slice(&rent.to_le_bytes());
        let result = h.initialize(authority, (at_zero, Account::default()), false, &data);
        assert_eq!(
            result.raw_result,
            Err(InstructionError::InvalidSeeds),
            "authority {seed}"
        );

        // The lowest bump above zero that derives an address is taken.
        let (bump, address) = (1u8..=255)
            .find_map(|bump| at_bump(bump).map(|address| (bump, address)))
            .expect("some bump derives an address");
        let mut data = vec![0, bump];
        data.extend_from_slice(&rent.to_le_bytes());
        let result = h.initialize(authority, (address, Account::default()), false, &data);
        assert_eq!(result.raw_result, Ok(()), "authority {seed} bump {bump}");
        assert_eq!(result.get_account(&address).unwrap().data[BUMP_AT], bump);
        tried += 1;
    }
    assert!(tried > 10, "{tried}");
}

/// A key the caller holds signs the transaction, so the System program's
/// signature check passes for it whatever the seeds say. Creation hashes in
/// exactly that case, and refuses an address the seeds do not derive, so no
/// counter exists anywhere but at its seeds.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn a_signing_key_cannot_stand_in_for_the_derived_address() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (_, bump) = h.counter_of(&authority);
    let keypair_address = Pubkey::new_from_array([0x55; 32]);

    let result = h.initialize(
        authority,
        (keypair_address, Account::default()),
        true,
        &[0, bump],
    );
    assert_eq!(result.raw_result, Err(InstructionError::InvalidSeeds));
}

/// A bump below the canonical one can derive a valid address too: about
/// half of them do. An account created there would store seeds that also
/// derive the canonical address, so one authority would have two counters.
/// Creation refuses every bump but the canonical one, before the System
/// program is called.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn only_the_canonical_bump_creates_the_account() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let mut tried = 0;
    for seed in 1u8..=40 {
        let authority = Pubkey::new_from_array([seed; 32]);
        let (_, canonical) = h.counter_of(&authority);
        // The next lower bump that derives a valid address, at that address.
        let lower = (0..canonical).rev().find_map(|bump| {
            Pubkey::create_program_address(&[SEED, authority.as_ref(), &[bump]], &h.program)
                .ok()
                .map(|address| (address, bump))
        });
        let Some((address, bump)) = lower else {
            continue;
        };
        let result = h.initialize(authority, (address, Account::default()), false, &[0, bump]);
        assert_eq!(
            result.raw_result,
            Err(InstructionError::InvalidSeeds),
            "authority {seed}: bump {bump} below canonical {canonical}"
        );
        tried += 1;
    }
    assert!(tried > 30, "{tried}");

    // What the check costs depends on how far below 255 the canonical bump
    // is: nothing at 255, one hash and one curve test per bump after that.
    let mut by_gap = std::collections::BTreeMap::new();
    for seed in 1u8..=40 {
        let authority = Pubkey::new_from_array([seed; 32]);
        let (address, canonical) = h.counter_of(&authority);
        let result = h.initialize(
            authority,
            (address, Account::default()),
            false,
            &[0, canonical],
        );
        assert_eq!(result.raw_result, Ok(()), "authority {seed}");
        by_gap
            .entry(255 - canonical)
            .or_insert(result.compute_units_consumed);
    }
    for (gap, units) in &by_gap {
        println!("canonical bump {} below 255: create costs {units} CU", gap);
    }
    assert!(by_gap.contains_key(&0), "{by_gap:?}");
}

/// The bump the creation is signed with is the caller's. A wrong one derives
/// another address, which the System program refuses to let this program
/// sign for.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn a_wrong_bump_or_a_second_creation_is_refused() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, bump) = h.counter_of(&authority);

    let wrong = h.initialize(
        authority,
        (address, Account::default()),
        false,
        &[0, bump.wrapping_sub(1)],
    );
    assert!(wrong.raw_result.is_err());

    let (_, existing) = h.created(authority);
    let again = h.initialize(authority, (address, existing), false, &[0, bump]);
    assert!(again.raw_result.is_err());
}

/// Lamports sent to the address ahead of time do not block the creation,
/// and the payer sends only what is still missing.
#[test]
#[ignore = "requires compiled HOPPER_SEEDED_COUNTER_SBF fixture"]
fn an_address_that_was_sent_lamports_first_is_still_created() {
    let h = Harness::new("HOPPER_SEEDED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, bump) = h.counter_of(&authority);
    let rent = h.rent();

    for prefund in [1, rent - 1, rent, rent + 5] {
        let funded = Account {
            lamports: prefund,
            ..Account::default()
        };
        let result = h.initialize(authority, (address, funded), false, &[0, bump]);
        assert_eq!(result.raw_result, Ok(()), "prefund {prefund}");
        let account = result.get_account(&address).unwrap();
        assert_eq!(account.lamports, prefund.max(rent), "prefund {prefund}");
        assert_eq!(account.data.len(), COUNTER_LEN);
    }
}

#[test]
#[ignore = "requires compiled HOPPER_QUOTED_COUNTER_SBF fixture"]
fn a_quoted_balance_funds_the_account_and_no_sysvar_is_read() {
    let h = Harness::new("HOPPER_QUOTED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, bump) = h.counter_of(&authority);
    let rent = h.rent();

    let mut data = vec![0, bump];
    data.extend_from_slice(&rent.to_le_bytes());
    let result = h.initialize(authority, (address, Account::default()), false, &data);
    assert_eq!(result.raw_result, Ok(()));
    let account = result.get_account(&address).unwrap();
    assert_eq!(account.lamports, rent);
    assert_eq!(
        &account.data[AUTHORITY_AT..AUTHORITY_AT + 32],
        authority.as_ref()
    );
    assert_eq!(account.data[BUMP_AT], bump);
    println!(
        "counter created with a quoted balance: {} CU",
        result.compute_units_consumed
    );

    let increment = h.increment(authority, (address, account.clone()));
    assert_eq!(increment.raw_result, Ok(()));

    // Zero is the one quote the runtime would let through: an account with
    // no lamports is not underfunded, it is dropped after the transaction,
    // with every other effect of the instruction kept. The program refuses
    // it, and creates nothing.
    let mut zero = vec![0, bump];
    zero.extend_from_slice(&0u64.to_le_bytes());
    let result = h.initialize(authority, (address, Account::default()), false, &zero);
    assert_eq!(
        result.raw_result,
        Err(InstructionError::AccountNotRentExempt)
    );
}

#[test]
#[ignore = "requires compiled HOPPER_QUOTED_COUNTER_SBF fixture"]
fn a_quote_one_lamport_short_fails_the_runtime_rent_check() {
    let h = Harness::new("HOPPER_QUOTED_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (address, bump) = h.counter_of(&authority);
    let low = h.rent() - 1;
    let mut data = vec![0, bump];
    data.extend_from_slice(&low.to_le_bytes());

    // Mollusk checks transaction rent after the instruction returns.
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        h.initialize(authority, (address, Account::default()), false, &data);
    }))
    .expect_err("the runtime accepted a new underfunded account");
    let message = failure.downcast_ref::<String>().expect("rent diagnostic");
    assert!(message.contains("CHECK FAILED: rent"), "{message}");
    assert!(
        message.contains(&format!("Account {address} ")),
        "{message}"
    );
    assert!(
        message.contains(&format!("lamports: {low}, data_len: {COUNTER_LEN}")),
        "{message}"
    );
}

/// Replay the stored-authority benchmark, including a valid noncanonical
/// address. A quoted balance and a canonical bump use different init code.
#[test]
#[ignore = "requires HOPPER_ANY_CONTROL_SBF and HOPPER_ANY_COUNTER_SBF"]
fn stored_authority_with_live_rent_matches_the_previous_build() {
    // Only the any-bump build drops the header. Canonical and quoted
    // counters above still use the leading fingerprint and stored bump.
    let count_at = if cfg!(feature = "header0") { 0 } else { HEADER };
    let authority_at = count_at + 8;
    let last = authority_at + 32;
    let len = last + 1;
    let mut old = Harness::new("HOPPER_ANY_CONTROL_SBF");
    let mut new = Harness::new("HOPPER_ANY_COUNTER_SBF");
    let authority = Pubkey::new_from_array([1; 32]);
    let (canonical, high) = old.counter_of(&authority);
    let (other, lower) = (1..high)
        .rev()
        .find_map(|bump| {
            Pubkey::create_program_address(&[SEED, authority.as_ref(), &[bump]], &old.program)
                .ok()
                .map(|key| (key, bump))
        })
        .unwrap();
    let compare = |label: &str, before: InstructionResult, after: InstructionResult| {
        assert_eq!(before.raw_result, after.raw_result, "{label}");
        assert_eq!(
            before.resulting_accounts, after.resulting_accounts,
            "{label}"
        );
        assert!(
            after.compute_units_consumed <= before.compute_units_consumed,
            "{label}"
        );
        println!(
            "any-bump {}",
            serde_json::json!({
                "case": label, "result": format!("{:?}", after.raw_result),
                "controlCu": before.compute_units_consumed, "candidateCu": after.compute_units_consumed,
            })
        );
        after
    };
    for rate in [2_575, 6_960] {
        old.mollusk.sysvars_mut().rent.lamports_per_byte = rate;
        new.mollusk.sysvars_mut().rent.lamports_per_byte = rate;
        let required = new.mollusk.rent().minimum_balance(len);
        for (key, bump) in [(canonical, high), (other, lower)] {
            for balance in [0, 1, required - 1, required, required + 1, 1 << 32] {
                let label = format!("rate {rate}, bump {bump}, balance {balance}");
                let create = |h: &Harness| {
                    h.initialize(
                        authority,
                        (key, Account::empty(balance, &Pubkey::default())),
                        false,
                        &[0, bump],
                    )
                };
                let result = compare(&label, create(&old), create(&new));
                assert_eq!(result.raw_result, Ok(()));
                let account = result.get_account(&key).unwrap();
                assert_eq!(account.owner, new.program);
                assert_eq!(account.lamports, required.max(balance));
                assert_eq!(
                    wallet().lamports - result.get_account(&authority).unwrap().lamports,
                    required.saturating_sub(balance)
                );
                assert_eq!(account.data.len(), len);
                assert_eq!(&account.data[authority_at..last], authority.as_ref());
                assert_eq!(&account.data[count_at..authority_at], &0u64.to_le_bytes());
                if count_at == 0 {
                    assert_eq!(account.data[last] & 0xc0, 0x80);
                } else {
                    assert_eq!(account.data[last], bump);
                }
                if balance != 0 {
                    continue;
                }
                let increment = |h: &Harness| h.increment(authority, (key, account.clone()));
                let next = compare(&format!("{label} update"), increment(&old), increment(&new));
                assert_eq!(next.raw_result, Ok(()));
                let mut expected = account.clone();
                expected.data[count_at] = 1;
                if count_at == 0 {
                    for (_, mask) in layout_bits::mutations(1) {
                        let mut changed = account.clone();
                        changed.data[last] ^= mask;
                        let attempt = |h: &Harness| h.increment(authority, (key, changed.clone()));
                        let refused = compare(
                            &format!("{label} tag {mask:#04x}"),
                            attempt(&old),
                            attempt(&new),
                        );
                        assert_eq!(
                            refused.raw_result,
                            Err(InstructionError::InvalidAccountData)
                        );
                        assert_eq!(refused.get_account(&key), Some(&changed));
                    }
                }
                assert_eq!(next.get_account(&key), Some(&expected));
                let wrong = Pubkey::new_from_array([2; 32]);
                let invalid = |h: &Harness| h.increment(wrong, (key, account.clone()));
                let denied = compare(
                    &format!("{label} other signer"),
                    invalid(&old),
                    invalid(&new),
                );
                assert_eq!(denied.raw_result, Err(InstructionError::InvalidSeeds));
                assert_eq!(denied.get_account(&key), Some(account));
            }
        }
    }
}
