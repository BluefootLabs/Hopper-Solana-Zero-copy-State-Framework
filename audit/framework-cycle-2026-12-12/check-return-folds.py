"""Check every changed instruction against its original path in each deployment image."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess


EXIT = bytes.fromhex("9500000000000000")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def certify(before, after):
    assert len(before) == len(after)
    phoff = struct.unpack_from("<Q", before, 32)[0]
    entsize, count = struct.unpack_from("<HH", before, 54)
    assert (phoff, entsize) == (64, 56)
    restored = bytearray(after)
    changed = 0
    for index in range(count):
        kind, flags, offset, _, _, size = struct.unpack_from("<IIQQQQ", before, phoff + index * entsize)
        if (kind, flags) != (1, 1):
            continue
        assert size % 8 == 0
        text = before[offset:offset+size]
        words = [text[i:i+8] for i in range(0, size, 8)]
        starts = set()
        pc = 0
        while pc < len(words):
            starts.add(pc)
            pc += 2 if words[pc][0] == 0x18 else 1
        assert pc == len(words)
        for pc, word in enumerate(words):
            pos = offset + 8 * pc
            if word == after[pos:pos+8]:
                continue
            assert after[pos:pos+8] == EXIT and pc in starts
            seen = set()
            target = pc
            while words[target] != EXIT:
                assert target in starts and target not in seen
                seen.add(target)
                op, regs, delta, imm = struct.unpack("<BBhi", words[target])
                assert (op, regs, imm) == (0x05, 0, 0)
                target += delta + 1
                assert target in starts
            restored[pos:pos+8] = word
            changed += 1
    assert restored == before
    return changed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("matrix", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    rows = json.loads((root / "framework-baseline-2026-12-11/program-matrix.json").read_bytes())
    report = []
    for row in rows:
        name = row["package"]
        [src] = (args.matrix / name).glob("*.so")
        assert sha(src.read_bytes()) == row["candidateSha256"]
        folder = args.output / name
        folder.mkdir(parents=True, exist_ok=False)
        plain, folded, repeated = [folder / path for path in ("packed.so", "folded.so", "repeated.so")]
        for flags, source, destination in [([],src,plain), (["--fold-returns"],src,folded),
                                            (["--fold-returns"],folded,repeated)]:
            subprocess.run([args.cli, "pack", *flags, source, destination], capture_output=True, check=True)
        binary = folded.read_bytes()
        assert binary == repeated.read_bytes()
        changed = certify(plain.read_bytes(), binary)
        report.append(dict(package=name, inputSha256=row["candidateSha256"], foldedSha256=sha(binary),
                           packedBytes=len(binary), certifiedReplacements=changed))
    assert len(report) == 87
    (args.output / "matrix.json").write_text(json.dumps(report, indent=2)+"\n", encoding="utf-8")
    print(len(report), "images,", sum(r["certifiedReplacements"] for r in report), "verified edits")


if __name__ == "__main__":
    main()
