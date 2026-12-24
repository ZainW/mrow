"""Run with python3 -B tools/verify_test.py from apps/blood."""

from argparse import Namespace
from pathlib import Path
import json
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

import verify

MEMBERS = {"data": ("data", {"svg"}), "app": ("mrow", {"data", "ui"}), "pkg/svg": ("svg", set()),
           "pkg/ui": ("ui", set()), "pkg/ui/app": ("ui.app", {"ui"})}


class LimitTest(unittest.TestCase):
    """The limits hold for real processes, a compiler's children included."""

    def run_piece(self, script, memory=1, minutes=1):
        with tempfile.TemporaryDirectory() as logs:
            runner = verify.Runner(Path(logs), Namespace(memory=memory, minutes=minutes, leave=0))
            began = time.monotonic()
            done, _ = runner.run("piece", ["sh", "-c", script], "key")
            return done, time.monotonic() - began

    def test_a_child_that_takes_too_much_memory_ends_with_all_it_started(self):
        with tempfile.NamedTemporaryFile() as pid:
            hog = "import signal, time; signal.signal(15, signal.SIG_IGN); b = bytearray(300 << 20); b[::4096] = b'x' * len(b[::4096]); time.sleep(60)"
            done, took = self.run_piece(f'python3 -c "{hog}" & echo $! > {pid.name}; wait', memory=0.2)
            self.assertIn("over 0.2 GB", done["stopped"])
            self.assertLess(took, 40)
            self.assertIsNone(verify.born(int(Path(pid.name).read_text())))

    def test_one_that_takes_too_long_ends(self):
        done, took = self.run_piece("sleep 60", minutes=0.02)
        self.assertIn("minutes", done["stopped"])
        self.assertLess(took, 30)

    def test_a_runner_told_to_stop_takes_its_command_with_it(self):
        with tempfile.TemporaryDirectory() as logs:
            pid = Path(logs, "pid")
            script = ("import signal, sys; sys.path.insert(0, 'tools'); import verify; from argparse import Namespace; from pathlib import Path\n"
                      "signal.signal(signal.SIGTERM, signal.default_int_handler)\n"
                      f"verify.Runner(Path({logs!r}), Namespace(memory=1, minutes=1, leave=0)).run('piece', ['sh', '-c', 'sleep 60 & echo $! > {pid}; wait'], 'key')")
            runner = subprocess.Popen([sys.executable, "-B", "-c", script], stderr=subprocess.DEVNULL)
            while not pid.exists() or not pid.read_text().strip():
                time.sleep(0.1)
            runner.terminate()
            self.assertNotEqual(runner.wait(30), 0)
            self.assertIsNone(verify.born(int(pid.read_text())))
            self.assertFalse(Path(logs, "piece.done").exists())

    def test_one_within_the_limits_is_left_alone(self):
        done, _ = self.run_piece("exit 3")
        self.assertEqual((done["rc"], done["stopped"]), (3, ""))


