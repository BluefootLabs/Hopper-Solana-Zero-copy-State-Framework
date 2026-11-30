//! Select a reversible page mapping from windows of whole transactions.
use hopper_core::placement::{BankMap, IndexGeometry, PageGeometry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod banks;
mod order;

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Objective {
    #[default]
    ConflictingPairs,
    DependencyDepth,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    #[serde(default)]
    objective: Objective,
    max_additional_depth: Option<usize>,
    max_pages: usize,
    max_pages_per_transaction: Option<usize>,
    max_additional_conflicts: Option<u64>,
    windows: Vec<Vec<Transaction>>,
    validation_windows: Option<Vec<Vec<Transaction>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Transaction {
    #[serde(default)]
    reads: Vec<Record>,
    #[serde(default)]
    writes: Vec<Record>,
    #[serde(default)]
    read_accounts: Vec<String>,
    #[serde(default)]
    write_accounts: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Id {
    Number(u64),
    Decimal(String),
}

impl Id {
    fn value(&self) -> Result<u64, String> {
        match self {
            Self::Number(n) => Ok(*n),
            Self::Decimal(s) => s
                .parse()
                .map_err(|_| format!("invalid u64 record ID {s:?}")),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Record {
    Default(Id),
    Namespaced { namespace: String, id: Id },
}

#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
enum Key<'a> {
    Record(&'a str, u64),
    Account(&'a str),
}

type Access<'a> = BTreeMap<Key<'a>, bool>;

fn add<'a>(access: &mut Access<'a>, key: Key<'a>, writable: bool) {
    *access.entry(key).or_default() |= writable;
}

impl Transaction {
    fn access(&self) -> Result<Access<'_>, String> {
        let mut access = Access::new();
        for (records, writable) in [(&self.reads, false), (&self.writes, true)] {
            for record in records {
                let (namespace, id) = match record {
                    Record::Default(id) => ("", id),
                    Record::Namespaced { namespace, id } if !namespace.is_empty() => {
                        (namespace.as_str(), id)
                    }
                    _ => return Err("named record namespace must be nonempty".into()),
                };
                add(&mut access, Key::Record(namespace, id.value()?), writable);
            }
        }
        for (accounts, writable) in [(&self.read_accounts, false), (&self.write_accounts, true)] {
            for account in accounts {
                if account.is_empty() {
                    return Err("fixed account name must be nonempty".into());
                }
                add(&mut access, Key::Account(account), writable);
            }
        }
        if access.is_empty() {
            return Err("each transaction must have at least one access".into());
        }
        Ok(access)
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Cost {
    conflicting_pairs: u64,
    page_references: usize,
    writable_page_references: usize,
    pages: usize,
    peak_transaction_pages: usize,
}

fn window_access(rows: &[Vec<Transaction>]) -> Result<Vec<Vec<Access<'_>>>, String> {
    if rows.is_empty() || rows.iter().any(Vec::is_empty) {
        return Err("provide nonempty windows of transactions".into());
    }
    rows.iter()
        .map(|window| window.iter().map(Transaction::access).collect())
        .collect()
}

impl Profile {
    fn fits(&self, cost: &Cost) -> bool {
        cost.pages <= self.max_pages
            && cost.peak_transaction_pages <= self.max_pages_per_transaction.unwrap_or(usize::MAX)
    }
}

fn mapped_locks<'a>(tx: &Access<'a>, page_for: &impl Fn(u64) -> u64) -> Access<'a> {
    let mut locks = Access::new();
    for (&key, &writable) in tx {
        let physical = match key {
            Key::Record(ns, id) => Key::Record(ns, page_for(id)),
            account => account,
        };
        add(&mut locks, physical, writable);
    }
    locks
}

// The identity mapping counts unavoidable conflicts on individual records or
// fixed accounts. A physical mapping may turn independent cells into one lock.
fn score(windows: &[Vec<Access<'_>>], page_for: impl Fn(u64) -> u64) -> Cost {
    let mut cost = Cost::default();
    let mut pages = BTreeSet::new();
    for window in windows {
        let mut prior = BTreeMap::<_, (Vec<usize>, Vec<usize>)>::new();
        let mut counted = vec![usize::MAX; window.len()];
        for (position, tx) in window.iter().enumerate() {
            let locks = mapped_locks(tx, &page_for);
            let mut references = 0;
            for (key, writable) in locks {
                if let Key::Record(ns, page) = key {
                    pages.insert((ns, page));
                    references += 1;
                    cost.writable_page_references += usize::from(writable);
                }
                let (readers, writers) = prior.entry(key).or_default();
                let mut count = |other: &usize| {
                    if counted[*other] != position {
                        counted[*other] = position;
                        cost.conflicting_pairs += 1;
                    }
                };
                writers.iter().for_each(&mut count);
                if writable {
                    readers.iter().for_each(count);
                    writers.push(position);
                } else {
                    readers.push(position);
                }
            }
            cost.page_references += references;
            cost.peak_transaction_pages = cost.peak_transaction_pages.max(references);
        }
    }
    cost.pages = pages.len();
    cost
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    #[serde(flatten)]
    route: Route,
    #[serde(flatten)]
    cost: Cost,
    #[serde(skip_serializing_if = "Option::is_none")]
    depth: Option<order::DepthCost>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Route {
    Mask { page_mask: u8 },
    Banks { bank_bits: Vec<u8> },
}

impl Route {
    fn geometry(&self, slots: u16) -> IndexGeometry {
        match self {
            Self::Mask { page_mask } => IndexGeometry::Mask(
                PageGeometry::with_mask(slots, *page_mask).expect("valid candidate mask"),
            ),
            Self::Banks { bank_bits } => {
                IndexGeometry::Banks(BankMap::new(slots, bank_bits).expect("valid candidate banks"))
            }
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Validation {
    unavoidable_pairs: u64,
    within_budget: bool,
    #[serde(flatten)]
    cost: Cost,
    #[serde(skip_serializing_if = "Option::is_none")]
    dependency_paths: Option<Vec<order::Window>>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum BankSynthesis {
    Candidate,
    ExistingMask,
    Inconsistent {
        #[serde(flatten)]
        constraint: banks::Contradiction,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement<'a> {
    schema: &'static str,
    layout: &'a str,
    field: &'a str,
    slots: u16,
    #[serde(flatten)]
    route: Route,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report<'a> {
    pub placement: Placement<'a>,
    unavoidable_pairs: u64,
    candidates: Vec<Candidate>,
    bank_synthesis: BankSynthesis,
    #[serde(skip_serializing_if = "Option::is_none")]
    dependency_paths: Option<Vec<order::Window>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    validation: Option<Validation>,
}

pub fn fit<'a>(
    layout: &'a str,
    field: &'a str,
    slots: u16,
    input: &str,
) -> Result<Report<'a>, String> {
    if PageGeometry::new(slots, 1).is_none() {
        return Err("slots must be a power of two from 1 to 256".into());
    }
    let profile: Profile = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let windows = window_access(&profile.windows)?;
    let logical = score(&windows, |id| id);
    let with_depth =
        profile.objective == Objective::DependencyDepth || profile.max_additional_depth.is_some();
    let floors = with_depth.then(|| order::floors(&windows));
    if logical.pages == 0 {
        return Err("the workload must access the indexed layout".into());
    }
    let masks = (0..slots).map(|mask| Route::Mask {
        page_mask: mask as u8,
    });
    let (table, bank_synthesis) = match banks::synthesize(&windows, slots) {
        Ok(bank_bits) if BankMap::new(slots, &bank_bits).is_some() => {
            (Some(Route::Banks { bank_bits }), BankSynthesis::Candidate)
        }
        Ok(_) => (None, BankSynthesis::ExistingMask),
        Err(constraint) => (None, BankSynthesis::Inconsistent { constraint }),
    };
    let candidates: Vec<_> = masks
        .chain(table)
        .map(|route| {
            let geometry = route.geometry(slots);
            Candidate {
                route,
                cost: score(&windows, |id| geometry.locate(id).0),
                depth: floors
                    .as_ref()
                    .map(|f| order::cost(&windows, f, |id| geometry.locate(id).0)),
            }
        })
        .collect();
    let training_error = |reason: String| match &bank_synthesis {
        BankSynthesis::Inconsistent { constraint } => {
            format!("{reason}. Two-bank constraints disagree at {constraint}")
        }
        _ => reason,
    };
    let best = candidates
        .iter()
        .filter(|c| profile.fits(&c.cost))
        .min_by_key(|c| {
            let depth = c.depth.unwrap_or_default();
            let added = c.cost.conflicting_pairs - logical.conflicting_pairs;
            // Enforced bounds precede the objective so a feasible candidate always wins.
            (
                added.saturating_sub(profile.max_additional_conflicts.unwrap_or(u64::MAX)),
                depth
                    .worst_additional_depth
                    .saturating_sub(profile.max_additional_depth.unwrap_or(usize::MAX)),
                (profile.objective == Objective::DependencyDepth).then_some(depth),
                c.cost.conflicting_pairs,
                c.cost.page_references,
                c.cost.writable_page_references,
                c.cost.pages,
                &c.route,
            )
        })
        .ok_or_else(|| training_error("no evaluated placement fits both page budgets".into()))?;
    let check_conflicts = |sample: &str, cost: &Cost, unavoidable: u64| {
        let added = cost.conflicting_pairs - unavoidable;
        if let Some(limit) = profile.max_additional_conflicts {
            if added > limit {
                return Err(format!("{sample} adds {added} conflicting transaction pairs above the logical floor of {unavoidable}; limit is {limit}"));
            }
        }
        Ok(())
    };
    check_conflicts("training placement", &best.cost, logical.conflicting_pairs)
        .map_err(&training_error)?;
    let check_depth = |sample: &str, extra: usize| -> Result<(), String> {
        if let Some(limit) = profile.max_additional_depth {
            if extra > limit {
                return Err(format!("{sample} adds {extra} steps to the longest dependency chain in a window; limit is {limit}"));
            }
        }
        Ok(())
    };
    if let Some(depth) = best.depth {
        check_depth("training placement", depth.worst_additional_depth).map_err(training_error)?;
    }
    let geometry = best.route.geometry(slots);
    let paths =
        |ws: &[Vec<Access>]| with_depth.then(|| order::witnesses(ws, |id| geometry.locate(id).0));
    let validation = if let Some(rows) = &profile.validation_windows {
        let accesses = window_access(rows)?;
        let cost = score(&accesses, |id| geometry.locate(id).0);
        let unavoidable_pairs = score(&accesses, |id| id).conflicting_pairs;
        check_conflicts("frozen placement on validation", &cost, unavoidable_pairs)?;
        let dependency_paths = paths(&accesses);
        if let Some(windows) = &dependency_paths {
            let worst = windows
                .iter()
                .map(|w| w.placed_path.len() - w.logical_path.len())
                .max()
                .unwrap_or(0);
            check_depth("frozen placement on validation", worst)?;
        }
        Some(Validation {
            unavoidable_pairs,
            within_budget: profile.fits(&cost),
            cost,
            dependency_paths,
        })
    } else {
        None
    };
    Ok(Report {
        placement: Placement {
            schema: match best.route {
                Route::Mask { .. } => "hopper.index-placement.v1",
                Route::Banks { .. } => "hopper.index-placement.v2",
            },
            layout,
            field,
            slots,
            route: best.route.clone(),
        },
        unavoidable_pairs: logical.conflicting_pairs,
        candidates,
        bank_synthesis,
        dependency_paths: paths(&windows),
        validation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(window: serde_json::Value) -> Report<'static> {
        let input = json!({"maxPages": 2, "windows":[window]}).to_string();
        fit("Book", "balances", 16, &input).unwrap()
    }

    #[test]
    fn depth_and_conflicts_can_select_different_deployable_layouts() {
        let ids = [17, 5, 16, 1, 21];
        let payers = ["c", "b", "b", "a", "a"];
        let txs: Vec<_> = ids
            .into_iter()
            .zip(payers)
            .map(|(id, payer)| json!({"writes":[id],"writeAccounts":[payer]}))
            .collect();
        let mut p = json!({"maxPages":2,"windows":[txs]});
        let run = |p: &serde_json::Value| fit("Book", "balances", 16, &p.to_string());
        let baseline = run(&p).unwrap();
        assert_eq!(baseline.placement.route, Route::Mask { page_mask: 1 });
        assert!(baseline.dependency_paths.is_none());
        p["objective"] = "dependencyDepth".into();
        let depth = run(&p).unwrap();
        assert_eq!(depth.placement.route, Route::Mask { page_mask: 0 });
        let win = &depth.dependency_paths.unwrap()[0];
        assert_eq!((win.logical_path.len(), win.placed_path.len()), (2, 3));
        assert_eq!(
            serde_json::to_value(win).unwrap()["placedBatches"],
            json!([[0, 1], [2, 3], [4]])
        );
        p["maxAdditionalConflicts"] = 3.into();
        assert_eq!(
            run(&p).unwrap().placement.route,
            Route::Mask { page_mask: 1 }
        );
        p["maxAdditionalDepth"] = 1.into();
        assert!(run(&p).err().unwrap().contains("training placement"));
        p.as_object_mut().unwrap().remove("maxAdditionalConflicts");
        p["validationWindows"] = json!([[{"writes":[1]},{"writes":[2]},{"writes":[3]}]]);
        assert!(run(&p)
            .err()
            .unwrap()
            .contains("frozen placement on validation"));
    }

    #[test]
    fn synthesizes_an_irregular_partition_and_checks_both_conflict_limits() {
        let mut input = json!({"maxPages":2,"maxPagesPerTransaction":1,"maxAdditionalConflicts":0,
            "windows":[[{"writes":[0,1,2]},{"writes":[3,4,7]}]],
            "validationWindows":[[{"writes":[0,19,20]},{"writes":[16,3,4]}]]});
        let run = |input: &serde_json::Value| fit("Book", "balances", 16, &input.to_string());
        let result = run(&input).unwrap();
        assert_eq!(
            result.placement.route,
            Route::Banks {
                bank_bits: vec![152, 0]
            }
        );
        assert!(result.candidates[..16]
            .iter()
            .all(|c| c.cost.conflicting_pairs != 0 || c.cost.pages > 2));
        let held_out = result.validation.unwrap();
        assert_eq!(
            (
                held_out.cost.conflicting_pairs,
                held_out.cost.page_references
            ),
            (0, 2)
        );
        input["validationWindows"] = json!([[{"writes":[0,3]},{"writes":[1,4]}]]);
        assert!(run(&input)
            .err()
            .unwrap()
            .contains("frozen placement on validation"));
        input["maxPages"] = 1.into();
        assert!(run(&input).err().unwrap().contains("training placement"));
    }

    #[test]
    fn two_board_updates_can_share_rules_and_read_their_neighbors() {
        let cell = |ns: &str, id: u64| json!({"namespace":ns,"id":id});
        let moves = json!([
            {"reads":[cell("rules", 11),cell("pieces", 1),cell("pieces", 2)],"writes":[cell("pieces", 0)]},
            {"reads":[cell("rules", 11),cell("pieces", 4),cell("pieces", 7)],"writes":[cell("pieces", 3)]}
        ]);
        let mut profile = json!({"maxPages":3,"maxPagesPerTransaction":2,"maxAdditionalConflicts":0,"windows":[moves]});
        let fit_moves =
            |profile: &serde_json::Value| fit("Board", "cells", 16, &profile.to_string());
        let result = fit_moves(&profile).unwrap();
        let cost = &result
            .candidates
            .iter()
            .find(|c| c.route == result.placement.route)
            .unwrap()
            .cost;
        assert_eq!(
            (
                cost.pages,
                cost.page_references,
                cost.writable_page_references,
                cost.conflicting_pairs
            ),
            (3, 4, 2, 0)
        );
        assert!(matches!(result.placement.route, Route::Banks { .. }));

        // A single fee sponsor makes the pair irreducible under the same zero-additional-conflicts contract.
        for tx in profile["windows"][0].as_array_mut().unwrap() {
            tx["writeAccounts"] = json!(["sponsor"]);
        }
        let sponsored = fit_moves(&profile).unwrap();
        assert_eq!(sponsored.unavoidable_pairs, 1);
    }

    #[test]
    fn three_independent_writers_cannot_all_use_separate_banks_in_one_region() {
        let start = u64::MAX - 15;
        let tx = |id: u64| json!({"writes":[{"namespace":"game","id":id.to_string()}]});
        let mut profile = json!({"maxPages":3,"maxAdditionalConflicts":0,"windows":[[tx(start),tx(start+1),tx(start+2)]]});
        let result = fit("Board", "cells", 16, &profile.to_string()).unwrap();
        let detail = serde_json::to_value(result.bank_synthesis).unwrap();
        assert_eq!(
            detail,
            json!({"status":"inconsistent","window":0,"transaction":2,"otherTransaction":1,
            "namespace":"game","records":[(start+1).to_string(), (start+2).to_string()]})
        );
        // A direct slot-bit mask can address more than the two banks.
        assert!(matches!(result.placement.route, Route::Mask { .. }));
        profile["maxPages"] = 2.into();
        let error = fit("Board", "cells", 16, &profile.to_string())
            .err()
            .unwrap();
        assert!(error.contains(
            "Two-bank constraints disagree at window 0, transaction 2 versus transaction 1"
        ));
        assert!(error.contains(&(start + 2).to_string()));
    }

    #[test]
    fn constraint_solver_agrees_with_exhaustive_small_tables() {
        let mut random = 1567u32;
        let mut next = |count| {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            (random >> 12) % count
        };
        let mut outcomes = [0; 2];
        for slots in [4u16, 8] {
            for _ in 0..128 {
                let mut windows = Vec::new();
                for _ in 0..2 {
                    let mut rows = Vec::new();
                    for _ in 0..3 {
                        let mut tx = Access::new();
                        for _ in 0..=next(3) {
                            let ns = if next(4) == 0 { "b" } else { "a" };
                            let id = u64::from(next(4 * u32::from(slots)));
                            add(&mut tx, Key::Record(ns, id), next(3) != 0);
                        }
                        if next(3) == 0 {
                            add(&mut tx, Key::Account("payer"), true);
                        }
                        rows.push(tx);
                    }
                    windows.push(rows);
                }
                let min_refs = score(&windows, |id| (id / u64::from(slots)) >> 1).page_references;
                let min_conflicts = score(&windows, |id| id).conflicting_pairs;
                let achieves_goal = |byte: u8| {
                    let cost = score(&windows, |id| {
                        let slot = id % u64::from(slots);
                        (id / u64::from(slots)) ^ u64::from((byte >> slot) & 1)
                    });
                    cost.page_references == min_refs && cost.conflicting_pairs == min_conflicts
                };
                // Fix slot zero to remove bank-label symmetry. Enumerate every other bit independently.
                let possible = (0..1u16 << (slots - 1)).any(|n| achieves_goal((n << 1) as u8));
                let solved = banks::synthesize(&windows, slots);
                assert_eq!(solved.is_ok(), possible);
                if let Ok(bytes) = solved {
                    assert!(achieves_goal(bytes[0]));
                }
                outcomes[usize::from(possible)] += 1;
            }
        }
        assert!(outcomes.iter().all(|n| *n > 0));
    }

    #[test]
    fn co_locates_transaction_records_and_counts_each_conflicting_pair_once() {
        let result = report(json!([{"writes":[0,1,2]}, {"writes":[4,5,6]}]));
        assert_eq!(result.placement.route, Route::Mask { page_mask: 4 });
        assert_eq!(result.candidates[1].cost.conflicting_pairs, 1);
        assert_eq!(result.candidates[1].cost.page_references, 4);
        assert_eq!(result.candidates[4].cost.page_references, 2);
        let shared = report(json!([{"writes":[0,1,2], "writeAccounts":["payer"]},
                                  {"writes":[4,5,6], "readAccounts":["payer"]}]));
        assert_eq!(shared.unavoidable_pairs, 1);
        assert_eq!(shared.placement.route, Route::Mask { page_mask: 0 });
        assert_eq!(shared.candidates[1].cost.conflicting_pairs, 1);
    }

    #[test]
    fn a_writer_escalates_an_entire_page_and_namespaces_have_distinct_pages() {
        let reads = report(json!([{"reads":[0,1]}, {"reads":[0,2]}]));
        assert!(reads
            .candidates
            .iter()
            .all(|c| c.cost.conflicting_pairs == 0));
        let mixed = report(json!([{"reads":[4], "writes":[0]}, {"reads":[4]}]));
        assert_eq!(mixed.unavoidable_pairs, 0);
        assert_eq!(mixed.candidates[0].cost.conflicting_pairs, 1);
        assert_eq!(mixed.candidates[4].cost.conflicting_pairs, 0);
        let ns = report(
            json!([{"writes":[{"namespace":"a","id":"18446744073709551615"}]},
                              {"writes":[{"namespace":"b","id":"18446744073709551615"}]}]),
        );
        assert!(ns
            .candidates
            .iter()
            .all(|c| c.cost.conflicting_pairs == 0 && c.cost.pages == 2));
    }

    #[test]
    fn invalid_and_infeasible_profiles_report_an_error() {
        for input in [
            json!({"maxPages":1, "windows":[]}),
            json!({"maxPages":1, "windows":[[{"writeAccounts":["payer"]}]]}),
            json!({"maxPages":1, "windows":[[{"writes":["18446744073709551616"]}]]}),
            json!({"maxPages":1, "windows":[[{"writes":[{"namespace":"","id":0}]}]]}),
            json!({"maxPages":1, "windows":[[{"writes":[0,256]}]]}),
            json!({"maxPages":2,"maxPagesPerTransaction":1, "windows":[[{"writes":[0,256]}]]}),
        ] {
            assert!(fit("Book", "balances", 16, &input.to_string()).is_err());
        }
    }

    #[test]
    fn validation_scores_the_frozen_plan_even_when_the_workload_changes() {
        let profile = json!({"maxPages":2, "maxPagesPerTransaction":1,
            "windows":[[{"writes":[0,1,2]}, {"writes":[4,5,6]}]],
            "validationWindows":[[{"writes":[0,4,2]}, {"writes":[1,5,3]}]]});
        let result = fit("Book", "balances", 16, &profile.to_string()).unwrap();
        assert_eq!(result.placement.route, Route::Mask { page_mask: 4 });
        let validation = result.validation.unwrap();
        assert_eq!(validation.unavoidable_pairs, 0);
        assert_eq!(validation.cost.conflicting_pairs, 1);
        assert_eq!(validation.cost.page_references, 4);
        assert!(!validation.within_budget);
    }
}
