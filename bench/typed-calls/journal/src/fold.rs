//! What the journal answers for each instruction, worked out from the
//! values it read. The handlers call these and so does the test that checks
//! a call, so the two cannot drift.

/// Fold bytes into a running number. Order and length both count, so two
/// inputs that differ anywhere answer differently.
pub fn fold(seen: u64, bytes: &[u8]) -> u64 {
    let mut seen = seen.wrapping_mul(131).wrapping_add(bytes.len() as u64);
    for byte in bytes {
        seen = seen.wrapping_mul(131).wrapping_add(u64::from(*byte));
    }
    seen
}

pub fn title(name: &str) -> u64 {
    fold(1, name.as_bytes())
}

pub fn describe(text: &str) -> u64 {
    fold(2, text.as_bytes())
}

pub fn tally(marks: impl Iterator<Item = u64>) -> u64 {
    marks.fold(3, |seen, mark| fold(seen, &mark.to_le_bytes()))
}

pub fn tag(tags: &[u8]) -> u64 {
    fold(4, tags)
}

/// An absent value answers differently from every value that is there.
pub fn pace(every: Option<u64>, keeper: Option<&[u8; 32]>) -> u64 {
    let seen = match every {
        Some(every) => fold(5, &every.to_le_bytes()),
        None => 50,
    };
    match keeper {
        Some(keeper) => fold(seen, keeper),
        None => seen.wrapping_add(7),
    }
}

pub fn chapter(text: &str) -> u64 {
    fold(8, text.as_bytes())
}

pub fn append(page: u16, body: &[u8]) -> u64 {
    fold(6 + u64::from(page), body)
}

pub fn entry(
    page: u16,
    limit: Option<u64>,
    title: &str,
    marks: impl Iterator<Item = u64>,
    body: &[u8],
) -> u64 {
    let seen = fold(7 + u64::from(page), title.as_bytes());
    let seen = match limit {
        Some(limit) => fold(seen, &limit.to_le_bytes()),
        None => seen.wrapping_add(11),
    };
    let seen = marks.fold(seen, |seen, mark| fold(seen, &mark.to_le_bytes()));
    fold(seen, body)
}
