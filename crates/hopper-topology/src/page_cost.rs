use std::collections::{BTreeMap, BTreeSet};

/// Each ID is one write in its window. Count unordered pairs once and
/// charge a touched page once across the entire trace.
pub fn score(windows: &[Vec<u64>], page_for: impl Fn(u64) -> u64) -> (usize, u128) {
    let mut pages = BTreeSet::new();
    let mut pairs = 0;
    for window in windows {
        let mut counts = BTreeMap::new();
        for &id in window {
            let page = page_for(id);
            pages.insert(page);
            let count = counts.entry(page).or_insert(0u128);
            pairs += *count;
            *count += 1;
        }
    }
    (pages.len(), pairs)
}
