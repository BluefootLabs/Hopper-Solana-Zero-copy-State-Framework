"""Pack every image of this run and measure its deployment copies.

    deploy.py measure <hopper cli> <observer> <verifier> <run dir> <links dir> <out dir> <image dir>...
    deploy.py render
    deploy.py check

`measure` packs each image twice and runs both copies through the test VM.
The run dir is what `scripts/bench-framework-comparison.py --out` wrote. The
links dir holds the unstripped links `../gate-calls-2026-12-15/link.py`
builds. The image dirs hold the optional programs the earlier records name
by hash. It writes `deployments.json` into the out dir.

`render` writes `packed.md` from the `deployments.json` beside this file.
`check` holds that file and the table to the run's own results and to the
earlier record for every image that did not change.
"""
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LISTS = HERE.parent / "gate-calls-2026-12-15"
EARLIER = HERE.parent / "account-tail-2026-12-15"
OPTIONS = ["--compact-headers", "--fold-returns"]
SEED_WORD = b"counter"


def read(path):
    return json.loads(path.read_bytes())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def optional_rows():
    return read(LISTS / "extensions.json") + [read(LISTS / "pinocchio-permissions.json")]


def pack(cli, image, output, extra=()):
    run = subprocess.run([str(cli), "pack", *OPTIONS, *extra, str(image), str(output)],
                         capture_output=True, text=True)
    if run.returncode and "cannot relocate indirect calls" in run.stderr and not output.exists():
        return False
    if run.returncode:
        raise RuntimeError(run.stderr)
    return True


def observe(observer, image, row):
    """One run of `image` with the arguments the grid used for `row`."""
    env = dict(os.environ)
    env.pop("OBSERVER_COUNTER_SEED", None)
    if (row["case"], row.get("framework")) == ("counter", "hopper"):
        # The counter with no header derives from the word and its layout's
        # fingerprint, one constant that packing leaves in place.
        data = image.read_bytes()
        at = data.find(SEED_WORD)
        if at < 0 or data.find(SEED_WORD, at + 1) >= 0:
            raise ValueError("expected the seed word once in the Hopper counter")
        env["OBSERVER_COUNTER_SEED"] = data[at:at + 15].hex()
    run = subprocess.run([str(observer), "--so", str(image), *row["args"]],
                         capture_output=True, text=True, env=env)
    if run.returncode:
        raise RuntimeError(f"{row['case']}: {run.stderr[-800:]}")
    result = json.loads(run.stdout)
    assert result["bytes"] == image.stat().st_size
    layouts = {}
    for line in run.stderr.splitlines():
        if line.startswith("LAYOUT "):
            _, role, size, rent = line.split()
            layouts[role] = {"bytes": int(size), "minimumLamports": int(rent)}
    return {"layouts": layouts, "instructions": result["instructions"]}


def measure(cli, observer, verifier, build, links, out, optional):
    driver = runpy.run_path(str(ROOT / "scripts/bench-framework-comparison.py"))
    loaded = runpy.run_path(str(LISTS / "measure.py"))["loaded"]
    out.mkdir(parents=True, exist_ok=False)
    images = {digest(path): path for root in (build / "grid", build / "sbf", *optional)
              for path in root.rglob("*.so")}
    results = []

    def one(case, peer, sha, run, group):
        folder = out / group / case / str(len(results))
        folder.mkdir(parents=True)
        original = images[sha]
        folded, short = folder / "fold.so", folder / "short.so"
        pack(cli, original, folded)
        direct = pack(cli, original, short, ["--short-loads"])
        control = short if direct else folded
        link = links / ("relink-" + original.name)
        checker = not direct and link.exists()
        record = {"case": case, "peer": peer, "group": group, "source": sha, "indirect": not direct}
        candidate = control
        if direct or checker:
            candidate = folder / "candidate.so"
            extra = ["--short-loads", "--share-tails"]
            if checker:
                # The link holds the same loaded bytes with its relocation
                # records, which is what lets the write checker's calls move.
                assert loaded(link) == loaded(original)
                record["relocations"] = digest(link)
                extra.insert(1, "--gate-calls")
            pack(cli, link if checker else original, candidate, extra)
        for name, image in (("control", control), ("candidate", candidate)):
            record[name] = {"bytes": image.stat().st_size, "sha256": digest(image), **run(image)}
        results.append(record)

    for row in read(build / "flows.json"):
        one(row["case"], row["framework"], row["sha256"], lambda image, row=row: observe(observer, image, row), "grid")
    for row in optional_rows():
        one(row["case"], row["peer"], row["elfSha256"], lambda image, row=row: observe(observer, image, row), "optional")
    report = read(build / "results.json")
    for case, fixtures in driver["HOPPER_FIXTURES"].items():
        rows = zip([*fixtures, driver["REFERENCE_FIXTURES"][case]], report[case], strict=True)
        for fixture, row in rows:
            def local(image, case=case, fixture=fixture):
                data = driver["measure"](verifier, case, image, fixture)
                names = ["hello"] if case == "hello" else ["initialize", "increment"]
                layouts = {} if case == "hello" else {"counter": {
                    "bytes": data["account_size"], "minimumLamports": data["minimum_lamports"]}}
                return {"layouts": layouts, "instructions": [
                    {"name": name, "compute_units": data[name], "ok": True} for name in names]}
            one(case, row["label"], row["elf_sha256"], local, "local")
    (out / "deployments.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf8", newline="\n")
    print(len(results), "images measured")


NAMES = {
    "grid": {"hopper": "Hopper", "pinocchio": "Pinocchio", "pina": "Pina",
             "pina-alt": "Pina option", "quasar": "Quasar 0.2 release",
             "anchor_v1": "Anchor 1.2.2", "anchor_v2": "Anchor 2 RC4"},
    "optional": {"pinocchio-r2": "Pinocchio r2", "anchor_v1": "Anchor master",
                 "Anchor v2 anchor-next": "Anchor next", "Typhoon v0.3.0": "Typhoon 0.3.0"},
}


