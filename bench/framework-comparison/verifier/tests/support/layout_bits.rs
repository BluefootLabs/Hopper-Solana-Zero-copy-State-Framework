/// Flags and the wide epoch sit outside the eight layout bytes.
pub(super) fn mutations(header: usize) -> impl Iterator<Item = (usize, u8)> {
    let end = header.min(12);
    (end - 8..end).flat_map(|offset| (0..8).map(move |bit| (offset, 1u8 << bit)))
}
