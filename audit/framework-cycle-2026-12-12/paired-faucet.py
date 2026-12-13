"""Run the same Drift faucet upgrade on two private ledgers with identical test identities."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("reference", "caller", "packed", "folded", "output"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    study = Path(__file__).resolve().parent
    driver = study.parent / "port-verification-2026-12-11/upgrade-drift.cjs"
    assert not args.output.exists()
    assert args.packed.stat().st_size == args.folded.stat().st_size
    receipts = {}
    with TemporaryDirectory() as tmp:
        seed = Path(tmp) / "seed"
        seed.write_bytes(os.urandom(32))
        env = dict(os.environ, HOPPER_TEST_PAIR_SEED=str(seed))
        for mode in ("packed", "folded"):
            output = Path(tmp) / (mode + ".json")
            program = getattr(args, mode)
            subprocess.run(["node", driver, args.reference, program, output, args.caller], env=env, check=True)
            receipt = json.loads(output.read_bytes())
            assert receipt["hopperSha256"] == digest(program)
            assert receipt["referenceSha256"] == digest(args.reference)
            assert receipt["callerSha256"] == digest(args.caller)
            receipts[mode] = receipt
    left, right = (receipts[k] for k in ("packed", "folded"))
    for field in ("validator", "sdk", "program", "referenceSha256", "caller", "callerSha256", "callerFreeze",
                  "config", "mint", "recipient", "snapshots", "subscriptions"):
        assert left[field] == right[field], field
    assert left["callerFreeze"]["authority"] == "none"
    assert [r["balance"] for r in left["notifications"]] == ["513", "1026"]
    for receipt in (left, right):
        assert [r["balance"] for r in receipt["snapshots"]] == ["0", "513", "513", "1026", "1026"]
        assert len(receipt["transactions"]) == 4
    assert [(r["balance"], r["sha256"]) for r in left["notifications"]] == [
        (r["balance"], r["sha256"]) for r in right["notifications"]]
    results = []
    for a, b in zip(left["transactions"], right["transactions"]):
        for field in ("step", "wire", "cpi"):
            assert a.get(field) == b.get(field)
        if a["step"].startswith("original"):
            assert a["cu"] == b["cu"]
        results.append(dict(step=a["step"], packedCu=a["cu"], foldedCu=b["cu"]))
    report = dict(driverSha256=digest(driver), deploymentBytes=args.packed.stat().st_size,
                  comparison=results, receipts=receipts)
    with args.output.open("x", encoding="utf8") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    print(json.dumps(results))


if __name__ == "__main__":
    main()
