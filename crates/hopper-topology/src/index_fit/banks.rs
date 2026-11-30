//! Solve same-page and separate-page constraints for adjacent page pairs.
use super::{Access, Key};
use serde::Serialize;
use std::collections::BTreeMap;

// xor_to_parent[i] is the difference between this slot's routing bit and
// its parent's. Attach the larger root to the smaller one so the lowest
// slot in each unconstrained component deterministically selects bank zero.
struct Equations {
    parent: Vec<usize>,
    xor_to_parent: Vec<u8>,
}

impl Equations {
    fn new(slots: u16) -> Self {
        Self {
            parent: (0..usize::from(slots)).collect(),
            xor_to_parent: vec![0; usize::from(slots)],
        }
    }

    fn root(&mut self, slot: usize) -> (usize, u8) {
        let parent = self.parent[slot];
        if parent != slot {
            let (root, difference) = self.root(parent);
            self.xor_to_parent[slot] ^= difference;
            self.parent[slot] = root;
        }
        (self.parent[slot], self.xor_to_parent[slot])
    }

    fn constrain(&mut self, left: Cell, right: Cell, separate: bool) -> bool {
        let (a, x) = self.root(left.slot);
        let (b, y) = self.root(right.slot);
        let difference = x ^ y ^ left.base_bank ^ right.base_bank ^ u8::from(separate);
        if a == b {
            return difference == 0;
        }
        self.parent[a.max(b)] = a.min(b);
        self.xor_to_parent[a.max(b)] = difference;
        true
    }
}

#[derive(Clone, Copy)]
struct Cell {
    slot: usize,
    base_bank: u8,
}

#[derive(Clone, Copy)]
struct Group {
    cell: Cell,
    writable: bool,
}

#[derive(Default)]
struct History {
    readers: Vec<(usize, Cell)>,
    writers: Vec<(usize, Cell)>,
}

fn logical_conflict(a: &Access<'_>, b: &Access<'_>) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short
        .iter()
        .any(|(key, writable)| long.get(key).is_some_and(|other| *writable || *other))
}

/// The final requirement encountered in an inconsistent set of equations.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Contradiction {
    window: usize,
    transaction: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    other_transaction: Option<usize>,
    namespace: String,
    records: [String; 2],
}

impl std::fmt::Display for Contradiction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "window {}, transaction {}",
            self.window, self.transaction
        )?;
        if let Some(other) = self.other_transaction {
            write!(f, " versus transaction {other}")?;
        }
        write!(f, ", records {} and {}", self.records[0], self.records[1])?;
        if !self.namespace.is_empty() {
            write!(f, " in namespace {:?}", self.namespace)?;
        }
        Ok(())
    }
}

pub(super) fn synthesize(
    windows: &[Vec<Access<'_>>],
    slots: u16,
) -> Result<Vec<u8>, Contradiction> {
    let mut equations = Equations::new(slots);
    for (window_id, window) in windows.iter().enumerate() {
        // Locks can only collide inside one namespace and one adjacent page pair.
        let mut previous = BTreeMap::<_, History>::new();
        for (position, tx) in window.iter().enumerate() {
            let mut groups = BTreeMap::<_, Group>::new();
            for (&key, &writable) in tx {
                let Key::Record(namespace, id) = key else {
                    continue;
                };
                let page = id / u64::from(slots);
                let cell = Cell {
                    slot: (id % u64::from(slots)) as usize,
                    base_bank: (page & 1) as u8,
                };
                let group = groups
                    .entry((namespace, page >> 1))
                    .or_insert(Group { cell, writable });
                if !equations.constrain(group.cell, cell, false) {
                    return Err(Contradiction {
                        window: window_id,
                        transaction: position,
                        other_transaction: None,
                        namespace: namespace.into(),
                        records: [group.cell.id(slots, page >> 1).to_string(), id.to_string()],
                    });
                }
                group.writable |= writable;
            }
            for (region, group) in groups {
                let earlier = previous.entry(region).or_default();
                let readers = if group.writable {
                    earlier.readers.as_slice()
                } else {
                    &[]
                };
                for &(other, prior) in earlier.writers.iter().chain(readers) {
                    if !logical_conflict(&window[other], tx)
                        && !equations.constrain(prior, group.cell, true)
                    {
                        return Err(Contradiction {
                            window: window_id,
                            transaction: position,
                            other_transaction: Some(other),
                            namespace: region.0.into(),
                            records: [
                                prior.id(slots, region.1).to_string(),
                                group.cell.id(slots, region.1).to_string(),
                            ],
                        });
                    }
                }
                let history = if group.writable {
                    &mut earlier.writers
                } else {
                    &mut earlier.readers
                };
                history.push((position, group.cell));
            }
        }
    }
    let mut bits = vec![0; usize::from(slots).div_ceil(8)];
    for i in 0..usize::from(slots) {
        bits[i >> 3] |= equations.root(i).1 << (i & 7);
    }
    Ok(bits)
}

impl Cell {
    fn id(self, slots: u16, region: u64) -> u64 {
        ((region << 1) | u64::from(self.base_bank)) * u64::from(slots) + self.slot as u64
    }
}
