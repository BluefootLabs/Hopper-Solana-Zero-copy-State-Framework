mod gate;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process;

use hopper_schema::release_binding::{RELEASE_BINDING_MAGIC, RELEASE_BINDING_RECORD_LEN};
use object::elf::{EM_BPF, PF_X, PT_LOAD, PT_NULL};
use object::read::elf::{ElfFile64, FileHeader, ProgramHeader};
use object::LittleEndian;

use crate::sdk_dir::Staging;

const USAGE: &str =
    "Usage: hopper pack [--compact-headers] [--fold-returns] [--short-loads [--gate-calls] [--share-tails]] <built.so> <deployment.so>";

#[derive(Clone, Copy, Default)]
struct PackOptions {
    compact_headers: bool,
    fold_returns: bool,
    short_loads: bool,
    gate_calls: bool,
    share_tails: bool,
}

pub fn cmd_pack(args: &[String]) {
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}\nWrite a compact deployment copy of an sBPF v3 program to a new file.\n--compact-headers removes trailing empty ELF program headers.\n--fold-returns replaces unconditional branches ending at an exit with direct exits.\n--short-loads narrows signed constants in direct-call programs.\n--gate-calls permits Hopper write checker calls with --short-loads. Requires a trusted Rust link with --emit-relocs and exclusive runtime access to the checker slot.\n--share-tails shares identical return paths with --short-loads.");
        return;
    }
    let mut options = PackOptions::default();
    let mut paths = args;
    while let Some((flag, rest)) = paths.split_first() {
        match flag.as_str() {
            "--compact-headers" => options.compact_headers = true,
            "--share-tails" => options.share_tails = true,
            "--gate-calls" => options.gate_calls = true,
            "--short-loads" => options.short_loads = true,
            "--fold-returns" => options.fold_returns = true,
            _ => break,
        }
        paths = rest;
    }
    let [input, output] = paths else {
        eprintln!("{USAGE}");
        process::exit(1);
    };
    match pack(Path::new(input), Path::new(output), options) {
        Ok((before, after)) => println!("{output}: {after} bytes (saved {} bytes)", before - after),
        Err(err) => {
            eprintln!("hopper pack: {err}");
            process::exit(1);
        }
    }
}

fn pack(input: &Path, output: &Path, options: PackOptions) -> Result<(usize, usize), String> {
    let mut bytes = fs::read(input).map_err(|err| format!("{}: {err}", input.display()))?;
    let before = bytes.len();
    compact(&mut bytes, options)?;

    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = Staging::new(parent, output).map_err(|err| err.to_string())?;
    let staged = staging.path().join("program.so");
    fs::write(&staged, &bytes).map_err(|err| err.to_string())?;
    // Link only the finished file. An existing destination wins, including
    // one created by another build after this invocation started.
    fs::hard_link(staged, output).map_err(|err| format!("{}: {err}", output.display()))?;
    Ok((before, bytes.len()))
}

