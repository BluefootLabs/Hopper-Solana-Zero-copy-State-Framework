//! Replay the original Anchor Rust client through both programs under the same ID.
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use std::{env, fs};

fn input(key: &str) -> String {
    env::var(key).unwrap_or_else(|_| panic!("set {key}; see bench/anchor-idl/README.md"))
}

fn vm(key: &str, id: &Pubkey) -> Mollusk {
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(id, &LOADER_V3, &fs::read(input(key)).unwrap());
    svm
}

fn client(line: &str, name: &str) -> Instruction {
    let fields: Vec<_> = line.split_whitespace().collect();
    let [label, program, scale, signer, writable, data] = fields.as_slice() else {
        panic!("invalid Anchor client output: {line}")
    };
    assert_eq!(*label, name);
    let meta = AccountMeta {
        pubkey: scale.parse().unwrap(),
        is_signer: signer.parse().unwrap(),
        is_writable: writable.parse().unwrap(),
    };
    let (data, tail) = data.as_bytes().as_chunks::<2>();
    assert!(tail.is_empty());
    let bytes: Vec<_> = data
        .iter()
        .map(|hex| u8::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap())
        .collect();
    Instruction::new_with_bytes(program.parse().unwrap(), &bytes, vec![meta])
}

#[test]
#[ignore = "requires the Anchor client output and both compiled programs"]
fn original_scale_client_crosses_the_upgrade_in_both_directions() {
    let vectors = fs::read_to_string(input("HOPPER_SCALE_CLIENT")).unwrap();
    let mut lines = vectors.lines();
    let tare = client(lines.next().unwrap(), "tare");
    let tally = client(lines.next().unwrap(), "tally");
    let id = tare.program_id;
    let key = tare.accounts[0].pubkey;
    assert_eq!(tally.program_id, id);
    assert_eq!(tally.accounts, [AccountMeta::new_readonly(key, false)]);
    assert_eq!(tare.accounts, [AccountMeta::new(key, false)]);
    let anchor = vm("HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF", &id);
    let hopper = vm("HOPPER_ANCHOR_IDL_REPLACEMENT_SBF", &id);
    let mut blank = Account::new_with_data(1_000_000_000, vec![0; 96], &id);
    blank.data[88..].fill(0xab);
    let run = |svm: &Mollusk, ix: &Instruction, account: &Account| {
        svm.process_instruction(ix, &[(key, account.clone())])
    };
    let old = run(&anchor, &tare, &blank);
    let new = run(&hopper, &tare, &blank);
    assert_eq!(old.raw_result, Ok(()));
    assert_eq!(new.raw_result, Ok(()));
    assert_eq!(old.return_data, new.return_data);
    assert_eq!(old.resulting_accounts, new.resulting_accounts);
    let stored = &old.resulting_accounts[0].1;
    // Short selectors and changed selector bytes must never reach a handler.
    // Inspect and admit even share the same first byte in the original IDL.
    let mut checked_selectors = std::collections::BTreeSet::new();
    for line in vectors.lines() {
        let name = line.split_whitespace().next().unwrap();
        if !checked_selectors.insert(name) {
            continue;
        }
        let ix = client(line, name);
        let mut unknown = ix.clone();
        let mut check = |data: Vec<u8>| {
            unknown.data = data;
            let original = run(&anchor, &unknown, stored);
            assert_eq!(original.raw_result, Err(InstructionError::Custom(101)));
            assert!(original.return_data.is_empty());
            assert_eq!(original.resulting_accounts, [(key, stored.clone())]);
            let result = run(&hopper, &unknown, stored);
            assert_eq!(result.raw_result, original.raw_result);
            assert!(result.return_data.is_empty());
            assert_eq!(result.resulting_accounts, [(key, stored.clone())]);
        };
        if name == "tare" {
            // The port does not register an event CPI handler.
            check(vec![0xe0, 0x1e]);
        }
        for len in 0..8 {
            check(ix.data[..len].to_vec());
        }
        for offset in 0..8 {
            let mut body = ix.data.clone();
            body[offset] ^= 1;
            check(body);
        }
    }
    assert_eq!(&stored.data[8..88], &tare.data[8..]);
    assert_eq!(&stored.data[88..], &[0xab; 8]);
    let previous = run(&anchor, &tally, &new.resulting_accounts[0].1);
    let upgraded = run(&hopper, &tally, stored);
    assert_eq!(previous.raw_result, Ok(()));
    assert_eq!(upgraded.raw_result, Ok(()));
    assert_eq!(previous.return_data.len(), 8);
    assert_eq!(upgraded.return_data, previous.return_data);
    assert_eq!(upgraded.resulting_accounts, old.resulting_accounts);
    assert_eq!(previous.resulting_accounts, old.resulting_accounts);
    println!(
        "tare Anchor {} CU, Hopper {} CU; tally Anchor {} CU, Hopper {} CU",
        old.compute_units_consumed,
        new.compute_units_consumed,
        previous.compute_units_consumed,
        upgraded.compute_units_consumed
    );

    let mut readonly = tare.clone();
    readonly.accounts[0].is_writable = false;
    let mut truncated = tare.clone();
    truncated.data.pop();
    let mut foreign = blank.clone();
    foreign.owner = Pubkey::new_unique();
    let mut poor = blank.clone();
    poor.lamports = 1;
    let mut short_tag = blank.clone();
    short_tag.data.truncate(7);
    let mut short_blank = blank.clone();
    short_blank.data.truncate(87);
    let mut short_stored = stored.clone();
    short_stored.data.truncate(87);
    let mut truncated_readonly = truncated.clone();
    truncated_readonly.accounts[0].is_writable = false;
    let mut initialized_poor = stored.clone();
    initialized_poor.lamports = 1;
    let mut foreign_poor = foreign.clone();
    foreign_poor.lamports = 1;
    for (label, ix, account, code) in [
        ("repeat initialization", &tare, stored, 2013),
        ("readonly", &readonly, &blank, 2000),
        ("truncated instruction", &truncated, &blank, 102),
        ("foreign owner", &tare, &foreign, 3007),
        ("rent", &tare, &poor, 2005),
        ("uninitialized read", &tally, &blank, 3002),
        (
            "read with foreign owner and incorrect tag",
            &tally,
            &foreign,
            3007,
        ),
        (
            "incomplete instruction before writability",
            &truncated_readonly,
            &blank,
            102,
        ),
        ("initialized before writability", &readonly, stored, 2013),
        ("initialized before rent", &tare, &initialized_poor, 2013),
        ("owner before rent", &tare, &foreign_poor, 3007),
        ("short initialization tag", &tare, &short_tag, 3003),
        ("short initialization body", &tare, &short_blank, 3003),
        ("short read tag", &tally, &short_tag, 3001),
        (
            "incorrect tag before short body",
            &tally,
            &short_blank,
            3002,
        ),
        ("short read body", &tally, &short_stored, 3003),
    ] {
        for svm in [&anchor, &hopper] {
            let result = run(svm, ix, account);
            if label == "repeat initialization" {
                println!("repeat initialization {} CU", result.compute_units_consumed);
            }
            assert_eq!(
                result.raw_result,
                Err(InstructionError::Custom(code)),
                "{label}"
            );
            assert!(result.return_data.is_empty(), "{label}");
            assert_eq!(
                result.resulting_accounts,
                [(key, account.clone())],
                "{label}"
            );
        }
    }
    for ix in [&tare, &tally] {
        let mut missing = ix.clone();
        missing.accounts.clear();
        for svm in [&anchor, &hopper] {
            let result = svm.process_instruction(&missing, &[]);
            assert_eq!(
                result.raw_result,
                Err(InstructionError::Custom(3005)),
                "missing account"
            );
        }
    }
    let mut extended = tare.clone();
    extended.data.extend_from_slice(&[0xf3, 0xb1]);
    for svm in [&anchor, &hopper] {
        let result = run(svm, &extended, &blank);
        assert_eq!(result.raw_result, Ok(()));
        assert_eq!(result.resulting_accounts, old.resulting_accounts);
    }
    // A real Anchor client encodes absence by omitting a value. These
    // cover all three independent presence bits and both boolean values.
    let options: Vec<_> = lines
        .by_ref()
        .take(16)
        .map(|line| client(line, "adjust"))
        .collect();
    assert_eq!(options.len(), 16);
    for ix in options {
        assert_eq!(ix.program_id, id);
        assert_eq!(ix.accounts, [AccountMeta::new_readonly(key, false)]);
        let original = run(&anchor, &ix, stored);
        let port = run(&hopper, &ix, stored);
        assert_eq!(original.raw_result, Ok(()));
        assert_eq!(port.raw_result, original.raw_result);
        assert_eq!(original.return_data.len(), 8);
        assert_eq!(port.return_data, original.return_data);
        assert_eq!(port.resulting_accounts, [(key, stored.clone())]);
        let mut missing = ix.clone();
        missing.accounts.clear();
        let mut invalid = ix;
        *invalid.data.last_mut().unwrap() = 2;
        let mut invalid_missing = invalid.clone();
        invalid_missing.accounts.clear();
        for svm in [&anchor, &hopper] {
            for (instruction, code) in [(&missing, 3005), (&invalid_missing, 102)] {
                let result = svm.process_instruction(instruction, &[]);
                assert_eq!(result.raw_result, Err(InstructionError::Custom(code)));
                assert!(result.resulting_accounts.is_empty());
            }
            let rejected = run(svm, &invalid, stored);
            assert_eq!(rejected.raw_result, Err(InstructionError::Custom(102)));
            assert_eq!(rejected.resulting_accounts, [(key, stored.clone())]);
        }
    }
    for name in ["inspect"; 3]
        .into_iter()
        .chain(["admit"; 6])
        .chain(["weigh"; 3])
        .chain(["declare"; 9])
    {
        let ix = client(lines.next().expect("original client call"), name);
        assert_eq!(ix.program_id, id);
        assert_eq!(ix.accounts, [AccountMeta::new_readonly(key, false)]);
        let original = run(&anchor, &ix, stored);
        let port = run(&hopper, &ix, stored);
        assert_eq!(original.raw_result, Ok(()));
        assert_eq!(port.raw_result, Ok(()));
        assert_eq!(original.return_data.len(), 8);
        assert_eq!(port.return_data, original.return_data);
        assert_eq!(port.resulting_accounts, [(key, stored.clone())]);
        assert_eq!(original.resulting_accounts, port.resulting_accounts);
        println!(
            "{name} {} bytes, Anchor {} CU, Hopper {} CU",
            ix.data.len(),
            original.compute_units_consumed,
            port.compute_units_consumed
        );
        let mut extra = ix.clone();
        extra.data.extend_from_slice(&[0xfb, 0x00]);
        let mut with_remaining = ix.clone();
        let spare = (
            Pubkey::new_unique(),
            Account::empty(1_000_000, &Pubkey::default()),
        );
        with_remaining
            .accounts
            .push(AccountMeta::new_readonly(spare.0, false));
        let supplied = [(key, stored.clone()), spare];
        for svm in [&anchor, &hopper] {
            let extended = run(svm, &extra, stored);
            assert_eq!(extended.raw_result, Ok(()));
            assert_eq!(extended.return_data, original.return_data);
            let remaining = svm.process_instruction(&with_remaining, &supplied);
            assert_eq!(remaining.raw_result, Ok(()));
            assert_eq!(remaining.return_data, original.return_data);
            assert_eq!(remaining.resulting_accounts, supplied);
            let mut missing = ix.clone();
            missing.accounts.clear();
            assert_eq!(
                svm.process_instruction(&missing, &[]).raw_result,
                Err(InstructionError::Custom(3005))
            );
        }
        let refuse = |data: Vec<u8>| {
            let mut invalid = ix.clone();
            invalid.data = data;
            for svm in [&anchor, &hopper] {
                let rejected = run(svm, &invalid, stored);
                assert_eq!(
                    rejected.raw_result,
                    Err(InstructionError::Custom(102)),
                    "{name}"
                );
                assert_eq!(rejected.resulting_accounts, [(key, stored.clone())]);
                let mut missing = invalid.clone();
                missing.accounts.clear();
                assert_eq!(
                    svm.process_instruction(&missing, &[]).raw_result,
                    Err(InstructionError::Custom(102))
                );
            }
        };
        for end in 8..ix.data.len() {
            refuse(ix.data[..end].to_vec());
        }
        let mut invalid = ix.data.clone();
        if name == "inspect" {
            *invalid.last_mut().unwrap() = 2;
            refuse(invalid);
            let count = u32::from_le_bytes(ix.data[8..12].try_into().unwrap()) as usize;
            if count > 0 {
                let mut seal = ix.data.clone();
                seal[12 + 9 * count - 1] = 2;
                refuse(seal);
            }
        } else if name == "admit" {
            let town_len = u32::from_le_bytes(ix.data[8..12].try_into().unwrap()) as usize;
            let toll = 12 + town_len + 4;
            invalid[12] = 0xff;
            refuse(invalid);
            for offset in [toll, toll + 1 + usize::from(ix.data[toll]) * 8] {
                let mut tag = ix.data.clone();
                tag[offset] = 0xff;
                refuse(tag);
            }
        } else {
            let length = u32::from_le_bytes(ix.data[8..12].try_into().unwrap()) as usize;
            let next = 12 + length;
            if name == "weigh" {
                let count =
                    u32::from_le_bytes(ix.data[next..next + 4].try_into().unwrap()) as usize;
                invalid[next + 4 + 4 * count] = 2;
                refuse(invalid);
                if length > 0 {
                    let mut bad_text = ix.data.clone();
                    bad_text[12] = 0xff;
                    refuse(bad_text);
                }
            } else {
                invalid[next] = 2;
                refuse(invalid);
                let note = next + 1 + usize::from(ix.data[next]) * 32;
                let mut bad_tag = ix.data.clone();
                bad_tag[note] = 2;
                refuse(bad_tag);
                if ix.data[note] == 1 && ix.data[note + 1] != 0 {
                    let mut bad_text = ix.data.clone();
                    bad_text[note + 5] = 0xff;
                    refuse(bad_text);
                }
            }
        }
    }
    assert!(lines.next().is_none());
}

