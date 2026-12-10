//! The ledger, read through the view `declare_program!` generates for it.
use super::{bridge, fold};
use hopper::hopper_runtime::BorshReader;
use hopper::prelude::*;

pub use bridge::views::Ledger;

/// Read the ledger at the front of `bytes` and lend it to `read` with the
/// bytes it takes.
///
/// Anchor deserializes the complete ledger even for a read of its first
/// field, so every read checks it to the end. The view borrows the plate,
/// the seals, the cargo and the stops from `bytes`. It is lent, not
/// returned: thirty words of it would otherwise be copied on the way out.
pub fn with<'a, R>(
    bytes: &'a [u8],
    read: impl FnOnce(&Ledger<'a>, &'a [u8]) -> R,
) -> Result<R, ProgramError> {
    let mut reader = BorshReader::new(bytes);
    let ledger = reader.view::<Ledger<'a>>()?;
    let Some(body) = bytes.get(..bytes.len() - reader.remaining().len()) else {
        return Err(ProgramError::InvalidAccountData);
    };
    Ok(read(&ledger, body))
}

pub fn stop<'a>(stop: bridge::views::Stop<'a>) -> fold::Stop<'a> {
    fold::Stop {
        town: stop.town.as_bytes(),
        km: stop.km,
        toll: stop.toll,
    }
}

pub fn class<'a>(class: bridge::views::Class<'a>) -> fold::Class<'a> {
    match class {
        bridge::views::Class::Car => fold::Class::Car,
        bridge::views::Class::Truck { axles } => fold::Class::Truck { axles },
        bridge::views::Class::Convoy(count, lead) => fold::Class::Convoy(count, lead),
    }
}

pub fn peek(ledger: &Ledger<'_>) -> u64 {
    fold::peek(
        ledger.crossings,
        ledger.fee,
        ledger.window.hours.get(),
        ledger.limits[3].get(),
    )
}

pub fn audit(ledger: &Ledger<'_>) -> u64 {
    fold::audit(fold::Ledger {
        keeper: ledger.keeper.as_array(),
        opened_at: ledger.opened_at,
        crossings: ledger.crossings,
        fee: ledger.fee,
        open: ledger.open,
        grade: ledger.grade,
        window: (ledger.window.from.get(), ledger.window.hours.get()),
        limits: ledger.limits.map(|limit| limit.get()),
        plate: ledger.plate,
        last: (ledger.last.id.get(), ledger.last.intact.get()),
        seals: ledger
            .seals
            .iter()
            .map(|seal| (seal.id.get(), seal.intact.get())),
        cargo: ledger.cargo,
        closed_at: ledger.closed_at,
        note: ledger.note,
        stop: stop(ledger.stop),
        class: class(ledger.class),
        stops: ledger.stops.iter().map(stop),
        inspector: ledger.inspector.as_array(),
        total: ledger.total,
    })
}
