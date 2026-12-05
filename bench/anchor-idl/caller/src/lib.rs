//! Compiled fixture: a program that calls two others through the
//! interfaces `declare_program!` reads from their Anchor IDLs. Every
//! handler hands the call's result on as its own return value, so a test
//! reads what the call produced.
//!
//! The gate is a Hopper program that speaks Anchor's wire format. The
//! weighbridge is written with Anchor, and its IDL is the one Anchor builds
//! for it. Between them the calls carry every shape of argument: integers,
//! strings, byte vectors, vectors of integers and of structs, options of
//! each, a struct that holds a string, and an enum whose variants carry
//! values.
//!
//! `weigh_by_hand` writes the same bytes as `weigh` itself and makes the
//! same call. It is what the generated call is measured against.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::cpi::Encoded;
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

// The gate's Anchor IDL. It names the address the gate is deployed at.
hopper::declare_program!(gate, "idl/gate.json");

// The weighbridge's, as Anchor built it.
hopper::declare_program!(bridge, "idl/weighbridge.json");

/// The longest label this program forwards.
pub const MAX_LABEL: usize = 32;

/// Borsh sets no bound on a string or a vector, so these are this
/// program's own: the most of each it forwards to the weighbridge.
pub const PLATE_MAX: usize = 12;
pub const LOADS_MAX: usize = 6;
pub const NOTE_MAX: usize = 24;
pub const HAZARDS_MAX: usize = 4;
pub const CARGO_MAX: usize = 48;
pub const SEALS_MAX: usize = 4;
pub const TOWN_MAX: usize = 16;
pub const CLASS_MAX: usize = 24;

/// Room for `weigh` at its longest: what the data always takes, then the
/// longest plate and the most loads.
const WEIGH_ROOM: usize = bridge::WEIGH_DATA_LEN + PLATE_MAX + 4 * LOADS_MAX;

/// One seal as the weighbridge declares it, `{ id: u64, intact: bool }`.
/// Borsh writes the fields in order with nothing between them, which is
/// this struct in memory.
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Seal {
    pub id: WireU64,
    pub intact: u8,
}

#[derive(Accounts)]
pub struct Through<'info> {
    pub lane: UncheckedAccount<'info>,
    pub gate_program: Program<'info, gate::Id>,
}

#[derive(Accounts)]
pub struct Across<'info> {
    pub lane: UncheckedAccount<'info>,
    pub bridge_program: Program<'info, bridge::Id>,
}

#[program]
mod caller {
    use super::*;

    /// Arguments of fixed size: the generated call writes them after the
    /// discriminator and reads back the `u64` the IDL says is returned.
    #[instruction(0)]
    pub fn price(ctx: Ctx<Through>, amount: u64, floor: u64) -> Result<u64, ProgramError> {
        gate::cpi::QuotePrice {
            lane: ctx.accounts.lane.as_account(),
            amount,
            floor,
        }
        .invoke()
    }

    /// A string. Borsh gives it a four-byte count and no bound, so the
    /// call writes the data into a buffer this program sizes.
    #[instruction(1)]
    pub fn label(ctx: Ctx<Through>, text: &str) -> Result<u64, ProgramError> {
        let mut scratch = [0u8; gate::LABEL_LEN_DATA_LEN + MAX_LABEL];
        gate::cpi::LabelLen {
            lane: ctx.accounts.lane.as_account(),
            label: text,
        }
        .invoke_in(&mut scratch)
    }

    /// A string, a vector of integers and an optional integer, into the
    /// program written with Anchor. The loads are the wire integers this
    /// handler borrowed, copied once, into the data.
    #[instruction(3)]
    pub fn weigh(
        ctx: Ctx<Across>,
        limit: Option<u32>,
        plate: BoundedStr<'_, PLATE_MAX>,
        loads: BoundedSlice<'_, WireU32, LOADS_MAX>,
    ) -> Result<u64, ProgramError> {
        let mut scratch = [0u8; WEIGH_ROOM];
        bridge::cpi::Weigh {
            lane: ctx.accounts.lane.as_account(),
            plate: plate.as_str(),
            loads: loads.as_slice(),
            limit,
        }
        .invoke_in(&mut scratch)
    }

