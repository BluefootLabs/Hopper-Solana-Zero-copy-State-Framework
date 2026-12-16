"""Check the actual gate link and refusals before writing deployment copies."""
import json
from pathlib import Path
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory

from measure import digest, loaded, package


def mutations(b):
    section_table, = struct.unpack_from("<Q", b, 40)
    count, = struct.unpack_from("<H", b, 60)
    sections = [struct.unpack_from("<IIQQQQIIQQ", b, section_table + 64 * i)
                for i in range(count)]
    text = next(s for s in sections if s[3] == 1 << 32 and s[1] == 1)
    rel = next(s for s in sections if s[1] == 9 and sections[s[7]] == text)
    records = range(rel[4], rel[4] + rel[5], 16)
    def change(i, mask=1):
        copy = bytearray(b)
        copy[i] ^= mask
        return bytes(copy)
    def pc(r):
        return text[4] + struct.unpack_from("<Q", b, r)[0] - text[3]
    wide = next(i for i in records if b[i+8] == 1 and b[pc(i)+12] == 1)
    direct = next(i for i in records if b[i+8] == 10)
    yield "misaligned site", change(wide)
    yield "unknown relocation", change(wide+8, 16)
    yield "wrong callback address", change(pc(wide)+4, 8)
    yield "wrong direct target", change(pc(direct)+4, 8)
    yield "unknown checker symbol", change(b.index(b"12SbfGateState17install_with_args"))
    yield "wrong checker slot", b.replace(bytes.fromhex("080000000000000003000000"),
                                          bytes.fromhex("100000000000000003000000"))
    copy = bytearray(b)
    end = rel[4] + rel[5]
    copy[wide:end-16] = b[wide+16:end]
    struct.pack_into("<Q", copy, section_table + sections.index(rel)*64 + 32, rel[5]-16)
    yield "missing callback relocation", bytes(copy)
    yield "no sections", b[:text[4] + text[5]]


def main(cli, links, build, out):
    out.mkdir(parents=True, exist_ok=False)
    linked = {}
    failures = {}
    for path in sorted(links.glob("relink-*.so")):
        name = path.name.removeprefix("relink-")
        raw = build / name
        if not raw.is_file():
            continue
        assert loaded(raw) == loaded(path)
        package(cli, raw, out / name)
        packed = out / ("packed-" + name)
        package(cli, path, packed, True, True, True)
        linked[name] = {"compiler": digest(raw), "link": digest(path),
                        "folded": digest(out / name), "packed": digest(packed)}
        if name != "hopper_runtime_gate_fixture.so":
            continue
        with TemporaryDirectory(dir=out) as temp:
            src = Path(temp) / "test.so"
            dest = Path(temp) / "deployment.so"
            for what, data in mutations(path.read_bytes()):
                src.write_bytes(data)
                run = subprocess.run([cli, "pack", "--short-loads", "--gate-calls",
                                      "--share-tails", src, dest], text=True, capture_output=True)
                assert run.returncode == 1 and not dest.exists(), what
                failures[what] = run.stderr.strip()
    assert len(failures) == 8 and len(linked) == 2
    (out / "refusals.json").write_text(
        json.dumps(dict(links=linked, refusals=failures), indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main(*map(Path, sys.argv[1:]))
