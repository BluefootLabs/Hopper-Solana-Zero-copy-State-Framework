//! Built by replay-record-scheduler.py against a pinned Agave source checkout.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use solana_pubkey::Pubkey;
use solana_transaction::versioned::VersionedTransaction;
use std::{collections::HashSet, str::FromStr};

#[allow(dead_code)]
mod agave {
    include!(env!("HOPPER_AGAVE_LOCK_SOURCE"));
}
use agave::{ThreadAwareAccountLocks, ThreadSet, TryLockError};
type Keys = Vec<(Pubkey, bool)>;

fn address(value: &Value) -> Pubkey {
    Pubkey::from_str(value.as_str().unwrap()).unwrap()
}

fn verified_tx(row: &Value) -> VersionedTransaction {
    let wire = STANDARD
        .decode(row["wireBase64"].as_str().unwrap())
        .unwrap();
    let tx: VersionedTransaction = bincode::deserialize(&wire).unwrap();
    tx.sanitize().unwrap();
    tx.verify_and_hash_message().unwrap();
    assert_eq!(
        tx.signatures[0].to_string(),
        row["signature"].as_str().unwrap()
    );
    assert!(tx
        .message
        .address_table_lookups()
        .is_some_and(|tables| tables.is_empty()));
    tx
}

fn account_locks(tx: &VersionedTransaction) -> Keys {
    let m = &tx.message;
    m.static_account_keys()
        .iter()
        .enumerate()
        .map(|(i, key)| {
            (
                *key,
                m.is_maybe_writable_with_reserved_addresses(i, None::<&HashSet<Pubkey>>),
            )
        })
        .collect()
}

fn signed_keys(
    row: &Value,
    program: Pubkey,
    merchant: Pubkey,
    record: &Value,
    sponsor: Pubkey,
) -> Keys {
    let tx = verified_tx(row);
    let m = &tx.message;
    let account_keys = m.static_account_keys();
    assert_eq!(account_keys[0], sponsor);
    assert_eq!(m.header().num_required_signatures, 2);
    let [ix] = m.instructions() else {
        panic!("expected one inventory instruction")
    };
    assert_eq!(account_keys[usize::from(ix.program_id_index)], program);
    let [namespace, page] = ix.accounts[..] else {
        panic!("expected merchant and page")
    };
    assert_eq!(account_keys[usize::from(namespace)], merchant);
    assert_eq!(account_keys[usize::from(page)], address(&record["page"]));
    let expected = [
        &[1][..],
        &record["id"].as_u64().unwrap().to_le_bytes(),
        &record["amount"].as_u64().unwrap().to_le_bytes(),
    ]
    .concat();
    assert_eq!(ix.data, expected);
    let keys = account_locks(&tx);
    assert!(keys[0].1 && keys[usize::from(page)].1);
    assert!(!keys[usize::from(namespace)].1 && !keys[usize::from(ix.program_id_index)].1);
    assert_eq!(keys.len(), 4);
    keys
}

fn replay_quotes(evidence: &Value) {
    let program = address(&evidence["program"]);
    let rows = evidence["receipts"].as_array().unwrap();
    let extract = |label: &str| {
        let row = rows.iter().find(|r| r["label"] == label).unwrap();
        assert!(row["error"].is_null());
        let tx = verified_tx(row);
        let locks = account_locks(&tx);
        let [ix] = tx.message.instructions() else {
            panic!("expected one quote instruction")
        };
        assert_eq!(locks[usize::from(ix.program_id_index)], (program, false));
        assert_eq!(tx.message.header().num_required_signatures, 1);
        let roles: Vec<_> = ix.accounts.iter().map(|&i| locks[usize::from(i)]).collect();
        assert_eq!(roles.len(), 4);
        assert_eq!(roles[1], locks[0]); // the buyer paid for their own quote
        assert!(roles[1].1 && roles[3].1 && !roles[0].1);
        let expected = [
            &[0][..],
            &3u64.to_le_bytes(),
            &3u64.to_le_bytes(),
            &4u64.to_le_bytes(),
            &8u64.to_le_bytes(),
            &3u32.to_le_bytes(),
        ]
        .concat();
        assert_eq!(ix.data, expected);
        (locks, roles)
    };
    let (a, a_roles) = extract("first buyer shared catalog");
    let (b, b_roles) = extract("second buyer shared catalog");
    let (control, mut c_roles) = extract("promoted catalog remains immutable");
    assert_eq!(a_roles[0], b_roles[0]);
    assert_eq!(a_roles[2], b_roles[2]);
    assert!(!a_roles[2].1 && c_roles[2].1);
    c_roles[2].1 = false;
    assert_eq!(a_roles, c_roles);
    assert_ne!(a_roles[1].0, b_roles[1].0);
    assert_ne!(a_roles[3].0, b_roles[3].0);
    assert!(distinct_workers(&a, &b) && distinct_workers(&b, &a));
    assert!(!distinct_workers(&control, &b) && !distinct_workers(&b, &control));
    println!("Signed buyer quotes are eligible on separate Agave workers in either order. A writable catalog prevents that assignment in both orders.");
}

