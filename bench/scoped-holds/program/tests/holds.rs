//! The mast on the compiled program: what a hold taken by the entrypoint
//! does when the handler returns, refuses, drops it or releases it.
//!
//! Every instruction comes from the program's own builders. Each one is a
//! separate invocation, and the loader writes every account's borrow state
//! fresh for it, so a hold one instruction left in place is never seen by
//! the next.
//!
//! Points at `target/deploy/hopper_scoped_holds_fixture.so` unless
//! `HOPPER_SCOPED_HOLDS_ELF` names another artifact. Skips without one.

use hopper::ix::Built;
use hopper::prelude::Address;
use hopper_scoped_holds_fixture::{
    mast_program::ix, CopyKeys, HoistAndNoteKeys, HoistKeys, Logbook, Mast, OpenLogbookKeys,
    RaiseKeys, StrikeKeys,
};
use hopper_test::{address, pubkey, LiteSvmHarness};
use solana_account::Account;
use solana_pubkey::Pubkey;

/// Where both layouts keep their one-byte field and their counter, after
/// the 16-byte header.
const FLAG: usize = 16;
const COUNT: usize = 17;

const KEEPER: usize = 0;
const MAST: usize = 1;
const LOGBOOK: usize = 2;

/// The artifact under test, and whether the caller named it. One that was
/// named has to be there; the default one may not be built yet.
fn artifact() -> (String, bool) {
    let requested = std::env::var("HOPPER_SCOPED_HOLDS_ELF");
    let required = requested.is_ok();
    let path = requested
        .unwrap_or_else(|_| "../../../target/deploy/hopper_scoped_holds_fixture.so".to_string());
    (path, required)
}

struct Rig {
    svm: LiteSvmHarness,
    program: Pubkey,
    id: Address,
    keeper: Address,
    mast: Address,
    logbook: Address,
    /// The keeper, the mast, the logbook and the System program, as the
    /// last accepted instruction left them.
    accounts: Vec<(Pubkey, Account)>,
}

impl Rig {
    /// Load the program, raise a mast and open a logbook.
    fn open() -> Option<Self> {
        let (path, required) = artifact();
        let stem = path.strip_suffix(".so").unwrap_or(&path);
        let program = Pubkey::new_unique();
        let Some(svm) = LiteSvmHarness::load(&program, stem) else {
            assert!(!required, "could not load requested ELF {path}");
            eprintln!("SKIPPED: build {path} first");
            return None;
        };
        let id = address(&program);
        let (keeper_key, keeper_account) = LiteSvmHarness::funded_account(10_000_000_000);
        let keeper = address(&keeper_key);
        let (mast, _) = RaiseKeys::find_mast(&id, &keeper);
        let (logbook, _) = OpenLogbookKeys::find_logbook(&id, &keeper);
        let mut rig = Self {
            svm,
            program,
            id,
            keeper,
            mast,
            logbook,
            accounts: vec![
                (keeper_key, keeper_account),
                (pubkey(&mast), Account::default()),
                (pubkey(&logbook), Account::default()),
                LiteSvmHarness::system_program_account(),
            ],
        };
        rig.run(&ix::raise(&id, RaiseKeys { keeper, mast }));
        rig.run(&ix::open_logbook(&id, OpenLogbookKeys { keeper, logbook }));
        assert_eq!(rig.accounts[MAST].1.owner, program);
        assert_eq!(rig.accounts[LOGBOOK].1.owner, program);
        Some(rig)
    }

    fn flag(&self, account: usize) -> u8 {
        self.accounts[account].1.data[FLAG]
    }

    fn count(&self, account: usize) -> u64 {
        let data = &self.accounts[account].1.data;
        u64::from_le_bytes(data[COUNT..COUNT + 8].try_into().unwrap())
    }

    fn hoist_keys(&self) -> HoistKeys {
        HoistKeys {
            keeper: self.keeper,
            mast: self.mast,
        }
    }

    /// Run an instruction that has to succeed and keep what it wrote.
    fn run<const A: usize, const D: usize>(&mut self, instruction: &Built<A, D>) -> u64 {
        let result = self.svm.process_built(instruction, &self.accounts);
        assert!(result.succeeded(), "{:?}", result.raw().program_result);
        for index in [KEEPER, MAST, LOGBOOK] {
            self.accounts[index].1 = result.account(index).clone();
        }
        result.compute_units()
    }

    /// Run an instruction against `accounts`. It has to be refused with
    /// `error` and leave every account as it was.
    fn refuse_with<const A: usize, const D: usize>(
        &self,
        instruction: &Built<A, D>,
        accounts: &[(Pubkey, Account)],
        error: &str,
    ) {
        let result = self.svm.process_built(instruction, accounts);
        let outcome = format!("{:?}", result.raw().program_result);
        assert!(!result.succeeded(), "accepted where {error} was expected");
        assert!(outcome.contains(error), "{outcome}, expected {error}");
        for (index, (_, account)) in accounts.iter().enumerate() {
            assert_eq!(result.account(index), account, "account {index}: {error}");
        }
    }

    fn refuse<const A: usize, const D: usize>(&self, instruction: &Built<A, D>, error: &str) {
        self.refuse_with(instruction, &self.accounts, error);
    }
}

