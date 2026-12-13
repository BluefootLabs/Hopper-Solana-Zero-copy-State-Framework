"""Compare loadable bytes, program addresses and VM outcomes after ELF header compaction."""

import argparse
import hashlib
import json
from pathlib import Path
import runpy
import struct
import subprocess


def sha(data):
    return hashlib.sha256(data).hexdigest()


def certify(original, compact):
    ph = struct.Struct("<IIQQQQQQ")
    def headers(image):
        start, = struct.unpack_from("<Q", image, 32)
        stride, count = struct.unpack_from("<HH", image, 54)
        assert start == 64 and stride == ph.size
        return [ph.unpack_from(image, start + i * stride) for i in range(count)]

    before, after = headers(original), headers(compact)
    assert len(after) <= len(before) and len(after) >= 1
    assert all(not any(entry) for entry in before[len(after):])
    assert original[:56] == compact[:56] and original[58:64] == compact[58:64]
    assert original[64 + ph.size*len(before):] == compact[64 + ph.size*len(after):]
    saved = ph.size * (len(before) - len(after))
    assert saved == len(original) - len(compact)
    segments = []
    for a,b in zip(before, after):
        if a[0] != 1:
            assert a == b
            continue
        assert a[:2] == b[:2] and a[3:] == b[3:] and a[2] == b[2] + saved
        data = original[a[2]:a[2]+a[5]]
        assert len(data) == a[5] and data == compact[b[2]:b[2]+b[5]]
        segments.append(dict(flags=a[1], virtualAddress=a[3], bytes=len(data), sha256=sha(data)))
    return dict(beforeBytes=len(original), afterBytes=len(compact), bytesSaved=saved,
                compactSha256=sha(compact), segments=segments)


def pack(cli, source, output, *flags):
    output.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([cli, "pack", *flags, source, output], check=True, capture_output=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("cli", "observer", "deployments", "return_matrix", "output"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    measure = runpy.run_path(str(here / "fold-returns.py"))["measure"]
    expected = json.loads((here / "deployment-flows.json").read_bytes())
    assert sha(args.observer.read_bytes()) == expected["observerSha256"]
    results = []
    for row in expected["rows"]:
        case, peer = row["case"], row["peer"]
        result = dict(case=case, peer=peer, layouts=row["layouts"])
        for mode in ("packed", "folded"):
            folder = Path(mode) / "grid" / case / peer
            [source] = (args.deployments / folder).glob("*.so")
            dest = args.output / folder / source.name
            assert sha(source.read_bytes()) == row[mode + "Sha256"]
            pack(args.cli, source, dest, "--compact-headers")
            result[mode] = certify(source.read_bytes(), dest.read_bytes())
            steps, layouts = measure(args.observer, dest, row["args"])
            assert layouts == row["layouts"]
            assert [(step["name"], step["compute_units"]) for step in steps] == [
                (step["name"], step[mode+"Cu"]) for step in row["instructions"]]
            result[mode]["instructions"] = steps
        results.append(result)
    matrix = []
    for row in json.loads((here / "deployment-matrix.json").read_bytes()):
        name = row["package"]
        src = args.return_matrix / name
        dest = args.output / "matrix" / name
        before = (src / "folded.so").read_bytes()
        assert sha(before) == row["foldedSha256"]
        pack(args.cli, src / "packed.so", dest / "both.so", "--fold-returns", "--compact-headers")
        after = (dest / "both.so").read_bytes()
        verified = certify(before, after)
        pack(args.cli, dest / "both.so", dest / "repacked.so", "--compact-headers", "--fold-returns")
        assert (dest / "repacked.so").read_bytes() == after
        matrix.append(dict(package=name, foldedSha256=row["foldedSha256"], **verified))
    report = dict(cliSha256=sha(args.cli.read_bytes()), observerSha256=expected["observerSha256"],
                  comparison=results, matrix=matrix)
    (args.output / "results.json").write_text(json.dumps(report,indent=2)+"\n",encoding="utf8")
    print(len(results), "paired deployments;", len(matrix), "verified matrix programs")


if __name__ == "__main__":
    main()
