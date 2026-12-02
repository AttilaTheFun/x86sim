"""cli/libexec/xctest.py, issue #110: a target whose run stops on a device error (simctl's die(): SystemExit when the
phone does not answer a liveness request) keeps the Swift Testing outcomes libsimswt already wrote. Offline: the real
Runner.run_target, Runner.wait and Parser, with the device replaced by a stand-in.

  1  completed Swift Testing tests in the event file, then the liveness check raises SystemExit(1) -> the report has
     those tests with their results (not zero tests), the device error kept, the target failed, marked incomplete; a
     test that started but did not end failed with the error; no runEnded: never a pass
  2  the same with a console-only XCTest row before the error: both the console's row and the events' tests kept
  3  an error before the test process ran (launch fails): no tests, no "incomplete", the error kept
"""
import json
import os
import sys
import tempfile
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path[:0] = [os.path.join(ROOT, "cli/libexec"), os.path.join(ROOT, "cli/lib")]
sys.path.insert(0, os.path.join(ROOT, "tests/cli"))
import xctest as X  # noqa: E402
from test_xctest_selection import ev, fn  # noqa: E402


class StandIn:
    """The device: spawn answers, and the liveness check dies as simctl's die() does on a socket timeout."""
    def __init__(self, fail_spawn=False):
        self.fail_spawn = fail_spawn

    def request(self, what, **kw):
        if self.fail_spawn:
            raise SystemExit(1)
        return {"pid": 4242}

    def check(self, r, what):
        return r


class PartialRun(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        d = self.dir.name
        r = X.Runner.__new__(X.Runner)
        r.a = {"verbose": False, "quiet": True, "xcodebuild": None, "only": [], "skip": [], "timeout": 30,
               "no_recording": True}
        r.names, r.scheme, r.phone, r.rt, r.root = {}, None, "standin", "iOS 27.2", d
        r.work, r.out, r.data, r.dev, r.pdev, r.rtroot = (os.path.join(d, n) for n in ("work", "out", "data", "dev", "pdev", "rt"))
        for p in (r.work, r.out, r.data, r.dev):
            os.makedirs(p)
        r.subst = lambda s, host=None: s
        r.environment = lambda t, host, products, test_env=True: {}
        r.write_config = lambda name, data: os.path.join(d, name + ".xctestconfiguration")
        r.baseline = lambda bundle: None
        r.say = lambda msg: None
        r._ide_failed = True   # (offline: no testmanagerd, so no IDE session; the libsimshim / libsimswt records)
        self.r = r

    def tearDown(self):
        self.dir.cleanup()

    def run_target(self, events, console="", fail_spawn=False):
        r = self.r
        r.simctl = StandIn(fail_spawn)

        def wait(parser, outf, timeout, alive, raw, label=None, **kw):
            # the test process wrote its console and events, then the device stopped answering
            with open(outf, "w") as f:
                f.write(console)
            with open(kw["events"], "w") as f:
                f.write("\n".join(events) + "\n")

            def dead():
                raise SystemExit(1)
            return X.Runner.wait(r, parser, outf, timeout, dead, raw, label, **kw)
        r.wait = wait
        t = {"_name": "GammaTests", "TestBundlePath": "/b/GammaTests.xctest", "ProductModuleName": "GammaTests"}
        with open(os.devnull, "w") as null:
            err, sys.stderr = sys.stderr, null
            try:
                return r.run_target(t)
            finally:
                sys.stderr = err

    def events(self):
        out = [ev("runStarted", [])]
        for comps, line, t in ((["First", "same()"], 12, 1.0), (["shared()"], 6, 2.0)):
            out += [ev("testStarted", comps, t=t, test=fn(comps, line)), ev("testEnded", comps, t=t + 0.25, test=fn(comps, line))]
        out.append(ev("testStarted", ["Second", "slow()"], t=3.0, test=fn(["Second", "slow()"], 20)))   # never ended
        return out   # no runEnded: the run was cut short

    def test_row1_events_kept(self):
        res = self.run_target(self.events())
        got = {x["identifier"]: x["result"] for x in res["tests"]}
        self.assertEqual(got, {"First/same()": "passed", "shared()": "passed", "Second/slow()": "failed"})
        slow = next(x for x in res["tests"] if x["identifier"] == "Second/slow()")
        self.assertIn("the device did not answer (1)", slow["failures"][-1]["message"])
        self.assertEqual(res["error"], "the device did not answer (1)")
        self.assertTrue(res.get("incomplete"))
        self.assertEqual(res["result"], "failed")

    def test_row1_no_run_end_never_passes(self):
        ev_all_done = [e for e in self.events() if "slow()" not in e]   # every started test ended, still no runEnded
        res = self.run_target(ev_all_done)
        self.assertTrue(all(x["result"] == "passed" for x in res["tests"]) and res["tests"])
        self.assertEqual(res["result"], "failed")   # the device error and the missing run end: not a pass
        self.assertTrue(res.get("incomplete"))

    def test_row2_console_and_events(self):
        console = ("Test Suite 'All tests' started at 2026-11-30 03:40:00.000.\n"
                   "Test Case '-[GammaTests.Legacy testOld]' started.\n"
                   "Test Case '-[GammaTests.Legacy testOld]' passed (0.010 seconds).\n")
        res = self.run_target(self.events(), console)
        names = {x["name"] for x in res["tests"]}
        self.assertTrue({"testOld", "same()", "shared()", "slow()"} <= names, names)

    def test_row3_error_before_run(self):
        res = self.run_target(self.events(), fail_spawn=True)
        self.assertEqual(res["tests"], [])
        self.assertNotIn("incomplete", res)
        self.assertEqual(res["error"], "the device did not answer (1)")


if __name__ == "__main__":
    unittest.main()
