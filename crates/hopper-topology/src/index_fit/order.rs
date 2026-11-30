//! Order-preserving dependency depth for equal-duration transactions and unlimited workers.
use super::{mapped_locks, Access, Key};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default)]
struct History {
    writer: Option<usize>,
    deepest_reader: Option<usize>,
}

struct Step<'a> {
    depth: usize,
    predecessor: Option<(usize, Key<'a>)>,
}

struct Schedule<'a> {
    steps: Vec<Step<'a>>,
    last: usize,
}

impl<'a> Schedule<'a> {
    fn build(window: &[Access<'a>], page_for: &impl Fn(u64) -> u64) -> Self {
        let mut history = BTreeMap::<_, History>::new();
        let mut steps = Vec::<Step>::with_capacity(window.len());
        let mut last = 0;
        for (position, tx) in window.iter().enumerate() {
            let locks = mapped_locks(tx, page_for);
            let mut depth = 1;
            let mut predecessor = None;
            for (key, &writable) in &locks {
                if let Some(prior) = history.get(key) {
                    for p in [prior.writer, prior.deepest_reader.filter(|_| writable)]
                        .into_iter()
                        .flatten()
                    {
                        if steps[p].depth >= depth {
                            depth = steps[p].depth + 1;
                            predecessor = Some((p, *key));
                        }
                    }
                }
            }
            steps.push(Step { depth, predecessor });
            if depth > steps[last].depth {
                last = position;
            }
            for (key, writable) in locks {
                let prior = history.entry(key).or_default();
                if writable {
                    prior.writer = Some(position);
                    prior.deepest_reader = None;
                } else if prior.deepest_reader.is_none_or(|p| steps[p].depth < depth) {
                    prior.deepest_reader = Some(position);
                }
            }
        }
        Self { steps, last }
    }

    fn depth(&self) -> usize {
        self.steps[self.last].depth
    }

    fn batches(&self) -> Vec<Vec<usize>> {
        let mut batches = vec![Vec::new(); self.depth()];
        for (position, step) in self.steps.iter().enumerate() {
            batches[step.depth - 1].push(position);
        }
        batches
    }

    fn witness(&self, physical: bool) -> Vec<Stage> {
        let mut stages = Vec::with_capacity(self.depth());
        let mut at = self.last;
        loop {
            let prev = self.steps[at].predecessor;
            let waits_on = prev.map(|(_, key)| match key {
                Key::Account(account) => Constraint::FixedAccount(account.to_owned()),
                Key::Record(namespace, id) if physical => Constraint::Page {
                    namespace: namespace.to_owned(),
                    number: id.to_string(),
                },
                Key::Record(namespace, id) => Constraint::Record {
                    namespace: namespace.to_owned(),
                    id: id.to_string(),
                },
            });
            stages.push(Stage {
                transaction: at,
                waits_on,
            });
            match prev {
                Some((p, _)) => at = p,
                None => break,
            }
        }
        stages.reverse();
        stages
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
enum Constraint {
    FixedAccount(String),
    Record { namespace: String, id: String },
    Page { namespace: String, number: String },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stage {
    transaction: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    waits_on: Option<Constraint>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Window {
    pub(super) logical_path: Vec<Stage>,
    pub(super) placed_path: Vec<Stage>,
    placed_batches: Vec<Vec<usize>>,
}

#[derive(Clone, Copy, Debug, Default, Ord, PartialOrd, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DepthCost {
    pub(super) worst_additional_depth: usize,
    total_additional_depth: usize,
}

pub(super) fn floors(windows: &[Vec<Access>]) -> Vec<usize> {
    windows
        .iter()
        .map(|window| Schedule::build(window, &|id| id).depth())
        .collect()
}

pub(super) fn cost(
    windows: &[Vec<Access>],
    floors: &[usize],
    map: impl Fn(u64) -> u64,
) -> DepthCost {
    let mut result = DepthCost::default();
    for (window, &floor) in windows.iter().zip(floors) {
        let extra = Schedule::build(window, &map).depth() - floor;
        result.worst_additional_depth = result.worst_additional_depth.max(extra);
        result.total_additional_depth += extra;
    }
    result
}

pub(super) fn witnesses(windows: &[Vec<Access>], map: impl Fn(u64) -> u64) -> Vec<Window> {
    windows
        .iter()
        .map(|window| {
            let placed = Schedule::build(window, &map);
            Window {
                logical_path: Schedule::build(window, &|id| id).witness(false),
                placed_path: placed.witness(true),
                placed_batches: placed.batches(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index_fit::add;

    #[test]
    fn batches_and_witnesses_agree_with_an_explicit_conflict_graph() {
        let mut state = 7919u32;
        let mut next = |max| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 9) % max
        };
        for _ in 0..256 {
            let mut window = Vec::new();
            for _ in 0..(1 + next(15)) {
                let mut tx = Access::new();
                for _ in 0..(1 + next(5)) {
                    let key = match next(5) {
                        0 => Key::Account("shared"),
                        1 => Key::Record("other", u64::from(next(12))),
                        _ => Key::Record("test", u64::from(next(12))),
                    };
                    add(&mut tx, key, next(3) == 0);
                }
                window.push(tx);
            }
            let page = |id| id / 3;
            let placed: Vec<_> = window.iter().map(|tx| mapped_locks(tx, &page)).collect();
            let schedule = Schedule::build(&window, &page);
            let mut expected = Vec::<usize>::new();
            for (i, tx) in placed.iter().enumerate() {
                let depth = (0..i)
                    .filter(|&j| {
                        tx.iter()
                            .any(|(k, w)| placed[j].get(k).is_some_and(|other| *other || *w))
                    })
                    .map(|j| expected[j])
                    .max()
                    .unwrap_or(0)
                    + 1;
                expected.push(depth);
                assert_eq!(schedule.steps[i].depth, depth);
                if let Some((j, k)) = schedule.steps[i].predecessor {
                    assert!(j < i && expected[j] + 1 == depth);
                    assert!(placed[j][&k] || tx[&k]);
                } else {
                    assert_eq!(depth, 1);
                }
            }
            assert_eq!(schedule.depth(), *expected.iter().max().unwrap());
            let batches = schedule.batches();
            assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), window.len());
            for (i, depth) in expected.iter().enumerate() {
                assert!(batches[depth - 1].contains(&i));
            }
        }
    }
}
