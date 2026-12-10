use super::{bridge, fold};
use hopper::hopper_runtime::BorshReader;
use hopper::prelude::*;

pub struct Ledger<'a> {
    pub body: &'a [u8],
    pub peek: u64,
    pub total: u64,
    pub audit: u64,
}

fn stop<'a>(reader: &mut BorshReader<'a>) -> Result<fold::Stop<'a>, ProgramError> {
    Ok(fold::Stop {
        town: reader.str()?.as_bytes(),
        km: reader.u32()?,
        toll: reader.option()?.then(|| reader.u64()).transpose()?,
    })
}

// Anchor deserializes the complete ledger even for a read of its first
// field. Validate the tail in every mode. Only audit needs its digest.
pub fn parse<const AUDIT: bool>(bytes: &[u8]) -> Result<Ledger<'_>, ProgramError> {
    let mut r = BorshReader::new(bytes);
    let keeper = r.pod::<[u8; 32]>()?;
    let opened_at = r.i64()?;
    let crossings = r.u64()?;
    let fee = r.u32()?;
    let open = r.bool()?;
    let grade = r.u8()?;
    if grade > 2 {
        return Err(ProgramError::InvalidAccountData);
    }
    let window = (r.i64()?, r.u16()?);
    let limits = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
    let plate = r.str()?;
    let last = (r.u64()?, r.bool()?);
    let seals = r.pods::<bridge::types::Seal>()?;
    if seals
        .iter()
        .any(|seal| hopper::hopper_runtime::bytes_of(&seal.intact)[0] > 1)
    {
        return Err(ProgramError::InvalidAccountData);
    }
    let cargo = r.byte_vec()?;
    let closed_at = r.option()?.then(|| r.i64()).transpose()?;
    let note = r.option()?.then(|| r.str()).transpose()?;
    let next_stop = stop(&mut r)?;
    let class = match r.u8()? {
        0 => fold::Class::Car,
        1 => fold::Class::Truck { axles: r.u8()? },
        2 => fold::Class::Convoy(r.u16()?, r.str()?),
        _ => return Err(ProgramError::InvalidAccountData),
    };
    let count = r.count()?;
    let mut stops = BorshReader::new(r.remaining());
    for _ in 0..count {
        stop(&mut r)?;
    }
    let inspector = r.pod::<[u8; 32]>()?;
    let total = r.u64()?;
    let audit = if AUDIT {
        fold::audit(fold::Ledger {
            keeper,
            opened_at,
            crossings,
            fee,
            open,
            grade,
            window,
            limits,
            plate,
            last,
            seals: seals.iter().map(|s| (s.id.get(), s.intact.get())),
            cargo,
            closed_at,
            note,
            stop: next_stop,
            class,
            stops: (0..count).map_while(|_| stop(&mut stops).ok()),
            inspector,
            total,
        })
    } else {
        0
    };
    Ok(Ledger {
        body: &bytes[..bytes.len() - r.remaining().len()],
        peek: fold::peek(crossings, fee, window.1, limits[3]),
        total,
        audit,
    })
}
