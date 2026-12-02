#!/usr/bin/env python3
"""x86Sim: one test run spread over several devices (x86sim test --shards N / --shard-on PHONE). x86Sim's own, not
Xcode's: Xcode spreads one run over clones of one device (--parallel-testing, kept as Xcode does it); this spreads it
over devices that already run (the pool's, or ones named), so no clone boots, and merges the results into one.

  1. The tests are listed once (--enumerate-tests on the first device), and whole classes (--shard-by class, the
     default; Swift Testing: top-level suites and free functions) or whole test targets (--shard-by target) are dealt
     to the devices, the largest first, to even out the number of tests per device.
  2. Each device runs its share as its own `x86sim test` (--only-testing of its classes; the run's other options as
     given) in its own process, at the same time; its console goes to <out>/shard-<k>/console.log.
  3. A share whose device died or hung (the device stopped, no result came, or it ran past --shard-timeout) is an
     infrastructure failure, not failed tests: with --shard-recover N it runs again (up to N times) on a fresh device
     (the pool's next one; a named device is restarted), reported as such in shards.json and on the console. Without
     it, or when the retries run out, the share could not run: exit status 1, its tests listed as not run.
  4. --shard-rerun-failed N: tests that failed run again (on their own, up to N times); one that then passes is
     flaky: passed in the merged results, listed under "flaky" with its first failure in shards.json.
  5. One merged result: <out>/results.json and junit.xml (as a single run's), --json / --junit / --result-bundle of
     it, <out>/shards.json (the plan, devices, attempts, infrastructure retries, flaky tests).
Exit status: 0 every test passed (flaky ones too), 1 a test failed or a share could not run, 2 nothing ran.

The plan, the run loop and the merge take their runner and devices as arguments (tests/cli/test_xcshard.py drives
them with fakes, no phone)."""
import json, os, re, shutil, signal, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "lib"))

USAGE = """x86sim test --shards N | --shard-on PHONE... [shard options] [x86sim test options]
  --shards N              devices from the pool (x86sim pool; --shard-pool NAME, default "pool"), leased for the run
  --shard-on PHONE        a running device to use (repeatable; instead of the pool)
  --shard-by class|target what is dealt to the devices: whole classes (default) or whole test targets
  --shard-recover N       a share whose device died or hung runs again on a fresh device, up to N times (default 0)
  --shard-rerun-failed N  failed tests run again, up to N times; one that passes then is reported flaky
  --shard-timeout S       a share running longer is ended as hung (default: --timeout + 300 s)
  --out DIR               shard-<k>/ per share, merged results.json, junit.xml, shards.json"""

SHARD_OPTS = {"--shards", "--shard-on", "--shard-by", "--shard-recover", "--shard-rerun-failed", "--shard-timeout",
              "--shard-pool"}
# a single run's own outputs and device choices: the shard runner sets them per share (or merges them)
DROP_WITH_VALUE = {"--out", "--json", "--junit", "--result-bundle", "--result-stream", "--also-on",
                   "--max-concurrent-destinations", "--xcodebuild", "--enumeration-format", "--enumeration-style",
                   "--enumeration-output"}
DROP = {"--serial-destinations", "--enumerate-tests", "--quiet", "--verbose"}


def die(msg, code=2):
    print("x86sim test: " + msg, file=sys.stderr)
    sys.exit(code)


# ---------------------------------------------------------------------------------------------------------------------
# plan

def units_of(identifiers, by="class"):
    """Enumerated test identifiers (Target/Class/test(), Target/Suite/Inner/test(), Target/freeFunction()) as the units
    dealt to devices: {"key": "Target/Class" (by target: "Target"), "target": T, "tests": [ids]}, in first-seen order"""
    units = {}
    for i in identifiers:
        p = i.split("/")
        key = p[0] if by == "target" or len(p) < 3 else "/".join(p[:2])
        if len(p) == 2 and by != "target":
            key = i   # a free Swift Testing function: a unit of its own
        u = units.setdefault(key, {"key": key, "target": p[0], "tests": []})
        u["tests"].append(i)
    return list(units.values())


