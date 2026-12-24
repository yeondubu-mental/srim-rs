"""Write the expected values for `cargo test` from the Python reference.

    python -B tools/gen_golden.py SRIM_PY_ROOT [--out DIR] [--scale N]

The reference tree is only read. --scale multiplies the random case counts.
"""
import argparse, copy, hashlib, math, random, re, struct, subprocess, sys, tempfile
from decimal import Decimal, InvalidOperation
from pathlib import Path
from types import SimpleNamespace as NS

ap = argparse.ArgumentParser()
ap.add_argument('root', type=Path)
ap.add_argument('--out', type=Path, default=Path(__file__).resolve().parents[1] / 'tests/golden')
ap.add_argument('--scale', type=int, default=1)
args = ap.parse_args()
ROOT, OUT, SCALE = args.root.resolve(), args.out, args.scale
OUT.mkdir(parents=True, exist_ok=True)
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT))

from srim import catalog, srmodule, trim_restore, trim_settings, vb_numeric          # noqa: E402
from srim._vendor.lunasrim_io import vbfmt                                           # noqa: E402
from srim._vendor.lunasrim_io._reader import _num                                    # noqa: E402
from srim._vendor.lunasrim_io.input import SrInput                                   # noqa: E402
from srim._vendor.lunasrim_io.tally import F32, R8                                   # noqa: E402
from srim._vendor.lunasrim_io.trimin import TrimInput                                # noqa: E402
from srim.trim import trim                                                          # noqa: E402

rnd = random.Random(20130)
DATA = ROOT / 'srim/data'


def bits(x):
    return '%016x' % struct.unpack('<Q', struct.pack('<d', x))[0]


def n(x):
    if x is None:
        return 'null'
    return 'i%d' % x if isinstance(x, int) else 'd' + bits(x)


def ns(values):
    return ','.join(n(v) for v in values)


def save(name, rows):
    (OUT / name).write_text(''.join(r + '\n' for r in rows), encoding='utf-8', newline='')
    print('%-20s %8d' % (name, len(rows)))


# ------------------------------------------------------------------ vbfmt
MASKS = """0.0000|0.0000E+00|00.0|0.00000E+00|0.000000|0.00000E+000|0.00|0.000E+000|0.E+00|00000.E+00|000000.E+00
000000.E+00  |0000000.E+00   |0000000.E+00 |00000000.E+00 |000.0E+00|00.00E+00|0000.00E+00  |0000.000000|000000.00
000000|######.00|######|#####|#######|####.00|###.#####|000.0000|000.000|000.00|00000|0000000|000000000.0|000000000.000
0000.00000|0000000.0|.0000000E+00 | .0000E+00 ;-.0000E+00 | 0000.E+00  ;-0000.E+00  | .0000000 ;-.0000000 
   .0000000 ;  -.0000000 | 0.00000E+00;- 0.00000E+00|  ######0E+00 |  0.0000E+00| = 0.0000E+00|  0.000E+00 |0.00%|0%|#.##|0.0#|#
0|.00|0.0;;zero|0.0;(0.0)|0.0E-00|#.###E-0|##0.0##|"E"0.00|\\E0.0|0.00 keV|"a;b"0.0;"n"0.0|0.00e+00|x|""|0.0"%"|00-00|0.0x0E+0"""
MASKS = [m for line in MASKS.split('\n') for m in line.split('|')]
PLAIN = [m for m in MASKS if not set(m) & set(';%"\\xe') and 'E-' not in m and 'k' not in m and m.strip() and m != '00-00'
         and '#' not in m.partition('.')[2]]      # writer.c has no optional fraction digits


def tie(digits):
    """binary64 value whose exact decimal expansion has `digits` digits, ending in 5"""
    while True:
        x = math.ldexp(rnd.getrandbits(rnd.randint(1, 53)) | 1, -rnd.randint(1, 60))
        if len(str(Decimal(x).as_tuple().digits)) and len(Decimal(x).as_tuple().digits) == digits:
            return x


