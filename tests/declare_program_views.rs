#![cfg(feature = "proc-macros")]

//! The argument decoders `declare_program!` generates, held to the Borsh
//! crate itself: whatever Borsh reads they read to the same value, and
//! whatever Borsh refuses they refuse.

use borsh::{BorshDeserialize, BorshSerialize};
use hopper::prelude::ProgramError;

hopper::declare_program!(survey, "tests/fixtures/anchor_idl_survey.json", decode_checked { * });

// The arguments of `chart` as a program written with Anchor declares
// them. Borsh's own derive reads and writes these.
#[derive(BorshSerialize, BorshDeserialize, Clone, Copy)]
enum Band {
    Low,
    Mid,
    High,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Mark {
    at: f64,
    band: Band,
    kept: bool,
}

#[derive(BorshSerialize, BorshDeserialize)]
enum Note {
    Plain,
    Text(String),
    Pinned { at: f64, by: [u8; 32] },
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Chart {
    scale: f64,
    bias: Option<f32>,
    heights: Vec<f32>,
    corners: [f64; 2],
    serial: [u8; 32],
    bands: Vec<Vec<Band>>,
    labels: Vec<[String; 2]>,
    grid: Vec<Option<[u32; 3]>>,
    marks: Vec<Mark>,
    note: Note,
}

fn charts() -> Vec<Chart> {
    vec![
        // Nothing past the fixed part but counts and tags.
        Chart {
            scale: 0.0,
            bias: None,
            heights: vec![],
            corners: [0.0, -0.0],
            serial: [0; 32],
            bands: vec![],
            labels: vec![],
            grid: vec![],
            marks: vec![],
            note: Note::Plain,
        },
        Chart {
            scale: 2.5,
            bias: Some(-0.125),
            heights: vec![1.0, f32::INFINITY, f32::MIN_POSITIVE],
            corners: [f64::MAX, f64::NEG_INFINITY],
            serial: core::array::from_fn(|at| at as u8 * 7 + 1),
            bands: vec![vec![Band::Low, Band::High], vec![], vec![Band::Mid]],
            labels: vec![["north".into(), "été".into()], [String::new(), "s".into()]],
            grid: vec![Some([1, 2, u32::MAX]), None, Some([0, 0, 0])],
            marks: vec![
                Mark {
                    at: 3.75,
                    band: Band::High,
                    kept: true,
                },
                Mark {
                    at: -1e300,
                    band: Band::Low,
                    kept: false,
                },
            ],
            note: Note::Pinned {
                at: 9.5,
                by: [0xa7; 32],
            },
        },
        Chart {
            scale: -7.0,
            bias: Some(0.0),
            heights: vec![0.5],
            corners: [1.0, 2.0],
            serial: [0xff; 32],
            bands: vec![vec![Band::Mid]],
            labels: vec![["a".into(), "b".into()]],
            grid: vec![None],
            marks: vec![],
            note: Note::Text("pegged at dusk".into()),
        },
    ]
}

/// The view, copied out into the type Borsh derives for.
fn owned(view: &survey::inputs::Chart<'_>) -> Chart {
    let band = |band: survey::views::Band| match band {
        survey::views::Band::Low => Band::Low,
        survey::views::Band::Mid => Band::Mid,
        survey::views::Band::High => Band::High,
    };
    let mut corners = view.corners.iter();
    Chart {
        scale: view.scale,
        bias: view.bias,
        heights: view.heights.iter().collect(),
        corners: [corners.next().unwrap(), corners.next().unwrap()],
        serial: *view.serial,
        bands: view
            .bands
            .iter()
            .map(|row| row.iter().map(band).collect())
            .collect(),
        labels: view
            .labels
            .iter()
            .map(|pair| {
                assert_eq!(pair.len(), 2);
                let mut pair = pair.iter();
                [pair.next().unwrap().into(), pair.next().unwrap().into()]
            })
            .collect(),
        grid: view
            .grid
            .iter()
            .map(|cell| {
                cell.map(|cell| {
                    let mut cell = cell.iter();
                    [
                        cell.next().unwrap(),
                        cell.next().unwrap(),
                        cell.next().unwrap(),
                    ]
                })
            })
            .collect(),
        marks: view
            .marks
            .iter()
            .map(|mark| Mark {
                at: mark.at,
                band: match mark.band {
                    0 => Band::Low,
                    1 => Band::Mid,
                    _ => Band::High,
                },
                kept: mark.kept,
            })
            .collect(),
        note: match view.note {
            survey::views::Note::Plain => Note::Plain,
            survey::views::Note::Text(text) => Note::Text(text.into()),
            survey::views::Note::Pinned { at, by } => Note::Pinned {
                at,
                by: *by.as_array(),
            },
        },
    }
}

/// Read `bytes` both ways. Whether both accepted them: they must agree on
/// that, and on every bit of the value when they did.
fn both_accept(bytes: &[u8], what: &str) -> bool {
    // Anchor reads arguments from the front and leaves what follows.
    let theirs = Chart::deserialize(&mut &bytes[..]);
    let ours = survey::inputs::Chart::parse(bytes);
    match (theirs, ours) {
        (Ok(theirs), Ok(ours)) => {
            assert_eq!(
                borsh::to_vec(&owned(&ours)).unwrap(),
                borsh::to_vec(&theirs).unwrap(),
                "{what}"
            );
            true
        }
        (Err(_), Err(_)) => false,
        (theirs, ours) => panic!(
            "{what}: Borsh {}, the generated decoder {}",
            if theirs.is_ok() { "accepts" } else { "refuses" },
            if ours.is_ok() { "accepts" } else { "refuses" },
        ),
    }
}

#[test]
fn what_borsh_wrote_is_read_back_to_the_same_bytes() {
    for chart in charts() {
        let bytes = borsh::to_vec(&chart).unwrap();
        let view = survey::inputs::Chart::parse(&bytes).unwrap();
        assert_eq!(borsh::to_vec(&owned(&view)).unwrap(), bytes);
        // Strings and the wide integer are the caller's own bytes.
        let within = |part: &[u8]| bytes.as_ptr_range().contains(&part.as_ptr());
        assert!(within(view.serial));
        for pair in view.labels {
            for label in pair {
                assert!(label.is_empty() || within(label.as_bytes()));
            }
        }
        // Bytes after the arguments are left alone, as Anchor leaves them.
        let mut longer = bytes.clone();
        longer.extend_from_slice(&[0xee; 5]);
        assert!(both_accept(&longer, "five bytes after the arguments"));
    }
}

#[test]
fn every_changed_byte_gets_the_answer_borsh_gives() {
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for chart in charts() {
        let bytes = borsh::to_vec(&chart).unwrap();
        for end in 0..bytes.len() {
            // Cut short, every chart is refused by both.
            assert!(!both_accept(
                &bytes[..end],
                &format!("the first {end} bytes")
            ));
            refused += 1;
        }
        for at in 0..bytes.len() {
            for value in 0..=u8::MAX {
                if bytes[at] == value {
                    continue;
                }
                let mut changed = bytes.clone();
                changed[at] = value;
                if both_accept(&changed, &format!("byte {at} set to {value}")) {
                    accepted += 1;
                } else {
                    refused += 1;
                }
            }
        }
    }
    println!("{accepted} accepted alike, {refused} refused alike");
    assert!(accepted > 10_000);
    assert!(refused > 10_000);
}

#[test]
fn a_nan_is_refused_wherever_a_float_is_read() {
    let chart = &charts()[1];
    let bytes = borsh::to_vec(chart).unwrap();
    assert!(survey::inputs::Chart::parse(&bytes).is_ok());
    // scale, bias after its tag, and the first height after its count.
    for (at, width) in [(0, 8), (9, 4), (17, 4)] {
        let mut changed = bytes.clone();
        changed[at..at + width].fill(0xff);
        assert!(matches!(
            survey::inputs::Chart::parse(&changed),
            Err(ProgramError::InvalidAccountData)
        ));
        assert!(Chart::deserialize(&mut &changed[..]).is_err());
    }

    // A decoder that borrows nothing takes no lifetime.
    let level: survey::inputs::Level = survey::inputs::Level::parse(&1.5f32.to_le_bytes()).unwrap();
    assert_eq!(level.reading, 1.5);
    assert!(survey::inputs::Level::parse(&f32::NAN.to_le_bytes()).is_err());
    assert!(survey::inputs::Level::parse(&[0, 0, 0]).is_err());
}

#[test]
fn stored_borsh_fields_borrow_the_account_even_when_no_handler_takes_its_type() {
    let mut bytes = vec![33, 42];
    bytes.extend(borsh::to_vec(&("book", vec![Note::Text("ink".into())])).unwrap());
    let used = bytes.len();
    bytes.extend([0xff; 8]);
    let account = survey::accounts::Notebook::from_bytes(&bytes).unwrap();
    let fields = survey::views::Notebook::from_account(account).unwrap();
    assert_eq!(fields.title.as_ptr(), bytes[6..].as_ptr());
    let survey::views::Note::Text(text) = fields.notes.iter().next().unwrap() else {
        panic!("wrong note")
    };
    assert_eq!(text, "ink");
    assert_eq!(text.as_ptr(), bytes[used - 3..].as_ptr());
    for len in 2..used {
        if let Ok(account) = survey::accounts::Notebook::from_bytes(&bytes[..len]) {
            assert!(survey::views::Notebook::from_account(account).is_err());
        }
    }
    bytes[used - 3] = 0xff;
    let account = survey::accounts::Notebook::from_bytes(&bytes).unwrap();
    assert!(survey::views::Notebook::from_account(account).is_err());
}
