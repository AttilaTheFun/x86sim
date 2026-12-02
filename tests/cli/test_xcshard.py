"""cli/libexec/xcshard.py (x86sim test --shards / --shard-on): the plan, the run loop's infrastructure retries, the
merge, flaky reruns and the exit status, with a fake runner and fake devices. Offline: nothing runs on a phone.

  1  identifiers -> units: classes (Target/Class), Swift Testing's nested suites under their top suite, a free
     function on its own; --shard-by target: one unit per target
  2  plan: largest first onto the share with the fewest tests; more shares than units: empty ones dropped
  3  --only-testing per share: classes, or each test (XCTest's "()" dropped, Swift Testing's kept) for a narrower run
  4  merge: one target from its shares' parts, counts again, failed when a part failed, wall time = the longest part
  5  a device that dies under its share: with --shard-recover 1 the share runs again on the replacement and its
     result counts (the attempt is listed as an infrastructure retry); without it the share could not run
  6  a share that hangs (runner timeout) is infrastructure too; no replacement device: could not run; a share's
     process on a device that stopped is ended after a short grace (a real child process)
  7  reruns: a failed test that passes again is flaky (passed, first failure kept); one that fails again stays failed
  8  exit status: 0 passed (flaky too), 1 failed or a share not run, 2 nothing ran
  9  main(): enumeration, plan over two named devices, children's results merged into results.json / junit.xml /
     shards.json, a dead device recovered (stubs for the child processes and the devices)

    python3 tests/cli/test_xcshard.py
"""
import json, os, shutil, sys, tempfile, time, unittest
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "cli/libexec"))
sys.path.insert(0, os.path.join(ROOT, "cli/lib"))
import xcshard  # noqa: E402

IDS = ["Unit/ATests/testOne()", "Unit/ATests/testTwo()", "Unit/ATests/testThree()", "Unit/BTests/testOne()",
       "Unit/Outer/Inner/nested()", "Unit/Outer/top()", "Unit/freeFunction()", "Other/CTests/testX()",
       "Other/CTests/testY()"]


def load(p):
    with open(p) as f:
        return json.load(f)


def read(p):
    with open(p) as f:
        return f.read()


def test_row(cls, name, result, msg=None):
    return {"class": "Mod." + cls, "name": name, "identifier": "%s/%s" % (cls, name), "result": result,
            "duration": 0.1, "failures": [{"file": "/x.swift", "line": 3, "message": msg}] if msg else []}


def summ(targets, t0=100.0, dur=10.0):
    s = {"phone": "p", "started_unix": t0, "duration": dur, "targets": []}
    for name, rows in targets.items():
        s["targets"].append({"name": name, "kind": "logic", "duration": dur, "started": t0, "log": "/log/" + name,
                             "result": "failed" if any(r["result"] == "failed" for r in rows) else "passed",
                             "tests": rows})
    xcshard.recount(s)
    return s


class Devices:
    """Fake devices: `dead` ones are not alive after a share; replace() hands out spares"""

    def __init__(self, spares=(), dead=()):
        self.spares, self.dead, self.released = list(spares), set(dead), []

    def alive(self, d):
        return d not in self.dead

    def replace(self, d):
        return self.spares.pop(0) if self.spares else None

    def release(self, d):
        self.released.append(d)


class Plan(unittest.TestCase):
    def test_1_units(self):
        u = xcshard.units_of(IDS)
        self.assertEqual([x["key"] for x in u], ["Unit/ATests", "Unit/BTests", "Unit/Outer", "Unit/freeFunction()",
                                                 "Other/CTests"])
        self.assertEqual(u[2]["tests"], ["Unit/Outer/Inner/nested()", "Unit/Outer/top()"])
        self.assertEqual([x["key"] for x in xcshard.units_of(IDS, "target")], ["Unit", "Other"])

    def test_2_plan(self):
        p = xcshard.plan(xcshard.units_of(IDS), 2)
        self.assertEqual([[u["key"] for u in s] for s in p],
                         [["Unit/ATests", "Unit/BTests", "Unit/freeFunction()"], ["Unit/Outer", "Other/CTests"]])
        self.assertEqual(len(xcshard.plan(xcshard.units_of(IDS[:2]), 4)), 1)

    def test_3_args(self):
        s = [xcshard.units_of(IDS)[0], xcshard.units_of(IDS)[2]]
        self.assertEqual(xcshard.share_args(s, False), ["--only-testing", "Unit/ATests", "--only-testing", "Unit/Outer"])
        ex = xcshard.share_args(s, True)
        self.assertIn("Unit/ATests/testOne", ex)
        self.assertIn("Unit/Outer/top()", ex)   # (Swift Testing keeps its parentheses)


