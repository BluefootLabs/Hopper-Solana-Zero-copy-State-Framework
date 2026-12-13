//! The beacon on the compiled program: what each argument form accepts,
//! what it refuses, and what it costs next to the same decoding by hand.
//!
//! Every instruction here comes from the program's own builders. The
//! account order, the flags, the discriminators and the argument bytes are
//! the ones `#[program]` and `#[derive(Accounts)]` declare.
//!
//! Points at `target/deploy/hopper_argument_forms_fixture.so` unless
//! `HOPPER_ARGUMENT_FORMS_ELF` names another artifact. Skips without one.

use hopper::ix::Built;
use hopper::prelude::{Address, BoundedStr};
use hopper_argument_forms_fixture::{beacon_program::ix, RaiseKeys, TuneKeys, NAME_MAX};
use hopper_test::{address, pubkey, HarnessResult, LiteSvmHarness};
use solana_account::Account;
use solana_pubkey::Pubkey;

/// Where the beacon's fields start, after the 16-byte header.
const EVERY: usize = 16;
const TIMED: usize = 24;
const NAME_LEN: usize = 25;
const NAME: usize = 26;

struct Rig {
    svm: LiteSvmHarness,
    id: Address,
    keys: TuneKeys,
    accounts: Vec<(Pubkey, Account)>,
}

impl Rig {
    /// Load the program and raise one beacon with the generated builder.
    fn raise() -> Option<Self> {
        let requested = std::env::var("HOPPER_ARGUMENT_FORMS_ELF");
        let required = requested.is_ok();
        let path = requested.unwrap_or_else(|_| {
            "../../../target/deploy/hopper_argument_forms_fixture.so".to_string()
        });
        let stem = path.strip_suffix(".so").unwrap_or(&path);
        let program_id = Pubkey::new_unique();
        let Some(svm) = LiteSvmHarness::load(&program_id, stem) else {
            assert!(!required, "could not load requested ELF {path}");
            eprintln!("SKIPPED: build {path} first");
            return None;
        };

        let id = address(&program_id);
        let (keeper, keeper_account) = LiteSvmHarness::funded_account(1_000_000_000);
        let (beacon, _bump) = RaiseKeys::find_beacon(&id, &address(&keeper));
        let raise = ix::raise(
            &id,
            RaiseKeys {
                keeper: address(&keeper),
                beacon,
            },
        );
        let seeded = [
            (keeper, keeper_account),
            (pubkey(&beacon), Account::default()),
            LiteSvmHarness::system_program_account(),
        ];
        let raised = svm.process_built(&raise, &seeded);
        assert!(
            raised.succeeded(),
            "raise: {:?}",
            raised.raw().program_result
        );
        assert_eq!(raised.account(1).owner, program_id);

        let accounts = vec![
            (keeper, raised.account(0).clone()),
            (pubkey(&beacon), raised.account(1).clone()),
        ];
        Some(Self {
            svm,
            id,
            keys: TuneKeys {
                keeper: address(&keeper),
                beacon,
            },
            accounts,
        })
    }

    fn beacon(&self) -> &[u8] {
        &self.accounts[1].1.data
    }

    fn name(&self) -> &[u8] {
        let data = self.beacon();
        &data[NAME..NAME + usize::from(data[NAME_LEN])]
    }

    fn interval(&self) -> Option<u64> {
        let data = self.beacon();
        let every = u64::from_le_bytes(data[EVERY..EVERY + 8].try_into().unwrap());
        (data[TIMED] == 1).then_some(every)
    }

    /// Run an instruction that has to succeed, keep what it wrote and
    /// return what it cost.
    fn run<const A: usize, const D: usize>(&mut self, instruction: &Built<A, D>) -> u64 {
        let result = self.svm.process_built(instruction, &self.accounts);
        assert!(result.succeeded(), "{:?}", result.raw().program_result);
        self.accounts[1].1 = result.account(1).clone();
        result.compute_units()
    }

    /// Run an instruction that has to be refused and leave the beacon as it
    /// was.
    fn refuse<const A: usize, const D: usize>(&self, instruction: &Built<A, D>, why: &str) {
        let result: HarnessResult = self.svm.process_built(instruction, &self.accounts);
        assert!(!result.succeeded(), "accepted: {why}");
        assert_eq!(result.account(1), &self.accounts[1].1, "wrote: {why}");
    }
}

