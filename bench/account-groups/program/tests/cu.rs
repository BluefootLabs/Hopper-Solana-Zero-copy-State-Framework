//! The press on the compiled program: one royalty run written five ways.
//!
//! `pay` takes its titles as a `Rest` of account groups, `pay_in_turn` as
//! an `InTurn` and `pay_three` as an array of three. `pay_three_flat`
//! declares the same six accounts as six fields, and `pay_by_hand` walks
//! the remaining accounts in the handler. Every form starts from the same
//! accounts, so what each leaves behind can be compared byte for byte, and
//! so can what each costs.
//!
//! Points at `target/deploy/hopper_account_groups_fixture.so` unless
//! `HOPPER_ACCOUNT_GROUPS_ELF` names another artifact. Skips without one.

use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::{Address, RestKeys};
use hopper_account_groups_fixture::{
    press::ix, Book, ByHandKeys, Press, RunInTurnKeys, RunKeys, RunOfThreeKeys, ThreeFlatKeys,
    TitleKeys, MOST_TITLES,
};
use hopper_test::{address, LiteSvmHarness, ToInstruction};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

/// Where a layout's fields start, after the 16-byte header.
const BODY: usize = HEADER_LEN;
/// A book's author is its first field, then what it is owed and was paid.
const BOOK_OWED: usize = BODY + 32;
const BOOK_PAID: usize = BODY + 40;
/// The press's publisher, then its runs and what they paid.
const PRESS_RUNS: usize = BODY + 32;
const PRESS_PAID_OUT: usize = BODY + 36;

// The accounts every test starts from, by position. Title `n` is the book
// at `BOOK + 2 * n` and its author's wallet right after it.
const PUBLISHER: usize = 0;
const PRESS: usize = 1;
const BOOK: usize = 2;
const TITLES: usize = MOST_TITLES + 1;
/// A book whose author is the wallet of title 0, after the titles.
const SECOND_BOOK_BY_FIRST_AUTHOR: usize = BOOK + 2 * TITLES;
/// A book in every byte that another program owns.
const STRANGERS_BOOK: usize = SECOND_BOOK_BY_FIRST_AUTHOR + 1;
/// A book that names the press as its author.
const BOOK_BY_THE_PRESS: usize = STRANGERS_BOOK + 1;

/// What a wallet holds before a run.
const WALLET: u64 = 1_000_000_000;

/// The artifact under test, and whether the caller named it. One that
/// was named has to be there; the default one may not be built yet.
fn artifact() -> (String, bool) {
    let requested = std::env::var("HOPPER_ACCOUNT_GROUPS_ELF");
    let required = requested.is_ok();
    let path = requested
        .unwrap_or_else(|_| "../../../target/deploy/hopper_account_groups_fixture.so".to_string());
    (path, required)
}

fn book(owner: &Pubkey, author: &Address, owed: u64) -> Account {
    let mut account = Account::new_with_data(1_000_000, vec![0; Book::LEN], owner);
    write_header(
        &mut account.data,
        Book::DISC,
        Book::VERSION,
        &Book::LAYOUT_ID,
    )
    .unwrap();
    account.data[BODY..BODY + 32].copy_from_slice(&author.to_bytes());
    account.data[BOOK_OWED..BOOK_OWED + 8].copy_from_slice(&owed.to_le_bytes());
    account
}

fn press(owner: &Pubkey, publisher: &Address) -> Account {
    let mut account = Account::new_with_data(5_000_000_000, vec![0; Press::LEN], owner);
    write_header(
        &mut account.data,
        Press::DISC,
        Press::VERSION,
        &Press::LAYOUT_ID,
    )
    .unwrap();
    account.data[BODY..BODY + 32].copy_from_slice(&publisher.to_bytes());
    account
}

/// What book `n` is owed before a run.
fn owed(n: usize) -> u64 {
    1_000 * (n as u64 + 1)
}

struct Rig {
    svm: LiteSvmHarness,
    id: Address,
    accounts: Vec<(Pubkey, Account)>,
}

