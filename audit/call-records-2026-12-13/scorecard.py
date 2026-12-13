"""Render this run's compiler scorecard next to every measured peer.

    python scorecard.py

Reads flows.json, the 28 release rows of this run, and the peer rows the
December 12 survey pinned and this run did not rebuild: the development
branches, Pinocchio's alternate entrypoint and the Typhoon tag. Writes
scorecard.md and prints the rows where a peer is ahead.
"""
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "framework-baseline-2026-12-12"
NAMES = runpy.run_path(str(BASE / "scorecard.py"))["NAMES"]


def read(path):
    return json.loads(path.read_bytes())


def build_rows():
    rows = {(row["case"], row["framework"]): row for row in read(HERE / "flows.json")}
    assert len(rows) == 28
    for row in read(BASE / "branches.json"):
        peer = "Anchor 1 master" if row["peer"] == "anchor_v1" else row["peer"]
        rows[row["case"], peer] = row
    tag = read(BASE / "extra.json")["typhoonTag"]
    rows["hello", tag["peer"]] = tag
    for row in read(BASE / "r2.json")["rows"]:
        rows[row["case"], row["framework"]] = row
    return rows


def units(row, step):
    [found] = [s for s in row["instructions"] if s["name"] == step]
    assert found["ok"]
    return found["compute_units"]


def main():
    rows = build_rows()
    compute, sizes, costs, behind = [], [], [], []
    for case in ("hello", "counter", "vault", "treasury"):
        group = {peer: rows[case, peer] for peer in NAMES if (case, peer) in rows}
        own = group["hopper"]
        for step in own["instructions"]:
            values = {peer: units(row, step["name"]) for peer, row in group.items()}
            best = min((value, peer) for peer, value in values.items() if peer != "hopper")
            if values["hopper"] > best[0]:
                behind.append((case, step["name"], values["hopper"], best[0], NAMES[best[1]]))
            compute.append((f"{case} / {step['name']}", values))
        sizes.append((case, {peer: row["bytes"] for peer, row in group.items()}))
        for role in own["layouts"]:
            costs.append((role, {peer: "{bytes:,} / {minimumLamports:,}".format(**row["layouts"][role])
                                 for peer, row in group.items()}))
    assert len(compute) == 17 and len(costs) == 5
    smaller = [(case, values["hopper"], min((v, NAMES[p]) for p, v in values.items() if p != "hopper"))
               for case, values in sizes]
    lines = [
        "# December 13 scorecard",
        "",
        "## Compiler output",
        "",
        "Each instruction cell is the compute units of one accepted call, each size cell the bytes of "
        "the executable the compiler wrote, and each account cell bytes / rent-exempt lamports. "
        "The Hopper, Pinocchio, Pina, Quasar release and Anchor release columns were rebuilt in this "
        "run. The other columns are the images the December 12 survey pinned. Pinocchio's published "
        "hello and its r2 hello log one line and check nothing. Pina option is the reduced-check hello "
        "or the SIMD-0312 build. n/a means no corresponding run.",
        "",
        "[This run](flows.json) · [Build hashes](builds.json) · "
        f"[Branch rows](../{BASE.name}/branches.json) · [Pinocchio r2](../{BASE.name}/r2.json) · "
        f"[Tag receipts](../{BASE.name}/extra.json)",
        "",
        f"Hopper leads or ties **{len(compute) - len(behind)} of {len(compute)}** instructions.",
        "",
    ]
    for case, step, own, best, peer in behind:
        lines.append(f"- {case} / {step}: {own:,} against {best:,}, {peer}")
    for label, table in (("Instruction CU", compute), ("Program bytes", sizes),
                         ("Account bytes / rent-exempt lamports", costs)):
        lines.extend(["", "## " + label, "", "| Row | " + " | ".join(NAMES.values()) + " |",
                      "| --- | " + " | ".join(["---:"] * len(NAMES)) + " |"])
        for name, values in table:
            cells = []
            for peer in NAMES:
                value = values.get(peer, "n/a")
                cells.append(format(value, ",") if isinstance(value, int) else value)
            lines.append("| " + name + " | " + " | ".join(cells) + " |")
    (HERE / "scorecard.md").write_text("\n".join(lines) + "\n", encoding="utf8", newline="\n")
    for row in behind:
        print("behind:", row)
    for case, own, (best, peer) in smaller:
        print(f"size {case}: {own:,} against {best:,}, {peer}")


if __name__ == "__main__":
    main()