fn compact(bytes: &mut Vec<u8>, options: PackOptions) -> Result<(), String> {
    if (options.gate_calls || options.share_tails) && !options.short_loads {
        return Err("--gate-calls or --share-tails requires --short-loads".into());
    }
    let le = LittleEndian;
    let file = ElfFile64::<LittleEndian>::parse(bytes.as_slice()).map_err(|err| err.to_string())?;
    let header = file.elf_header();
    if header.e_machine(le) != EM_BPF || header.e_flags(le) != 3 {
        return Err("expected a little-endian sBPF v3 ELF".into());
    }
    let segments = file.elf_program_headers();
    let table_end = 64 + std::mem::size_of_val(segments);
    if header.e_phoff(le) != 64 || header.e_ehsize(le) != 64 || header.e_phentsize(le) != 56 {
        return Err("unsupported sBPF program header table".into());
    }
    if (options.compact_headers || options.short_loads)
        && usize::from(header.e_phnum(le)) != segments.len()
    {
        return Err("unsupported extended sBPF program header count".into());
    }
    let mut end = table_end;
    let mut code = Vec::new();
    let mut text_header = 0;
    for (index, segment) in segments.iter().enumerate() {
        match segment.p_type(le) {
            PT_NULL if segment.p_filesz(le) == 0 => continue,
            PT_LOAD => {}
            _ => return Err("unsupported program segment in deployment ELF".into()),
        }
        let offset = segment.p_offset(le);
        if offset != end as u64 || segment.p_filesz(le) != segment.p_memsz(le) {
            return Err("expected consecutive file-backed sBPF segments".into());
        }
        let data = segment
            .data(le, bytes.as_slice())
            .map_err(|_| "program segment extends past the end of the file")?;
        let start = end;
        end += data.len();
        if segment.p_flags(le) == PF_X && !data.is_empty() {
            text_header = 64 + index * 56;
            code.push(start..end);
        }
    }
    if code.is_empty() {
        return Err("missing executable sBPF segment".into());
    }
    // A release binding must survive packaging even if a custom linker
    // put it across the end of the last mapped segment.
    if bytes[end.saturating_sub(RELEASE_BINDING_RECORD_LEN - 1)..]
        .windows(RELEASE_BINDING_MAGIC.len())
        .any(|word| word == RELEASE_BINDING_MAGIC)
    {
        return Err("packing would truncate a Hopper release binding".into());
    }
    if options.short_loads {
        if code.len() != 1 || code[0].end != end {
            return Err("--short-loads requires a single final text segment".into());
        }
        if bytes[code[0].start.saturating_sub(RELEASE_BINDING_RECORD_LEN - 1)..end]
            .windows(RELEASE_BINDING_MAGIC.len())
            .any(|word| word == RELEASE_BINDING_MAGIC)
        {
            return Err("text rewrite may overlap a release binding".into());
        }
        let gates = if options.gate_calls {
            let address = segments[(text_header - 64) / 56].p_vaddr(le);
            Some(gate::GateCalls::read(
                &file,
                bytes,
                code[0].clone(),
                address,
            )?)
        } else {
            None
        };
        shorten_loads(
            bytes,
            text_header,
            code[0].clone(),
            gates.as_ref(),
            options.share_tails,
        )?;
        end = bytes.len();
        code[0].end = end;
    }
    if options.fold_returns {
        for segment in code {
            fold_return_branches(&mut bytes[segment])?;
        }
    }
    bytes.truncate(end);
    // SIMD-0189 loads the program headers. Clear only the ELF64 section
    // table offset, entry size, count and string-table index.
    bytes[40..48].fill(0);
    bytes[58..64].fill(0);
    if options.compact_headers {
        remove_empty_headers(bytes, table_end);
    }
    Ok(())
}

fn remove_empty_headers(bytes: &mut Vec<u8>, table_end: usize) {
    // SIMD-0189 locates each segment immediately after the table or the
    // previous segment. Only canonical, all-zero PT_NULL entries at the end
    // can disappear without changing the indices of the loadable segments.
    const HEADER_BYTES: usize = 56;
    let empty = bytes[64..table_end]
        .rchunks_exact(HEADER_BYTES)
        .take_while(|header| header.iter().all(|&b| b == 0))
        .count();
    if empty == 0 {
        return;
    }
    let saved = empty * HEADER_BYTES;
    let new_end = table_end - saved;
    let count = ((new_end - 64) / HEADER_BYTES) as u16;
    bytes[56..58].copy_from_slice(&count.to_le_bytes());
    for header in bytes[64..new_end].as_chunks_mut::<HEADER_BYTES>().0 {
        if header[..4] == PT_LOAD.to_le_bytes() {
            // compact() checked every load's offset against table_end.
            let offset = u64::from_le_bytes(header[8..16].try_into().unwrap()) - saved as u64;
            header[8..16].copy_from_slice(&offset.to_le_bytes());
        }
    }
    bytes.drain(new_end..table_end);
}

/// A short address is often used once to initialize a slice on the stack.
/// Stop at every branch, call, use of the register or unrecognized opcode.
/// A later move from another register proves the temporary is dead.
fn single_stack_store(rest: &[[u8; 8]], register: u8) -> bool {
    let Some((store, tail)) = rest.split_first() else {
        return false;
    };
    if store[0] != 0x7b || store[1] != (register << 4) | 10 || store[4..] != [0; 4] {
        return false;
    }
    for word in tail {
        let dst = word[1] & 15;
        let src = word[1] >> 4;
        match word[0] {
            0xbf if src == register => return false, // MOV64 reg
            0xb7 | 0xbf if dst == register => return true,
            0xb7 | 0xbf => {}
            0x07 | 0x7a if dst != register => {} // ADD64 imm, STDW
            0x7b if dst != register && src != register => {} // STXDW
            _ => return false,
        }
    }
    false
}

