//! The tally on the compiled program: an account that grows while it is
//! held, with the rent coming out of a wallet.
//!
//! Every instruction comes from the program's own builders. The lamport
//! checks matter as much as the bytes: the keeper is an ordinary wallet,
//! which only the System program can debit, so each growth has to arrive at
//! the right balance on both sides or the runtime refuses the instruction.
//!
//! Points at `target/deploy/hopper_held_growth_fixture.so` unless
//! `HOPPER_HELD_GROWTH_ELF` names another artifact. Skips without one.

use hopper::ix::Built;
use hopper::prelude::Address;
use hopper_held_growth_fixture::{
    tally_program::ix, MarkKeys, MarkUnheldKeys, OpenKeys, ReserveKeys, Tally, MARK,
};
use hopper_test::{address, pubkey, LiteSvmHarness};
use solana_account::Account;
use solana_pubkey::Pubkey;

/// Where the tally's fields start, after the 16-byte header.
const MARKS: usize = 16;
const TOTAL: usize = 20;

/// The artifact under test, and whether the caller named it. One that
/// was named has to be there; the default one may not be built yet.
fn artifact() -> (String, bool) {
    let requested = std::env::var("HOPPER_HELD_GROWTH_ELF");
    let required = requested.is_ok();
    let path = requested
        .unwrap_or_else(|_| "../../../target/deploy/hopper_held_growth_fixture.so".to_string());
    (path, required)
}

/// Put a rate and a threshold in the harness's Rent sysvar. The account
/// stores the threshold as the eight bytes of an `f64`, and so does this.
#[allow(deprecated)]
fn store_rent(svm: &mut LiteSvmHarness, rate: u64, threshold: f64) {
    let rent = &mut svm.mollusk_mut().sysvars_mut().rent;
    rent.lamports_per_byte = rate;
    rent.exemption_threshold = threshold.to_le_bytes();
}

struct Rig {
    svm: LiteSvmHarness,
    id: Address,
    keeper: Address,
    tally: Address,
    /// The keeper, the tally and the System program, as the last
    /// instruction left them.
    accounts: Vec<(Pubkey, Account)>,
}

impl Rig {
    /// Load the program and open one tally with the generated builder.
    fn open() -> Option<Self> {
        Self::open_under(None)
    }

    /// The same on a cluster whose Rent sysvar holds this rate and
    /// threshold. Without one it is the harness default, 3,480 at 2.0.
    fn open_under(rent: Option<(u64, f64)>) -> Option<Self> {
        let (path, required) = artifact();
        let stem = path.strip_suffix(".so").unwrap_or(&path);
        let program_id = Pubkey::new_unique();
        let Some(mut svm) = LiteSvmHarness::load(&program_id, stem) else {
            assert!(!required, "could not load requested ELF {path}");
            eprintln!("SKIPPED: build {path} first");
            return None;
        };
        if let Some((rate, threshold)) = rent {
            store_rent(&mut svm, rate, threshold);
        }

        let id = address(&program_id);
        let (keeper_key, keeper_account) = LiteSvmHarness::funded_account(10_000_000_000);
        let keeper = address(&keeper_key);
        let (tally, _bump) = OpenKeys::find_tally(&id, &keeper);
        let mut rig = Self {
            svm,
            id,
            keeper,
            tally,
            accounts: vec![
                (keeper_key, keeper_account),
                (pubkey(&tally), Account::default()),
                LiteSvmHarness::system_program_account(),
            ],
        };
        rig.run(&ix::open(&id, OpenKeys { keeper, tally }));
        assert_eq!(rig.accounts[1].1.owner, program_id);
        assert_eq!(rig.len(), Tally::LEN);
        Some(rig)
    }

    fn rent(&mut self, len: usize) -> u64 {
        self.svm.mollusk_mut().rent().minimum_balance(len)
    }

    fn len(&self) -> usize {
        self.accounts[1].1.data.len()
    }

    fn keeper_lamports(&self) -> u64 {
        self.accounts[0].1.lamports
    }