#[test]
#[ignore = "requires the Anchor client output and both compiled programs"]
fn original_ledger_and_dial_clients_get_the_same_accounts_and_answers() {
    let vectors = fs::read_to_string(input("HOPPER_LEDGER_CLIENT")).unwrap();
    let mut rows = vectors.lines();
    let id = client(vectors.lines().next().unwrap(), "record").program_id;
    let anchor = vm("HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF", &id);
    let hopper = vm("HOPPER_ANCHOR_IDL_REPLACEMENT_SBF", &id);
    let run = |svm: &Mollusk, ix: &Instruction, account: &Account| {
        svm.process_instruction(ix, &[(ix.accounts[0].pubkey, account.clone())])
    };
    // A selector cut short, or with one bit changed, reaches no handler in
    // either program. Each of the six is checked once.
    let mut checked_selectors = std::collections::BTreeSet::new();
    let mut selector = |ix: &Instruction, name: &'static str, account: &Account| {
        if !checked_selectors.insert(name) {
            return;
        }
        let cut = (0..8).map(|len| ix.data[..len].to_vec());
        let flipped = (0..8).map(|offset| {
            let mut data = ix.data.clone();
            data[offset] ^= 1;
            data
        });
        for data in cut.chain(flipped) {
            let mut unknown = ix.clone();
            unknown.data = data;
            let key = ix.accounts[0].pubkey;
            for svm in [&anchor, &hopper] {
                let result = run(svm, &unknown, account);
                assert_eq!(
                    result.raw_result,
                    Err(InstructionError::Custom(101)),
                    "{name}"
                );
                assert!(result.return_data.is_empty(), "{name}");
                assert_eq!(
                    result.resulting_accounts,
                    [(key, account.clone())],
                    "{name}"
                );
            }
        }
    };
    // Each writer, then the readers of what it wrote, in the order the
    // client sent them.
    let ledger = ("record", &["peek", "total", "audit"][..]);
    let dial = ("calibrate", &["gauge"][..]);
    for (writer, readers) in [ledger, ledger, ledger, dial, dial] {
        let write = client(rows.next().unwrap(), writer);
        assert_eq!(write.program_id, id);
        let key = write.accounts[0].pubkey;
        assert_eq!(write.accounts, [AccountMeta::new(key, false)]);
        // Room for what is written and some to spare, with a mark at the
        // end that neither program may touch.
        let body = write.data.len() - 8;
        let mut blank = Account::new_with_data(1_000_000_000, vec![0; 8 + body.max(64) + 29], &id);
        let last = blank.data.len() - 1;
        blank.data[last] = 0xc1;
        selector(&write, writer, &blank);
        let old = run(&anchor, &write, &blank);
        let new = run(&hopper, &write, &blank);
        assert_eq!(old.raw_result, Ok(()), "{writer}");
        assert_eq!(new.raw_result, Ok(()), "{writer}");
        assert_eq!(new.resulting_accounts, old.resulting_accounts, "{writer}");
        let stored = &old.resulting_accounts[0].1;
        assert_eq!(stored.data[last], 0xc1);
        if writer == "record" {
            // A ledger is stored as the client wrote it.
            assert_eq!(&stored.data[8..8 + body], &write.data[8..]);
        }
        println!(
            "{writer} of {body} bytes: Anchor {} CU, Hopper {} CU",
            old.compute_units_consumed, new.compute_units_consumed
        );
        // Neither writes over an account that is already written.
        for svm in [&anchor, &hopper] {
            let again = run(svm, &write, stored);
            assert_eq!(
                again.raw_result,
                Err(InstructionError::Custom(2013)),
                "{writer}"
            );
            assert_eq!(
                again.resulting_accounts,
                [(key, stored.clone())],
                "{writer}"
            );
        }
        for &reader in readers {
            let read = client(rows.next().unwrap(), reader);
            assert_eq!(read.program_id, id);
            assert_eq!(read.accounts, [AccountMeta::new_readonly(key, false)]);
            selector(&read, reader, stored);
            let theirs = run(&anchor, &read, stored);
            let ours = run(&hopper, &read, stored);
            assert_eq!(theirs.raw_result, Ok(()), "{reader}");
            assert_eq!(ours.raw_result, Ok(()), "{reader}");
            assert_eq!(theirs.return_data.len(), 8, "{reader}");
            assert_eq!(ours.return_data, theirs.return_data, "{reader}");
            assert_eq!(
                theirs.resulting_accounts,
                [(key, stored.clone())],
                "{reader}"
            );
            assert_eq!(
                ours.resulting_accounts, theirs.resulting_accounts,
                "{reader}"
            );
            // The account the port wrote reads the same in the original.
            let crossed = run(&anchor, &read, &new.resulting_accounts[0].1);
            assert_eq!(crossed.return_data, theirs.return_data, "{reader}");
            println!(
                "  {reader}: Anchor {} CU, Hopper {} CU",
                theirs.compute_units_consumed, ours.compute_units_consumed
            );
        }
    }
    assert!(rows.next().is_none());
}

