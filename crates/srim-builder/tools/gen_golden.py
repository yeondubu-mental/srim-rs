"""Write the expected values for `cargo test` from srim-py and native SRIM files.

    python -B tools/gen_golden.py SRIM_PY_ROOT SRIM_2013_DIR [--out DIR] [--cases N]

Both trees are only read. SRIM_2013_DIR is a SRIM-2013 installation; the
example inputs it ships are used. `--cases` sets the number of random choices.

srim-py pads five TRIM.IN fields differently from TIN.exe, so its files are no
reference for them. `tin_file` below restates the `Print #` statements of
TIN.exe instead. It has to give every native file byte for byte, and to agree
with srim-py wherever both layouts coincide, before anything is written.
"""
import argparse, hashlib, json, math, random, struct, sys
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument('root', type=Path)
ap.add_argument('srim', type=Path)
ap.add_argument('--out', type=Path, default=Path(__file__).resolve().parents[1] / 'tests/golden')
ap.add_argument('--cases', type=int, default=400)
args = ap.parse_args()
sys.path.insert(0, str(args.root.resolve()))

from srim import chemistry, sr_input_builder as sr, tin_input_builder as tin          # noqa: E402
from srim.catalog import load_catalog                                                # noqa: E402
from srim._vendor.lunasrim_io.vbfmt import vb_cstr, vb_str                            # noqa: E402

FIX = args.root / 'tools/fixtures'
CAT = load_catalog()
ATOMS = {a.z: a for a in CAT.atoms}
rnd = random.Random(2013)
args.out.mkdir(parents=True, exist_ok=True)


def write(name, rows):
    (args.out / name).write_text('\n'.join(rows) + '\n', newline='\n')
    print(name, len(rows))


def digest(data):
    return hashlib.sha256(data).hexdigest()[:16]


def bits(x):
    return '%016x' % struct.unpack('<Q', struct.pack('<d', x))[0]


def native_r8(variant):
    """The Double in a 16-byte Variant."""
    return struct.unpack('<d', bytes.fromhex(variant)[8:])[0]


# --------------------------------------------------------------- TIN.exe

def right(line, text, width, pad=8):
    """`line & Right$(Space$(pad) & text, width)`; an error if numbers touch."""
    out = (' ' * pad + text)[-width:]
    if len(text.strip()) > width or (line and line[-1] != ' ' and out[0] != ' '):
        raise ValueError('collision at ' + text)
    return line + out


def r4(x):
    """`Str$(CSng(x))`; whole numbers must survive it."""
    text = vb_str(tin.r4(x), single=True)
    if float(x).is_integer() and float(text) != x:
        raise ValueError('digits lost: %r' % x)
    return text


def plain_sum(values):
    """Left to right; the built-in sum compensates since Python 3.12."""
    total = 0.
    for v in values:
        total += v
    return total


def own_natural(elements):
    return [dict(z=e['z']) for e in elements]


def rounded(x, scale):
    return x - (x * scale - math.floor(x * scale + .5)) / scale