def near(x):
    k = rnd.randint(-2, 2)
    for _ in range(abs(k)):
        x = math.nextafter(x, math.inf if k > 0 else -math.inf)
    return x


EDGE = [0.0, -0.0, 0, 1, -1, 5e-324, -5e-324, 2.2250738585072014e-308, 1.7976931348623157e308, 0.5, 1.5, 2.5, -0.5, -2.5,
        0.05, 0.15, 0.25, 0.35, 0.125, 0.375, 1e-4, 1e-5, 9.9999999999999995e-5, 0.0001234, 1e14, 1e15, 999999999999999.0,
        999999999999999.5, 1e16, 9.5, 99.5, 999.5, 9.995, 99.995, 0.995, 0.9995, 9.9999999e9, 99999.5, 999999.5, 0.1, 0.2, 0.3,
        1 / 3, 2 / 3, 2 ** 31 - 1, -2 ** 31, 32767, 32768, 131.90400695800781, 1e-7, -1e-7, 1e22, 1e27, 1e28, 1e100, 123456789]


def value():
    kind = rnd.randrange(12)
    sign = rnd.choice((1, 1, -1))
    if kind == 0:
        return rnd.choice(EDGE)
    if kind == 1:
        return sign * tie(rnd.choice((16, 18)))
    if kind == 2:
        return sign * (rnd.randrange(10 ** rnd.randint(1, 6)) + 0.5) / 10 ** rnd.randint(0, 9)
    if kind == 3:
        return sign * near(10.0 ** rnd.randint(-20, 20))
    if kind == 4:
        return sign * near((10 ** rnd.randint(1, 8) - 0.5) * 10.0 ** rnd.randint(-12, 12))
    if kind == 5:
        return sign * rnd.randrange(2 ** 31)
    if kind == 6:
        return sign * rnd.randrange(3000)
    if kind == 7:
        return F32(sign * 10 ** rnd.uniform(-12, 12))
    if kind == 8:
        x = struct.unpack('<d', struct.pack('<Q', rnd.getrandbits(64)))[0]
        return x if math.isfinite(x) else 0.0
    if kind == 9:
        return sign * (10 ** 15 + rnd.randrange(8 * 10 ** 14) * 10 + 5) * 1.0
    return sign * 10 ** rnd.uniform(-9, 12)


