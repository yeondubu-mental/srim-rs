"""Expected data for tests/distributions.rs: saved runs beside the text files native TRIM wrote.

    python -B tools/gen_distributions.py SRIM_PY_ROOT [--out DIR] [--jobs N] [--reference [CASE ...]] [--events-only]

A Restore directory holds the tallies but only rounded statistics. The Python engine
repeats each run, and its unrounded statistics are recorded when its text files equal
the native ones. With --reference, the runs in SRIM_PY_ROOT/reference, which have no
Restore directory, are repeated too and their tallies are stored in DIR/runs.
The reference tree is only read.
"""
import argparse, contextlib, hashlib, io, random, shutil, struct, sys, tempfile, time
from concurrent.futures import ProcessPoolExecutor, as_completed
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument('root', type=Path)
ap.add_argument('--out', type=Path, default=Path(__file__).resolve().parents[1] / 'tests/golden')
ap.add_argument('--jobs', type=int, default=4)
ap.add_argument('--reference', nargs='*', metavar='CASE', help='also repeat these reference runs (default: all; slow)')
ap.add_argument('--events-only', action='store_true')
args = ap.parse_args()
ROOT, OUT = args.root.resolve(), args.out.resolve()
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT))

from srim import event_input, trim_run, x87_math                                              # noqa: E402
from srim.trim_output_events import OutputDistributions                             # noqa: E402
from srim._vendor.lunasrim_io.tally import F32, R8                                  # noqa: E402
from srim._vendor.lunasrim_io.trimin import TrimInput                               # noqa: E402

NAMES = 'RANGE LATERAL IONIZ PHONON E2RECOIL VACANCY NOVAC TDATA'.split()
FIELDS = 'g244 g1d8 g_a50 g_a38 g_a10 g_9f8 g_a48 g_a20 g_a08 g280 g288 g290 g298'.split()


def tag(v):
    if v is None:
        return 'e'
    if isinstance(v, int):
        return 'i%d' % v
    return ('s:' if isinstance(v, F32) else 'd') + '%016x' % struct.unpack('<Q', struct.pack('<d', v))[0]


def scalars(sim):
    ev = sim.output_events
    tal = ev.tal
    return ' '.join(map(tag, [ev.ion_number, ev.last_e, tal.n_back, tal.n_trans] + [getattr(tal, k) for k in FIELDS]))


class Recorded(OutputDistributions):
    """RANGE.txt replaces the average range and straggling, so keep the statistics from before."""

    def write_all(self):
        self.eng.recorded = scalars(self.eng.sim)
        return super().write_all()


trim_run.OutputDistributions = Recorded


def texts(directory):
    return {k: p.read_bytes() for k in NAMES for p in directory.iterdir() if p.name.lower() == k.lower() + '.txt'}