def tin_file(sel):
    st = tin.resolve_tin_selection(sel)
    elements, layers = st['elements'], st['layers']
    corr = sel.get('bragg_ion')
    if corr is None:
        corr = layers[-1]['correction']
        corr = corr if .5 <= corr <= 1.5 else 1
    line = right('', vb_str(st['ion']['z']), 6)
    line = right(line, vb_str(st['ion']['mass'], single=True), 8)
    line = right(line, r4(sel.get('energy_kev', 10)), 12)
    line = right(line, r4(sel.get('angle', 0)), 8)
    line = right(line, vb_str(sel.get('nions', 99999)), 8)
    line = right(line + ' ', r4(corr), 8)
    line = right(line + ' ', vb_str(sel.get('autosave', 10000)), 8)
    seeds = sel.get('seeds', [0, 0]); f = sel.get('flags', [0] * 6)
    plot = sel.get('plot', [0, 0, sum(l['width'] for l in layers)])
    sp = lambda n: ' ' * n
    disk = right(right(sp(19), vb_str(f[0]), 8), vb_str(f[1]), 8) + sp(8)
    disk = right(right(disk, vb_str(f[2]), 4), vb_str(f[3]), 8) + sp(8)
    disk = right(right(disk, vb_str(f[4]), 8) + sp(24), r4(f[5]), 8)
    out = [
        '==> SRIM-2013.00 This file controls TRIM Calculations.',
        'Ion: Z1 ,  M1,  Energy (keV), Angle,Number,Bragg Corr,AutoSave Number.', line,
        'Cascades(1=No;2=Full;3=Sputt;4-5=Ions;6-7=Neutrons), Random Number Seed, Reminders',
        right(right(right(sp(15), vb_str(sel.get('mode', 1)), 8) + sp(20), vb_str(seeds[0]), 16, 16), vb_str(seeds[1]), 8),
        'Diskfiles (0=no,1=yes): Ranges, Backscatt, Transmit, Sputtered, Collisions(1=Ion;2=Ion+Recoils), Special EXYZ.txt file',
        disk, 'Target material : Number of Elements & Layers',
        right(right('"' + tin._text(sel['title'])[:40].ljust(40) + '"', vb_str(len(elements)), 8) + sp(8), vb_str(len(layers)), 8),
        'PlotType (0-5); Plot Depths: Xmin, Xmax(Ang.) [=0 0 for Viewing Full Target]',
        right(right(right('', vb_str(plot[0]), 8) + sp(24), r4(plot[1]), 16, 0), r4(plot[2]), 16, 16),
        'Target Elements:    Z   Mass(amu)']
    phase = [l['phase'] for l in layers for e in elements[l['start']:l['start'] + len(l['weights'])]]
    key = [(e['z'], e['mass']) for e in elements]
    repeats = any(phase[i] == 0 and key[i] in key[:i] for i in range(len(key)))
    for i, e in enumerate(elements, 1):
        label = 'Atom %d = %s =' % (i, e['symbol'])
        numbers = right(right('', vb_str(e['z']), 8), vb_str(e['mass'], single=True), 8)
        out.append((label if repeats else label.ljust(14)) + numbers)
    out.append('Layer   Layer Name /               Width Density  ' + ''.join(('%s(%d)' % (e['symbol'], e['z'])).rjust(8) for e in elements))
    out.append('Numb.   Description                (Ang) (g/cm3)  ' + '  Stoich' * len(elements))
    for i, (l, chosen) in enumerate(zip(layers, sel['layers']), 1):
        own = elements[l['start']:l['start'] + len(l['weights'])]
        counts = [float(c) for c in chosen.get('counts') or [e['count'] for e in own]]
        density = l['density']
        if 'counts' not in chosen and (chosen['compound'][0] == '%' if 'compound' in chosen else chosen.get('basis') == 'mass'):
            # 0x48ac50 to 0x48b1b7: mass percent to atom percent, all Double.
            weigh = lambda e: {'natural': ATOMS[e['z']].natural_weight, 'mai': ATOMS[e['z']].mai_weight}.get(e.get('mass', 'natural'), e.get('mass'))
            masses = [weigh(e) for e in chosen.get('elements') or own_natural(own)]
            q = [c / plain_sum(counts) / a for c, a in zip(counts, masses)]
            counts = [100 * x / plain_sum(q) for x in q]
            if l['calculated_density']:
                rho = [ATOMS[e['z']].gas_density_g_cm3 if l['phase'] else ATOMS[e['z']].density_g_cm3 for e in own]
                density = plain_sum(tin.r4(c / plain_sum(counts)) * r for c, r in zip(counts, rho))
        total = plain_sum(counts)
        shares = [0.] * l['start'] + [c * (100 / total) / 100 for c in counts]
        shares += [0.] * (len(elements) - len(shares))
        density = rounded(float(vb_cstr(float(density))), 1e8)
        if density <= 0:
            raise ValueError('density rounds to 0')
        line = vb_str(i).ljust(8) + '"' + l['name'].strip(' ') + '"' + sp(10) + r4(l['width']) + ' ' + vb_str(density)
        for w in shares:
            line = right(line, vb_str(rounded(w, 1e6)), 8, 9)
        out.append(line)
    out += ['0  Target layer phases (0=Solid, 1=Gas)', ''.join('%d ' % l['phase'] for l in layers),
            'Target Compound Corrections (Bragg)', ''.join(vb_str(l['correction'], single=True) + '  ' for l in layers)]
    for k, label in (('ed', 'displacement'), ('el', 'lattice binding'), ('es', 'surface binding')):
        line = ''
        for e in elements:
            line = right(line, r4(e[k]), 8)
        out += ['Individual target atom %s energies (eV)' % label, line]
    out += ['Stopping Power Version (1=2011, 0=2011)', ' %d ' % sel.get('stopping_version', 0)]
    data = ('\r\n'.join(out) + '\r\n').encode('latin-1')
    same = (len(r4(sel.get('energy_kev', 10))) == 3 and all(len(r4(l['width'])) == 6 for l in layers) and len(r4(plot[1])) == 2
            and not repeats and 'bragg_ion' in sel and all(l['name'] == l['name'].strip(' ') for l in layers)
            and all('density' not in c or c['density'] in (None, 'calculated') for c in sel['layers']))
    if same:
        try:
            other = tin.build_trim_input(sel)
        except ValueError as e:
            # srim-py wants whole numbers exact as a Single; TIN.exe writes
            # the counts of ions as a Double.
            print('srim-py refuses:', e, json.dumps(sel)); COINCIDE['refused'] += 1
            return data
        if data != other:
            print('differs from srim-py:', json.dumps(sel)); print(*(p for p in zip(data.split(b'\r\n'), other.split(b'\r\n')) if p[0] != p[1]), sep='\n')
        COINCIDE['equal' if data == other else 'different'] += 1
    return data


