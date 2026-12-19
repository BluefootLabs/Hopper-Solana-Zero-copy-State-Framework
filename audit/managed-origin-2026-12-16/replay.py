"""Compare the three managed declarations and two migration paths in a disposable copy."""
import argparse
import json
import os
from pathlib import Path
import re
import runpy
import subprocess

HERE = Path(__file__).resolve().parent
AUDIT = HERE.parent
helpers = runpy.run_path(str(AUDIT / "layout-lock-2026-12-16/replay.py"))
driver = helpers["DRIVER"]
measure = runpy.run_path(str(AUDIT / "framework-baseline-2026-12-11/measure.py"))
fixture = helpers["fixture"]
IMPORT = "use hopper::managed::{account, Accounts};"


def managed(text):
    text = text.replace("use hopper::prelude::*;", "use hopper::prelude::*;\n" + IMPORT)
    text = text.replace('#[account(tag0, discriminator = 1, bind = b"counter")]',
                        'pub const SEED: &[u8] = b"counter";\n#[account(discriminator = 1)]')
    return text.replace("Counter::BOUND_SEED", "SEED").replace("account(tag0, seeds", "account(seeds")


def first_words(manifests):
    words = {}
    for case, manifest in manifests.items():
        for row in manifest["layouts"]:
            if row["name"] == "ProposalWide":
                continue
            role = row["name"].lower()
            word = role.encode() + bytes.fromhex(row["layoutId"])
            # A field seed (treasury.proposal_nonce) has no static client recipe.
            # Check the bound constant against the declaration in the SBF build below.
            if role != "proposal":
                assert any(entry["pda"]["seeds"][0].get("bytes") == list(word)
                           for entry in manifest["addressRecipes"]["entries"]), (case, role)
            words[role] = word
    return words


def populate(path, words):
    text = path.read_text(encoding="utf-8")
    for role, word in words.items():
        text = text.replace(f'b"{role}"', "&" + str(list(word)))
    path.write_text(text, encoding="utf-8")


def build(case, folder):
    driver["build_fixture"](fixture(case) / "Cargo.toml", folder)
    elf = folder / (case + "_hopper.so")
    return elf, {"bytes": elf.stat().st_size, "sha256": helpers["sha"](elf.read_bytes())}


def replay(out, checkout):
    assert driver["run"](["git", "rev-parse", "HEAD"], cwd=checkout).strip() == "565bfc4e43bc8714601a31ea748a5f4c18e58ca9"
    assert not driver["run"](["git", "status", "--porcelain"], cwd=checkout).strip()
    helpers["copy_sources"](out / "sources")
    os.chdir(out / "sources")
    driver["check_lock"](Path("Cargo.lock"))
    report = {"tools": driver["tool_versions"](), "fixtures": {}, "migration": {}}
    sources = {}
    for case, names in helpers["LAYOUTS"].items():
        path = fixture(case) / "src/lib.rs"
        sources[case] = managed(path.read_text(encoding="utf-8"))
        path.write_text(sources[case] + "\n#[cfg(test)]\n" +
                        f"hopper::program_manifest! {{ program = {case}_program, layouts = [{names}] }}\n",
                        encoding="utf-8")
    live = helpers["export"](*sources)
    words = first_words(live)
    report["firstSeeds"] = {k: v.hex() for k, v in words.items()}
    print(report["firstSeeds"], flush=True)
    observer = driver["prepare_observer"](checkout, out / "observer")
    populate(observer.parent / "src/main.rs", {k: v for k, v in words.items() if k != "counter"})
    driver["run"](["cargo", "build", "--locked", "--manifest-path", str(observer)],
                  env=dict(os.environ, CARGO_TARGET_DIR=str(driver["target_dir"]())))
    exe = driver["target_dir"]() / "debug" / ("peer-observer.exe" if os.name == "nt" else "peer-observer")
    for case, source in sources.items():
        # The same lock used by the hot path must accept the generated PDA recipe.
        helpers["write_json"](fixture(case) / "live.json", live[case])
        locked = source.replace('program(profile = "tiny")', 'program(profile = "tiny", layout_lock = "live.json")')
        assert source != locked
        if case == "treasury":
            locked += ("\nconst _: () = assert!(hopper::__runtime::layout::seed_part_is_fixed("
                       "<Proposal as hopper::__runtime::LayoutContract>::SEED_PARTS, 0, &"
                       + str(list(words["proposal"])) + "));\n")
        (fixture(case) / "src/lib.rs").write_text(locked, encoding="utf-8")
        elf, row = build(case, out / case)
        env = dict(os.environ, OBSERVER_COUNTER_SEED=words["counter"].hex())
        run = subprocess.run([exe, "--so", elf, *measure["arguments"](case, "hopper", 0)],
                             capture_output=True, text=True, env=env)
        if run.returncode:
            raise RuntimeError(run.stderr)
        row["instructions"] = json.loads(run.stdout)["instructions"]
        assert row["instructions"] and all(item["ok"] for item in row["instructions"])
        row["layouts"] = {k: {"bytes": int(size), "minimumLamports": int(rent)}
                          for k, size, rent in re.findall(r"LAYOUT (\w+) (\d+) (\d+)", run.stderr)}
        assert len(row["layouts"]) == (3 if case == "treasury" else 1)
        report["fixtures"][case] = row
        print(case, row, flush=True)
        helpers["write_json"](out / "report.json", report)
    old = AUDIT / "signer-tail-2026-12-16"
    test = Path("bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs")
    populate(test, {"vault": words["vault"]})
    with test.open("a", encoding="utf-8") as dest:
        dest.write("\n" + (old / "lifecycle.rs").read_text(encoding="utf-8"))
    source = (old / "vault.rs").read_text(encoding="utf-8").replace(
        "hopper::nostd_runtime!();", IMPORT + "\nhopper::nostd_runtime!();")
    prefix = "#[account(tag0, seeds = [SEED, authority: Address], any_bump)]"
    source = source.replace(prefix, prefix.replace("tag0, ", ""), 1)
    source = source.replace(prefix, prefix.replace("account(", "hopper::account(").replace("[SEED,", "[Vault::BOUND_SEED,"))
    for name in ("staged", "direct"):
        if name == "direct":
            pair = ("First::adopt(a, s, ctx.program_id(), bump)?;\n"
                    "        Second::migrate_from::<Vault, 1>(a, s, ctx.program_id(), extend)")
            assert source.count(pair) == 2
            source = source.replace(pair, "Second::migrate_from_origin::<Vault>(a, s, ctx.program_id(), bump, extend)")
            source = source.replace("type First = SignerTail<Vault, 49, 1>;", "")
        (fixture("vault") / "src/lib.rs").write_text(source, encoding="utf-8")
        elf, row = build("vault", out / name)
        output = driver["run"]([
            "cargo", "test", "--locked", "-p", "hopper-framework-verifier", "--features", "header0",
            "--test", "vault_fixture_sbf", "signed_upgrade_lifecycle", "--", "--ignored", "--nocapture"
        ], env=dict(os.environ, HOPPER_VAULT_FIXTURE_SBF=str(out / "vault/vault_hopper.so"),
                    HOPPER_PROBE_SBF=str(elf)))
        record, = re.findall(r"signer tail (\{.*\})", output)
        row["vm"] = json.loads(record)
        report["migration"][name] = row
        print(name, row, flush=True)
        helpers["write_json"](out / "report.json", report)

    inspect(out, report)
    controls(out)


