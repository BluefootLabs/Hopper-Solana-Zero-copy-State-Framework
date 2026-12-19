#[test]
#[ignore = "requires both compiled vaults"]
fn signed_upgrade_lifecycle() {
    let mut old = Vault::new();
    let mut new = Vault::from_env("HOPPER_PROBE_SBF");
    old.svm.sysvars_mut().rent.lamports_per_byte = 2575;
    new.svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let key = old.address;
    assert_eq!(key, new.address);
    let pair = |r: &InstructionResult| {
        assert_eq!(r.raw_result, Ok(()));
        [(AUTHORITY, account(r, &AUTHORITY)), (key, account(r, &key))]
    };
    let init = new.initialize(Account::default());
    let fresh = pair(&init);
    let mut costs = vec![];
    for migrated in [false, true] {
        let mut start = fresh.clone();
        let mut upgrade = None;
        if migrated {
            let prior = pair(&old.initialize(Account::default()));
            let prev = pair(&old.run(&with_amount(1, AMOUNT), AUTHORITY, true, &prior));
            let result = new.run(&[4, old.bump], AUTHORITY, false, &prev);
            start = pair(&result);
            assert_eq!(&start[1].1.data[..16], &prev[1].1.data[..16]);
            assert_eq!(start[1].1.lamports, prev[1].1.lamports);
            assert_eq!(&start[1].1.data[16..], &fresh[1].1.data[16..]);
            upgrade = Some(result.compute_units_consumed);
        }
        let count = if migrated { 2 } else { 1 };
        let deposit = new.run(&with_amount(1, AMOUNT), AUTHORITY, true, &start);
        let funded = pair(&deposit);
        assert_eq!(state(&funded[1].1), (AMOUNT * count, count));
        assert_eq!(funded[1].1.lamports, 455_775 + AMOUNT * count);
        assert_eq!(funded[1].1.data.len(), 49);
        assert_eq!(funded[1].1.data[16], 1);
        assert_eq!(funded[1].1.data[48], 0xc2);
        let withdraw = new.run(&with_amount(2, AMOUNT * count), AUTHORITY, false, &funded);
        let empty = pair(&withdraw);
        assert_eq!(empty[1].1.lamports, 455_775);
        assert_eq!(state(&empty[1].1), (0, count));
        let close = new.run(&[3], AUTHORITY, false, &empty);
        let end = pair(&close);
        assert_eq!(end[1].1.lamports, 0);
        assert_eq!(end[0].1.lamports, FUNDS);
        let mut refused = 0;
        let mut reject = |args: &[u8], rows: &[(Pubkey, Account); 2], sys: bool| {
            let r = new.run(args, rows[0].0, sys, rows);
            assert!(r.raw_result.is_err());
            for (address, original) in rows {
                assert_eq!(account(&r, address), *original);
            }
            refused += 1;
        };
        for (args, sys) in [
            (vec![3], false),
            (vec![4, old.bump], false),
            (with_amount(2, AMOUNT * count + 1), false),
            (with_amount(1, 0), true),
            (with_amount(2, 0), false),
        ] {
            reject(&args, &funded, sys);
        }
        for (args, sys) in [
            (vec![3], false),
            (with_amount(2, 1), false),
            (with_amount(1, AMOUNT), true),
        ] {
            let rows = if args[0] == 3 { &empty } else { &funded };
            let mut wrong = rows.clone();
            wrong[0].0 = Pubkey::new_from_array([4; 32]);
            reject(&args, &wrong, sys);
            for bit in 0..64 {
                let mut bad = rows.clone();
                bad[1].1.data[39 + bit / 8] ^= 1 << (bit % 8);
                reject(&args, &bad, sys);
            }
        }
        costs.push(serde_json::json!({
            "migrated":migrated,"refusals":refused,"bytes":funded[1].1.data.len(),
            "rent":empty[1].1.lamports,"finalAuthorityLamports":end[0].1.lamports,
            "depositCount":count,"upgradeCu":upgrade,"depositCu":deposit.compute_units_consumed,
            "withdrawCu":withdraw.compute_units_consumed,"closeCu":close.compute_units_consumed
        }));
    }
    println!(
        "signer tail {}",
        serde_json::json!({"initializeCu":init.compute_units_consumed,"flows":costs,"address":key.to_string()})
    );
}