def plan(units, n):
    """Units over n shares, the largest first onto the share with the fewest tests (ties: the lowest share); shares
    left empty are dropped"""
    shares = [[] for _ in range(max(1, n))]
    load = [0] * len(shares)
    for u in sorted(units, key=lambda u: -len(u["tests"])):
        k = min(range(len(shares)), key=lambda j: (load[j], j))
        shares[k].append(u)
        load[k] += len(u["tests"])
    return [s for s in shares if s]


def selector(test_id):
    """An enumerated identifier as an --only-testing value (XCTest's tests without the "()" Swift adds)"""
    p = test_id.split("/")
    if len(p) == 3 and p[2].endswith("()") and re.match(r"^test\w*\(\)$", p[2]):
        p[2] = p[2][:-2]
    return "/".join(p)


def share_args(share, exact):
    """--only-testing for a share: its units (exact: each test, when the run was a narrower selection)"""
    out = []
    for u in share:
        for x in (u["tests"] if exact else [u["key"]]):
            out += ["--only-testing", selector(x) if exact else x]
    return out


# ---------------------------------------------------------------------------------------------------------------------
# merge

def merge(summaries):
    """Several shares' summaries as one run's: targets of the same name (and test plan configuration) become one, their
    tests in share order; counts again; passed when every target passed"""
    summaries = [s for s in summaries if s]
    if not summaries:
        return None
    m = dict(summaries[0])
    by = {}
    targets = []
    for s in summaries:
        for t in s.get("targets") or []:
            k = (t.get("name"), t.get("configuration"))
            if k not in by:
                c = dict(t, tests=list(t.get("tests") or []), logs=[t.get("log")] if t.get("log") else [])
                by[k] = c
                targets.append(c)
                continue
            c = by[k]
            c["tests"] += list(t.get("tests") or [])
            if t.get("log"):
                c["logs"].append(t["log"])
            c["duration"] = max(c.get("duration") or 0.0, t.get("duration") or 0.0)   # (the shares ran at once)
            if t.get("started") and (not c.get("started") or t["started"] < c["started"]):
                c["started"] = t["started"]
            if t.get("result") != "passed":
                c["result"] = "failed"
            if t.get("error") and not c.get("error"):
                c["error"] = t["error"]
    for c in targets:   # a target whose tests all passed (a share's run error aside) passed
        if not c.get("error") and c["tests"] and all(x["result"] != "failed" for x in c["tests"]):
            c["result"] = "passed"
    m["targets"] = targets
    recount(m)
    m["started_unix"] = min(s.get("started_unix") or 0 for s in summaries)
    m["duration"] = round(max((s.get("started_unix") or 0) + (s.get("duration") or 0) for s in summaries) - m["started_unix"], 3)
    return m


def recount(m):
    tests = [x for t in m["targets"] for x in t["tests"]]
    counts = {k: sum(1 for x in tests if x["result"] == k) for k in ("passed", "failed", "skipped")}
    counts["expected_failures"] = sum(1 for x in tests if x["result"] == "expected_failure")
    counts["total"] = len(tests)
    m["counts"] = counts
    m["result"] = "passed" if m["targets"] and all(t["result"] == "passed" for t in m["targets"]) else "failed"


def failed_ids(m):
    """Target/Class/test of the merged run's failed tests"""
    return ["%s/%s" % (t["name"], x["identifier"]) for t in m["targets"] for x in t["tests"] if x["result"] == "failed"]