rows, wide = [], []
for k in range(40000 * SCALE):
    x = value() if k >= len(EDGE) * len(MASKS) else EDGE[k % len(EDGE)]
    mask = MASKS[k // len(EDGE)] if k < len(EDGE) * len(MASKS) else rnd.choice(MASKS)
    single = isinstance(x, F32)
    try:
        text = vbfmt.vb_format(x, mask, single)
    except InvalidOperation:           # decimal context: more than 28 digits
        text = 'PY-LIMIT'
        wide.append((x, mask))
    rows.append('\t'.join((('s' if single else '') + n(x), mask, text, vbfmt.vb_cstr(x, single), vbfmt.vb_str(x, single),
                           vbfmt.vb_print_num(x) if not single else trim_restore._num(x))))
save('vbfmt.tsv', rows)

# The C writer has no 28-digit limit, so it also covers those cases.
source = ROOT / 'tools/u27/writer.c'
with tempfile.TemporaryDirectory() as tmp:
    exe = Path(tmp) / 'oracle'
    build = subprocess.run(['clang', '-arch', 'x86_64', '-std=c11', '-ffp-contract=off', '-O2', '-w', '-DWRITER="%s"' % source,
                            str(Path(__file__).with_name('writer_oracle.c')), '-o', str(exe), '-lm'], capture_output=True, text=True)
    if build.returncode:
        print('writer_c.tsv kept: no x86-64 C build here\n' + build.stderr)
    else:
        cases = [(x, m) for x, m in wide if m in PLAIN]
        while len(cases) < 20000 * SCALE:
            x = value()
            cases.append((x, rnd.choice(PLAIN)))
        text = ''.join('%s %d %s\n' % (bits(x), isinstance(x, F32), m) for x, m in cases)
        done = subprocess.run([str(exe)], input=text, capture_output=True, text=True, check=True).stdout
        rows = []
        for line in done.splitlines():
            f = line.split('\t')
            if float(struct.unpack('>d', bytes.fromhex(f[0]))[0]) == 0 and '#' in f[2] and 'E' in f[2]:
                continue        # vbfmt.py gives 0000000E+00 for '######0E+00', writer.c 0E+00; the crate follows vbfmt.py
            # macOS printf %G keeps a trailing zero after rounding an exact tie.
            f[4:] = [re.sub(r'(\.\d*?)0+(?=E)', r'\1', t) for t in f[4:]]
            rows.append('\t'.join(f))
        save('writer_c.tsv', rows)

# ----------------------------------------------------------------- tokens


def token():
    r = rnd.random()
    d = lambda k: ''.join(rnd.choice('0123456789') for _ in range(rnd.randint(0, k)))
    if r < .1:
        return rnd.choice(['', '.', '-', '+', '0', '-0', '-0.0', '0.0', '00', '1.', '.5', '1e5', '1E-5', '1e', 'e5', '12.0', '1.2e1', '100', '1e999',
                           '1e-999', '0e999', '2147483647', '2147483648', '-2147483648', '-2147483649', '2147483647.00', '1d5', '1_0', ' 7 ', '1 2',
                           '0' * 40, '1' * 30, '1' * 31, '1' + '0' * 40, '0.' + '0' * 40 + '1', '+5', '--5', '1.5.2', 'nan', 'inf', '&H10'])
    s = rnd.choice(['', '', '-', '+']) + d(rnd.choice((3, 10, 18, 25))) + rnd.choice(['', '.', '.']) + d(rnd.choice((3, 8, 18)))
    if rnd.random() < .4:
        s += rnd.choice('eE') + rnd.choice(['', '+', '-']) + str(rnd.randint(0, rnd.choice((5, 30, 330))))
    return s


rows = []
for _ in range(20000 * SCALE):
    t = token()
    try:
        out = n(_num(t))
    except (ValueError, OverflowError, InvalidOperation):
        out = 'ERR'
    rows.append(t + '\t' + out)
save('tokens.tsv', rows)

rows = []
for _ in range(20000 * SCALE):
    x = value()
    rows.append(('s' if isinstance(x, F32) else '') + n(x) + '\t%s' % x)
save('shortest.tsv', rows)

# ----------------------------------------------------------------- inputs


def dump_trim(t):
    o = ['title=' + t.title, 'ion=' + ns([t.ion_z, t.ion_mass, t.energy, t.angle, t.number_ions, t.bragg_ion, t.autosave]),
         'run=' + ns([t.cascade, t.seed1, t.seed2]),
         'files=' + ns([t.file_ranges, t.file_backscatt, t.file_transmit, t.file_sputtered, t.file_collisions, t.file_exyz]),
         'target=' + t.target_name, 'plot=' + ns([t.plot_type, t.xmin, t.xmax])]
    o += ['element=%s|%s' % (e.symbol, ns([e.z, e.mass])) for e in t.elements]
    o += ['layer=%s|%s|%s' % (l.name, ns([l.width, l.density, l.phase, l.bragg]), ns(l.stoich)) for l in t.layers]
    o += ['ed=' + ns(t.ed), 'lattice=' + ns(t.lattice), 'surface=' + ns(t.surface), 'stopping=' + n(t.stopping_version)]
    return '\n'.join(o) + '\n' + t.to_string()


def dump_sr(s):
    o = ['output=' + s.output_name, 'ion=' + ns([s.ion_z, s.ion_mass]), 'target=' + ns([s.phase, s.density, s.correction])]
    o += ['element=%s|%s' % (e.name, ns([e.z, e.stoich, e.mass])) for e in s.elements]
    o += ['units=' + n(s.units), 'range=' + ns([s.emin, s.emax]), 'energies=' + ns(s.energies)]
    return '\n'.join(o) + '\n' + s.to_string()


def dump_dat(data, cursor, ignore):
    with tempfile.NamedTemporaryFile() as f:
        f.write(data)
        f.flush()
        o = []
        try:
            for row in trim._iter_trim_dat(trim._trim_dat_lines(f.name), start_cursor=cursor, ignore_atomic_number=ignore):
                o.append(','.join(('q' if isinstance(v, trim._QuotedDatValue) else '') + ('null' if v is None else bits(float(v))) for v in row))
        except trim.TrimRuntimeError as e:
            o.append('E%d' % e.code)
    return '\n'.join(o)


def attempt(f, *a):
    try:
        return f(*a)
    except Exception:
        return 'ERR'


def parse(name, raw):
    kind = SrInput if name.upper().endswith('SR.IN') else TrimInput
    return attempt(lambda: (dump_sr if kind is SrInput else dump_trim)(kind.parse(raw.decode('latin-1'))))


hexed = lambda s: s.encode('utf-8').hex()
# Long expected texts are stored as digests.
brief = lambda s: hexed(s) if len(s) < 6000 else 'sha256:' + hashlib.sha256(s.encode('utf-8')).hexdigest()
rows, seeds = [], []
for base in ('reference', 'tools/fixtures'):
    for p in sorted((ROOT / base).rglob('*')):
        if p.is_file() and p.name.upper() in ('TRIM.IN', 'SR.IN', 'TRIM.DAT', 'TRIMIN.SAV'):
            raw, rel = p.read_bytes(), p.relative_to(ROOT).as_posix()
            if p.name.upper() == 'TRIM.DAT':
                for ignore in (False, True):
                    rows.append('dat%d\t%s\t%s' % (ignore, rel, brief(dump_dat(raw, 0, ignore))))
            else:
                rows.append('in\t%s\t%s' % (rel, hexed(parse(p.name, raw))))
                if base == 'reference':
                    seeds.append((p.name, raw))
            if base == 'reference':
                copy_to = OUT / rel
                copy_to.parent.mkdir(parents=True, exist_ok=True)
                copy_to.write_bytes(raw)
save('inputs.tsv', rows)


def mutate(raw, alphabet):
    b = bytearray(raw)
    for _ in range(rnd.randint(1, 3)):
        i = rnd.randrange(len(b))
        kind = rnd.randrange(4)
        j = min(len(b), i + rnd.choice((1, 1, 2, 8)))
        if kind == 0:
            del b[i:j]
        elif kind == 1:
            b[i:i] = bytes(rnd.choice(alphabet) for _ in range(rnd.randint(1, 3)))
        elif kind == 2:
            b[i] = rnd.choice(alphabet)
        else:
            b[i:i] = b[i:j]
        if not b:
            b = bytearray(b' ')
    return bytes(b)


rows = []
for _ in range(400 * SCALE):
    name, raw = rnd.choice(seeds)
    m = mutate(raw, b'0123456789  ..,,-+eE"\r\n\t=Aa\xe9\xa0')
    rows.append('%s\t%s\t%s' % (name, m.hex(), hexed(parse(name, m))))
save('mutated_inputs.tsv', rows)

HEAD = ''.join('header %d\r\n' % i for i in range(1, 11))
ODD = ['#NULL#', '#TRUE#', '#false#', '#1/2/2001#', '#12/29/1899 06:00#', '#12/31/1899 6:30#', '#2000-02-29#', '#2001-02-29#', '#13/1/2000#', '#12:45#',
       '#24:00#', '#1/2/2001 23:59#', '#x#', '#', '##', '&H10', '&HFFFF', '&H10000', '&hffffffff', '&H100000000', '&O17', '-&H8000', '&O200000', '&H', '&',
       '1D3', '1.5d-2', '.5D2', '1D', 'abc', '""', '"5"', '" 7 "', '"1e3"', '"x"', '"5', '1_000', '1__0', '1e400', 'nan', '-', ',', ',,', '+.5', '5.', '- 5']


def dat_case():
    text = HEAD if rnd.random() < .95 else HEAD[:rnd.randint(0, 90)]
    for i in range(rnd.randint(0, 4)):
        fields = [rnd.choice(ODD) if rnd.random() < .12 else '%s%.*g' % (rnd.choice(('', '-', '+')), rnd.randint(1, 9), 10 ** rnd.uniform(-3, 5)) for _ in range(8)]
        text += rnd.choice(('%6d', 'B%5d', 'B %4d', '%5d ')) % i + rnd.choice((' ', '  ', '')) + rnd.choice((' ', ' ', ',', '  ', '\t')).join(fields) + rnd.choice(('\r\n', '\r\n', '\n', '\r\n\r\n', '\r', ''))
    return text.encode('latin-1')


rows = []
for _ in range(3000 * SCALE):
    raw, cursor, ignore = dat_case(), rnd.choice((0, 0, 0, 1, 2)), rnd.random() < .5
    rows.append('%s\t%d\t%d\t%s' % (raw.hex(), cursor, ignore, hexed(dump_dat(raw, cursor, ignore))))
for p in sorted((ROOT / 'tools/fixtures').rglob('*')):
    if p.is_file() and p.name.upper() in ('TRANSMIT.TXT', 'BACKSCAT.TXT', 'SPUTTER.TXT') and p.stat().st_size < 3000:
        raw = p.read_bytes()
        rows.append('%s\t0\t0\t%s' % (raw.hex(), hexed(dump_dat(raw, 0, False))))
save('dat_cases.tsv', rows)

# ------------------------------------------------------------------ TRIM.cfg
stock_cfg = (DATA / 'TRIM.cfg').read_bytes()


def cfg_case(raw):
    with tempfile.NamedTemporaryFile() as f:
        f.write(raw)
        f.flush()
        try:
            s = trim_settings.read_trim_cfg(f.name)
        except trim.TrimRuntimeError as e:
            read = 'E%d' % e.code
        except Exception:
            read = 'ERR'
        else:
            read = '\n'.join([ns(s.ion_colors), *(ns(r) for r in s.recoil_colors), ns(s.label), ns(s.distributions), ns(s.background), n(s.recoil_limit)])
            colors = [*s.ion_colors, *(v for r in s.recoil_colors for v in r), *s.label, *s.distributions, *s.background]
            if not all(-2 ** 31 <= v < 2 ** 31 for v in colors):
                read = 'LONG'                  # Python keeps colors beyond a VB Long; the crate rejects them
            else:
                read += ''.join('\n' + trim_settings.render_gui_exit_cfg(s, background=b).hex() for b in (0, 16777215))
    built = attempt(lambda: trim_settings.build_trim_cfg(12345, base=raw).hex())
    return '%s\t%s\t%s' % (raw.hex(), hexed(read), built)


rows = [cfg_case(stock_cfg)]
at = stock_cfg.index(b' 200000')
for limit in ('0', '1', '0.5', '0.6', '1.5', '2.5', '17', '500000', '500000.5', '500001', '2147483647', '2147483648', '-1', '1e3', 'x', '', '5 5', '5,', '+7'):
    rows.append(cfg_case(stock_cfg[:at] + b' ' + limit.encode() + stock_cfg[at + 7:]))
for _ in range(100 * SCALE):
    rows.append(cfg_case(mutate(stock_cfg, b'0123456789  ..,,-+eE\r\n\t')))
save('cfg.tsv', rows)

# ------------------------------------------------------------------ tables
rows = []
table = vb_numeric.load_scoef03_native_2013(DATA / 'SCOEF03.DAT')
for r in table.rows:
    rows.append('S\t%d\t%s\t%s' % (r.atomic_number, r.symbol, r.name))
    for c, v in enumerate(r.coefficients, 1):
        rows.append('C\t%d\t%d\t%s\t%d\t%s' % (r.atomic_number, c, v.source_token, v.variant_type, bits(v.as_float)))
records = srmodule.load_snuc03(DATA / 'SNUC03.dat')
for r in records:
    assert srmodule.file_pair_record(records, r.z1, r.z2) is r
    rows.append('N\t%d\t%d\t%s' % (r.z1, r.z2, '\t'.join(map(bits, r.fields))))
for a in catalog.load_atomdata():
    rows.append('\t'.join(['A', str(a.z), a.symbol, a.name, str(a.mai_mass_number)] + [bits(v) for v in (
        a.mai_weight, a.natural_weight, a.density_g_cm3, a.atomic_density_cm3, a.fermi_velocity, a.heat_sublimation,
        a.gas_density_g_cm3, a.gas_atomic_density_cm3)] + [str(a.source_line), a.raw_line]))


def dump_compound(c):
    return '\t'.join(['P', c.name, bits(c.density_g_cm3), ','.join('%d:%s' % (x.atomic_number, bits(x.percentage)) for x in c.components),
                      ','.join(map(bits, c.bond_structure)), 'None' if c.section is None else 'Some ' + c.section, c.display_description,
                      '%d' % len(c.comments), *c.comments,
                      '%d%d%d%d' % (c.is_mass_percent, c.repaired_missing_name_separator, c.repaired_quote_whitespace_before_comma,
                                    c.repaired_trailing_empty_delimiter), str(c.source_data_line), c.raw_data_line])


compounds = catalog.load_compounds()
rows += [dump_compound(c).replace('\t', '\x01') for c in compounds]
save('tables.tsv', rows)

lines = catalog._decode((DATA / 'Compound.dat').read_bytes()).splitlines()
rows = []
special = [c for c in compounds if c.repaired_missing_name_separator or c.repaired_quote_whitespace_before_comma or c.repaired_trailing_empty_delimiter]
for _ in range(1000 * SCALE):
    c = rnd.choice(special) if rnd.random() < .4 else rnd.choice(compounds)
    k = c.source_data_line - 1
    data = lines[k].encode('cp1252')
    if rnd.random() < .9:
        data = mutate(data, b'0123456789  ..,,-+eEdD""%\t')
    raw = b'\r\n'.join([b'# TABLE OF COMPOUNDS AND DATA.', b'*x', data, lines[k + 1].encode('cp1252') or b' ', lines[k + 2].encode('cp1252')]) + b'\r\n'
    out = attempt(lambda: '\n'.join(dump_compound(x).replace('\t', '\x01') for x in catalog.parse_compound_data(catalog._decode(raw))))
    rows.append('%s\t%s' % (raw.hex(), hexed(out)))
save('mutated_compounds.tsv', rows)

# Edited SCOEF03 files: one replaced token each.
rows = []
scoef_lines = (DATA / 'SCOEF03.DAT').read_bytes().decode('ascii').splitlines()
with tempfile.TemporaryDirectory() as tmp:
    for _ in range(150):
        z, column, t = rnd.randint(1, 92), rnd.randint(1, 93), token().strip().replace(' ', '')
        if not t:
            continue
        r = table.rows[z - 1]
        toks = [t if c == column else v.source_token for c, v in enumerate(r.coefficients, 1)]
        edited = list(scoef_lines)
        edited[z - 1] = '"%s" "%s" %s' % (r.symbol, r.name, ' '.join(toks))
        path = Path(tmp) / 'S'
        path.write_text('\r\n'.join(edited) + '\r\n', newline='')
        out = attempt(lambda: bits(vb_numeric.load_scoef03_edited_rows(path, table)[z - 1][column - 1]))
        rows.append('%d\t%d\t%s\t%s' % (z, column, t, out))
save('edited_scoef.tsv', rows)

# ------------------------------------------------------------------ Restore
dirs = sorted({p.parent for p in (ROOT / 'tools/fixtures').rglob('*') if p.name.lower() == 'xrange.sav'})
rows = []
for d in dirs:
    files = {p.name.lower(): p for p in d.iterdir()}
    if len({k for k in files if k.endswith('.sav')}) != 18:
        continue
    ti = TrimInput.parse(files['trimin.sav'].read_bytes().decode('latin-1'))
    nel, nlay = len(ti.elements), len(ti.layers)
    size = files['stopping.sav'].stat().st_size
    tabled = nel + 1 if size // (nlay * 1000) >= 4 * (nel + 1) and ti.cascade not in (1, 4, 6) else 1
    events = trim_restore.VBArray
    tal = __import__('srim._vendor.lunasrim_io.tally', fromlist=['x']).TrimTally(nel, nlay)
    digest = []
    for name, attr in trim_restore.VARIANT_FILES + (('STOPPING.sav', None),):
        count = tabled * nlay * 1000 if attr is None else len(getattr(tal, attr).data)
        cells = trim_restore._binary_get_variants(files[name.lower()].read_bytes(), count)
        encoded = b''.join(map(trim_restore.encode_variant, cells))
        digest.append('%s:%d:%s' % (name, count, hashlib.sha256(encoded).hexdigest()))
    for name, attr in trim_restore.RAW_FILES:
        raw = files[name.lower()].read_bytes().ljust(1600, b'\0')[:1600]
        digest.append('%s:200:%s' % (name, hashlib.sha256(raw).hexdigest()))

    def tdata():
        t = trim_restore.read_tdata(d)
        o = [ns([t['current'], t['total'], t['autosave'], t['trans'], t['back']]),
             '|'.join('t' + v if isinstance(v, str) else n(v) for v in t['ion']), ns(t['sums']), ns(t['lateral']), n(t['previous_x']),
             ns(t['seeds']), ns(t['file_flags']), ns(t['sputter']), n(t['dat_cursor']), '\n'.join(t['ui_tail'])]
        o.append(attempt(lambda: dump_trim(trim_restore.restore_input(copy.deepcopy(ti), t))))
        return '\n'.join(o)
    rows.append('\t'.join((d.relative_to(ROOT).as_posix(), '%d %d %d' % (nel, nlay, tabled), ' '.join(digest), hexed(attempt(tdata)))))
save('restore.tsv', rows)

# TDATA.sav text from random states, with the simulation replaced by plain attributes.


def num():
    k = rnd.randrange(6)
    if k == 0:
        return rnd.choice((0, 1, -3, 100, 40000, 200000))
    if k == 1:
        return F32(10 ** rnd.uniform(-6, 6))
    if k == 2:
        return R8(-10 ** rnd.uniform(-9, 9))
    if k == 3:
        return R8(0.0)
    return R8(10 ** rnd.uniform(-9, 12))


def zones(values):
    """`Print #` with commas (0x463a13): every value starts at the next 14-column zone."""
    line = ''
    for k, v in enumerate(values):
        line += ' ' * (14 - len(line) % 14 if k else 0) + ('' if v is None else vbfmt.vb_format(v, '0.00000E+000'))
    return line.encode()


stock_settings = trim_settings.read_trim_cfg(DATA / 'TRIM.cfg')
tag = lambda v: ('s' if isinstance(v, F32) else '') + n(v)
rows = []
for _ in range(150 * SCALE):
    nel, nl = rnd.randint(1, 6), rnd.randint(1, 4)
    mode, resumed = rnd.randint(1, 5), rnd.random() < .4
    maybe = lambda: None if rnd.random() < .1 else num()
    final = [maybe() for _ in range(9)]
    f = {k: maybe() for k in ('g_a38', 'g_a48', 'g_a50', 'g280', 'g288', 'g290', 'g298', 'g244', 'g1d8', 'g1c4', 'g230', 'g2c0', 'g2c8', 'g2d0',
                              'g2d8', 'g_9f8', 'g_a08', 'g_a10', 'g_a20')}
    sput = [(num(), num()) for _ in range(nel)]
    cell = lambda which: NS(get=lambda k, which=which: sput[k - 2][which])
    tal = NS(n_trans=rnd.randrange(999), n_back=rnd.randrange(999), d994=cell(0), d968=cell(1), **f)
    pos = lambda: abs(num())
    elements = [NS(z=rnd.randint(1, 92), mass=num()) for _ in range(nel)]
    layers = [NS(name=rnd.choice(('Si', 'long layer name here', 'a "q" b', '\xe9')), width=num(), density=num()) for _ in range(nl)]
    ti = NS(target_name=rnd.choice(('Si', 'He (10) into X', '\xb5')), ion_z=rnd.randint(1, 92), ion_mass=num(), energy=num(), angle=num(), elements=elements,
            layers=layers, autosave=rnd.randrange(32000), plot_type=rnd.randint(0, 5), **{k: rnd.randrange(2) for k in (
                'file_sputtered', 'file_ranges', 'file_backscatt', 'file_transmit', 'file_collisions')})
    E3 = [[num() for _ in range(nel + 2)] for _ in range(3)]
    sim = NS(final_state=final, mode=mode, rng=NS(s1=rnd.getrandbits(31), s2=rnd.getrandbits(31)), nsp=nel + 1, nl=nl, g1e0=rnd.randrange(3), Ed=E3[0], El=E3[1],
             Es=E3[2], bot=[0] + [num() for _ in range(nl)], comp=[None] + [[0, 0] + [num() for _ in range(nel)] for _ in range(nl)], g160=num(), xmin=num(),
             xmax=num(), binw=num(), nions=rnd.randrange(99999), restore_start_ion=0, final_fate='back', dat_rows=rnd.randrange(9999),
             trim_settings=stock_settings if rnd.random() < .5 else None, _restore_writes=rnd.randrange(2))
    events = NS(tal=tal, ion_stats=lambda: None, ti=ti)
    current, total = rnd.randrange(99999), rnd.randrange(99999)
    saves = sim._restore_writes
    with tempfile.TemporaryDirectory() as tmp:
        # The text is complete before the binary files, which this stand-in lacks.
        try:
            trim_restore.write_restore(tmp, sim, events, ti, None, current, resumed=resumed, total=total)
        except (AttributeError, trim_restore.struct.error):
            pass
        except Exception as e:
            if getattr(e, 'code', None) != 5:
                raise
        expected = (Path(tmp) / 'TDATA.sav').read_bytes()
    # The port puts two blanks between the sums, which only holds without negative ones.
    lines, sums = expected.split(b'\r\n'), list(f.values())[3:] + final[8:]
    lines[15], lines[17], lines[18] = zones(sums[:8]), zones(sums[8:12]), zones(sums[12:])
    expected = b'\r\n'.join(lines)
    files = [ti.file_sputtered, ti.file_ranges, ti.file_backscatt, ti.file_transmit]
    files = [2 * v for v in files] if resumed else files
    flags = [mode, *files, (2 if resumed else 1) if ti.file_collisions else 0, sim.g1e0, sim.rng.s1, sim.rng.s2]
    opt = lambda vs: ' '.join('-' if v is None else tag(v) for v in vs)
    state = [ti.target_name, ' '.join(map(str, (ti.ion_z, current, total, ti.autosave, tal.n_trans, tal.n_back, *flags))),
             opt([ti.ion_mass, ti.energy, ti.angle, sim.g160, min(sim.Ed[2:2 + nel]), sim.xmin, sim.xmax, sim.binw]), opt(final[:8]),
             opt(f[k] for k in ('g_a38', 'g_a48', 'g_a50', 'g280', 'g288', 'g290', 'g298', 'g244', 'g1d8', 'g1c4', 'g230', 'g2c0', 'g2c8', 'g2d0', 'g2d8',
                                'g_9f8', 'g_a08', 'g_a10', 'g_a20')) + ' ' + opt(final[8:]),
             ' '.join('%d %s' % (e.z, opt([e.mass, sim.Ed[k + 2], sim.El[k + 2], sim.Es[k + 2], *sput[k]])) for k, e in enumerate(elements)),
             '|'.join('%s\x01%s' % (l.name, opt([l.width, sim.bot[k + 1], l.density, *sim.comp[k + 1][2:]])) for k, l in enumerate(layers)),
             str(sim.dat_rows) if mode >= 4 else '-',
             '%d %d %d %d %d' % (saves, sim.trim_settings is not None, resumed, ti.plot_type, sim.xmax - sim.xmin <= 1)]
    rows.append('\t'.join(state + [expected.hex()]))
save('tdata.tsv', rows)
