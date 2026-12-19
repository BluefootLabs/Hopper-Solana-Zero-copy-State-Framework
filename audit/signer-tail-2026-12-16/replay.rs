// Appended to vault_fixture_sbf.rs in a private workspace by replay.py.
#[test]
#[ignore = "needs both sBPF images"]
fn signed_upgrade() {
    let mut old = Vault::new();
    let mut new = Vault::from_env("HOPPER_PROBE_SBF");
    let mut renamed = Vault::from_env("HOPPER_RENAMED_PROBE_SBF");
    for vm in [&mut old, &mut new, &mut renamed] {
        vm.svm.sysvars_mut().rent.lamports_per_byte = 2_575;
    }
    assert_eq!(old.address, new.address);
    let key = old.address;
    let pair = |r: &InstructionResult| {
        assert_eq!(r.raw_result, Ok(()));
        [(AUTHORITY, account(r, &AUTHORITY)), (key, account(r, &key))]
    };
    let created = old.initialize(Account::default());
    let funded = old.run(&with_amount(1, AMOUNT), AUTHORITY, true, &pair(&created));
    let before = pair(&funded);
    let rent = before[1].1.lamports - AMOUNT;
    let adopted = new.run(&[0, old.bump], AUTHORITY, false, &before);
    let first = pair(&adopted);
    let upgraded = new.run(&[1, 7], AUTHORITY, false, &first);
    let second = pair(&upgraded);
    for row in [&first, &second] {
        let mut expected = before.clone();
        assert_eq!(row[1].1.data.len(), 49);
        assert_eq!(&row[1].1.data[..16], &before[1].1.data[..16]);
        assert_eq!(row[1].1.data[47], old.bump);
        expected[1].1.data.clone_from(&row[1].1.data);
        assert_eq!(row, &expected);
    }
    assert_eq!(
        &first[1].1.data[39..47],
        0x40bddebdd2342f6e_u64.to_be_bytes()
    );
    assert_ne!(&first[1].1.data[39..47], &second[1].1.data[39..47]);
    assert_eq!(
        (
            first[1].1.data[48],
            second[1].1.data[48],
            second[1].1.data[16]
        ),
        (0xc1, 0xc2, 7)
    );
    let read = new.run(&[2], AUTHORITY, false, &second);
    assert_eq!(pair(&read), second);
    let deposit = new.run(&with_amount(3, AMOUNT), AUTHORITY, true, &second);
    let after = pair(&deposit);
    let control = old.run(&with_amount(1, AMOUNT), AUTHORITY, true, &before);
    let mut expected = pair(&control);
    assert_eq!(state(&after[1].1), (2 * AMOUNT, 2));
    expected[1].1.data[16..].copy_from_slice(&second[1].1.data[16..]);
    assert_eq!(expected, after);
    // Both legacy interpretations pass. After adoption the full ID distinguishes them.
    let alternate = pair(&renamed.run(&[0, old.bump], AUTHORITY, false, &before));
    assert_eq!(rent, 455_775);
    assert_eq!(
        &alternate[1].1.data[39..47],
        0xc09e550c732ae0f0_u64.to_be_bytes()
    );
    let mut matched = alternate.clone();
    matched[1].1.data[39..47].copy_from_slice(&first[1].1.data[39..47]);
    assert_eq!(matched, first);
    assert_eq!(
        pair(&renamed.run(&[1, 7], AUTHORITY, false, &alternate)),
        second
    );
    let mut refused = 0;
    let mut reject = |vm: &Vault, rows: &[(Pubkey, Account); 2], data: &[u8], system: bool| {
        let r = vm.run(data, rows[0].0, system, rows);
        assert!(r.raw_result.is_err(), "{data:?}");
        for (address, original) in rows {
            assert_eq!(account(&r, address), *original);
        }
        refused += 1;
    };
    reject(&renamed, &first, &[1, 7], false);
    reject(&new, &alternate, &[1, 7], false);
    reject(&new, &first, &[0, old.bump], false);
    reject(&new, &first, &[1, 11], false);
    reject(&new, &second, &[1, 7], false);
    reject(&new, &second, &with_amount(3, 0), true);
    reject(&new, &second, &with_amount(3, FUNDS + 1), true);
    reject(&old, &second, &with_amount(1, AMOUNT), true);
    for (row, ix) in [(&first, &[1u8, 7][..]), (&second, &[2][..])] {
        for bit in 0..64 {
            let mut changed = row.clone();
            changed[1].1.data[39 + bit / 8] ^= 1 << (bit % 8);
            reject(&new, &changed, ix, false);
        }
        for index in [21, 47, 48] {
            let mut changed = row.clone();
            changed[1].1.data[index] ^= 1;
            reject(&new, &changed, ix, false);
        }
        let mut other = row.clone();
        other[0].0 = Pubkey::new_from_array([7; 32]);
        reject(&new, &other, ix, false);
    }
    println!(
        "signer tail {}",
        serde_json::json!({
            "address":key.to_string(),"bump":old.bump,"bytes":after[1].1.data.len(),"rent":rent,
            "alternateId":&alternate[1].1.data[39..47],"firstId":&first[1].1.data[39..47],"secondId":&second[1].1.data[39..47],
            "cu":{"originalDeposit":control.compute_units_consumed,"adopt":adopted.compute_units_consumed,
            "migrate":upgraded.compute_units_consumed,"read":read.compute_units_consumed,"deposit":deposit.compute_units_consumed},
            "refusals":refused, "before":before[1].1.data,"after":after[1].1.data,
            "balance":state(&after[1].1).0,"deposits":state(&after[1].1).1
        })
    );
}