def apply_reruns(m, rerun):
    """A rerun's summary into the merged one: a failed test that passed now is flaky (passed, its first failure kept
    as flaky_failures). The flaky tests' ids."""
    passed = {"%s/%s" % (t["name"], x["identifier"]) for t in (rerun or {}).get("targets") or [] for x in t["tests"]
              if x["result"] == "passed"}
    flaky = []
    for t in m["targets"]:
        for x in t["tests"]:
            i = "%s/%s" % (t["name"], x["identifier"])
            if x["result"] == "failed" and i in passed:
                x["flaky_failures"] = x.get("failures") or []
                x["result"], x["failures"], x["flaky"] = "passed", [], True
                flaky.append(i)
        if t["tests"] and all(x["result"] != "failed" for x in t["tests"]) and not t.get("error"):
            t["result"] = "passed"
    recount(m)
    return flaky


# ---------------------------------------------------------------------------------------------------------------------
# run

class Driver:
    """Runs the shares at once, one per device. runner(share_no, attempt, device, args) -> (summary or None,
    status: "ok" | "timeout" | "no-result"); devices: take() -> device or None, replace(device) -> a fresh device or
    None, alive(device) -> bool, release(device). say: progress lines."""

    def __init__(self, runner, devices, recover=0, say=print):
        self.runner, self.devices, self.recover, self.say = runner, devices, max(0, recover), say
        self.lock = threading.Lock()
        self.attempts = []   # {"share", "attempt", "device", "status", "infra": why or None, "tests", "duration"}

    def one(self, k, share, args, dev):
        attempt = 0
        while True:
            attempt += 1
            t0 = time.time()
            s, status = self.runner(k, attempt, dev, args)
            infra = None
            if status == "timeout":
                infra = "hung: ran past the share's time limit"
            elif status == "device-stopped":
                infra = "the device stopped during the share"
            elif not self.devices.alive(dev):
                infra = "the device stopped during the share"
            elif s is None:
                infra = "no result from the share (%s)" % status
            rec = {"share": k, "attempt": attempt, "device": dev, "status": status, "infra": infra,
                   "tests": sum(len(u["tests"]) for u in share), "duration": round(time.time() - t0, 1)}
            if s:
                rec["counts"] = s.get("counts")
            with self.lock:
                self.attempts.append(rec)
            if not infra:
                return s, dev, None
            if attempt > self.recover:
                self.say("shard %d on %s: %s; not run again (--shard-recover %d)" % (k, name_of(dev), infra, self.recover))
                return None, dev, infra
            new = self.devices.replace(dev)
            if not new:
                self.say("shard %d on %s: %s; no device to run it again on" % (k, name_of(dev), infra))
                return None, dev, infra
            self.say("shard %d on %s: %s; running it again on %s (infrastructure retry %d of %d)"
                     % (k, name_of(dev), infra, name_of(new), attempt, self.recover))
            dev = new

    def run(self, shares, args_of, devs):
        """shares: lists of units; args_of(share) -> its --only-testing args; devs: one device per share. Returns
        [(share_no, summary or None, device, why it could not run or None)]"""
        out = [None] * len(shares)

        def go(i):
            out[i] = (i + 1,) + self.one(i + 1, shares[i], args_of(shares[i]), devs[i])
        th = [threading.Thread(target=go, args=(i,), daemon=True) for i in range(len(shares))]
        for t in th:
            t.start()
        for t in th:
            t.join()
        return out


def name_of(dev):
    try:
        with open(os.path.join(dev, "name")) as f:
            return f.read().strip() or os.path.basename(dev)
    except (OSError, TypeError):
        return os.path.basename(str(dev))


def device_running(dev):
    """The device's launchd_sim is alive (devctl.running's test)"""
    real = os.path.realpath(dev)
    marks = ["/Volumes/SystemRoot%s/data/var/run/launchd_bootstrap.plist" % d for d in {real, dev}]
    for p in os.listdir("/proc"):
        if not p.isdigit():
            continue
        try:
            if open("/proc/%s/comm" % p).read().strip() != "launchd_sim":
                continue
            cl = open("/proc/%s/cmdline" % p, "rb").read().decode(errors="replace")
        except OSError:
            continue
        if any(m in cl for m in marks):
            return True
    return False


