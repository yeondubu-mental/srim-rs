#!/usr/bin/env python3
"""Randomized differential test against the original SRIM-2013 programs under Wine.

    python3 -B tools/fuzz_oracle.py sr   [--count 100]
    python3 -B tools/fuzz_oracle.py trim [--count 40]
    python3 -B tools/fuzz_oracle.py list|dat|resume [--count 20]
    python3 -B tools/fuzz_oracle.py all  [--seed 20261224] [--jobs 4] [--case N ...] [--keep DIR]
    python3 -B tools/fuzz_oracle.py replay TRIM.IN|SR.IN ... [--keep DIR]
    python3 -B tools/fuzz_oracle.py inputs --keep DIR          # write the inputs, run nothing

Case N of a kind depends only on the seed and N. Each worker copies the oracle
prefix to a temporary directory, which is removed at the end; the prefix itself
is only read. Everything is compared byte for byte: tables of SRModule.exe, and
all text files and `SRIM Restore` files of TRIM.exe. Only date and time fields in
recognized text headers are masked. Pictures of
the plot window (`TP0.bmp` to `TP3.bmp`, empty under Wine) are not compared.

`list` tests SR.IN files with single energies, `dat` calculation types 4 to 8 with a
random TRIM.DAT, and `resume` ends a run, raises the ion total in its TDATA.sav and
continues it with TRIMAUTO = 2. `all` is `sr` and `trim`. With `--scoef03` both programs
read another table of stopping coefficients. For `dat` and `resume` the
calls of MsgBox that ask for a cascade file or only report something are replaced by
their answer in the temporary copy of TRIM.exe, and a resumed run ends itself after
its last ion as an automatic run does; nothing else in it is changed.

A VB run-time error shows a message box; its number is read from Wine's `msgbox`
trace. Set SRIM_ORACLE_DISMISS to the compiled tools/dismiss_vb_error.c helper
to close the dialog and compare all bytes. Without it, the program is killed at
the dialog. A text file missing up to 512 trailing bytes at that point counts as
a matching prefix, separately from complete files. Saves must match in full.
A case that srim-rs finishes and the original does not within `--timeout` is
reported apart: only the text it has written by then is compared, as prefixes.

Needs Python 3.10 or newer (`TemporaryDirectory(ignore_cleanup_errors=True)`) and nothing
outside the standard library.

Environment: SRIM_ORACLE_PREFIX, SRIM_ORACLE_WINE (directory of `wine` and
`wineserver`), SRIM_ORACLE_LIBS, SRIM_BIN.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import date
import json
import math
import os
from pathlib import Path
import queue
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import zlib

ROOT = Path(__file__).resolve().parent.parent
ORIGIN = Path.home() / 'Applications/Sikarugir/Origin2020.app/Contents'
PREFIX = Path(os.environ.get('SRIM_ORACLE_PREFIX', Path.home() / 'Documents/srim-oracle-prefix'))
WINE = Path(os.environ.get('SRIM_ORACLE_WINE', ORIGIN / 'SharedSupport/wine/bin'))
LIBS = os.environ.get('SRIM_ORACLE_LIBS', str(ORIGIN / 'Frameworks'))
SRIM = Path(os.environ.get('SRIM_BIN', ROOT / 'target/release/srim'))
DISMISS = os.environ.get('SRIM_ORACLE_DISMISS')
STD = Path('drive_c/Program Files/SRIM-2013-Std')
SEED = 20261224
SR_TIMEOUT, TRIM_TIMEOUT = 40, 900


# ------------------------------------------------------------------ inputs

def atoms():
    """Symbol, name, isotope mass, natural mass, solid and gas density by Z."""
    table = {}
    for line in (ROOT / 'crates/srim-io/data/ATOMDATA').read_text('latin-1').splitlines()[2:]:
        f = line.split()
        if len(f) >= 11 and f[0].isdigit():
            table[int(f[0])] = (f[1], f[2], float(f[4]), float(f[5]), float(f[6]), float(f[9]))
    assert len(table) == 92, len(table)
    return table


ATOMS = atoms()


class Dice:
    """Draws made from random() alone, whose sequence Python guarantees."""

    def __init__(self, *key):
        self.r = random.Random('/'.join(map(str, key)))

    def u(self, a=0.0, b=1.0):
        return a + (b - a) * self.r.random()

    def log(self, a, b):
        return math.exp(self.u(math.log(a), math.log(b)))

    def int(self, a, b):
        return min(b, a + int(self.u() * (b - a + 1)))

    def pick(self, items):
        return items[self.int(0, len(items) - 1)]

    def yes(self, p):
        return self.u() < p

    def number(self, v, digits=None):
        """v with a random number of digits, in the ways SRIM's own files write it."""
        text = f'{v:.{digits or self.int(1, 7)}g}'
        if 'e' in text:
            text = f'{float(text):.12f}'.rstrip('0').rstrip('.') if abs(v) < 1 else str(int(float(text)))
        return text[1:] if text.startswith('0.') and self.yes(.5) else text


