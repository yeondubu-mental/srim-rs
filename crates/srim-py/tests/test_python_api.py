"""Tests of the srim_rs extension; needs only the standard library.

    python crates/srim-py/tests/test_python_api.py -v

SRIM_REFERENCE may name the full tree of reference cases, which is then verified too.
"""
import datetime
import os
from pathlib import Path
import struct
import tempfile
import threading
import time
import unittest

import srim_rs

HERE = Path(__file__).resolve().parent
REFERENCE = HERE / "reference"
TRIM_CASE = REFERENCE / "Ar100keV_Si"
SR_CASE = REFERENCE / "B_SR_Ar_Si"
OVERFLOW = HERE.parents[1] / "srim-sr/tests/data/native/bnd_HAu8G/SR.IN"
FAST_INPUTS = HERE.parents[1] / "srim-trim/tests/fast"
FILES_3D = {n + "-3D.txt" for n in ("Range", "Ioniz", "Phonon", "Vacancy", "Replace", "Displace", "Recoil")}
DATE_LINES = (b"Calc. Date=", b"Calculation Date=", b"Calc. date ")


def undated(data):
    return [line for line in data.split(b"\n") if not line.lstrip().startswith(DATE_LINES)]


def contents(directory):
    return {p.relative_to(directory).as_posix(): p.read_bytes() for p in directory.rglob("*") if p.is_file()}


