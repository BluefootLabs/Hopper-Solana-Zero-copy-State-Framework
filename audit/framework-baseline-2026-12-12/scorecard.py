"""Render release and compact/return-folded scorecards from captured receipts."""
import json
from pathlib import Path


HERE = Path(__file__).resolve().parent
NAMES = {
    "hopper": "Hopper", "pinocchio": "Pinocchio", "pinocchio-r2": "Pinocchio r2",
    "pina": "Pina", "pina-alt": "Pina option", "quasar": "Quasar release",
    "Quasar master": "Quasar master", "anchor_v1": "Anchor 1.2.2", "anchor_v2": "Anchor 2 RC",
    "Anchor 1 master": "Anchor master", "Anchor v2 anchor-next": "Anchor next",
    "Typhoon main": "Typhoon main", "Typhoon v0.3.0": "Typhoon 0.3",
}


def read(path):
    return json.loads(path.read_bytes())


def build_rows(run):
    rows = {(r["case"], r["framework"]): r for r in read(run / "flows.json")}
    for r in read(HERE / "branches.json"):
        peer = "Anchor 1 master" if r["peer"] == "anchor_v1" else r["peer"]
        rows[r["case"], peer] = r
    extra = read(HERE / "extra.json")
    tag = extra["typhoonTag"]
    rows["hello", tag["peer"]] = tag
    for r in read(HERE / "r2.json")["rows"]:
        rows[r["case"], r["framework"]] = r
    deployment = read(run / "deployments.json")["rows"]
    assert len(rows) == len(deployment) == 47
    seen = set()
    for r in deployment:
        key = r["case"], r["peer"]
        original = rows[key]
        assert key not in seen and r["layouts"] == original["layouts"]
        seen.add(key)
        assert r["inputSha256"] == original.get("sha256", original.get("elfSha256"))
        assert r["packed"]["instructions"] == original["instructions"]
        assert r["folded"]["bytes"] == r["packed"]["bytes"]
        original["folded"] = r["folded"]
    return rows


def render(rows, folded, run, prefix):
    path = "" if run == HERE else run.name + "/"
    def result(row):
        return row["folded"] if folded else row

    def cu(row, step):
        matches = [s for s in result(row)["instructions"] if s["name"] == step]
        assert len(matches) == 1 and matches[0]["ok"]
        return matches[0]["compute_units"]

    title = "Compact headers and folded returns" if folded else "Compiler output"
    lines = ["# December 12 scorecard", "", f"## {title}", "",
             "The original grid includes Pinocchio's published log-only hello. The r2 column uses the same four programs with Pinocchio's alternate entrypoint. Both log-only hellos ignore the signer and selector. The checked comparison below retains both checks. Typhoon verifies its program address and logs a different message. Pina option selects reduced checks for hello or SIMD-0312 for creation. n/a means no corresponding run.", "",
             f"[Build and source pins](README.md) · [Release results]({path}flows.json) · [Branch results](branches.json) · [Pinocchio r2](r2.json) · [Tag receipts](extra.json) · [All deployments]({path}deployments.json)", ""]
    gap = []
    compute, sizes, costs = [], [], []
    for case in ("hello", "counter", "vault", "treasury"):
        group = {key: rows[case, key] for key in NAMES if (case, key) in rows}
        own = group["hopper"]
        for step in own["instructions"]:
            op = step["name"]
            values = {k: cu(row, op) for k, row in group.items()}
            best = min(v for k, v in values.items() if k != "hopper")
            if values["hopper"] > best:
                gap.append((case, op, values["hopper"], best))
            compute.append((case + " / " + op, values))
        sizes.append((case, {k: result(r)["bytes"] for k, r in group.items()}))
        for role in own["layouts"]:
            costs.append((role, {k: "{bytes:,} / {minimumLamports:,}".format(**r["layouts"][role])
                                 for k, r in group.items()}))
    assert len(compute) == 17 and len(costs) == 5
    lines.append(f"Hopper leads or ties on **{len(compute)-len(gap)} of {len(compute)}** shared instructions including optional peers. The 17 include macro hello. Raw hello is a separate contract.")
    checked = rows["checked-hello", "pinocchio-r2"]
    lines.extend(["", f"With matching selector, count and signer checks, Hopper used **{cu(rows['hello', 'hopper'], 'hello')} CU and {result(rows['hello', 'hopper'])['bytes']:,} B**. Pinocchio r2 used **{cu(checked, 'hello')} CU and {result(checked)['bytes']:,} B**. Neither allocates state."])
    for label, table in (("Instruction CU", compute), ("Program bytes", sizes), ("Account bytes / rent-exempt lamports", costs)):
        lines.extend(["", "## " + label, "", "| Row | " + " | ".join(NAMES.values()) + " |",
                      "| --- | " + " | ".join(["---:"] * len(NAMES)) + " |"])
        for name, values in table:
            cells = []
            for peer in NAMES:
                value = values.get(peer, "n/a")
                cells.append(format(value, ",") if isinstance(value, int) else value)
            lines.append("| " + name + " | " + " | ".join(cells) + " |")
    lines.extend(["", "Hello allocates no persistent account. Each treasury member and proposal is priced individually. The measured rent minimum stays with the account across updates. Pinocchio main and the Pina tag reproduced the corresponding columns. Star Frame, Steel and Zeropod have no matched rows in this run. [Scope and tooling](developer-experience.md) · [Layout choices](README.md#account-costs)"])
    variants = read(run / "variants.json")["rows"]
    assert len(variants) == 8
    selected = [r["folded" if folded else "original"] for r in variants]
    raw = next(r for r in selected if r["so"] == "hello_hopper_substrate.so")
    assert raw["elf_sha256"] == result(rows["hello", "pinocchio-r2"])["sha256"]
    lines.extend(["", "## Alternate contracts and layouts", "",
                  f"Raw Hopper and Pinocchio r2 log-only hello produced the same image at {raw['hello']} CU and {raw['bytes']:,} bytes. Neither creates state.", "",
                  f"The counter alternatives below change the validation or storage contract. The main grid retains the default macro path. [Measurements]({path}variants.json)", "",
                  "| Hopper sBPF v3 counter | Initialize CU | Update CU | Program bytes | Account bytes | Rent-exempt lamports |",
                  "| --- | ---: | ---: | ---: | ---: | ---: |"])
    for row in selected:
        if "increment" in row:
            lines.append("| {label} | {initialize:,} | {increment:,} | {bytes:,} | {account_size:,} | {minimum_lamports:,} |".format(**row))
    filename = "folded.md" if folded else "scorecard.md"
    (HERE / (prefix + filename)).write_text("\n".join(lines) + "\n", encoding="utf8")
    print(prefix + filename, gap)


if __name__ == "__main__":
    for run, prefix in ((HERE, "first-"), (HERE / "paired-guard", "")):
        grid = build_rows(run)
        render(grid, False, run, prefix)
        render(grid, True, run, prefix)