    fn tally_lamports(&self) -> u64 {
        self.accounts[1].1.lamports
    }

    fn count(&self) -> u32 {
        let data = &self.accounts[1].1.data;
        u32::from_le_bytes(data[MARKS..MARKS + 4].try_into().unwrap())
    }

    fn total(&self) -> u64 {
        let data = &self.accounts[1].1.data;
        u64::from_le_bytes(data[TOTAL..TOTAL + 8].try_into().unwrap())
    }

    /// The marks written so far.
    fn marks(&self) -> Vec<u64> {
        let data = &self.accounts[1].1.data;
        data[Tally::LEN..]
            .as_chunks::<MARK>()
            .0
            .iter()
            .take(self.count() as usize)
            .map(|mark| u64::from_le_bytes(*mark))
            .collect()
    }

    /// Run an instruction that has to succeed, keep what it wrote and
    /// return what it cost. No lamports may appear or vanish.
    fn run<const A: usize, const D: usize>(&mut self, instruction: &Built<A, D>) -> u64 {
        let before = self.keeper_lamports() + self.tally_lamports();
        let result = self.svm.process_built(instruction, &self.accounts);
        assert!(result.succeeded(), "{:?}", result.raw().program_result);
        self.accounts[0].1 = result.account(0).clone();
        self.accounts[1].1 = result.account(1).clone();
        assert_eq!(self.keeper_lamports() + self.tally_lamports(), before);
        result.compute_units()
    }

    /// Run an instruction that has to be refused and leave everything as it
    /// was.
    fn refuse<const A: usize, const D: usize>(&self, instruction: &Built<A, D>, why: &str) {
        let result = self.svm.process_built(instruction, &self.accounts);
        assert!(!result.succeeded(), "accepted: {why}");
        assert_eq!(result.account(0), &self.accounts[0].1, "keeper: {why}");
        assert_eq!(result.account(1), &self.accounts[1].1, "tally: {why}");
    }

    fn mark_keys(&self) -> MarkKeys {
        MarkKeys {
            keeper: self.keeper,
            tally: self.tally,
        }
    }

    fn unheld_keys(&self) -> MarkUnheldKeys {
        MarkUnheldKeys {
            keeper: self.keeper,
            tally: self.tally,
        }
    }

    fn reserve_keys(&self) -> ReserveKeys {
        ReserveKeys {
            keeper: self.keeper,
            tally: self.tally,
        }
    }
}

#[test]
fn a_held_tally_grows_a_mark_at_a_time() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    assert_eq!(rig.tally_lamports(), rig.rent(Tally::LEN));

    let mut expected = Vec::new();
    for value in [7u64, 11, u64::from(u32::MAX) + 5, 0, 13] {
        let (len, keeper) = (rig.len(), rig.keeper_lamports());
        let cost = rig.run(&ix::mark(&id, rig.mark_keys(), value));
        expected.push(value);

        // Eight bytes longer, and exactly their rent moved from the wallet.
        assert_eq!(rig.len(), len + MARK);
        assert_eq!(rig.len(), Tally::space_for(expected.len()));
        let rent = rig.rent(rig.len());
        assert_eq!(rig.tally_lamports(), rent);
        assert_eq!(keeper - rig.keeper_lamports(), rent - rig.rent(len));

        assert_eq!(rig.marks(), expected);
        assert_eq!(rig.count() as usize, expected.len());
        assert_eq!(rig.total(), expected.iter().sum::<u64>());
        println!("mark {} with growth: {cost} CU", expected.len());
    }
}

