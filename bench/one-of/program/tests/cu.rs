//! The granary on the compiled program: one delivery written three ways.
//!
//! `deliver` declares its two accounts as choices. `deliver_to_silo` and
//! `deliver_to_loft` fix the types. `deliver_by_hand` takes the accounts
//! unchecked and tests them in the handler. Every form starts from the same
//! accounts, so what each leaves behind can be compared byte for byte, and
//! so can what each costs.
//!
//! Points at `target/deploy/hopper_one_of_fixture.so` unless
//! `HOPPER_ONE_OF_ELF` names another artifact. Skips without one.

use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::Address;
use hopper_one_of_fixture::{
    granary::ix, ApprovalKey, ByHandKeys, Council, DeliverKeys, Loft, Silo, StoreKey, ToLoftKeys,
    ToSiloKeys, QUORUM,
};
use hopper_test::{address, LiteSvmHarness, ToInstruction};
use solana_account::Account;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

/// Where a layout's fields start, after the 16-byte header.
const BODY: usize = HEADER_LEN;
/// A store's keeper is its first field. A silo's sacks follow it. A loft
/// has its deliveries there and its sacks after them.
const SILO_SACKS: usize = BODY + 32;
const LOFT_DELIVERIES: usize = BODY + 32;
const LOFT_SACKS: usize = BODY + 36;

// The accounts every test starts from, by position.
const WARDEN: usize = 0;
const COUNCIL: usize = 1;
const SILO: usize = 2;
const LOFT: usize = 3;
const WARDENS_LOFT: usize = 4;
const COUNCILS_SILO: usize = 5;
const SMALL_COUNCIL: usize = 6;
const SMALL_COUNCILS_SILO: usize = 7;
const STRANGERS_SILO: usize = 8;

/// The artifact under test, and whether the caller named it. One that
/// was named has to be there; the default one may not be built yet.
fn artifact() -> (String, bool) {
    let requested = std::env::var("HOPPER_ONE_OF_ELF");
    let required = requested.is_ok();
    let path =
        requested.unwrap_or_else(|_| "../../../target/deploy/hopper_one_of_fixture.so".to_string());
    (path, required)
}

fn silo(owner: &Pubkey, keeper: &Address, sacks: u64) -> Account {
    let mut account = Account::new_with_data(1_000_000, vec![0; Silo::LEN], owner);
    write_header(
        &mut account.data,
        Silo::DISC,
        Silo::VERSION,
        &Silo::LAYOUT_ID,
    )
    .unwrap();
    account.data[BODY..BODY + 32].copy_from_slice(&keeper.to_bytes());
    account.data[SILO_SACKS..SILO_SACKS + 8].copy_from_slice(&sacks.to_le_bytes());
    account
}

fn loft(owner: &Pubkey, keeper: &Address, deliveries: u32, sacks: u64) -> Account {
    let mut account = Account::new_with_data(1_000_000, vec![0; Loft::LEN], owner);
    write_header(
        &mut account.data,
        Loft::DISC,
        Loft::VERSION,
        &Loft::LAYOUT_ID,
    )
    .unwrap();
    account.data[BODY..BODY + 32].copy_from_slice(&keeper.to_bytes());
    account.data[LOFT_DELIVERIES..LOFT_DELIVERIES + 4].copy_from_slice(&deliveries.to_le_bytes());
    account.data[LOFT_SACKS..LOFT_SACKS + 8].copy_from_slice(&sacks.to_le_bytes());
    account
}

fn council(owner: &Pubkey, seats: u8) -> Account {
    let mut account = Account::new_with_data(1_000_000, vec![0; Council::LEN], owner);
    write_header(
        &mut account.data,
        Council::DISC,
        Council::VERSION,
        &Council::LAYOUT_ID,
    )
    .unwrap();
    account.data[BODY] = seats;
    account
}

struct Rig {
    svm: LiteSvmHarness,
    id: Address,
    accounts: Vec<(Pubkey, Account)>,
}