class TogetherTest(unittest.TestCase):
    """Several pieces run at once, and never more than memory has room for."""

    def test_a_piece_waits_until_it_fits_beside_the_ones_at_work(self):
        runner = verify.Runner(Path("."), Namespace(memory=10, minutes=1, leave=10))
        started = []
        with mock.patch.object(verify, "free_gb", lambda: 30):
            runner.admit("a", 8)
            runner.admit("b", 8)
            waiting = threading.Thread(target=lambda: (runner.admit("c", 8), started.append("c")))
            waiting.start()
            time.sleep(0.8)
            self.assertEqual(started, [])
            with runner.lock:
                del runner.running["a"]
            waiting.join(5)
        self.assertEqual(started, ["c"])

    def test_one_alone_runs_however_little_is_free(self):
        runner = verify.Runner(Path("."), Namespace(memory=10, minutes=1, leave=10))
        with mock.patch.object(verify, "free_gb", lambda: 1):
            runner.admit("a", 8)
        self.assertIn("a", runner.running)

    def test_the_rows_keep_the_order_of_the_checks_whichever_ends_first(self):
        case = dict(tier="Pure", process=False, cases=8, widths=[], tape=False, fibers=False, refusal="")

        class Fake:
            opts = Namespace(seeds=1, fuzz=1, memory=1, minutes=1, release=False, jobs=4)
            stopping = threading.Event()

            def run(self, name, args, key, env=None):
                time.sleep(0.3 if name.startswith("vm") else 0)
                ran = dict(stop="Complete", ran=8, engine="vm" if name.startswith("vm") else "native", detail="")
                return dict(rc=0, seconds=1, gb=1, stopped="", said=""), dict(choices=[dict(case, name="svg.a", cached=False, observation=ran)], exit_code=0)

        rows = list(verify.pieces(Fake(), ["pkg/svg"], ["vm", "scrub"], verify.manifests(), Fake.opts))
        self.assertEqual([r["check"] for r in rows], ["scrub", "vm"])
        self.assertEqual([(r["check"], r["result"]) for r in sorted(rows, key=lambda r: r["order"])], [("vm", "pass"), ("scrub", "pass")])

    def test_what_reads_the_whole_workspace_runs_alone_and_first(self):
        at_work, beside = [], []

        class Fake:
            opts = Namespace(seeds=1, fuzz=1, memory=1, minutes=1, release=False, jobs=4)
            stopping = threading.Event()

            def run(self, name, args, key, env=None):
                at_work.append(name)
                if name in ("check", "lint"):
                    time.sleep(0.2)
                    beside.append((name, list(at_work)))
                at_work.remove(name)
                return dict(rc=1, seconds=1, gb=1, stopped="", said="", commit=""), {}

        rows = list(verify.pieces(Fake(), ["pkg/svg"], ["vm", "check", "lint"], verify.manifests(), Fake.opts))
        self.assertEqual(beside, [("check", ["check"]), ("lint", ["lint"])])
        self.assertEqual([r["check"] for r in rows], ["check", "lint", "vm"])

    def test_the_table_names_the_commit_each_receipt_is_from(self):
        rows = [verify.row("vm", "data", "pass", done=dict(commit="aaa")), verify.row("vm", "app", "pass", done=dict(commit="bbb"))]
        text = verify.about(Namespace(seeds=1, fuzz=1, memory=1, minutes=1), rows, "bbb")
        self.assertIn("Commit bbb,", text)
        self.assertRegex(text, "commit aaa, and the same here.*: vm data\\.")


class ReceiptTest(unittest.TestCase):
    def test_a_receipt_is_used_again_until_the_files_or_the_command_change(self):
        with tempfile.TemporaryDirectory() as logs:
            runner = verify.Runner(Path(logs), Namespace(memory=1, minutes=1, leave=0))
            count = Path(logs, "count")
            args = ["sh", "-c", f'echo x >> {count}; echo "{{}}"']
            for key, asked, runs in (("a", args, 1), ("a", args, 1), ("b", args, 2), ("b", [*args, "more"], 3)):
                runner.run("piece", asked, key)
                self.assertEqual(count.read_text().count("x"), runs)


    def test_a_stopped_piece_is_tried_again_only_under_other_limits(self):
        with tempfile.TemporaryDirectory() as logs:
            count = Path(logs, "count")
            for minutes, runs in ((0.02, 1), (0.02, 1), (0.03, 2)):
                runner = verify.Runner(Path(logs), Namespace(memory=1, minutes=minutes, leave=0))
                self.assertTrue(runner.run("piece", ["sh", "-c", f"echo x >> {count}; sleep 60"], "key")[0]["stopped"])
                self.assertEqual(count.read_text().count("x"), runs)


