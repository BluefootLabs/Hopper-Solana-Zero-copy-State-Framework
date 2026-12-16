/// Flags and the wide epoch sit outside the eight layout bytes.
#[allow(dead_code)]
pub(super) fn header_mutations(header: usize) -> impl Iterator<Item = (usize, u8)> {
    let end = header.min(12);
    (end.saturating_sub(8)..end).flat_map(|offset| (0..8).map(move |bit| (offset, 1u8 << bit)))
}

/// Each bit of `bytes` identity bytes, as an offset into them and a mask.
#[allow(dead_code)]
pub(super) fn mutations(bytes: usize) -> impl Iterator<Item = (usize, u8)> {
    (0..bytes).flat_map(|offset| (0..8).map(move |bit| (offset, 1u8 << bit)))
}