/// The bytes `name_by_hand` reads: a two-byte length, then the text.
fn prefixed(text: &[u8]) -> Vec<u8> {
    let mut out = (text.len() as u16).to_le_bytes().to_vec();
    out.extend_from_slice(text);
    out
}

#[test]
fn a_name_arrives_as_a_string() {
    let Some(mut rig) = Rig::raise() else { return };
    let (id, keys) = (rig.id, rig.keys);
    assert_eq!(rig.name(), b"");

    let longest = "n".repeat(NAME_MAX);
    for text in ["", "north light", "caf\u{e9} \u{2693}", longest.as_str()] {
        // The three builders write the same bytes after the discriminator.
        let plain = ix::name::<64>(&id, keys, text).unwrap();
        let bounded = ix::name_bounded(&id, keys, BoundedStr::new(text).unwrap());
        let by_hand = ix::name_by_hand::<64>(&id, keys, &prefixed(text.as_bytes())).unwrap();
        assert_eq!(plain.data()[1..], bounded.data()[1..]);
        assert_eq!(plain.data()[1..], by_hand.data()[1..]);
        assert_eq!(
            [plain.data()[0], bounded.data()[0], by_hand.data()[0]],
            [1, 2, 3]
        );

        let mut cost = [0u64; 3];
        rig.run(&ix::name::<64>(&id, keys, "reset").unwrap());
        cost[0] = rig.run(&plain);
        assert_eq!(rig.name(), text.as_bytes());
        rig.run(&ix::name::<64>(&id, keys, "reset").unwrap());
        cost[1] = rig.run(&bounded);
        assert_eq!(rig.name(), text.as_bytes());
        rig.run(&ix::name::<64>(&id, keys, "reset").unwrap());
        cost[2] = rig.run(&by_hand);
        assert_eq!(rig.name(), text.as_bytes());
        println!(
            "name, {} bytes: &str {} CU, BoundedStr {} CU, by hand {} CU",
            text.len(),
            cost[0],
            cost[1],
            cost[2]
        );
        // The typed forms decode the bytes the hand-written handler
        // decodes. They do it before the accounts are bound and it does it
        // after, and with the checks folded into each handler that order
        // is a few register moves: 4 units for `&str` and 3 for
        // `BoundedStr`.
        assert!(
            cost[0] <= cost[2] + 4,
            "&str {} > by hand {} + 4",
            cost[0],
            cost[2]
        );
        assert!(
            cost[1] <= cost[2] + 3,
            "BoundedStr {} > by hand {} + 3",
            cost[1],
            cost[2]
        );
    }
    // The bytes after a shorter name are cleared.
    rig.run(&ix::name::<64>(&id, keys, "x").unwrap());
    assert_eq!(&rig.beacon()[NAME..NAME + NAME_MAX], {
        let mut expected = [0u8; NAME_MAX];
        expected[0] = b'x';
        expected
    });
}

#[test]
fn a_name_that_is_not_one_is_refused() {
    let Some(mut rig) = Rig::raise() else { return };
    let (id, keys) = (rig.id, rig.keys);
    rig.run(&ix::name::<64>(&id, keys, "kept").unwrap());

    // The bound lives in the type, so the builder cannot be handed more.
    let long = "n".repeat(NAME_MAX + 1);
    assert!(BoundedStr::<NAME_MAX>::new(&long).is_err());

    for disc in [1u8, 2, 3] {
        let form = |text: &str| {
            let mut built = ix::name::<64>(&id, keys, text).unwrap();
            built.data_mut()[0] = disc;
            built
        };

        rig.refuse(&form(&long), "a name longer than the beacon keeps");

        let mut broken = form("north light");
        broken.data_mut()[5] = 0xFF;
        rig.refuse(&broken, "bytes that are not UTF-8");

        let mut split = form("caf\u{e9}");
        // Cut the two-byte character in half by shortening the count, which
        // also leaves a byte after the string.
        split.data_mut()[1] -= 1;
        rig.refuse(&split, "a count that stops inside a character");

        let mut short = form("north light");
        short.data_mut()[1] += 1;
        rig.refuse(&short, "a count past the end of the data");

        let mut trailing = form("north light");
        trailing.data_mut()[1] -= 1;
        rig.refuse(&trailing, "a byte after the string");
    }

    // The room a caller names is checked when the instruction is built.
    assert!(ix::name::<8>(&id, keys, "north light").is_err());
    assert_eq!(rig.name(), b"kept");
}

