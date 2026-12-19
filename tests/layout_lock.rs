#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_runtime::layout::{
    assert_locked_layouts, layout_facts, LayoutTable, LockedLayout,
};
use hopper::hopper_schema::LayoutManifest;
use hopper::prelude::*;

pub const SEED: &[u8] = b"vault";

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

#[derive(Accounts)]
pub struct UseVault<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [SEED, authority])]
    pub vault: StateMut<'info, Vault>,
}

#[account(tag0, seeds = [b"bid", market: Address, sequence: u64], seed_pair = price)]
pub struct Bid {
    #[check(value <= 1)]
    pub filled: u8,
}

#[derive(Accounts)]
pub struct UseBid<'info> {
    pub market: Signer<'info>,
    #[account(seeds = [b"bid", market, _])]
    pub bid: StateMut<'info, Bid>,
}

#[hopper::program(entrypoint = false, layout_lock = "tests/fixtures/layout-lock.json")]
pub mod guarded {
    use super::*;

    #[instruction(0)]
    pub fn deposit(_ctx: Ctx<UseVault>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn bid(_ctx: Ctx<UseBid>) -> ProgramResult {
        Ok(())
    }
}

hopper::program_manifest! { program = guarded, layouts = [Vault, Bid, BidWide] }

fn pin(row: LayoutManifest) -> LockedLayout {
    LockedLayout {
        name: row.name,
        id: row.layout_id,
        size: row.total_size,
        disc: row.disc,
        version: row.version,
        headerless: row.has_tag0(),
        final_tag: row.final_tag(),
        bound_seed: &[],
    }
}

const TABLE: LayoutTable = LayoutTable {
    own: &[layout_facts::<Vault>("Vault"), layout_facts::<Bid>("Bid")],
    arms: &[],
    groups: &[],
    nested: &[],
};

#[test]
fn the_same_tag_cannot_replace_the_full_id() {
    let mut row = pin(Vault::LAYOUT_MANIFEST);
    assert_eq!(row.final_tag, Some(0x80));
    row.id = 0xc09e550c732ae0f0_u64.to_be_bytes();
    assert_eq!(
        row.final_tag,
        Some(hopper::hopper_runtime::layout::seeded_tag(row.id))
    );
    assert!(std::panic::catch_unwind(|| assert_locked_layouts::<2>(&[&TABLE], &[row])).is_err());
}

#[test]
fn both_pair_widths_are_needed_and_share_field_rules() {
    assert_eq!(Bid::FIELD_RULES.len(), 1);
    assert_eq!(BidWide::FIELD_RULES, Bid::FIELD_RULES);
    let rows = [pin(Bid::LAYOUT_MANIFEST), pin(BidWide::LAYOUT_MANIFEST)];
    assert_locked_layouts::<2>(&[&TABLE], &rows);
    for only in rows.chunks(1) {
        assert!(std::panic::catch_unwind(|| assert_locked_layouts::<2>(&[&TABLE], only)).is_err());
    }
}

#[test]
fn repeated_exports_borrow_the_same_resolved_recipes() {
    fn recipes() -> std::vec::Vec<(&'static str, &'static str)> {
        let mut rows = std::vec::Vec::new();
        guarded::__hopper_visit_address_recipes(&mut |name, recipe| rows.push((name, recipe)));
        rows
    }
    let first = recipes();
    assert!(first
        .iter()
        .any(|(name, recipe)| *name == "deposit"
            && recipe.contains(r#""bytes":[118,97,117,108,116]"#)));
    let second = recipes();
    assert_eq!(first, second);
    for ((_, a), (_, b)) in first.iter().zip(&second) {
        assert!(core::ptr::eq(*a, *b));
    }
}
