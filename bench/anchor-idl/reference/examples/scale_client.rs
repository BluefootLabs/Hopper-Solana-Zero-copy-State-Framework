//! Print the scale transactions using the client types that Anchor generated.
use anchor_lang::{prelude::Pubkey, InstructionData, ToAccountMetas};

fn main() {
    let scale = Pubkey::new_from_array([0x52; 32]);
    let tare = weighbridge::instruction::Tare {
        keeper: Pubkey::new_from_array([0x61; 32]),
        gross: u128::MAX / 3,
        weighed: 88_000,
        last_slot: 301_774_112,
        flags: [9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6],
    };
    let mut instructions = vec![
        (
            "tare",
            weighbridge::accounts::Tare { scale }.to_account_metas(None),
            tare.data(),
        ),
        (
            "tally",
            weighbridge::accounts::Scales { scale }.to_account_metas(None),
            weighbridge::instruction::Tally {}.data(),
        ),
    ];
    for mask in 0..16 {
        let adjust = weighbridge::instruction::Adjust {
            fee: (mask & 1 != 0).then_some(u64::MAX),
            keeper: (mask & 2 != 0).then_some(Pubkey::new_from_array([0x61; 32])),
            window: (mask & 4 != 0).then_some(weighbridge::Window {
                from: -71,
                hours: 513,
            }),
            open: mask & 8 != 0,
        };
        instructions.push((
            "adjust",
            weighbridge::accounts::Read { lane: scale }.to_account_metas(None),
            adjust.data(),
        ));
    }
    for count in [0, 3, 16] {
        let inspect = weighbridge::instruction::Inspect {
            seals: (0..count)
                .map(|index| weighbridge::Seal {
                    id: u64::MAX - index,
                    intact: index % 2 == 0,
                })
                .collect(),
            inspector: Pubkey::new_from_array([0x61; 32]),
            passed: count != 0,
        };
        instructions.push((
            "inspect",
            weighbridge::accounts::Read { lane: scale }.to_account_metas(None),
            inspect.data(),
        ));
    }
    for toll in [None, Some(0)] {
        for class in [
            weighbridge::Class::Car,
            weighbridge::Class::Truck { axles: 6 },
            weighbridge::Class::Convoy(513, "Tōkyō".into()),
        ] {
            let admit = weighbridge::instruction::Admit {
                stop: weighbridge::Stop {
                    town: "Málaga".into(),
                    km: 76543,
                    toll,
                },
                class,
                fee: u64::MAX,
            };
            instructions.push((
                "admit",
                weighbridge::accounts::Read { lane: scale }.to_account_metas(None),
                admit.data(),
            ));
        }
    }
    for (plate, loads, limit) in [
        ("", vec![], None),
        ("A", vec![0, 0xabcdef01, u32::MAX], Some(0)),
        ("Málaga", vec![513; 16], Some(u32::MAX)),
    ] {
        let ix = weighbridge::instruction::Weigh {
            plate: plate.into(),
            loads,
            limit,
        };
        instructions.push((
            "weigh",
            weighbridge::accounts::Read { lane: scale }.to_account_metas(None),
            ix.data(),
        ));
    }
    for mask in 0..9 {
        let empty = mask == 8;
        let ix = weighbridge::instruction::Declare {
            cargo: if empty { vec![] } else { vec![0xfa, 0, 0xff] },
            consignee: (mask & 1 != 0 || empty).then_some(scale),
            note: (mask & 2 != 0 || empty).then(|| if empty { "".into() } else { "Å".into() }),
            hazards: (mask & 4 != 0 || empty).then(|| {
                if empty {
                    vec![]
                } else {
                    vec![0, 513, u16::MAX]
                }
            }),
        };
        instructions.push((
            "declare",
            weighbridge::accounts::Read { lane: scale }.to_account_metas(None),
            ix.data(),
        ));
    }
    for (name, metas, data) in instructions {
        let [meta] = metas.as_slice() else {
            panic!("expected one scale")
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