#[test]
fn room_reserved_at_bind_is_there_when_the_handler_runs() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::mark(&id, rig.mark_keys(), 3));

    // Room for sixteen marks, sized by the context from the argument.
    let keeper = rig.keeper_lamports();
    let cost = rig.run(&ix::reserve(&id, rig.reserve_keys(), 16));
    assert_eq!(rig.len(), Tally::space_for(16));
    let rent = rig.rent(Tally::space_for(16));
    assert_eq!(rig.tally_lamports(), rent);
    assert_eq!(
        keeper - rig.keeper_lamports(),
        rent - rig.rent(Tally::space_for(1))
    );
    // What was there is kept and what was added is zero.
    assert_eq!(rig.marks(), [3]);
    assert!(rig.accounts[1].1.data[Tally::space_for(1)..]
        .iter()
        .all(|byte| *byte == 0));
    println!("reserve 16 at bind: {cost} CU");

    // A mark that finds room moves no lamports and changes no length.
    let keeper = rig.keeper_lamports();
    let cost = rig.run(&ix::mark(&id, rig.mark_keys(), 5));
    assert_eq!(rig.len(), Tally::space_for(16));
    assert_eq!(rig.keeper_lamports(), keeper);
    assert_eq!(rig.marks(), [3, 5]);
    println!("mark into reserved room: {cost} CU");

    // Reserving what is already there changes nothing.
    let keeper = rig.keeper_lamports();
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 16));
    assert_eq!(rig.len(), Tally::space_for(16));
    assert_eq!(rig.keeper_lamports(), keeper);

    // Room for fewer marks than the tally holds would cut marks off.
    rig.refuse(
        &ix::reserve(&id, rig.reserve_keys(), 1),
        "room below the marks written",
    );
    // One instruction may add ten kilobytes and no more.
    rig.refuse(
        &ix::reserve(&id, rig.reserve_keys(), 2_000),
        "more growth than one instruction allows",
    );
    assert_eq!(rig.marks(), [3, 5]);
}

#[test]
fn room_given_back_at_bind_returns_its_rent() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 32));
    for value in [4u64, 6] {
        rig.run(&ix::mark(&id, rig.mark_keys(), value));
    }

    // The same `realloc` that grew the tally, asked for less.
    let keeper = rig.keeper_lamports();
    let cost = rig.run(&ix::reserve(&id, rig.reserve_keys(), 8));
    assert_eq!(rig.len(), Tally::space_for(8));
    let rent = rig.rent(Tally::space_for(8));
    assert_eq!(rig.tally_lamports(), rent);
    assert_eq!(
        rig.keeper_lamports() - keeper,
        rig.rent(Tally::space_for(32)) - rent
    );
    assert_eq!(rig.marks(), [4, 6]);
    assert_eq!(rig.total(), 10);
    println!("give back 24 marks of room at bind: {cost} CU");

    // Lamports the tally holds beyond its rent are not the keeper's refund.
    rig.accounts[1].1.lamports += 5_000;
    let keeper = rig.keeper_lamports();
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 2));
    assert_eq!(
        rig.keeper_lamports() - keeper,
        rent - rig.rent(Tally::space_for(2))
    );
    assert_eq!(rig.tally_lamports(), rig.rent(Tally::space_for(2)) + 5_000);
    assert_eq!(rig.marks(), [4, 6]);

    // A tally short of its old rent is never taken below its new one.
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 16));
    let floor = rig.rent(Tally::space_for(2));
    rig.accounts[1].1.lamports = floor + 9;
    let keeper = rig.keeper_lamports();
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 2));
    assert_eq!(rig.keeper_lamports() - keeper, 9);
    assert_eq!(rig.tally_lamports(), floor);
}

/// What every public cluster stores today: the whole price in the rate,
/// at threshold 1.0. The compiled refund has a path of its own for it, and
/// the harness default never takes it.
#[test]
fn the_refund_is_exact_under_the_live_rent() {
    const RATE: u64 = 5_080;
    let Some(mut rig) = Rig::open_under(Some((RATE, 1.0))) else {
        return;
    };
    let id = rig.id;
    assert_eq!(rig.tally_lamports(), (128 + Tally::LEN as u64) * RATE);
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 32));
    rig.run(&ix::mark(&id, rig.mark_keys(), 4));

    // Through the context's `realloc`.
    let keeper = rig.keeper_lamports();
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 8));
    assert_eq!(rig.keeper_lamports() - keeper, 24 * MARK as u64 * RATE);
    assert_eq!(rig.tally_lamports(), rig.rent(Tally::space_for(8)));

    // Through `resize_paid_by`, with a deposit that stays where it is.
    rig.accounts[1].1.lamports += 5_000;
    let keeper = rig.keeper_lamports();
    rig.run(&ix::trim(&id, rig.mark_keys()));
    assert_eq!(rig.keeper_lamports() - keeper, 7 * MARK as u64 * RATE);
    assert_eq!(rig.tally_lamports(), rig.rent(Tally::space_for(1)) + 5_000);

    // A tally short of its old rent is never taken below its new one.
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 16));
    let floor = rig.rent(Tally::space_for(1));
    rig.accounts[1].1.lamports = floor + 9;
    let keeper = rig.keeper_lamports();
    rig.run(&ix::trim(&id, rig.mark_keys()));
    assert_eq!(rig.keeper_lamports() - keeper, 9);
    assert_eq!(rig.tally_lamports(), floor);
    assert_eq!(rig.marks(), [4]);
}

