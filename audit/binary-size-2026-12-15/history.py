"""Compare the same four ELFs over time, then vary only the peer set."""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
CASES = ("hello", "counter", "vault", "treasury")
CAPTURES = [
    ("Dec 11", "framework-cycle-2026-12-11"),
    ("Dec 12", "framework-baseline-2026-12-12"),
    ("Dec 13", "call-records-2026-12-13"),
    ("Dec 14", "agave-4.5-2026-12-14"),
    ("Dec 15 fixed header", "fixed-header-2026-12-15"),
    ("Dec 15 runtime", HERE.name),
]
DEFAULTS = {"pinocchio", "pina", "quasar", "anchor_v1", "anchor_v2"}


def captures(path):
    rows = {}
    for row in json.loads(path.read_bytes()):
        case = row["case"]
        key = row.get("framework", row.get("peer"))
        if case == "checked-hello":
            case, key = "hello", "checked"
        if row.get("peer") == "anchor_v1":
            key = "anchor-master"
        assert case in CASES and (case, key) not in rows
        assert row["instructions"] and all(s["ok"] for s in row["instructions"])
        rows[case, key] = row["bytes"]
    return rows


def line(name, sizes, own):
    wins = sum(h <= p for h, p in zip(own, sizes))
    return f"| {name} | " + " | ".join(f"{n:,}" for n in sizes) + f" | {wins}/4 |"


def main():
    head = "| Hello | Counter | Vault | Treasury | Hopper leads or ties |"
    rule = "|---|---:|---:|---:|---:|---:|"
    lines = [
        "# Program sizes by build and peer set", "",
        "Each row links to a measured sBPF v3 run. Sizes are full ELF bytes. "
        "The last column compares Hopper with the default Pinocchio, Pina, Quasar, "
        "Anchor 1 and Anchor 2 builds in that run. Compiler and runtime pins belong "
        "to each capture. The history alone cannot isolate a compiler effect.", "",
        "| Hopper build " + head, rule,
    ]
    for label, folder in CAPTURES:
        relative = "flows.json" if folder == HERE.name else f"../{folder}/flows.json"
        grid = captures(HERE / relative)
        assert len(grid) == 28
        own = [grid[c, "hopper"] for c in CASES]
        defaults = [min(grid[c, k] for k in DEFAULTS) for c in CASES]
        wins = sum(h <= p for h, p in zip(own, defaults))
        lines.append(f"| [{label}]({relative}) | " + " | ".join(f"{n:,}" for n in own) + f" | {wins}/4 |")

    extras = captures(HERE / "extensions.json")
    assert len(extras) == 19 and grid.keys().isdisjoint(extras)
    peers = {key: n for key, n in (grid | extras).items() if key[1] != "hopper"}
    lines += ["", "## Hold the current Hopper binaries fixed", "",
              "Each cell below shows the smallest peer in that column. The last row "
              "sets the [published score](scorecard.md). All extra builds come from "
              "[the same toolchain](extensions.json).", "",
              "| Peer set " + head, rule]
    for name, keys in [
        ("Five default builds", DEFAULTS),
        ("Add Pina options", DEFAULTS | {"pina-alt"}),
        ("Also add Pinocchio r2", DEFAULTS | {"pina-alt", "pinocchio-r2"}),
        ("All measured peers", {k for c, k in peers}),
    ]:
        sizes = [min(v for (case, k), v in peers.items() if c == case and k in keys) for c in CASES]
        lines.append(line(name, sizes, own))
    lines += ["", "Pinocchio r2 and the Pina hello option omit checks present in Hopper's "
              "default hello. The checked r2 hello in the scorecard keeps the same selector, "
              "count and signer checks. The log-only Hopper program appears "
              "in the [variant results](results.json)."]
    (HERE / "sizes.md").write_text("\n".join(lines) + "\n", encoding="utf8", newline="\n")


if __name__ == "__main__":
    main()
