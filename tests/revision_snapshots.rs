#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_runtime::{crypto::sha256, pda};
use hopper::managed::account;
use hopper::migration::{RevisionSnapshot, SharedRevision};
use hopper::prelude::*;
use serde_json::json;

const PROGRAM: Address = Address::new_from_array([9; 32]);

#[account(tag0, discriminator = 1, bind = b"counter")]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: u64,
}

#[account(version = 2)]
pub struct Limit {
    #[check(value > 0 && value <= 1000)]
    pub remaining: u32,
    #[check(value >= -257 && value <= 256)]
    pub delta: i16,
    pub active: bool,
}

#[account(version = 3)]
pub struct Balance {
    pub available: u64,
}

const PREVIOUS: SharedRevision<Counter, Limit> = SharedRevision::new(PROGRAM, b"counter");
const CURRENT: SharedRevision<Counter, Balance> = SharedRevision::new(PROGRAM, b"counter");

#[derive(Accounts)]
pub struct Change<'info> {
    pub authority: Signer<'info>,
    #[account(mut)]
    pub counter: UncheckedAccount<'info>,
    pub previous: UncheckedAccount<'info>,
    pub record: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
pub mod snapshot {
    use super::*;
    #[instruction(1)]
    pub fn advance(ctx: Ctx<Change>) -> ProgramResult {
        let a = &ctx.accounts;
        let previous = PREVIOUS.open(ctx.program_id(), a.previous.as_account())?;
        let current = CURRENT.open(ctx.program_id(), a.record.as_account())?;
        current.migrate_from(
            &previous,
            a.counter.as_account(),
            a.authority.as_account(),
            |old| {
                Ok(Balance {
                    available: u64::from(old.remaining.get()).into(),
                })
            },
        )
    }
}

hopper::program_manifest! {
    program = snapshot,
    revisions = [previous = PREVIOUS, record = CURRENT],
}

