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
//!
//! The weighbridge also keeps accounts, and the IDL declares them. `peek`,
//! `total`, `audit`, `tally` and `gauge` read one where it lies, through
//! the type `declare_program!` generates for it, and answer with a number
//! folded from what they read. The weighbridge has instructions of the same
//! names that read the same account the way an Anchor program does. The
//! two answers are the same number, and the two costs are compared.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::cpi::Encoded;
use hopper::interface::BorshReader;
use hopper::prelude::*;

// What an answer is folded from. The weighbridge folds with this file too,
// so the two programs differ in how they read an account and in nothing
// else.
#[allow(dead_code)]
#[path = "../../reference/src/fold.rs"]
mod fold;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();

    // A zero-copy account is the struct as a program built for this target
    // lays it out, and `declare_program!` places a 128-bit integer on that
    // footing: at a multiple of eight.
    const _: () = assert!(core::mem::align_of::<u128>() == 8);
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

/// A ledger the weighbridge keeps. Binding it checks that the weighbridge
/// owns the account, that the data starts with the ledger's discriminator,
/// and that it is long enough to hold the fixed part.
#[derive(Accounts)]
pub struct Books<'info> {
    pub ledger: ExternalAccount<'info, bridge::accounts::Ledger>,
}

/// The same account with nothing checked, for the handler that checks and
/// reads it by hand.
#[derive(Accounts)]
pub struct Loose<'info> {
    pub ledger: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Scales<'info> {
    pub scale: ExternalAccount<'info, bridge::accounts::Scale>,
}

#[derive(Accounts)]
pub struct Dials<'info> {
    pub dial: ExternalAccount<'info, bridge::accounts::Dial>,
}

/// The ledger's `class`, an enum whose variants carry values. The account
/// type hands its bytes over still encoded, and this reads them.
fn class_of(encoded: Encoded<'_>) -> Result<fold::Class<'_>, ProgramError> {
    let mut reader = BorshReader::new(encoded.0);
    Ok(match reader.u8()? {
        0 => fold::Class::Car,
        1 => fold::Class::Truck {
            axles: reader.u8()?,
        },
        2 => fold::Class::Convoy(reader.u16()?, reader.str()?),
        _ => return Err(ProgramError::InvalidAccountData),
    })
}

/// The ledger's `stops`, a vector of structs that each hold a string, one
/// at a time. The account type found the end of the vector to hand it
/// over, so every count and tag in it is already known to be in bounds.
struct Stops<'a> {
    reader: BorshReader<'a>,
    left: usize,
}

impl<'a> Stops<'a> {
    fn new(encoded: Encoded<'a>) -> Result<Self, ProgramError> {
        let mut reader = BorshReader::new(encoded.0);
        let left = reader.count()?;
        Ok(Self { reader, left })
    }
}

