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
    "Usage: hopper pack [--compact-headers] [--fold-returns] <built.so> <deployment.so>";

#[derive(Clone, Copy, Default)]
struct PackOptions {
    compact_headers: bool,
    fold_returns: bool,
}

pub fn cmd_pack(args: &[String]) {
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}\nWrite a compact deployment copy of an sBPF v3 program to a new file.\n--compact-headers removes trailing empty ELF program headers.\n--fold-returns replaces unconditional branches ending at an exit with direct exits.");
        return;
    }
    let mut options = PackOptions::default();
    let mut paths = args;
    while let Some((flag, rest)) = paths.split_first() {
        match flag.as_str() {
            "--compact-headers" => options.compact_headers = true,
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
    if options.compact_headers && usize::from(header.e_phnum(le)) != segments.len() {
        return Err("unsupported extended sBPF program header count".into());
    }
    let mut end = table_end;
    let mut code = Vec::new();
    for segment in segments {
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
    for header in bytes[64..new_end].chunks_exact_mut(HEADER_BYTES) {
        if header[..4] == PT_LOAD.to_le_bytes() {
            // compact() checked every load's offset against table_end.
            let offset = u64::from_le_bytes(header[8..16].try_into().unwrap()) - saved as u64;
            header[8..16].copy_from_slice(&offset.to_le_bytes());
        }
    }
    bytes.drain(new_end..table_end);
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
    };
    const FOLD: PackOptions = PackOptions {
        compact_headers: false,
        fold_returns: true,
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
}