impl Rig {
    /// Load the program and lay out a granary: a wallet and a council, a
    /// silo and a loft for each of them to keep, and the accounts the
    /// refusals need.
    fn open() -> Option<Self> {
        let (path, required) = artifact();
        let stem = path.strip_suffix(".so").unwrap_or(&path);
        let program_id = Pubkey::new_unique();
        let Some(svm) = LiteSvmHarness::load(&program_id, stem) else {
            assert!(!required, "could not load requested ELF {path}");
            eprintln!("SKIPPED: build {path} first");
            return None;
        };

        let (warden_key, warden_account) = LiteSvmHarness::funded_account(1_000_000_000);
        let warden = address(&warden_key);
        let council_key = Pubkey::new_unique();
        let seated = address(&council_key);
        let small_key = Pubkey::new_unique();
        let small = address(&small_key);
        let stranger = Pubkey::new_unique();

        let accounts = vec![
            (warden_key, warden_account),
            (council_key, council(&program_id, QUORUM)),
            (Pubkey::new_unique(), silo(&program_id, &warden, 40)),
            (Pubkey::new_unique(), loft(&program_id, &seated, 2, 90)),
            (Pubkey::new_unique(), loft(&program_id, &warden, 5, 12)),
            (Pubkey::new_unique(), silo(&program_id, &seated, 7)),
            (small_key, council(&program_id, QUORUM - 1)),
            (Pubkey::new_unique(), silo(&program_id, &small, 3)),
            // A silo in every byte, owned by another program.
            (Pubkey::new_unique(), silo(&stranger, &warden, 40)),
        ];
        Some(Self {
            svm,
            id: address(&program_id),
            accounts,
        })
    }

    fn at(&self, index: usize) -> Address {
        address(&self.accounts[index].0)
    }

    /// Run an instruction that has to succeed. Returns what it cost and
    /// every account as it left them. The rig keeps the accounts it
    /// started with, so the next run starts from the same place.
    fn run(&self, instruction: &Instruction) -> (u64, Vec<Account>) {
        let result = self.svm.process(instruction, &self.accounts);
        assert!(result.succeeded(), "{:?}", result.raw().program_result);
        let after = (0..self.accounts.len())
            .map(|index| result.account(index).clone())
            .collect();
        (result.compute_units(), after)
    }

    /// Run an instruction that has to be refused, check that it changed
    /// nothing, and return the refusal as the harness prints it.
    fn refuse(&self, instruction: &Instruction, why: &str) -> String {
        let result = self.svm.process(instruction, &self.accounts);
        assert!(!result.succeeded(), "accepted: {why}");
        for (index, (_, before)) in self.accounts.iter().enumerate() {
            assert_eq!(result.account(index), before, "account {index}: {why}");
        }
        format!("{:?}", result.raw().program_result)
    }

    /// `deliver`, with the keys naming the variant each account is.
    fn deliver(&self, approval: ApprovalKey, store: StoreKey, sacks: u64) -> Instruction {
        ix::deliver(&self.id, DeliverKeys { approval, store }, sacks).to_instruction()
    }

    /// `deliver_by_hand`. Its keys are two addresses, so the builder cannot
    /// know that a wallet signs. The caller says so.
    fn by_hand(&self, approval: usize, store: usize, signs: bool, sacks: u64) -> Instruction {
        let keys = ByHandKeys {
            approval: self.at(approval),
            store: self.at(store),
        };
        let mut instruction = ix::deliver_by_hand(&self.id, keys, sacks).to_instruction();
        instruction.accounts[0].is_signer = signs;
        instruction
    }

    fn wardens(&self) -> ApprovalKey {
        ApprovalKey::Warden(self.at(WARDEN))
    }

    fn councils(&self) -> ApprovalKey {
        ApprovalKey::Council(self.at(COUNCIL))
    }
}

fn sacks_in_silo(account: &Account) -> u64 {
    u64::from_le_bytes(account.data[SILO_SACKS..SILO_SACKS + 8].try_into().unwrap())
}

fn sacks_in_loft(account: &Account) -> u64 {
    u64::from_le_bytes(account.data[LOFT_SACKS..LOFT_SACKS + 8].try_into().unwrap())
}

fn deliveries_to_loft(account: &Account) -> u32 {
    let bytes = &account.data[LOFT_DELIVERIES..LOFT_DELIVERIES + 4];
    u32::from_le_bytes(bytes.try_into().unwrap())
}

#[test]
fn the_keys_say_which_variant_is_passed_and_carry_its_signer_flag() {
    let Some(rig) = Rig::open() else { return };

    let by_wallet = rig.deliver(rig.wardens(), StoreKey::Silo(rig.at(SILO)), 1);
    assert!(by_wallet.accounts[0].is_signer);
    assert!(!by_wallet.accounts[0].is_writable);
    assert!(by_wallet.accounts[1].is_writable);

    // A council is an account of the program. Nobody signs for it.
    let by_council = rig.deliver(rig.councils(), StoreKey::Loft(rig.at(LOFT)), 1);
    assert!(!by_council.accounts[0].is_signer);
    assert!(by_council.accounts[1].is_writable);

    // Two bare addresses tell the builder nothing about who signs.
    let keys = ByHandKeys {
        approval: rig.at(WARDEN),
        store: rig.at(SILO),
    };
    let unchecked = ix::deliver_by_hand(&rig.id, keys, 1).to_instruction();
    assert!(!unchecked.accounts[0].is_signer);
}