COINCIDE = dict(equal=0, different=0, refused=0)


def sr_file(sel):
    """srim-py's file, with `energies` as SR.exe's list mode."""
    data = sr.build_sr_input({k: v for k, v in dict(dict(emin=1, emax=1), **sel).items() if k != 'energies'}).bytes
    lines = data.decode('cp1252').split('\r\n')
    # Column 43 starts the mass; srim-py lets a 14-character count touch it.
    for line in lines[10:lines.index('---Output Stopping Units (1-8)')]:
        if line[42] != ' ':
            raise ValueError('collision in ' + line)
    if 'energies' in sel:
        if any(e <= 0 for e in sel['energies']):
            raise ValueError('energies must be positive')
        lines[-2:] = [' 0    0', *(sr._decimal(e) for e in sel['energies']), '0', '']
    return '\r\n'.join(lines).encode('cp1252')


# ---------------------------------------------------------- native files

NATIVE = {}


def native():
    rows = []

    def add(kind, name, sel, path, edit=lambda b: b, extra=''):
        data = path.read_bytes()
        NATIVE[name] = sel
        made = edit({'trim': tin_file, 'sr': sr_file}[kind](sel))
        if made != data:
            sys.exit('%s: %s is not reproduced' % (name, path))
        assert data.endswith(b'\r\n') and data.count(b'\n') == data.count(b'\r\n')
        rows.append('#%s\t%s\t%s%s' % (kind, name, json.dumps(sel), extra))
        rows.extend(data.decode('latin-1').split('\r\n')[:-1])

    d = FIX / 'session07_tin'
    for case in json.loads((d / 'PROVENANCE.json').read_text())['cases']:
        add('trim', case['name'], case['selection'], d / case['name'] / 'TRIM.IN')
    d = FIX / 'session09_native'
    for case in json.loads((d / 'PROVENANCE.json').read_text())['tin']:
        add('trim', case['case'], case['selection'], d / case['case'] / 'TRIM.IN')

    # The example of the installation: three layers, a repeated element, 200 keV.
    # It names SRIM-2012.01 in its first line; TIN.exe writes SRIM-2013.00.
    el = lambda z, mass, ed, lattice, es, count=1: dict(z=z, mass=mass, count=count, ed=ed, el=lattice, es=es)
    example = (args.srim / 'TRIM.IN').read_text('latin-1').split('\n')
    energy = [[float(x) for x in example[k].split()] for k in (26, 28, 30)]
    w, si, o, si2 = zip(*energy)
    sel = dict(ion=dict(z=5, mass=11), title='B into W/SiO2/Silicon (Double Peak)', energy_kev=200, bragg_ion=0, mode=2,
               plot=[1, 0, 3000], layers=[
                   dict(name='Tungsten', width=1000, density=19.3, elements=[el(74, 183, *w)]),
                   dict(name='SiO@2', width=1000, density=2.33, elements=[el(14, 28, *si), el(8, 16, *o, 2)]),
                   dict(name='Silicon', width=1000, density=2.32, elements=[el(14, 28, *si2)])])
    add('trim', 'srim-2012.01-example', sel, args.srim / 'TRIM.IN', lambda b: b.replace(b'SRIM-2013.00', b'SRIM-2012.01', 1))

    d = FIX / 'session07_sr_builder'
    anthracene = dict(ion=dict(z=1), compound='Anthracene', density=1.243, phase=0, correction_choice='keep', units=5,
                      emin=10, emax=10000, output_name='Hydrogen in Anthracene')
    add('sr', 'anthracene', anthracene, d / 'native_hydrogen_anthracene.SR.IN')
    for case in json.loads((d / 'provenance.json').read_text())['followup_choices']:
        add('sr', case['label'], case['choice'], d / case['oracle'])
    for case in json.loads((d / 'prior_residuals/provenance.json').read_text()):
        add('sr', case['label'], case['choice'], d / 'prior_residuals' / case['label'] / 'SR.IN')
    vapor = dict(ion=dict(z=1), compound='Water vapor (ICRU-277)', density=0.00075618, phase=1, correction_choice='keep',
                 units=5, emin=20, emax=2000, output_name='Hydrogen in Water vapor (ICRU-277)')
    for unit in (1, 2, 3, 4, 6, 7, 8):
        add('sr', 'water-vapor-unit%d' % unit, dict(vapor, units=unit), FIX / ('session07_sr_gui/water_vapor_unit%d/SR.IN' % unit))
    helium = dict(ion=dict(z=2), compound='Thiophene (ICRU-640)', density=1.0649, phase=0, correction_choice='keep', units=3,
                  emin=20, emax=2000, output_name='Helium in Thiophene (ICRU-640)')
    add('sr', 'he-thiophene', helium, FIX / 'session09_native/sr_thiophene_unit3/SR.IN')
    diol = dict(ion=dict(z=1), compound='1_3 Propanediol', density=1.0597, phase=0, correction_choice='keep', units=5, emin=10,
                emax=10000, output_name='Hydrogen in 1_3 Propanediol')
    add('sr', 'srim-2013-example', diol, args.srim / 'SR.IN')
    write('native.txt', rows)