def distinct(d, n):
    zs = []
    while len(zs) < n:
        z = d.int(1, 92)
        if z not in zs:
            zs.append(z)
    return zs


def target_mass(d, z):
    return d.number(ATOMS[z][3], 6) if d.yes(.85) else d.number(ATOMS[z][3] * d.u(.97, 1.03))


def ion_mass(d, z):
    return d.number(ATOMS[z][d.pick([2, 3])], 6) if d.yes(.85) else d.number(ATOMS[z][2] * d.u(.95, 1.05))


def sr_input(seed, n, kind='sr'):
    d = Dice(kind, seed, n)
    z1, zs = d.int(1, 92), distinct(d, d.int(1, 4))
    gas = d.yes(.35)
    density = d.log(5e-5, 2e-2) if gas else d.log(.08, 22.5)
    correction = '1' if d.yes(.35) else d.number(d.u(.85, 1.15))
    integer = d.yes(.5)
    counts = [str(d.int(1, 12)) if integer else d.number(d.log(.02, 20)) for _ in zs]
    if kind == 'list' or d.yes(.3):
        limits, energies = '0    0', [d.number(d.log(.01, 5e5)) for _ in range(d.int(3, 25))] + ['0']
    else:
        a = d.log(.01, 2e4)
        limits, energies = f'{d.number(a)}    {d.number(min(5e5, a * d.log(5, 1e6)))}', []
    lines = ['---Stopping/Range Input Data (Number-format: Period = Decimal Point)', '---Output File Name',
             f'"Fuzz {n:03}.txt"', '---Ion(Z), Ion Mass(u)', f'{z1}   {ion_mass(d, z1)}',
             '---Target Data: (Solid=0,Gas=1), Density(g/cm3), Compound Corr.',
             f'{int(gas)}    {d.number(density)}    {correction}',
             '---Number of Target Elements', f' {len(zs)} ',
             '---Target Elements: (Z), Target name, Stoich, Target Mass(u)']
    lines += [f'{z}   "{ATOMS[z][1]}"   {c}   {target_mass(d, z)}' for z, c in zip(zs, counts)]
    lines += ['---Output Stopping Units (1-8)', f' {n % 8 + 1}',
              '---Ion Energy : E-Min(keV), E-Max(keV)', f' {limits}'] + energies
    return ('\r\n'.join(lines) + '\r\n').encode('latin-1')


# Atomic numbers of the ion, one group after the other.
IONS = [(1, 1), (2, 2), (3, 3), (4, 10), (11, 20), (21, 36), (37, 56), (57, 79), (80, 88), (89, 92)]


