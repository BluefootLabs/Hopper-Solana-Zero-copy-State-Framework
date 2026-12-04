//! The beacon built with `check-logs`: a refused account check says which
//! one it was, and an instruction that passes costs what it cost before.
//!
//! Two artifacts of one source. `HOPPER_ARGUMENT_FORMS_CHECK_LOGS_ELF` names
//! the build with the feature and `HOPPER_ARGUMENT_FORMS_ELF` the one
//! without. Skips unless both are set.

use hopper::prelude::Address;
use hopper_argument_forms_fixture::{beacon_program::ix, RaiseKeys, TuneKeys};
use hopper_test::{address, pubkey, LiteSvmHarness};
use solana_account::Account;
use solana_pubkey::Pubkey;

struct Rig {
    svm: LiteSvmHarness,
    id: Address,
    keys: TuneKeys,
    accounts: Vec<(Pubkey, Account)>,
}

/// Load one build and raise a beacon in it.
fn raise(variable: &str) -> Option<Rig> {
    let Ok(path) = std::env::var(variable) else {
        eprintln!("SKIPPED: {variable} is not set");
        return None;
    };
    let stem = path.strip_suffix(".so").unwrap_or(&path);
    let program_id = Pubkey::new_unique();
    let svm = LiteSvmHarness::load(&program_id, stem)
        .unwrap_or_else(|| panic!("could not load requested ELF {path}"));

    let id = address(&program_id);
    let (keeper, keeper_account) = LiteSvmHarness::funded_account(1_000_000_000);
    let (beacon, _bump) = RaiseKeys::find_beacon(&id, &address(&keeper));
    let raised = svm.process_built(
        &ix::raise(
            &id,
            RaiseKeys {
                keeper: address(&keeper),
                beacon,
            },
        ),
        &[
            (keeper, keeper_account),
            (pubkey(&beacon), Account::default()),
            LiteSvmHarness::system_program_account(),
        ],
    );
    assert!(
        raised.succeeded(),
        "raise: {:?}",
        raised.raw().program_result
    );
    Some(Rig {
        svm,
        id,
        keys: TuneKeys {
            keeper: address(&keeper),
            beacon,
        },
        accounts: vec![
            (keeper, raised.account(0).clone()),
            (pubkey(&beacon), raised.account(1).clone()),
        ],
    })
}

/// The lines the program itself logged, without the runtime's framing.
fn program_lines(svm: &LiteSvmHarness) -> Vec<String> {
    svm.logs()
        .into_iter()
        .filter_map(|line| line.strip_prefix("Program log: ").map(str::to_string))
        .collect()
}

#[test]
fn a_refused_check_logs_its_name() {
    let Some(mut rig) = raise("HOPPER_ARGUMENT_FORMS_CHECK_LOGS_ELF") else {
        return;
    };
    let (id, keys) = (rig.id, rig.keys);

    // The keeper did not sign.
    let mut unsigned = ix::interval(&id, keys, Some(1));
    unsigned.accounts_mut()[0].is_signer = false;
    rig.svm.capture_logs();
    let result = rig.svm.process_built(&unsigned, &rig.accounts);
    assert!(!result.succeeded());
    assert_eq!(program_lines(&rig.svm), ["Tune.keeper failed: signer"]);

    // The beacon was passed read-only.
    let mut readonly = ix::interval(&id, keys, Some(1));
    readonly.accounts_mut()[1].is_writable = false;
    rig.svm.capture_logs();
    let result = rig.svm.process_built(&readonly, &rig.accounts);
    assert!(!result.succeeded());
    assert_eq!(program_lines(&rig.svm), ["Tune.beacon failed: mut"]);

    // A signer that does not keep this beacon.
    let (stranger, stranger_account) = LiteSvmHarness::funded_account(1_000_000);
    let foreign = ix::interval(
        &id,
        TuneKeys {
            keeper: address(&stranger),
            beacon: keys.beacon,
        },
        Some(1),
    );
    rig.svm.capture_logs();
    let result = rig.svm.process_built(
        &foreign,
        &[(stranger, stranger_account), rig.accounts[1].clone()],
    );
    assert!(!result.succeeded());
    assert_eq!(program_lines(&rig.svm), ["Tune.beacon failed: seeds"]);

    // An account another program owns in the beacon's place.
    let mut foreign_owner = rig.accounts.clone();
    foreign_owner[1].1.owner = Pubkey::new_unique();
    rig.svm.capture_logs();
    let result = rig
        .svm
        .process_built(&ix::interval(&id, keys, Some(1)), &foreign_owner);
    assert!(!result.succeeded());
    assert_eq!(
        program_lines(&rig.svm),
        ["Tune.beacon failed: owner and layout"]
    );

    // An instruction that passes logs nothing.
    rig.svm.capture_logs();
    let result = rig
        .svm
        .process_built(&ix::interval(&id, keys, Some(1)), &rig.accounts);
    assert!(result.succeeded(), "{:?}", result.raw().program_result);
    assert!(program_lines(&rig.svm).is_empty());
}

#[test]
fn a_passing_instruction_pays_nothing_for_the_names() {
    let (Some(named), Some(plain)) = (
        raise("HOPPER_ARGUMENT_FORMS_CHECK_LOGS_ELF"),
        raise("HOPPER_ARGUMENT_FORMS_ELF"),
    ) else {
        return;
    };

    let mut rows = Vec::new();
    for rig in [&named, &plain] {
        let (id, keys) = (rig.id, rig.keys);
        let set = rig
            .svm
            .process_built(&ix::interval(&id, keys, Some(40)), &rig.accounts);
        let name = rig.svm.process_built(
            &ix::name::<64>(&id, keys, "north light").unwrap(),
            &rig.accounts,
        );
        assert!(set.succeeded() && name.succeeded());

        let mut unsigned = ix::interval(&id, keys, Some(1));
        unsigned.accounts_mut()[0].is_signer = false;
        let refused = rig.svm.process_built(&unsigned, &rig.accounts);
        assert!(!refused.succeeded());

        rows.push((
            rig.svm.elf_bytes(),
            set.compute_units(),
            name.compute_units(),
            refused.compute_units(),
        ));
    }
    let (named, plain) = (rows[0], rows[1]);
    println!(
        "check-logs  bytes {:>6}  interval {:>4}  name {:>4}  refused signer {:>4}",
        named.0, named.1, named.2, named.3
    );
    println!(
        "default     bytes {:>6}  interval {:>4}  name {:>4}  refused signer {:>4}",
        plain.0, plain.1, plain.2, plain.3
    );

    // A name is a constant that only the refusing branch of its check
    // reads. The passing path runs the same checks, laid out a little
    // differently, so it may come out a unit or two under.
    assert!(
        named.1 <= plain.1,
        "interval: {} against {}",
        named.1,
        plain.1
    );
    assert!(named.2 <= plain.2, "name: {} against {}", named.2, plain.2);
}
