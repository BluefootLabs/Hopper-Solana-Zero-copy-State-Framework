"""Aggregate private, consented Drift faucet attempts. Requires Python 3.10+."""

import argparse
from collections import Counter
import json
from math import isfinite
from pathlib import Path
import re
from statistics import median


FRAMEWORKS = ("Hopper", "Anchor", "Pinocchio")
TEMPLATE = json.loads(Path(__file__).with_name("attempt.json").read_bytes())


def seconds(value):
    return type(value) in (int, float) and isfinite(value) and value >= 0


def sha256(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-fA-F]{64}", value) is not None


def validate(row):
    if row["aggregateConsent"] is not True:
        raise ValueError("aggregate consent missing or withdrawn")
    if not all(isinstance(row[key], str) and row[key].strip() for key in
               ("participant", "revision", "machine", "toolchain", "snapshotHash")):
        raise ValueError("record the alias, revision, machine, toolchain and snapshot")
    if not sha256(row["snapshotHash"]):
        raise ValueError("record the starting snapshot SHA-256")
    if (row["framework"] not in FRAMEWORKS or type(row["order"]) is not int
            or row["order"] not in (1, 2, 3) or type(row["warmCache"]) is not bool):
        raise ValueError("invalid framework, order or cache status")
    if any(row[key] != TEMPLATE[key] for key in ("sourceCommit", "sdk")):
        raise ValueError("the source or SDK differs from the task")
    if not all(row["experience"][key].strip() for key in TEMPLATE["experience"]):
        raise ValueError("record prior experience, including none")
    wall, active = row["elapsedSeconds"], row["activeSeconds"]
    if wall.keys() != TEMPLATE["elapsedSeconds"].keys() or active.keys() != wall.keys():
        raise ValueError("use the milestone names in the attempt template")
    if not seconds(wall["end"]) or not seconds(active["end"]):
        raise ValueError("every started attempt needs an end time")
    for key in TEMPLATE["elapsedSeconds"]:
        w, a = wall[key], active[key]
        if w is None and a is None:
            continue
        if not (seconds(w) and seconds(a) and a <= w <= wall["end"]
                and a <= active["end"] and w - a <= wall["end"] - active["end"] + 1e-6):
            raise ValueError(f"invalid wall or active time for {key}")
    # Do not assume a developer's workflow follows the order in the template.
    points = sorted((w, active[key]) for key, w in wall.items() if w is not None)
    for (w1, a1), (w2, a2) in zip(points, points[1:]):
        if a2 < a1 or a2 - a1 > w2 - w1 + 1e-6:
            raise ValueError("the active clock ran backward or faster than wall time")
    waits = [row["buildWaitSeconds"], row["downloadWaitSeconds"]]
    if not all(map(seconds, waits)) or sum(waits) + active["end"] > wall["end"] + 1e-6:
        raise ValueError("check cumulative nonoverlapping waits")
    if wall["deploy"] is not None:
        if (wall["build"] is None or wall["build"] > wall["deploy"]
                or active["build"] > active["deploy"] or not row["deploymentSignature"].strip()
                or not sha256(row["verifiedElfHash"])):
            raise ValueError("a deploy needs a prior build, signature and verified ELF hash")
    elif row["deploymentSignature"] or row["verifiedElfHash"]:
        raise ValueError("deployment evidence without a deploy time")
    checks = row["checks"]
    if checks.keys() != TEMPLATE["checks"].keys() or any(type(v) is not bool for v in checks.values()):
        raise ValueError("record all acceptance checks as booleans")
    for key in ("mint", "diagnosis", "upgrade"):
        if checks[key] and wall[key] is None:
            raise ValueError(f"missing time for a successful {key}")
    if all(checks.values()):
        if row["stoppedAt"].strip() or not row["receipt"].strip() or any(wall[k] is None for k in TEMPLATE["elapsedSeconds"]):
            raise ValueError("completion requires paired receipts and every milestone")
    elif not row["stoppedAt"].strip():
        raise ValueError("record where the attempt stopped")
    for event in row["friction"]:
        if (not re.fullmatch("[a-z][a-z0-9-]{0,47}", event["code"])
                or not event["trigger"].strip() or not event["help"].strip()):
            raise ValueError("record the agreed issue code, trigger and help given")


def summarize(rows):
    deployed = [r for r in rows if r["elapsedSeconds"]["deploy"] is not None]
    counts = Counter(code for r in rows for code in {e["code"] for e in r["friction"]})
    ranked = sorted(counts.items(), key=lambda pair: (-pair[1], pair[0]))
    return {
        "started": len(rows),
        "deployed": len(deployed),
        "completed": sum(all(r["checks"].values()) for r in rows),
        "medianDeployWallSeconds": median(r["elapsedSeconds"]["deploy"] for r in deployed) if deployed else None,
        "medianDeployActiveSeconds": median(r["activeSeconds"]["deploy"] for r in deployed) if deployed else None,
        "frictionParticipants": dict(ranked),
    }


def report(rows):
    if not rows:
        raise ValueError("no independent attempts")
    seen = set()
    orders = set()
    for i, row in enumerate(rows, 1):
        try:
            validate(row)
        except (KeyError, AttributeError, TypeError, ValueError) as exc:
            raise ValueError(f"attempt {i} needs review ({exc})") from exc
        person = row["participant"].strip().casefold()
        pair = (person, row["framework"])
        position = (person, row["order"])
        if pair in seen or position in orders:
            raise ValueError("duplicate framework or position for one participant")
        seen.add(pair)
        orders.add(position)
    if any((p, n - 1) not in orders for p, n in orders if n > 1):
        raise ValueError("a previous attempt is missing")
    if len({r["snapshotHash"].lower() for r in rows}) != 1:
        raise ValueError("use the same starting snapshot")
    results = {}
    for framework in FRAMEWORKS:
        matching = [r for r in rows if r["framework"] == framework]
        results[framework] = {
            "all": summarize(matching),
            "first": summarize([r for r in matching if r["order"] == 1]),
            "orderCounts": [sum(r["order"] == n for r in matching) for n in (1, 2, 3)],
        }
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="private directory with one JSON file per started attempt")
    args = parser.parse_args()
    try:
        attempts = [json.loads(file.read_bytes()) for file in sorted(args.directory.glob("*.json"))]
        print(json.dumps(report(attempts), indent=2, allow_nan=False))
    except (OSError, ValueError) as error:
        parser.error(str(error))