def trim_input(seed, n):
    d = Dice('trim', seed, n)
    z1 = d.int(*IONS[n % len(IONS)])
    mode = [1, 2, 3, 2, 1][(n + n // len(IONS)) % 5]
    # Cascades cost time in proportion to the energy that goes into recoils.
    top = 2e5 if mode == 1 else {1: 2e4, 2: 5e3}.get(z1, 600 if z1 <= 10 else 120)
    if mode == 3 and z1 > 36:
        top = 25                         # one collision per monolayer in every cascade
    energy = d.log(.5, top)
    zs = distinct(d, d.int(1, 5))
    if len(zs) > 1 and d.yes(.2):
        zs[-1] = zs[0]                   # TRIM lists an element once per layer that has it
    count = d.int(1, 4)
    # Every layer has an element of its own as far as there are enough.
    members = [{k for k in range(len(zs)) if k % count == j or d.yes(.25)} or {d.int(0, len(zs) - 1)}
               for j in range(count)]
    # Order of magnitude of the range, so that ions stop in, cross and leave the target.
    scale = 90 * energy ** (.75 if energy < 1000 else 1.5) * (1000 ** -.75 if energy >= 1000 else 1) * 8 / (z1 + 4) + 20
    layers = []
    for j in range(count):
        gas = count > 1 and d.yes(.25) or d.yes(.08)
        solid = sum(ATOMS[zs[k]][4] for k in members[j]) / len(members[j])
        density = d.log(2e-4, 8e-3) if gas else max(.07, solid * d.u(.6, 1.2))
        width = scale * d.log(.15, 6) / count * (2 / density if gas else 4 / (density + 1))
        if mode == 3:
            width = min(width, 1e6 if gas else 6000)
        width = max(width, 5)
        stoich = [d.number(d.u(.05, 1)) if k in members[j] else '0' for k in range(len(zs))]
        if len(members[j]) == 1 and d.yes(.7):
            stoich = ['1' if s != '0' else '0' for s in stoich]
        layers.append((str(max(5, round(width))) if d.yes(.6) else d.number(width, d.int(3, 7)),
                       d.number(density, d.int(2, 6)), stoich, int(gas),
                       '1' if d.yes(.5) else d.number(d.u(.85, 1.15), d.int(2, 7))))
    total = sum(float(l[0]) for l in layers)
    window = '0 0'
    if d.yes(.45):
        a = 0 if d.yes(.3) else total * d.u(0, .6)
        b = min(total, a + max(3, total * d.u(.1, .8)))
        a, b = (round(a), round(b)) if d.yes(.6) else (round(a, 2), round(b, 2))
        window = f'{a} {b}' if b - a > 2 else '0 0'
    ions = d.int(25, 60)
    angle = '0' if d.yes(.3) else str(d.int(1, 85)) if d.yes(.5) else d.number(d.u(0, 85), 4)
    autosave = d.pick(['0', '7', '10', '25', '1000', '10000', '32000', '32767', '100000'])
    flags = [int(d.yes(.6)) for _ in range(4)] + [d.pick([0, 1, 2])]
    exyz = 0 if d.yes(.5) else max(1, round(energy * 1000 / d.log(3, 60)))
    names = [ATOMS[z][0] for z in zs]
    line = lambda items: ' ' + '  '.join(map(str, items))
    ed = [d.int(8, 90) if d.yes(.7) else d.number(d.u(8, 90), 4) for _ in zs]
    lattice = [d.int(0, 6) if d.yes(.6) else d.number(d.u(.1, 8), 3) for _ in zs]
    surface = [d.number(d.u(.8, 9), 3) for _ in zs]
    text = ['==> SRIM-2013.00 This file controls TRIM Calculations.',
            'Ion: Z1 ,  M1,  Energy (keV), Angle,Number,Bragg Corr,AutoSave Number.',
            line([z1, ion_mass(d, z1), d.number(energy, d.int(1, 5)), angle, ions, 1, autosave]),
            'Cascades(1=No;2=Full;3=Sputt;4-5=Ions;6-7=Neutrons), Random Number Seed, Reminders',
            line([mode, d.int(0, 32767), 0]),
            'Diskfiles (0=no,1=yes): Ranges, Backscatt, Transmit, Sputtered, Collisions(1=Ion;2=Ion+Recoils), Special EXYZ.txt file',
            line(flags + [exyz]),
            'Target material : Number of Elements & Layers',
            f'"Fuzz {n:03}"  {len(zs)}  {count}',
            'PlotType (0-5); Plot Depths: Xmin, Xmax(Ang.) [=0 0 for Viewing Full Target]',
            f' {d.pick([5, 5, 5, 0])} {window}',
            'Target Elements:    Z   Mass(amu)']
    text += [f'Atom {k + 1} = {s} =      {z}  {target_mass(d, z)}' for k, (s, z) in enumerate(zip(names, zs))]
    text += ['Layer   Layer Name /               Width Density    ' + '  '.join(f'{s}({z})' for s, z in zip(names, zs)),
             'Numb.   Description                (Ang) (g/cm3)    ' + '  '.join('Stoich' for _ in zs)]
    text += [f' {j + 1}      "Layer {j + 1}"           {w}  {r}  ' + '  '.join(s) for j, (w, r, s, _, _) in enumerate(layers)]
    text += ['0  Target layer phases (0=Solid, 1=Gas)', ' '.join(str(l[3]) for l in layers) + ' ',
             'Target Compound Corrections (Bragg)', line(l[4] for l in layers),
             'Individual target atom displacement energies (eV)', line(ed),
             'Individual target atom lattice binding energies (eV)', line(lattice),
             'Individual target atom surface binding energies (eV)', line(surface),
             'Stopping Power Version (1=2011, 0=2011)', ' 0 ']
    return ('\r\n'.join(text) + '\r\n').encode('latin-1')


def whole(data, d):
    """Most decimal fractions of an input file as whole numbers, which VB5 keeps in other types."""
    number = re.compile(r'(?<![\w."-])(\d+\.\d*|\.\d+)(?![\w."])')
    return number.sub(lambda m: str(max(1, round(float(m[0])))) if d.yes(.85) else m[0],
                      data.decode('latin-1')).encode('latin-1')


def scoef03(d):
    """The installed SCOEF03.DAT with other numbers in every row, written in various ways."""
    def text(v):
        if abs(v) >= 1 and d.yes(.15):
            return str(round(v))
        return d.pick(['{:.8E}', '{:.10g}', '{:.17g}', '{:.12g}']).format(v).replace('0.', '.', d.yes(.5) and abs(v) < 1)
    rows = []
    for row in (ROOT / 'crates/srim-io/data/SCOEF03.DAT').read_text('latin-1').splitlines():
        names, numbers = re.fullmatch(r'("[^"]*" *"[^"]*") *(.*)', row).groups()
        numbers = [0, *map(float, numbers.split())]
        out = numbers[1:2]
        for column in range(2, 94):
            # The coefficients of a polynomial cancel, so that they get one factor and all digits.
            polynomial = 41 <= column <= 66 or 70 <= column <= 88
            if column in (41, 54, 70, 81) or not polynomial:
                exponent = 11 <= column <= 40 and column % 10 in (2, 4, 6)
                factor = d.u(.97, 1.03) if exponent else d.u(.9, 1.1)
            v = numbers[column] * factor
            out.append(f'{v:.10E}' if polynomial else text(v))
        rows.append(f'{names} {int(out[0])} ' + ' '.join(out[1:]))
    return ('\r\n'.join(rows) + '\r\n').encode('latin-1')


def edited(data, line, change):
    """`data` with `change` applied to the fields of one line, counted from 1."""
    lines = data.decode('latin-1').split('\r\n')
    lines[line - 1] = ' ' + '  '.join(change(lines[line - 1].split()))
    return '\r\n'.join(lines).encode('latin-1')


def dat_input(seed, n):
    """TRIM.IN of type 4 to 8 and TRIM.DAT."""
    d = Dice('dat', seed, n)
    mode, count = 4 + n % 5, d.int(2, 14)
    base = trim_input(seed, 1000 + 10 * n + d.int(3, 9))
    lines = base.decode('latin-1').split('\r\n')
    energy = min(float(lines[2].split()[2]), 60 if mode in (5, 7, 8) else 25)
    base = edited(base, 3, lambda f: f[:2] + [d.number(energy)] + ['0'] + [str(count)] + f[5:])
    base = edited(base, 5, lambda f: [str(mode)] + f[1:])
    lines = base.decode('latin-1').split('\r\n')
    e0 = float(lines[2].split()[2]) * 1000
    elements, layers = map(int, lines[8].rsplit('"', 1)[1].split())
    zs = [l.split('=')[2].split()[0] for l in lines[12:12 + elements]]
    first = 14 + elements
    depth = sum(float(l.rsplit('"', 1)[1].split()[0]) for l in lines[first:first + layers])
    text = [f'==> random TRIM.DAT {n}'] + ['='] * 9
    text[7] = ('= Title ' + 'of random length ' * 6)[:d.pick([0, 1, 2, 30, 58, 78, 100])]
    for k in range(count):
        c = [d.u(-1, 1) for _ in range(3)]
        if d.yes(.15):
            c = [1, 0, 0]
        norm = math.sqrt(sum(v * v for v in c))
        c = [f'{v / norm:.7f}' if d.yes(.8) else d.number(abs(v / norm), 3) for v in c]
        e = e0 * d.u() ** 2 if d.yes(.9) else d.pick([.5, 1, e0, e0 * 1.01])
        x = 0 if d.yes(.3) else depth * d.u(0, 1) if d.yes(.95) else depth * 1.01
        form = d.pick(['{:.7E}', '{:.5E}', '{:.4f}'])
        y, z = ['0' if d.yes(.3) else form.format(d.u(-500, 500)) for _ in range(2)]
        text.append(f'{k + 1:05} ' + ' '.join([d.pick(zs) if mode in (6, 8) else str(d.int(1, 92)),
                                               form.format(max(e, 1e-3)), form.format(x), y, z] + c))
    return base, ('\r\n'.join(text) + '\r\n').encode('latin-1')


def resume_input(seed, n):
    """TRIM.IN of a run that is continued, TRIM.DAT or None, and the new ion total."""
    d = Dice('resume', seed, n)
    done, more = d.int(1, 12), d.int(1, 12)
    if n % 4 == 3:
        base, dat = dat_input(seed, 500 + n)
        rows = dat.count(b'\r\n') - 10
        done = d.int(1, max(1, rows - 1))
        return edited(base, 3, lambda f: f[:4] + [str(done)] + f[5:]), dat, rows
    base = trim_input(seed, 3000 + d.int(0, 999))
    top = 2000 if base.split(b'\r\n')[4].split()[0] == b'1' else 60
    autosave = d.pick(['10000', str(d.int(1, 5))])
    return (edited(base, 3, lambda f: f[:2] + [d.number(min(float(f[2]), top)), f[3], str(done), f[5], autosave]),
            None, done + more)


# ------------------------------------------------------------------ oracle

# Calls of rtcMsgBox in TRIM.exe: the question for a file of each cascade, the load
# of the pointer for the question whether to file every collision, and boxes that only
# report something (the file is active, no details with this damage model, three places
# for a skipped row of TRIM.DAT, and the end of a TRIM.DAT calculation). LAST_ION is
# reached when all ions are done: `If` TRIMAUTO `= 1 Then` save and end, `Else` ask.
CASCADE_FILE, EVERY_COLLISION = 0x448f23, 0x4490e8
REPORTS = [0x449052, 0x449271, 0x4498ad, 0x44a279, 0x44a9f2, 0x455fed]
LAST_ION = 0x455b2d
UNUSED = 0x4fcff4                                # zero bytes behind the code


def answer_boxes(program, cascade_file, every_collision):
    code = bytearray(program.read_bytes())

    def patch(address, old, new):
        at = address - 0x400c00                  # file offset in .text
        if code[at:at + len(old)] != old or len(old) != len(new):
            raise ValueError(f'unexpected TRIM.exe instructions at {address:#x}')
        code[at:at + len(old)] = new
    for address, answer in [(CASCADE_FILE, 6 if cascade_file else 7)] + [(a, 1) for a in REPORTS]:
        # push answer; pop eax; add esp, 20 (the five arguments)
        patch(address, bytes.fromhex('ff1558e45000'), bytes([0x6a, answer, 0x58, 0x83, 0xc4, 0x14]))
    # mov esi, UNUSED, where the function is: mov eax, answer; ret 20
    patch(EVERY_COLLISION, bytes.fromhex('8b3558e45000'), b'\xbe' + UNUSED.to_bytes(4, 'little') + b'\x90')
    patch(UNUSED, bytes(8), bytes([0xb8, 6 if every_collision else 7, 0, 0, 0, 0xc2, 20, 0]))
    # Modes >= 5 jump past the comparison, but still need TRIMAUTO = 1
    # to dismiss the Restore directory picker after the last ion.
    patch(LAST_ION - 6, bytes.fromhex('0f83e0030000'), b'\x90' * 6)
    # cmp TRIMAUTO, 1; je end  ->  mov TRIMAUTO, 1; jmp end: a resumed run also ends itself
    patch(LAST_ION, bytes.fromhex('66833df0d24f0001 0f84d2030000'), bytes.fromhex('66c705f0d24f000100 e9d2030000'))
    program.write_bytes(code)


class Oracle:
    """One temporary copy of the prefix."""

    def __init__(self, work):
        self.prefix = Path(tempfile.mkdtemp(prefix='prefix-', dir=work)) / 'p'
        clone(PREFIX, self.prefix)
        self.std = self.prefix / STD
        self.env = dict(os.environ, DYLD_LIBRARY_PATH=LIBS, LC_ALL='C', WINEPREFIX=str(self.prefix), WINEDEBUG='-all')
        self.server('-p')                # keeps the server between programs

    def server(self, option):
        subprocess.run([WINE / 'wineserver', option], env=self.env, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, timeout=60)

    def reset(self, sub):
        """Fresh installed files below the SRIM directory."""
        shutil.rmtree(self.std / sub)
        clone(PREFIX / STD / sub, self.std / sub)

    def run(self, directory, program, timeout):
        """'ok', the number of the run-time error, 'loop' or the text of another box."""
        p = subprocess.Popen([WINE / 'wine', program], cwd=directory, env=dict(self.env, WINEDEBUG='-all,+msgbox'),
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        boxes = queue.Queue()

        def listen():
            for line in p.stderr:
                if b'msgbox' in line:
                    boxes.put(line.decode('latin-1').strip())
        threading.Thread(target=listen, daemon=True).start()
        end, box = time.monotonic() + timeout, None
        while p.poll() is None and time.monotonic() < end and box is None:
            try:
                box = boxes.get(timeout=.05)
            except queue.Empty:
                pass
        if box is None and p.poll() is None:
            box = 'loop'
        if box is None:
            try:
                box = boxes.get(timeout=.2)
            except queue.Empty:
                return 'ok' if p.returncode == 0 else f'exit {p.returncode}'
        code = re.search(r"Run-time error '(\d+)'", box)
        if code and DISMISS:
            # The trace can arrive before the window is visible.
            for _ in range(5):
                reply = subprocess.run([WINE / 'wine', Path(DISMISS).resolve()], env=self.env,
                                       stdin=subprocess.DEVNULL, timeout=20)
                if reply.returncode == 0:
                    p.wait(timeout=60)
                    return code[1]
                time.sleep(.2)
            raise RuntimeError('could not dismiss the VB error dialog')
        self.server('-k')
        p.kill()
        p.wait()
        time.sleep(.5)
        self.server('-p')
        return code[1] if code else box

    def close(self):
        self.server('-k')
        time.sleep(.5)
        shutil.rmtree(self.prefix.parent, ignore_errors=True)


def clone(source, target):
    """Copy a tree; as copy-on-write clones where the file system has them."""
    if sys.platform != 'darwin' or subprocess.run(['/bin/cp', '-Rc', source, target], stderr=subprocess.DEVNULL).returncode:
        shutil.rmtree(target, ignore_errors=True)
        shutil.copytree(source, target, symlinks=True)


# -------------------------------------------------------------- comparison

DATE_LINE = re.compile(rb'\s*(Calc\. Date=|Calculation Date=|Calc\. date |[=-]+ +\d\d:\d\d:\d\d on )')
STAMP = re.compile(rb'\d\d:\d\d:\d\d|\d\d-\d\d-\d{4}|[A-Z][a-z]+ \d\d, \d{4}')


def masked(data):
    return b'\n'.join(STAMP.sub(b'#', l) if DATE_LINE.match(l) else l for l in data.split(b'\n'))


def first_difference(a, b):
    for k, (x, y) in enumerate(zip(a.split(b'\n') + [None], b.split(b'\n') + [None])):
        if x != y:
            return f'line {k + 1}: original {(x or b"<end>")[:160]!r}, srim-rs {(y or b"<end>")[:160]!r}'
    return 'equal lines, different length'


def rust(arguments, output):
    p = subprocess.run([SRIM, *arguments], capture_output=True, timeout=600)
    text = p.stderr.decode()
    code = re.search(r"Run-time error '(\d+)'", text)
    outcome = 'ok' if p.returncode == 0 else code[1] if code else 'loop' if 'loops without' in text else text.strip()
    files = {f.relative_to(output).as_posix(): f.read_bytes() for f in output.rglob('*') if f.is_file()} if output.exists() else {}
    return outcome, files


def compare(result, native, ours):
    killed = result['original'] == 'loop' or result['original'].isdigit() and not DISMISS
    # The time limit ends slow programs as well as endless loops. If srim-rs finishes, the
    # text that the original has written by then must be the beginning of the same files.
    result['unfinished'] = result['original'] == 'loop' and result['srim-rs'] == 'ok'
    native, ours = ({k.lower(): (k, v) for k, v in side.items()} for side in (native, ours))
    if result['unfinished']:
        native = {k: v for k, v in native.items() if not k.endswith('.sav')}
        ours = {k: v for k, v in ours.items() if k in native}
    for key in sorted(native.keys() | ours.keys()):
        kind = 'sav' if key.endswith('.sav') else 'txt'
        if key not in native or key not in ours:
            result['bad'].append(f'{key}: only written by {"srim-rs" if key in ours else "the original"}')
            continue
        (name, a), (own, b) = native[key], ours[key]
        result[kind] += 1
        if name != own:
            result['bad'].append(f'{name}: srim-rs names it {own}')
        elif a == b:
            result['raw'] += 1
        elif kind == 'txt' and masked(a) == masked(b):
            result['dated'] += 1
        elif (kind == 'txt' and killed and 0 < len(b) - len(a) <= (len(b) if result['unfinished'] else 512)
              and masked(a) == masked(b[:len(a)])):
            result['buffered'] += 1
        else:
            if kind == 'sav' and key.rsplit('/', 1)[-1] != 'tdata.sav':
                offset = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                result['bad'].append(f'{name}: byte {offset}: original {a[offset:offset+8].hex()}, srim-rs {b[offset:offset+8].hex()}')
            else:
                result['bad'].append(f'{name}: ' + first_difference(masked(a), masked(b)))


def edited_table(work, table, installed):
    """Give both programs another SCOEF03.DAT; the option of srim-rs."""
    if table is None:
        return []
    for file in (installed, work / 'SCOEF03.DAT'):
        file.write_bytes(table)
    return ['--scoef03', work / 'SCOEF03.DAT']


def sr_case(oracle, data, table, work, result):
    module = oracle.std / 'SR Module'
    oracle.reset('SR Module')
    options = edited_table(work, table, module / 'SCOEF03.dat')
    before = set(module.iterdir())
    (module / 'SR.IN').write_bytes(data)
    (work / 'SR.IN').write_bytes(data)
    today = date.today().isoformat()
    result['original'] = oracle.run(module, 'SRModule.exe', SR_TIMEOUT)
    native = {f.name: f.read_bytes() for f in module.iterdir() if f not in before}
    result['srim-rs'], ours = rust(['sr', work / 'SR.IN', work / 'out', '--date', today, *options], work / 'out')
    return native, ours


def trim_files(oracle, before):
    files = {}
    for f in oracle.std.rglob('*'):
        if f.is_file() and f not in before and not re.fullmatch(r'TP\d\.bmp', f.name, re.I):
            # Event files and RANGE_3D.txt go to `SRIM Outputs`, the others beside TRIM.exe.
            files[f.relative_to(oracle.std).as_posix().removeprefix('SRIM Outputs/')] = f.read_bytes()
    return files


def trim_case(oracle, data, table, work, result):
    """`data`: TRIM.IN; or TRIM.IN and TRIM.DAT; or these and the ion total after resuming."""
    data, dat, total = (data, None, None) if isinstance(data, bytes) else (*data, None)[:3]
    today = date.today().isoformat()
    oracle.reset('.')
    std = oracle.std
    options = edited_table(work, table, std / 'Data/SCOEF03.DAT')
    if dat is not None or total is not None:
        mode = int(data.split(b'\r\n')[4].split()[0])
        answers = zlib.crc32(data + (dat or b''))
        yes = bool(answers & 1)
        answer_boxes(std / 'TRIM.exe', yes, answers & 2)
        if mode in (6, 8):
            options += ['--cascade-file', 'yes' if yes else 'no']
    if dat is not None:
        for f in std.iterdir():
            if f.name.lower() == 'trim.dat':
                f.unlink()
        (std / 'TRIM.DAT').write_bytes(dat)
        (work / 'TRIM.DAT').write_bytes(dat)
    before = {f for f in std.rglob('*')}
    (std / 'TRIM.IN').write_bytes(data)
    (std / 'TRIMAUTO').write_bytes(b'1\r\n\r\n')
    (work / 'TRIM.IN').write_bytes(data)
    result['original'] = oracle.run(std, 'TRIM.exe', TRIM_TIMEOUT)
    if total is None or result['original'] != 'ok':      # nothing to continue after an error
        native = trim_files(oracle, before)
        start = time.monotonic()
        result['srim-rs'], ours = rust(['trim', work / 'TRIM.IN', work / 'out', '--date', today, *options], work / 'out')
        result['srim-rs seconds'] = round(time.monotonic() - start, 3)
        return native, ours
    # Only what the resumed run finds: SRIM Restore and the event files.
    for f in std.glob('*.txt'):
        if f not in before:
            f.unlink()
    saved = std / 'SRIM Restore/TDATA.sav'
    saved.write_bytes(edited(saved.read_bytes(), 10, lambda f: [f[0], str(total)] + f[2:]))
    for name, folder in [('restore', 'SRIM Restore'), ('previous', 'SRIM Outputs')]:
        (work / name).mkdir()
        for f in (std / folder).iterdir():
            if f.is_file() and f not in before and f.suffix.lower() in ('.sav', '.txt'):
                (work / name / f.name).write_bytes(f.read_bytes())
    (std / 'TRIMAUTO').write_bytes(b'2\r\n\r\n')
    result['original'] = oracle.run(std, 'TRIM.exe', TRIM_TIMEOUT)
    native = trim_files(oracle, before)
    result['srim-rs'], ours = rust(['trim', work / 'TRIM.IN', work / 'out', '--date', today, '--resume', work / 'restore',
                                    '--previous', work / 'previous', '--write-distributions', *options], work / 'out')
    return native, ours


def input_files(kind, data):
    if kind in ('sr', 'list'):
        return {'SR.IN': data}
    data = (data,) if isinstance(data, bytes) else data
    files = {'TRIM.IN': data[0], 'TRIM.DAT': data[1] if len(data) > 1 else None,
             'total.txt': str(data[2]).encode() if len(data) > 2 else None}
    return {k: v for k, v in files.items() if v is not None}


def run_cases(cases, jobs, keep, table=None):
    """cases: (kind, name, input bytes); `table`: another SCOEF03.DAT for both programs."""
    results, pool = [], queue.Queue()
    with tempfile.TemporaryDirectory(prefix='srim-fuzz-', ignore_cleanup_errors=True) as scratch:
        oracles = []
        try:
            for _ in range(min(jobs, len(cases))):
                oracles.append(Oracle(scratch))
                pool.put(oracles[-1])

            def one(case):
                kind, name, data = case
                result = {'kind': kind, 'name': name, 'txt': 0, 'sav': 0, 'raw': 0, 'dated': 0, 'buffered': 0,
                          'unfinished': False, 'bad': []}
                oracle = pool.get()
                start = time.monotonic()
                try:
                    with tempfile.TemporaryDirectory(prefix='case-', dir=scratch) as work:
                        run = sr_case if kind in ('sr', 'list') else trim_case
                        native, ours = run(oracle, data, table, Path(work), result)
                        for folder in ('restore', 'previous') if keep else ():
                            if (Path(work) / folder).exists():
                                shutil.copytree(Path(work) / folder, keep / name / folder)
                    compare(result, native, ours)
                    if result['original'] != result['srim-rs'] and not result['unfinished']:
                        result['bad'].insert(0, f"outcome: original {result['original']}, srim-rs {result['srim-rs']}")
                    if keep:
                        for side, files in [('original', native), ('srim-rs', ours), ('.', input_files(kind, data))]:
                            for file, content in files.items():
                                path = keep / name / side / file
                                path.parent.mkdir(parents=True, exist_ok=True)
                                path.write_bytes(content)
                except Exception as e:                       # a broken comparison is a failure, not a match
                    result['bad'].append(f'harness: {e!r}')
                finally:
                    pool.put(oracle)
                result['seconds'] = round(time.monotonic() - start, 2)
                print(f"{'DIFF' if result['bad'] else 'SLOW' if result['unfinished'] else 'ok  '} {name:<9} "
                      f"outcome={'time limit' if result['unfinished'] else result.get('original')} "
                      f"files={result['txt']}+{result['sav']} {result['seconds']}s", *result['bad'], sep='\n       ' if result['bad'] else ' ', flush=True)
                return result
            with ThreadPoolExecutor(len(oracles)) as threads:
                results = list(threads.map(one, cases))
        finally:
            for oracle in oracles:
                oracle.close()
    return results


def summary(kind, results, seconds):
    bad = sum(bool(r['bad']) for r in results)
    slow = sum(r['unfinished'] and not r['bad'] for r in results)
    failed_alike = sum(r['original'] != 'ok' and not r['bad'] and not r['unfinished'] for r in results)
    total = lambda k: sum(r[k] for r in results)
    print(f"{kind}: {len(results)} cases, {len(results) - bad - slow - failed_alike} matched, {failed_alike} stopped identically, "
          f"{slow} not finished by the original in time, {bad} mismatched; "
          f"{total('txt')} tables/txt + {total('sav')} sav files compared "
          f"({total('raw')} raw-identical, {total('dated')} but for the date, "
          f"{total('buffered')} matching prefixes), {seconds:.1f} s")
    return not bad and not slow


KINDS = {'sr': (sr_input, 100), 'trim': (trim_input, 40), 'list': (lambda seed, n: sr_input(seed, n, 'list'), 20),
         'dat': (dat_input, 20), 'resume': (resume_input, 20)}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('what', choices=[*KINDS, 'all', 'replay', 'inputs'])
    p.add_argument('files', nargs='*', type=Path)
    p.add_argument('--seed', type=int, default=SEED)
    p.add_argument('--count', type=int, help='cases per kind [default: 100 SR, 40 TRIM, 20 of the others]')
    p.add_argument('--case', type=int, nargs='+', help='only these case numbers')
    p.add_argument('--whole', action='store_true', help='write most numbers of TRIM.IN and SR.IN as whole numbers')
    p.add_argument('--scoef03', type=Path, nargs='?', const=Path(), metavar='FILE',
                   help='SCOEF03.DAT for both programs [without FILE: the installed one with other numbers, drawn from the seed]')
    p.add_argument('--jobs', type=int, default=4, help='oracle prefixes used at the same time')
    p.add_argument('--timeout', type=float, help='seconds per run of TRIM.exe [default: 900]')
    p.add_argument('--keep', type=Path, help='new directory for the inputs and outputs of both programs')
    p.add_argument('--json', type=Path, help='write the results here')
    a = p.parse_args()
    global TRIM_TIMEOUT
    TRIM_TIMEOUT = a.timeout or TRIM_TIMEOUT
    if bool(a.files) != (a.what == 'replay'):
        p.error('replay, and only replay, takes input files')
    batches = {}
    if a.what == 'replay':
        for k, f in enumerate(a.files):
            data = f.read_bytes()
            kind = 'sr' if data.startswith(b'---') else 'trim'
            if kind == 'trim' and int(data.split(b'\r\n')[4].split()[0]) >= 4:
                kind, data = 'dat', (data, f.with_name('TRIM.DAT').read_bytes())
            batches.setdefault(kind, []).append((kind, f'replay{k:02}', data))
    else:
        for kind, (make, count) in KINDS.items():
            if a.what == kind or a.what in ('all', 'inputs') and kind in ('sr', 'trim'):
                batches[kind] = []
                for n in a.case or range(a.count or count):
                    data = make(a.seed, n)
                    if a.whole:
                        d = Dice('whole', kind, a.seed, n)
                        data = whole(data, d) if isinstance(data, bytes) else (whole(data[0], d), *data[1:])
                    batches[kind].append((kind, f'{kind}{n:03}', data))
    if a.what == 'inputs':
        if not a.keep:
            p.error('inputs needs --keep')
        for kind, name, data in sum(batches.values(), []):
            (a.keep / name).mkdir(parents=True, exist_ok=True)
            for file, content in input_files(kind, data).items():
                (a.keep / name / file).write_bytes(content)
        return 0
    table = None
    if a.scoef03:
        table = scoef03(Dice('scoef03', a.seed)) if a.scoef03 == Path() else a.scoef03.read_bytes()
        if a.keep:
            a.keep.mkdir(parents=True, exist_ok=True)
            (a.keep / 'SCOEF03.DAT').write_bytes(table)
    passed, everything, lines = True, [], []
    for kind, cases in batches.items():
        start = time.monotonic()
        results = run_cases(cases, a.jobs, a.keep, table)
        everything += results
        lines.append((kind, results, time.monotonic() - start))
    for line in lines:
        passed &= summary(*line)
    if a.json:
        a.json.write_text(json.dumps(everything, indent=1))
    return 0 if passed else 1


if __name__ == '__main__':
    sys.exit(main())
