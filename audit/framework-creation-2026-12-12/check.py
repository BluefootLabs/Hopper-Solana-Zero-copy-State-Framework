"""Check both creation trials against the previous accepted builds."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / 'framework-baseline-2026-12-12'
CONTROL = BASE / 'paired-guard'
comparison = runpy.run_path(str(BASE / 'check-comparison.py'))['comparison']


def read(path):
    return json.loads(path.read_bytes())


def check_builds(trial):
    old, control, previous = comparison(str(CONTROL) + '/')
    new, rows, variants = comparison(str(trial) + '/')
    for key in ('toolchain', 'release_profile', 'lockfile_sha256', 'source_commit', 'mollusk'):
        assert old[key] == new[key], key
    assert old['peer_grid']['fixture_commit'] == new['peer_grid']['fixture_commit']
    assert control.keys() == rows.keys() and previous.keys() == variants.keys()
    source = read(trial / 'source.json')
    assert source['base'] == new['source_commit']
    assert source['patchSha256'] == hashlib.sha256((trial / 'change.patch').read_bytes()).hexdigest()
    for name, before in previous.items():
        after = variants[name]
        for key in before:
            if key in ('bytes', 'initialize', 'increment', 'hello'):
                assert after[key] <= before[key], (name, key)
            elif key != 'elf_sha256':
                assert after[key] == before[key], (name, key)
    changes = []
    for key, row in rows.items():
        before = control[key]
        if key[1] != 'hopper':
            assert row == before, key
            continue
        assert row['layouts'] == before['layouts'] and row['args'] == before['args']
        assert row['bytes'] <= before['bytes'], key
        for a, b in zip(before['instructions'], row['instructions'], strict=True):
            assert a['name'] == b['name'] and b['ok']
            changes.append(b['compute_units'] - a['compute_units'])
    assert len(changes) == 17 and max(changes) <= 0
    original = {r['package']: r for r in read(CONTROL / 'program-sizes.json')}
    inventory = read(trial / 'program-sizes.json')
    assert len(inventory) == len(original) == len({r['package'] for r in inventory}) == 87
    sizes = {}
    for r in inventory:
        previous_row = original[r['package']]
        assert previous_row['manifest'] == r['manifest']
        for field in ('Sha256', 'Bytes'):
            assert previous_row['candidate' + field] == r['control' + field]
        sizes[r['package']] = r['candidateBytes'] - r['controlBytes']
    growth = {name: n for name, n in sizes.items() if n > 0}
    expected = {'hopper-once': 24, 'hopper-one-of-fixture': 8, 'hopper-ticket-ranges': 120}
    assert growth == (expected if trial.name == 'byte' else {}), growth
    assert sum(x < 0 for x in changes) == 5
    print(trial.name, 'CU deltas', changes, 'growth', growth, 'inventory delta', sum(sizes.values()))


def check_modes(trial):
    for name in ('deployments.json', 'variants.json'):
        control, new = read(CONTROL / name), read(trial / name)
        for k in control.keys() - {'rows'}:
            assert control[k] == new[k]
        for a, b in zip(control['rows'], new['rows'], strict=True):
            assert a['case'] == b['case']
            if 'peer' in a:
                if a['peer'] != 'hopper':
                    assert a == b
                    continue
                assert a['peer'] == b['peer'] and a['layouts'] == b['layouts']
            for mode in ('packed', 'folded'):
                old, current = a[mode], b[mode]
                assert current['bytes'] <= old['bytes']
                if 'instructions' in old:
                    for x, y in zip(old['instructions'], current['instructions'], strict=True):
                        assert x['name'] == y['name'] and y['ok']
                        assert y['compute_units'] <= x['compute_units']
                else:
                    assert current['label'] == old['label']
                    for key in ('increment', 'initialize', 'hello'):
                        if key in old:
                            assert current[key] <= old[key]


def check_vault(trial):
    compiled = read(trial / 'vault-init.json')
    modes = read(trial / 'vault-deployments.json')['modes']
    assert set(modes) == {'packed', 'folded'}
    for label, root in [('control', CONTROL), ('candidate', trial)]:
        [vault] = [row for row in read(root / 'deployments.json')['rows']
                   if row['case'] == 'vault' and row['peer'] == 'hopper']
        assert compiled['binaries'][label] == vault['inputSha256']
        for mode, run in modes.items():
            assert run['binaries'][label] == vault[mode]['sha256']
    for run in [compiled, *modes.values()]:
        seen = set()
        for row in run['cases']:
            flags = tuple(row[k] for k in ('payerSigner', 'payerWritable', 'vaultSigner',
                                           'vaultWritable', 'occupied'))
            assert flags not in seen and all(isinstance(f, bool) for f in flags)
            seen.add(flags)
            if not row['payerSigner']:
                expected = 'Err(MissingRequiredSignature)'
            elif not row['payerWritable'] or not row['vaultWritable']:
                expected = 'Err(Immutable)'
            elif row['occupied']:
                expected = 'Err(AccountAlreadyInitialized)'
            else:
                expected = 'Ok(())'
            assert row['result'] == expected and row['candidateCu'] <= row['controlCu'], row
        assert len(seen) == 32
    print('Vault creation matched all 32 cases in three modes')


def check_code_bytes(trial):
    images = read(trial / 'flows.json') + read(BASE / 'r2.json')['rows']
    index = {(r['case'], r['framework']): r for r in images}
    measured = read(trial / 'footprint.json')
    assert len(measured) == 6
    assert {(r['case'], r['peer']) for r in measured} == {
        (case, peer) for case in ['counter', 'vault', 'treasury']
        for peer in ['hopper', 'pinocchio-r2']
    }
    for row in measured:
        image = index[row['case'], row['peer']]
        assert image['sha256'] == row['sha256'] and image['bytes'] == row['bytes']
        assert row['container'] + row['readOnly'] + row['code'] == row['bytes']
        assert row['observed'] + row['outsideFlow'] == row['code']
        assert row['outsideFlow'] == sum(row['outsideBytesByOpcode'].values())
    check = read(trial / 'working-tree.json')
    assert hashlib.sha256((trial / 'comment.patch').read_bytes()).hexdigest() == check['commentPatchSha256']
    assert {r['candidateSha256'] for r in check['release']} == {
        row['sha256'] for (case, peer), row in index.items() if peer == 'hopper'
    }
    print('Six code footprints accounted for, all four working-tree releases reproduced')


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('Enable assertions to verify receipts')
    check_builds(HERE / 'byte')
    check_builds(HERE / 'init')
    check_modes(HERE / 'init')
    check_vault(HERE / 'init')
    check_code_bytes(HERE / 'init')