impl<'a> Iterator for Stops<'a> {
    type Item = fold::Stop<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        let town = self.reader.byte_vec().ok()?;
        let km = self.reader.u32().ok()?;
        let toll = if self.reader.option().ok()? {
            Some(self.reader.u64().ok()?)
        } else {
            None
        };
        Some(fold::Stop { town, km, toll })
    }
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

    /// A vector of structs, and two values of fixed size after it. The
    /// element is the IDL's `Seal`, which `declare_program!` generates.
    #[instruction(6)]
    pub fn inspect(
        ctx: Ctx<Across>,
        inspector: Address,
        passed: bool,
        seals: BoundedSlice<'_, bridge::types::Seal, SEALS_MAX>,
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

    /// Four fields of a ledger that sit before its first string. They are
    /// fields of a struct laid over the account, and nothing is decoded.
    #[instruction(9)]
    pub fn peek(ctx: Ctx<Books>) -> Result<u64, ProgramError> {
        let ledger = ctx.accounts.ledger.view()?;
        Ok(fold::peek(
            ledger.crossings.get(),
            ledger.fee.get(),
            ledger.window.hours.get(),
            ledger.limits[3].get(),
        ))
    }

    /// The same four fields with the checks and the offsets written out.
    #[instruction(10)]
    pub fn peek_by_hand(ctx: Ctx<Loose>) -> Result<u64, ProgramError> {
        let account = ctx.accounts.ledger.as_account();
        account.check_owned_by(&bridge::ID)?;
        let data = account.try_borrow()?;
        require!(data.len() >= 88, ProgramError::AccountDataTooSmall);
        require!(
            data[..8] == bridge::accounts::Ledger::DISCRIMINATOR,
            ProgramError::InvalidAccountData
        );
        let u64_at = |at: usize| u64::from_le_bytes(data[at..at + 8].try_into().unwrap());
        let u32_at = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let u16_at = |at: usize| u16::from_le_bytes(data[at..at + 2].try_into().unwrap());
        // discriminator 8, keeper 32, opened_at 8, crossings at 48, fee at
        // 56, open, grade, window.from at 62, window.hours at 70, limits
        // at 72.
        Ok(fold::peek(u64_at(48), u32_at(56), u16_at(70), u32_at(84)))
    }

    /// The last field of a ledger. Every string and vector in the account
    /// lies before it, and the method walks past them without reading
    /// them.
    #[instruction(11)]
    pub fn total(ctx: Ctx<Books>) -> Result<u64, ProgramError> {
        let ledger = ctx.accounts.ledger.view()?;
        Ok(fold::total(ledger.total()?))
    }

    /// Every field of a ledger: the fixed part as fields, and the rest
    /// from one walk.
    #[instruction(12)]
    pub fn audit(ctx: Ctx<Books>) -> Result<u64, ProgramError> {
        let ledger = ctx.accounts.ledger.view()?;
        let rest = ledger.rest()?;
        Ok(fold::audit(fold::Ledger {
            keeper: ledger.keeper.as_array(),
            opened_at: ledger.opened_at.get(),
            crossings: ledger.crossings.get(),
            fee: ledger.fee.get(),
            open: ledger.open.get(),
            grade: ledger.grade,
            window: (ledger.window.from.get(), ledger.window.hours.get()),
            limits: ledger.limits.map(|limit| limit.get()),
            plate: rest.plate,
            last: (rest.last.id.get(), rest.last.intact.get()),
            seals: rest
                .seals
                .iter()
                .map(|seal| (seal.id.get(), seal.intact.get())),
            cargo: rest.cargo,
            closed_at: rest.closed_at,
            note: rest.note,
            stop: fold::Stop {
                town: rest.stop_town.as_bytes(),
                km: rest.stop_km,
                toll: rest.stop_toll,
            },
            class: class_of(rest.class)?,
            stops: Stops::new(rest.stops)?,
            inspector: rest.inspector.as_array(),
            total: rest.total,
        }))
    }

    /// The same, with each field past the fixed part read by its own
    /// method. Each walks from the end of the fixed part again.
    #[instruction(13)]
    pub fn audit_by_field(ctx: Ctx<Books>) -> Result<u64, ProgramError> {
        let ledger = ctx.accounts.ledger.view()?;
        let last = ledger.last()?;
        Ok(fold::audit(fold::Ledger {
            keeper: ledger.keeper.as_array(),
            opened_at: ledger.opened_at.get(),
            crossings: ledger.crossings.get(),
            fee: ledger.fee.get(),
            open: ledger.open.get(),
            grade: ledger.grade,
            window: (ledger.window.from.get(), ledger.window.hours.get()),
            limits: ledger.limits.map(|limit| limit.get()),
            plate: ledger.plate()?,
            last: (last.id.get(), last.intact.get()),
            seals: ledger
                .seals()?
                .iter()
                .map(|seal| (seal.id.get(), seal.intact.get())),
            cargo: ledger.cargo()?,
            closed_at: ledger.closed_at()?,
            note: ledger.note()?,
            stop: fold::Stop {
                town: ledger.stop_town()?.as_bytes(),
                km: ledger.stop_km()?,
                toll: ledger.stop_toll()?,
            },
            class: class_of(ledger.class()?)?,
            stops: Stops::new(ledger.stops()?)?,
            inspector: ledger.inspector()?.as_array(),
            total: ledger.total()?,
        }))
    }

    /// A zero-copy account with no gaps between its fields.
    #[instruction(14)]
    pub fn tally(ctx: Ctx<Scales>) -> Result<u64, ProgramError> {
        let scale = ctx.accounts.scale.view()?;
        Ok(fold::tally(
            scale.keeper.as_array(),
            scale.gross.get(),
            scale.weighed.get(),
            scale.last_slot.get(),
            &scale.flags,
        ))
    }

    /// A zero-copy account laid out as C lays a struct out. The gaps are
    /// part of the account, and the generated struct names them.
    #[instruction(15)]
    pub fn gauge(ctx: Ctx<Dials>) -> Result<u64, ProgramError> {
        let dial = ctx.accounts.dial.view()?;
        let notch = |index: usize| (dial.notches[index].at.get(), dial.notches[index].low.get());
        Ok(fold::gauge(
            dial.kind,
            dial.level.get(),
            dial.armed.get(),
            dial.peak.get(),
            [notch(0), notch(1)],
            dial.ticks.get(),
        ))
    }
}
