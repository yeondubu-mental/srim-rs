"""Collect original SRModule/SR.exe/TRIM outputs into tests/data (sources are only read).

Usage: collect_fixtures.py SRIM_PY_DIR ORACLE_BACKUP.git TESTS_DATA_DIR
cases.tsv columns: directory, date, GUI report name or -, outcome (ok, 5, 6, 9 or loop)
"""
import hashlib, json, shutil, subprocess, sys
from pathlib import Path
src, git, out = map(Path, sys.argv[1:])
fix = src / 'tools/fixtures'
rows = []

def add(group, name, sr_in, expected, date='2026-01-01', gui='-', outcome='ok'):
    d = out / group / name
    d.mkdir(parents=True, exist_ok=True)
    (d / 'SR.IN').write_bytes(sr_in)
    (d / 'expected.txt').write_bytes(expected)
    rows.append((f'{group}/{name}', date, gui, outcome))

for case in sorted((src / 'reference').iterdir()):
    if (case / 'SR.IN').exists():
        add('reference', case.name, (case / 'SR.IN').read_bytes(), (case / 'out.txt').read_bytes())

show = lambda path: subprocess.run(['git', f'--git-dir={git}', 'show', 'main:' + path],
                                   check=True, capture_output=True).stdout
root = 'work/full-reimplementation/raw_oracle/sr'
listing = subprocess.run(['git', f'--git-dir={git}', 'ls-tree', '-r', '--name-only', 'main', root],
                         check=True, capture_output=True, text=True).stdout.split('\n')
outcome = {'back_HSi_10eV': 'loop', 'back_HSi_7eV': 'loop', 'bnd_AuH2O': '5', 'bnd_HAu8G': '6'}
for path in listing:
    if path.endswith('/native/plain.txt'):
        name = path.split('/')[-3]
        code = json.loads(show(f'{root}/{name}/native/metadata.json'))['runs']['plain']['exit_code']
        assert (code != 0) == (name in outcome), name
        add('native', name, show(f'{root}/{name}/native/SR.IN'), show(path), outcome=outcome.get(name, 'ok'))

d = fix / 'session05_sr'
for c in json.loads((d / 'PROVENANCE.json').read_text())['cases']:
    add('caller', c['name'], (d / c['name'] / 'SR.IN').read_bytes(), (d / c['name'] / 'expected.txt').read_bytes())
d = fix / 'session05_sr_boundaries'
for c in json.loads((d / 'PROVENANCE.json').read_text())['cases']:
    add('boundary', c['name'], (d / c['name'] / 'SR.IN').read_bytes(), (d / c['name'] / 'expected.txt').read_bytes(),
        outcome=str(c['error'] or 'ok'))
d = fix / 'session06_io'
for c in json.loads((d / 'PROVENANCE.json').read_text())['sr_cases']:
    s = d / 'sr' / c['name']
    add('partial', c['name'], (s / 'SR.IN').read_bytes(), (s / 'expected.bin').read_bytes(),
        outcome='loop' if c['nontermination'] else 'ok')
d = fix / 'session07_sr_gui'
for c in json.loads((d / 'PROVENANCE.json').read_text())['cases']:
    s = d / c['name']
    add('gui', c['name'], (s / 'SR.IN').read_bytes(), (s / 'native_table.bin').read_bytes(), c['date'], c['report'])
d = fix / 'session07_sr_builder/prior_residuals'
for s in sorted(p.parent for p in d.glob('*/native_table.bin')):
    add('gui', s.name, (s / 'SR.IN').read_bytes(), (s / 'native_table.bin').read_bytes(), '2026-11-08',
        'SR_SESSION07_COMPOSITION.txt')
for name, s in (('anthracene', fix / 'session07_sr_flow'), ('water_vapor', fix / 'session07_sr_flow/water_vapor')):
    add('module', name, (s / 'SR.IN').read_bytes(), (s / 'native_table.bin').read_bytes(), '2026-11-07')
d = fix / 'session09_native'
p = json.loads((d / 'PROVENANCE.json').read_text())
for c in [p['sr']] + p['sr_i4']:
    s = d / c['case']
    add('session09', c['case'], (s / 'SR.IN').read_bytes(), (s / 'native_table.bin').read_bytes(), c['date'],
        c.get('filename', '-'))
(out / 'cases.tsv').write_text(''.join('\t'.join(r) + '\n' for r in rows), newline='\n') if sys.version_info >= (3, 10) \
    else (out / 'cases.tsv').write_bytes(''.join('\t'.join(r) + '\n' for r in rows).encode())

sav = []
for path in sorted((src / 'reference').glob('*/STOPPING.sav')):
    name, data = path.parent.name, path.read_bytes()
    d = out / 'stopping'
    d.mkdir(exist_ok=True)
    shutil.copyfile(path.parent / 'TRIM.IN', d / f'{name}.IN')
    sav.append(f'{name}\t{len(data)}\t{hashlib.sha256(data).hexdigest()}\n')
(out / 'stopping.tsv').write_bytes(''.join(sav).encode())
print(len(rows), 'SR cases,', len(sav), 'STOPPING.sav')
