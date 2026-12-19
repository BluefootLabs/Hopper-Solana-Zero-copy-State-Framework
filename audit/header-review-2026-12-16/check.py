"""Check the December 16 replay against the pinned runs and render the two scorecards."""
import argparse
from collections import defaultdict
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
FORMS = HERE.parent / "header-forms-2026-12-16"
TAIL = HERE.parent / "account-tail-2026-12-15"
NAMES = {
    "hopper": "Hopper", "pinocchio": "Pinocchio", "pina": "Pina",
    "pina-alt": "Pina option", "quasar": "Quasar 0.2 release",
    "anchor_v1": "Anchor 1.2.2", "anchor_v2": "Anchor 2 RC4",
    "pinocchio-r2": "Pinocchio r2", "Typhoon v0.3.0": "Typhoon 0.3.0",
    "Typhoon main": "Typhoon main", "Anchor v2 anchor-next": "Anchor next",
    "Quasar master": "Quasar master",
}


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def replay(folder):
    for name in ("builds.json", "flows.json", "results.json"):
        actual, saved = read(folder / name), read(FORMS / name)
        if name == "results.json":
            for key in ("generated", "source_commit", "source_tree_clean"):
                actual.pop(key)
                saved.pop(key)
        assert actual == saved, name


def verify_devnet():
    import time
    from urllib.error import HTTPError
    from urllib.request import Request, urlopen

    def rpc(method, params):
        message = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        req = Request("https://api.devnet.solana.com", data=json.dumps(message).encode(),
                      headers={"Content-Type": "application/json"})
        for attempt in range(4):
            try:
                with urlopen(req, timeout=20) as response:
                    reply = json.load(response)
                break
            except HTTPError as exc:
                if exc.code != 429 or attempt == 3:
                    raise
                delay = exc.headers.get("Retry-After", "")
                time.sleep(int(delay) if delay.isdigit() else 5 * 2**attempt)
        if "error" in reply:
            raise ValueError(reply["error"])
        return reply["result"]

    receipt = read(FORMS / "devnet.json")
    assert rpc("getGenesisHash", []) == receipt["genesisHash"]
    rows = [tx for lane in receipt["lanes"].values() for tx in lane["transactions"]]
    signatures = [row["signature"] for row in rows]
    assert len(set(signatures)) == len(rows) == 51
    statuses = rpc("getSignatureStatuses", [signatures, {"searchTransactionHistory": True}])
    assert len(statuses["value"]) == len(rows)
    for row, status in zip(rows, statuses["value"]):
        assert status and status["confirmationStatus"] == "finalized", row["name"]
        assert (status["slot"], status["err"]) == (row["slot"], row["error"])
        tx = rpc("getTransaction", [row["signature"], {
            "commitment": "finalized", "encoding": "json", "maxSupportedTransactionVersion": 1,
        }])
        assert tx and tx["transaction"]["signatures"][0] == row["signature"]
        assert (tx["slot"], tx["meta"]["err"], tx["meta"]["computeUnitsConsumed"]) == (
            row["slot"], row["error"], row["computeUnits"]), row["name"]
        time.sleep(1.25)
    print(len(rows), "finalized signatures, slots, errors and CU match", statuses["context"])


def verify_evidence(check_source):
    import hashlib

    def digest(path):
        return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()

    data = read(HERE / "verification.json")
    measured = data["measurement"]
    assert digest(FORMS / "flows.json") == measured["normalizedFlowsSha256"]
    assert digest(FORMS / "builds.json") == measured["normalizedBuildsSha256"]
    assert data["base"] == measured["comparisonRuns"]["clean"]["source_commit"]
    if check_source:
        for name, expected in data["changedRustAndCargoInputsSha256LF"].items():
            assert digest(HERE.parents[1] / name) == expected, name
    receipt = read(FORMS / "devnet.json")
    assert data["stipend"]["previousElfSha256"] == receipt["lanes"]["stipend"]["program"]["elfSha256"]
    cases = read(HERE / "counter-cases.json")
    for key, count in (("counter-frame", 114), ("any-bump", 64)):
        assert len(cases[key]) == len({r["case"] for r in cases[key]}) == count
        assert all(r["candidateCu"] == r["controlCu"] for r in cases[key])
    bound = {r["case"]: r["result"] for r in cases["counter-frame"]}
    assert bound["unbound address"] == "Err(InvalidSeeds)"
    assert bound["extra account byte"] == "Err(InvalidAccountData)"
    for bit in range(8):
        mask = 1 << bit
        for byte in range(8):
            assert bound[f"bound byte {byte}, mask {mask:#04x}"] == "Err(InvalidSeeds)"
        tags = [r for r in cases["any-bump"] if r["case"].endswith(f" tag {mask:#04x}")]
        assert len(tags) == 4 and all(r["result"] == "Err(InvalidAccountData)" for r in tags)
    print("178 counter cases match, including 64 bound seed bits and 32 final tag mutations")