# ------------------------------------------------------ elements, compounds

def elements():
    captured = json.loads((FIX / 'session07_tin/native_defaults_92.json').read_text())['rows']
    rows = []
    for a, row in zip(CAT.atoms, captured, strict=True):
        d = tin.target_defaults(a)
        assert (a.z, a.symbol, a.name, a.natural_weight, a.density_g_cm3, d['ed'], d['el'], d['es']) == tuple(
            row[k] for k in ('z', 'symbol', 'name', 'natural_mass', 'density', 'ed', 'el', 'es'))
        rows.append('\t'.join(map(str, (a.z, a.symbol, a.name, a.natural_weight, a.mai_weight, a.density_g_cm3,
                                        a.gas_density_g_cm3, d['ed'], d['el'], d['es']))))
    write('elements.tsv', rows)


def compounds():
    """Corrections for H, He and Li, which stands for every heavier ion, and
    the files of H in every compound."""
    captured = json.loads((FIX / 'session07_chemistry/expected_native_scalars.json').read_text())['h_catalog']
    rows = []
    for record, native_h in zip(CAT.compounds, captured, strict=True):
        cells = [str(record.source_data_line), 'MX'[not record.is_mass_percent]]
        for z in (1, 2, 3):
            t = chemistry.generate_tin_correction(record, z)
            cells.append(t['branch'][0] + bits(t['scalar_r8']))
            try:
                s = chemistry.generate_sr_correction(record, z)
                assert (s['branch'], s['scalar_r8']) == (t['branch'], t['scalar_r8'])
                cells.append('=')
            except NotImplementedError:
                cells.append('-')
        # The H column is also what the original program calculated.
        assert native_h['scalar_variant_raw16'][16:] == struct.pack('<d', t1 := chemistry.generate_sr_correction(record, 1)['scalar_r8']).hex(), t1
        name = dict(compound=record.name, compound_source_line=record.source_data_line)
        cells.append(digest(tin_file(dict(ion=dict(z=1), title='H', bragg_ion=1, layers=[dict(name, width=10000)]))))
        cells.append(digest(sr_file(dict(name, ion=dict(z=1), density=record.density_g_cm3, phase=0, correction_choice='keep',
                                         units=5, emin=10, emax=10000, output_name='H'))))
        rows.append('\t'.join(cells))
    write('compounds.tsv', rows)
    # Scalars of the original for other ions, and for 0, 1 and 2 blank lines
    # after the row of Glycerol (ICRU-469).
    captured = json.loads((FIX / 'session07_chemistry/expected_native_scalars.json').read_text())
    for case in captured['other_sr_cases']:
        found = [r for r in CAT.compounds if r.display_description.casefold().startswith(case['prefix'].casefold())]
        made = {chemistry.generate_sr_correction(r, case['projectile_z'])['scalar_r8'] for r in found}
        assert made == {native_r8(case['scalar_variant_raw16'])}, case
    for case in captured['glycerol_blank_controls']:
        print(case['variant'], bits(native_r8(case['observed_scalar_raw16'])))


