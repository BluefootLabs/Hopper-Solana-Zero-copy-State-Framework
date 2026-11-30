//! Pick the immutable stripe count before opening a nonce book.
use hopper_core::once::{folded_code, locate_stored};
use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Trace {
    max_pages: usize,
    windows: Vec<Vec<u64>>,
    #[serde(default)]
    allow_folded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    Striped,
    Folded,
}

impl Placement {
    fn code(self, lanes: u16) -> Option<u8> {
        match self {
            Self::Striped if lanes.is_power_of_two() && lanes <= 256 => {
                Some(lanes.trailing_zeros() as u8)
            }
            Self::Folded => folded_code(lanes),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    placement: Placement,
    lanes: u16,
    pages: usize,
    conflicting_pairs: u128,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    selected_placement: Placement,
    selected_lanes: u16,
    candidates: Vec<Candidate>,
}

pub fn route(
    program: &str,
    book: &str,
    lanes: &str,
    nonce: &str,
    placement: Placement,
) -> Result<String, String> {
    let program: Pubkey = program.parse().map_err(|_| "invalid program address")?;
    let book: Pubkey = book.parse().map_err(|_| "invalid book address")?;
    let lanes = lanes.parse::<u16>().map_err(|_| "invalid lane count")?;
    let nonce = nonce.parse::<u64>().map_err(|_| "nonce must fit u64")?;
    let code = placement
        .code(lanes)
        .ok_or("invalid lane count for this placement")?;
    let at = locate_stored(nonce, code).expect("valid placement");
    let (page, bump) = Pubkey::find_program_address(
        &[b"once-page-v1", book.as_ref(), &at.page.to_le_bytes()],
        &program,
    );
    // Decimal string preserves all page numbers in JavaScript clients.
    Ok(
        serde_json::json!({"page": page.to_string(), "number": at.page.to_string(),
                          "bit": at.bit, "bump": bump})
        .to_string(),
    )
}

pub fn plan(input: &str) -> Result<String, String> {
    let trace: Trace = serde_json::from_str(input).map_err(|e| e.to_string())?;
    if trace.windows.is_empty() || trace.windows.iter().any(Vec::is_empty) {
        return Err("provide at least one nonempty window and omit empty windows".into());
    }
    let mut seen = BTreeSet::new();
    if !trace.windows.iter().flatten().all(|id| seen.insert(*id)) {
        return Err("each successful consume in a single book must have a distinct nonce".into());
    }
    let mut candidates = Vec::new();
    for placement in [Placement::Striped, Placement::Folded] {
        if placement == Placement::Folded && !trace.allow_folded {
            continue;
        }
        for bits in 0..=8 {
            let lanes = 1 << bits;
            let Some(code) = placement.code(lanes) else {
                continue;
            };
            let (pages, pairs) = crate::page_cost::score(&trace.windows, |id| {
                locate_stored(id, code).expect("valid placement").page
            });
            candidates.push(Candidate {
                placement,
                lanes,
                pages,
                conflicting_pairs: pairs,
            });
        }
    }
    let best = candidates
        .iter()
        .filter(|c| c.pages <= trace.max_pages)
        .min_by_key(|c| (c.conflicting_pairs, c.pages, c.lanes, c.placement))
        .ok_or("no supported placement fits the page budget for this trace")?;
    serde_json::to_string_pretty(&Plan {
        selected_placement: best.placement,
        selected_lanes: best.lanes,
        candidates,
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_matches_solana_cli_seed_encoding() {
        let system = "11111111111111111111111111111111";
        let result: serde_json::Value =
            serde_json::from_str(&route(system, system, "4", "4", Placement::Striped).unwrap())
                .unwrap();
        assert_eq!(
            result,
            serde_json::json!({
                "page":"B8kr9h9qeuSQUT5FP4uaCxiAgt9PCnxPe9jaD7DpiNm1","number":"0","bit":1,"bump":254
            })
        );
        assert!(route(system, system, "512", "0", Placement::Striped).is_err());
        assert!(route(system, system, "3", "0", Placement::Striped).is_err());
    }

    #[test]
    fn matches_workload_and_budget() {
        for (budget, windows, expected) in [
            (4, "[[0,1,2,3]]", 4),
            (2, "[[0,1,2,3]]", 2),
            (4, "[[0],[1],[2],[3]]", 1),
            (4, "[[0,256,512,768]]", 1),
        ] {
            let input = format!(r#"{{"maxPages":{budget},"windows":{windows}}}"#);
            let result: serde_json::Value = serde_json::from_str(&plan(&input).unwrap()).unwrap();
            assert_eq!(result["selectedLanes"], expected);
        }
        assert!(plan(r#"{"maxPages":1,"windows":[[0,0]]}"#).is_err());
        assert!(plan(r#"{"maxPages":0,"windows":[[0]]}"#).is_err());
    }

    #[test]
    fn folding_trades_one_extra_page_for_four_fewer_conflicts() {
        for (budget, placement, lanes, pairs) in [(3, "striped", 2, 4), (4, "folded", 4, 0)] {
            let trace = serde_json::json!({"maxPages":budget,"allowFolded":true,"windows":[[3,0,2,1],[772,4,516,260]]});
            let result: serde_json::Value =
                serde_json::from_str(&plan(&trace.to_string()).unwrap()).unwrap();
            assert_eq!(result["selectedPlacement"], placement);
            assert_eq!(result["selectedLanes"], lanes);
            let candidates = result["candidates"].as_array().unwrap();
            assert_eq!(candidates.len(), 17);
            let winner = candidates
                .iter()
                .find(|c| c["placement"] == placement && c["lanes"] == lanes)
                .unwrap();
            assert_eq!(winner["conflictingPairs"], pairs);
            assert_eq!(winner["pages"], budget);
        }
    }
}
