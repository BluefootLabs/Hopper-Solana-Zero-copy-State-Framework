"""Verify the captured comparisons, the two scorecards and both proposal widths."""
from collections import Counter
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PREVIOUS = HERE.parent / "account-domain-2026-12-15"
DRIVER = runpy.run_path(str(ROOT / "scripts/bench-framework-comparison.py"))


def read(path):
    return json.loads(path.read_bytes())


def digest(path):
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def capture(folder):
    report = read(folder / "results.json")
    path = folder / "flows.json"
    assert hashlib.sha256(path.read_bytes()).hexdigest() == report["peer_grid"]["flows_sha256"]
    rows = read(path)
    DRIVER["check_observations"](read(folder / "builds.json"), rows, report)
    return report, rows


def grid():
    control, before = capture(PREVIOUS)
    for name in ["limbs", "field", "pair", "paired", "."]:
        report, rows = capture(HERE / name)
        for key in ("agave", "mollusk", "release_profile", "toolchain", "program_ids",
                    "lockfile_sha256", "source_commit", "hello", "counter", "lamports_per_byte"):
            assert report[key] == control[key], (name, key)
        assert report["peer_grid"]["fixture_commit"] == control["peer_grid"]["fixture_commit"]
        for a, b in zip(before, rows, strict=True):
            if (a["case"], a["framework"]) != ("treasury", "hopper"):
                assert a == b
                continue
            for i, j in zip(a["instructions"], b["instructions"], strict=True):
                assert i["name"] == j["name"] and j["ok"]
                if i["name"] not in ("create_proposal", "approve_proposal", "execute_proposal"):
                    assert i == j
            for key in ["treasury", "member"]:
                assert a["layouts"][key] == b["layouts"][key]
    return rows


LABEL = {
    "hopper": "Hopper", "pinocchio": "Pinocchio", "pina": "Pina",
    "pina-alt": "Pina option", "quasar": "Quasar 0.2 release",
    "anchor_v1": "Anchor 1.2.2", "anchor_v2": "Anchor 2 RC4",
    "pinocchio-r2": "Pinocchio r2", "Typhoon v0.3.0": "Typhoon 0.3.0",
    "Typhoon main": "Typhoon main", "Anchor v2 anchor-next": "Anchor next",
    "Quasar master": "Quasar master",
}


def scorecard(rows, packed):
    filename = "packed.md" if packed else "scorecard.md"
    table = Counter()
    for line in (HERE / filename).read_text(encoding="utf8").splitlines():
        if not line.startswith("| ") or line.startswith(("| Account |", "| Framework |")):
            continue
        cells = line[2:-2].replace(" ★", "").replace(" †", "").split(" | ")
        table[tuple(cells)] += 1
    copies = read(HERE / "deployments.json")
    previous = read(PREVIOUS / "deployments.json")
    assert len(previous) == len(copies) == 58
    for a, b in zip(previous, copies, strict=True):
        if (a["group"], a["case"], a["peer"]) != ("grid", "treasury", "hopper"):
            assert a == b
    rows = rows + read(HERE / "extensions.json") + [
        read(HERE / "pinocchio-permissions.json"), read(HERE / "pinocchio-pair.json")
    ]
    assert len(rows) == 49
    copies = [r for r in copies if r["group"] != "local"]
    copies.append(read(HERE / "pinocchio-pair-packed.json"))
    by_case = {}
    for i, (raw, copy) in enumerate(zip(rows, copies, strict=True)):
        peer = raw.get("framework", raw.get("peer"))
        label = LABEL[peer]
        if i in (47, 48):
            label += " permissions" if i == 47 else " paired"
        elif raw["case"] == "checked-hello":
            label += " with checks"
        elif i >= 28 and peer == "anchor_v1":
            label = "Anchor master"
        case = "hello" if raw["case"] == "checked-hello" else raw["case"]
        assert copy["source"] == raw.get("sha256", raw.get("elfSha256"))
        row = copy["candidate"] if packed else raw
        assert row["layouts"] == raw["layouts"]
        assert all(step["ok"] for step in row["instructions"])
        costs = [f"{step['compute_units']:,}" for step in row["instructions"]]
        for start in range(0, len(costs), 5):
            table[label, f"{row['bytes']:,}", *costs[start:start + 5]] -= 1
        if case != "hello":
            layout = []
            for key in (["treasury", "member", "proposal"] if case == "treasury" else [case]):
                size = row["layouts"][key]
                assert size["minimumLamports"] == (128 + size["bytes"]) * 2575
                layout.append(f"{size['bytes']:,} / {size['minimumLamports']:,}")
            table[label, *layout] -= 1
        by_case.setdefault(case, []).append(row)
    assert all(n == 0 for n in table.values()), [(k, n) for k, n in table.items() if n]
    cu = binary = space = published_space = 0
    for case, (hopper, *peers) in by_case.items():
        # Only the two local treasury controls change the published account widths.
        published = peers[:-2] if case == "treasury" else peers
        best_size = min(p["bytes"] for p in peers)
        if case == "treasury":
            assert hopper["bytes"] < best_size
        binary += hopper["bytes"] <= best_size
        for key, data in hopper["layouts"].items():
            matched = min(p["layouts"][key]["bytes"] for p in peers)
            standard = min(p["layouts"][key]["bytes"] for p in published)
            assert data["bytes"] - matched == 8
            if key == "proposal":
                assert (data["bytes"], standard, matched) == (146, 148, 138)
            published_space += data["bytes"] <= standard
            space += data["bytes"] <= matched
        for i, step in enumerate(hopper["instructions"]):
            best = min(p["instructions"][i]["compute_units"] for p in peers)
            if step["name"] in ("create_proposal", "approve_proposal", "execute_proposal"):
                assert step["compute_units"] < best
            cu += step["compute_units"] <= best
    assert (cu, binary, space, published_space) == (16, 3, 0, 1)
    print(filename, "verified", len(rows), "rows, matched leads or ties", cu, binary, space,
          "published account leads or ties", published_space)


