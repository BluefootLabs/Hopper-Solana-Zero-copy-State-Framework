"""Create a funded vault, change its layout twice and deposit again at the same PDA."""
import argparse
import json
import os
from pathlib import Path
import re
import runpy
import shutil

HERE = Path(__file__).resolve().parent
helpers = runpy.run_path(str(HERE.parent / "layout-lock-2026-12-16/replay.py"))
driver = helpers["DRIVER"]


def main(out, generated, lifecycle):
    helpers["copy_sources"](out / "sources")
    os.chdir(out / "sources")
    tools = driver["tool_versions"]()
    driver["check_lock"](Path("Cargo.lock"))
    folder = helpers["fixture"]("vault")
    src = HERE / ("generated.rs" if generated else "probe.rs")
    images = {}
    if lifecycle:
        src = HERE / "vault.rs"
    for name in (("original", "probe") if lifecycle else ("original", "probe", "renamed")):
        if name == "probe":
            shutil.copyfile(src, folder / "src/lib.rs")
        if name == "renamed":
            source = folder / "src/lib.rs"
            text = source.read_text(encoding="utf-8")
            source.write_text(text.replace("pub deposits: u64", "pub rewards: u64", 1)
                              .replace("deposits: v.deposits,", "deposits: v.rewards,"), encoding="utf-8")
        driver["build_fixture"](folder / "Cargo.toml", out / name)
        elf = (out / name / "vault_hopper.so").read_bytes()
        images[name] = {"bytes": len(elf), "sha256": helpers["sha"](elf)}
        print(name, images[name], flush=True)
    pinned = json.loads((HERE.parent / "header-forms-2026-12-16/builds.json").read_text())
    assert images["original"]["sha256"] == next(
        row["sha256"] for row in pinned if row["case"] == "vault" and row["framework"] == "hopper")
    test = Path("bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs")
    with test.open("a", encoding="utf-8") as dest:
        dest.write("\n" + (HERE / ("lifecycle.rs" if lifecycle else "replay.rs")).read_text(encoding="utf-8"))
    output = driver["run"]([
        "cargo", "test", "--locked", "-p", "hopper-framework-verifier", "--features", "header0",
        "--test", "vault_fixture_sbf", "signed_upgrade", "--", "--ignored", "--nocapture"
    ], env=dict(os.environ, HOPPER_VAULT_FIXTURE_SBF=str(out / "original/vault_hopper.so"),
                HOPPER_PROBE_SBF=str(out / "probe/vault_hopper.so"),
                HOPPER_RENAMED_PROBE_SBF=str(out / "renamed/vault_hopper.so")))
    record, = re.findall(r"signer tail (\{.*\})", output)
    report = {"toolchain": tools, "images": images, "vm": json.loads(record)}
    helpers["write_json"](out / "replay.json", report)
    print(record)
    receipt = HERE / ("generated.json" if generated else "replay.json")
    if lifecycle:
        receipt = HERE / "lifecycle.json"
    if receipt.exists():
        assert report == json.loads(receipt.read_text(encoding="utf-8"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path, help="new output folder outside the checkout")
    parser.add_argument("--generated", action="store_true", help="use the program macro instead of the raw dispatcher")
    parser.add_argument("--lifecycle", action="store_true", help="test all four original selectors and the upgrade")
    args = parser.parse_args()
    main(args.out.resolve(), args.generated, args.lifecycle)