def variations(sim, count, seed):
    """Text digests of the Python writers for changed statistics."""
    rnd, ev = random.Random(seed), sim.output_events
    tal, rows = ev.tal, []
    for _ in range(count):
        n = rnd.choice((1, 3, 4, 5, 19, 20, 777, 99999, rnd.randrange(1, 10 ** 6)))
        ev.ion_number = n
        ev.last_e = rnd.choice((0.0, 0.0, 1e3 * sim.output_events.ti.energy * rnd.random()))
        tal.n_back, tal.n_trans = (rnd.randrange(n // 3 + 1) for _ in range(2))
        if rnd.random() < .3:
            tal.n_back = tal.n_trans = 0
        mean = 10 ** rnd.uniform(0, 6)
        xs = [abs(rnd.gauss(mean, mean * rnd.uniform(.05, .9))) for _ in range(30)]
        for p, k in enumerate(('g280', 'g288', 'g290', 'g298'), 1):
            setattr(tal, k, R8(sum(x ** p for x in xs) / 30 * n))
        for k in FIELDS[:9]:
            setattr(tal, k, R8(10 ** rnd.uniform(-4, 6) * (n if k in ('g244', 'g1d8') else 1)))
        state = scalars(sim)
        with tempfile.TemporaryDirectory() as tmp:
            OutputDistributions(ev, tmp).write_all()
            out = texts(Path(tmp))
        rows.append((state, ' '.join(hashlib.sha256(out[k]).hexdigest() for k in NAMES)))
    return rows


def job(kind, native, restore, trim_in, dat, cfg):
    start = time.time()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        shutil.copy(trim_in, tmp / 'TRIM.IN')
        if dat:
            shutil.copy(dat, tmp / 'TRIM.DAT')
        ti = TrimInput.read(tmp / 'TRIM.IN')
        name = native.relative_to(ROOT).as_posix()
        want = texts(native)
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                sim = trim_run.run(tmp / 'TRIM.IN', tmp / 'out', cfg=cfg, pka_cascade_file=True if ti.cascade in (6, 8) else None)
        except Exception as e:
            return kind, name, None, '%s: %s' % (type(e).__name__, e), [], time.time() - start
        got = texts(tmp / 'out')
        differ = [k for k in want if got.get(k) != want[k]]
        where = restore.relative_to(ROOT).as_posix() if restore else ''
        if kind == 'reference' and not differ:
            where = 'runs/' + native.name
            target = OUT / where
            shutil.rmtree(target, ignore_errors=True)
            shutil.copytree(tmp / 'out' / 'SRIM Restore', target)
            shutil.copy(tmp / 'TRIM.IN', target / 'TRIMIN.sav')
        dims = '%d %d %d' % (len(ti.elements), len(ti.layers), sum(t is not None for t in sim.T[1:sim.nsp + 1]))
        path = lambda p: p.relative_to(ROOT).as_posix() if p else '-'
        row = [kind, name, where, dims, path(dat), '-' if differ else sim.output_events.recorded]
        # With another saved state the tallies would not belong to the varied statistics.
        changed = [] if differ else variations(sim, 4, name)
        return kind, name, row, ' '.join(differ), changed, time.time() - start


def bundles():
    first = lambda *paths: next((p for p in paths if p.is_file()), None)
    seen = set()
    for save in sorted((ROOT / 'tools/fixtures').rglob('TDATA.sav')):
        restore = save.parent
        case = next((p for p in restore.parents if (p / 'TRIM.IN').is_file()), None)
        if case is None:
            continue
        own = restore.name == 'SRIM Restore'
        # A resumed run writes no distribution files; its earlier output belongs to the input state.
        if own and (case / 'input_restore').is_dir():
            continue
        natives = [restore.parent] if own else [case / 'previous_output', case / 'previous_outputs']
        for native in natives:
            if native.is_dir() and texts(native) and native not in seen:
                seen.add(native)
                saved = next(p for p in restore.iterdir() if p.name.lower() == 'trimin.sav')
                yield 'restore', native, restore, saved, first(case / 'TRIM.DAT'), first(case / 'TRIM.cfg')
    if args.reference is not None:
        for case in sorted((ROOT / 'reference').iterdir()):
            if (case / 'TRIM.IN').is_file() and texts(case) and (not args.reference or case.name in args.reference):
                yield 'reference', case, None, case / 'TRIM.IN', first(case / 'TRIM.DAT'), None


def event_dump(data, tmp):
    """Metadata, row digest and converted bytes of an event file, or the refusals."""
    (tmp / 'in').write_bytes(data)
    out = tmp / 'out'
    try:
        info = event_input.copy_event_input(tmp / 'in', out)
        assert out.read_bytes() == data
    except (ValueError, IndexError):
        return 'ERR\tERR'
    finally:
        out.unlink(missing_ok=True)
    body = '\n'.join(label + ' ' + ' '.join(tag(float(v)) for v in values) for label, values in info['rows'])
    text = '|'.join([info['title'].encode().hex(), str(info['header_lines']), str(len(info['rows'])),
                     ','.join(map(str, info['atomic_numbers'])), tag(float(info['max_energy_ev'])), tag(float(info['max_depth_ang'])),
                     hashlib.sha256(body.encode()).hexdigest()])
    try:
        event_input.convert_event_output(tmp / 'in', out)
        return text + '\t' + hashlib.sha256(out.read_bytes()).hexdigest()
    except ValueError:
        return text + '\tERR'
    finally:
        out.unlink(missing_ok=True)


def events():
    rnd, files, changed, samples = random.Random(2013), [], [], []
    names = {'trim.dat', 'backscat.txt', 'transmit.txt', 'sputter.txt'}
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        for folder in ('tools/fixtures', 'reference'):
            for p in sorted((ROOT / folder).rglob('*')):
                if p.name.lower() in names and p.is_file():
                    data = p.read_bytes()
                    files.append(p.relative_to(ROOT).as_posix() + '\t' + event_dump(data, tmp))
                    samples.append(b''.join(data.splitlines(keepends=True)[:40]))
        samples = sorted(set(samples))
        for _ in range(300):
            b = bytearray(rnd.choice(samples))
            for _ in range(rnd.randint(1, 3)):
                at = rnd.randrange(len(b) + 1)
                kind = rnd.randrange(5)
                if kind == 0:
                    b[at:at + rnd.randint(1, 12)] = b''
                elif kind == 1:
                    b[at:at] = rnd.choice((b' ', b',', b'-', b'- ', b'.', b'E+05', b'1_0', b'_', b'nan', b'inf', b'\r', b'\n', b'\r\n', b'\x85', b'\xa0', b'\x0c', b'\x1c', b'\t', b'\xb2'))
                elif kind == 2:
                    b[at:at + 1] = bytes([rnd.randrange(256)])
                else:
                    lines = bytes(b).splitlines(keepends=True) or [b'']
                    i = rnd.randrange(len(lines))
                    lines[i:i + 1] = [] if kind == 3 else [lines[i]] * 2
                    b = bytearray(b''.join(lines))
            changed.append(bytes(b).hex() + '\t' + event_dump(bytes(b), tmp))
    save('event_files.tsv', files)
    save('event_mutated.tsv', changed)


def powers():
    """base, exponent, base ^ exponent, sqrt(|base|) with x87 rounding."""
    rnd, rows = random.Random(137), []
    word = lambda v: struct.pack('>d', v).hex()
    for i in range(3000):
        base = rnd.choice((1, 1, -1)) * 10 ** rnd.uniform(-9, 12)
        if i % 5 == 0:
            base = 1 + rnd.uniform(-1, 1) * 2.0 ** -rnd.randint(0, 45)
        k = float(rnd.choice((2, 2, 3, 4)))
        rows.append('\t'.join(map(word, (base, k, x87_math.power(base, k), x87_math.sqrt(abs(base))))))
    save('power.tsv', rows)


def save(name, rows):
    (OUT / name).write_text(''.join(r + '\n' for r in rows), encoding='utf-8', newline='')
    print('%-28s %6d' % (name, len(rows)), flush=True)


def main():
    events()
    powers()
    if args.events_only:
        return
    rows, varied = [], []
    with ProcessPoolExecutor(args.jobs) as pool:
        for done in as_completed([pool.submit(job, *b) for b in bundles()]):
            kind, name, row, problem, changed, seconds = done.result()
            print('%-9s %-70s %6.1fs %s' % (kind, name, seconds, ('DIFFERS ' + problem) if problem else ''), flush=True)
            if row and (kind == 'restore' or not problem):
                rows.append('\t'.join(row))
            varied += ['\t'.join((name, *c)) for c in changed]
            save('distributions.tsv', sorted(rows))
            save('distributions_varied.tsv', sorted(varied))


if __name__ == '__main__':
    main()