class SplitTest(unittest.TestCase):
    """A piece over a limit is run in halves, twice at most, and no test is lost on the way."""

    def split(self, stopped, fits):
        asked = []

        class Fake:
            opts = Namespace(seeds=1, fuzz=1, memory=1, minutes=1)

            def run(self, name, args, key, env):
                names = [args[i + 1] for i, a in enumerate(args) if a == "-k"]
                asked.append((name, names))
                over = len(names) > fits
                done = dict(rc=0, seconds=1, gb=len(names), stopped=stopped if over else "", said="")
                case = lambda n: dict(name=n, cached=False, cases=1, refusal="", observation=dict(stop="Complete", ran=1, engine="native", detail=""))
                return done, {} if over else dict(choices=[case(n) for n in names], exit_code=0)

        return verify.run_tests(Fake(), "scrub", "pkg/ui", [f"t{n}" for n in range(8)], True, "key"), asked

    def test_time_halves_twice(self):
        got, asked = self.split("stopped: over 30 minutes", 2)
        self.assertEqual((got["result"], got["tests"], got["over"]), ("pass", 8, "pkg/ui"))
        self.assertEqual([n for n, _ in asked], ["scrub-pkg-ui"] + [f"scrub-pkg-ui{e}" for e in ("-1", "-1-1", "-1-2", "-2", "-2-1", "-2-2")])
        self.assertIn("over 30 minutes", got["note"])

    def test_memory_halves_once_and_a_part_that_never_fits_is_said(self):
        got, asked = self.split("stopped: over 10 GB", 2)
        self.assertEqual((got["result"], got["tests"], len(asked)), ("stopped", 0, 3))


