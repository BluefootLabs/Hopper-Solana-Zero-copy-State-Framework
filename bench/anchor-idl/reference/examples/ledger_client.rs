//! Print the ledger and dial transactions using the client types that Anchor generated.
use anchor_lang::{prelude::Pubkey, InstructionData, ToAccountMetas};
use weighbridge::{Class, Grade, Ledger, Seal, Stop, Window};

fn ledgers(keeper: Pubkey, inspector: Pubkey) -> Vec<Ledger> {
    vec![
        // Nothing past the fixed part but counts and tags.
        Ledger {
            keeper,
            opened_at: 0,
            crossings: 0,
            fee: 0,
            open: false,
            grade: Grade::Light,
            window: Window { from: 0, hours: 0 },
            limits: [0; 4],
            plate: String::new(),
            last: Seal {
                id: 0,
                intact: false,
            },
            seals: vec![],
            cargo: vec![],
            closed_at: None,
            note: None,
            stop: Stop {
                town: String::new(),
                km: 0,
                toll: None,
            },
            class: Class::Car,
            stops: vec![],
            inspector,
            total: 0,
        },
        // A ledger in use.
        Ledger {
            keeper,
            opened_at: -1_700_000_000,
            crossings: 4_321,
            fee: 250,
            open: true,
            grade: Grade::Medium,
            window: Window {
                from: 21_600,
                hours: 18,
            },
            limits: [3_500, 7_500, 18_000, 44_000],
            plate: "MÁ-4471".into(),
            last: Seal {
                id: 77,
                intact: true,
            },
            seals: vec![
                Seal {
                    id: 75,
                    intact: true,
                },
                Seal {
                    id: 76,
                    intact: false,
                },
                Seal {
                    id: 77,
                    intact: true,
                },
            ],
            cargo: vec![0xfa, 0, 0xff, 7],
            closed_at: Some(-1),
            note: Some("Å".into()),
            stop: Stop {
                town: "Málaga".into(),
                km: 76_543,
                toll: Some(0),
            },
            class: Class::Truck { axles: 6 },
            stops: vec![
                Stop {
                    town: "Tōkyō".into(),
                    km: 1,
                    toll: None,
                },
                Stop {
                    town: String::new(),
                    km: u32::MAX,
                    toll: Some(u64::MAX),
                },
            ],
            inspector,
            total: u64::MAX,
        },
        // Long text, the widest integers and more of everything.
        Ledger {
            keeper,
            opened_at: i64::MIN,
            crossings: u64::MAX - 1,
            fee: u32::MAX,
            open: true,
            grade: Grade::Heavy,
            window: Window {
                from: i64::MAX,
                hours: u16::MAX,
            },
            limits: [u32::MAX, 0, 1, 0x0102_0304],
            plate: "Ж".repeat(24),
            last: Seal {
                id: u64::MAX,
                intact: false,
            },
            seals: (0..16)
                .map(|index| Seal {
                    id: u64::MAX - index,
                    intact: index % 3 == 0,
                })
                .collect(),
            cargo: (0..64).map(|index| index * 4 + 3).collect(),
            closed_at: Some(i64::MAX),
            note: Some("ö".repeat(40)),
            stop: Stop {
                town: "Tōkyō".into(),
                km: 513,
                toll: Some(1),
            },
            class: Class::Convoy(513, "Málaga".into()),
            stops: (0..5)
                .map(|index| Stop {
                    town: "é".repeat(index),
                    km: index as u32 * 1_000,
                    toll: (index % 2 == 1).then_some(index as u64),
                })
                .collect(),
            inspector,
            total: 1 << 63,
        },
    ]
}

fn main() {
    let ledger = Pubkey::new_from_array([0x4c; 32]);
    let dial = Pubkey::new_from_array([0x44; 32]);
    let keeper = Pubkey::new_from_array([0x61; 32]);
    let inspector = Pubkey::new_from_array([0x69; 32]);
    let mut instructions = Vec::new();
    for entry in ledgers(keeper, inspector) {
        instructions.push((
            "record",
            weighbridge::accounts::Record { ledger }.to_account_metas(None),
            weighbridge::instruction::Record { entry }.data(),
        ));
        let books = || weighbridge::accounts::Books { ledger }.to_account_metas(None);
        instructions.push(("peek", books(), weighbridge::instruction::Peek {}.data()));
        instructions.push(("total", books(), weighbridge::instruction::Total {}.data()));
        instructions.push(("audit", books(), weighbridge::instruction::Audit {}.data()));
    }
    for calibrate in [
        weighbridge::instruction::Calibrate {
            kind: 0,
            level: 0,
            armed: false,
            peak: 0,
            first_at: 0,
            first_low: false,
            second_at: 0,
            second_low: false,
            ticks: 0,
        },
        weighbridge::instruction::Calibrate {
            kind: 201,
            level: u64::MAX,
            armed: true,
            peak: u128::MAX / 5,
            first_at: 0xabcd_ef01,
            first_low: true,
            second_at: 513,
            second_low: false,
            ticks: u16::MAX,
        },
    ] {
        instructions.push((
            "calibrate",
            weighbridge::accounts::Calibrate { dial }.to_account_metas(None),
            calibrate.data(),
        ));
        instructions.push((
            "gauge",
            weighbridge::accounts::Dials { dial }.to_account_metas(None),
            weighbridge::instruction::Gauge {}.data(),
        ));
    }
    for (name, metas, data) in instructions {
        let [meta] = metas.as_slice() else {
            panic!("expected one account")
        };
        let bytes: String = data.iter().map(|b| format!("{b:02x}")).collect();
        println!(
            "{name} {} {} {} {} {bytes}",
            weighbridge::ID,
            meta.pubkey,
            meta.is_signer,
            meta.is_writable
        );
    }
}