impl Rig {
    /// Load the program and lay out a press: the publisher, the press, one
    /// title more than a run takes, and the accounts the refusals need.
    fn open() -> Option<Self> {
        let (path, required) = artifact();
        let stem = path.strip_suffix(".so").unwrap_or(&path);
        let program_id = Pubkey::new_unique();
        let Some(svm) = LiteSvmHarness::load(&program_id, stem) else {
            assert!(!required, "could not load requested ELF {path}");
            eprintln!("SKIPPED: build {path} first");
            return None;
        };

        let (publisher_key, publisher_account) = LiteSvmHarness::funded_account(WALLET);
        let publisher = address(&publisher_key);
        let press_key = Pubkey::new_unique();
        let mut accounts = vec![
            (publisher_key, publisher_account),
            (press_key, press(&program_id, &publisher)),
        ];
        let mut first_author = None;
        for n in 0..TITLES {
            let (wallet_key, wallet_account) = LiteSvmHarness::funded_account(WALLET);
            let author = address(&wallet_key);
            first_author.get_or_insert(author);
            accounts.push((Pubkey::new_unique(), book(&program_id, &author, owed(n))));
            accounts.push((wallet_key, wallet_account));
        }
        let first_author = first_author.expect("at least one title");
        accounts.push((Pubkey::new_unique(), book(&program_id, &first_author, 70)));
        accounts.push((
            Pubkey::new_unique(),
            book(&Pubkey::new_unique(), &first_author, 70),
        ));
        accounts.push((
            Pubkey::new_unique(),
            book(&program_id, &address(&press_key), 70),
        ));
        Some(Self {
            svm,
            id: address(&program_id),
            accounts,
        })
    }

    fn at(&self, index: usize) -> Address {
        address(&self.accounts[index].0)
    }

    /// The keys of title `n`.
    fn title(&self, n: usize) -> TitleKeys {
        TitleKeys {
            book: self.at(BOOK + 2 * n),
            author: self.at(BOOK + 2 * n + 1),
        }
    }