class JudgeTest(unittest.TestCase):
    def setUp(self):
        self.opts = Namespace(seeds=32, fuzz=50)
        self.done = dict(rc=0, seconds=1, gb=1, stopped="", said="")
        self.case = dict(name="data.example", cached=False, cases=1, refusal="",
                         observation=dict(stop="Complete", ran=1, engine="native", detail=""))
        self.doc = dict(choices=[self.case], exit_code=0, sanitizer="none")

    def judge(self, check="test", expected=("data.example",)):
        return verify.judge(check, "data", set(expected), self.doc, self.done, self.opts)

    def test_a_complete_run_passes(self):
        got = self.judge()
        self.assertEqual((got["result"], got["tests"], got["cases"], got["note"]), ("pass", 1, 1, ""))

    def test_a_test_that_did_not_run_fails_the_piece(self):
        self.assertEqual(self.judge(expected=("data.example", "data.lost"))["result"], "FAIL")
        self.doc["choices"] = []
        self.assertEqual(self.judge()["result"], "FAIL")

    def test_a_cached_or_partial_case_fails(self):
        self.case["cached"] = True
        self.assertEqual(self.judge()["result"], "FAIL")
        self.case["cached"] = False
        self.assertIn("1 of 32 cases", self.judge("seeds")["note"])

    def test_the_wrong_engine_or_no_sanitizer_fails(self):
        for check in ("vm", "release", "asan", "tsan", "ubsan"):
            with self.subTest(check=check):
                self.assertEqual(self.judge(check)["result"], "FAIL")
        self.doc["sanitizer"] = "asan"
        self.assertEqual(self.judge("asan")["result"], "pass")

    def test_a_refusal_is_said_apart_from_a_failure(self):
        self.doc["choices"].append(dict(self.case, name="data.big", observation=dict(
            stop="Gap", ran=0, engine="vm", detail="VM byte cap spent (67108864)")))
        self.doc["refusals"] = [dict(name="data.big", why="VM byte cap spent (67108864)")]
        self.doc["exit_code"] = self.done["rc"] = 2
        self.doc["refused"] = 1
        got = self.judge(expected=("data.example", "data.big"))
        self.assertEqual((got["result"], got["tests"]), ("part", 1))
        self.assertEqual(got["note"], "1 refused: the VM's 64 MB for a test is spent")

    def test_a_crash_is_named_with_its_reason(self):
        self.doc.update(exit_code=1, failed=1)
        self.done["rc"] = 1
        self.case["observation"].update(stop="Crash", detail="\nblood trap: bounds_check in data:x\nmore")
        self.assertEqual(self.judge()["note"], "`data.example`: blood trap: bounds_check in data:x")

    def test_a_failure_brings_the_command_that_shows_it_again(self):
        self.doc.update(exit_code=1, failed=1)
        self.done["rc"] = 1
        self.case["observation"].update(stop="Failed", detail="assert failed", rerun="blood test data.example --replay abc")
        text = verify.table([self.judge()], ["test"])
        self.assertTrue(text.endswith("To see a failure again:\n\n    tools/test.sh data.example --replay abc\n"))
        self.assertEqual(self.judge("scrub")["reruns"], ["BLOOD_RT_SCRUB=1 BLOOD_RT_NOCACHE=1 tools/test.sh data.example --replay abc"])

    def test_a_sanitizer_says_what_it_found(self):
        self.doc.update(exit_code=1, failed=1, sanitizer="tsan")
        self.done["rc"] = 1
        for detail, says in (("=====\n==12==ERROR: AddressSanitizer: heap-use-after-free on 0x1\nmore\nSUMMARY: AddressSanitizer: x", "ERROR: AddressSanitizer: heap-use-after-free on 0x1"),
                             ("()\n=====\nWARNING: ThreadSanitizer: data race (pid=1)\n  Write", "WARNING: ThreadSanitizer: data race (pid=1)"),
                             ("a.c:9:54: runtime error: overflow\nSUMMARY: UndefinedBehaviorSanitizer: a.c:9", "a.c:9:54: runtime error: overflow")):
            self.case["observation"].update(stop="Failed", detail=detail)
            self.assertEqual(self.judge("tsan")["note"], f"`data.example`: {says}")

    def test_a_command_the_machine_turned_away_is_no_failure_of_the_code(self):
        self.doc.clear()
        self.done.update(rc=75, said="blood: no release builds now")
        got = self.judge("release")
        self.assertEqual((got["result"], got["note"]), ("not run", "blood: no release builds now"))
        self.done["rc"] = 1
        self.assertEqual(self.judge("release")["result"], "FAIL")

    def test_a_piece_blood_dropped_is_not_run_and_is_tried_again(self):
        self.doc.update(exit_code=2, refusals=[{"name": "selection", "why": "superseded K2 test run"}])
        self.done["rc"] = 2
        self.assertEqual(self.judge()["result"], "not run")
        with tempfile.TemporaryDirectory() as logs:
            runner = verify.Runner(Path(logs), Namespace(memory=1, minutes=1, leave=0))
            said = Path(logs) / "said"
            said.write_text(json.dumps(self.doc))
            runner.run("a", ["cat", str(said)], "key")
            self.assertFalse((Path(logs) / "a.done").exists())

    def test_a_stopped_piece_never_passes(self):
        self.done["stopped"] = "stopped: over 10 GB"
        self.assertEqual(self.judge()["result"], "stopped")


