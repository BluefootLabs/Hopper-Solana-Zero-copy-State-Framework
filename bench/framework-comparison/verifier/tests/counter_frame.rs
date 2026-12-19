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
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const HEADER: usize = if cfg!(feature = "wide-header") {
    16
} else if cfg!(feature = "header12") {
    12
} else if cfg!(feature = "header11") {
    11
} else if cfg!(feature = "header10") {
    10
} else if cfg!(feature = "header0") {
    0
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

const WORD: &[u8] = b"counter";

fn load(variable: &str) -> (Mollusk, Vec<u8>) {
    let path = std::env::var(variable).unwrap_or_else(|_| panic!("set {variable}"));
    let mut vm = Mollusk::default();
    let elf = std::fs::read(path).unwrap();
    vm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
    let seed = if HEADER == 0 {
        // The bound first seed is one constant in each counter image.
        let mut found = elf.windows(WORD.len() + 8).filter(|s| s.starts_with(WORD));
        let seed = found.next().expect("missing bound counter seed");
        assert!(found.next().is_none(), "ambiguous bound counter seed");
        seed
    } else {
        WORD
    };
    (vm, seed.to_vec())
}

#[test]
#[ignore = "requires the control and candidate counter ELFs"]
fn checked_creation_and_counter_refusals_match() {
    let (control, seed) = load("HOPPER_COUNTER_CONTROL_SBF");
    let (candidate, other) = load("HOPPER_COUNTER_FIXTURE_SBF");
    assert_eq!(seed, other, "the update must address the same counter");
    let (key, bump) = Pubkey::find_program_address(&[&seed, PAYER.as_ref()], &PROGRAM);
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
        after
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
    let created = check("create", &create, &empty, true).resulting_accounts;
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
        let result = check(label, &create, &funded, true).resulting_accounts;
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
        let after = check(&format!("trailing {extra}"), &padded, current, true).resulting_accounts;
        assert_eq!(&after[1].1.data[COUNT_AT..], &1u64.to_le_bytes());
    }
    let next = check("update", &update, current, true).resulting_accounts;
    assert_eq!(&next[1].1.data[COUNT_AT..], &1u64.to_le_bytes());
    for (byte, mask) in layout_bits::header_mutations(HEADER) {
        let mut changed = current.to_vec();
        changed[1].1.data[byte] ^= mask;
        let label = format!("fingerprint byte {byte}, mask {mask:#04x}");
        let result = check(&label, &update, &changed, false);
        assert_eq!(
            result.raw_result,
            Err(InstructionError::InvalidAccountData),
            "{label}"
        );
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
        } else if offset >= HEADER.saturating_sub(8) && HEADER != 16 {
            format!("fingerprint {}", offset - HEADER.saturating_sub(8))
        } else {
            format!("byte {offset}")
        };
        let result = check(&label, &update, &changed, flags).resulting_accounts;
        if flags {
            assert_eq!(result[1].1.data[offset], changed[1].1.data[offset]);
        }
    }
    if HEADER == 0 {
        // Use a valid PDA and its own bump for every alternate seed. A
        // rejection must come from checking the layout-bound address.
        let refuse = |label: &str, other: &[u8]| {
            let (wrong, other_bump) =
                Pubkey::find_program_address(&[other, PAYER.as_ref()], &PROGRAM);
            assert_ne!(wrong, key);
            let mut ix = update.clone();
            ix.accounts[1].pubkey = wrong;
            let mut input = current.to_vec();
            input[1].0 = wrong;
            input[1].1.data[0] = other_bump;
            let result = check(label, &ix, &input, false);
            assert_eq!(
                result.raw_result,
                Err(InstructionError::InvalidSeeds),
                "{label}"
            );
        };
        refuse("unbound address", WORD);
        for (byte, mask) in layout_bits::mutations(8) {
            let mut changed = seed.clone();
            changed[WORD.len() + byte] ^= mask;
            refuse(&format!("bound byte {byte}, mask {mask:#04x}"), &changed);
        }
        let mut longer = current.to_vec();
        longer[1].1.data.push(0);
        let result = check("extra account byte", &update, &longer, false);
        assert_eq!(result.raw_result, Err(InstructionError::InvalidAccountData));
    } else {
        let mut legacy = current.to_vec();
        if matches!(HEADER, 9 | 10) {
            let control = HEADER.saturating_sub(9);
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
    }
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