fn lock_on(
    locks: &mut ThreadAwareAccountLocks,
    keys: &Keys,
    worker: usize,
) -> Result<usize, TryLockError> {
    let allowed = ThreadSet::only(worker);
    #[cfg(feature = "separate-lock-iterators")]
    return locks.try_lock_accounts(
        keys.iter().filter_map(|(k, w)| w.then_some(k)),
        keys.iter().filter_map(|(k, w)| (!w).then_some(k)),
        allowed,
        |_| worker,
    );
    #[cfg(not(feature = "separate-lock-iterators"))]
    locks.try_lock_accounts(keys.iter().map(|(k, w)| (k, *w)), allowed, |_| worker)
}

fn unlock(locks: &mut ThreadAwareAccountLocks, keys: &Keys, worker: usize) {
    #[cfg(feature = "separate-lock-iterators")]
    locks.unlock_accounts(
        keys.iter().filter_map(|(k, w)| w.then_some(k)),
        keys.iter().filter_map(|(k, w)| (!w).then_some(k)),
        worker,
    );
    #[cfg(not(feature = "separate-lock-iterators"))]
    locks.unlock_accounts(keys.iter().map(|(k, w)| (k, *w)), worker);
}

fn distinct_workers(first: &Keys, second: &Keys) -> bool {
    let mut locks = ThreadAwareAccountLocks::new(2);
    assert_eq!(lock_on(&mut locks, first, 0), Ok(0));
    let concurrent = match lock_on(&mut locks, second, 1) {
        Ok(1) => {
            unlock(&mut locks, second, 1);
            true
        }
        Err(TryLockError::ThreadNotAllowed) => false,
        unexpected => panic!("unexpected lock placement {unexpected:?}"),
    };
    unlock(&mut locks, first, 0);
    assert_eq!(lock_on(&mut locks, second, 1), Ok(1));
    concurrent
}

fn replay_settlements(runs: &[Value]) {
    if runs.first().is_some_and(|r| r.get("schedule").is_some()) {
        assert_eq!(runs.len(), 2);
        for (run, mode, depth, pairs) in [(&runs[0], "linear", 3, 6), (&runs[1], "two-lane", 4, 5)]
        {
            assert_eq!(run["mode"], mode);
            let locks: Vec<_> = (0..5)
                .map(|i| {
                    let label = format!("ordered {i}");
                    let receipt = run["receipts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["label"] == label)
                        .unwrap();
                    assert!(receipt["error"].is_null());
                    account_locks(&verified_tx(receipt))
                })
                .collect();
            let batches = run["schedule"]["batches"].as_array().unwrap();
            assert_eq!(batches.len(), depth);
            let mut earliest = Vec::<usize>::new();
            let mut conflicts = 0;
            for (i, tx) in locks.iter().enumerate() {
                let mut round = 0;
                for j in 0..i {
                    let available = distinct_workers(&locks[j], tx);
                    assert_eq!(available, distinct_workers(tx, &locks[j]));
                    if !available {
                        conflicts += 1;
                        round = round.max(earliest[j] + 1);
                    }
                }
                earliest.push(round);
            }
            assert_eq!(conflicts, pairs);
            for (round, batch) in batches.iter().enumerate() {
                let positions: Vec<_> = earliest
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &r)| (r == round).then_some(i))
                    .collect();
                assert_eq!(*batch, serde_json::json!(positions));
                let mut workers = ThreadAwareAccountLocks::new(positions.len());
                for (worker, &i) in positions.iter().enumerate() {
                    assert_eq!(lock_on(&mut workers, &locks[i], worker), Ok(worker));
                }
            }
            println!("{mode}: {pairs} conflicting signed pairs, {depth} ordered worker rounds");
        }
        return;
    }
    assert_eq!(runs.len(), 3);
    let selected = runs[2]["mode"].as_str().unwrap();
    assert!(matches!(selected, "profiled" | "grouped"));
    for (mode, run) in ["linear", "two-lane", selected].iter().zip(runs) {
        assert_eq!(run["mode"], *mode);
        let program = address(&run["program"]);
        let receipts = run["receipts"].as_array().unwrap();
        for label in [
            "training",
            "held out",
            "shifted",
            "shared fee record",
            "shared payer",
        ] {
            if selected == "grouped" && label == "shifted" {
                continue;
            }
            let extract = |position| {
                let name = format!("{label} {position}");
                let row = receipts.iter().find(|r| r["label"] == name).unwrap();
                assert!(row["error"].is_null());
                let tx = verified_tx(row);
                let [ix] = tx.message.instructions() else {
                    panic!("expected one settlement")
                };
                assert_eq!(
                    tx.message.static_account_keys()[usize::from(ix.program_id_index)],
                    program
                );
                assert_eq!(ix.data.first(), Some(&2));
                account_locks(&tx)
            };
            let (left, right) = (extract(0), extract(1));
            let independent = (*mode == selected && matches!(label, "training" | "held out"))
                || (*mode == "two-lane" && label == "shifted");
            assert_eq!(distinct_workers(&left, &right), independent);
            assert_eq!(distinct_workers(&right, &left), independent);
            println!("{mode}, {label}: separate worker eligibility in both orders = {independent}");
        }
    }
}