/// A threshold above 2.0 is one no cluster has stored, and under it the
/// minimum is a balance no account holds. Nothing is spare, so a shrink
/// returns nothing, and a `realloc` is refused whole.
#[test]
fn a_threshold_no_cluster_stores_moves_no_rent() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 8));
    rig.run(&ix::mark(&id, rig.mark_keys(), 9));
    let rate = rig.svm.mollusk_mut().rent().lamports_per_byte;
    store_rent(&mut rig.svm, rate, 3.0);

    rig.refuse(
        &ix::reserve(&id, rig.reserve_keys(), 2),
        "a realloc under a rent that cannot be met",
    );

    let (keeper, tally) = (rig.keeper_lamports(), rig.tally_lamports());
    rig.run(&ix::trim(&id, rig.mark_keys()));
    assert_eq!(rig.len(), Tally::space_for(1));
    assert_eq!(rig.keeper_lamports(), keeper);
    assert_eq!(rig.tally_lamports(), tally);
    assert_eq!(rig.marks(), [9]);
}

#[test]
fn trimming_returns_the_rent_of_the_room_dropped() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 32));
    for value in [1u64, 2, 3] {
        rig.run(&ix::mark(&id, rig.mark_keys(), value));
    }
    assert_eq!(rig.len(), Tally::space_for(32));

    let keeper = rig.keeper_lamports();
    let cost = rig.run(&ix::trim(&id, rig.mark_keys()));
    assert_eq!(rig.len(), Tally::space_for(3));
    let rent = rig.rent(Tally::space_for(3));
    assert_eq!(rig.tally_lamports(), rent);
    assert_eq!(
        rig.keeper_lamports() - keeper,
        rig.rent(Tally::space_for(32)) - rent
    );
    assert_eq!(rig.marks(), [1, 2, 3]);
    assert_eq!(rig.total(), 6);
    println!("trim 29 marks of room: {cost} CU");

    // Nothing to trim is nothing to do.
    let keeper = rig.keeper_lamports();
    rig.run(&ix::trim(&id, rig.mark_keys()));
    assert_eq!(rig.len(), Tally::space_for(3));
    assert_eq!(rig.keeper_lamports(), keeper);

    // Lamports the tally holds beyond its rent are not the keeper's refund.
    rig.run(&ix::reserve(&id, rig.reserve_keys(), 8));
    rig.accounts[1].1.lamports += 5_000;
    let keeper = rig.keeper_lamports();
    rig.run(&ix::trim(&id, rig.mark_keys()));
    assert_eq!(
        rig.keeper_lamports() - keeper,
        rig.rent(Tally::space_for(8)) - rig.rent(Tally::space_for(3))
    );
    assert_eq!(rig.tally_lamports(), rig.rent(Tally::space_for(3)) + 5_000);
}

