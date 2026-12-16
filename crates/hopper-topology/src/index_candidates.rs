//! Accounts a transaction can predeclare when execution selects a logical record.

use hopper_core::placement::{IndexGeometry, INDEX_SEED};
use serde::Deserialize;
use solana_pubkey::Pubkey;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    indexes: Vec<Index>,
    layouts: Vec<Layout>,
}

#[derive(Deserialize)]
struct Index {
    #[serde(rename = "addressId")]
    address_id: Option<String>,
    layout: String,
    field: String,
    scheme: String,
    slots: u16,
    lanes: u16,
    #[serde(rename = "pageMask")]
    page_mask: Option<u8>,
    #[serde(rename = "bankBits")]
    bank_bits: Option<Vec<u8>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    name: String,
    layout_id: String,
    #[serde(default)]
    fields: Vec<LayoutField>,
}

#[derive(Deserialize)]
struct LayoutField {
    offset: Option<u32>,
}

fn unique<T>(mut items: impl Iterator<Item = T>, name: &str) -> Result<T, String> {
    let value = items
        .next()
        .ok_or_else(|| format!("manifest has no {name}"))?;
    if items.next().is_some() {
        return Err(format!("ambiguous {name} in manifest"));
    }
    Ok(value)
}

/// Physical geometry and identity selected from a Hopper program manifest.
pub struct IndexedLayout {
    pub field: String,
    pub slots: u16,
    pub lanes: u16,
    geometry: IndexGeometry,
    layout_id: [u8; 8],
}

impl IndexedLayout {
    pub fn from_manifest(json: &str, layout: &str) -> Result<Self, String> {
        let manifest: Manifest = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let index = unique(
            manifest.indexes.iter().filter(|i| i.layout == layout),
            "matching index",
        )?;
        let definition = unique(
            manifest.layouts.iter().filter(|l| l.name == layout),
            "matching layout",
        )?;
        let geometry = IndexGeometry::from_contract(
            &index.scheme,
            index.slots,
            index.lanes,
            index.page_mask,
            index.bank_bits.as_deref(),
        )
        .ok_or("unsupported index scheme or invalid geometry")?;
        let hex = &definition.layout_id;
        if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("expected eight hex layout ID bytes".into());
        }
        let mut layout_id = [0; 8];
        for (i, byte) in layout_id.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
                .map_err(|_| "invalid layout ID hex")?;
        }
        if definition.fields.first().and_then(|f| f.offset) == Some(10) {
            layout_id = hopper_core::placement::packed_page_seed(layout_id);
            let expected = layout_id.map(|byte| format!("{byte:02x}")).concat();
            if index.address_id.as_deref() != Some(expected.as_str()) {
                return Err("inconsistent indexed address ID".into());
            }
        } else if index.address_id.is_some() {
            return Err("unexpected indexed address ID".into());
        }
        Ok(Self {
            field: index.field.clone(),
            slots: index.slots,
            lanes: index.lanes,
            geometry,
            layout_id,
        })
    }

    pub fn router(&self, program: Pubkey, namespace: Pubkey) -> IndexRouter {
        IndexRouter {
            geometry: self.geometry,
            layout_id: self.layout_id,
            program,
            namespace,
        }
    }

    /// Executable placement from the manifest, including a compiled two-bank table.
    pub fn geometry(&self) -> IndexGeometry {
        self.geometry
    }

    /// Bits taken directly from the slot. A table contributes zero direct bits.
    /// Use `geometry().locate(id)` to calculate the physical page for every layout.
    pub fn page_mask(&self) -> u8 {
        match self.geometry {
            IndexGeometry::Mask(mask) => mask.page_mask(),
            IndexGeometry::Banks(_) => 0,
        }
    }
}

/// Address calculation shared by single-record routing and alternative planning.
pub struct IndexRouter {
    geometry: IndexGeometry,
    layout_id: [u8; 8],
    program: Pubkey,
    namespace: Pubkey,
}

#[derive(Debug, Eq, PartialEq)]
pub struct CandidateRecord {
    pub id: u64,
    /// Zero-based position in the plan's page list.
    pub page_index: usize,
    pub slot: u8,
}

#[derive(Debug, Eq, PartialEq)]
pub struct CandidatePages {
    /// Canonical PDAs, ordered by physical page number.
    pub pages: Vec<Pubkey>,
    /// Sorted unique logical IDs.
    pub records: Vec<CandidateRecord>,
}

impl IndexRouter {
    /// Physical page number, slot, canonical address, and bump for one record.
    pub fn route(&self, id: u64) -> (u64, u8, Pubkey, u8) {
        let (number, slot) = self.geometry.locate(id);
        let (page, bump) = self.page_address(number);
        (number, slot, page, bump)
    }

    fn page_address(&self, number: u64) -> (Pubkey, u8) {
        Pubkey::find_program_address(
            &[
                INDEX_SEED,
                &self.layout_id,
                self.namespace.as_ref(),
                &number.to_le_bytes(),
            ],
            &self.program,
        )
    }

    /// Count distinct pages before deriving their addresses. A shared page
    /// costs one budget entry regardless of how many IDs it can satisfy.
    pub fn candidates(&self, ids: &[u64], max_pages: usize) -> Result<CandidatePages, String> {
        if ids.is_empty() {
            return Err("provide at least one possible record ID".into());
        }
        let ids: BTreeSet<_> = ids.iter().copied().collect();
        let mut positions = BTreeMap::new();
        for &id in &ids {
            positions.insert(self.geometry.locate(id).0, 0);
        }
        if positions.len() > max_pages {
            return Err(format!(
                "{} possible record IDs require {} distinct pages; page budget is {max_pages}",
                ids.len(),
                positions.len()
            ));
        }
        let mut pages = Vec::with_capacity(positions.len());
        for (number, position) in &mut positions {
            *position = pages.len();
            pages.push(self.page_address(*number).0);
        }
        let records = ids
            .into_iter()
            .map(|id| {
                let (number, slot) = self.geometry.locate(id);
                CandidateRecord {
                    id,
                    page_index: positions[&number],
                    slot,
                }
            })
            .collect();
        Ok(CandidatePages { pages, records })
    }
}