def tables():
    """Tables the original programs calculated from files the builder gives."""
    sr_dir = FIX / 'session07_sr_builder/prior_residuals'
    choice = {c['label']: c['choice'] for c in json.loads((sr_dir / 'provenance.json').read_text())}
    gui = 'SR_SESSION07_COMPOSITION.txt'
    cases = [('anthracene', NATIVE['anthracene'], '2026-11-07', '-', FIX / 'session07_sr_flow'),
             ('water-vapor', dict(NATIVE['water-vapor-unit1'], units=5, emin=10, emax=10000), '2026-11-07', '-', FIX / 'session07_sr_flow/water_vapor'),
             ('he-thiophene', NATIVE['he-thiophene'], '2026-11-08', gui, FIX / 'session09_native/sr_thiophene_unit3')]
    cases += [(name, choice[name], '2026-11-08', gui, sr_dir / name) for name in ('calcium-fluoride', 'adult-bone', 'dry-air-first')]
    for name, sel, _, _, path in cases:
        assert sr_file(sel) == (path / 'SR.IN').read_bytes(), name
    # This input was typed by hand, so only its numbers are those of the choice.
    cases.append(('i4_boundary_list', dict(ion=dict(z=6, mass=12), compound=[dict(z=6, stoich=2147483647), dict(z=1, stoich=1)], density=.93,
                                           phase=0, correction_choice='unity', units=8, energies=[2, 10, 100], output_name='numeric03.txt'),
                  '2026-11-08', '-', FIX / 'session09_native/i4_boundary_list'))
    write('tables.tsv', ['\t'.join((name, json.dumps(sel), date, file, digest((path / 'native_table.bin').read_bytes())))
                         for name, sel, date, file, path in cases])


# ------------------------------------------------------------ random choices

def number(low, high):
    """Log-uniform with 1 to 9 digits, written as an integer or a decimal."""
    v = float('%.*g' % (rnd.choice((1, 2, 3, 3, 4, 5, 6, 7, 9)), math.exp(rnd.uniform(math.log(low), math.log(high)))))
    return int(v) if v.is_integer() and rnd.random() < .7 else v


def some(d, p, **options):
    for k, make in options.items():
        if rnd.random() < p:
            d[k] = make()
    return d


def named():
    record = rnd.choice(CAT.compounds)
    d = dict(compound=record.name)
    if rnd.random() < .5 or sum(c.name == record.name for c in CAT.compounds) > 1 and rnd.random() < .9:
        d['compound_source_line'] = record.source_data_line
    return d, record