#[test]
#[ignore = "requires the compiled hopper port scaffold from anchor_idl_port_pda.json"]
fn scaffold_checks_the_canonical_address_before_the_stub() {
    let program: Pubkey = "BpUv7aGZcYze72nDMhSyPMsxHtjQaNCU1XLJ3pwPgdGD"
        .parse()
        .unwrap();
    let owner = Pubkey::new_from_array([42; 32]);
    let number = 513u64;
    let (vault, _) =
        Pubkey::find_program_address(&[&[1, 2], &number.to_le_bytes(), owner.as_ref()], &program);
    let svm = vm("HOPPER_PORT_PDA_SBF", &program);
    let blank = Account::empty(1_000_000, &Pubkey::default());
    for (address, value, expected) in [
        (vault, number, InstructionError::InvalidInstructionData),
        (Pubkey::new_unique(), number, InstructionError::Custom(2006)),
        (vault, number + 1, InstructionError::Custom(2006)),
    ] {
        let mut data = vec![9, 8, 7, 6, 5, 4, 3, 2];
        data.extend_from_slice(&value.to_le_bytes());
        let ix = Instruction::new_with_bytes(
            program,
            &data,
            vec![
                AccountMeta::new_readonly(address, false),
                AccountMeta::new_readonly(owner, false),
            ],
        );
        let accounts = [(address, blank.clone()), (owner, blank.clone())];
        let result = svm.process_instruction(&ix, &accounts);
        assert_eq!(result.raw_result, Err(expected));
        assert_eq!(result.resulting_accounts, accounts);
    }
}