#[test]
fn a_wallet_delivers_to_its_silo_the_same_three_ways() {
    let Some(rig) = Rig::open() else { return };
    let (warden, store) = (rig.at(WARDEN), rig.at(SILO));

    let (chosen_cost, chosen) = rig.run(&rig.deliver(rig.wardens(), StoreKey::Silo(store), 25));
    assert_eq!(sacks_in_silo(&chosen[SILO]), 65);

    let fixed = ix::deliver_to_silo(&rig.id, ToSiloKeys { warden, store }, 25).to_instruction();
    let (fixed_cost, fixed) = rig.run(&fixed);
    let (hand_cost, hand) = rig.run(&rig.by_hand(WARDEN, SILO, true, 25));

    assert_eq!(chosen, fixed);
    assert_eq!(chosen, hand);
    println!(
        "wallet into a silo: fixed {fixed_cost} CU, OneOf {chosen_cost} CU, by hand {hand_cost} CU"
    );
}

#[test]
fn a_council_delivers_to_its_loft_the_same_three_ways() {
    let Some(rig) = Rig::open() else { return };
    let (council, store) = (rig.at(COUNCIL), rig.at(LOFT));

    let (chosen_cost, chosen) = rig.run(&rig.deliver(rig.councils(), StoreKey::Loft(store), 10));
    assert_eq!(sacks_in_loft(&chosen[LOFT]), 100);
    assert_eq!(deliveries_to_loft(&chosen[LOFT]), 3);

    let fixed = ix::deliver_to_loft(&rig.id, ToLoftKeys { council, store }, 10).to_instruction();
    let (fixed_cost, fixed) = rig.run(&fixed);
    let (hand_cost, hand) = rig.run(&rig.by_hand(COUNCIL, LOFT, false, 10));

    assert_eq!(chosen, fixed);
    assert_eq!(chosen, hand);
    println!(
        "council into a loft: fixed {fixed_cost} CU, OneOf {chosen_cost} CU, by hand {hand_cost} CU"
    );
}

/// The two pairings no fixed instruction was written for. A program without
/// a choice would need a third and a fourth instruction for them.
#[test]
fn the_other_two_pairings_need_no_instruction_of_their_own() {
    let Some(rig) = Rig::open() else { return };

    let store = StoreKey::Loft(rig.at(WARDENS_LOFT));
    let (chosen_cost, chosen) = rig.run(&rig.deliver(rig.wardens(), store, 4));
    assert_eq!(sacks_in_loft(&chosen[WARDENS_LOFT]), 16);
    assert_eq!(deliveries_to_loft(&chosen[WARDENS_LOFT]), 6);
    let (hand_cost, hand) = rig.run(&rig.by_hand(WARDEN, WARDENS_LOFT, true, 4));
    assert_eq!(chosen, hand);
    println!("wallet into a loft: OneOf {chosen_cost} CU, by hand {hand_cost} CU");

    let store = StoreKey::Silo(rig.at(COUNCILS_SILO));
    let (chosen_cost, chosen) = rig.run(&rig.deliver(rig.councils(), store, 4));
    assert_eq!(sacks_in_silo(&chosen[COUNCILS_SILO]), 11);
    let (hand_cost, hand) = rig.run(&rig.by_hand(COUNCIL, COUNCILS_SILO, false, 4));
    assert_eq!(chosen, hand);
    println!("council into a silo: OneOf {chosen_cost} CU, by hand {hand_cost} CU");
}

