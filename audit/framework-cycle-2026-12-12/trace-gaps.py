"""Trace the four trailing instructions using the same ELF hashes and inputs as the scorecard."""

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def one_trace(folder, image_hash, program_id):
    roots = [p for p in folder.glob("*.program_id") if p.read_text() == program_id]
    assert len(roots) == 1, folder
    base = roots[0]
    assert base.with_suffix(".exec.sha256").read_text() == image_hash
    program = base.with_suffix(".insns")
    registers = base.with_suffix(".regs")
    steps = []
    for line in base.with_suffix(".trace").read_text().splitlines():
        match = re.search(r"\]\s+(\d+):\s+(.+)$", line)
        assert match, line
        steps.append([int(match[1]), match[2]])
    assert len(steps) * 8 == program.stat().st_size
    assert len(steps) * 12 * 8 == registers.stat().st_size
    return {
        "steps": len(steps),
        "mnemonics": dict(sorted(Counter(op.split()[0] for _, op in steps).items())),
        "instructionBytesSha256": digest(program),
        "execution": steps,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("observer", type=Path)
    parser.add_argument("release_grid", type=Path)
    parser.add_argument("quasar_master", type=Path)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    prior = Path(__file__).resolve().parents[1] / "framework-cycle-2026-12-11"
    releases = {(x["case"], x["framework"]): x for x in read(prior / "flows.json")}
    branches = {x["case"]: x for x in read(prior / "branch-flows.json") if x["peer"] == "Quasar master"}
    cases = [
        ("hello", "hopper", {"hello": "00"}),
        ("hello", "pinocchio", {"hello": ""}),
        ("counter", "hopper", {"increment": "01"}),
        ("counter", "quasar-master", {"increment": "01"}),
        ("treasury", "hopper", {"set_paused": "0201", "deposit": "0340420f0000000000"}),
        ("treasury", "quasar-master", {"set_paused": "0201"}),
        ("treasury", "quasar", {"deposit": "0340420f0000000000"}),
    ]
    record = []
    for case, peer, selected in cases:
        master = peer == "quasar-master"
        framework = "quasar" if master else peer
        control = releases[case, framework]
        reference = branches[case] if master else control
        image = (args.quasar_master / case if master else args.release_grid / case / peer) / f"{case}_{framework}.so"
        elf_hash = digest(image)
        assert elf_hash == (reference["elfSha256"] if master else reference["sha256"])
        workspace = (args.scratch / case / peer).resolve()
        workspace.mkdir(parents=True, exist_ok=False)
        env = dict(os.environ, SBF_TRACE_DIR=str(workspace), SBF_TRACE_DISASSEMBLE="1")
        cmd = [str(args.observer.resolve()), "--so", str(image.resolve()), *control["args"]]
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env, check=True)
        consumed = json.loads(proc.stdout)["instructions"]
        assert [(r["name"],r["compute_units"],r["ok"]) for r in consumed] == [
            (r["name"],r["compute_units"],True) for r in reference["instructions"]]
        for name, wire in selected.items():
            meter = next(r["compute_units"] for r in consumed if r["name"] == name)
            matches = [p for p in sorted(workspace.iterdir()) if p.is_dir()
                       and (p / "instruction.bin").read_bytes().hex() == wire
                       and int((p / "meter.txt").read_text()) == meter]
            assert len(matches) == 1, (case,peer,name,wire,meter,matches)
            trace = one_trace(matches[0], elf_hash, cmd[cmd.index("--program-id")+1])
            record.append(dict(workload=case, framework=peer, instruction=name, dataHex=wire,
                               computeUnits=meter, elfSha256=elf_hash, **trace))
    args.output.write_text(json.dumps(dict(mollusk="0.14.0", observerSha256=digest(args.observer),
                                           traces=record),indent=2)+"\n",encoding="utf-8")
    for row in record:
        print(row["workload"], row["instruction"], row["framework"], row["computeUnits"], row["steps"])


if __name__ == "__main__":
    main()
