//! Compute units of the tail lab's update instructions under Mollusk.
//!
//! Points at `target/deploy/hopper_tail_lab.so` unless `HOPPER_TAIL_LAB_ELF`
//! names another artifact stem, so two builds of the program can be
//! measured with the same instructions. Skips without an artifact.

use hopper_test::{fixtures, LiteSvmHarness};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

const NOTE_BODY_MAX: usize = 160;

fn bounded(text: &str) -> Vec<u8> {
    let mut out = (text.len() as u16).to_le_bytes().to_vec();
    out.extend_from_slice(text.as_bytes());
    out
}

fn assert_note(
    account: &Account,
    original: &Account,
    revision: u64,
    reviewers: &[Pubkey],
    label: &str,
    body: &str,
) {
    let mut expected = bounded(label);
    expected.extend((reviewers.len() as u16).to_le_bytes());
    for reviewer in reviewers {
        expected.extend(reviewer.to_bytes());
    }
    expected.extend(body.as_bytes());
    assert_eq!(account.owner, original.owner);
    assert_eq!(account.data.len(), original.data.len());
    assert_eq!(&account.data[..48], &original.data[..48]);
    assert_eq!(&account.data[48..56], &revision.to_le_bytes());
    assert_eq!(
        &account.data[56..60],
        &(expected.len() as u32).to_le_bytes()
    );
    assert_eq!(&account.data[60..60 + expected.len()], expected);
}

#[test]
fn update_instructions_cost() {
    let requested = std::env::var("HOPPER_TAIL_LAB_ELF");
    let required = requested.is_ok();
    let stem = requested.unwrap_or_else(|_| "../../target/deploy/hopper_tail_lab".to_string());
    let program_id = Pubkey::new_unique();
    let Some(mut svm) = LiteSvmHarness::load(&program_id, &stem) else {
        assert!(!required, "could not load requested ELF {stem}.so");
        eprintln!("SKIPPED: build {stem}.so first");
        return;
    };
    let features = &svm.mollusk_mut().feature_set();
    assert!(features.account_data_direct_mapping && features.virtual_address_space_adjustments);
    let authority = Pubkey::new_unique();
    let note = Pubkey::new_unique();
    let (system, system_account) = LiteSvmHarness::system_program_account();

    let body = "x".repeat(NOTE_BODY_MAX);
    let mut init = vec![0u8];
    init.extend(bounded("audit"));
    init.extend(bounded(&body));
    let result = svm.process(
        &Instruction::new_with_bytes(
            program_id,
            &init,
            vec![
                AccountMeta::new(authority, true),
                AccountMeta::new(note, true),
                AccountMeta::new_readonly(system, false),
            ],
        ),
        &[
            (authority, fixtures::wallet(1_000_000_000)),
            (note, Account::empty(0, &system)),
            (system, system_account),
        ],
    );
    assert!(
        result.succeeded(),
        "init_note failed: {:?}",
        result.raw().program_result
    );
    let note_account = result.account(1).clone();
    let authority_account = result.account(0).clone();

    let reviewer = Pubkey::new_unique();
    let mut add = vec![2u8];
    add.extend_from_slice(reviewer.as_ref());
    svm.capture_logs();
    let add_ix = Instruction::new_with_bytes(
        program_id,
        &add,
        vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(note, false),
        ],
    );
    let result = svm.process(
        &add_ix,
        &[
            (authority, authority_account.clone()),
            (note, note_account.clone()),
        ],
    );
    assert!(result.succeeded(), "add_reviewer failed: {:?}", svm.logs());
    let add_cu = result.compute_units();
    let after_add = result.account(1).clone();

    let reviewers = [authority, reviewer];
    assert_eq!(note_account.owner, program_id);
    assert_note(&after_add, &note_account, 1, &reviewers, "audit", &body);

    let duplicate = svm.process(
        &add_ix,
        &[
            (authority, authority_account.clone()),
            (note, after_add.clone()),
        ],
    );
    assert!(duplicate.succeeded());
    assert_note(
        duplicate.account(1),
        &note_account,
        2,
        &reviewers,
        "audit",
        &body,
    );
    println!(
        "TAIL_LAB_CU case=duplicate add_reviewer={} elf={stem}",
        duplicate.compute_units()
    );

    for (case, label, body_len) in [("shrink", "ops", 120), ("grow", "reviewed", 160)] {
        let body = "y".repeat(body_len);
        let mut rewrite = vec![1u8];
        rewrite.extend(bounded(label));
        rewrite.extend(bounded(&body));
        let result = svm.process(
            &Instruction::new_with_bytes(
                program_id,
                &rewrite,
                vec![
                    AccountMeta::new_readonly(authority, true),
                    AccountMeta::new(note, false),
                ],
            ),
            &[
                (authority, authority_account.clone()),
                (note, after_add.clone()),
            ],
        );
        assert!(result.succeeded(), "rewrite_note failed: {:?}", svm.logs());
        assert_note(
            result.account(1),
            &note_account,
            2,
            &reviewers,
            label,
            &body,
        );
        println!(
            "TAIL_LAB_CU case={case} add_reviewer={add_cu} rewrite_note={} elf={stem}",
            result.compute_units()
        );
    }
}
