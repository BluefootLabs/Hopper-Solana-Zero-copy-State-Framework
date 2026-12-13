"""Account for every byte in the three stateful v3 images and the observed paths."""
import argparse
from collections import Counter
import json
from pathlib import Path
import runpy
import struct

HERE = Path(__file__).resolve().parent
methods = runpy.run_path(str(HERE / 'trace.py'))
read, digest, trace = (methods[k] for k in ('read', 'digest', 'trace'))


def segments(image):
    elf = image.read_bytes()
    assert elf[:6] == b'\x7fELF\x02\x01'
    offset = struct.unpack_from('<Q', elf, 32)[0]
    size, count = struct.unpack_from('<HH', elf, 54)
    loads = {}
    for i in range(count):
        kind, flags, at, _, _, n, mem, _ = struct.unpack_from('<II6Q', elf, offset + size * i)
        if kind == 1:
            assert flags not in loads and n == mem and at + n <= len(elf)
            loads[flags] = elf[at:at+n]
    assert set(loads) == {1, 4} and len(loads[1]) % 8 == 0
    return loads[1], len(loads[4]), len(elf) - sum(map(len, loads.values()))


def analyze(row, image, folder):
    code, data, container = segments(image)
    sha = digest(image)
    assert row['sha256'] == sha and row['bytes'] == image.stat().st_size
    program_id = row['args'][row['args'].index('--program-id') + 1]
    calls, seen, shared = [], set(), set()
    for step in sorted(p for p in folder.iterdir() if p.is_dir()):
        rec = trace(step, sha, program_id)
        [identity] = [p for p in step.glob('*.program_id') if p.read_text() == program_id]
        raw = identity.with_suffix('.insns').read_bytes()
        slots = set()
        for i, (pc, asm) in enumerate(rec['execution']):
            assert code[8*pc:8*pc+8] == raw[8*i:8*i+8], (image, pc)
            slots.add(pc)
            # A 64-bit immediate occupies another eight-byte instruction slot.
            if asm.startswith('lddw '):
                assert code[8*pc] == 0x18 and 8*pc+16 <= len(code)
                slots.add(pc+1)
        shared.update(seen & slots)
        seen.update(slots)
        calls.append(dict(sequence=step.name, wire=(step / 'instruction.bin').read_bytes().hex(),
                          cu=int((step / 'meter.txt').read_text()), distinctBytes=8*len(slots),
                          traceSha256=rec['instructionBytesSha256']))
    assert len(calls) >= len(row['instructions'])
    outside = Counter()
    pc = 0
    while pc * 8 < len(code):
        opcode = code[pc * 8]
        slots = 2 if opcode == 0x18 else 1
        assert all((pc + i in seen) == (pc in seen) for i in range(slots))
        if pc not in seen:
            outside[f'0x{opcode:02x}'] += 8 * slots
        pc += slots
    assert sum(outside.values()) + 8 * len(seen) == len(code)
    return dict(case=row['case'], peer=row['framework'], sha256=sha, bytes=row['bytes'],
                container=container, readOnly=data, code=len(code), observed=8*len(seen),
                observedInMultipleCalls=8*len(shared), outsideFlow=len(code)-8*len(seen),
                outsideBytesByOpcode=dict(sorted(outside.items())), calls=calls)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('release', 'r2', 'traces', 'out'):
        parser.add_argument('--' + key, type=Path, required=True)
    args = parser.parse_args()
    rows = [r for r in read(args.release / 'flows.json') if r['framework'] == 'hopper']
    rows += read(methods['BASE'] / 'r2.json')['rows']
    result = []
    for row in rows:
        case, peer = row['case'], row['framework']
        if case not in ('counter', 'vault', 'treasury'):
            continue
        image = (args.release / 'grid' / case / peer / f'{case}_hopper.so' if peer == 'hopper'
                 else args.r2 / case / f'{case}_pinocchio.so')
        result.append(analyze(row, image, args.traces / case / peer))
        print(case, peer, {k: v for k, v in result[-1].items() if isinstance(v, int)})
    assert len(result) == 6
    args.out.write_text(json.dumps(result, indent=2) + '\n', encoding='utf8', newline='\n')


if __name__ == '__main__':
    main()
