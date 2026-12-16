"""Render both account formats on each compiler from verified flow captures."""
import json
import os
from pathlib import Path

HERE = Path(__file__).resolve().parent
NAMES = {
    "hopper": "Hopper", "pinocchio": "Pinocchio", "pinocchio-r2": "Pinocchio r2",
    "checked": "Pinocchio r2 with checks", "pina": "Pina", "pina-alt": "Pina option",
    "quasar": "Quasar 0.2 release", "Quasar master": "Quasar master",
    "anchor_v1": "Anchor 1.2.2", "anchor_v2": "Anchor 2 RC4",
    "Anchor master": "Anchor master", "Anchor v2 anchor-next": "Anchor next",
    "Typhoon main": "Typhoon main", "Typhoon v0.3.0": "Typhoon 0.3.0",
}


def load_rows(directory, extras_dir):
    rows = {}
    grid = json.loads((directory / "flows.json").read_bytes())
    extras = json.loads((extras_dir / "extensions.json").read_bytes())
    assert len(grid) == 28 and len(extras) == 19
    for row in grid + extras:
        case = row["case"]
        peer = row.get("framework", row.get("peer"))
        if row.get("peer") == "anchor_v1":
            peer = "Anchor master"
        if case == "checked-hello":
            case, peer = "hello", "checked"
        assert peer in NAMES and (case, peer) not in rows
        assert all(step["ok"] for step in row["instructions"])
        for layout in row["layouts"].values():
            assert layout["minimumLamports"] == 2575 * (128 + layout["bytes"])
        rows[case, peer] = row
    return rows


def render(directory, extras_dir=None):
    extras_dir = extras_dir or directory
    rows = load_rows(directory, extras_dir)
    backend = json.loads((directory / "results.json").read_bytes())["toolchain"]["platform-tools"]
    refs = Path(os.path.relpath(HERE / "refs.json", directory)).as_posix()
    extra = Path(os.path.relpath(extras_dir / "extensions.json", directory)).as_posix()
    lines, losses, sizes = [], [], []
    count = 0
    for case in ("hello", "counter", "vault", "treasury"):
        group = {key: rows[case, key] for key in NAMES if (case, key) in rows}
        hopper = group["hopper"]
        steps = [s["name"] for s in hopper["instructions"]]
        layouts = list(hopper["layouts"])
        lines.extend(["", f"## {case.title()}", ""])
        for offset in range(0, len(steps), 5):
            selected = steps[offset:offset + 5]
            headers = ["Framework", "ELF bytes", *selected]
            lines.extend(["| " + " | ".join(headers) + " |", "|---|" + "---:|" * (len(headers) - 1)])
            for key, row in group.items():
                assert [s["name"] for s in row["instructions"]] == steps
                values = [row["bytes"], *(s["compute_units"] for s in row["instructions"][offset:offset+5])]
                lines.append(f"| {NAMES[key]} | " + " | ".join(f"{v:,}" for v in values) + " |")
            lines.append("")
        for index, step in enumerate(steps):
            count += 1
            own = hopper["instructions"][index]["compute_units"]
            best, name = min((r["instructions"][index]["compute_units"], NAMES[k])
                             for k, r in group.items() if k != "hopper")
            if best < own:
                losses.append(f"{step.capitalize()} used {own:,} CU against {best:,} for {name}" if case=="hello" else f"{case.title()} {step} used {own:,} CU against {best:,} for {name}")
        best, name = min((r["bytes"], NAMES[k]) for k, r in group.items() if k != "hopper")
        if best < hopper["bytes"]:
            sizes.append(f"{case.title()} used {hopper['bytes']:,} bytes against {best:,} for {name}")
        if layouts:
            lines.extend(["| Account | " + " | ".join(layouts) + " |", "|---|" + "---:|" * len(layouts)])
            for key, row in group.items():
                assert row["layouts"].keys() == hopper["layouts"].keys()
                cells = ["{bytes:,} / {minimumLamports:,}".format(**row["layouts"][r]) for r in layouts]
                lines.append(f"| {NAMES[key]} | " + " | ".join(cells) + " |")
    assert count == 17
    intro = [
        f"# Agave 4.5.0 framework comparison, platform-tools {backend}", "",
        f"Hopper leads or ties on **{count-len(losses)} of {count} instructions** and "
        f"**{4-len(sizes)} of 4 program sizes**. " + ". ".join(losses + sizes) + ".", "",
        "Instruction columns show CU for one accepted execution. Account cells show data bytes / rent-exempt lamports per account. "
        "The rent sysvar uses 2,575 lamports per byte with 128 bytes of overhead.", "",
        "Hopper hello checks its selector, exact account count and signer. Pinocchio’s default and r2 hello only log. "
        "The checked r2 row uses the same refusal contract as Hopper. Pina option uses benchmark-unchecked for hello and SIMD-0312 elsewhere. "
        "Typhoon has a hello example only. Blank workloads have no comparable fixture.", "",
        f"[Measurement conditions](README.md) · [Grid](flows.json) · [Additional builds]({extra}) · "
        f"[Executable and lock hashes](builds.json) · [Upstream references]({refs})",
    ]
    print(intro[2])
    (directory / "scorecard.md").write_text("\n".join(intro + lines) + "\n", encoding="utf8", newline="\n")


if __name__ == "__main__":
    render(HERE)
    render(HERE / "v1.58")
    render(HERE.parent / "header12-2026-12-14", HERE)
    render(HERE.parent / "header12-2026-12-14" / "v1.58", HERE / "v1.58")
    render(HERE.parent / "header11-2026-12-14", HERE)
    render(HERE.parent / "header11-2026-12-14" / "dispatch", HERE)
    render(HERE.parent / "fixed-header-2026-12-15", HERE)
    render(HERE.parent / "binary-size-2026-12-15")
    render(HERE.parent / "counter-size-2026-12-15")
    render(HERE.parent / "counter-layout-2026-12-15")