def controls(out):
    """Exercise refusal diagnostics only in this run's disposable source tree."""
    assert Path.cwd() == (out / "sources").resolve()
    failures = {}
    counter = fixture("counter") / "src/lib.rs"
    vault = fixture("vault") / "src/lib.rs"
    plain = (helpers["ROOT"] / vault).read_text(encoding="utf-8")
    vault_code = managed(plain).replace('program(profile = "tiny")',
                                      'program(profile = "tiny", layout_lock = "ordinary.json")')
    pin = json.loads(Path("tests/fixtures/layout-lock.json").read_text(encoding="utf-8"))
    pin["layouts"] = [row for row in pin["layouts"] if row["name"] == "Vault"]
    assert len(pin["layouts"]) == 1
    helpers["write_json"](fixture("vault") / "ordinary.json", pin)
    counter_code = managed((helpers["ROOT"] / counter).read_text(encoding="utf-8")).replace(
        "#[account(seeds = [SEED, authority], bump = stored)]", "")
    for case, source, path, message in [
        ("vault", vault_code, vault, "layout_lock: `Vault` changed or is absent"),
        ("counter", counter_code, counter, "`Counter` stores no tag. Start `counter`'s seeds with a constant word"),
    ]:
        previous = path.read_bytes()
        try:
            path.write_text(source, encoding="utf-8")
            result = subprocess.run(["cargo", "test", "--locked", "--lib", "-p", case + "-hopper", "--no-run"],
                                    text=True, capture_output=True, encoding="utf-8", errors="replace")
            if not result.returncode or message not in result.stderr:
                raise AssertionError(result.stderr[-1800:])
            failures[case] = message
            print(case, message)
        finally:
            path.write_bytes(previous)
    helpers["write_json"](out / "diagnostics.json", failures)


def inspect(out, report):
    (fixture("vault") / "src/lib.rs").write_text((HERE / "inspect.rs").read_text(encoding="utf-8"), encoding="utf-8")
    elf, row = build("vault", out / "inspection")
    test = Path("bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs")
    with test.open("a", encoding="utf-8") as dest:
        dest.write("\n" + (HERE / "check.rs").read_text(encoding="utf-8"))
    output = driver["run"]([
        "cargo", "test", "--locked", "-p", "hopper-framework-verifier", "--features", "header0",
        "--test", "vault_fixture_sbf", "inspect_origin", "--", "--ignored", "--nocapture"
    ], env=dict(os.environ, HOPPER_VAULT_FIXTURE_SBF=str(out / "vault/vault_hopper.so"),
                HOPPER_PROBE_SBF=str(elf)))
    record, = re.findall(r"inspection (\{.*\})", output)
    row["vm"] = json.loads(record)
    report["inspection"] = row
    print("inspection", row, flush=True)
    helpers["write_json"](out / "report.json", report)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--peer-checkout", required=True, type=Path)
    args = parser.parse_args()
    replay(args.out.resolve(), args.peer_checkout.resolve())
