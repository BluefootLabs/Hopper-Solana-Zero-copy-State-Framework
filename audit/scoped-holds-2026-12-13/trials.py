"""Print every trial next to the build it was measured against.

    python trials.py

Each file under trials/ holds the four Hopper comparison programs of one
build: executable bytes, SHA-256 and compute units per instruction, from
the pinned observer with the arguments of the December 12 retained run.
"""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Trial, the build it changes, and what was decided.
TRIALS = [
    ("flag-bool", "control", "reject"),
    ("scoped-all", "control", "reject"),
    ("scoped-context-close", "control", "narrow"),
    ("scoped", "control", "keep"),
    ("compare-in-place", "scoped", "keep"),
    ("signer-refused", "compare-in-place", "keep"),
    ("created-droppable", "signer-refused", "reject"),
    ("codes-volatile", "control", "reject"),
    ("codes-store", "control", "reject"),
    ("codes-call", "control", "reject"),
    ("codes-call-scoped", "scoped", "reject"),
    ("frame-own", "scoped", "reject"),
    ("inline-all", "scoped", "reject"),
    ("inline-and-frame", "scoped", "reject"),
    ("frame-registers", "scoped", "reject"),
    ("inline-wider", "scoped", "reject"),
    ("refusal-one-register", "scoped", "reject"),
]


def load(name):
    rows = json.loads((HERE / "trials" / f"{name}.json").read_text(encoding="utf-8"))
    return {row["case"]: row for row in rows}


def compare(name, base):
    trial, control = load(name), load(base)
    assert trial.keys() == control.keys() == {"hello", "counter", "vault", "treasury"}
    faster = slower = total = 0
    worst = ("", 0)
    best = ("", 0)
    for case, row in trial.items():
        before = {step["name"]: step["compute_units"] for step in control[case]["instructions"]}
        for step in row["instructions"]:
            assert step["ok"]
            delta = step["compute_units"] - before[step["name"]]
            total += delta
            faster += delta < 0
            slower += delta > 0
            label = f"{case} {step['name']}"
            if delta > worst[1]:
                worst = (label, delta)
            if delta < best[1]:
                best = (label, delta)
    sizes = {case: row["bytes"] - control[case]["bytes"] for case, row in trial.items()}
    return faster, slower, total, best, worst, sizes


def main():
    print("| Trial | Against | Faster rows | Slower rows | Sum CU | Best row | Worst row | Counter B | Vault B | Treasury B | Decision |")
    print("| --- | --- | ---: | ---: | ---: | --- | --- | ---: | ---: | ---: | --- |")
    for name, base, decision in TRIALS:
        faster, slower, total, best, worst, sizes = compare(name, base)
        best_text = f"{best[0]} {best[1]:+d}" if best[1] else "none"
        worst_text = f"{worst[0]} {worst[1]:+d}" if worst[1] else "none"
        print(f"| [{name}](trials/{name}.json) | {base} | {faster} | {slower} | {total:+d} | {best_text} | "
              f"{worst_text} | {sizes['counter']:+d} | {sizes['vault']:+d} | {sizes['treasury']:+d} | {decision} |")


if __name__ == "__main__":
    main()
