"""Build the checked Pinocchio hellos and compare their wire behavior with Hopper."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("peer", "hopper", "upstream", "verifier", "contract-verifier", "selector-test", "scratch", "out"):
        parser.add_argument("--" + option, type=Path, required=True)
    args = parser.parse_args()
    evidence = json.loads(Path(__file__).with_name("results.json").read_bytes())
    upstream = args.peer / evidence["fixturePath"]
    assert digest(upstream / "Cargo.lock") == evidence["lockSha256"]
    assert digest(upstream / "src/lib.rs") == evidence["upstreamSourceSha256"]
    assert digest(args.hopper) == evidence["cases"]["hopper"]["sha256"]
    assert digest(args.upstream) == evidence["cases"]["pinocchio-upstream"]["sha256"]
    scratch = args.scratch.resolve()
    scratch.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, **evidence["profile"])
    env.update(CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=str(scratch / "build"))
    images = {"hopper": args.hopper, "pinocchio-upstream": args.upstream}
    source = Path(__file__).with_name("checked.rs").read_text(encoding="utf8")
    for kind in ("default", "bounded"):
        directory = scratch / kind
        (directory / "src").mkdir(parents=True, exist_ok=True)
        text = source
        if kind == "default":
            text = text.replace("program_entrypoint!(process_instruction, 2)", "program_entrypoint!(process_instruction)")
        (directory / "src/lib.rs").write_text(text, encoding="utf8")
        for filename in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(upstream / filename, directory / filename)
        subprocess.run(["cargo-build-sbf", "--tools-version", "v1.57", "--arch", "v3", "--lto", "--manifest-path",
                        directory / "Cargo.toml", "--sbf-out-dir", directory / "deploy", "--", "--locked"], env=env, check=True)
        images["pinocchio-checked-" + kind] = directory / "deploy/hello_pinocchio.so"

    rows = {}
    for name, elf in images.items():
        measured = subprocess.run([args.verifier, "--so", elf, *evidence["vmArguments"]], capture_output=True, text=True, check=True)
        result = json.loads(measured.stdout.strip().splitlines()[-1])
        assert result["instructions"] == evidence["cases"][name]["result"]["instructions"]
        assert digest(elf) == evidence["cases"][name]["sha256"]
        row = {"bytes": elf.stat().st_size, "sha256": digest(elf), "instructions": result["instructions"], "cases": []}
        rows[name] = row
        if name == "pinocchio-upstream":
            continue
        suite = subprocess.run([args.selector_test, "--ignored", "--exact",
                                "the_single_selector_accepts_trailing_data_and_preserves_refusal_order"],
                               env=dict(os.environ, HOPPER_HELLO_SBF=str(elf.resolve())), text=True, capture_output=True, check=True)
        assert "1 passed; 0 failed" in suite.stdout
        row["selectorSuitePassed"] = True
        for count in (1, 2, 3, 8):
            for data in ("", "01", "00", "00ff"):
                expected = ("InvalidInstructionData" if data in ("", "01") else
                            "Custom(45057)" if count > 1 else "success")
                command = [args.contract_verifier, "--so", elf, "--case", "hello", "--program-id",
                           result["program_id"], "--hello-accounts", str(count), "--hello-data", data, "--expect-log", "Hello, Solana!"]
                run = subprocess.run(command, capture_output=True, text=True)
                if expected == "success":
                    assert run.returncode == 0, run.stderr
                    successful = json.loads(run.stdout.strip().splitlines()[-1])
                    assert all(step["ok"] for step in successful["instructions"])
                else:
                    assert run.returncode != 0 and "hello failed: Failure(" + expected + ")" in run.stderr, run.stderr
                row["cases"].append({"accounts": count, "instructionHex": data, "result": expected})
    checked = [row["cases"] for row in rows.values() if row["cases"]]
    assert len(checked) == 3 and checked[0] == checked[1] == checked[2]
    report = {"comparisonVerifierSha256": digest(args.verifier), "contractVerifierSha256": digest(args.contract_verifier),
              "selectorTestSha256": digest(args.selector_test), "comparisonsPerCheckedImage": len(checked[0]), "programs": rows}
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
