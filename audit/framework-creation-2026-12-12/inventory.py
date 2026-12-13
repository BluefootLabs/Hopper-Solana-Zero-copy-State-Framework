"""Run an inventory or reproduce the macro release set at the current lowering."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('out', type=Path)
    parser.add_argument('--release', action='store_true')
    args = parser.parse_args()
    source = args.source.resolve()
    base = Path(__file__).resolve().parents[1] / 'framework-baseline-2026-12-12' / 'paired-guard'
    rows = json.loads((base / 'program-sizes.json').read_bytes())
    assert len(rows) == 87
    report = []
    release = ['counter-hopper', 'vault-hopper', 'treasury-hopper', 'hello-hopper']
    rows.sort(key=lambda row: release.index(row['package']) if row['package'] in release else 10)
    for old in rows:
        name = old['package']
        if args.release and name not in release:
            continue
        dest = args.out.resolve() / name
        dest.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ, CARGO_NET_OFFLINE='true')
        cmd = ['cargo-build-sbf', '--manifest-path', source / old['manifest'],
               '--arch', 'v3', '--sbf-out-dir', dest, '--tools-version', 'v1.57']
        if args.release:
            cmd += ['--lto']
            env.update(json.loads((base / 'results.json').read_bytes())['release_profile'])
        cmd += ['--', '--locked', '-j', '3', '--offline']
        with (dest / 'build.log').open('wb') as log:
            subprocess.run(cmd, cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
        messages = (dest / 'build.log').read_bytes()
        if b'overflows the maximum allowed frame space' in messages or any(
                b'Stack offset' in line and b'exceeded' in line for line in messages.splitlines()):
            raise ValueError(f"Stack frame overflow in {name}")
        [elf] = dest.glob('*.so')
        row = dict(package=name, manifest=old['manifest'], controlBytes=old['candidateBytes'],
                   controlSha256=old['candidateSha256'], candidateBytes=elf.stat().st_size,
                   candidateSha256=sha(elf))
        report.append(row)
        (args.out / 'program-sizes.json').write_text(json.dumps(report, indent=2)+'\n', encoding='utf8')
        if args.release or len(report) % 10 == 0 or row['candidateBytes'] > row['controlBytes']:
            print(len(report), name, row['controlBytes'], row['candidateBytes'], flush=True)


if __name__ == '__main__':
    main()