#[test]
fn growing_held_costs_less_than_growing_between_borrows() {
    let Some(mut held) = Rig::open() else { return };
    let Some(mut unheld) = Rig::open() else {
        return;
    };
    let (held_id, unheld_id) = (held.id, unheld.id);

    for value in [21u64, 34, 55] {
        let keeper = unheld.keeper_lamports();
        let len = unheld.len();
        let held_cost = held.run(&ix::mark(&held_id, held.mark_keys(), value));
        let unheld_cost = unheld.run(&ix::mark_unheld(&unheld_id, unheld.unheld_keys(), value));

        // Both ways write the same tally, and the wallet pays the same.
        assert_eq!(held.len(), unheld.len());
        assert_eq!(held.marks(), unheld.marks());
        assert_eq!(held.total(), unheld.total());
        assert_eq!(held.tally_lamports(), unheld.tally_lamports());
        assert_eq!(
            keeper - unheld.keeper_lamports(),
            unheld.rent(len + MARK) - unheld.rent(len)
        );
        println!("growing mark: held {held_cost} CU, between borrows {unheld_cost} CU");
        assert!(
            held_cost <= unheld_cost,
            "held {held_cost} > between borrows {unheld_cost}"
        );
    }

    // With room already there neither one resizes.
    held.run(&ix::reserve(&held_id, held.reserve_keys(), 8));
    unheld.run(&ix::reserve(&unheld_id, unheld.reserve_keys(), 8));
    let held_cost = held.run(&ix::mark(&held_id, held.mark_keys(), 89));
    let unheld_cost = unheld.run(&ix::mark_unheld(&unheld_id, unheld.unheld_keys(), 89));
    assert_eq!(held.marks(), unheld.marks());
    assert_eq!(held.marks(), [21, 34, 55, 89]);
    println!("mark with room: held {held_cost} CU, between borrows {unheld_cost} CU");
    assert!(
        held_cost <= unheld_cost,
        "held {held_cost} > between borrows {unheld_cost}"
    );
}

/// A program's panic handler prints nothing. An index the compiler cannot
/// prove in range still links the code that would print it, because the
/// panic builds its message first: about 5 KB of number formatting, paid
/// once, by any program with one such index. `mark` wrote its slot as
/// `tail[at]` and this program was 24,184 bytes. With `tail.get_mut(at)` it
/// is under 18,000. The table the formatter reads its digits from is how
/// to tell which one was built.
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

#[test]
fn only_the_keeper_grows_the_tally() {
    let Some(mut rig) = Rig::open() else { return };
    let id = rig.id;
    rig.run(&ix::mark(&id, rig.mark_keys(), 1));

    let mut unsigned = ix::mark(&id, rig.mark_keys(), 2);
    unsigned.accounts_mut()[0].is_signer = false;
    rig.refuse(&unsigned, "the keeper did not sign");

    let mut unsigned = ix::reserve(&id, rig.reserve_keys(), 4);
    unsigned.accounts_mut()[0].is_signer = false;
    rig.refuse(&unsigned, "the keeper did not sign for the room");

    let mut readonly = ix::reserve(&id, rig.reserve_keys(), 4);
    readonly.accounts_mut()[1].is_writable = false;
    rig.refuse(&readonly, "the tally is not writable");

    // A wallet that cannot cover the rent leaves the tally as it was.
    let mut poor = ix::reserve(&id, rig.reserve_keys(), 1_000);
    let saved = rig.accounts[0].1.lamports;
    rig.accounts[0].1.lamports = 1_000;
    rig.refuse(&poor, "the wallet cannot cover the rent");
    poor.accounts_mut()[0].is_writable = false;
    rig.refuse(&poor, "the wallet is not writable");
    rig.accounts[0].1.lamports = saved;

    // A stranger cannot grow a tally it does not keep.
    let (stranger, stranger_account) = LiteSvmHarness::funded_account(1_000_000_000);
    let foreign = ix::mark(
        &id,
        MarkKeys {
            keeper: address(&stranger),
            tally: rig.tally,
        },
        9,
    );
    let result = rig.svm.process_built(
        &foreign,
        &[
            (stranger, stranger_account),
            rig.accounts[1].clone(),
            rig.accounts[2].clone(),
        ],
    );
    assert!(!result.succeeded(), "a stranger marked the tally");
    assert_eq!(result.account(1), &rig.accounts[1].1);
    assert_eq!(rig.marks(), [1]);
}
