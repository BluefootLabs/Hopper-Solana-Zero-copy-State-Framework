use std::collections::BTreeMap;

// A missing entry represents zero in the fixture's projected quantities.
// Each caller checks its own account lifecycle or page layout.
pub(super) fn changes<K: Copy + Ord>(
    before: BTreeMap<K, u64>,
    after: BTreeMap<K, u64>,
) -> BTreeMap<K, i128> {
    let mut delta: BTreeMap<_, _> = before
        .into_iter()
        .map(|(key, n)| (key, -i128::from(n)))
        .collect();
    for (key, n) in after {
        *delta.entry(key).or_default() += i128::from(n);
    }
    delta.retain(|_, n| *n != 0);
    delta
}