class Merge(unittest.TestCase):
    def test_4_merge(self):
        a = summ({"Unit": [test_row("ATests", "testOne", "passed")]}, 100, 10)
        b = summ({"Unit": [test_row("BTests", "testOne", "failed", "boom")],
                  "Other": [test_row("CTests", "testX", "passed")]}, 101, 20)
        m = xcshard.merge([a, None, b])
        self.assertEqual([t["name"] for t in m["targets"]], ["Unit", "Other"])
        u = m["targets"][0]
        self.assertEqual([x["identifier"] for x in u["tests"]], ["ATests/testOne", "BTests/testOne"])
        self.assertEqual((u["result"], u["duration"], u["logs"]), ("failed", 20, ["/log/Unit", "/log/Unit"]))
        self.assertEqual(m["counts"], {"passed": 2, "failed": 1, "skipped": 0, "expected_failures": 0, "total": 3})
        self.assertEqual((m["result"], m["duration"]), ("failed", 21))
        self.assertEqual(xcshard.failed_ids(m), ["Unit/BTests/testOne"])


class Run(unittest.TestCase):
    def shares(self):
        return xcshard.plan(xcshard.units_of(IDS), 2)

    def runner(self, calls, hang=()):
        def run(k, attempt, dev, args):
            calls.append((k, attempt, dev))
            if dev in hang:
                return None, "timeout"
            return summ({"Unit": [test_row("ATests", "t%d" % k, "passed")]}), "ok"
        return run

    def test_5_dead_device_recovered(self):
        calls, devs = [], Devices(spares=["spare"], dead={"d2"})
        drv = xcshard.Driver(self.runner(calls), devs, recover=1, say=lambda s: None)
        out = drv.run(self.shares(), lambda s: [], ["d1", "d2"])
        self.assertEqual(sorted(calls), [(1, 1, "d1"), (2, 1, "d2"), (2, 2, "spare")])
        self.assertEqual([(k, dev, why) for k, _, dev, why in out], [(1, "d1", None), (2, "spare", None)])
        infra = [x for x in drv.attempts if x["infra"]]
        self.assertEqual([(x["share"], x["device"], x["infra"]) for x in infra],
                         [(2, "d2", "the device stopped during the share")])

    def test_5b_dead_device_without_recover(self):
        drv = xcshard.Driver(self.runner([]), Devices(spares=["spare"], dead={"d2"}), recover=0, say=lambda s: None)
        out = drv.run(self.shares(), lambda s: [], ["d1", "d2"])
        self.assertIsNone(out[1][1])
        self.assertEqual(out[1][3], "the device stopped during the share")

    def test_6_hang_no_spare(self):
        drv = xcshard.Driver(self.runner([], hang={"d1"}), Devices(), recover=2, say=lambda s: None)
        out = drv.run(self.shares(), lambda s: [], ["d1", "d2"])
        self.assertEqual(out[0][3], "hung: ran past the share's time limit")
        self.assertIsNotNone(out[1][1])

    def test_7_reruns(self):
        m = xcshard.merge([summ({"Unit": [test_row("A", "testA", "failed", "first"), test_row("A", "testB", "failed", "x"),
                                          test_row("A", "testC", "passed")]})])
        r = summ({"Unit": [test_row("A", "testA", "passed"), test_row("A", "testB", "failed", "again")]})
        self.assertEqual(xcshard.apply_reruns(m, r), ["Unit/A/testA"])
        a = m["targets"][0]["tests"][0]
        self.assertEqual((a["result"], a["flaky"], a["flaky_failures"][0]["message"]), ("passed", True, "first"))
        self.assertEqual(m["counts"]["failed"], 1)
        self.assertEqual(xcshard.exit_status(m, []), 1)
        xcshard.apply_reruns(m, summ({"Unit": [test_row("A", "testB", "passed")]}))
        self.assertEqual((m["result"], xcshard.exit_status(m, [])), ("passed", 0))

    def test_8_exit(self):
        ok = xcshard.merge([summ({"Unit": [test_row("A", "t", "passed")]})])
        self.assertEqual(xcshard.exit_status(ok, []), 0)
        self.assertEqual(xcshard.exit_status(ok, [{"share": 2}]), 1)
        self.assertEqual(xcshard.exit_status(None, []), 2)
        self.assertEqual(xcshard.exit_status(xcshard.merge([summ({})]), []), 2)


