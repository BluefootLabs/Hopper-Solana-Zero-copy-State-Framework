#[test]
#[ignore = "requires the managed, inspection and migration ELFs"]
fn origin_curve_matrix() {
    let mut creator = Vault::new();
    creator.svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let inspect = Vault::from_env("HOPPER_PROBE_SBF");
    let mut upgrade = Vault::from_env("HOPPER_UPGRADE_SBF");
    upgrade.svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let init = creator.initialize(Account::default());
    assert_eq!(init.raw_result, Ok(()));
    let original = account(&init, &creator.address);
    let mut word = b"vault".to_vec();
    word.extend_from_slice(&[0x2d, 0x8f, 0xa0, 0x90, 0x61, 0x5c, 0x3a, 0x68]);
    let mut accepted = 0;
    let mut on_curve = 0;
    for bump in 0..=255 {
        // Derive the raw hash even when it could never sign a CPI.
        let key = Pubkey::derive_address(&[&word, AUTHORITY.as_ref()], Some(bump), &PROGRAM);
        let checked =
            Pubkey::create_program_address(&[&word, AUTHORITY.as_ref(), &[bump]], &PROGRAM);
        let expected = match checked {
            Ok(pda) if bump != 0 => {
                assert_eq!(pda, key);
                accepted += 1;
                Ok(())
            }
            result => {
                if result.is_err() && bump != 0 {
                    on_curve += 1;
                }
                Err(InstructionError::InvalidSeeds)
            }
        };
        let read = inspect.svm.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                &[0, bump],
                vec![AccountMeta::new_readonly(key, false)],
            ),
            &[(key, original.clone())],
        );
        assert_eq!(read.raw_result, expected, "read bump {bump}");
        assert_eq!(account(&read, &key), original);
        upgrade.address = key;
        let before = [(AUTHORITY, wallet(FUNDS)), (key, original.clone())];
        let migrated = upgrade.run(&[4, bump], AUTHORITY, false, &before);
        assert_eq!(migrated.raw_result, expected, "upgrade bump {bump}");
        let after = account(&migrated, &key);
        assert_eq!(account(&migrated, &AUTHORITY), before[0].1);
        if expected.is_err() {
            assert_eq!(after, original);
        } else {
            assert_eq!(&after.data[..16], &original.data[..16]);
            assert_eq!(after.lamports, original.lamports);
            assert_eq!(after.data.len(), 49);
            assert_eq!(&after.data[47..], &[bump, 0xc2]);
        }
    }
    assert!(accepted > 0 && on_curve > 0);
    assert_eq!(accepted + on_curve, 255);
    println!(
        "curve matrix {}",
        serde_json::json!({"offCurve": accepted, "onCurve": on_curve, "zeroRefused": 1})
    );
}