/// Share only isolated runs of moves that jump to the same kind of return.
/// The destination must perform the same moves and call the same function
/// before exiting. Keep the jump itself, so no execution gains a step.
fn shared_tails(words: &[[u8; 8]]) -> HashMap<usize, usize> {
    type Word = [u8; 8];
    fn moves(words: &[Word], start: usize) -> Option<usize> {
        let mut i = start;
        while matches!(words.get(i)?[0], 0xb7 | 0xbf) {
            i += 1;
            if i - start > 4 {
                return None;
            }
        }
        Some(i)
    }
    fn tail(words: &[Word], start: usize) -> Option<(&[Word], &[Word], usize)> {
        let jump = moves(words, start)?;
        let [5, 0, lo, hi, 0, 0, 0, 0] = words[jump] else {
            return None;
        };
        let target = (jump + 1).checked_add_signed(i16::from_le_bytes([lo, hi]) as isize)?;
        let call = moves(words, target)?;
        let [0x85, 0x10, 0, 0, a, b, c, d] = words[call] else {
            return None;
        };
        if jump == start || *words.get(call + 1)? != [0x95, 0, 0, 0, 0, 0, 0, 0] {
            return None;
        }
        let callee = (call + 1).checked_add_signed(i32::from_le_bytes([a, b, c, d]) as isize)?;
        Some((&words[start..jump], &words[target..call], callee))
    }

    let mut seen = HashMap::new();
    let mut aliases = HashMap::new();
    for start in 1..words.len() {
        // No instruction may fall through to a removed sequence. Every
        // incoming edge (even one to the middle) can then be redirected.
        if !matches!(words[start - 1][0], 5 | 0x95) {
            continue;
        }
        let Some(key) = tail(words, start) else {
            continue;
        };
        let first = *seen.entry(key).or_insert(start);
        if first != start {
            for i in 0..=key.0.len() {
                aliases.insert(start + i, first + i);
            }
        }
    }
    aliases
}