#[test]
fn a_hold_lasts_one_instruction_and_the_next_starts_clean() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (0, 0));

    // Nothing gave the mast back at the end of any of these, and each one
    // finds it free: the loader starts every invocation unborrowed.
    for (changes, flag) in [(1, 7u8), (2, 9), (3, 7)] {
        let cost = rig.run(&ix::hoist(&id, rig.hoist_keys(), flag));
        assert_eq!((rig.flag(MAST), rig.count(MAST)), (flag, changes));
        println!("hoist: {cost} CU");
    }
    assert_eq!(rig.accounts[MAST].1.data.len(), Mast::LEN);
}

#[test]
fn a_refusal_after_the_hold_is_taken_changes_nothing() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::hoist(&id, rig.hoist_keys(), 4));

    // The handler refuses with the mast held. Nothing was given back and
    // nothing was written.
    rig.refuse(&ix::hoist(&id, rig.hoist_keys(), 4), "InvalidArgument");
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (4, 1));

    // The mast is free again for the next instruction.
    rig.run(&ix::hoist(&id, rig.hoist_keys(), 5));
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (5, 2));
}

#[test]
fn a_refused_second_account_is_named_by_its_own_fault() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    let keys = HoistAndNoteKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.logbook,
    };
    let cost = rig.run(&ix::hoist_and_note(&id, keys, 3));
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (3, 1));
    assert_eq!((rig.flag(LOGBOOK), rig.count(LOGBOOK)), (3, 1));
    println!("hoist and note: {cost} CU");

    // A logbook another program owns is refused as that, with the mast
    // left alone.
    let mut foreign = rig.accounts.clone();
    foreign[LOGBOOK].1.owner = Pubkey::new_unique();
    let keys = HoistAndNoteKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.logbook,
    };
    rig.refuse_with(
        &ix::hoist_and_note(&id, keys, 8),
        &foreign,
        "IncorrectProgramId",
    );

    // The mast given a second time, as the logbook, is not a logbook.
    // Every account is checked before any is held, so the answer is the
    // layout's and not a borrow the first field took.
    let twice = HoistAndNoteKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.mast,
    };
    rig.refuse(&ix::hoist_and_note(&id, twice, 8), "InvalidAccountData");

    // A logbook cut short fails its length test.
    let mut short = rig.accounts.clone();
    short[LOGBOOK].1.data.truncate(Logbook::LEN - 1);
    let keys = HoistAndNoteKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.logbook,
    };
    rig.refuse_with(
        &ix::hoist_and_note(&id, keys, 8),
        &short,
        "AccountDataTooSmall",
    );
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (3, 1));
}

#[test]
fn a_dropped_hold_keeps_the_account_and_release_gives_it_back() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::hoist(&id, rig.hoist_keys(), 2));

    // Dropping the hold is not how a handler gives the account back.
    rig.refuse(
        &ix::look_after_drop(&id, rig.hoist_keys()),
        "AccountBorrowFailed",
    );
    // `release()` is, in the handler or in a function it calls.
    let direct = rig.run(&ix::look_after_release(&id, rig.hoist_keys()));
    let handed = rig.run(&ix::look_after_handoff(&id, rig.hoist_keys()));
    println!("look after release: {direct} CU, after a handoff: {handed} CU");
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (2, 1));
}

#[test]
fn a_shared_hold_is_read_while_its_neighbour_is_written() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::hoist(&id, rig.hoist_keys(), 6));
    let keys = CopyKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.logbook,
    };
    let cost = rig.run(&ix::copy(&id, keys));
    assert_eq!((rig.flag(LOGBOOK), rig.count(LOGBOOK)), (6, 1));
    assert_eq!((rig.flag(MAST), rig.count(MAST)), (6, 1));
    println!("copy: {cost} CU");

    // A mast that is not this program's is refused before the logbook is
    // touched.
    let mut foreign = rig.accounts.clone();
    foreign[MAST].1.owner = Pubkey::new_unique();
    let keys = CopyKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.logbook,
    };
    rig.refuse_with(&ix::copy(&id, keys), &foreign, "IncorrectProgramId");
}

#[test]
fn a_closed_account_is_given_back_first_and_its_neighbour_stays_held() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::hoist(&id, rig.hoist_keys(), 11));
    let (keeper, mast) = (
        rig.accounts[KEEPER].1.lamports,
        rig.accounts[MAST].1.lamports,
    );
    assert!(mast > 0);

    let keys = StrikeKeys {
        keeper: rig.keeper,
        mast: rig.mast,
        logbook: rig.logbook,
    };
    let cost = rig.run(&ix::strike(&id, keys));
    // The logbook took its last entry while it was held, and the mast was
    // closed after the handler with its lamports paid to the keeper.
    assert_eq!((rig.flag(LOGBOOK), rig.count(LOGBOOK)), (11, 1));
    assert_eq!(rig.accounts[MAST].1.lamports, 0);
    assert_eq!(rig.accounts[KEEPER].1.lamports, keeper + mast);
    assert_eq!(rig.accounts[LOGBOOK].1.owner, rig.program);
    println!("strike: {cost} CU");
}
