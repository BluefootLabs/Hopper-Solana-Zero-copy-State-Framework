"""Replay all calls, collecting the creation path with Mollusk register tracing."""
import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / 'framework-baseline-2026-12-12'
tools = runpy.run_path(str(HERE.parent / 'framework-cycle-2026-12-12/trace-gaps.py'))
read, digest, trace = (tools[k] for k in ('read','digest','one_trace'))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('observer', 'release', 'r2', 'out'):
        parser.add_argument('--' + key, type=Path, required=True)
    args = parser.parse_args()
    result = []
    rows = [r for r in read(args.release / 'flows.json') if r['framework'] == 'hopper']
    rows += read(BASE / 'r2.json')['rows']
    for row in rows:
        case, peer = row['case'], row['framework']
        if case not in ('vault', 'counter', 'treasury'):
            continue
        elf = (args.release / 'grid' / case / peer / f'{case}_hopper.so' if peer == 'hopper'
               else args.r2 / case / f'{case}_pinocchio.so')
        assert digest(elf) == row['sha256']
        folder = args.out / case / peer
        folder.mkdir(parents=True, exist_ok=False)
        command = [args.observer, '--so', elf, *row['args']]
        env = dict(os.environ, SBF_TRACE_DIR=str(folder.resolve()), SBF_TRACE_DISASSEMBLE='1')
        proc = subprocess.run(command, env=env, check=True, capture_output=True, text=True)
        assert json.loads(proc.stdout)['instructions'] == row['instructions']
        step = row['instructions'][0]
        sub = folder / '00'
        assert int((sub / 'meter.txt').read_text()) == step['compute_units']
        record = trace(sub, digest(elf), row['args'][row['args'].index('--program-id')+1])
        result.append(dict(case=case, peer=peer, elf=row['sha256'], cu=step['compute_units'],
                           wire=(sub / 'instruction.bin').read_bytes().hex(), **record))
        print(case, peer, step['compute_units'], record['steps'])
    (args.out / 'traces.json').write_text(json.dumps(dict(observer=digest(args.observer),
        mollusk='0.14.0', traces=result), indent=2)+'\n', encoding='utf8')


if __name__ == '__main__':
    main()
