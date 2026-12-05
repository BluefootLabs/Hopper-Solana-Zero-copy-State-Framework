//! A weighbridge, written with Anchor.
//!
//! This is the called side of the Anchor fixtures: a program on Anchor's
//! own entrypoint, dispatcher and Borsh decoding, with arguments of every
//! shape an Anchor instruction commonly takes. Each handler answers with a
//! number folded from the values Anchor decoded, so a caller that gets the
//! right answer sent bytes Anchor read as intended.
//!
//! It also keeps accounts: a ledger written with Borsh, and two that are
//! zero-copy. `record`, `tare` and `calibrate` write them, so the bytes in
//! an account are the ones Anchor put there. `peek`, `total`, `audit`,
//! `tally` and `gauge` read them back the way an Anchor program does and
//! answer with the same kind of number, which is what a reader in another
//! program is checked against.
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

    /// Write a ledger. The argument is the account's own type, so what is
    /// stored is what Anchor decoded and then encoded again.
    pub fn record(ctx: Context<Record>, entry: Ledger) -> Result<()> {
        ctx.accounts.ledger.set_inner(entry);
        Ok(())
    }

    /// Four fields of a ledger, all before its first string.
    pub fn peek(ctx: Context<Books>) -> Result<u64> {
        let ledger = &ctx.accounts.ledger;
        Ok(fold::peek(
            ledger.crossings,
            ledger.fee,
            ledger.window.hours,
            ledger.limits[3],
        ))
    }

    /// The last field of a ledger.
    pub fn total(ctx: Context<Books>) -> Result<u64> {
        Ok(fold::total(ctx.accounts.ledger.total))
    }

    /// Every field of a ledger.
    pub fn audit(ctx: Context<Books>) -> Result<u64> {
        let ledger = &ctx.accounts.ledger;
        let class = match &ledger.class {
            Class::Car => fold::Class::Car,
            Class::Truck { axles } => fold::Class::Truck { axles: *axles },
            Class::Convoy(length, lead) => fold::Class::Convoy(*length, lead),
        };
        Ok(fold::audit(fold::Ledger {
            keeper: ledger.keeper.as_array(),
            opened_at: ledger.opened_at,
            crossings: ledger.crossings,
            fee: ledger.fee,
            open: ledger.open,
            grade: ledger.grade as u8,
            window: (ledger.window.from, ledger.window.hours),
            limits: ledger.limits,
            plate: &ledger.plate,
            last: (ledger.last.id, ledger.last.intact),
            seals: ledger.seals.iter().map(|seal| (seal.id, seal.intact)),
            cargo: &ledger.cargo,
            closed_at: ledger.closed_at,
            note: ledger.note.as_deref(),
            stop: as_stop(&ledger.stop),
            class,
            stops: ledger.stops.iter().map(as_stop),
            inspector: ledger.inspector.as_array(),
            total: ledger.total,
        }))
    }

    /// Write a scale's totals.
    pub fn tare(
        ctx: Context<Tare>,
        keeper: Pubkey,
        gross: u128,
        weighed: u64,
        last_slot: u64,
        flags: [u8; 16],
    ) -> Result<()> {
        let mut scale = ctx.accounts.scale.load_init()?;
        scale.keeper = keeper;
        scale.gross = gross;
        scale.weighed = weighed;
        scale.last_slot = last_slot;
        scale.flags = flags;
        Ok(())
    }

    /// A scale's totals.
    pub fn tally(ctx: Context<Scales>) -> Result<u64> {
        let scale = ctx.accounts.scale.load()?;
        Ok(fold::tally(
            scale.keeper.as_array(),
            scale.gross,
            scale.weighed,
            scale.last_slot,
            &scale.flags,
        ))
    }

    /// Write a dial's reading.
    #[allow(clippy::too_many_arguments)]
    pub fn calibrate(
        ctx: Context<Calibrate>,
        kind: u8,
        level: u64,
        armed: bool,
        peak: u128,
        first_at: u32,
        first_low: bool,
        second_at: u32,
        second_low: bool,
        ticks: u16,
    ) -> Result<()> {
        let mut dial = ctx.accounts.dial.load_init()?;
        dial.kind = kind;
        dial.level = level;
        dial.armed = armed;
        dial.peak = peak;
        dial.notches = [
            Notch {
                at: first_at,
                low: first_low,
            },
            Notch {
                at: second_at,
                low: second_low,
            },
        ];
        dial.ticks = ticks;
        Ok(())
    }

    /// A dial's reading.
    pub fn gauge(ctx: Context<Dials>) -> Result<u64> {
        let dial = ctx.accounts.dial.load()?;
        Ok(fold::gauge(
            dial.kind,
            dial.level,
            dial.armed,
            dial.peak,
            [
                (dial.notches[0].at, dial.notches[0].low),
                (dial.notches[1].at, dial.notches[1].low),
            ],
            dial.ticks,
        ))
    }
}

