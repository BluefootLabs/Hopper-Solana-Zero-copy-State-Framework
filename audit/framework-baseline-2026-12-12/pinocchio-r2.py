"""Build the upstream Pinocchio fixtures using its optional r2 entrypoint."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("peer", "verifier", "selector-test", "out"):
        parser.add_argument("--" + key, type=Path, required=True)
    args = parser.parse_args()
    audit = Path(__file__).resolve().parent.parent
    reference = audit / "framework-cycle-2026-12-12"
    baseline = json.loads((reference / "retained-rebuild.json").read_bytes())
    flows = json.loads((reference / baseline["flowsReference"]).read_bytes())
    commit = subprocess.check_output(["git", "-C", args.peer, "rev-parse", "HEAD"], text=True).strip()
    assert commit == baseline["peer_grid"]["fixture_commit"]
    assert not subprocess.check_output(["git", "-C", args.peer, "status", "--porcelain"]).strip()
    env = dict(os.environ, **baseline["release_profile"], CARGO_NET_OFFLINE="true")
    result = {"toolchain": baseline["toolchain"], "profile": baseline["release_profile"],
              "fixtureCommit": commit, "pinocchio": "0.12.0", "verifierSha256": digest(args.verifier),
              "selectorTestSha256": digest(args.selector_test), "rows": []}
    for kind in ("hello", "checked-hello", "counter", "vault", "treasury"):
        checked = kind == "checked-hello"
        case = "hello" if checked else kind
        peer = "hopper" if checked else "pinocchio"
        control = next(r for r in flows if r["case"] == case and r["framework"] == peer)
        src = args.peer / "benchmarks/framework-comparison/programs" / case / "pinocchio"
        out = (args.out / kind).resolve()
        out.mkdir(parents=True, exist_ok=True)
        shutil.copytree(src / "src", out / "src", dirs_exist_ok=True)
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(src / name, out / name)
        origin = reference / "hello-contract/checked.rs" if checked else src / "src/lib.rs"
        before = origin.read_text(encoding="utf8")
        call = "program_entrypoint!(process_instruction, 2)" if checked else "program_entrypoint!(process_instruction)"
        assert before.count(call) == 1
        after = before.replace(call, "program_entrypoint_with_r2!(process_instruction)")
        source = out / "src/lib.rs"
        source.write_text(after, encoding="utf8", newline="\n")
        proc = subprocess.run(["cargo-build-sbf", "--tools-version", "v1.57", "--arch", "v3", "--lto",
                               "--manifest-path", out / "Cargo.toml", "--sbf-out-dir", out, "--", "--locked"],
                              env=env, capture_output=True)
        log = proc.stdout + proc.stderr
        (out / "build.log").write_bytes(log)
        if proc.returncode or b"overflows the maximum allowed frame space" in log or any(
                b"Stack offset" in line and b"exceeded" in line for line in log.splitlines()):
            raise RuntimeError(log[-2000:])
        elf = out / f"{case}_pinocchio.so"
        vm = subprocess.run([args.verifier, "--so", elf, *control["args"]], text=True, capture_output=True, check=True)
        measured = json.loads(vm.stdout)
        layouts = {p[1]: {"bytes": int(p[2]), "minimumLamports": int(p[3])}
                   for p in (line.split() for line in vm.stderr.splitlines() if line.startswith("LAYOUT "))}
        assert layouts == control["layouts"] and measured["bytes"] == elf.stat().st_size
        steps = measured["instructions"]
        assert all(s["ok"] for s in steps) and [s["name"] for s in steps] == [s["name"] for s in control["instructions"]]
        if checked:
            probe = subprocess.run([args.selector_test, "--ignored", "--exact",
                                    "the_single_selector_accepts_trailing_data_and_preserves_refusal_order"],
                                   env=dict(env, HOPPER_HELLO_SBF=str(elf)), text=True, capture_output=True, check=True)
            assert "1 passed; 0 failed" in probe.stdout
        result["rows"].append(dict(case=kind, framework="pinocchio-r2", args=control["args"], layouts=layouts,
                                   instructions=steps, bytes=measured["bytes"], sha256=digest(elf),
                                   originalSourceSha256=digest(origin), sourceSha256=digest(source),
                                   lockSha256=digest(out / "Cargo.lock"), selectorSuitePassed=checked or None))
        print(kind, measured["bytes"], [s["compute_units"] for s in steps], flush=True)
    (args.out / "r2.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
