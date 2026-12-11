use std::fs;
use std::path::Path;
use std::process;

use hopper_schema::release_binding::{RELEASE_BINDING_MAGIC, RELEASE_BINDING_RECORD_LEN};
use object::elf::{EM_BPF, PF_X, PT_LOAD, PT_NULL};
use object::read::elf::{ElfFile64, FileHeader, ProgramHeader};
use object::LittleEndian;

use crate::sdk_dir::Staging;

const USAGE: &str = "Usage: hopper pack <built.so> <deployment.so>";

pub fn cmd_pack(args: &[String]) {
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}\nWrite a compact deployment copy of an sBPF v3 program to a new file.");
        return;
    }
    let [input, output] = args else {
        eprintln!("{USAGE}");
        process::exit(1);
    };
    match pack(Path::new(input), Path::new(output)) {
        Ok((before, after)) => println!("{output}: {after} bytes (saved {} bytes)", before - after),
        Err(err) => {
            eprintln!("hopper pack: {err}");
            process::exit(1);
        }
    }
}

fn pack(input: &Path, output: &Path) -> Result<(usize, usize), String> {
    let mut bytes = fs::read(input).map_err(|err| format!("{}: {err}", input.display()))?;
    let before = bytes.len();
    compact(&mut bytes)?;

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

fn compact(bytes: &mut Vec<u8>) -> Result<(), String> {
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
    let mut end = table_end;
    let mut has_code = false;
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
        end += data.len();
        has_code |= segment.p_flags(le) == PF_X && !data.is_empty();
    }
    if !has_code {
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
    bytes.truncate(end);
    // SIMD-0189 loads the program headers. Clear only the ELF64 section
    // table offset, entry size, count and string-table index.
    bytes[40..48].fill(0);
    bytes[58..64].fill(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        compact(&mut elf).unwrap();
        assert_eq!(elf, original);
        compact(&mut elf).unwrap();
        assert_eq!(elf, original);
    }

    #[test]
    fn refuses_older_programs_and_release_records_outside_the_image() {
        let mut elf = text_only_program();
        elf[48] = 2;
        assert!(compact(&mut elf).unwrap_err().contains("sBPF v3"));
        elf[48] = 3;
        elf.extend_from_slice(&RELEASE_BINDING_MAGIC);
        assert!(compact(&mut elf).unwrap_err().contains("release binding"));
    }
}
