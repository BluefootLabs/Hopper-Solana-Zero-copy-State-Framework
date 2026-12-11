"""Replay each default fixture and Pina feature build with the same verifier."""

import argparse
import hashlib
import json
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


def arguments(case, peer):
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
            size, bump, count = 25, 16, 17
        args += ["--initialize-data", tag("initialize", 0), "--increment-data", tag("increment", 1),
                 "--account-size", str(size), "--account-discriminator", discriminator,
                 "--bump-offset", str(bump), "--count-offset", str(count)]
    else:
        for i, name in enumerate(HANDLERS[case].split()):
            args += ["--ix", name + "=" + tag(name, i)]
    if peer.startswith("pina") and case in ("counter", "vault"):
        args.append("--verify-prefund")
        if case == "vault":
            args += ["--account-size", "50"]
    return args


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("verifier", type=Path)
    parser.add_argument("grid", type=Path)
    parser.add_argument("output", type=Path)
    opts = parser.parse_args()
    rows = []
    for case in IDS:
        for peer in ("hopper", "pinocchio", "pina", "pina-alt", "quasar", "anchor_v1", "anchor_v2"):
            directory = opts.grid / case / peer
            [elf] = directory.glob("*.so")
            args = arguments(case, peer)
            run = subprocess.run([opts.verifier, "--so", elf, *args], text=True, capture_output=True)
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
    opts.output.write_text(json.dumps(rows, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