/// A stop as the fold takes one.
fn as_stop(stop: &Stop) -> fold::Stop<'_> {
    fold::Stop {
        town: stop.town.as_bytes(),
        km: stop.km,
        toll: stop.toll,
    }
}

#[derive(Accounts)]
pub struct Read<'info> {
    /// CHECK: nothing is read from it. It is here so a call passes an account.
    pub lane: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Record<'info> {
    #[account(zero)]
    pub ledger: Account<'info, Ledger>,
}

#[derive(Accounts)]
pub struct Books<'info> {
    pub ledger: Account<'info, Ledger>,
}

#[derive(Accounts)]
pub struct Tare<'info> {
    #[account(zero)]
    pub scale: AccountLoader<'info, Scale>,
}

#[derive(Accounts)]
pub struct Scales<'info> {
    pub scale: AccountLoader<'info, Scale>,
}

#[derive(Accounts)]
pub struct Calibrate<'info> {
    #[account(zero)]
    pub dial: AccountLoader<'info, Dial>,
}

#[derive(Accounts)]
pub struct Dials<'info> {
    pub dial: AccountLoader<'info, Dial>,
}

/// What the bridge has on record for one vehicle. Written with Borsh: the
/// fields up to `limits` are at a fixed place, and everything from `plate`
/// on starts where the field before it ends.
#[account]
pub struct Ledger {
    /// Who keeps this ledger.
    pub keeper: Pubkey,
    pub opened_at: i64,
    /// How many times the vehicle has crossed.
    pub crossings: u64,
    pub fee: u32,
    pub open: bool,
    pub grade: Grade,
    pub window: Window,
    pub limits: [u32; 4],
    /// The plate on the vehicle.
    pub plate: String,
    pub last: Seal,
    pub seals: Vec<Seal>,
    pub cargo: Vec<u8>,
    pub closed_at: Option<i64>,
    pub note: Option<String>,
    pub stop: Stop,
    pub class: Class,
    pub stops: Vec<Stop>,
    pub inspector: Pubkey,
    /// Everything it has paid.
    pub total: u64,
}

/// How heavy a vehicle may be.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy)]
pub enum Grade {
    Light,
    Medium,
    Heavy,
}

/// A scale's running totals. Zero-copy, with no gaps between the fields.
#[account(zero_copy)]
pub struct Scale {
    pub keeper: Pubkey,
    pub gross: u128,
    pub weighed: u64,
    pub last_slot: u64,
    pub flags: [u8; 16],
}

/// A dial's reading. Zero-copy and `repr(C)`: `level` is aligned to eight
/// bytes after the one-byte `kind`, and so on down the struct.
#[account(zero_copy(unsafe))]
#[repr(C)]
pub struct Dial {
    pub kind: u8,
    pub level: u64,
    pub armed: bool,
    pub peak: u128,
    pub notches: [Notch; 2],
    pub ticks: u16,
}

/// One notch on a dial.
#[zero_copy(unsafe)]
#[repr(C)]
pub struct Notch {
    pub at: u32,
    pub low: bool,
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