class NamedDevices:
    """--shard-on: the devices named; a dead one is restarted (x86sim stop / start) to run its share again"""

    def __init__(self, devs, root, say=print):
        self.devs, self.root, self.say = list(devs), root, say

    def take(self):
        return self.devs.pop(0) if self.devs else None

    def alive(self, dev):
        return device_running(dev)

    def replace(self, dev):
        x = os.path.join(self.root, "cli/x86sim")
        since = time.time()
        subprocess.run([x, "stop", dev], capture_output=True, timeout=120)
        r = subprocess.run([x, "start", dev, "--wait", "600"], capture_output=True, text=True, timeout=900)
        if r.returncode:
            self.say("x86sim start %s: %s" % (name_of(dev), (r.stderr or r.stdout).strip()[-300:]))
            return None
        return dev if self.wait_home(dev, since) else None

    def wait_home(self, dev, since, secs=300):
        """SpringBoard answers an accessibility snapshot within secs of the start (the boot's .home-reached marker is
        written once per device, at its first boot only), then a few seconds more for the services it starts"""
        ax = os.path.join(self.root, "tools/launcher/target/release/x86sim-ax")
        end = since + secs
        while time.time() < end:
            try:
                r = subprocess.run([ax, "--phone", dev, "snapshot", "--json"], capture_output=True, text=True, timeout=20)
                if r.returncode == 0 and '"com.apple.springboard"' in r.stdout and device_running(dev):
                    time.sleep(5)
                    return True
            except subprocess.TimeoutExpired:
                pass
            time.sleep(3)
        self.say("%s: no home screen %d s after its start" % (name_of(dev), secs))
        return False

    def release(self, dev):
        pass


class PoolDevices(NamedDevices):
    """--shards N: devices leased from the pool for this process (the lease ends with it); a dead one is given back
    (reset by a fresh boot) and the pool's next one taken"""

    def __init__(self, pool, root, say=print, wait=600):
        super().__init__([], root, say)
        self.pool, self.wait = pool, wait
        self.bin = os.path.join(root, "tools/launcher/target/release/x86sim-pool")
        self.held = []

    def take(self):
        r = subprocess.run([self.bin, "take", "--pool", self.pool, "--pid", str(os.getpid()), "--wait", str(self.wait),
                            "--holder", "x86sim test --shards"], capture_output=True, text=True, timeout=self.wait + 60)
        name = r.stdout.strip().splitlines()[0] if r.returncode == 0 and r.stdout.strip() else None
        if not name:
            self.say("x86sim pool take: %s" % (r.stderr.strip()[-300:] or "no device"))
            return None
        import xctest
        dev = xctest.device_path(name)
        if dev:
            self.held.append(name)
        return dev

    def replace(self, dev):
        self.release(dev, "restart")
        return self.take()

    def release(self, dev, reset=None):
        n = name_of(dev)
        if n in self.held:
            self.held.remove(n)
            subprocess.run([self.bin, "release", n, "--pool", self.pool] + (["--reset", reset] if reset else []),
                           capture_output=True, timeout=60)


def strip_args(argv, drop_with_value, drop=()):
    out, it = [], iter(argv)
    for x in it:
        k = x.split("=", 1)[0]
        if k in drop_with_value:
            if "=" not in x:
                next(it, None)
            continue
        if k in drop:
            continue
        out.append(x)
    return out


def opt_values(argv, name):
    vals, it = [], iter(argv)
    for x in it:
        k, eq, v = x.partition("=")
        if k == name:
            vals.append(v if eq else next(it, None))
    return vals


