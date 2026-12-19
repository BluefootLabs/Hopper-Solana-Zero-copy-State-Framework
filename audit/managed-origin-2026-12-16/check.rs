#[test]
#[ignore = "requires the managed vault and origin probe"]
fn inspect_origin() {
    let mut creator = Vault::new();
    creator.svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let reader = Vault::from_env("HOPPER_PROBE_SBF");
    let init = creator.initialize(Account::default());
    assert_eq!(init.raw_result, Ok(()));
    let data = account(&init, &creator.address);
    assert_eq!(data.data.len(), 49);
    let check = |key, row: &Account, tag, bump| {
        let result = reader.svm.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                &[tag, bump],
                vec![AccountMeta::new_readonly(key, false)],
            ),
            &[(key, row.clone())],
        );
        assert_eq!(account(&result, &key), *row);
        result
    };
    let proof = check(creator.address, &data, 0, creator.bump);
    assert_eq!(proof.raw_result, Ok(()));
    assert!(check(creator.address, &data, 1, creator.bump)
        .raw_result
        .is_err());
    let mut word = b"vault".to_vec();
    word.extend_from_slice(&[0x2d, 0xd0, 0x8a, 0xb1, 0xa8, 0x0c, 0x4f, 0x51]);
    let (other, nonce) = Pubkey::find_program_address(&[&word, AUTHORITY.as_ref()], &PROGRAM);
    assert_ne!(other, creator.address);
    assert_eq!(check(other, &data, 1, nonce).raw_result, Ok(()));
    assert!(check(other, &data, 0, nonce).raw_result.is_err());

    let mut rejected = 2;
    for bit in 0..64 {
        let mut word = b"vault".to_vec();
        word.extend_from_slice(&[0x2d, 0x8f, 0xa0, 0x90, 0x61, 0x5c, 0x3a, 0x68]);
        word[5 + bit / 8] ^= 1 << (bit % 8);
        let (key, nonce) = Pubkey::find_program_address(&[&word, AUTHORITY.as_ref()], &PROGRAM);
        assert!(check(key, &data, 0, nonce).raw_result.is_err());
        rejected += 1;
    }
    for index in 0..5 {
        let mut bad = data.clone();
        match index {
            0 => bad.owner = SYSTEM,
            1 => bad.data[16] ^= 1,
            2 => bad.data[48] ^= 1,
            3 => bad.data.push(0),
            _ => bad.data.truncate(48),
        }
        assert!(check(creator.address, &bad, 0, creator.bump)
            .raw_result
            .is_err());
        rejected += 1;
    }
    assert!(check(creator.address, &data, 0, 0).raw_result.is_err());
    println!(
        "inspection {}",
        serde_json::json!({"proofCu":proof.compute_units_consumed,"refusals":rejected+1,
        "address":creator.address.to_string(),"otherAddress":other.to_string()})
    );
}