def compare():
    grid = read(FORMS / "flows.json")
    extras = read(TAIL / "extensions.json")
    rows = [(NAMES[row["framework"]], row) for row in grid]
    for row in extras:
        label = "Anchor master" if row["peer"] == "anchor_v1" else NAMES[row["peer"]]
        if row["case"] == "checked-hello":
            label += " with checks"
        rows.append((label, row))
    rows += [("Pinocchio r2 permissions", read(TAIL / "pinocchio-permissions.json")),
             ("Pinocchio r2 paired", read(TAIL / "pinocchio-pair.json"))]
    copies = [c for c in read(FORMS / "deployments.json") if c["group"] != "local"]
    copies.append(read(TAIL / "pinocchio-pair-packed.json"))
    assert len(grid) == 28 and len(rows) == len(copies) == 49
    cases = defaultdict(list)
    for (label, row), copy in zip(rows, copies):
        assert row.get("sha256", row.get("elfSha256")) == copy["source"]
        packed = copy["candidate"]
        assert row["layouts"] == packed["layouts"]
        for data in row["layouts"].values():
            assert data["minimumLamports"] == (128 + data["bytes"]) * 2575
        for build in (row, packed):
            assert all(i["ok"] for i in build["instructions"])
        case = "hello" if row["case"] == "checked-hello" else row["case"]
        cases[case].append((label, row, packed))
    return cases


def table(out, header, lines):
    out.extend(["", "| " + " | ".join(header) + " |", "|---|" + "---:|" * (len(header) - 1)])
    out.extend("| " + " | ".join(line) + " |" for line in lines)
    out.append("")


def render(cases, index):
    title = "Compiler output" if index == 1 else "Deployment copies"
    out = [f"# {title} on Agave 4.5.0", "",
           "[Verification and build pins](README.md) · [Compiler output](scorecard.md) · [Deployment copies](packed.md)",
           "",
           "Each instruction column gives CU. Account columns show bytes / rent-exempt lamports on the measured path. "
           "The short proposal stores both values in six bytes. The wider form uses ten more bytes.",
           "",
           "The first seven rows per program are the pinned grid. The remaining rows use the earlier peer measurements. "
           "Deployment results are retained by source ELF hash. The permissions and paired rows are local r2 controls. "
           "Only available workloads are shown.",
           "",
           "Hopper hello checks the selector, account count and signer. The plain Pinocchio and r2 hello programs only log. "
           "The checked r2 control uses the same validations as Hopper."]
    cu = sizes = accounts = 0
    for name, records in cases.items():
        out += ["", "## " + name.title()]
        entries = [(record[0], record[index]) for record in records]
        assert entries[0][0] == "Hopper"
        steps = [i["name"] for i in entries[0][1]["instructions"]]
        assert all([i["name"] for i in r["instructions"]] == steps for _, r in entries)
        sizes += entries[0][1]["bytes"] == min(r["bytes"] for _, r in entries)
        costs = [[i["compute_units"] for i in r["instructions"]] for _, r in entries]
        cu += sum(col[0] == min(col) for col in zip(*costs))
        for start in range(0, len(steps), 5):
            headers = [s.replace("_", " ") for s in steps[start:start + 5]]
            table(out, ["Framework", "ELF bytes", *headers],
                  [[label, f"{r['bytes']:,}", *[f"{n:,}" for n in cost[start:start + 5]]]
                   for (label, r), cost in zip(entries, costs)])
        keys = list(entries[0][1]["layouts"])
        if keys:
            accounts += sum(entries[0][1]["layouts"][k]["bytes"] == min(
                r["layouts"][k]["bytes"] for _, r in entries) for k in keys)
            table(out, ["Framework", *[k.title() for k in keys]],
                  [[label, *[f"{r['layouts'][k]['bytes']:,} / {r['layouts'][k]['minimumLamports']:,}"
                              for k in keys]] for label, r in entries])
    assert (cu, sizes, accounts) == (16, 3, 5)
    out.insert(2, f"Hopper leads or ties on **{cu}/17** instructions, **{sizes}/4** ELF sizes and **{accounts}/5** account sizes.\n")
    return "\n".join(out).strip() + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--run", type=Path, action="append", default=[])
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--devnet", action="store_true", help="read historical transactions from public RPC")
    parser.add_argument("--source", action="store_true", help="check the reviewed Rust and Cargo file hashes")
    args = parser.parse_args()
    verify_evidence(args.source)
    if args.devnet:
        verify_devnet()
    for folder in args.run:
        replay(folder)
    cases = compare()
    for index, name in enumerate(("scorecard.md", "packed.md"), 1):
        expected = render(cases, index)
        if args.write:
            (HERE / name).write_text(expected, encoding="utf-8", newline="\n")
        assert (HERE / name).read_text(encoding="utf-8") == expected
        print(name, "49 programs, 16/17 CU, 3/4 ELF, 5/5 account sizes")