def copy_kind(row):
    if "relocations" in row:
        return "checker"
    return "folded" if row["indirect"] else "short"


def render(results):
    packed_member = read(LISTS / "pinocchio-permissions.json")["elfSha256"]
    lines = [
        "# Deployment copies of this run", "",
        "[The run](README.md) and [each pair of copies](deployments.json).", "",
        "Every image was packed with `hopper pack --compact-headers --fold-returns`.",
        "A copy marked `short` also took `--short-loads --share-tails`. One marked",
        "`folded` has an indirect call the shorter form cannot move, and kept the",
        "first copy. One marked `checker` was packed from a link that keeps its",
        "relocation records, so the calls into the write checker moved too.",
        "Instruction columns are compute units. Account cells are data bytes and",
        "minimum lamports. The r2 hello without checks only logs. The r2 treasury",
        "with packed permissions stores a member as Hopper does.",
    ]
    for case in ("hello", "counter", "vault", "treasury"):
        rows = []
        for row in results:
            if row["group"] == "local" or row["case"].removeprefix("checked-") != case:
                continue
            label = NAMES[row["group"]].get(row["peer"], row["peer"])
            if row["case"] == "checked-hello":
                label += " with checks"
            if row["source"] == packed_member:
                label += ", packed permissions"
            rows.append((label, copy_kind(row), row["candidate"]))
        lines += ["", "## " + case.title()]
        names = [step["name"] for step in rows[0][2]["instructions"]]
        for start in range(0, len(names), 5):
            head = names[start:start + 5]
            lines += ["", "| Framework | Copy | ELF bytes | " + " | ".join(head) + " |",
                      "|---|---|" + "---:|" * (len(head) + 1)]
            for label, kind, copy in rows:
                steps = copy["instructions"][start:start + 5]
                assert [step["name"] for step in steps] == head
                units = " | ".join(f"{step['compute_units']:,}" for step in steps)
                lines.append(f"| {label} | {kind} | {copy['bytes']:,} | {units} |")
        roles = list(rows[0][2]["layouts"])
        if roles:
            lines += ["", "| Account | " + " | ".join(roles) + " |", "|---|" + "---:|" * len(roles)]
            for label, _, copy in rows:
                cells = " | ".join(f"{copy['layouts'][role]['bytes']} / "
                                   f"{copy['layouts'][role]['minimumLamports']:,}" for role in roles)
                lines.append(f"| {label} | {cells} |")
    return "\n".join(lines) + "\n"


def check():
    results = read(HERE / "deployments.json")
    flows = read(HERE / "flows.json")
    report = read(HERE / "results.json")
    assert hashlib.sha256((HERE / "flows.json").read_bytes()).hexdigest() == report["peer_grid"]["flows_sha256"]
    sources = [(row["sha256"], row["case"], row["framework"], row) for row in flows]
    sources += [(row["elfSha256"], row["case"], row["peer"], row) for row in optional_rows()]
    for case, steps in (("hello", ["hello"]), ("counter", ["initialize", "increment"])):
        for row in report[case]:
            layouts = {} if case == "hello" else {"counter": {
                "bytes": row["account_size"], "minimumLamports": row["minimum_lamports"]}}
            sources.append((row["elf_sha256"], case, row["label"], {
                "bytes": row["bytes"], "layouts": layouts,
                "instructions": [{"name": name, "compute_units": row[name], "ok": True} for name in steps]}))
    assert len(results) == len(sources) == 58

    def no_increase(old, new):
        assert old["bytes"] >= new["bytes"] and old["layouts"] == new["layouts"]
        for a, b in zip(old["instructions"], new["instructions"], strict=True):
            assert a["name"] == b["name"] and a["ok"] and b["ok"]
            assert a["compute_units"] >= b["compute_units"], (a, b)

    earlier = {(row["group"], row["case"], row["peer"], row["source"]): row
               for row in read(EARLIER / "deployments.json")}
    unchanged = 0
    for (sha, case, peer, original), row in zip(sources, results, strict=True):
        assert (sha, case, peer) == (row["source"], row["case"], row["peer"])
        no_increase(original, row["control"])
        no_increase(row["control"], row["candidate"])
        if row["indirect"] and "relocations" not in row:
            assert row["control"] == row["candidate"]
        before = earlier.get((row["group"], case, peer, sha))
        if before is not None:
            # An image the earlier record packed packs to the same copy now.
            assert before["candidate"] == row["candidate"], (case, peer)
            unchanged += 1
    assert all(row["peer"].startswith("Hopper") or row["peer"] == "hopper"
               for row in results if (row["group"], row["case"], row["peer"], row["source"]) not in earlier)
    assert render(results) == (HERE / "packed.md").read_text(encoding="utf8")
    kinds = [copy_kind(row) for row in results]
    print(f"{len(results)} images: {kinds.count('short')} short, {kinds.count('folded')} folded, "
          f"{kinds.count('checker')} with the checker moved, {unchanged} equal to the earlier record")


if __name__ == "__main__":
    if sys.argv[1:2] == ["measure"] and len(sys.argv) >= 9:
        cli, observer, verifier, build, links, out, *optional = map(Path, sys.argv[2:])
        measure(cli, observer, verifier, build, links, out, optional)
    elif sys.argv[1:] == ["render"]:
        (HERE / "packed.md").write_text(render(read(HERE / "deployments.json")), encoding="utf8", newline="\n")
    elif sys.argv[1:] == ["check"]:
        check()
    else:
        raise SystemExit(__doc__)
