//! What the weighbridge answers for each instruction, worked out from the
//! values Anchor decoded for it. The handlers call these and so does the
//! test that checks a call, so the two cannot drift. Nothing here depends
//! on Anchor.

/// Fold bytes into a running number. Order and length both count, so two
/// inputs that differ anywhere answer differently.
pub fn fold(seen: u64, bytes: &[u8]) -> u64 {
    let mut seen = seen.wrapping_mul(8191).wrapping_add(bytes.len() as u64);
    for byte in bytes {
        seen = seen.wrapping_mul(8191).wrapping_add(u64::from(*byte));
    }
    seen
}

/// A value that may be absent. Absent answers differently from every value
/// that is there, an empty one included.
fn maybe(seen: u64, bytes: Option<&[u8]>) -> u64 {
    match bytes {
        Some(bytes) => fold(seen.wrapping_add(1), bytes),
        None => seen.wrapping_mul(977).wrapping_add(3),
    }
}

/// A truck on the scale: its plate, the load on each axle, and the limit
/// it is weighed against when there is one.
pub fn weigh(plate: &str, loads: &[u32], limit: Option<u32>) -> u64 {
    let seen = fold(11, plate.as_bytes());
    let seen = fold(seen, &(loads.len() as u64).to_le_bytes());
    let seen = loads
        .iter()
        .fold(seen, |seen, load| fold(seen, &load.to_le_bytes()));
    maybe(seen, limit.map(u32::to_le_bytes).as_ref().map(|b| &b[..]))
}

/// What a truck carries: the cargo sheet, who it is for, a note, and the
/// hazard codes on it.
pub fn declare(
    cargo: &[u8],
    consignee: Option<&[u8; 32]>,
    note: Option<&str>,
    hazards: Option<&[u16]>,
) -> u64 {
    let seen = fold(23, cargo);
    let seen = maybe(seen, consignee.map(|key| &key[..]));
    let seen = maybe(seen, note.map(str::as_bytes));
    match hazards {
        Some(codes) => codes.iter().fold(
            fold(seen.wrapping_add(1), &(codes.len() as u64).to_le_bytes()),
            |seen, code| fold(seen, &code.to_le_bytes()),
        ),
        None => seen.wrapping_mul(977).wrapping_add(3),
    }
}

/// The seals an inspector looked at, each with its number and whether it
/// was intact.
pub fn inspect(
    seals: impl Iterator<Item = (u64, bool)>,
    inspector: &[u8; 32],
    passed: bool,
) -> u64 {
    let mut count = 0u64;
    let seen = seals.fold(37, |seen, (id, intact)| {
        count += 1;
        fold(fold(seen, &id.to_le_bytes()), &[u8::from(intact)])
    });
    let seen = fold(seen, &count.to_le_bytes());
    fold(fold(seen, inspector), &[u8::from(passed)])
}

/// What kind of vehicle is at the gate.
pub enum Class<'a> {
    Car,
    Truck { axles: u8 },
    Convoy(u16, &'a str),
}

/// A vehicle let through: where it stops next, what it is, and its fee.
pub fn admit(town: &str, km: u32, toll: Option<u64>, class: Class<'_>, fee: u64) -> u64 {
    let seen = fold(41, town.as_bytes());
    let seen = fold(seen, &km.to_le_bytes());
    let seen = maybe(seen, toll.map(u64::to_le_bytes).as_ref().map(|b| &b[..]));
    let seen = match class {
        Class::Car => seen.wrapping_add(101),
        Class::Truck { axles } => fold(seen.wrapping_add(202), &[axles]),
        Class::Convoy(length, lead) => fold(
            fold(seen.wrapping_add(303), &length.to_le_bytes()),
            lead.as_bytes(),
        ),
    };
    fold(seen, &fee.to_le_bytes())
}

/// New settings for the bridge, each one optional: the fee, the keeper,
/// and the window it is open in as a start time and a number of hours.
pub fn adjust(
    fee: Option<u64>,
    keeper: Option<&[u8; 32]>,
    window: Option<(i64, u16)>,
    open: bool,
) -> u64 {
    let seen = maybe(53, fee.map(u64::to_le_bytes).as_ref().map(|b| &b[..]));
    let seen = maybe(seen, keeper.map(|key| &key[..]));
    let seen = match window {
        Some((from, hours)) => fold(
            fold(seen.wrapping_add(1), &from.to_le_bytes()),
            &hours.to_le_bytes(),
        ),
        None => seen.wrapping_mul(977).wrapping_add(3),
    };
    fold(seen, &[u8::from(open)])
}
