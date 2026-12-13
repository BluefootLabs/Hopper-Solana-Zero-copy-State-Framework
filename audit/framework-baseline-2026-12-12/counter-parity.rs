use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

fn main() {
    let id = Pubkey::new_from_array([73; 32]);
    let state = Pubkey::new_from_array([21; 32]);
    let owner = Pubkey::new_from_array([22; 32]);
    let extra = Pubkey::new_from_array([23; 32]);
    let vms: Vec<_> = std::env::args()
        .skip(1)
        .map(|path| {
            let mut vm = Mollusk::default();
            vm.add_program_with_loader_and_elf(&id, &LOADER_V3, &std::fs::read(path).unwrap());
            vm
        })
        .collect();
    assert_eq!(vms.len(), 2);
    for case in [
        "increment",
        "trailing",
        "overflow",
        "missing_signer",
        "wrong_authority",
        "readonly",
        "wrong_owner",
        "bad_discriminator",
        "bad_version",
        "bad_fingerprint",
        "short_state",
        "missing_account",
        "extra_account",
        "empty_instruction",
        "unknown_selector",
    ] {
        let mut counter = Account::new(10_000_000, 56, &id);
        counter.data[0] = 1;
        counter.data[1] = 1;
        counter.data[4..12].copy_from_slice(&[0xe7, 0xee, 0x31, 0xed, 0xd7, 0xe5, 0x52, 0x9c]);
        counter.data[12..16].copy_from_slice(&1_u32.to_le_bytes());
        counter.data[16..48].copy_from_slice(owner.as_ref());
        counter.data[48..56].copy_from_slice(&41_u64.to_le_bytes());
        let mut metas = vec![
            AccountMeta::new(state, false),
            AccountMeta::new_readonly(owner, true),
        ];
        let mut data = vec![0];
        match case {
            "trailing" => data.resize(257, 0xff),
            "overflow" => counter.data[48..56].fill(255),
            "missing_signer" => metas[1].is_signer = false,
            "wrong_authority" => counter.data[16..48].fill(0),
            "readonly" => metas[0].is_writable = false,
            "wrong_owner" => counter.owner = owner,
            "bad_discriminator" => counter.data[0] ^= 128,
            "bad_version" => counter.data[1] = 0,
            "bad_fingerprint" => counter.data[4] ^= 128,
            "short_state" => counter.data.truncate(55),
            "missing_account" => metas.truncate(1),
            "extra_account" => metas.push(AccountMeta::new_readonly(extra, false)),
            "empty_instruction" => data.clear(),
            "unknown_selector" => data[0] = 1,
            _ => {}
        }
        let user = Account::new(10_000_000, 0, &Pubkey::default());
        let accounts = vec![(state, counter), (owner, user.clone()), (extra, user)];
        let ix = Instruction::new_with_bytes(id, &data, metas);
        let base = vms[0].process_instruction(&ix, &accounts);
        let trial = vms[1].process_instruction(&ix, &accounts);
        assert_eq!(base.raw_result, trial.raw_result, "{case}");
        assert_eq!(base.resulting_accounts, trial.resulting_accounts, "{case}");
        let mut expected = accounts.clone();
        if matches!(case, "increment" | "trailing") {
            assert!(base.raw_result.is_ok(), "{case}: {:?}", base.raw_result);
            expected[0].1.data[48..56].copy_from_slice(&42_u64.to_le_bytes());
        } else {
            assert!(base.raw_result.is_err(), "{case}");
        }
        assert_eq!(base.resulting_accounts, expected, "{case}");
        println!(
            "{case}|{:?}|{}|{}",
            base.raw_result, base.compute_units_consumed, trial.compute_units_consumed
        );
    }
}