class PythonApi(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name)

    def test_strict_trim_equals_the_original(self):
        out = self.work / "out"
        s = srim_rs.run_trim(TRIM_CASE / "TRIM.IN", out)
        names = sorted(p.name for p in TRIM_CASE.glob("*.txt"))
        self.assertEqual(len(names), 9)
        for name in names:
            self.assertEqual(undated((out / name).read_bytes()), undated((TRIM_CASE / name).read_bytes()), name)
        self.assertEqual((s["mode"], s["ions"], s["stopped"]), ("strict", 2000, 2000))
        self.assertAlmostEqual(s["rp_ang"], 1096.2, delta=0.1)
        self.assertAlmostEqual(s["straggle_ang"], 387.3, delta=0.1)
        self.assertAlmostEqual(s["vacancies_per_ion"], 1295.97, delta=0.01)
        self.assertEqual(s["sputter_yield"], 0)
        self.assertEqual(s["files"], sorted(contents(out)))

    def test_fast_does_not_depend_on_threads(self):
        for name in ("quick_ar_si.in", "full_b_layers.in", "mono_ar_cu.in"):
            results = []
            for threads in (1, 4):
                out = self.work / f"{name}-{threads}"
                s = srim_rs.run_trim(FAST_INPUTS / name, out, fast=True, threads=threads, date="2026-01-02")
                self.assertEqual((s.pop("mode"), s.pop("threads")), ("fast", threads))
                del s["elapsed_s"], s["out_dir"]
                results.append((s, contents(out)))
            self.assertGreaterEqual(len(results[0][1]), 8)
            self.assertEqual(results[0], results[1], name)

    def test_sr_equals_the_original(self):
        want = (SR_CASE / "out.txt").read_bytes()
        r = srim_rs.run_sr(str(SR_CASE / "SR.IN"), str(self.work), date="2026-10-24")
        self.assertEqual(Path(r["path"]), self.work / "B_SR_Ar_Si")
        self.assertEqual(Path(r["path"]).read_bytes(), want)
        self.assertEqual(r["bytes"], len(want))
        with self.assertRaises(FileExistsError):
            srim_rs.run_sr(SR_CASE / "SR.IN", self.work)

    def test_sr_report_takes_paths_and_text(self):
        want = (SR_CASE / "out.txt").read_bytes()
        data = (SR_CASE / "SR.IN").read_bytes()
        day = datetime.date(2026, 10, 24)
        for source in (SR_CASE / "SR.IN", str(SR_CASE / "SR.IN"), data, data.decode("cp1252")):
            self.assertEqual(srim_rs.sr_report(source, date=day), want)
        gui = srim_rs.sr_report(data, gui_report=True, date=datetime.datetime(2026, 10, 24, 1, 2, 3))
        self.assertIn(b"October 24, 2026", gui)
        self.assertNotEqual(gui, want)

    def test_write_3d(self):
        s = srim_rs.run_trim(TRIM_CASE / "TRIM.IN", self.work / "strict", write_3d=True)
        self.assertEqual({f for f in s["files"] if f.endswith("-3D.txt")}, FILES_3D)
        for name in FILES_3D:
            self.assertGreater((self.work / "strict" / name).stat().st_size, 0, name)

    def test_overflow_carries_the_error_code(self):
        with self.assertRaises(srim_rs.SrimError) as caught:
            srim_rs.run_sr(OVERFLOW, self.work)
        self.assertEqual(caught.exception.code, 6)
        self.assertIn("Overflow", str(caught.exception))
        with self.assertRaises(srim_rs.SrimError) as caught:
            srim_rs.sr_report(OVERFLOW)
        self.assertEqual(caught.exception.code, 6)

    def test_stopping_table_is_stopping_sav(self):
        out = self.work / "out"
        srim_rs.run_trim(TRIM_CASE / "TRIM.IN", out)
        t = srim_rs.stopping_table(TRIM_CASE / "TRIM.IN")
        # Kinchin-Pease calculations table the ion only.
        self.assertEqual([p["z"] for p in t["projectiles"]], [18])
        energy, values = t["projectiles"][0]["energy_kev"], t["stopping_ev_per_ang"][0][0]
        self.assertAlmostEqual(energy[0], 0.001, delta=1e-12)
        # The grid ends 1 eV above the ion energy.
        self.assertAlmostEqual(energy[-1], 100.001, delta=1e-6)
        # STOPPING.sav holds Variants: a two-byte type and a binary64 value.
        sav = (out / "SRIM Restore" / "STOPPING.sav").read_bytes()
        saved = [v for _, v in struct.iter_unpack("<Hd", sav)]
        self.assertEqual(values, saved)

    def test_resume_finishes_like_an_uninterrupted_run(self):
        first = self.work / "first"
        srim_rs.run_trim(TRIM_CASE / "TRIM.IN", first)
        s = srim_rs.run_trim(TRIM_CASE / "TRIM.IN", self.work / "second", resume=first / "SRIM Restore", previous=first)
        self.assertEqual(s["ions"], 2000)

    def test_verify_reference(self):
        r = srim_rs.verify_reference(REFERENCE, threads=2)
        self.assertEqual((r["passed"], r["cases_passed"], r["cases_total"]), (True, 2, 2))
        self.assertEqual((r["files_identical"] + r["files_date_only"], r["files_different"]), (10, 0))
        full = os.environ.get("SRIM_REFERENCE")
        if full:
            r = srim_rs.verify_reference(full)
            self.assertTrue(r["passed"], [c for c in r["cases"] if not c["passed"]])
            print(f"\n{r['cases_passed']}/{r['cases_total']} reference cases in {r['elapsed_s']:.2f} s")

    def test_other_threads_run_during_a_calculation(self):
        spans = []

        def calculate(k):
            start = time.perf_counter()
            srim_rs.run_trim(TRIM_CASE / "TRIM.IN", self.work / str(k))
            spans.append((start, time.perf_counter()))
        worker = threading.Thread(target=calculate, args=(0,))
        worker.start()
        ticks = []
        while worker.is_alive():
            ticks.append(time.perf_counter())
            time.sleep(0.005)
        worker.join()
        # With the interpreter held, this thread would not tick inside the calculation.
        self.assertGreater(sum(spans[0][0] < t < spans[0][1] for t in ticks), 10)

    def test_wrong_arguments(self):
        trim_in = TRIM_CASE / "TRIM.IN"
        for options in ({"threads": 2}, {"fast": True, "threads": 0}, {"date": "24.12.2026"},
                        {"fast": True, "resume": self.work}, {"previous": self.work}):
            with self.assertRaises(ValueError):
                srim_rs.run_trim(trim_in, self.work / "out", **options)
        with self.assertRaises(FileNotFoundError):
            srim_rs.run_trim(self.work / "TRIM.IN", self.work / "out")
        with self.assertRaises(srim_rs.SrimError) as caught:
            srim_rs.sr_report("not an SR.IN\n")
        self.assertIsNone(caught.exception.code)
        self.assertFalse((self.work / "out").exists())


if __name__ == "__main__":
    unittest.main()
