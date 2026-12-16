"""Check the account and deployment receipts and render the per-peer tables."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "account-words-2026-12-15"
DRIVER = runpy.run_path(str(HERE.parents[1] / "scripts/bench-framework-comparison.py"))
OBSERVER = runpy.run_path(str(HERE.parent / "framework-baseline-2026-12-11/measure.py"))


def read(path):
    return json.loads(path.read_bytes())


def capture(folder):
    report = read(folder / "results.json")
    path = folder / "flows.json"
    assert hashlib.sha256(path.read_bytes()).hexdigest() == report["peer_grid"]["flows_sha256"]
    rows = read(path)
    DRIVER["check_observations"](read(folder / "builds.json"), rows, report)
    return report, rows


def grid():
    control, before = capture(BASE)
    for folder in (HERE / "gate", HERE):
        report, rows = capture(folder)
        for key in ("toolchain", "agave", "mollusk", "release_profile", "lockfile_sha256", "source_commit"):
            assert report[key] == control[key]
        assert report["peer_grid"]["fixture_commit"] == control["peer_grid"]["fixture_commit"]
        for new, old in zip(rows, before, strict=True):
            assert new["layouts"] == old["layouts"]
            if old["framework"] != "hopper":
                assert new == old
        deltas = OBSERVER["compare"](before, rows) + DRIVER["ratchet"](report, control)
        assert not deltas and rows == before
        print(folder.name, len(deltas), "regressions including local variants")
    assert rows == before
    assert read(HERE / "builds.json") == read(BASE / "builds.json")
    for case in ("hello", "counter"):
        assert report[case] == control[case]
    for file in ("extensions.json", "pinocchio-permissions.json"):
        assert read(HERE / file) == read(BASE / file)


def sources():
    for row in read(HERE / "flows.json"):
        yield row["sha256"], row["case"], row["framework"], row
    for row in read(HERE / "extensions.json") + [read(HERE / "pinocchio-permissions.json")]:
        yield row["elfSha256"], row["case"], row["peer"], row
    for case, steps in (("hello", ["hello"]), ("counter", ["initialize", "increment"])):
        for row in read(HERE / "results.json")[case]:
            layouts = {} if case == "hello" else {
                "counter": {"bytes": row["account_size"], "minimumLamports": row["minimum_lamports"]}}
            instructions = [dict(name=name, compute_units=row[name], ok=True) for name in steps]
            yield row["elf_sha256"], case, row["label"], dict(
                bytes=row["bytes"], layouts=layouts, instructions=instructions)


def no_increase(old, new):
    assert old["bytes"] >= new["bytes"]
    assert old["layouts"] == new["layouts"]
    for a, b in zip(old["instructions"], new["instructions"], strict=True):
        assert a["name"] == b["name"] and a["ok"] and b["ok"]
        assert a["compute_units"] >= b["compute_units"]


def deployments():
    retained = read(HERE / "deployments.json")
    assert len(retained) == 58
    first = read(HERE / "gate/deployments.json")
    control = read(BASE / "deployments.json")
    for (sha, case, peer, original), old, trial, final in zip(sources(), control, first, retained, strict=True):
        assert (sha, case, peer) == (final["source"], final["case"], final["peer"])
        assert final | {"candidate": trial["candidate"]} == trial
        assert final["control"] == old["candidate"]
        assert final["indirect"] == old["indirect"]
        no_increase(original, final["control"])
        no_increase(final["control"], trial["candidate"])
        no_increase(trial["candidate"], final["candidate"])
        assert trial["candidate"]["instructions"] == final["candidate"]["instructions"]
        if final["indirect"] and "relocations" not in final:
            assert final["control"] == final["candidate"]
    assert sum("relocations" in r for r in retained) == 3
    assert sum(r["indirect"] for r in retained) == 16
    assert sum(len(r["candidate"]["instructions"]) for r in retained) == 217
    assert sum(r["candidate"]["bytes"] < r["control"]["bytes"] for r in retained) == 9
    assert sum(b["compute_units"] < a["compute_units"] for r in retained for a, b in zip(
        r["control"]["instructions"], r["candidate"]["instructions"], strict=True)) == 8
    return retained


def replays():
    gates = read(HERE / "gates.json")
    assert gates["control"] == read(BASE / "gates.json")["retained"]
    assert len(gates["control"]["cases"]) == 37
    assert gates["retained"] == read(HERE / "gate/gates.json")["retained"]
    links = read(HERE / "refusals.json")
    assert len(links["refusals"]) == 8
    for name, hashes in links["links"].items():
        for mode, field in [("control", "compiler"), ("folded", "folded"), ("retained", "packed")]:
            assert gates[mode]["programs"][name[:-3]]["sha256"] == hashes[field]
    for a, b in (("control", "folded"), ("folded", "retained")):
        assert gates[a]["cases"].keys() == gates[b]["cases"].keys()
        assert all(gates[a]["cases"][k] >= v for k, v in gates[b]["cases"].items())
        assert all(gates[a]["programs"][k]["bytes"] > v["bytes"] for k, v in gates[b]["programs"].items())
    ordinary = read(HERE / "replays.json")
    packed = read(HERE / "packed-replays.json")
    assert packed == read(HERE / "gate/packed-replays.json")
    assert {k: len(v) for k, v in ordinary.items()} == {
        "table": 60, "walk": 60, "vault": 32, "storedAuthority": 32, "exits": 29}
    for group, rows in ordinary.items():
        for ref, old, new in zip(read(BASE / "packed-replays.json")[group], rows, packed[group], strict=True):
            assert ref["candidateCu"] == new["controlCu"] <= old["candidateCu"]
            assert new["candidateCu"] <= new["controlCu"]
            for k in ref.keys() - {"controlCu", "candidateCu"}:
                assert new[k] == old[k] == ref[k]


NAMES = {
    "grid": {"hopper": "Hopper", "pinocchio": "Pinocchio", "pina": "Pina",
             "pina-alt": "Pina option", "anchor_v1": "Anchor 1.2.2",
             "anchor_v2": "Anchor 2 RC4", "quasar": "Quasar 0.2 release"},
    "optional": {"pinocchio-r2": "Pinocchio r2", "anchor_v1": "Anchor master",
                 "Anchor v2 anchor-next": "Anchor next", "Typhoon v0.3.0": "Typhoon 0.3.0"},
}


def scorecard(results):
    lines = [
        "# Deployment copies on Agave 4.5.0", "",
        "[Compiler scorecard](scorecard.md) · [Method and limits](README.md) · [Paired runs](deployments.json)", "",
        "All builds use compact headers and folded returns. A dagger (†) marks an unresolved indirect call.",
        "These images keep the folded copy. Others use short loads and shared returns. A star (★) marks a verified write checker.",
        "Instruction columns give CU. Account cells give data bytes / minimum lamports.",
        "The r2 hello without checks only logs. The other r2 hello checks selector, count and signer.",
        "The r2 member variant uses the [same permission packing](../member-storage-2026-12-15/pinocchio-permissions.patch).",
    ]
    packed_member = read(HERE / "pinocchio-permissions.json")["elfSha256"]
    for case in ["hello", "counter", "vault", "treasury"]:
        rows = []
        for r in results:
            if r["group"] == "local" or r["case"].removeprefix("checked-") != case:
                continue
            label = NAMES[r["group"]].get(r["peer"], r["peer"])
            if r["case"] == "checked-hello":
                label += " with checks"
            if r["source"] == packed_member:
                label += " packed"
            if "relocations" in r:
                label += " ★"
            elif r["indirect"]:
                label += " †"
            rows.append((label, r["candidate"]))
        lines.extend(["", "## " + case.title()])
        names = [i["name"] for i in rows[0][1]["instructions"]]
        for start in range(0, len(names), 5):
            headers = names[start:start+5]
            lines.extend(["", "| Framework | ELF bytes | " + " | ".join(headers) + " |",
                          "|---|" + "---:|" * (len(headers)+1)])
            for label, row in rows:
                calls = row["instructions"][start:start+5]
                assert [i["name"] for i in calls] == headers
                cu = " | ".join(f"{i['compute_units']:,}" for i in calls)
                lines.append(f"| {label} | {row['bytes']:,} | {cu} |")
        roles = list(rows[0][1]["layouts"])
        if roles:
            lines.extend(["", "| Account | " + " | ".join(roles) + " |", "|---|" + "---:|" * len(roles)])
            for label, row in rows:
                costs = [row["layouts"][k] for k in roles]
                data = " | ".join(f"{v['bytes']} / {v['minimumLamports']:,}" for v in costs)
                lines.append(f"| {label} | {data} |")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    record = read(HERE / "verification.json")
    assert hashlib.sha256((HERE / "deployments.json").read_bytes()).hexdigest() == record["deploymentSha256"]
    assert hashlib.sha256((HERE / "flows.json").read_bytes()).hexdigest() == record["gridSha256"]
    patch = (HERE / "retained.patch").read_text(encoding="utf8").encode()
    assert hashlib.sha256(patch).hexdigest() == record["retainedPatchSha256NormalizedLf"]
    grid()
    replays()
    assert scorecard(deployments()) == (HERE / "packed.md").read_text(encoding="utf8")
    assert [s for s in (HERE / "scorecard.md").read_text(encoding="utf8").splitlines() if s.startswith("|")] == [
        s for s in (BASE / "scorecard.md").read_text(encoding="utf8").splitlines() if s.startswith("|")]
    print("Verified compiler and deployment results")
