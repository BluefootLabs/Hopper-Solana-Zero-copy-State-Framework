//! A weighbridge, written with Anchor.
//!
//! This is the called side of the Anchor fixtures: a program on Anchor's
//! own entrypoint, dispatcher and Borsh decoding, with arguments of every
//! shape an Anchor instruction commonly takes. Each handler answers with a
//! number folded from the values Anchor decoded, so a caller that gets the
//! right answer sent bytes Anchor read as intended.
//!
//! The caller fixture next to this crate reaches it through
//! `hopper::declare_program!` over `idl/weighbridge.json`, the IDL Anchor
//! builds from this file.
use anchor_lang::prelude::*;

pub mod fold;

declare_id!("BpUv7aGZcYze72nDMhSyPMsxHtjQaNCU1XLJ3pwPgdGD");

#[program]
pub mod weighbridge {
    use super::*;

    /// A string, a vector of integers and an optional integer.
    pub fn weigh(
        _ctx: Context<Read>,
        plate: String,
        loads: Vec<u32>,
        limit: Option<u32>,
    ) -> Result<u64> {
        Ok(fold::weigh(&plate, &loads, limit))
    }

    /// Bytes, an optional key, an optional string and an optional vector.
    pub fn declare(
        _ctx: Context<Read>,
        cargo: Vec<u8>,
        consignee: Option<Pubkey>,
        note: Option<String>,
        hazards: Option<Vec<u16>>,
    ) -> Result<u64> {
        Ok(fold::declare(
            &cargo,
            consignee.as_ref().map(Pubkey::as_array),
            note.as_deref(),
            hazards.as_deref(),
        ))
    }

    /// A vector of structs, then two values of fixed size after it.
    pub fn inspect(
        _ctx: Context<Read>,
        seals: Vec<Seal>,
        inspector: Pubkey,
        passed: bool,
    ) -> Result<u64> {
        Ok(fold::inspect(
            seals.iter().map(|seal| (seal.id, seal.intact)),
            inspector.as_array(),
            passed,
        ))
    }

    /// A struct that holds a string, an enum whose variants carry values,
    /// and an integer after both.
    pub fn admit(_ctx: Context<Read>, stop: Stop, class: Class, fee: u64) -> Result<u64> {
        let class = match &class {
            Class::Car => fold::Class::Car,
            Class::Truck { axles } => fold::Class::Truck { axles: *axles },
            Class::Convoy(length, lead) => fold::Class::Convoy(*length, lead),
        };
        Ok(fold::admit(&stop.town, stop.km, stop.toll, class, fee))
    }

    /// Optional values of fixed size and nothing else that varies.
    pub fn adjust(
        _ctx: Context<Read>,
        fee: Option<u64>,
        keeper: Option<Pubkey>,
        window: Option<Window>,
        open: bool,
    ) -> Result<u64> {
        Ok(fold::adjust(
            fee,
            keeper.as_ref().map(Pubkey::as_array),
            window.map(|window| (window.from, window.hours)),
            open,
        ))
    }
}

#[derive(Accounts)]
pub struct Read<'info> {
    /// CHECK: nothing is read from it. It is here so a call passes an account.
    pub lane: UncheckedAccount<'info>,
}

/// One seal on a load.
#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct Seal {
    pub id: u64,
    pub intact: bool,
}

/// Where a vehicle stops next.
#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct Stop {
    pub town: String,
    pub km: u32,
    pub toll: Option<u64>,
}

/// What kind of vehicle is at the gate.
#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub enum Class {
    Car,
    Truck { axles: u8 },
    Convoy(u16, String),
}

/// The hours the bridge is open: a start time and a length.
#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct Window {
    pub from: i64,
    pub hours: u16,
}
