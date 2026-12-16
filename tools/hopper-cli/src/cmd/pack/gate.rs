//! Relocate the private Hopper write checker in a Rust link with --emit-relocs.
//! The caller opts into the runtime's reserved-heap contract. No other code
//! may write the checker slot or construct function pointers from integers.
use object::read::elf::ElfFile64;
use object::{
    LittleEndian, Object, ObjectSection, ObjectSymbol, RelocationFlags, RelocationTarget,
};
use std::collections::{HashMap, HashSet};

const TEXT: u64 = 1 << 32;
const SLOT: u64 = 0x3_0000_0008;
const WIDE: u8 = 0x18;
const CALL: u8 = 0x85;
const CALLX: u8 = 0x8d;

#[derive(Default)]
pub(super) struct GateCalls {
    // Old instruction slot of a function pointer load and its destination.
    pointers: HashMap<usize, usize>,
}

fn index(address: u64, slots: usize) -> Result<usize, String> {
    let offset = address.checked_sub(TEXT).ok_or("address below text")?;
    if !offset.is_multiple_of(8) || offset / 8 >= slots as u64 {
        return Err("address outside text or not slot aligned".into());
    }
    Ok((offset / 8) as usize)
}

fn immediate(word: &[u8; 8]) -> i32 {
    i32::from_le_bytes(word[4..8].try_into().unwrap())
}

fn wide(words: &[[u8; 8]], pc: usize) -> Result<u64, String> {
    let high = words.get(pc + 1).ok_or("truncated wide immediate")?;
    Ok(u64::from(immediate(&words[pc]) as u32) | ((immediate(high) as u64) << 32))
}

fn relative(pc: usize, delta: i32, slots: usize) -> Result<usize, String> {
    (pc + 1)
        .checked_add_signed(delta as isize)
        .filter(|&t| t < slots)
        .ok_or_else(|| "control flow outside text".into())
}

impl GateCalls {
    pub(super) fn read(
        file: &ElfFile64<'_, LittleEndian>,
        bytes: &[u8],
        text: std::ops::Range<usize>,
        address: u64,
    ) -> Result<Self, String> {
        let section = file
            .section_by_name(".text")
            .ok_or("gate calls require unstripped --emit-relocs output")?;
        if section.file_range() != Some((text.start as u64, text.len() as u64))
            || address != TEXT
            || section.address() != TEXT
            || !text.len().is_multiple_of(8)
        {
            return Err("inconsistent gate text mapping".into());
        }
        let words = bytes[text].as_chunks::<8>().0;
        let mut calls = Self::default();
        let mut functions = HashSet::new();
        let mut checkers = HashSet::new();
        let mut policy = false;
        for sym in file.symbols().filter(|s| {
            s.kind() == object::SymbolKind::Text && s.section_index() == Some(section.index())
        }) {
            functions.insert(sym.address());
            let name = sym.name().map_err(|e| e.to_string())?;
            if name.contains("14hopper_runtime12write_policy") {
                policy = true;
                if name.contains("12SbfGateState17install_with_args")
                    && name.contains("13GateOperation")
                {
                    if sym.address() == TEXT {
                        return Err("ambiguous checker at text base".into());
                    }
                    checkers.insert(sym.address());
                }
            }
        }
        if !policy {
            return Err("missing Hopper write policy symbols".into());
        }
        let mut linked = HashSet::new();
        for (site, rel) in section.relocations() {
            let pc = index(site, words.len())?;
            if !linked.insert(pc) {
                return Err("duplicate text relocation".into());
            }
            let RelocationTarget::Symbol(id) = rel.target() else {
                return Err("unresolved text relocation".into());
            };
            let sym = file.symbol_by_index(id).map_err(|e| e.to_string())?;
            let value = sym.address();
            let local = sym.section_index() == Some(section.index());
            let word = &words[pc];
            match rel.flags() {
                RelocationFlags::Elf { r_type: 10 }
                    if word[0] == CALL && word[1] >> 4 == 1 && local =>
                {
                    let target = index(value, words.len())?;
                    if relative(pc, immediate(word), words.len())? != target {
                        return Err("call and relocation disagree".into());
                    }
                }
                RelocationFlags::Elf { r_type: 1 } if word[0] == WIDE => {
                    let target = wide(words, pc)?;
                    if local {
                        if value != target
                            || sym.kind() != object::SymbolKind::Text
                            || !checkers.contains(&target)
                        {
                            return Err("unrecognized address-taken function".into());
                        }
                        calls.pointers.insert(pc, index(value, words.len())?);
                    } else if target >= TEXT || sym.is_undefined() {
                        return Err("invalid data relocation".into());
                    }
                }
                _ => return Err("unsupported gate text relocation".into()),
            }
        }
        if calls
            .pointers
            .values()
            .copied()
            .collect::<HashSet<_>>()
            .len()
            != checkers.len()
        {
            return Err("missing checker relocation".into());
        }
        if linked.is_empty() {
            return Err("gate calls require --emit-relocs".into());
        }
        for s in file.sections() {
            if s.index() == section.index() {
                continue;
            }
            for (_, rel) in s.relocations() {
                let RelocationTarget::Symbol(id) = rel.target() else {
                    return Err("unresolved data relocation".into());
                };
                let sym = file.symbol_by_index(id).map_err(|e| e.to_string())?;
                if sym.section_index() == Some(section.index())
                    || sym.is_undefined()
                    || !matches!(rel.flags(), RelocationFlags::Elf { r_type: 2 })
                {
                    return Err("unsupported pointer in data".into());
                }
            }
        }
        let mut pc = 0;
        while pc < words.len() {
            let word = &words[pc];
            if word[0] == CALL && word[1] >> 4 == 1 && !linked.contains(&pc) {
                return Err("missing direct call relocation".into());
            }
            if word[0] == WIDE {
                let value = wide(words, pc)?;
                // CUSTOM_ZERO has the numeric value of the text base.
                if value != TEXT && functions.contains(&value) && !calls.pointers.contains_key(&pc)
                {
                    return Err(format!("unresolved text address at slot {pc}"));
                }
                if linked.contains(&(pc + 1)) {
                    return Err("relocation inside load".into());
                }
                pc += 1;
            }
            pc += 1;
        }
        trace(
            words,
            index(file.entry(), words.len())?,
            calls.pointers.values().copied(),
        )?;
        Ok(calls)
    }