    /// The same call with the data written by hand.
    #[instruction(4)]
    pub fn weigh_by_hand(
        ctx: Ctx<Across>,
        limit: Option<u32>,
        plate: BoundedStr<'_, PLATE_MAX>,
        loads: BoundedSlice<'_, WireU32, LOADS_MAX>,
    ) -> Result<u64, ProgramError> {
        let text = plate.as_str().as_bytes();
        let loads = loads.as_slice();
        let mut data = [0u8; WEIGH_ROOM];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            data[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(&bridge::WEIGH_DISCRIMINATOR);
        put(&(text.len() as u32).to_le_bytes());
        put(text);
        put(&(loads.len() as u32).to_le_bytes());
        for load in loads {
            put(&load.get().to_le_bytes());
        }
        match limit {
            Some(limit) => {
                put(&[1]);
                put(&limit.to_le_bytes());
            }
            None => put(&[0]),
        }
        let lane = ctx.accounts.lane.as_account();
        let metas = [hopper::cpi::InstructionAccount::readonly(lane.address())];
        hopper::cpi::invoke(
            &hopper::cpi::InstructionView {
                program_id: &bridge::ID,
                accounts: &metas,
                data: &data[..at],
            },
            &[lane],
        )?;
        hopper::return_data::read_return_le::<u64>(&bridge::ID)
    }

    /// Bytes, an optional key, an optional string and an optional vector.
    /// A handler of this program has no optional string, so `with` says
    /// which of the two is sent: 1 for the note, 2 for the hazards.
    #[instruction(5)]
    pub fn declare(
        ctx: Ctx<Across>,
        consignee: Option<Address>,
        with: u8,
        note: BoundedStr<'_, NOTE_MAX>,
        hazards: BoundedSlice<'_, WireU16, HAZARDS_MAX>,
        cargo: &[u8],
    ) -> Result<u64, ProgramError> {
        require!(
            cargo.len() <= CARGO_MAX,
            ProgramError::InvalidInstructionData
        );
        let mut scratch = [0u8; bridge::DECLARE_DATA_LEN + CARGO_MAX + NOTE_MAX + 2 * HAZARDS_MAX];
        bridge::cpi::Declare {
            lane: ctx.accounts.lane.as_account(),
            cargo,
            consignee,
            note: (with & 1 != 0).then_some(note.as_str()),
            hazards: (with & 2 != 0).then_some(hazards.as_slice()),
        }
        .invoke_in(&mut scratch)
    }

    /// A vector of structs, and two values of fixed size after it.
    #[instruction(6)]
    pub fn inspect(
        ctx: Ctx<Across>,
        inspector: Address,
        passed: bool,
        seals: BoundedSlice<'_, Seal, SEALS_MAX>,
    ) -> Result<u64, ProgramError> {
        let mut scratch = [0u8; bridge::INSPECT_DATA_LEN + 9 * SEALS_MAX];
        bridge::cpi::Inspect {
            lane: ctx.accounts.lane.as_account(),
            seals: seals.as_slice(),
            inspector,
            passed,
        }
        .invoke_in(&mut scratch)
    }

    /// A struct that holds a string, field by field, and an enum whose
    /// variants carry values: the one argument this program encodes itself,
    /// which here means passing on the bytes it was sent.
    #[instruction(7)]
    pub fn admit(
        ctx: Ctx<Across>,
        km: u32,
        toll: Option<u64>,
        fee: u64,
        town: BoundedStr<'_, TOWN_MAX>,
        class: &[u8],
    ) -> Result<u64, ProgramError> {
        require!(
            class.len() <= CLASS_MAX,
            ProgramError::InvalidInstructionData
        );
        let mut scratch = [0u8; bridge::ADMIT_DATA_LEN + TOWN_MAX + CLASS_MAX];
        bridge::cpi::Admit {
            lane: ctx.accounts.lane.as_account(),
            stop_town: town.as_str(),
            stop_km: km,
            stop_toll: toll,
            class: Encoded(class),
            fee,
        }
        .invoke_in(&mut scratch)
    }

    /// Optional values of fixed size. The data has a longest length, so the
    /// call keeps the buffer.
    #[instruction(8)]
    pub fn adjust(
        ctx: Ctx<Across>,
        fee: Option<u64>,
        keeper: Option<Address>,
        window: Option<[u8; 10]>,
        open: bool,
    ) -> Result<u64, ProgramError> {
        bridge::cpi::Adjust {
            lane: ctx.accounts.lane.as_account(),
            fee,
            keeper,
            window,
            open,
        }
        .invoke()
    }
}
