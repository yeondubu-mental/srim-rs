"""Tests of the srim_rs extension; needs only the standard library.

    python crates/srim-py/tests/test_python_api.py -v

SRIM_REFERENCE may name the full tree of reference cases, which is then verified too.
"""
import datetime
import json
import os
from pathlib import Path
import struct
import tempfile
import threading
import time
import unittest
from unittest import mock

import srim_rs

HERE = Path(__file__).resolve().parent
REFERENCE = HERE / "reference"
TRIM_CASE = REFERENCE / "Ar100keV_Si"
SR_CASE = REFERENCE / "B_SR_Ar_Si"
OVERFLOW = HERE.parents[1] / "srim-sr/tests/data/native/bnd_HAu8G/SR.IN"
FAST_INPUTS = HERE.parents[1] / "srim-trim/tests/fast"
SCOEF03 = HERE.parents[1] / "srim-io/data/SCOEF03.DAT"
DISTRIBUTIONS = {n + ".txt" for n in ("RANGE", "LATERAL", "IONIZ", "PHONON", "E2RECOIL", "VACANCY", "NOVAC", "TDATA")}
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
        environment = mock.patch.dict(os.environ)
        environment.start()
        self.addCleanup(environment.stop)
        os.environ.pop("SRIM_SCOEF03", None)

    def edited_scoef03(self):
        """The installed table with another electronic stopping of silicon."""
        path = self.work / "SCOEF03.DAT"
        data = SCOEF03.read_bytes()
        # Column 23, in the He stopping of silicon: every heavier ion depends on it.
        self.assertEqual(data.count(b" 3.0921301 "), 1)
        path.write_bytes(data.replace(b" 3.0921301 ", b" 1.125 "))
        return path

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

    def test_resumed_runs_write_the_distributions_unless_told_not_to(self):
        first = self.work / "first"
        srim_rs.run_trim(TRIM_CASE / "TRIM.IN", first)
        for options, expected in (({}, DISTRIBUTIONS), ({"write_distributions": False}, set())):
            out = self.work / f"resumed{len(options)}"
            s = srim_rs.run_trim(TRIM_CASE / "TRIM.IN", out, resume=first / "SRIM Restore", **options)
            self.assertEqual(DISTRIBUTIONS & set(s["files"]), expected)

    def test_edited_scoef03(self):
        path = self.edited_scoef03()
        sr_in, trim_in = SR_CASE / "SR.IN", TRIM_CASE / "TRIM.IN"

        def results(**options):
            name = str(len(list(self.work.iterdir())))
            table = Path(srim_rs.run_sr(sr_in, self.work / f"sr{name}", date="2026-10-24", **options)["path"]).read_bytes()
            self.assertEqual(srim_rs.sr_report(sr_in, date="2026-10-24", **options), table)
            out = self.work / f"trim{name}"
            srim_rs.run_trim(trim_in, out, date="2026-10-24", **options)
            saved = [v for _, v in struct.iter_unpack("<Hd", (out / "SRIM Restore/STOPPING.sav").read_bytes())]
            self.assertEqual(srim_rs.stopping_table(trim_in, **options)["stopping_ev_per_ang"][0][0], saved)
            return table, (out / "RANGE.txt").read_bytes(), saved
        stock, edited = results(), results(scoef03=path)
        self.assertEqual(stock[0], (SR_CASE / "out.txt").read_bytes())
        for a, b in zip(stock, edited):
            self.assertNotEqual(a, b)
        # An empty variable is none; the argument comes before it.
        os.environ["SRIM_SCOEF03"] = ""
        self.assertEqual(results(), stock)
        os.environ["SRIM_SCOEF03"] = str(path)
        self.assertEqual(results(), edited)
        self.assertEqual(results(scoef03=SCOEF03), stock)
        with self.assertRaises(FileNotFoundError):
            srim_rs.sr_report(sr_in, scoef03=self.work / "none")
        path.write_bytes(path.read_bytes().replace(b" 1.125 ", b" x "))
        with self.assertRaises(srim_rs.SrimError):
            srim_rs.sr_report(sr_in)

    def test_transmitted_ions_as_trim_dat(self):
        first = self.work / "first"
        s = srim_rs.run_trim(FAST_INPUTS / "thin_ne_si.in", first)
        r = srim_rs.convert_events(first / "TRANSMIT.txt", self.work / "TRIM.DAT")
        self.assertEqual((r["path"], r["atoms"], r["atomic_numbers"]), (self.work / "TRIM.DAT", s["transmitted"], [10]))
        self.assertTrue(0 < r["max_energy_ev"] <= 5000)
        with self.assertRaises(FileExistsError):
            srim_rs.convert_events(first / "TRANSMIT.txt", self.work / "TRIM.DAT")
        with self.assertRaises(FileNotFoundError):
            srim_rs.convert_events(first / "none.txt", self.work / "other")
        with self.assertRaises(srim_rs.SrimError):
            srim_rs.convert_events(first / "RANGE.txt", self.work / "other")
        # The ions start 60 A deep, where they left the first target.
        self.assertTrue(60 <= r["max_depth_ang"] < 70)
        lines = (FAST_INPUTS / "thin_ne_si.in").read_bytes().split(b"\r\n")
        lines[4] = lines[4].replace(b" 3 ", b" 5 ", 1)
        # As in SRIM, one ion is counted even if every row of TRIM.DAT is omitted.
        for width, ions, omitted in ((b"2000", r["atoms"], 0), (b"60", 1, r["atoms"])):
            lines[10] = b" 5  0  " + width
            lines[15] = b' 1      "Si"           ' + width + b"  2.3212       1"
            (self.work / "TRIM.IN").write_bytes(b"\r\n".join(lines))
            s = srim_rs.run_trim(self.work / "TRIM.IN", self.work / f"second{omitted}")
            self.assertEqual((s["ions"], s["omitted_dat_rows"]), (ions, omitted))

    def test_recoil_limit(self):
        stock = srim_rs.build_trim_cfg()
        self.assertEqual(stock, (SCOEF03.parent / "TRIM.cfg").read_bytes())
        path = self.work / "TRIM.cfg"
        path.write_bytes(srim_rs.build_trim_cfg(recoil_limit=3))
        self.assertEqual(srim_rs.build_trim_cfg(recoil_limit=200000, base=path), stock)
        for choices in ({"recoil_limit": 3}, '{"recoil_limit": 3}'):
            self.assertEqual(srim_rs.build_trim_cfg(choices, base=stock), path.read_bytes())
        for options, full in (({}, False), ({"cfg": path}, True)):
            s = srim_rs.run_trim(FAST_INPUTS / "full_b_layers.in", self.work / str(full), **options)
            self.assertIs(s["stack_limit_reached"], full)
        for options in ({"recoil_limit": 1}, {"recoil_limit": 3, "base": b"not a TRIM.cfg"}, {"choices_json": "{}"},
                        {"choices_json": {"recoil_limit": 3}, "recoil_limit": 3}):
            with self.assertRaises(ValueError):
                srim_rs.build_trim_cfg(**options)

    def test_built_inputs_give_the_results_of_the_original(self):
        argon = {"z": 18, "mass": "natural"}
        trim_in = self.work / "TRIM.IN"
        trim_in.write_bytes(srim_rs.build_trim_in({
            "ion": argon, "title": "Si", "energy_kev": 100, "nions": 2000, "autosave": 2000, "mode": 1,
            "seeds": [12345, 0], "flags": [1, 0, 0, 0, 0, 0], "plot": [5, 0, 3000],
            "layers": [{"elements": [{"z": 14, "count": 1}], "width": 3000, "name": "Si"}]}))
        s = srim_rs.run_trim(trim_in, self.work / "out")
        self.assertEqual(s["ions"], 2000)
        originals = sorted(TRIM_CASE.glob("*.txt"))
        self.assertEqual(len(originals), 9)
        for original in originals:
            # The window pads the title with blanks.
            ours = (self.work / "out" / original.name).read_bytes().replace(b"Si".ljust(40), b"Si")
            self.assertEqual(undated(ours), undated(original.read_bytes()), original.name)
        sr_in = srim_rs.build_sr_in(json.dumps({
            "ion": argon, "compound": [{"z": 14, "stoich": 1}], "density": 2.321, "phase": "solid",
            "correction_choice": "unity", "units": 5, "emin": 10, "emax": 100000, "output_name": "B_SR_Ar_Si"}))
        self.assertEqual(srim_rs.sr_report(sr_in, date="2026-10-24"), (SR_CASE / "out.txt").read_bytes())

    def test_builder_tables(self):
        silicon = srim_rs.element_defaults(14)
        self.assertEqual(silicon, {
            "z": 14, "symbol": "Si", "name": "Silicon", "mass": 28.086, "mai_mass": 27.977, "ed": 15, "el": 2, "es": 4.7,
            "density": 2.3212, "gas_density": 2.3212, "phase": "solid"})
        compounds = srim_rs.list_compounds()
        self.assertEqual(len(compounds), 357)
        water, = [c for c in compounds if c["name"] == "Water Liquid (ICRU-276)"]
        self.assertEqual((water["density"], water["is_mass_percent"], len(water["bonds"])), (1, False, 18))
        self.assertEqual(water["elements"], [{"z": 1, "count": 2}, {"z": 8, "count": 1}])

        # The corrections are those in the files.
        mylar, = [c for c in compounds if c["name"].startswith("Mylar, Melinex")]
        for name, z, branch in ((water["name"], 1, "water"), (mylar["name"], 2, "core_and_bond"), ("BeCu", 26, "no_bonds")):
            line = 582 if name == "BeCu" else None
            c = srim_rs.tin_compound_correction(name, z, compound_source_line=line)
            layer = {"compound": name, "compound_source_line": line, "width": 100}
            trim_in = srim_rs.build_trim_in({"ion": {"z": z}, "title": "", "layers": [layer]})
            self.assertEqual((c["branch"], float(c["text"])), (branch, float(trim_in.split(b"\r\n")[-10])), name)
            self.assertAlmostEqual(c["scalar"], c["stored"], 6)
            self.assertAlmostEqual(c["stored"], float(c["text"]), 6)
        c = srim_rs.sr_compound_correction(mylar["name"], 2)
        sr_in = srim_rs.build_sr_in({
            "ion": {"z": 2}, "compound": mylar["name"], "density": mylar["density"], "phase": 0, "correction_choice": "keep",
            "units": 1, "energies": [10, 100], "output_name": "Mylar"})
        self.assertEqual(float(sr_in.split(b"\r\n")[6].split()[2]), float(c["text"]))

        for call in (lambda: srim_rs.element_defaults(93),
                     lambda: srim_rs.tin_compound_correction("Water_Liquid (ICRU-276)", 1),  # in the file twice
                     lambda: srim_rs.sr_compound_correction("no such compound", 1),
                     lambda: srim_rs.build_trim_in({"ion": {"z": 1}}),
                     lambda: srim_rs.build_sr_in("{")):
            with self.assertRaises(ValueError):
                call()
        with self.assertRaisesRegex(ValueError, "line 2, column 3"):
            srim_rs.build_trim_in('{"ion": 1,\n  oops}')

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
                        {"fast": True, "resume": self.work}, {"previous": self.work}, {"write_distributions": False}):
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