    fn titles(&self, count: usize) -> Vec<TitleKeys> {
        (0..count).map(|n| self.title(n)).collect()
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

    /// `pay`, with one set of keys for each title.
    fn pay(&self, titles: &[TitleKeys], cap: u64) -> Instruction {
        let keys = RunKeys {
            publisher: self.at(PUBLISHER),
            press: self.at(PRESS),
            titles: RestKeys::from_slice(titles).expect("no more than a run takes"),
        };
        ix::pay(&self.id, keys, cap).to_instruction()
    }

    /// `pay_in_turn`, with the keys `pay` takes.
    fn pay_in_turn(&self, titles: &[TitleKeys], cap: u64) -> Instruction {
        let keys = RunInTurnKeys {
            publisher: self.at(PUBLISHER),
            press: self.at(PRESS),
            titles: RestKeys::from_slice(titles).expect("no more than a run takes"),
        };
        ix::pay_in_turn(&self.id, keys, cap).to_instruction()
    }

    /// `pay_three`.
    fn pay_three(&self, titles: [TitleKeys; 3], cap: u64) -> Instruction {
        let keys = RunOfThreeKeys {
            publisher: self.at(PUBLISHER),
            press: self.at(PRESS),
            titles,
        };
        ix::pay_three(&self.id, keys, cap).to_instruction()
    }

    /// `pay_three_flat`, each account in a field of its own.
    fn pay_three_flat(&self, titles: [TitleKeys; 3], cap: u64) -> Instruction {
        let [first, second, third] = titles;
        let keys = ThreeFlatKeys {
            publisher: self.at(PUBLISHER),
            press: self.at(PRESS),
            first_book: first.book,
            first_author: first.author,
            second_book: second.book,
            second_author: second.author,
            third_book: third.book,
            third_author: third.author,
        };
        ix::pay_three_flat(&self.id, keys, cap).to_instruction()
    }

    /// `pay_by_hand`. Its keys are the press's two accounts. The titles
    /// are remaining accounts, which the caller marks writable itself.
    fn pay_by_hand(&self, titles: &[TitleKeys], cap: u64) -> Instruction {
        let keys = ByHandKeys {
            publisher: self.at(PUBLISHER),
            press: self.at(PRESS),
        };
        let mut instruction = ix::pay_by_hand(&self.id, keys, cap).to_instruction();
        for title in titles {
            for key in [title.book, title.author] {
                instruction.accounts.push(AccountMeta::new(
                    Pubkey::new_from_array(key.to_bytes()),
                    false,
                ));
            }
        }
        instruction
    }
}

fn word(account: &Account, at: usize) -> u64 {
    u64::from_le_bytes(account.data[at..at + 8].try_into().unwrap())
}

fn runs(account: &Account) -> u32 {
    u32::from_le_bytes(account.data[PRESS_RUNS..PRESS_RUNS + 4].try_into().unwrap())
}

/// A cap no book in the rig reaches.
const NO_CAP: u64 = u64::MAX;

/// How the harness prints the refusal of an account a context would write
/// under two names.
const ALIASED: &str = "Custom(45058)";

#[test]
fn the_keys_carry_one_set_for_each_title_and_mark_them_all_writable() {
    let Some(rig) = Rig::open() else { return };

    let two = rig.pay(&rig.titles(2), NO_CAP);
    assert_eq!(two.accounts.len(), 2 + 4);
    assert!(two.accounts[0].is_signer && !two.accounts[0].is_writable);
    for meta in &two.accounts[1..] {
        assert!(meta.is_writable && !meta.is_signer);
    }
    assert_eq!(two.accounts[4].pubkey, rig.accounts[BOOK + 2].0);
    assert_eq!(two.accounts[5].pubkey, rig.accounts[BOOK + 3].0);

    // An `InTurn` asks for the same keys and builds the same accounts.
    let in_turn = rig.pay_in_turn(&rig.titles(2), NO_CAP);
    assert_eq!(in_turn.accounts, two.accounts);
    assert_ne!(in_turn.data, two.data);

    assert_eq!(rig.pay(&[], NO_CAP).accounts.len(), 2);
    assert_eq!(rig.pay(&rig.titles(MOST_TITLES), NO_CAP).accounts.len(), 14);
    // One title more than a run takes is not something the keys hold.
    assert!(RestKeys::<TitleKeys, MOST_TITLES>::from_slice(&rig.titles(TITLES)).is_err());
}

#[test]
fn a_run_pays_however_many_titles_it_is_handed() {
    let Some(rig) = Rig::open() else { return };

    for count in [0, 1, 3, MOST_TITLES] {
        let (cost, after) = rig.run(&rig.pay(&rig.titles(count), NO_CAP));
        let (turn_cost, in_turn) = rig.run(&rig.pay_in_turn(&rig.titles(count), NO_CAP));
        let (hand_cost, hand) = rig.run(&rig.pay_by_hand(&rig.titles(count), NO_CAP));
        assert_eq!(after, hand, "{count} titles");
        assert_eq!(in_turn, hand, "{count} titles in turn");

        let total: u64 = (0..count).map(owed).sum();
        assert_eq!(runs(&after[PRESS]), 1);
        assert_eq!(word(&after[PRESS], PRESS_PAID_OUT), total);
        assert_eq!(after[PRESS].lamports, 5_000_000_000 - total);
        for n in 0..TITLES {
            let (book, wallet) = (&after[BOOK + 2 * n], &after[BOOK + 2 * n + 1]);
            let paid = if n < count { owed(n) } else { 0 };
            assert_eq!(word(book, BOOK_PAID), paid, "book {n} of {count}");
            assert_eq!(word(book, BOOK_OWED), owed(n) - paid, "book {n} of {count}");
            assert_eq!(wallet.lamports, WALLET + paid, "wallet {n} of {count}");
        }
        println!("{count} titles: in turn {turn_cost} CU, Rest {cost} CU, by hand {hand_cost} CU");
    }
}

#[test]
fn three_titles_cost_the_same_work_five_ways() {
    let Some(rig) = Rig::open() else { return };
    let three = [rig.title(0), rig.title(1), rig.title(2)];

    let (rest_cost, rest) = rig.run(&rig.pay(&three, NO_CAP));
    let (turn_cost, in_turn) = rig.run(&rig.pay_in_turn(&three, NO_CAP));
    let (array_cost, array) = rig.run(&rig.pay_three(three, NO_CAP));
    let (flat_cost, flat) = rig.run(&rig.pay_three_flat(three, NO_CAP));
    let (hand_cost, hand) = rig.run(&rig.pay_by_hand(&three, NO_CAP));
    assert_eq!(rest, in_turn);
    assert_eq!(rest, array);
    assert_eq!(rest, flat);
    assert_eq!(rest, hand);
    assert_eq!(word(&rest[PRESS], PRESS_PAID_OUT), 6_000);
    println!(
        "three titles: in turn {turn_cost} CU, array {array_cost} CU, Rest {rest_cost} CU, \
         six fields {flat_cost} CU, by hand {hand_cost} CU"
    );

    // The cap holds a payment back and leaves the rest owed.
    let (_, capped) = rig.run(&rig.pay_three(three, 1_500));
    assert_eq!(word(&capped[BOOK], BOOK_PAID), 1_000);
    assert_eq!(word(&capped[BOOK + 2], BOOK_PAID), 1_500);
    assert_eq!(word(&capped[BOOK + 2], BOOK_OWED), 500);
    assert_eq!(word(&capped[BOOK + 4], BOOK_OWED), 1_500);
    assert_eq!(word(&capped[PRESS], PRESS_PAID_OUT), 4_000);
    let (_, capped_by_hand) = rig.run(&rig.pay_by_hand(&three, 1_500));
    assert_eq!(capped, capped_by_hand);
}

#[test]
fn what_is_not_whole_titles_is_refused() {
    let Some(rig) = Rig::open() else { return };

    // A book with no wallet after it.
    let mut half = rig.pay(&rig.titles(2), NO_CAP);
    half.accounts.pop();
    let refusal = rig.refuse(&half, "half a title");
    assert!(refusal.contains("NotEnoughAccountKeys"), "{refusal}");
    let mut half_in_turn = rig.pay_in_turn(&rig.titles(2), NO_CAP);
    half_in_turn.accounts.pop();
    let refusal = rig.refuse(&half_in_turn, "in turn: half a title");
    assert!(refusal.contains("NotEnoughAccountKeys"), "{refusal}");
    let mut half_by_hand = rig.pay_by_hand(&rig.titles(2), NO_CAP);
    half_by_hand.accounts.pop();
    let refusal = rig.refuse(&half_by_hand, "by hand: half a title");
    assert!(refusal.contains("NotEnoughAccountKeys"), "{refusal}");

    // One title more than a run takes. The keys would not hold it, so the
    // accounts are added by hand.
    let mut crowd = rig.pay(&rig.titles(MOST_TITLES), NO_CAP);
    let extra = rig.title(MOST_TITLES);
    for key in [extra.book, extra.author] {
        crowd.accounts.push(AccountMeta::new(
            Pubkey::new_from_array(key.to_bytes()),
            false,
        ));
    }
    rig.refuse(&crowd, "seven titles");
    // The same accounts under the other tag: an `InTurn` counts them before
    // the handler runs.
    let mut crowd_in_turn = crowd.clone();
    crowd_in_turn.data = rig.pay_in_turn(&[], NO_CAP).data;
    rig.refuse(&crowd_in_turn, "in turn: seven titles");

    // The array wants all three.
    let mut two_of_three = rig.pay_three([rig.title(0), rig.title(1), rig.title(2)], NO_CAP);
    two_of_three.accounts.truncate(2 + 4);
    let refusal = rig.refuse(&two_of_three, "two titles for an array of three");
    assert!(refusal.contains("NotEnoughAccountKeys"), "{refusal}");
}

#[test]
fn each_account_of_a_title_is_checked_as_what_the_group_declares() {
    let Some(rig) = Rig::open() else { return };

    // A book of another program is not a book.
    let strangers = TitleKeys {
        book: rig.at(STRANGERS_BOOK),
        author: rig.at(BOOK + 1),
    };
    let refusal = rig.refuse(&rig.pay(&[strangers], NO_CAP), "a book of another program");
    assert!(refusal.contains("IncorrectProgramId"), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_in_turn(&[strangers], NO_CAP),
        "in turn: a book of another program",
    );
    assert!(refusal.contains("IncorrectProgramId"), "{refusal}");
    rig.refuse(
        &rig.pay_by_hand(&[strangers], NO_CAP),
        "by hand: a book of another program",
    );

    // A wallet where the book goes.
    let no_book = TitleKeys {
        book: rig.at(BOOK + 1),
        author: rig.at(BOOK + 1),
    };
    rig.refuse(&rig.pay(&[no_book], NO_CAP), "a wallet passed as the book");

    // The book is held for writing, so it has to be writable, and so does
    // the wallet the group declares `mut`.
    for (position, what) in [(2, "a read-only book"), (3, "a read-only wallet")] {
        let mut read_only = rig.pay(&rig.titles(1), NO_CAP);
        read_only.accounts[position].is_writable = false;
        let refusal = rig.refuse(&read_only, what);
        assert!(refusal.contains("Immutable"), "{refusal}");
        let mut read_only = rig.pay_in_turn(&rig.titles(1), NO_CAP);
        read_only.accounts[position].is_writable = false;
        let refusal = rig.refuse(&read_only, what);
        assert!(refusal.contains("Immutable"), "in turn: {refusal}");
    }

    // The wallet has to be the one the book names. The second title is the
    // wrong one here, and the first is not paid either.
    let wrong_wallet = TitleKeys {
        book: rig.at(BOOK + 2),
        author: rig.at(BOOK + 5),
    };
    let refusal = rig.refuse(
        &rig.pay(&[rig.title(0), wrong_wallet], NO_CAP),
        "a wallet the book does not name",
    );
    assert!(refusal.contains("Custom(6500)"), "{refusal}");
    // Taken in turn, the first title is paid before the second is looked
    // at. The refusal undoes that with the rest of the instruction.
    let refusal = rig.refuse(
        &rig.pay_in_turn(&[rig.title(0), wrong_wallet], NO_CAP),
        "in turn: a wallet the book does not name",
    );
    assert!(refusal.contains("Custom(6500)"), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_by_hand(&[rig.title(0), wrong_wallet], NO_CAP),
        "by hand: a wallet the book does not name",
    );
    assert!(refusal.contains("Custom(6500)"), "{refusal}");

    // The press's own rule still runs first.
    let mut not_the_publisher = rig.pay(&rig.titles(1), NO_CAP);
    not_the_publisher.accounts[0].pubkey = rig.accounts[BOOK + 1].0;
    rig.refuse(&not_the_publisher, "a signer the press does not name");
}

#[test]
fn no_wallet_is_paid_twice_in_one_run() {
    let Some(rig) = Rig::open() else { return };

    // Two books by one author, both paying the author's one wallet.
    let second_book = TitleKeys {
        book: rig.at(SECOND_BOOK_BY_FIRST_AUTHOR),
        author: rig.at(BOOK + 1),
    };
    let refusal = rig.refuse(
        &rig.pay(&[rig.title(0), second_book], NO_CAP),
        "one wallet in two titles",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_in_turn(&[rig.title(0), rig.title(1), second_book], NO_CAP),
        "in turn: one wallet in two titles",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_three([rig.title(0), rig.title(1), second_book], NO_CAP),
        "one wallet in two titles of an array",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
    // A context refuses an account it would write under two names, with
    // its own error.
    let refusal = rig.refuse(
        &rig.pay_three_flat([rig.title(0), rig.title(1), second_book], NO_CAP),
        "one wallet in two titles, a field each",
    );
    assert!(refusal.contains(ALIASED), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_by_hand(&[rig.title(0), second_book], NO_CAP),
        "by hand: one wallet in two titles",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
    // Each on its own is paid.
    rig.run(&rig.pay(&[second_book], NO_CAP));

    // A book that names the press as its author would pay the press out of
    // the press. The press is an account the context writes.
    let pays_the_press = TitleKeys {
        book: rig.at(BOOK_BY_THE_PRESS),
        author: rig.at(PRESS),
    };
    let refusal = rig.refuse(
        &rig.pay(&[pays_the_press], NO_CAP),
        "a title that pays the press",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_in_turn(&[rig.title(0), pays_the_press], NO_CAP),
        "in turn: a title that pays the press",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_three_flat([rig.title(0), pays_the_press, rig.title(2)], NO_CAP),
        "a title that pays the press, a field each",
    );
    assert!(refusal.contains(ALIASED), "{refusal}");
    let refusal = rig.refuse(
        &rig.pay_by_hand(&[pays_the_press], NO_CAP),
        "by hand: a title that pays the press",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");

    // One book in two titles is held twice, whatever wallets follow it.
    let mut same_book = rig.pay(&rig.titles(2), NO_CAP);
    same_book.accounts[4].pubkey = same_book.accounts[2].pubkey;
    let refusal = rig.refuse(&same_book, "one book in two titles");
    assert!(refusal.contains("AccountBorrowFailed"), "{refusal}");

    // Taken in turn, one title is held at a time, so the same title twice
    // is refused for its wallet, which is the `distinct` one.
    let refusal = rig.refuse(
        &rig.pay_in_turn(&[rig.title(0), rig.title(0)], NO_CAP),
        "in turn: one title twice",
    );
    assert!(refusal.contains("InvalidArgument"), "{refusal}");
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
