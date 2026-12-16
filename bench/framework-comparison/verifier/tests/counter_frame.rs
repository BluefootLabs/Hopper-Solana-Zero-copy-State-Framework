//! Compare creation, prefunding, updates and refusals across two counter builds.
//! Supply both sBPF images through the two environment variables below.
#[path = "support/layout_bits.rs"]
mod layout_bits;

use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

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
const COUNT_AT: usize = HEADER + 1;
const EPOCH: core::ops::Range<usize> = match HEADER {
    16 => 12..16,
    12 => 2..4,
    11 => 2..3,
    _ => 0..0,
};

const PROGRAM: Pubkey = Pubkey::from_str_const("GJQcuWrT2f3f4KNuJcXhhwUa1ZQTYbxzzJ1hotzKu8hS");
const PAYER: Pubkey = Pubkey::new_from_array([1; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);

fn load(variable: &str) -> Mollusk {
    let path = std::env::var(variable).unwrap_or_else(|_| panic!("set {variable}"));
    let mut vm = Mollusk::default();
    vm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &std::fs::read(path).unwrap());
    vm
}

#[test]
#[ignore = "requires the control and candidate counter ELFs"]
fn checked_creation_and_counter_refusals_match() {
    let control = load("HOPPER_COUNTER_CONTROL_SBF");
    let candidate = load("HOPPER_COUNTER_FIXTURE_SBF");
    let (key, bump) = Pubkey::find_program_address(&[b"counter", PAYER.as_ref()], &PROGRAM);
    let check = |label: &str, ix: &Instruction, input: &[(Pubkey, Account)], success: bool| {
        let before = control.process_instruction(ix, input);
        let after = candidate.process_instruction(ix, input);
        assert_eq!(before.raw_result, after.raw_result, "{label}");
        assert!(
            after.compute_units_consumed <= before.compute_units_consumed,
            "{label}: CU increased from {} to {}",
            before.compute_units_consumed,
            after.compute_units_consumed,
        );
        assert_eq!(after.raw_result.is_ok(), success, "{label}");
        assert_eq!(
            before.resulting_accounts, after.resulting_accounts,
            "{label}"
        );
        if !success {
            assert_eq!(after.resulting_accounts, input, "{label}");
        }
        println!(
            "counter-frame {}",
            serde_json::json!({
                "case": label, "result": format!("{:?}", after.raw_result),
                "controlCu": before.compute_units_consumed, "candidateCu": after.compute_units_consumed,
            })
        );
        after.resulting_accounts
    };
    let empty = [
        (PAYER, Account::empty(1_000_000_000, &SYSTEM)),
        (key, Account::default()),
        keyed_account_for_system_program(),
    ];
    let create = Instruction::new_with_bytes(
        PROGRAM,
        &[0, bump],
        vec![
            AccountMeta::new(PAYER, true),
            AccountMeta::new(key, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ],
    );
    for (label, data) in [
        ("empty", vec![]),
        ("short", vec![0]),
        ("long", vec![0, bump, 0]),
    ] {
        check(
            label,
            &Instruction {
                data,
                ..create.clone()
            },
            &empty,
            false,
        );
    }
    let mut unsigned = create.clone();
    unsigned.accounts[0].is_signer = false;
    check("unsigned create", &unsigned, &empty, false);
    let created = check("create", &create, &empty, true);
    assert_eq!(created[1].1.data.len(), COUNT_AT + 8);
    assert_eq!(created[1].1.data[HEADER], bump);
    let minimum = created[1].1.lamports;
    for (label, balance) in [
        ("one lamport", 1),
        ("one short", minimum - 1),
        ("fully funded", minimum),
        ("overfunded", minimum + 1),
        ("large surplus", u64::from(u32::MAX) + 1),
    ] {
        let mut funded = empty.clone();
        funded[1].1.lamports = balance;
        let result = check(label, &create, &funded, true);
        assert_eq!(result[1].1.lamports, minimum.max(balance), "{label}");
        assert_eq!(result[1].1.data, created[1].1.data, "{label}");
        assert_eq!(
            funded[0].1.lamports - result[0].1.lamports,
            minimum.saturating_sub(balance),
            "{label}"
        );
    }
    check("occupied", &create, &created, false);
    let update = Instruction::new_with_bytes(
        PROGRAM,
        &[1],
        vec![
            AccountMeta::new_readonly(PAYER, true),
            AccountMeta::new(key, false),
        ],
    );
    let current = &created[..2];
    // A count of two is short for creation. Three is excessive for an
    // update. These two refusals must stay distinct even when merged.
    for (label, ix, count) in [
        ("short create list", &create, 2),
        ("long create list", &create, 4),
        ("short update list", &update, 1),
        ("long update list", &update, 3),
    ] {
        let mut altered = ix.clone();
        altered
            .accounts
            .resize(count, AccountMeta::new_readonly(SYSTEM, false));
        check(label, &altered, &created, false);
        altered.data.clear();
        check(&format!("empty with {label}"), &altered, &created, false);
    }
    // A repeated slot in the pointer table must resolve to the original
    // record, including the privileges the runtime combines for that key.
    let mut duplicate = update.clone();
    duplicate.accounts[1].pubkey = PAYER;
    check("duplicate payer", &duplicate, &current[..1], false);
    let mut duplicate = update.clone();
    duplicate.accounts[0].pubkey = key;
    check("duplicate counter", &duplicate, &current[1..], false);
    for offset in [0, 8, 16, 24, 31] {
        let mut changed = current.to_vec();
        let mut owner = PROGRAM.to_bytes();
        owner[offset] ^= 1;
        changed[1].1.owner = Pubkey::new_from_array(owner);
        check(&format!("owner byte {offset}"), &update, &changed, false);
    }
    // The instruction may have trailing bytes. Exercise every alignment
    // of the program ID before the runtime's account table.
    for extra in 1..=8 {
        let mut padded = update.clone();
        padded.data.resize(1 + extra, 0xaa);
        let after = check(&format!("trailing {extra}"), &padded, current, true);
        assert_eq!(&after[1].1.data[COUNT_AT..], &1u64.to_le_bytes());
    }
    let next = check("update", &update, current, true);
    assert_eq!(&next[1].1.data[COUNT_AT..], &1u64.to_le_bytes());
    for (byte, mask) in layout_bits::header_mutations(HEADER) {
        let mut changed = current.to_vec();
        changed[1].1.data[byte] ^= mask;
        let before = control.process_instruction(&update, &changed);
        let after = candidate.process_instruction(&update, &changed);
        assert_eq!(
            after.raw_result,
            Err(solana_instruction_error::InstructionError::InvalidAccountData),
            "fingerprint byte {byte}, mask {mask:#04x}"
        );
        assert_eq!(before.raw_result, after.raw_result);
        assert_eq!(before.resulting_accounts, changed);
        assert_eq!(after.resulting_accounts, changed);
        assert!(after.compute_units_consumed <= before.compute_units_consumed);
    }
    for offset in 0..=HEADER {
        let mut changed = current.to_vec();
        // Flags are mutable metadata. The low epoch byte must change
        // to a value other than zero, which denotes legacy epoch one.
        let is_epoch = EPOCH.contains(&offset);
        changed[1].1.data[offset] ^= if is_epoch && offset == EPOCH.start {
            2
        } else {
            1
        };
        let flags = HEADER == 16 && matches!(offset, 2 | 3);
        let label = if offset == HEADER {
            "bump".to_owned()
        } else if is_epoch && HEADER == 11 {
            "packed epoch".to_owned()
        } else if offset >= HEADER - 8 && HEADER != 16 {
            format!("fingerprint {}", offset - (HEADER - 8))
        } else {
            format!("byte {offset}")
        };
        let result = check(&label, &update, &changed, flags);
        if flags {
            assert_eq!(result[1].1.data[offset], changed[1].1.data[offset]);
        }
    }
    let mut legacy = current.to_vec();
    if HEADER <= 10 {
        let control = HEADER - 9;
        assert_eq!(legacy[1].1.data[control] >> 6, 1);
        if HEADER == 9 {
            let mut version = current.to_vec();
            version[1].1.data[0] ^= 8;
            check("version", &update, &version, false);
        }
        let mut invalid = current.to_vec();
        invalid[1].1.data[control] |= 0x80;
        check("packed epoch", &update, &invalid, false);
        legacy[1].1.data[control] &= 0x3f;
    } else {
        legacy[1].1.data[EPOCH].fill(0);
    }
    check("legacy epoch", &update, &legacy, true);
    let mut changed = current.to_vec();
    changed[1].1.owner = SYSTEM;
    check("owner", &update, &changed, false);
    let mut unsigned = update.clone();
    unsigned.accounts[0].is_signer = false;
    check("unsigned update", &unsigned, current, false);
    let mut readonly = update.clone();
    readonly.accounts[1].is_writable = false;
    check("readonly", &readonly, current, false);
    let mut truncated = current.to_vec();
    truncated[1].1.data.pop();
    check("truncated account", &update, &truncated, false);
    for missing in 2..=8 {
        let mut changed = current.to_vec();
        changed[1].1.data.truncate(COUNT_AT + 8 - missing);
        check(&format!("count short {missing}"), &update, &changed, false);
    }
    let mut full = current.to_vec();
    full[1].1.data[COUNT_AT..].copy_from_slice(&u64::MAX.to_le_bytes());
    check("overflow", &update, &full, false);
}
