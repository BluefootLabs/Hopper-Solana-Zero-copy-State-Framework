//! Replay invalid instructions on the same pair of ten-byte counters.
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

const PROGRAM: Pubkey = Pubkey::from_str_const("GJQcuWrT2f3f4KNuJcXhhwUa1ZQTYbxzzJ1hotzKu8hS");
const KEEPER: Pubkey = Pubkey::new_from_array([1; 32]);

fn vm(path: &str) -> Mollusk {
    let mut vm = Mollusk::default();
    vm.sysvars_mut().rent.lamports_per_byte = 2_575;
    vm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &std::fs::read(path).unwrap());
    vm
}

fn main() {
    let paths: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(paths.len(), 2);
    let original = vm(&paths[0]);
    let port = vm(&paths[1]);
    let check = |label: &str, expected: &str, ix: Instruction, accounts: Vec<(Pubkey, Account)>| {
        let a = original.process_instruction(&ix, &accounts);
        let b = port.process_instruction(&ix, &accounts);
        assert_eq!(a.raw_result, b.raw_result, "{label}");
        let error = format!("{:?}", a.raw_result.unwrap_err());
        assert_eq!(error, expected, "{label}");
        assert_eq!(a.resulting_accounts, accounts, "{label}");
        assert_eq!(b.resulting_accounts, accounts, "{label}");
        println!(
            "REFUSAL {label} {error} {} {}",
            a.compute_units_consumed, b.compute_units_consumed
        );
    };
    let blank = Account {
        lamports: 1_000_000,
        ..Account::default()
    };
    for count in [8, 32, 64] {
        let accounts: Vec<_> = (1..=count)
            .map(|i| (Pubkey::new_from_array([i; 32]), blank.clone()))
            .collect();
        let ix = Instruction {
            program_id: PROGRAM,
            accounts: accounts
                .iter()
                .map(|(key, _)| AccountMeta::new_readonly(*key, false))
                .collect(),
            data: Vec::new(),
        };
        check(
            &format!("empty-{count}"),
            "InvalidInstructionData",
            ix,
            accounts,
        );
    }

    let (counter, bump) = Pubkey::find_program_address(&[b"counter", KEEPER.as_ref()], &PROGRAM);
    for (label, expected) in [
        ("selector", "InvalidInstructionData"),
        ("missing", "NotEnoughAccountKeys"),
        ("unsigned", "MissingRequiredSignature"),
        ("foreign", "IncorrectProgramId"),
        ("short", "InvalidAccountData"),
        ("long", "InvalidAccountData"),
        ("discriminator", "InvalidAccountData"),
        ("address", "InvalidSeeds"),
        ("bump", "InvalidSeeds"),
        ("overflow", "ArithmeticOverflow"),
    ] {
        let mut state = Account {
            owner: PROGRAM,
            data: vec![1, bump],
            ..blank.clone()
        };
        state.data.resize(10, 0);
        let mut key = counter;
        match label {
            "foreign" => state.owner = Pubkey::default(),
            "short" => state.data.truncate(9),
            "long" => state.data.push(0),
            "discriminator" => state.data[0] ^= 1,
            "address" => key = Pubkey::new_from_array([77; 32]),
            "bump" => state.data[1] ^= 1,
            "overflow" => state.data[2..].copy_from_slice(&u64::MAX.to_le_bytes()),
            _ => {}
        }
        let mut accounts = vec![(KEEPER, blank.clone())];
        let mut ix = Instruction {
            program_id: PROGRAM,
            accounts: vec![AccountMeta::new_readonly(KEEPER, label != "unsigned")],
            data: vec![if label == "selector" { 9 } else { 1 }],
        };
        if label != "missing" {
            accounts.push((key, state));
            ix.accounts.push(AccountMeta::new(key, false));
        }
        check(label, expected, ix, accounts);
    }
}