#[test]
fn shared_snapshot_vectors() {
    let mut rows = std::vec::Vec::new();
    assert_eq!(Limit::LEN, 11 + 7);
    assert_ne!(PREVIOUS.layout_id(), Limit::LAYOUT_ID);
    assert_ne!(CURRENT.layout_id(), Balance::LAYOUT_ID);
    let (_, seed) = PREVIOUS.origin();
    let authority = (1..=255)
        .map(|n| Address::new_from_array([n; 32]))
        .find(|key| pda::create_program_address(&[seed, key.as_array(), &[0]], &PROGRAM).is_ok())
        .unwrap();
    let seeds = [seed, authority.as_array().as_slice()];
    let (canonical, bump) = pda::find_program_address(&seeds, &PROGRAM);
    assert_ne!(bump, 0);
    let key = pda::create_program_address(&[seed, authority.as_array(), &[0]], &PROGRAM).unwrap();
    let on_curve = (1..=255)
        .find(|&b| {
            pda::create_program_address(&[seed, authority.as_array(), &[b]], &PROGRAM).is_err()
        })
        .unwrap();
    let digest = sha256(&[
        seed,
        authority.as_array(),
        &[on_curve],
        PROGRAM.as_array(),
        b"ProgramDerivedAddress",
    ])
    .unwrap();
    let curve_key = Address::new_from_array(digest);
    let record = PREVIOUS.address();
    let other = CURRENT.address();
    let mut data = [0u8; 9];
    data[0] = PREVIOUS.creation_bump(0);
    data[1..5].copy_from_slice(&1000u32.to_le_bytes());
    data[5..7].copy_from_slice(&(-257i16).to_le_bytes());
    data[7] = 1;
    let a = RevisionSnapshot {
        address: &key,
        owner: &PROGRAM,
        data: &data,
    };
    let r = RevisionSnapshot {
        address: &record,
        owner: &PROGRAM,
        data: &PREVIOUS.layout_id(),
    };
    let mut test = |label: &str,
                    instance: RevisionSnapshot<'_>,
                    signer: &Address,
                    row: RevisionSnapshot<'_>,
                    expected: Option<u64>| {
        let (role, decoded) = if label == "full_width" {
            (
                "record",
                CURRENT
                    .decode(instance, signer, row)
                    .map(|t| t.available.get()),
            )
        } else {
            (
                "previous",
                PREVIOUS
                    .decode(instance, signer, row)
                    .map(|t| u64::from(t.remaining.get())),
            )
        };
        assert_eq!(decoded.ok(), expected, "{label}");
        let snapshot = |s: RevisionSnapshot<'_>| json!({"address": s.address.to_bytes(), "owner": s.owner.to_bytes(), "data": s.data});
        rows.push(json!({"case":label, "role":role, "instance":snapshot(instance), "authority":signer.to_bytes(),
            "record":snapshot(row), "value":expected.map(|v|v.to_string())}));
    };
    test("zero_bump", a, &authority, r, Some(1000));
    let mut changed = data;
    changed[0] ^= bump;
    test(
        "canonical",
        RevisionSnapshot {
            address: &canonical,
            data: &changed,
            ..a
        },
        &authority,
        r,
        Some(1000),
    );
    changed[0] = PREVIOUS.creation_bump(on_curve);
    test(
        "on_curve",
        RevisionSnapshot {
            address: &curve_key,
            data: &changed,
            ..a
        },
        &authority,
        r,
        None,
    );
    test("other_authority", a, &key, r, None);
    test(
        "wrong_key",
        RevisionSnapshot {
            address: &canonical,
            ..a
        },
        &authority,
        r,
        None,
    );
    test(
        "wrong_owner",
        RevisionSnapshot { owner: &key, ..a },
        &authority,
        r,
        None,
    );
    test(
        "record_owner",
        a,
        &authority,
        RevisionSnapshot { owner: &key, ..r },
        None,
    );
    test(
        "wrong_record",
        a,
        &authority,
        RevisionSnapshot {
            address: &other,
            ..r
        },
        None,
    );
    let mut bad_id = PREVIOUS.layout_id();
    bad_id[7] ^= 128;
    test(
        "id_high_bit",
        a,
        &authority,
        RevisionSnapshot { data: &bad_id, ..r },
        None,
    );
    test(
        "short_record",
        a,
        &authority,
        RevisionSnapshot {
            data: &r.data[..7],
            ..r
        },
        None,
    );
    test(
        "long_record",
        a,
        &authority,
        RevisionSnapshot {
            data: &[r.data, &[0]].concat(),
            ..r
        },
        None,
    );
    test(
        "short_instance",
        RevisionSnapshot {
            data: &data[..8],
            ..a
        },
        &authority,
        r,
        None,
    );
    test(
        "long_instance",
        RevisionSnapshot {
            data: &[a.data, &[0]].concat(),
            ..a
        },
        &authority,
        r,
        None,
    );
    for bit in 0..8 {
        changed = data;
        changed[0] ^= 1 << bit;
        test(
            &format!("bump_{bit}"),
            RevisionSnapshot {
                data: &changed,
                ..a
            },
            &authority,
            r,
            None,
        );
    }
    changed = data;
    changed[8] = 1;
    test(
        "reserve",
        RevisionSnapshot {
            data: &changed,
            ..a
        },
        &authority,
        r,
        None,
    );
    for (label, v) in [("too_low", 0u32), ("too_high", 1001)] {
        changed = data;
        changed[1..5].copy_from_slice(&v.to_le_bytes());
        test(
            label,
            RevisionSnapshot {
                data: &changed,
                ..a
            },
            &authority,
            r,
            None,
        );
    }
    for (label, delta, active, expected) in [
        ("negative_underflow", -258i16, 1, None),
        ("positive_overflow", 257, 1, None),
        ("positive_limit", 256, 0, Some(1000)),
        ("nonzero_boolean", -257, 255, Some(1000)),
    ] {
        changed = data;
        changed[5..7].copy_from_slice(&delta.to_le_bytes());
        changed[7] = active;
        test(
            label,
            RevisionSnapshot {
                data: &changed,
                ..a
            },
            &authority,
            r,
            expected,
        );
    }
    changed = [255; 9];
    changed[0] = CURRENT.creation_bump(0);
    test(
        "full_width",
        RevisionSnapshot {
            data: &changed,
            ..a
        },
        &authority,
        RevisionSnapshot {
            address: &other,
            data: &CURRENT.layout_id(),
            ..r
        },
        Some(u64::MAX),
    );
    println!("SNAPSHOTS {}", serde_json::to_string(&rows).unwrap());
}
