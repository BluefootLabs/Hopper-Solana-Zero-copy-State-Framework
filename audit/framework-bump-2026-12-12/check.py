"""Check four creation dispatch trials against the previous accepted builds."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / 'framework-baseline-2026-12-12'
CONTROL = HERE.parent / 'framework-creation-2026-12-12' / 'init'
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
    assert source['patchSha256'] == hashlib.sha256(trial.with_suffix('.patch').read_bytes()).hexdigest()
    kept = trial.name == 'view'
    for name, before in previous.items():
        after = variants[name]
        for key in before:
            if key in ('bytes', 'initialize', 'increment', 'hello'):
                if kept:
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
        if kept:
            assert row['bytes'] <= before['bytes'], key
        for a, b in zip(before['instructions'], row['instructions'], strict=True):
            assert a['name'] == b['name'] and b['ok']
            changes.append(b['compute_units'] - a['compute_units'])
    assert len(changes) == 17
    expected = {
        'borrow': [-1], 'entry': [1, 1], 'frame': [1, -1, 4], 'view': [-3, -1, -2]
    }
    assert [x for x in changes if x] == expected[trial.name]
    if kept:
        assert max(changes) <= 0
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
    assert bool(growth) == (not kept), growth
    if kept:
        assert sizes['counter-hopper'] == -24 and sizes['vault-hopper'] == -16
    suites = read(trial / 'suites.json')
    assert sum(map(len, suites['passed'].values())) == 14
    refusals = read(trial / 'counter-refusals.json')
    assert len(refusals) == 3
    assert all(set(r['outcomes'].values()) == {'Failure(InvalidInstructionData)'} for r in refusals)
    padding = read(trial / 'padding.json')
    assert len(padding['counterCases']) == 11
    assert all(all(item['ok'] for item in r['instructions']) for r in padding['counterCases'])
    print(trial.name, 'CU deltas', changes, 'growth', growth, 'inventory delta', sum(sizes.values()))


def check_modes(trial, prior=CONTROL):
    for name in ('deployments.json', 'variants.json'):
        control, new = read(prior / name), read(trial / name)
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


def check_counter(trial):
    evidence = read(trial / 'counter-checks.json')
    modes = evidence['modes']
    assert set(modes) == {'compiler', 'packed', 'folded'}
    for label, root in [('CONTROL', CONTROL), ('FIXTURE', trial)]:
        [row] = [r for r in read(root / 'deployments.json')['rows']
                 if r['case'] == 'counter' and r['peer'] == 'hopper']
        for mode, run in modes.items():
            digest = row['inputSha256'] if mode == 'compiler' else row[mode]['sha256']
            assert run['binaries'][label] == digest
    expected = {
        'empty': 'InvalidInstructionData', 'short': 'InvalidInstructionData',
        'long': 'InvalidInstructionData', 'unsigned create': 'MissingRequiredSignature',
        'create': None, 'occupied': 'AccountAlreadyInitialized', 'update': None,
        'legacy epoch': None, 'owner': 'IncorrectProgramId',
        'unsigned update': 'MissingRequiredSignature', 'readonly': 'Immutable',
        'overflow': 'ArithmeticOverflow',
    }
    for byte in range(17):
        error = 'InvalidSeeds' if byte == 16 else 'InvalidAccountData'
        expected[f'byte {byte}'] = None if byte in (2, 3) else error
    for mode in modes.values():
        assert len(mode['cases']) == len(expected) == 29
        assert {r['case'] for r in mode['cases']} == set(expected)
        for row in mode['cases']:
            error = expected[row['case']]
            assert row['result'] == (f'Err({error})' if error else 'Ok(())'), row
            assert row['candidateCu'] <= row['controlCu'], row
    print('Counter matched all 29 cases in three modes')


def check_traces(trial):
    original = read(CONTROL.parent / 'init-traces.json')
    current = read(trial / 'traces.json')
    assert original['observer'] == current['observer']
    expected = {('hopper', 'counter'): -3, ('hopper', 'vault'): -2}
    for a, b in zip(original['traces'], current['traces'], strict=True):
        key = b['peer'], b['case']
        assert key == (a['peer'], a['case']) and b['wire'] == a['wire']
        assert b['steps'] == len(b['execution'])
        assert b['steps'] - a['steps'] == b['cu'] - a['cu'] == expected.get(key, 0)
        if key not in expected:
            assert a == b
    inventory = read(trial / 'program-sizes.json')
    changed = [r for r in inventory if r['candidateSha256'] != r['controlSha256']]
    assert len(changed) == 6 and all(r['candidateBytes'] < r['controlBytes'] for r in changed)
    assert sum(r['controlBytes'] - r['candidateBytes'] for r in changed) == 200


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
    assert hashlib.sha256((trial / 'tests.patch').read_bytes()).hexdigest() == check['testsPatchSha256']
    assert {r['candidateSha256'] for r in check['release']} == {
        row['sha256'] for (case, peer), row in index.items() if peer == 'hopper'
    }
    print('Six code footprints accounted for, all four working-tree releases reproduced')


def check_owner_trial(tag, accepted=False):
    trial, prior = HERE / tag, HERE / 'view'
    old, before, extras = comparison(str(prior) + '/')
    new, after, variants = comparison(str(trial) + '/')
    for key in ('toolchain', 'release_profile', 'lockfile_sha256', 'source_commit', 'mollusk'):
        assert old[key] == new[key], key
    assert old['peer_grid']['fixture_commit'] == new['peer_grid']['fixture_commit']
    assert before.keys() == after.keys() and variants.keys() == extras.keys()
    assert read(trial / 'source.json')['patchSha256'] == hashlib.sha256(
        trial.with_suffix('.patch').read_bytes()).hexdigest()
    for label, a in before.items():
        b = after[label]
        if label != ('counter', 'hopper'):
            if tag == 'local' and label[1] == 'hopper':
                assert a['layouts'] == b['layouts'] and a['args'] == b['args']
                continue
            assert a == b, label
            continue
        assert a['args'] == b['args'] and a['layouts'] == b['layouts']
        assert b['instructions'][0]['compute_units'] <= a['instructions'][0]['compute_units']
        assert b['instructions'][1]['name'] == 'increment'
        print(tag, 'counter', b['bytes'], 'bytes', b['instructions'][1]['compute_units'], 'CU')
        if accepted:
            assert b['bytes'] <= a['bytes']
            assert b['instructions'][1]['compute_units'] < a['instructions'][1]['compute_units']
    if accepted:
        for label, a in extras.items():
            for key, value in a.items():
                if key in ('initialize', 'increment', 'hello', 'bytes'):
                    assert variants[label][key] <= value
                elif key != 'elf_sha256':
                    assert variants[label][key] == value
    inventory = {r['package']: r for r in read(prior / 'program-sizes.json')}
    fresh = read(trial / 'program-sizes.json')
    assert len(fresh) == len({r['package'] for r in fresh}) == len(inventory) == 87
    growth = {}
    for row in fresh:
        a = inventory[row['package']]
        assert row['manifest'] == a['manifest']
        for key in ('Bytes', 'Sha256'):
            assert row['control' + key] == a['candidate' + key]
        if row['candidateBytes'] > row['controlBytes']:
            growth[row['package']] = row['candidateBytes'] - row['controlBytes']
    counter = read(trial / 'counter-checks.json')
    assert set(counter['modes']) == {'compiler', 'packed', 'folded'}
    increases = {}
    for mode, run in counter['modes'].items():
        for label, root in [('CONTROL', prior), ('FIXTURE', trial)]:
            [image] = [r for r in read(root / 'deployments.json')['rows']
                       if r['case'] == 'counter' and r['peer'] == 'hopper']
            digest = image['inputSha256'] if mode == 'compiler' else image[mode]['sha256']
            assert run['binaries'][label] == digest
        reference = read(prior / 'counter-checks.json')['modes'][mode]['cases']
        assert len(run['cases']) == len(reference) == 29
        for old_case, case in zip(reference, run['cases'], strict=True):
            assert old_case['case'] == case['case'] and old_case['result'] == case['result']
            assert old_case['candidateCu'] == case['controlCu']
            if case['candidateCu'] > case['controlCu']:
                increases[mode, case['case']] = case['candidateCu'] - case['controlCu']
    if tag in ('words', 'held'):
        assert len(increases) == 36 and set(increases.values()) == {1}
    if tag == 'three':
        assert len(increases) == 42 and set(increases.values()) == {1}
    if tag == 'local':
        assert growth['vault-hopper'] == 176 and growth['treasury-hopper'] == 1080
    if tag == 'words':
        assert growth == {'hopper-canonical-pda-fixture': 24}
    assert sum(map(len, read(trial / 'suites.json')['passed'].values())) == 14
    assert len(read(trial / 'padding.json')['counterCases']) == 11
    if accepted:
        assert not growth and not increases
        check_modes(trial, prior)
    else:
        assert growth or increases
    print(tag, 'growth', growth, 'more expensive counter cases across modes', len(increases))


def check_owner_proofs():
    for tag in ('words', 'three'):
        trial = HERE / tag
        proof = read(trial / 'suffix-proof.json')
        source = (trial / 'suffix-proof.rs').read_bytes()
        assert proof['success'] and proof['harness'] == hashlib.sha256(source).hexdigest()
        assert proof['symbolicBytes'] == 33 and proof['unwind'] >= 34
        code = source.decode('utf8').split('suffix[0] = *bump;')[1].split('assert!(suffix')[0]
        targets = ['words', 'held', 'local', 'select'] if tag == 'words' else [tag]
        for target in targets:
            patch = (HERE / (target + '.patch')).read_text(encoding='utf8')
            lines = [line[1:].strip() for line in patch.splitlines() if line.startswith('+')]
            assert all(line.strip() in lines for line in code.splitlines() if line.strip())
    print('Both suffix proofs match the trial code')


def check_final():
    final = HERE / 'select'
    inputs = read(final / 'working-tree.json')
    assert inputs['patchSha256'] == hashlib.sha256((HERE / 'select.patch').read_bytes()).hexdigest()
    flows = {x['case']: x for x in read(final / 'flows.json') if x['framework'] == 'hopper'}
    assert len(inputs['release']) == len(flows) == 4
    for r in inputs['release']:
        image = flows[r['package'].removesuffix('-hopper')]
        assert r['candidateBytes'] == image['bytes'] and r['candidateSha256'] == image['sha256']
    inventory = read(final / 'program-sizes.json')
    assert all(r['candidateBytes'] <= r['controlBytes'] for r in inventory)
    gate = read(HERE / 'gate-select.json')['cases']
    assert gate[1]['sha256'] == read(HERE / 'gate-view.json')['cases'][1]['sha256']
    assert gate[1]['cu'] == read(HERE / 'gate-view.json')['cases'][1]['cu']
    traces = read(HERE / 'owner-loads.json')
    frames = read(HERE / 'view' / 'traces.json')
    selected = read(final / 'traces.json')
    assert traces['observer'] == frames['observer'] == selected['observer']
    for x, y in zip(frames['traces'], selected['traces'], strict=True):
        if (y['case'], y['peer']) == ('counter', 'hopper'):
            assert y['elf'] == flows['counter']['sha256']
            assert y['cu'] + 1 == x['cu'] and y['steps'] + 1 == x['steps']
        else:
            assert x == y
    for tag, expected in [('view', 96), ('held', 92), ('select', 92)]:
        trace = traces['counter'][tag]
        [counter] = [r for r in read(HERE / tag / 'flows.json')
                     if r['case'] == 'counter' and r['framework'] == 'hopper']
        assert counter['sha256'] == trace['elf']
        assert counter['instructions'][1]['compute_units'] == trace['cu']
        assert trace['steps'] == len(trace['execution']) == expected
    for row in read(final / 'footprint.json'):
        if row['peer'] == 'hopper':
            assert row['sha256'] == flows[row['case']]['sha256']
        assert row['container'] + row['readOnly'] + row['code'] == row['bytes']
        assert row['observed'] + row['outsideFlow'] == row['code']
    host = read(final / 'workspace.json')
    safety = read(final / 'safety.json')
    assert host['failed'] == 0 and host['trybuildSuccessfulLines'] > 0
    assert sum(sum(r['passed']) for r in safety['proofs'].values()) == 82
    assert sum(x['passed'] for x in safety['miri'].values()) == 75
    fuzz = safety['fuzz']
    assert len(fuzz['runs']) == 5 and fuzz['total'] == sum(r['executions'] for r in fuzz['runs'].values())
    orig, new = (read(HERE / tag / 'marinade.json') for tag in ('view', 'select'))
    assert new['cluster'] == 'loopback' and new['subscriptionReadyBeforeFirstCall']
    assert new['freeze']['authority'] == 'none' and len(new['events']) == 4
    for x, y in zip(orig['transactions'], new['transactions'], strict=True):
        assert all(x[k] == y[k] for k in ('label', 'wire', 'eventWire', 'error', 'cu'))
    print('Verified retained release hashes, execution traces, safety and upgrade')


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('Enable assertions to verify receipts')
    for name in ('borrow', 'entry', 'frame', 'view'):
        check_builds(HERE / name)
    view = HERE / 'view'
    check_modes(view)
    check_vault(view)
    check_counter(view)
    check_traces(view)
    check_code_bytes(view)
    host = read(view / 'workspace.json')
    safety = read(view / 'safety.json')
    assert host['failed'] == 0 and host['trybuildSuccessfulLines'] > 0
    assert sum(sum(r['passed']) for r in safety['proofs'].values()) == 82
    assert sum(x['passed'] for x in safety['miri'].values()) == 75
    assert len(safety['fuzz']['runs']) == 5
    gate = read(HERE / 'gate-view.json')['cases']
    assert gate[1]['bytes'] <= gate[0]['bytes']
    assert all(gate[1]['cu'][k] <= value for k, value in gate[0]['cu'].items())
    replay = read(view / 'marinade.json')
    assert replay['cluster'] == 'loopback' and replay['subscriptionReadyBeforeFirstCall']
    assert len(replay['events']) == 4 and len(replay['transactions']) == 10
    assert replay['freeze']['authority'] == 'none'
    print('Tests, write gate and upgrade receipts checked')

    check_owner_proofs()
    for tag in ('words', 'held', 'three', 'local'):
        check_owner_trial(tag)
    check_owner_trial('select', accepted=True)
    check_final()