class PlanTest(unittest.TestCase):
    def test_each_check_takes_the_tests_it_can_run(self):
        case = dict(tier="Pure", process=False, cases=8, widths=[], tape=False, fibers=False)
        wants = lambda **over: [k for k in ("test", "seeds", "fuzz", "vm", "scrub") if verify.eligible({**case, **over}, k)]
        self.assertEqual(wants(), ["test", "seeds", "vm", "scrub"])
        self.assertEqual(wants(tape=True), ["test", "seeds", "fuzz", "vm"])
        self.assertEqual(wants(tier="HostEffectful", cases=1), ["test", "scrub"])
        self.assertEqual(wants(tier="HostEffectful", cases=1, fibers=True), ["test", "vm"])

    def test_lint_notes_go_to_the_innermost_package(self):
        done = dict(rc=1, seconds=1, gb=1, stopped="")
        doc = {"findings": [{"rule": "a", "severity": "advice", "def_name": "ui.app.x", "span": {"file": "pkg/ui/app/x.blood"}}, {"rule": "b", "def_name": "mrow.y"}],
               "dead": {"dead": [{"file": "data/z.blood", "name": "data.z"}]}}
        got = {r["over"]: (r["result"], r["note"]) for r in verify.lint_rows(doc, done, list(MEMBERS), MEMBERS)}
        self.assertEqual(got["pkg/svg"], ("pass", ""))
        self.assertEqual(got["pkg/ui"], ("pass", ""))
        self.assertEqual(got["pkg/ui/app"], ("advice", "1 a (not Mrow's code)"))
        self.assertEqual(got["app"], ("FAIL", "1 b"), "an error, or one that doesn't say what it is")
        self.assertEqual(got["data"], ("advice", "1 that nothing reaches, `data.z` first"))

    def test_the_table_says_a_shared_reason_once(self):
        rows = [verify.row("ubsan", p, "n/a", "no C") for p in ("data", "ask")] + [verify.row("ubsan", "pkg/ui", "pass", tests=2, cases=3)]
        text = verify.table(rows, ["ubsan"])
        self.assertIn("| ubsan | data, ask |  |  | n/a |  |  | no C |", text)
        self.assertIn("| ubsan | pkg/ui | 2 | 3 | pass |", text)

    def test_a_package_that_does_not_compile_is_not_one_without_tests(self):
        class Fake:
            opts = Namespace(seeds=1, fuzz=1, memory=1, minutes=1, release=False, jobs=1)
            stopping = threading.Event()

            def run(self, name, args, key, env=None):
                return dict(rc=2, seconds=1, gb=1, stopped="", said="error: no such name"), {}

        rows = list(verify.pieces(Fake(), ["pkg/svg", "kit/sheet"], ["test", "scrub"], verify.manifests(), Fake.opts))
        self.assertEqual([(r["over"], r["result"]) for r in rows], [("pkg/svg", "FAIL"), ("kit/sheet", "n/a")] * 2)
        self.assertIn("no such name", rows[2]["note"])

    def test_a_test_that_does_not_compile_fails_its_package(self):
        case = dict(tier="Pure", process=False, cases=8, widths=[], tape=False, fibers=False, refusal="")

        class Fake:
            opts = Namespace(seeds=1, fuzz=1, memory=1, minutes=1, release=False, jobs=1)
            stopping = threading.Event()

            def run(self, name, args, key, env=None):
                broken = dict(case, name="svg.b", tier="", cases=0, refusal="bad_test_arg")
                return dict(rc=2, seconds=1, gb=1, stopped="", said=""), dict(choices=[dict(case, name="svg.a"), broken])

        for r in verify.pieces(Fake(), ["pkg/svg"], ["test", "fuzz"], verify.manifests(), Fake.opts):
            self.assertEqual(r["result"], "FAIL")
            self.assertIn("1 don't compile, `svg.b` first: bad_test_arg", r["note"])

    def test_the_leak_check_sets_aside_only_what_is_kept_for_the_whole_run(self):
        file = verify.ENV["asan"]["LSAN_OPTIONS"].removeprefix("suppressions=")
        named = [l for l in Path(file).read_text().splitlines() if l and not l.startswith("#")]
        self.assertEqual(named, ["leak:std.rt.pool_start_init_body", "leak:std.rt.pool_init_slot_with", "leak:ui.engine.plan_book_new",
                                                                        "leak:FcCharSetFindLeafCreate", "leak:FcCharSetPutLeaf"])
        self.assertIn("lsan.supp", verify.table([], ["asan"]))

    def test_ubsan_is_for_the_package_with_c_in_it(self):
        members = verify.manifests()
        self.assertEqual([m for m in members if verify.has_c(m, members)], ["pkg/ui"])

    def test_the_real_workspace_is_all_covered(self):
        members = verify.manifests()
        self.assertEqual(set(members), set(verify.PACKAGES))
        self.assertNotIn(Path("pkg/ui/app/package.blood"), set(verify.files_of("pkg/ui", members)))


if __name__ == "__main__":
    unittest.main()