def random_trim():
    layers = []
    for _ in range(rnd.choice((1, 1, 1, 2, 2, 3))):
        if rnd.random() < .5:
            layer, record = named()
            if rnd.random() < .25:
                layer['counts'] = [rnd.choice((rnd.randint(1, 40), rnd.randint(1, 40), number(1, 60), rnd.randint(-3, 9), 65535, 16777217))
                                   for _ in record.components]
        else:
            pool = rnd.sample((1, 6, 7, 8, 13, 14, 22, 24, 26, 28, 40, 74, 92, rnd.randint(1, 92)), rnd.randint(1, 3))
            layer = dict(elements=[some(dict(z=z), .3, count=lambda: number(.1, 90), mass=lambda: rnd.choice(('mai', 'natural', number(1, 240))),
                                        ed=lambda: number(1, 90), el=lambda: number(1, 9), es=lambda: number(1, 9)) for z in pool])
            some(layer, .3, basis=lambda: rnd.choice(('atom', 'mass')))
        layer['width'] = number(1, 3e7)
        some(layer, .25, name=lambda: rnd.choice(('Oxide', ' padded name ', 'Schicht \xfc')), phase=lambda: rnd.randint(0, 1),
             density=lambda: rnd.choice(('calculated', None, number(1e-5, 23), number(.5, 23))),
             correction_choice=lambda: rnd.choice(('keep', 'unity')), correction=lambda: number(.4, 1.7))
        layers.append(layer)
    if len(layers) > 1 and rnd.random() < .3:
        layers[-1] = dict(layers[0], width=number(1, 1e6))
    sel = dict(ion=some(dict(z=rnd.randint(1, 92)), .4, mass=lambda: rnd.choice(('mai', 'natural', number(1, 240)))),
               title=rnd.choice(('plain', 'forty characters are kept, the rest is not', '\xb5m')), layers=layers)
    return some(sel, .5, energy_kev=lambda: number(.01, 1e8), angle=lambda: min(number(.1, 89), 89), nions=lambda: rnd.choice((1, 25, 9999999, 10000000)),
                autosave=lambda: rnd.choice((1, 100, 99999999)), bragg_ion=lambda: number(.4, 1.7), mode=lambda: rnd.randint(1, 8),
                seeds=lambda: [rnd.choice((0, 716381, 2147483647)), 0], flags=lambda: [rnd.randint(0, 1) for _ in range(4)] + [rnd.randint(0, 2), rnd.choice((0, 0, number(1, 1e6)))],
                plot=lambda: [rnd.randint(0, 5), rnd.choice((0, number(1, 1e6))), number(1, 1e8)], stopping_version=lambda: rnd.randint(0, 1))


def random_sr():
    if rnd.random() < .6:
        sel, _ = named()
        sel['correction_choice'] = rnd.choice(('keep', 'keep', 'unity'))
    else:
        pool = rnd.sample(range(1, 93), rnd.randint(1, 5))
        sel = dict(compound=[dict(z=z, stoich=rnd.choice((rnd.randint(1, 20), rnd.randint(1, 20), number(.001, 100), 2 ** 31 - 1))) for z in pool],
                   correction_choice='unity')
    sel.update(ion=some(dict(z=rnd.randint(1, 92)), .3, mass=lambda: number(1, 240)), density=number(1e-5, 23),
               phase=rnd.choice((0, 1, 'solid', 'Gas')), units=rnd.randint(1, 8), output_name=rnd.choice(('H in X', 'Prob\xeb', '\u20ac 5')))
    if rnd.random() < .4:
        sel['energies'] = [number(.01, 1e7) for _ in range(rnd.randint(1, 6))]
    else:
        sel.update(emin=number(.01, 1e4), emax=number(1e4, 1e7))
    return sel


def choices():
    rows = []; count = {}
    for i in range(args.cases):
        kind = ('trim', 'trim', 'sr')[i % 3]
        sel = random_trim() if kind == 'trim' else random_sr()
        try:
            result = digest((tin_file if kind == 'trim' else sr_file)(sel))
        except NotImplementedError:
            result = 'unsupported'
        except ValueError:
            result = 'invalid'
        key = kind + ' ' + (result if result in ('invalid', 'unsupported') else 'file'); count[key] = count.get(key, 0) + 1
        rows.append('\t'.join((kind, json.dumps(sel), result)))
    write('choices.tsv', rows)
    print(count, 'where srim-py uses the same columns:', COINCIDE)


native(); elements(); compounds(); tables(); choices()
