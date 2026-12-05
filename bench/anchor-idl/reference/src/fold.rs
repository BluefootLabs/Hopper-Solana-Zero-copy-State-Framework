//! What the weighbridge answers for each instruction, worked out from the
//! values Anchor decoded for it. The handlers call these and so does the
//! test that checks a call, so the two cannot drift. Nothing here depends
//! on Anchor.

/// Fold bytes into a running number. Order and length both count, so two
/// inputs that differ anywhere answer differently.
///
/// Never inlined: a compiler that knows the length of a key unrolls the
/// loop thirty-two times at every call, and a program that folds a whole
/// account would be mostly this function. Both programs that include this
/// file pay the same call.
#[inline(never)]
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

/// Where a vehicle stops next: the town, how far, and the toll there when
/// there is one.
pub struct Stop<'a> {
    pub town: &'a [u8],
    pub km: u32,
    pub toll: Option<u64>,
}

fn stop(seen: u64, stop: &Stop<'_>) -> u64 {
    let seen = fold(seen, stop.town);
    let seen = fold(seen, &stop.km.to_le_bytes());
    maybe(
        seen,
        stop.toll.map(u64::to_le_bytes).as_ref().map(|b| &b[..]),
    )
}

fn class(seen: u64, class: &Class<'_>) -> u64 {
    match class {
        Class::Car => seen.wrapping_add(101),
        Class::Truck { axles } => fold(seen.wrapping_add(202), &[*axles]),
        Class::Convoy(length, lead) => fold(
            fold(seen.wrapping_add(303), &length.to_le_bytes()),
            lead.as_bytes(),
        ),
    }
}

/// A vehicle let through: where it stops next, what it is, and its fee.
pub fn admit(town: &str, km: u32, toll: Option<u64>, kind: Class<'_>, fee: u64) -> u64 {
    let next = Stop {
        town: town.as_bytes(),
        km,
        toll,
    };
    let seen = class(stop(41, &next), &kind);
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

/// The numbers a toll display shows from a ledger. All four sit at a fixed
/// place in the account.
pub fn peek(crossings: u64, fee: u32, hours: u16, last_limit: u32) -> u64 {
    let seen = fold(61, &crossings.to_le_bytes());
    let seen = fold(seen, &fee.to_le_bytes());
    let seen = fold(seen, &hours.to_le_bytes());
    fold(seen, &last_limit.to_le_bytes())
}

/// The last field of a ledger, which sits after every string and vector
/// in it.
pub fn total(total: u64) -> u64 {
    fold(67, &total.to_le_bytes())
}

/// Every field of a ledger, in the order the account keeps them.
pub struct Ledger<'a, Seals, Stops> {
    pub keeper: &'a [u8; 32],
    pub opened_at: i64,
    pub crossings: u64,
    pub fee: u32,
    pub open: bool,
    pub grade: u8,
    pub window: (i64, u16),
    pub limits: [u32; 4],
    pub plate: &'a str,
    pub last: (u64, bool),
    pub seals: Seals,
    pub cargo: &'a [u8],
    pub closed_at: Option<i64>,
    pub note: Option<&'a str>,
    pub stop: Stop<'a>,
    pub class: Class<'a>,
    pub stops: Stops,
    pub inspector: &'a [u8; 32],
    pub total: u64,
}

/// A ledger read whole.
pub fn audit<'a, Seals, Stops>(ledger: Ledger<'a, Seals, Stops>) -> u64
where
    Seals: Iterator<Item = (u64, bool)>,
    Stops: Iterator<Item = Stop<'a>>,
{
    let seen = fold(71, ledger.keeper);
    let seen = fold(seen, &ledger.opened_at.to_le_bytes());
    let seen = fold(seen, &ledger.crossings.to_le_bytes());
    let seen = fold(seen, &ledger.fee.to_le_bytes());
    let seen = fold(seen, &[u8::from(ledger.open), ledger.grade]);
    let seen = fold(seen, &ledger.window.0.to_le_bytes());
    let seen = fold(seen, &ledger.window.1.to_le_bytes());
    let seen = ledger
        .limits
        .iter()
        .fold(seen, |seen, limit| fold(seen, &limit.to_le_bytes()));
    let seen = fold(seen, ledger.plate.as_bytes());
    let seen = fold(
        fold(seen, &ledger.last.0.to_le_bytes()),
        &[u8::from(ledger.last.1)],
    );
    let mut count = 0u64;
    let seen = ledger.seals.fold(seen, |seen, (id, intact)| {
        count += 1;
        fold(fold(seen, &id.to_le_bytes()), &[u8::from(intact)])
    });
    let seen = fold(seen, &count.to_le_bytes());
    let seen = fold(seen, ledger.cargo);
    let seen = maybe(
        seen,
        ledger
            .closed_at
            .map(i64::to_le_bytes)
            .as_ref()
            .map(|b| &b[..]),
    );
    let seen = maybe(seen, ledger.note.map(str::as_bytes));
    let seen = class(stop(seen, &ledger.stop), &ledger.class);
    let mut count = 0u64;
    let seen = ledger.stops.fold(seen, |seen, next| {
        count += 1;
        stop(seen, &next)
    });
    let seen = fold(seen, &count.to_le_bytes());
    let seen = fold(seen, ledger.inspector);
    fold(seen, &ledger.total.to_le_bytes())
}

/// A scale's running totals. The account is zero-copy: the program keeps
/// it as the struct sits in memory.
pub fn tally(
    keeper: &[u8; 32],
    gross: u128,
    weighed: u64,
    last_slot: u64,
    flags: &[u8; 16],
) -> u64 {
    let seen = fold(73, keeper);
    let seen = fold(seen, &gross.to_le_bytes());
    let seen = fold(seen, &weighed.to_le_bytes());
    let seen = fold(seen, &last_slot.to_le_bytes());
    fold(seen, flags)
}

/// A dial's reading. Also zero-copy, and laid out as C lays a struct out,
/// so there are gaps between its fields.
pub fn gauge(
    kind: u8,
    level: u64,
    armed: bool,
    peak: u128,
    notches: [(u32, bool); 2],
    ticks: u16,
) -> u64 {
    let seen = fold(79, &[kind]);
    let seen = fold(seen, &level.to_le_bytes());
    let seen = fold(seen, &[u8::from(armed)]);
    let seen = fold(seen, &peak.to_le_bytes());
    let seen = notches.iter().fold(seen, |seen, (at, low)| {
        fold(fold(seen, &at.to_le_bytes()), &[u8::from(*low)])
    });
    fold(seen, &ticks.to_le_bytes())
}