/// Shorten LDDW only when MOV64 produces all 64 bits, including the sign.
/// A register call can carry a text address from anywhere in memory. Only
/// accept it with checked linker records and a known source for each call.
fn shorten_loads(
    bytes: &mut Vec<u8>,
    header: usize,
    text: std::ops::Range<usize>,
    gates: Option<&gate::GateCalls>,
    share: bool,
) -> Result<(), String> {
    const WIDE: u8 = 0x18;
    const MOVE: u8 = 0xb7;
    const CALL: u8 = 0x85;
    const CALLX: u8 = 0x8d;
    const EXIT: u8 = 0x95;
    let start = text.start;
    let address = u64::from_le_bytes(bytes[header + 16..header + 24].try_into().unwrap());
    let entry = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
    let offset = entry.checked_sub(address).ok_or("entry precedes text")?;
    if !offset.is_multiple_of(8) || offset >= text.len() as u64 || !text.len().is_multiple_of(8) {
        return Err("invalid text size or entry offset".into());
    }

    let (words, _) = bytes[text].as_chunks::<8>();
    let aliases = if share {
        shared_tails(words)
    } else {
        HashMap::new()
    };
    let mut positions = vec![None; words.len()];
    let mut output = Vec::with_capacity(words.len());
    let mut pc = 0;
    while pc < words.len() {
        if aliases.contains_key(&pc) {
            pc += 1;
            continue;
        }
        positions[pc] = Some(output.len());
        let mut word = words[pc];
        match word[0] {
            CALLX if gates.is_none() => {
                return Err("--short-loads cannot relocate indirect calls".into())
            }
            WIDE => {
                let high = words.get(pc + 1).ok_or("truncated LDDW")?;
                if word[1] > 9 || word[2..4] != [0; 2] || high[..4] != [0; 4] {
                    return Err("noncanonical LDDW".into());
                }
                let low = i32::from_le_bytes(word[4..].try_into().unwrap());
                if high[4..] == (low >> 31).to_le_bytes() {
                    if single_stack_store(&words[pc + 2..], word[1]) {
                        // Leave the absorbed store without a position. A
                        // branch, call or entry there must reject the copy.
                        let store = words[pc + 2];
                        word[..4].copy_from_slice(&[0x7a, 10, store[2], store[3]]);
                        pc += 1;
                    } else {
                        word[0] = MOVE;
                    }
                } else {
                    output.push(word);
                    word = *high;
                }
                pc += 1;
            }
            _ => {}
        }
        output.push(word);
        pc += 1;
    }

    for (&pc, &original) in &aliases {
        positions[pc] = positions[original];
    }
    // Positions exist only for instruction starts. Both kinds of relative
    // displacement are measured in slots from the instruction that follows.
    let relocate = |old: usize| {
        positions
            .get(old)
            .copied()
            .flatten()
            .ok_or("target outside text or inside a rewritten instruction")
    };
    let new_entry = address
        .checked_add(relocate((offset / 8) as usize)? as u64 * 8)
        .ok_or("entry address overflow")?;
    for (pc, &position) in positions.iter().enumerate() {
        if aliases.contains_key(&pc) {
            continue;
        }
        let Some(at) = position else { continue };
        let displacement = |delta: i32| -> Result<i32, String> {
            let old = (pc + 1)
                .checked_add_signed(delta as isize)
                .ok_or("target precedes text")?;
            let new = relocate(old)?;
            i32::try_from(new as i64 - (at as i64 + 1))
                .map_err(|_| "call displacement overflow".into())
        };
        let word = &mut output[at];
        match word[0] {
            EXIT | CALLX => {}
            CALL => match word[1] >> 4 {
                0 => {} // syscall hash
                1 => {
                    let delta = i32::from_le_bytes(word[4..].try_into().unwrap());
                    word[4..].copy_from_slice(&displacement(delta)?.to_le_bytes());
                }
                _ => return Err("unknown sBPF v3 call mode".into()),
            },
            // JMP64 and JMP32, including JA. CALL, CALLX and EXIT are
            // handled above and never have a branch offset.
            op if matches!(op & 7, 5 | 6) => {
                let delta = i16::from_le_bytes([word[2], word[3]]);
                let short = i16::try_from(displacement(i32::from(delta))?)
                    .map_err(|_| "branch displacement overflow")?;
                word[2..4].copy_from_slice(&short.to_le_bytes());
            }
            _ => {}
        }
    }
    if let Some(gates) = gates {
        gates.fix(&positions, &mut output)?;
    }
    let size = (output.len() * 8) as u64;
    bytes[24..32].copy_from_slice(&new_entry.to_le_bytes());
    bytes[header + 32..header + 40].copy_from_slice(&size.to_le_bytes());
    bytes[header + 40..header + 48].copy_from_slice(&size.to_le_bytes());
    bytes.truncate(start);
    bytes.extend_from_slice(output.as_flattened());
    Ok(())
}