fn replay_namespace(evidence: &Value) {
    let traffic = &evidence["namespaceTraffic"];
    let inline = traffic["addressOperand"].as_bool().unwrap();
    let shop = address(&traffic["shop"]);
    let catalog = address(&evidence["accounts"][0]["key"]);
    let rows = evidence["receipts"].as_array().unwrap();
    let message = |label: &str| {
        let row = rows.iter().find(|r| r["label"] == label).unwrap();
        assert!(row["error"].is_null());
        verified_tx(row)
    };
    let quote = message("quote for buyer 0");
    let locks = account_locks(&quote);
    let [ix] = quote.message.instructions() else { panic!("expected one instruction") };
    assert_eq!(locks[usize::from(ix.program_id_index)].0, address(&evidence["programs"][2]["key"]));
    assert_eq!(ix.accounts.len(), if inline { 4 } else { 5 });
    if inline {
        assert_eq!(&ix.data[1..33], shop.as_ref());
        assert!(locks.iter().all(|(key, _)| *key != shop));
    } else {
        assert_eq!(locks[usize::from(ix.accounts[0])], (shop, false));
    }
    assert!(locks.contains(&(catalog, false)));
    for (label, eligible) in [("independent shop payment", inline), ("independent price publication", false)] {
        let other = account_locks(&message(label));
        assert_eq!(other[0], (shop, true));
        if label == "independent price publication" { assert!(other.contains(&(catalog, true))); }
        assert_eq!(distinct_workers(&locks, &other), eligible);
        assert_eq!(distinct_workers(&other, &locks), eligible);
    }
    println!("Verified quote, shop payment and catalog publication against Agave (address operand = {inline}).");
}

fn main() {
    let receipt_file = std::env::args_os().nth(1).unwrap();
    let evidence: Value = serde_json::from_slice(&std::fs::read(receipt_file).unwrap()).unwrap();
    if evidence["cluster"] == "localnet" {
        if let Some(runs) = evidence["runs"].as_array() {
            replay_settlements(runs);
        } else if evidence.get("namespaceTraffic").is_some() {
            replay_namespace(&evidence);
        } else {
            replay_quotes(&evidence);
        }
        return;
    }
    let merchant = address(&evidence["identity"]["merchant"]);
    let payers = &evidence["identity"]["payers"];
    let placements = evidence["placements"].as_array().unwrap();
    assert_eq!(placements.len(), 2);
    for (i, p) in placements.iter().enumerate() {
        let lanes = [1, 4][i];
        assert_eq!(p["lanes"].as_u64(), Some(lanes));
        let keys = |j: usize| {
            signed_keys(
                &p["updates"][j],
                address(&p["program"]),
                merchant,
                &p["bound"][j],
                address(&payers[j]),
            )
        };
        let first = keys(0);
        let second = keys(1);
        assert_eq!(distinct_workers(&first, &second), lanes == 4);
        assert_eq!(distinct_workers(&second, &first), lanes == 4);
        // Controls use keys from the verified messages. Hold the instruction or
        // the fee payer fixed, changing only the other component.
        let mut same_record = first.clone();
        same_record[0] = second[0];
        assert!(!distinct_workers(&first, &same_record));
        let mut same_sponsor = second.clone();
        same_sponsor[0] = first[0];
        assert!(!distinct_workers(&first, &same_sponsor));
        println!("{lanes} lane(s): distinct records and sponsors on separate workers = {}; same record = false; same sponsor = false",lanes==4);
    }
}
