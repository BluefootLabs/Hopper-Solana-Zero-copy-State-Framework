
#[test]
fn fixed_width_duplicate_roles() {
    let t = Treasury::new();
    let (flow, _) = run_to_approval(&t);
    let key = t.treasury.0;
    let mut guardian = vec![1];
    guardian.extend_from_slice(key.as_ref());
    let setup = t.run(&guardian, &[
        (ADMIN,true,false,wallet(5_000_000_000)),
        (key,false,true,flow.treasury.clone()),
    ]);
    assert_eq!(setup.raw_result, Ok(()));
    let self_guardian = account(&setup, &key);
    for (label, data, signer, source, ok) in [
        ("authorized", &[2,1][..], true, &self_guardian, true),
        ("unsigned", &[2,1][..], false, &self_guardian, false),
        ("other_guardian", &[2,1][..], true, &flow.treasury, false),
        ("short_data", &[2][..], true, &self_guardian, false),
        ("extra_data", &[2,1,0][..], true, &self_guardian, false),
    ] {
        let ix = Instruction::new_with_bytes(PROGRAM, data, vec![
            AccountMeta::new_readonly(key,signer), AccountMeta::new(key,false),
        ]);
        let result = t.svm.process_instruction(&ix, &[(key,source.clone())]);
        let mut expected = source.clone();
        if ok { expected.data[16] = 1; }
        assert_eq!(result.raw_result.is_ok(), ok, "{label}: {:?}", result.raw_result);
        assert_eq!(result.resulting_accounts, vec![(key,expected)]);
        eprintln!("DUPLICATE {label} {:?} {}", result.raw_result, result.compute_units_consumed);
    }
}