/// An unconditional branch to an exit returns with the same registers.
/// Walk backwards from plain exits so branch chains fold in one pass and
/// cycles have no reachable exit. Calls and conditional branches stay intact.
fn fold_return_branches(code: &mut [u8]) -> Result<(), String> {
    const EXIT: [u8; 8] = [0x95, 0, 0, 0, 0, 0, 0, 0];
    if !code.len().is_multiple_of(8) {
        return Err("partial instruction in executable segment".into());
    }
    let slots = code.len() / 8;
    let mut branches = HashMap::<usize, Vec<usize>>::new();
    let mut exits = Vec::new();
    let mut pc = 0;
    while pc < slots {
        let word = &code[pc * 8..pc * 8 + 8];
        if word == EXIT {
            exits.push(pc);
        } else if word[0] == 0x05 && word[1] == 0 && word[4..] == [0; 4] {
            let offset = i16::from_le_bytes([word[2], word[3]]);
            let target = (pc + 1)
                .checked_add_signed(isize::from(offset))
                .filter(|target| *target < slots)
                .ok_or("unconditional branch outside executable segment")?;
            branches.entry(target).or_default().push(pc);
        } else if word[0] == 0x18 {
            // The high half of an LDDW immediate is data.
            pc += 1;
            if pc == slots {
                return Err("truncated wide instruction in executable segment".into());
            }
        }
        pc += 1;
    }
    while let Some(target) = exits.pop() {
        if let Some(sources) = branches.remove(&target) {
            for pc in sources {
                code[pc * 8..pc * 8 + 8].copy_from_slice(&EXIT);
                exits.push(pc);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: PackOptions = PackOptions {
        compact_headers: false,
        fold_returns: false,
        short_loads: false,
        gate_calls: false,
        share_tails: false,
    };
    const FOLD: PackOptions = PackOptions {
        compact_headers: false,
        fold_returns: true,
        ..PLAIN
    };

    fn text_only_program() -> Vec<u8> {
        let mut elf = vec![0; 136];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..18].copy_from_slice(&3u16.to_le_bytes());
        elf[18..20].copy_from_slice(&EM_BPF.to_le_bytes());
        elf[20] = 1;
        let address = 1u64 << 32;
        elf[24..32].copy_from_slice(&address.to_le_bytes());
        elf[32] = 64;
        elf[48] = 3;
        elf[52] = 64;
        elf[54] = 56;
        elf[56] = 1;
        elf[64] = PT_LOAD as u8;
        elf[68] = PF_X as u8;
        elf[72] = 120;
        elf[80..88].copy_from_slice(&address.to_le_bytes());
        elf[88..96].copy_from_slice(&address.to_le_bytes());
        elf[96] = 16;
        elf[104] = 16;
        elf[112] = 8;
        elf[120] = 0xb7;
        elf[128] = 0x95;
        elf
    }

    #[test]
    fn strips_only_metadata_and_can_pack_its_own_output() {
        let original = text_only_program();
        let mut elf = original.clone();
        elf.extend_from_slice(b"file-only metadata");
        compact(&mut elf, PLAIN).unwrap();
        assert_eq!(elf, original);
        compact(&mut elf, PLAIN).unwrap();
        assert_eq!(elf, original);
    }

    #[test]
    fn deployment_copies_rewrite_code_only_when_requested() {
        let mut original = text_only_program();
        original[120] = 0x05; // JA +0 to the following exit.
        let mut plain = original.clone();
        compact(&mut plain, PLAIN).unwrap();
        assert_eq!(plain, original);
        let mut folded = original.clone();
        compact(&mut folded, FOLD).unwrap();
        original[120] = 0x95;
        assert_eq!(folded, original);
    }

    #[test]
    fn refuses_older_programs_and_release_records_outside_the_image() {
        let mut elf = text_only_program();
        elf[48] = 2;
        assert!(compact(&mut elf, PLAIN).unwrap_err().contains("sBPF v3"));
        elf[48] = 3;
        elf.extend_from_slice(&RELEASE_BINDING_MAGIC);
        assert!(compact(&mut elf, PLAIN)
            .unwrap_err()
            .contains("release binding"));
    }

    #[test]
    fn removes_only_trailing_zero_headers_and_preserves_the_loaded_image() {
        let expected = text_only_program();
        let mut input = expected.clone();
        input.splice(120..120, [0u8; 112]);
        input[56] = 3;
        input[72..80].copy_from_slice(&232u64.to_le_bytes());
        let options = PackOptions {
            compact_headers: true,
            ..PLAIN
        };
        let mut untouched = input.clone();
        compact(&mut untouched, PLAIN).unwrap();
        assert_eq!(untouched, input);
        let mut canonical = input.clone();
        compact(&mut canonical, options).unwrap();
        assert_eq!(canonical, expected);
        compact(&mut canonical, options).unwrap();
        assert_eq!(canonical, expected);

        // A PT_NULL carrying producer metadata must survive with its index.
        input[120 + 48] = 8;
        compact(&mut input, options).unwrap();
        assert_eq!(input[56], 2);
        assert_eq!(input[120 + 48], 8);
        assert_eq!(input[72..80], 176u64.to_le_bytes());
        assert_eq!(input[176..], expected[120..]);
    }

    #[test]
    fn folds_only_unconditional_paths_to_an_exit() {
        let exit = [0x95, 0, 0, 0, 0, 0, 0, 0];
        let jump = |offset: i16| {
            let [lo, hi] = offset.to_le_bytes();
            [0x05, 0, lo, hi, 0, 0, 0, 0]
        };
        let words = [
            jump(2),
            jump(0),
            jump(-2),
            jump(1),
            [0x15, 0, 0, 0, 0, 0, 0, 0],
            exit,
            [0x85, 0, 0, 0, 0, 0, 0, 0],
            [0x18, 0, 0, 0, 0, 0, 0, 0],
            jump(-4),
            jump(-5),
            jump(-5),
        ];
        let mut expected = words;
        for pc in [0, 3, 9] {
            expected[pc] = exit;
        }
        let mut code = words.concat();
        fold_return_branches(&mut code).unwrap();
        assert_eq!(code, expected.concat());
        fold_return_branches(&mut code).unwrap();
        assert_eq!(code, expected.concat());
        for mut bad in [
            vec![0; 7],
            vec![0x18; 8],
            jump(-2).to_vec(),
            jump(2).to_vec(),
        ] {
            assert!(fold_return_branches(&mut bad).is_err());
        }
    }
    const SHORT: PackOptions = PackOptions {
        short_loads: true,
        ..PLAIN
    };

    fn with_text(words: &[[u8; 8]], entry: usize) -> Vec<u8> {
        let mut elf = text_only_program();
        elf.truncate(120);
        let size = (words.len() * 8) as u64;
        elf[96..104].copy_from_slice(&size.to_le_bytes());
        elf[104..112].copy_from_slice(&size.to_le_bytes());
        elf[24..32].copy_from_slice(&((1u64 << 32) + entry as u64 * 8).to_le_bytes());
        elf.extend_from_slice(words.as_flattened());
        elf
    }

    #[test]
    fn relocates_calls_branches_and_entry_across_signed_loads() {
        let words = [
            [0x85, 0x10, 0, 0, 4, 0, 0, 0], // call 5
            [0x18, 1, 0, 0, 255, 255, 255, 127],
            [0; 8],
            [0x16, 1, 3, 0, 0, 0, 0, 0], // jeq32 to 7
            [0x95, 0, 0, 0, 0, 0, 0, 0],
            [0x18, 0, 0, 0, 0, 0, 0, 128],
            [0, 0, 0, 0, 255, 255, 255, 255],
            [0x85, 0, 0, 0, 3, 0, 0, 0],            // syscall
            [0x55, 1, 248, 255, 0, 0, 0, 0],        // jne to 1
            [0x85, 0x10, 0, 0, 251, 255, 255, 255], // call 5
            [0x95, 0, 0, 0, 0, 0, 0, 0],
        ];
        let mut elf = with_text(&words, 5);
        compact(&mut elf, SHORT).unwrap();
        let expected = with_text(
            &[
                [0x85, 0x10, 0, 0, 3, 0, 0, 0],
                [0xb7, 1, 0, 0, 255, 255, 255, 127],
                [0x16, 1, 2, 0, 0, 0, 0, 0],
                words[4],
                [0xb7, 0, 0, 0, 0, 0, 0, 128],
                words[7],
                [0x55, 1, 250, 255, 0, 0, 0, 0],
                [0x85, 0x10, 0, 0, 252, 255, 255, 255],
                words[10],
            ],
            4,
        );
        assert_eq!(elf, expected);
        compact(&mut elf, SHORT).unwrap();
        assert_eq!(elf, expected);
    }

    #[test]
    fn keeps_values_that_do_not_sign_extend() {
        let mut elf = with_text(
            &[
                [0x18, 1, 0, 0, 0, 0, 0, 128],
                [0; 8], // i32::MAX + 1
                [0x18, 1, 0, 0, 255, 255, 255, 127],
                [0, 0, 0, 0, 255, 255, 255, 255], // i32::MIN - 1
                [0x95, 0, 0, 0, 0, 0, 0, 0],
            ],
            0,
        );
        let original = elf.clone();
        compact(&mut elf, SHORT).unwrap();
        assert_eq!(elf, original);
    }

    #[test]
    fn refuses_unresolved_text_references_and_malformed_loads() {
        let wide = [0x18, 1, 0, 0, 1, 0, 0, 0];
        let end = [0x95, 0, 0, 0, 0, 0, 0, 0];
        for mut elf in [
            with_text(&[wide], 0),
            with_text(&[wide, end], 0),
            with_text(&[wide, [0; 8], end], 1),
            with_text(&[[0x05, 0, 1, 0, 0, 0, 0, 0], wide, [0; 8], end], 0),
            with_text(&[[0x85, 16, 0, 0, 1, 0, 0, 0], wide, [0; 8], end], 0),
            with_text(&[[0x85, 16, 0, 0, 4, 0, 0, 0], end], 0),
            with_text(&[[0x8d, 1, 0, 0, 0, 0, 0, 0], end], 0),
            with_text(&[[0x85, 32, 0, 0, 0, 0, 0, 0], end], 0),
        ] {
            assert!(compact(&mut elf, SHORT).is_err());
        }
    }

    #[test]
    fn folds_a_single_stack_use_only_before_a_proven_overwrite() {
        let load = [0x18, 2, 0, 0, 42, 0, 0, 0];
        let store = [0x7b, 0x2a, 248, 255, 0, 0, 0, 0];
        let overwrite = [0xbf, 0xa2, 0, 0, 0, 0, 0, 0];
        let end = [0x95, 0, 0, 0, 0, 0, 0, 0];
        let mut program = with_text(&[load, [0; 8], store, overwrite, end], 0);
        compact(&mut program, SHORT).unwrap();
        assert_eq!(
            program,
            with_text(&[[0x7a, 10, 248, 255, 42, 0, 0, 0], overwrite, end], 0)
        );

        for use_before_move in [
            [0xbf, 0x22, 0, 0, 0, 0, 0, 0],
            [0xbf, 0x23, 0, 0, 0, 0, 0, 0],
            [0x07, 2, 0, 0, 1, 0, 0, 0],
            [0x05, 0, 1, 0, 0, 0, 0, 0],
            [0x85, 0, 0, 0, 0, 0, 0, 0],
            store,
        ] {
            let mut image = with_text(&[load, [0; 8], store, use_before_move, overwrite, end], 0);
            compact(&mut image, SHORT).unwrap();
            let mut short = load;
            short[0] = 0xb7;
            assert_eq!(
                image,
                with_text(&[short, store, use_before_move, overwrite, end], 0)
            );
        }

        let mut entered = with_text(&[load, [0; 8], store, overwrite, end], 2);
        assert!(compact(&mut entered, SHORT).is_err());
        let mut jumped = with_text(
            &[
                [0x05, 0, 2, 0, 0, 0, 0, 0],
                load,
                [0; 8],
                store,
                overwrite,
                end,
            ],
            0,
        );
        assert!(compact(&mut jumped, SHORT).is_err());
    }

    #[test]
    fn indirect_mode_needs_the_linker_records() {
        for options in [
            PackOptions {
                gate_calls: true,
                ..PLAIN
            },
            PackOptions {
                gate_calls: true,
                ..SHORT
            },
            PackOptions {
                share_tails: true,
                ..PLAIN
            },
        ] {
            assert!(compact(&mut text_only_program(), options).is_err());
        }
    }

    #[test]
    fn redirects_both_edges_of_a_shared_return() {
        let m = [0xb7, 1, 0, 0, 6, 0, 0, 0];
        let exit = [0x95, 0, 0, 0, 0, 0, 0, 0];
        let words = [
            [0x15, 1, 4, 0, 0, 0, 0, 0], // conditional to second move
            [0x05, 0, 4, 0, 0, 0, 0, 0], // jump to second jump
            m,
            [5, 0, 3, 0, 0, 0, 0, 0],
            exit,
            m,
            [5, 0, 2, 0, 0, 0, 0, 0],
            [0x85, 0x10, 0, 0, 3, 0, 0, 0],
            exit,
            [0x85, 0x10, 0, 0, 1, 0, 0, 0],
            exit,
            exit,
        ];
        let mut elf = with_text(&words, 0);
        compact(
            &mut elf,
            PackOptions {
                share_tails: true,
                ..SHORT
            },
        )
        .unwrap();
        let code = elf[120..].as_chunks::<8>().0;
        assert_eq!(code.len(), words.len() - 2);
        assert_eq!((code[0][2], code[1][2], code[3][2]), (1, 1, 1));
        for (i, byte, n) in [(4, 0, 0xbf), (5, 4, 7), (9, 4, 0), (9, 1, 0), (10, 0, 0xbf)] {
            let mut different = words;
            different[i][byte] = n;
            assert!(shared_tails(&different).is_empty());
        }
    }
}