class ChildRunner:
    """A share as `x86sim test` in its own process on its device (its own process group, ended by its pid when it
    runs past the limit, or when its device has been gone for DEAD_GRACE s: a test process on a stopped device never
    ends by itself, x86sim test would wait out its start silence and time limits)"""
    DEAD_GRACE = 10

    def __init__(self, base, out, timeout, alive=None):
        self.base, self.out, self.timeout = base, out, timeout
        self.alive = alive or device_running
        self.script = os.path.join(HERE, "xctest.py")

    @staticmethod
    def end(p):
        try:
            os.killpg(p.pid, signal.SIGTERM)   # (its own group: the share's processes, nothing else)
            p.wait(timeout=20)
        except (subprocess.TimeoutExpired, ProcessLookupError):
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            p.wait()

    def __call__(self, k, attempt, dev, args):
        d = os.path.join(self.out, "shard-%d" % k + ("-retry%d" % (attempt - 1) if attempt > 1 else ""))
        os.makedirs(d, exist_ok=True)
        js = os.path.join(d, "summary.json")
        cmd = [sys.executable, self.script] + self.base + args + ["--out", d, "--json", js]
        with open(os.path.join(d, "console.log"), "w") as log:
            p = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                 env=dict(os.environ, X86SIM_DEVICE=dev), start_new_session=True)
            end = time.monotonic() + self.timeout
            gone = None
            status = "ok"
            while True:
                try:
                    p.wait(timeout=2)
                    break
                except subprocess.TimeoutExpired:
                    pass
                now = time.monotonic()
                if now > end:
                    status = "timeout"
                elif not self.alive(dev):
                    gone = gone or now
                    if now - gone > self.DEAD_GRACE:
                        status = "device-stopped"
                else:
                    gone = None
                if status != "ok":
                    self.end(p)
                    break
        try:
            with open(js) as f:
                s = json.load(f)
        except (OSError, ValueError):
            return None, status if status != "ok" else "no-result"
        return (s if isinstance(s, dict) else None), status


def spm_prebuilt(ta, base, dev, out):
    """--spm: the package built here once (its bundle linked per test target: xctest.spm_targets), and copies of those
    bundles run by the shares (--test-bundle): shares building or relinking in the same .build at once would replace
    each other's bundles under their running tests"""
    import xctest
    plat, _ = xctest.device_platform(dev)
    _, targets = xctest.spm_targets(dict(ta), plat)
    dst = os.path.join(out, ".spm-bundles")
    shutil.rmtree(dst, ignore_errors=True)
    os.makedirs(dst)
    args = []
    for t in targets:
        c = os.path.join(dst, os.path.basename(t["TestBundlePath"].rstrip("/")))
        subprocess.run(["cp", "-a", "--reflink=auto", t["TestBundlePath"], c], check=True)
        args += ["--test-bundle", c]
    return strip_args(base, {"--spm"}) + args


def enumerate_tests(base, dev, work):
    """The run's enabled tests (Target/Class/test() identifiers), listed on dev"""
    out = os.path.join(work, "enumeration.json")
    cmd = [sys.executable, os.path.join(HERE, "xctest.py")] + base + [
        "--enumerate-tests", "--enumeration-format", "json", "--enumeration-style", "flat", "--enumeration-output", out,
        "--out", os.path.join(work, "enumerate")]
    r = subprocess.run(cmd, capture_output=True, text=True, env=dict(os.environ, X86SIM_DEVICE=dev), timeout=1800)
    try:
        with open(out) as f:
            v = json.load(f)
    except (OSError, ValueError):
        die("listing the tests failed:\n%s" % (r.stderr or r.stdout)[-2000:], 2)
    vals = v.get("values") or [{}]
    return [x["identifier"] for x in vals[0].get("enabledTests") or []]


