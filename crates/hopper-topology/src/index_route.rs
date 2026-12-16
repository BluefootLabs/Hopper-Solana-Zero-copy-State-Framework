use hopper_core::placement::{IndexGeometry, PageGeometry};
use hopper_topology::index_candidates::{IndexRouter, IndexedLayout};
use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;

fn router(
    json: &str,
    layout: &str,
    program: &str,
    namespace: &str,
) -> Result<(IndexRouter, String), String> {
    let index = IndexedLayout::from_manifest(json, layout)?;
    let program: Pubkey = program.parse().map_err(|_| "invalid program address")?;
    let namespace: Pubkey = namespace.parse().map_err(|_| "invalid namespace address")?;
    Ok((index.router(program, namespace), index.field))
}

pub fn route(
    json: &str,
    layout: &str,
    program: &str,
    namespace: &str,
    id: &str,
) -> Result<String, String> {
    let (router, field) = router(json, layout, program, namespace)?;
    let id: u64 = id.parse().map_err(|_| "id must fit u64")?;
    let (number, slot, page, bump) = router.route(id);
    Ok(serde_json::json!({"page":page.to_string(),"number":number.to_string(),"slot":slot,"bump":bump,"field":field}).to_string())
}

pub fn candidates(
    json: &str,
    layout: &str,
    program: &str,
    namespace: &str,
    budget: &str,
    ids: &[String],
) -> Result<String, String> {
    let (router, field) = router(json, layout, program, namespace)?;
    let budget = budget
        .parse()
        .map_err(|_| "max-pages must be a nonnegative integer")?;
    let ids = ids
        .iter()
        .map(|id| {
            id.parse()
                .map_err(|_| format!("record ID '{id}' must fit u64"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let plan = router.candidates(&ids, budget)?;
    let pages: Vec<_> = plan.pages.iter().map(ToString::to_string).collect();
    let records: Vec<_> = plan
        .records
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id.to_string(), "pageIndex": r.page_index, "slot": r.slot
            })
        })
        .collect();
    Ok(
        serde_json::json!({"layout":layout,"field":field,"pages":pages,"records":records})
            .to_string(),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Workload {
    max_pages: usize,
    windows: Vec<Vec<u64>>,
    fee_payers: Option<Vec<Vec<String>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    lanes: u16,
    pages: usize,
    conflicting_pairs: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    page_conflicting_pairs: Option<u128>,
}

impl Workload {
    fn fee_payer_windows(&self) -> Result<Option<Vec<Vec<Pubkey>>>, String> {
        let Some(payers) = &self.fee_payers else {
            return Ok(None);
        };
        if payers.len() != self.windows.len() {
            return Err("feePayers must provide one window per record window".into());
        }
        payers
            .iter()
            .zip(&self.windows)
            .map(|(keys, ids)| {
                if keys.len() != ids.len() {
                    return Err("feePayers must provide one address per transaction".into());
                }
                keys.iter()
                    .map(|key| key.parse().map_err(|_| format!("invalid fee payer {key}")))
                    .collect()
            })
            .collect::<Result<_, _>>()
            .map(Some)
    }
}

// A pair sharing both a page and a fee payer incurs one conflict. Count
// sponsor conflicts between different pages without materializing each pair.
fn cross_page_payer_pairs(
    windows: &[Vec<u64>],
    payers: &[Vec<Pubkey>],
    page_for: impl Fn(u64) -> u64,
) -> u128 {
    let mut pairs = 0;
    for (ids, keys) in windows.iter().zip(payers) {
        let mut per_payer = BTreeMap::new();
        let mut per_payer_page = BTreeMap::new();
        for (&id, &payer) in ids.iter().zip(keys) {
            let previous = per_payer.entry(payer).or_insert(0u128);
            let on_page = per_payer_page.entry((payer, page_for(id))).or_insert(0u128);
            pairs += *previous - *on_page;
            *previous += 1;
            *on_page += 1;
        }
    }
    pairs
}

pub fn plan(json: &str, layout: &str, workload: &str) -> Result<String, String> {
    let index = IndexedLayout::from_manifest(json, layout)?;
    if !matches!(index.geometry(), IndexGeometry::Mask(mask) if u16::from(mask.page_mask()) == index.lanes - 1)
    {
        return Err(
            "this layout uses fitted routing; use index-fit to compare whole transactions".into(),
        );
    }
    let trace: Workload = serde_json::from_str(workload).map_err(|e| e.to_string())?;
    if trace.windows.is_empty() || trace.windows.iter().any(Vec::is_empty) {
        return Err("provide nonempty windows of logical record writes".into());
    }
    let fee_payers = trace.fee_payer_windows()?;
    let mut candidates = Vec::new();
    for bits in 0..=index.slots.trailing_zeros() {
        let lanes = 1 << bits;
        let geometry = PageGeometry::new(index.slots, lanes).expect("supported lane count");
        let page_for = |id| geometry.locate(id).0;
        let (pages, page_pairs) = crate::page_cost::score(&trace.windows, page_for);
        let payer_pairs = fee_payers.as_ref().map_or(0, |keys| {
            cross_page_payer_pairs(&trace.windows, keys, page_for)
        });
        candidates.push(Candidate {
            lanes,
            pages,
            conflicting_pairs: page_pairs + payer_pairs,
            page_conflicting_pairs: fee_payers.as_ref().map(|_| page_pairs),
        });
    }
    let best = candidates
        .iter()
        .filter(|c| c.pages <= trace.max_pages)
        .min_by_key(|c| {
            (
                c.conflicting_pairs,
                c.pages,
                c.lanes != index.lanes,
                c.lanes,
            )
        })
        .ok_or("no layout fits this trace within the page budget")?;
    let (_, repeated_id_pairs) = crate::page_cost::score(&trace.windows, |id| id);
    serde_json::to_string_pretty(&serde_json::json!({"layout":layout, "field":index.field,
        "declaredLanes":index.lanes, "selectedLanes":best.lanes,
        "sameRecordPairs":repeated_id_pairs, "candidates":candidates}))
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const MANIFEST: &str = r#"{"indexes":[{"layout":"Inventory","field":"stock","scheme":"hopper-index-v1","slots":16,"lanes":4}],"layouts":[{"name":"Inventory","layoutId":"0011223344556677"}]}"#;

    #[test]
    fn payer_contention_changes_placement_and_counts_overlapping_pairs_once() {
        let a = Pubkey::new_from_array([1; 32]).to_string();
        let b = Pubkey::new_from_array([2; 32]).to_string();
        let trace = |payers: Value| {
            json!({"maxPages": 2, "windows": [[0, 1]], "feePayers": payers}).to_string()
        };
        let run = |payers| {
            serde_json::from_str::<Value>(&plan(MANIFEST, "Inventory", &trace(payers)).unwrap())
                .unwrap()
        };
        let separate = run(json!([[a, b]]));
        assert_eq!(separate["selectedLanes"], 4);
        assert_eq!(separate["candidates"][2]["conflictingPairs"], 0);
        let shared = run(json!([[a, a]]));
        assert_eq!(shared["selectedLanes"], 1);
        assert_eq!(shared["candidates"][0]["conflictingPairs"], 1);
        assert_eq!(shared["candidates"][2]["conflictingPairs"], 1);
        assert_eq!(shared["candidates"][2]["pageConflictingPairs"], 0);
        for malformed in [json!([]), json!([[a]]), json!([[a, "invalid"]])] {
            assert!(plan(MANIFEST, "Inventory", &trace(malformed)).is_err());
        }
    }

    #[test]
    fn candidate_ids_match_finalized_inventory_pages_with_deterministic_order() {
        // Expected keys, slots and layout ID come from the November 28 devnet receipts.
        let manifest = MANIFEST.replace("0011223344556677", "185868464c84f828");
        let program = "Ert1AS51rCmuXNsCSdTDnWCwSTrW7JP36deNmCHUiWHB";
        let merchant = "4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn";
        let plan = |budget, ids: &[String]| {
            candidates(&manifest, "Inventory", program, merchant, budget, ids)
        };
        let mut ids = [u64::MAX, 4, 17, 1, 0, 17].map(|id| id.to_string());
        let first = plan("3", &ids).unwrap();
        let packed = manifest.replace(
            "\"layoutId\":\"185868464c84f828\"",
            "\"layoutId\":\"f828e7a797b9b37b\",\"fields\":[{\"offset\":10}]",
        );
        assert!(candidates(&packed, "Inventory", program, merchant, "3", &ids).is_err());
        let packed = packed.replace(
            "\"scheme\":",
            "\"addressId\":\"185868464c84f828\",\"scheme\":",
        );
        assert_eq!(
            first,
            candidates(&packed, "Inventory", program, merchant, "3", &ids).unwrap()
        );
        assert!(candidates(
            &packed.replace("1858", "1958"),
            "Inventory",
            program,
            merchant,
            "3",
            &ids
        )
        .is_err());
        ids.reverse();
        assert_eq!(first, plan("3", &ids).unwrap());
        let value: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(
            value["pages"],
            json!([
                "3tUMKuuZi2J6Pr5nPgskK5irNv6YaqLu9nNVbSTdNtRX",
                "DKyEC9HeuWPGRUL2WzhxeE2WWJ5va4PLynacrQtEwUKB",
                "8gTzfC9RD92qHeWBfTqdETtsjcBDbn8bKQ9BXGgfDcX"
            ])
        );
        assert_eq!(
            value["records"],
            json!([
                {"id":"0","pageIndex":0,"slot":0}, {"id":"1","pageIndex":1,"slot":1},
                {"id":"4","pageIndex":0,"slot":4}, {"id":"17","pageIndex":0,"slot":1},
                {"id":"18446744073709551615","pageIndex":2,"slot":15}
            ])
        );
        assert_eq!(
            plan("2", &ids).unwrap_err(),
            "5 possible record IDs require 3 distinct pages; page budget is 2"
        );
        assert!(plan("3", &[]).is_err());
        assert!(plan("3", &["18446744073709551616".into()]).is_err());
        assert!(plan("invalid", &ids).is_err());
    }

    #[test]
    fn compares_layouts_and_preserves_same_record_conflicts() {
        let trace = r#"{"maxPages":4,"windows":[[0,1,2,3],[4,20,36,52],[0,0,2,2]]}"#;
        let report: Value =
            serde_json::from_str(&plan(MANIFEST, "Inventory", trace).unwrap()).unwrap();
        assert_eq!(report["sameRecordPairs"], 2);
        assert_eq!(report["selectedLanes"], 4);
        assert_eq!(
            report["candidates"][2],
            json!({"lanes":4,"pages":4,"conflictingPairs":2})
        );
        assert!(plan(
            MANIFEST,
            "Inventory",
            &trace.replace("maxPages\":4", "maxPages\":1")
        )
        .is_err());
    }

    #[test]
    fn refuses_ambiguous_or_unsupported_address_contracts() {
        let original: Value = serde_json::from_str(MANIFEST).unwrap();
        for key in ["layouts", "indexes"] {
            let mut duplicate = original.clone();
            duplicate[key]
                .as_array_mut()
                .unwrap()
                .push(original[key][0].clone());
            assert!(IndexedLayout::from_manifest(&duplicate.to_string(), "Inventory").is_err());
        }
        for invalid in [
            MANIFEST.replace("0011", "+011"),
            MANIFEST.replace("hopper-index-v1", "unknown"),
        ] {
            assert!(IndexedLayout::from_manifest(&invalid, "Inventory").is_err());
        }
    }
}
