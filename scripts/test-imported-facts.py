"""Check the interface import from a separate crate, including manifest-only edits."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
SOURCE = """
use hopper::prelude::*;
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Limits {
    pub low: WireU32,
    pub high: Upper,
}
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Upper {
    pub r#type: [WireI16; 2],
}
hopper::declare_program!(external, "interface.json", facts { RULE: [Limits] });
"""


def main():
    TARGET.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=TARGET) as work:
        project = Path(work)
        (project / "src").mkdir()
        cargo = f'''[workspace]
[package]
name = "external-fact-import-test"
version = "0.0.0"
edition = "2021"
[dependencies]
hopper = {{ package = "hopper-lang", path = "{ROOT.as_posix()}", default-features = false, features = ["proc-macros"] }}
'''
        (project / "Cargo.toml").write_text(cargo, encoding="utf-8")
        shutil.copyfile(ROOT / "Cargo.lock", project / "Cargo.lock")
        source = project / "src/lib.rs"
        source.write_text(SOURCE, encoding="utf-8")
        env = dict(os.environ)
        env.setdefault("CARGO_TARGET_DIR", str(TARGET / "import-regression"))

        def check(layout, diagnostic=None):
            step = dict(program=[1] * 32, discriminator=[7], bodySize=8, roles=[])
            if layout is not None:
                step["bodyLayout"] = {"fields": layout}
            (project / "interface.json").write_text(json.dumps({
                "instructions": [], "accountFacts": {"RULE": [step]}}), encoding="utf-8")
            run = subprocess.run(["cargo", "check", "--offline"], cwd=project, env=env,
                                 capture_output=True, text=True)
            if diagnostic is None:
                assert run.returncode == 0, run.stderr
            else:
                assert run.returncode != 0 and diagnostic in run.stderr, run.stderr

        low = {"name": "low", "type": "u32"}
        def upper(element, length):
            return {"fields": [{"name": "type", "type": {"array": element, "len": length}}]}

        high = {"name": "high", "type": upper("i16", 2)}
        mismatch = "imported account fact fields differ from the manifest"
        check([low, high])
        check([high, low], mismatch)
        check([low, dict(high, name="ceiling")], mismatch)
        check([low, dict(high, type=upper("u16", 2))], mismatch)
        check([low, dict(high, type=upper("i8", 4))], mismatch)
        check([low, dict(high, type={"array": "i16", "len": 2})], mismatch)
        check([low, high])
        check(None)
        source.write_text(SOURCE.replace("RULE: [Limits]", "RULE"), encoding="utf-8")
        check(None, "wire layout unavailable")
        check([low, high])
    print("Verified manifest-only rebuilds, field binding, signed arrays and legacy imports.")


if __name__ == "__main__":
    main()
