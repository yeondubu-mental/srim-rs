"""Record what the Python port's native-verified tests run, for tests/native.rs.

    python3 -B export_native.py SRIM_PY_CHECKOUT OUTPUT_DIR

The tests compare each run with files or hashes from the original TRIM.exe. This
script wraps trim_run.run and resume while the tests pass, and writes every call
with its error number, random-number count and output hashes to cases.tsv.
Inputs go to blobs/, named by their hash, so that the Rust test needs no Python checkout.
"""
from datetime import datetime
import hashlib
from pathlib import Path
import sys
import tempfile
import unittest

root, target = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
sys.path.insert(0, str(root))
sys.dont_write_bytecode = True
from srim import trim_run, trim_output_3d            # noqa: E402

DATE = datetime(2026, 11, 6, 18, 42, 26)
MODULES = ['test_session05_branches', 'test_session06_io', 'test_session07_flows',
           'test_session07_native_boundaries', 'test_session09_native', 'test_session10_native',
           'test_session10_u27_3d']
(target / 'blobs').mkdir(parents=True, exist_ok=True)
lines, seen, current = [], {}, ['']


def sha(data):
    return hashlib.sha256(data).hexdigest()


def source(path):
    data = Path(path).read_bytes()
    name = sha(data)[:16]
    (target / 'blobs' / name).write_bytes(data)
    return '@' + name


def tree(kind, directory):
    directory = Path(directory)
    return [[kind, str(p.relative_to(directory)), source(p)] for p in sorted(directory.rglob('*')) if p.is_file()]


def outputs(kind, directory):
    if not Path(directory).exists():
        return []
    return [[kind, p.relative_to(directory).as_posix(), sha(p.read_bytes())]
            for p in sorted(Path(directory).rglob('*')) if p.is_file()]


def record(call, inputs, output, date):
    error, sim, engines = '-', None, []
    real = trim_run.Sim

    def capture(*args, **kwargs):
        engines.append(real(*args, **kwargs))
        return engines[-1]
    trim_run.Sim = capture
    try:
        sim = call()
        return sim
    except trim_run.TrimRuntimeError as caught:
        error = caught.code
        raise
    except BaseException:
        error = None
        raise
    finally:
        trim_run.Sim = real
        if error is not None:
            rows = inputs + [['date', date.isoformat()], ['error', str(error)],
                             ['rng', str(engines[0].rng.calls if engines else 0)]] + outputs('out', output)
            if sim is not None and inputs[0][0] == 'run':
                with tempfile.TemporaryDirectory() as other:
                    trim_output_3d.write_3d(sim, other)
                    rows += outputs('3d', other)
            key = repr(rows)
            if key not in seen:
                seen[key] = True
                lines.append('case\t%s#%d' % (current[0], len(seen)))
                lines.extend('\t'.join(row) for row in rows)


def common(pka, cfg):
    rows = [] if pka is None else [['cascade_file', 'yes' if pka else 'no']]
    return rows + ([] if cfg is None else [['cfg', source(cfg)]])


real_run, real_resume = trim_run.run, trim_run.resume


def run(trim_in, output_dir, *, date=None, pka_cascade_file=None, cfg=None):
    date = date or DATE
    trim_in = Path(trim_in)
    inputs = [['run', source(trim_in)]] + common(pka_cascade_file, cfg)
    if (trim_in.parent / 'TRIM.DAT').is_file():
        inputs.append(['dat', source(trim_in.parent / 'TRIM.DAT')])
    return record(lambda: real_run(trim_in, output_dir, date=date, pka_cascade_file=pka_cascade_file, cfg=cfg),
                  inputs, output_dir, date)


def resume(restore_dir, output_dir, *, previous_outputs=None, date=None, trim_dat=None, trim_in=None,
           pka_cascade_file=None, cfg=None):
    date = date or DATE
    inputs = [['resume']] + common(pka_cascade_file, cfg) + tree('restore', restore_dir)
    if previous_outputs is not None:
        inputs += tree('previous', previous_outputs)
    inputs += [[kind, source(path)] for kind, path in (('dat', trim_dat), ('trim_in', trim_in)) if path is not None]
    return record(lambda: real_resume(restore_dir, output_dir, previous_outputs=previous_outputs, date=date,
                                      trim_dat=trim_dat, trim_in=trim_in, pka_cascade_file=pka_cascade_file, cfg=cfg),
                  inputs, output_dir, date)


trim_run.run, trim_run.resume = run, resume


class Result(unittest.TextTestResult):
    def startTest(self, test):
        current[0] = '%s.%s' % (type(test).__module__.replace('tools.', '').replace('test_', ''), test._testMethodName)
        super().startTest(test)


suite = unittest.defaultTestLoader.loadTestsFromNames(['tools.' + name for name in MODULES])
result = unittest.TextTestRunner(verbosity=1, resultclass=Result).run(suite)
(target / 'cases.tsv').write_text('\n'.join(lines) + '\n')
print(len(seen), 'cases', 'ok' if result.wasSuccessful() else 'TESTS FAILED')