#[test]
fn what_is_neither_variant_is_refused() {
    let Some(rig) = Rig::open() else { return };
    let silo = StoreKey::Silo(rig.at(SILO));

    // A wallet that did not sign is no signer, and it is no council
    // either. The last variant's refusal is the one reported.
    let mut unsigned = rig.deliver(rig.wardens(), silo, 1);
    unsigned.accounts[0].is_signer = false;
    let refusal = rig.refuse(&unsigned, "a wallet that did not sign");
    assert!(refusal.contains("IncorrectProgramId"), "{refusal}");
    rig.refuse(
        &rig.by_hand(WARDEN, SILO, false, 1),
        "by hand: a wallet that did not sign",
    );

    // A silo in every byte that another program owns is not a store.
    let strangers = StoreKey::Silo(rig.at(STRANGERS_SILO));
    let refusal = rig.refuse(
        &rig.deliver(rig.wardens(), strangers, 1),
        "a store of another program",
    );
    assert!(refusal.contains("IncorrectProgramId"), "{refusal}");
    rig.refuse(
        &rig.by_hand(WARDEN, STRANGERS_SILO, true, 1),
        "by hand: a store of another program",
    );

    // A council where a store goes is neither kind of store. It is too
    // short to be the last one tried, and that is the refusal reported.
    let council_as_store = StoreKey::Silo(rig.at(COUNCIL));
    let refusal = rig.refuse(
        &rig.deliver(rig.wardens(), council_as_store, 1),
        "a council passed as the store",
    );
    assert!(refusal.contains("AccountDataTooSmall"), "{refusal}");
    rig.refuse(
        &rig.by_hand(WARDEN, COUNCIL, true, 1),
        "by hand: a council passed as the store",
    );

    // Both kinds of store are written, so the account has to be writable.
    let mut read_only = rig.deliver(rig.wardens(), silo, 1);
    read_only.accounts[1].is_writable = false;
    let refusal = rig.refuse(&read_only, "a store that is not writable");
    assert!(refusal.contains("Immutable"), "{refusal}");
}

#[test]
fn a_variant_binds_only_when_its_layout_rules_hold() {
    let Some(rig) = Rig::open() else { return };

    // Two seats are a council, but not one with a quorum. The account is
    // refused with the layout's own error. It is not passed on to another
    // variant, and it is not let through.
    let small = ApprovalKey::Council(rig.at(SMALL_COUNCIL));
    let store = StoreKey::Silo(rig.at(SMALL_COUNCILS_SILO));
    let refusal = rig.refuse(&rig.deliver(small, store, 1), "a council without a quorum");
    assert!(refusal.contains("Custom(6400)"), "{refusal}");
    let refusal = rig.refuse(
        &rig.by_hand(SMALL_COUNCIL, SMALL_COUNCILS_SILO, false, 1),
        "by hand: a council without a quorum",
    );
    assert!(refusal.contains("Custom(6400)"), "{refusal}");
}

#[test]
fn only_the_keeper_a_store_names_delivers_to_it() {
    let Some(rig) = Rig::open() else { return };

    // The council is a real council. It is not this silo's keeper.
    let wardens_silo = StoreKey::Silo(rig.at(SILO));
    let refusal = rig.refuse(
        &rig.deliver(rig.councils(), wardens_silo, 1),
        "a council delivering to the warden's silo",
    );
    assert!(refusal.contains("IncorrectAuthority"), "{refusal}");

    let councils_loft = StoreKey::Loft(rig.at(LOFT));
    let refusal = rig.refuse(
        &rig.deliver(rig.wardens(), councils_loft, 1),
        "the warden delivering to the council's loft",
    );
    assert!(refusal.contains("IncorrectAuthority"), "{refusal}");

    let refusal = rig.refuse(
        &rig.by_hand(COUNCIL, SILO, false, 1),
        "by hand: a council delivering to the warden's silo",
    );
    assert!(refusal.contains("IncorrectAuthority"), "{refusal}");
}

/// The keys name a variant for the caller's sake. The program does not take
/// the caller's word for it: it looks at the account.
#[test]
fn the_program_decides_the_variant_from_the_account() {
    let Some(rig) = Rig::open() else { return };

    // Named a silo, and it is a loft. It binds as the loft it is.
    let misnamed = StoreKey::Silo(rig.at(WARDENS_LOFT));
    let (_, after) = rig.run(&rig.deliver(rig.wardens(), misnamed, 4));
    assert_eq!(sacks_in_loft(&after[WARDENS_LOFT]), 16);
    assert_eq!(deliveries_to_loft(&after[WARDENS_LOFT]), 6);
}

/// A program's panic handler prints nothing, so the number formatter has no
/// business in the binary. The table it reads its digits from is how to
/// tell whether it was linked.
#[test]
fn the_program_links_no_number_formatting() {
    const DIGITS: &[u8] = b"0001020304050607080910111213";
    let (path, required) = artifact();
    let Ok(elf) = std::fs::read(&path) else {
        assert!(!required, "could not read requested ELF {path}");
        eprintln!("SKIPPED: build {path} first");
        return;
    };
    assert!(
        !elf.windows(DIGITS.len()).any(|window| window == DIGITS),
        "{path} links the integer formatter: an index or a range in it can panic with a number"
    );
    println!("program: {} bytes, no number formatting", elf.len());
}