class Child(unittest.TestCase):
    def test_6b_child_on_a_stopped_device(self):
        """a share whose device is gone is ended (by its process group) after the grace, not waited out"""
        out = tempfile.mkdtemp()
        script = os.path.join(out, "hang.py")
        with open(script, "w") as f:
            f.write("import time\ntime.sleep(60)\n")
        r = xcshard.ChildRunner([], out, 60, alive=lambda d: False)
        r.script, r.DEAD_GRACE = script, 0
        t0 = time.monotonic()
        s, status = r(1, 1, "/dev/x", [])
        self.assertEqual((s, status), (None, "device-stopped"))
        self.assertLess(time.monotonic() - t0, 15)
        shutil.rmtree(out)


class Main(unittest.TestCase):
    def test_9_main(self):
        out = tempfile.mkdtemp()
        dead_once = {"/dev/b"}
        calls = []

        class FakeChild:
            def __init__(self, base, outdir, timeout, alive=None):
                self.base = base

            def __call__(self, k, attempt, dev, args):
                calls.append((k, attempt, dev, args))
                sel = [args[i + 1] for i in range(0, len(args), 2)]
                rows = {}
                for s in sel:
                    t, c = s.split("/")[:2]
                    rows.setdefault(t, []).append(test_row(c, "testOne", "failed" if c == "BTests" else "passed", "no"))
                if dev in dead_once:
                    dead_once.discard(dev)
                    alive.discard(dev)
                    return summ(rows), "ok"   # (results, but the device died: not trusted)
                return summ(rows), "ok"
        alive = {"/dev/a", "/dev/b"}

        class Named(xcshard.NamedDevices):
            def alive(self, d):
                return d in alive

            def replace(self, d):
                alive.add(d)
                return d   # (restarted)
        with mock.patch.object(xcshard, "enumerate_tests", lambda base, dev, work: IDS), \
                mock.patch.object(xcshard, "ChildRunner", FakeChild), \
                mock.patch.object(xcshard, "NamedDevices", Named), \
                mock.patch.object(xcshard, "device_running", lambda d: True), \
                mock.patch("xctest.device_path", lambda n: "/dev/" + n), \
                mock.patch("xctest.report", lambda *a, **k: None):
            rc = xcshard.main(["--test-bundle", "/x/U.xctest", "--shard-on", "a", "--shard-on", "b", "--shard-recover",
                               "1", "--out", out, "--quiet"])
        self.assertEqual(rc, 1)   # (BTests failed)
        self.assertEqual(sorted((k, att, d) for k, att, d, _ in calls), [(1, 1, "/dev/a"), (2, 1, "/dev/b"), (2, 2, "/dev/b")])
        r = load(os.path.join(out, "results.json"))
        self.assertEqual(r["counts"]["total"], 5)   # (one row per class in this fake)
        rep = load(os.path.join(out, "shards.json"))
        self.assertEqual([x["share"] for x in rep["infra_retries"]], [2])
        self.assertIn("<testsuites", read(os.path.join(out, "junit.xml")))
        shutil.rmtree(out)


if __name__ == "__main__":
    unittest.main(verbosity=2)