#[test]
fn an_interval_may_be_absent() {
    let Some(mut rig) = Rig::raise() else { return };
    let (id, keys) = (rig.id, rig.keys);
    assert_eq!(rig.interval(), None);

    // One tag byte and eight value bytes either way.
    let set = ix::interval(&id, keys, Some(40));
    let clear = ix::interval(&id, keys, None);
    assert_eq!(set.data(), [&[4u8, 1][..], &40u64.to_le_bytes()].concat());
    assert_eq!(clear.data(), [4u8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        set.data()[1..],
        ix::interval_by_hand(&id, keys, 1, 40).data()[1..]
    );

    let typed_set = rig.run(&set);
    assert_eq!(rig.interval(), Some(40));
    let typed_clear = rig.run(&clear);
    assert_eq!(rig.interval(), None);
    let hand_set = rig.run(&ix::interval_by_hand(&id, keys, 1, u64::MAX));
    assert_eq!(rig.interval(), Some(u64::MAX));
    let hand_clear = rig.run(&ix::interval_by_hand(&id, keys, 0, 0));
    assert_eq!(rig.interval(), None);
    println!(
        "interval: Option<u64> {typed_set} CU set and {typed_clear} CU clear, \
         by hand {hand_set} CU set and {hand_clear} CU clear"
    );
    // A present value is one unit above two hand-decoded arguments and an
    // absent one three: the hand-written handler stores the zero it has
    // just tested, and the typed one stores `unwrap_or(0)`. Both handlers
    // are folded into the entrypoint. A typed one that keeps a frame of
    // its own reads nine above, which is the call and not the decoding.
    assert!(
        typed_set <= hand_set + 1,
        "set {typed_set} > by hand {hand_set} + 1"
    );
    assert!(
        typed_clear <= hand_clear + 3,
        "clear {typed_clear} > by hand {hand_clear} + 3"
    );

    // A present zero is not an absent value.
    rig.run(&ix::interval(&id, keys, Some(0)));
    assert_eq!(rig.interval(), Some(0));
    assert_eq!(rig.beacon()[TIMED], 1);

    for disc in [4u8, 5] {
        let form = |every: Option<u64>| {
            let mut built = ix::interval(&id, keys, every);
            built.data_mut()[0] = disc;
            built
        };
        for tag in 2..=u8::MAX {
            let mut built = form(Some(7));
            built.data_mut()[1] = tag;
            rig.refuse(&built, "a tag that is neither 0 nor 1");
        }
        for byte in 2..10 {
            let mut built = form(None);
            built.data_mut()[byte] = 1;
            rig.refuse(&built, "an absent value with a byte set");
        }
    }
    assert_eq!(rig.interval(), Some(0));
}

#[test]
fn only_the_keeper_tunes_the_beacon() {
    let Some(mut rig) = Rig::raise() else { return };
    let (id, keys) = (rig.id, rig.keys);
    rig.run(&ix::interval(&id, keys, Some(9)));

    let mut unsigned = ix::interval(&id, keys, Some(1));
    unsigned.accounts_mut()[0].is_signer = false;
    rig.refuse(&unsigned, "the keeper did not sign");

    let mut readonly = ix::interval(&id, keys, Some(1));
    readonly.accounts_mut()[1].is_writable = false;
    rig.refuse(&readonly, "the beacon is not writable");

    // Another signer cannot tune a beacon it does not keep.
    let (stranger, stranger_account) = LiteSvmHarness::funded_account(1_000_000);
    let foreign = ix::interval(
        &id,
        TuneKeys {
            keeper: address(&stranger),
            beacon: keys.beacon,
        },
        Some(1),
    );
    let result = rig.svm.process_built(
        &foreign,
        &[(stranger, stranger_account), rig.accounts[1].clone()],
    );
    assert!(!result.succeeded(), "a stranger tuned the beacon");
    assert_eq!(result.account(1), &rig.accounts[1].1);
    assert_eq!(rig.interval(), Some(9));
}
