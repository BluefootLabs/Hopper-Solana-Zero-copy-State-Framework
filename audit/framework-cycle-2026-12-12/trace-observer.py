"""Build the pinned Pina observer with Mollusk instruction tracing enabled."""

import argparse
from pathlib import Path
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pina", type=Path)
    parser.add_argument("scratch", type=Path)
    options = parser.parse_args()
    source = options.pina / "benchmarks/framework-comparison/verifier"
    scratch = options.scratch
    (scratch / "src").mkdir(parents=True, exist_ok=True)
    manifest = (source / "Cargo.toml").read_text(encoding="utf-8")
    dependency = 'mollusk-svm = { version = "0.14.0", default-features = false }'
    assert manifest.count(dependency) == 1
    manifest = manifest.replace(dependency, dependency[:-2] + ', features = ["register-tracing"] }')
    manifest = manifest.replace('name = "framework-verifier"', 'name = "framework-trace-verifier"')
    (scratch / "Cargo.toml").write_text(manifest, encoding="utf-8")
    # This lock retains Pina's dependency versions and adds hex for tracing.
    shutil.copyfile(Path(__file__).with_suffix(".lock"), scratch / "Cargo.lock")
    code = (source / "src/main.rs").read_text(encoding="utf-8")
    call = "mollusk.process_instruction(instruction, accounts)"
    assert code.count(call) == 1
    code = code.replace(call, """
    let outcome = mollusk.process_instruction(instruction, accounts);
    let root = std::path::PathBuf::from(std::env::var_os("SBF_TRACE_DIR").unwrap());
    static STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let step = STEP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = root.join(format!("{step:02}"));
    std::fs::create_dir(&folder).unwrap();
    for entry in std::fs::read_dir(&root).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::rename(entry.path(), folder.join(entry.file_name())).unwrap();
        }
    }
    std::fs::write(folder.join("instruction.bin"), &instruction.data).unwrap();
    std::fs::write(folder.join("meter.txt"), outcome.compute_units_consumed.to_string()).unwrap();
    outcome""")
    (scratch / "src/main.rs").write_text(code, encoding="utf-8")
    subprocess.run(["cargo", "build", "--release", "--locked", "--manifest-path", str(scratch / "Cargo.toml")], check=True)


if __name__ == "__main__":
    main()