def parse(argv):
    a = {"shards": None, "on": [], "by": "class", "recover": 0, "rerun": 0, "timeout": None, "pool": "pool"}
    it = iter(argv)
    for x in it:
        k, eq, v = x.partition("=")
        if k not in SHARD_OPTS:
            continue
        val = v if eq else next(it, None)
        if val is None:
            die("%s needs a value" % k)
        if k == "--shards":
            a["shards"] = int(val)
        elif k == "--shard-on":
            a["on"].append(val)
        elif k == "--shard-by":
            if val not in ("class", "target"):
                die("--shard-by class or target")
            a["by"] = val
        elif k == "--shard-recover":
            a["recover"] = int(val)
        elif k == "--shard-rerun-failed":
            a["rerun"] = int(val)
        elif k == "--shard-timeout":
            a["timeout"] = float(val)
        elif k == "--shard-pool":
            a["pool"] = val
    return a


def main(argv):
    import xctest, x86config
    if "--help" in argv or "-h" in argv:
        print(USAGE)
        return 0
    sa = parse(argv)
    ta = xctest.parse(strip_args(argv, SHARD_OPTS))   # (the run's own options, checked as x86sim test checks them)
    if ta["enumerate"] or ta["more_phones"] or ta.get("build_only"):
        die("--shards / --shard-on run tests: not with --enumerate-tests, --also-on or --build-only")
    base = strip_args(strip_args(argv, SHARD_OPTS), DROP_WITH_VALUE, DROP)
    out = os.path.abspath(ta["out"] or os.path.join(x86config.get("X86SIM_SCRATCH"), "xctest",
                                                    "shards-" + time.strftime("%Y%m%d-%H%M%S")))
    os.makedirs(out, exist_ok=True)
    quiet = ta["quiet"]
    lines = []

    def say(s):
        lines.append(s)
        if not quiet:
            print(s, flush=True)
    root = x86config.ROOT
    if sa["on"]:
        devs = []
        for n in sa["on"]:
            d = xctest.device_path(n)
            if not d:
                die("no device %s" % n)
            if not device_running(d):
                die("%s is not running (x86sim start %s)" % (n, n))
            devs.append(d)
        provider = NamedDevices(devs, root, say)
        n = len(devs)
    elif sa["shards"]:
        provider = PoolDevices(sa["pool"], root, say)
        n = sa["shards"]
    else:
        die("--shards N or --shard-on PHONE")
    taken = []
    try:
        first = provider.take()
        if not first:
            die("no device to run on", 2)
        taken.append(first)
        work = tempfile.mkdtemp(prefix=".plan-", dir=out)
        if ta["spm"]:
            say("Building %s" % ta["spm"])
            base = spm_prebuilt(ta, base, first, out)
        say("Listing the tests on %s" % name_of(first))
        ids = enumerate_tests(strip_args(base, {"--capture-on-failure"}), first, work)
        if not ids:
            say("No tests to run")
            return 2
        units = units_of(ids, sa["by"])
        shares = plan(units, min(n, len(units)))
        while len(taken) < len(shares):
            d = provider.take()
            if not d:
                break
            taken.append(d)
        if len(taken) < len(shares):   # (fewer devices than planned: dealt again over those there are)
            shares = plan(units, len(taken))
        exact = bool(ta["only"])
        for i, s in enumerate(shares):
            say("shard %d on %s: %d tests in %d %s" % (i + 1, name_of(taken[i]), sum(len(u["tests"]) for u in s),
                                                       len(s), "targets" if sa["by"] == "target" else "classes"))
        # (the run's own --only-testing: each share's tests replace it; --skip-testing stays)
        base_run = [x for x in strip_args(base, {"--only-testing"}) if not x.startswith("-only-testing:")]
        runner = ChildRunner(base_run + ["--quiet"], out, sa["timeout"] or ta["timeout"] + 300, provider.alive)
        drv = Driver(runner, provider, sa["recover"], say)
        t0 = time.time()
        results = drv.run(shares, lambda s: share_args(s, exact), taken[:len(shares)])
        for k, s, dev, why in results:
            if s:
                c = s.get("counts") or {}
                say("shard %d on %s: %d passed, %d failed, %d skipped" % (k, name_of(dev), c.get("passed", 0),
                                                                          c.get("failed", 0), c.get("skipped", 0)))
        merged = merge([s for _, s, _, _ in results])
        not_run = [{"share": k, "device": name_of(dev), "why": why,
                    "tests": [x for u in shares[k - 1] for x in u["tests"]]} for k, s, dev, why in results if not s]
        flaky, reruns = [], []
        if merged and sa["rerun"]:
            for r in range(sa["rerun"]):
                ids_failed = failed_ids(merged)
                if not ids_failed:
                    break
                dev = next((d for d in taken if device_running(d)), None)
                if not dev:
                    say("no running device to run the failed tests again on")
                    break
                say("running %d failed test%s again on %s (%d of %d)" % (len(ids_failed), "" if len(ids_failed) == 1 else "s",
                                                                       name_of(dev), r + 1, sa["rerun"]))
                sel = [w for i in ids_failed for w in ("--only-testing", selector(i))]
                s, status = runner(len(shares) + 1 + r, 1, dev, sel)
                reruns.append({"device": name_of(dev), "tests": ids_failed, "status": status,
                               "counts": (s or {}).get("counts")})
                if s:
                    f = apply_reruns(merged, s)
                    flaky += f
        report = {"out": out, "shards": [{"share": i + 1, "units": [u["key"] for u in s],
                                          "tests": sum(len(u["tests"]) for u in s)} for i, s in enumerate(shares)],
                  "attempts": drv.attempts, "infra_retries": [x for x in drv.attempts if x["infra"]],
                  "not_run": not_run, "reruns": reruns, "flaky": flaky, "duration": round(time.time() - t0, 1)}
        if merged:
            merged["out"] = out
            merged["shards"] = {"devices": [name_of(d) for d in taken[:len(shares)]], "report": "shards.json"}
            with open(os.path.join(out, "results.json"), "w") as f:
                json.dump(merged, f, indent=1)
            x = xctest.junit(merged)
            with open(os.path.join(out, "junit.xml"), "w") as f:
                f.write(x)
            if ta["junit"]:
                with open(ta["junit"], "w") as f:
                    f.write(x)
            if ta["result_bundle"]:
                import xcresult
                try:
                    products = xctest.load_xctestrun(ta["xctestrun"], ta["products"])[0] if ta["xctestrun"] else None
                    xcresult.write(merged, ta["result_bundle"], products)
                    report["result_bundle"] = os.path.abspath(ta["result_bundle"])
                except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
                    say("result bundle not written: %s" % e)
        with open(os.path.join(out, "shards.json"), "w") as f:
            json.dump(report, f, indent=1)
        if ta["json"]:
            v = dict(merged or {}, shard_report=report)
            if ta["json"] == "-":
                json.dump(v, sys.stdout, indent=1)
                print()
            else:
                with open(ta["json"], "w") as f:
                    json.dump(v, f, indent=1)
        if ta.get("capture_dir") and os.path.isdir(ta["capture_dir"]):
            subprocess.run([os.path.join(root, "tools/launcher/target/release/x86sim-ax"), "capture", "index",
                            ta["capture_dir"]], capture_output=True, timeout=30)
        if merged and quiet != "json":
            xctest.report(merged, quiet)
        for x in report["infra_retries"]:
            say("infrastructure retry: shard %d attempt %d on %s: %s" % (x["share"], x["attempt"], name_of(x["device"]), x["infra"]))
        for x in not_run:
            say("shard %d could not run on %s: %s (%d tests not run)" % (x["share"], x["device"], x["why"], len(x["tests"])))
        for i in flaky:
            say("flaky: %s (failed, then passed)" % i)
        say("shards: %s" % os.path.join(out, "shards.json"))
        return exit_status(merged, not_run)
    finally:
        for d in taken:
            provider.release(d)


def exit_status(merged, not_run):
    if not merged or not merged["counts"]["total"]:
        return 2
    if not_run or merged["result"] != "passed":
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
