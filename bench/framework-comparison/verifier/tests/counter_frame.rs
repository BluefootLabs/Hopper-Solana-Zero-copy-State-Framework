//! Compare the default counter before and after changing the creation call boundary.
//! Supply both sBPF images through the two environment variables below.
use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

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
        (PAYER, Account::new(1_000_000_000, 0, &SYSTEM)),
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
    assert_eq!(created[1].1.data.len(), 25);
    assert_eq!(created[1].1.data[16], bump);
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
    let next = check("update", &update, current, true);
    assert_eq!(&next[1].1.data[17..], &1u64.to_le_bytes());
    for offset in 0..=16 {
        let mut changed = current.to_vec();
        // Flags are mutable metadata. The low epoch byte must change
        // to a value other than zero, which denotes legacy epoch one.
        changed[1].1.data[offset] ^= if offset == 12 { 2 } else { 1 };
        let flags = matches!(offset, 2 | 3);
        let result = check(&format!("byte {offset}"), &update, &changed, flags);
        if flags {
            assert_eq!(result[1].1.data[offset], changed[1].1.data[offset]);
        }
    }
    let mut legacy = current.to_vec();
    legacy[1].1.data[12..16].fill(0);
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
    let mut full = current.to_vec();
    full[1].1.data[17..].copy_from_slice(&u64::MAX.to_le_bytes());
    check("overflow", &update, &full, false);
}
