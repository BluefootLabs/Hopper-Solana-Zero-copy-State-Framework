"""Measure forward branch threading under an established unsigned bound."""

import argparse
import hashlib
import json
import operator
from pathlib import Path
import runpy
import struct


RELATIONS = {0x15: operator.eq, 0x25: operator.gt, 0x35: operator.ge,
             0x55: operator.ne, 0xa5: operator.lt, 0xb5: operator.le}
MAX_U64 = (1 << 64) - 1
INSN = struct.Struct("<BBhi")


def consequence(first, second):
    """Check all truth regions separated by the two immediate constants."""
    op, reg, _, imm = first
    other, other_reg, _, other_imm = second
    if (op not in RELATIONS or other not in RELATIONS or reg != other_reg
            or reg > 10 or min(imm, other_imm) < 0):
        return None
    witnesses = {0, MAX_U64}
    for bound in (imm, other_imm):
        witnesses.update(range(max(0, bound - 1), bound + 2))
    outcomes = {RELATIONS[other](x, other_imm) for x in witnesses if RELATIONS[op](x, imm)}
    return outcomes.pop() if len(outcomes) == 1 else None


def rewrite(image):
    assert image[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<I", image, 48) == (3,)
    result = bytearray(image)
    ph, = struct.unpack_from("<Q", image, 32)
    stride, count = struct.unpack_from("<HH", image, 54)
    edits = []
    for index in range(count):
        kind, flags, start, _, _, size = struct.unpack_from("<IIQQQQ", image, ph + stride * index)
        if (kind, flags) != (1, 1):
            continue
        assert size % 8 == 0
        words = list(INSN.iter_unpack(image[start:start + size]))
        starts = set()
        pc = 0
        while pc < len(words):
            starts.add(pc)
            pc += 2 if words[pc][0] == 0x18 else 1
        assert pc == len(words)
        for pc in sorted(starts):
            first = words[pc]
            if first[0] not in RELATIONS or first[2] < 0:
                continue
            old = pc + 1 + first[2]
            dest = old
            while dest in starts:
                second = words[dest]
                truth = consequence(first, second)
                if truth is None:
                    break
                successor = dest + 1 + (second[2] if truth else 0)
                if successor <= dest or successor not in starts:
                    break
                dest = successor
            if dest != old and dest - pc - 1 <= 32767:
                struct.pack_into("<h", result, start + pc * 8 + 2, dest - pc - 1)
                edits.append(dict(segment=index, pc=pc, oldTarget=old, target=dest))
    return bytes(result), edits


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("observer", "compact_images", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    study = Path(__file__).resolve().parents[1]
    read = lambda path: json.loads(path.read_bytes())
    sha = lambda data: hashlib.sha256(data).hexdigest()
    baseline = read(study / "compact-headers.json")
    fixtures = {(r["case"], r["peer"]): r for r in read(study / "deployment-flows.json")["rows"]}
    measure = runpy.run_path(str(study / "fold-returns.py"))["measure"]
    assert sha(args.observer.read_bytes()) == baseline["observerSha256"]
    rows = []
    for row in baseline["comparison"]:
        key = row["case"], row["peer"]
        for mode in ("packed", "folded"):
            directory = Path(mode, "grid", *key)
            [source] = (args.compact_images / directory).glob("*.so")
            orig = source.read_bytes()
            assert sha(orig) == row[mode]["compactSha256"]
            image, edits = rewrite(orig)
            assert len(orig) == len(image)
            dest = args.output / directory / source.name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(image)
            steps, layouts = measure(args.observer, dest, fixtures[key]["args"])
            assert layouts == row["layouts"]
            pairs = []
            for before, after in zip(row[mode]["instructions"], steps, strict=True):
                assert after["ok"] and before["name"] == after["name"]
                pairs.append(dict(name=after["name"], before=before["compute_units"], after=after["compute_units"]))
            rows.append(dict(case=key[0], peer=key[1], mode=mode, bytes=len(image),
                             inputSha256=sha(orig), outputSha256=sha(image), edits=edits,
                             instructions=pairs, layouts=layouts))
    assert len(rows) == 84
    report = dict(observerSha256=baseline["observerSha256"], rows=rows)
    (args.output / "measurements.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
    for mode in ("packed", "folded"):
        selected = [r for r in rows if r["mode"] == mode]
        print(mode, sum(len(r["edits"]) for r in selected), "edits",
              [(r["case"], r["peer"], p) for r in selected for p in r["instructions"] if p["before"] != p["after"]])


if __name__ == "__main__":
    main()