def widths():
    old = read(PREVIOUS / "nonces.json")
    for prefix in ("", "packed-"):
        cases = read(HERE / (prefix + "nonces.json"))
        assert len(cases) == len(old) == 12
        for original, case in zip(old, cases, strict=True):
            assert original["id"] == case["id"]
            if case["id"] == 2**64 - 1:
                assert case["error"] == "ArithmeticOverflow"
                continue
            for key in ["address", "bump"]:
                assert original[key] == case[key]
            assert case["bytes"] == (146 if case["id"] < 65536 else 156)
            assert case["minimumLamports"] == (case["bytes"] + 128) * 2575
        amounts = read(HERE / (prefix + "amounts.json"))
        assert len(amounts) == 8
        for row in amounts:
            short = row["id"] < 65536 and row["amount"] < 2**32
            assert row["bytes"] == (146 if short else 156)
            assert row["minimumLamports"] == (row["bytes"] + 128) * 2575
            same = next(case for case in cases if row["id"] == case["id"])
            assert row["address"] == same["address"] and row["bump"] == same["bump"]
            assert row["result"] == ("Err(ArithmeticOverflow)" if row["amount"] == 2**64 - 1 else "Ok(())")


def regrowth(record):
    directory = HERE.parent / "seed-boundary-2026-12-16"
    for name, expected in record["regrowth"]["sha256"].items():
        assert digest(directory / name) == expected, name
    _, rejected = capture(directory / "prior")
    _, retained = capture(HERE)
    for rows, trace in [(rejected, "before"), (retained, "after")]:
        treasury = next(r for r in rows if r["case"] == "treasury" and r["framework"] == "hopper")
        assert treasury["layouts"]["proposal"] == {"bytes": 146, "minimumLamports": 705550}
        cuts = read(directory / "regrowth.json")[trace]
        assert [c["at"] for c in cuts] == list(range(107, 146))
        for cut in cuts:
            accepted = trace == "before" and cut["at"] >= 140
            assert cut["result"] == ("Ok(())" if accepted else "Err(InvalidSeeds)")
    print("Verified 39 regrowth cases on each layout")


if __name__ == "__main__":
    data = grid()
    scorecard(data, False)
    scorecard(data, True)
    widths()
    for kind, test in read(HERE / "observer.json").items():
        assert test["tests"] == {"passed": 3, "failed": 0, "ignored": 0}
        assert test["unsigned"]["error"] == "MissingRequiredSignature"
        for key in ("amounts", "nonces"):
            reference = read(HERE / (("packed-" if kind == "packed" else "") + key + ".json"))
            for case, control in zip(test[key], reference, strict=True):
                assert {k: v for k, v in case.items() if k not in ("create", "approve", "execute")} == {
                    k: v for k, v in control.items() if k not in ("create", "approve", "execute")
                }
    record = read(HERE / "verification.json")
    regrowth(record)
    for name, expected in record["normalizedSourceSha256"].items():
        assert digest(ROOT / name) == expected, name
    for name, expected in record["receiptSha256"].items():
        assert digest(HERE / name) == expected, name
    print("PDA, rent, source and receipt checks passed")