    pub(super) fn fix(
        &self,
        positions: &[Option<usize>],
        output: &mut [[u8; 8]],
    ) -> Result<(), String> {
        let at = |pc: usize| {
            positions
                .get(pc)
                .copied()
                .flatten()
                .ok_or("gate pointer inside a removed instruction")
        };
        for (&site, &target) in &self.pointers {
            let pc = at(site)?;
            let ptr = (TEXT + at(target)? as u64 * 8).to_le_bytes();
            if output[pc][0] != WIDE || pc + 1 >= output.len() {
                return Err("gate load lost during shortening".into());
            }
            output[pc][4..].copy_from_slice(&ptr[..4]);
            output[pc + 1][4..].copy_from_slice(&ptr[4..]);
        }
        Ok(())
    }
}

// Facts hold on every incoming edge. Track the checker slot address
// separately from its contents. No other load, arithmetic or spill proves a call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Unknown,
    Slot,
    Checker,
}
type Registers = [Value; 11];

fn trace(
    words: &[[u8; 8]],
    entry: usize,
    callbacks: impl Iterator<Item = usize>,
) -> Result<(), String> {
    use Value::*;
    let unknown = [Unknown; 11];
    let mut incoming: Vec<Option<Registers>> = vec![None; words.len()];
    let mut pending = vec![(entry, unknown)];
    pending.extend(callbacks.map(|target| (target, unknown)));
    while let Some((pc, mut regs)) = pending.pop() {
        let word = words.get(pc).ok_or("fallthrough beyond text")?;
        if let Some(old) = incoming[pc] {
            for (now, prior) in regs.iter_mut().zip(old) {
                if *now != prior {
                    *now = Unknown
                }
            }
            if old == regs {
                continue;
            }
        }
        incoming[pc] = Some(regs);
        let dst = usize::from(word[1] & 15);
        let src = usize::from(word[1] >> 4);
        if dst > 10 || src > 10 {
            return Err("invalid sBPF register".into());
        }
        let off = i16::from_le_bytes([word[2], word[3]]);
        let mut next = pc + 1;
        match word[0] {
            WIDE => {
                regs[dst] = if wide(words, pc)? == SLOT {
                    Slot
                } else {
                    Unknown
                };
                next += 1;
            }
            0xbf => regs[dst] = regs[src],
            0x79 if regs[src] == Slot && off == 0 => regs[dst] = Checker,
            CALL | CALLX => {
                if word[0] == CALLX {
                    if regs[dst] != Checker || src != 0 || off != 0 || immediate(word) != 0 {
                        return Err(format!("unresolved indirect call at slot {pc}"));
                    }
                } else if src == 1 {
                    let mut callee = unknown;
                    callee[1..6].copy_from_slice(&regs[1..6]);
                    pending.push((relative(pc, immediate(word), words.len())?, callee));
                } else if src != 0 {
                    return Err("invalid call mode".into());
                }
                regs[..6].fill(Unknown);
            }
            0x95 => continue,
            op if matches!(op & 7, 5 | 6) => {
                pending.push((relative(pc, i32::from(off), words.len())?, regs));
                if op == 5 {
                    continue;
                }
            }
            0x62 | 0x63 | 0x6a | 0x6b | 0x72 | 0x73 | 0x7a | 0x7b => {} // stores
            op if matches!(op & 7, 1 | 4 | 7) => regs[dst] = Unknown,
            _ => return Err(format!("unrecognized instruction at slot {pc}")),
        }
        pending.push((next, regs));
    }
    let mut pc = 0;
    while pc < words.len() {
        if words[pc][0] == CALLX && incoming[pc].is_none() {
            return Err("unreachable indirect call".into());
        }
        pc += if words[pc][0] == WIDE { 2 } else { 1 };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOT_LOAD: [[u8; 8]; 3] = [
        [WIDE, 2, 0, 0, 8, 0, 0, 0],
        [0, 0, 0, 0, 3, 0, 0, 0],
        [0x79, 0x21, 0, 0, 0, 0, 0, 0],
    ];
    const INVOKE: [u8; 8] = [CALLX, 1, 0, 0, 0, 0, 0, 0];
    const EXIT: [u8; 8] = [0x95, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn forwards_checker_through_a_direct_call() {
        let mut w = SLOT_LOAD.to_vec();
        w.extend([
            [CALL, 0x10, 0, 0, 1, 0, 0, 0],
            EXIT,
            [0xbf, 0x16, 0, 0, 0, 0, 0, 0],
            [CALLX, 6, 0, 0, 0, 0, 0, 0],
            EXIT,
        ]);
        assert!(trace(&w, 0, std::iter::empty()).is_ok());
        assert!(trace(&w, 0, std::iter::once(5)).is_err());
        for (i, byte) in [(0, 0), (1, 4), (2, 8)] {
            let mut bad = w.clone();
            bad[i][if i == 2 { 2 } else { 4 }] = byte;
            assert!(trace(&bad, 0, std::iter::empty()).is_err());
        }
    }

    #[test]
    fn refuses_clobbers_and_conflicting_edges() {
        for op in [
            [CALL, 0, 0, 0, 1, 2, 3, 4],
            [0x07, 1, 0, 0, 1, 0, 0, 0],
            [0x79, 0xa1, 0xf8, 0xff, 0, 0, 0, 0],
        ] {
            let mut w = SLOT_LOAD.to_vec();
            w.extend([[0x15, 3, 1, 0, 0, 0, 0, 0], op, INVOKE, EXIT]);
            assert!(trace(&w, 0, std::iter::empty()).is_err());
        }
        assert!(trace(&[EXIT, INVOKE, EXIT], 0, std::iter::empty()).is_err());
    }

    #[test]
    fn callback_address_follows_the_text_map() {
        let gates = GateCalls {
            pointers: HashMap::from([(2, 4)]),
        };
        let mut w = [[0u8; 8]; 4];
        w[1][0] = WIDE;
        let mut positions = [Some(0), None, Some(1), None, Some(3)];
        gates.fix(&positions, &mut w).unwrap();
        assert_eq!(wide(&w, 1).unwrap(), TEXT + 24);
        positions[4] = None;
        assert!(gates.fix(&positions, &mut w).is_err());
    }
}
