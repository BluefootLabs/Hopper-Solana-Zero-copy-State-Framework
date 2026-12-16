"""Replay each default fixture and Pina feature build with the same verifier."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


IDS = {
    "hello": "DCF5KBmtQ9ryDC7mQezKLwuJHem6coVUCmKkw37M9J4A",
    "counter": "GJQcuWrT2f3f4KNuJcXhhwUa1ZQTYbxzzJ1hotzKu8hS",
    "vault": "9TRo8vkiNyEFLdtMo8QfCAExaXbBkw7nWssUPFFhKT1G",
    "treasury": "8VWGXJZJJy9gRVtkNc8AfbwHwXkoAUbuaGeohRZC9SjC",
}
HANDLERS = {
    "vault": "initialize deposit withdraw close",
    "treasury": ("init_treasury set_guardian set_paused deposit add_member update_member "
                 "remove_member create_proposal approve_proposal execute_proposal"),
}


def selector(name):
    return hashlib.sha256(name.encode()).hexdigest()[:16]


def arguments(case, peer, hopper_header_bytes=16):
    anchor = peer.startswith("anchor_")
    def tag(name, index):
        return selector("global:" + name) if anchor else f"{index:02x}"
    args = ["--program-id", IDS[case], "--case", case]
    if case == "hello":
        return args + ["--hello-data", "" if peer == "pinocchio" else tag("hello", 0),
                       "--expect-log", "Hello, Solana!"]
    if peer in ("pina", "pina-alt", "pinocchio", "hopper"):
        args.append("--initialize-takes-bump")
    if case == "counter":
        size, discriminator, bump, count = 10, "01", 1, 2
        if anchor:
            size = 17 if peer == "anchor_v1" else 24
            discriminator, bump, count = selector("account:CounterState"), 16, 8
        if peer == "hopper":
            if hopper_header_bytes == 9:
                discriminator = "49"
            if hopper_header_bytes == 0:
                # No header, so no discriminator leads the account.
                discriminator = ""
            size, bump, count = hopper_header_bytes + 9, hopper_header_bytes, hopper_header_bytes + 1
        args += ["--initialize-data", tag("initialize", 0), "--increment-data", tag("increment", 1),
                 "--account-size", str(size)]
        if discriminator:
            args += ["--account-discriminator", discriminator]
        args += ["--bump-offset", str(bump), "--count-offset", str(count)]
    else:
        for i, name in enumerate(HANDLERS[case].split()):
            args += ["--ix", name + "=" + tag(name, i)]
    if peer.startswith("pina") and case in ("counter", "vault"):
        args.append("--verify-prefund")
        if case == "vault":
            args += ["--account-size", "50"]
    return args


def compare(reference, observed):
    """Return regressions for the same fixture contracts, including persistent rent."""
    before = {(row["case"], row["framework"]): row for row in reference}
    after = {(row["case"], row["framework"]): row for row in observed}
    if len(before) != len(reference) or len(after) != len(observed) or before.keys() != after.keys():
        return ["missing, duplicate or unexpected fixture"]
    differences = []
    for (case, peer), current in after.items():
        prior = before[case, peer]
        label = f"{case}/{peer}"
        old_steps, new_steps = prior["instructions"], current["instructions"]
        if (current["args"] != prior["args"] or current["layouts"].keys() != prior["layouts"].keys()
                or [s["name"] for s in old_steps] != [s["name"] for s in new_steps]):
            differences.append(f"{label}: fixture contract or instruction coverage changed")
            continue
        measurements = [("ELF bytes", prior["bytes"], current["bytes"])]
        measurements.extend((a["name"] + " CU", a["compute_units"], b["compute_units"])
                            for a, b in zip(old_steps, new_steps))
        for role, allocation in current["layouts"].items():
            for unit in ("bytes", "minimumLamports"):
                measurements.append((f"{role} {unit}", prior["layouts"][role][unit], allocation[unit]))
        differences.extend(f"{label} {name}: {old} -> {new}"
                           for name, old, new in measurements if new > old)
    return differences


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("verifier", type=Path)
    parser.add_argument("grid", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--baseline", type=Path, help="reject increases in CU, ELF size or account cost")
    parser.add_argument("--hopper-header-bytes", type=int, choices=(0, 9, 10, 11, 12, 16), default=16)
    opts = parser.parse_args()
    rows = []
    for case in IDS:
        for peer in ("hopper", "pinocchio", "pina", "pina-alt", "quasar", "anchor_v1", "anchor_v2"):
            directory = opts.grid / case / peer
            [elf] = directory.glob("*.so")
            args = arguments(case, peer, opts.hopper_header_bytes)
            env = dict(os.environ)
            env.pop("OBSERVER_COUNTER_SEED", None)
            if (case, peer, opts.hopper_header_bytes) == ("counter", "hopper", 0):
                # A counter with no header is bound to its address: its
                # first seed is the word and the layout's fingerprint,
                # one constant in the program.
                data = elf.read_bytes()
                at = data.find(b"counter")
                if at < 0 or data.find(b"counter", at + 1) >= 0:
                    raise ValueError("expected the seed word once in the Hopper counter")
                env["OBSERVER_COUNTER_SEED"] = data[at:at + 15].hex()
            run = subprocess.run([opts.verifier, "--so", elf, *args], text=True, capture_output=True, env=env)
            if run.returncode:
                raise RuntimeError(f"{case}/{peer}: {run.stderr}")
            report = json.loads(run.stdout)
            if not report["instructions"] or not all(step["ok"] for step in report["instructions"]):
                raise ValueError(f"{case}/{peer} instruction failed")
            layouts = {}
            for line in run.stderr.splitlines():
                if line.startswith("LAYOUT "):
                    _, role, size, rent = line.split()
                    layouts[role] = dict(bytes=int(size), minimumLamports=int(rent))
            expected = {"hello": set(), "vault": {"vault"}, "counter": {"counter"},
                        "treasury": {"treasury", "member", "proposal"}}
            if layouts.keys() != expected[case]:
                raise ValueError(f"{case}/{peer} missing account observations")
            rows.append(dict(case=case, framework=peer, bytes=report["bytes"],
                             sha256=hashlib.sha256(elf.read_bytes()).hexdigest(), args=args,
                             instructions=report["instructions"], layouts=layouts))
    if opts.baseline:
        differences = compare(json.loads(opts.baseline.read_bytes()), rows)
        if differences:
            raise SystemExit("\n".join(differences))
    opts.output.write_text(json.dumps(rows, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
