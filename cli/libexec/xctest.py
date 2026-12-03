#!/usr/bin/env python3
"""x86Sim: run XCTest / XCUITest bundles on a phone, as `xcodebuild test-without-building` does in a Mac's simulator
(x86sim test). Three kinds of test targets, as Xcode runs them:

  logic    a test bundle without a host app: the xctest tool (Xcode's <Platform>.platform/Developer/Library/Xcode/
           Agents/xctest, else the runtime's /Developer/usr/bin/xctest) loads it, run in the device as simctl spawn
  hosted   a unit test bundle inside its app (PlugIns/X.xctest): the app is installed and launched with
           libXCTestBundleInject.dylib inserted, which loads the bundle and runs it in the app's process
  ui       an XCUITest runner (<Name>UITests-Runner.app) and the app it tests: both installed, the runner launched; its
           XCUIApplication launches and drives the app through testmanagerd (the phone's `xctest` feature)

Each process gets an .xctestconfiguration (an NSKeyedArchiver XCTestConfiguration, written here as Xcode does) through
XCTestConfigurationFilePath, without an IDE session: XCTest then runs the selected tests and prints its usual log
(Test Suite / Test Case lines, "file:line: error: -[Class test] : message"), which is parsed into per-test results.

Inputs: an .xctestrun (what `xcodebuild build-for-testing` writes next to the products; FormatVersion 1 or 2),
explicit bundles (--app / --test-bundle / --ui-test-runner), or a Swift package (--spm DIR: swift build --build-tests
for the simulator, then its logic bundle). XCTest's own frameworks are Xcode's, not the runtime's: --platform DIR,
$X86SIM_XCTEST_PLATFORMS, sdks/<Platform>.platform, or the xtool SDK from `x86sim dev setup` (an Xcode .xip).
Results: per-test lines while it runs, a summary as xcodebuild prints it, results.json and junit.xml in the output dir,
and the tests' XCTest attachments (screenshots, strings, data; libsimshim saves them) in attachments/<Class>.<test>/,
listed per test in results.json (deleteOnSuccess ones of passed tests are dropped, as Xcode does), each with the
activity it was added in, and XCTest's activity tree per test ("activities", libsimshim's); with --coverage,
code coverage in coverage/ (LLVM_PROFILE_FILE as Xcode sets it, llvm-profdata + llvm-cov for xccov's report);
exit status 0 when no test failed (passed, skipped or an expected failure: XCTExpectFailure, withKnownIssue), 1
when one failed, 2 when nothing could run.
"""
import atexit, fcntl
import base64, glob, hashlib, tempfile
import json, os, plistlib, random, re, shutil, signal, struct, subprocess, sys, threading, time, urllib.parse, uuid
import xml.etree.ElementTree as ET
from plistlib import UID

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "lib"))
import x86config  # noqa: E402

USAGE = """usage: x86sim [--phone NAME] test [options]
       x86sim test fetch-platform [ios|tvos|watchos|xros] [--platform DIR]   (copy XCTest's platform files into sdks/)

What to run (one of):
  --xctestrun FILE        an .xctestrun from `xcodebuild build-for-testing` (products next to it, as Xcode's
                          __TESTROOT__; --products DIR if they were moved)
  --app A.app [--test-bundle B.xctest]
                          unit tests hosted in A (default: every bundle in A/PlugIns)
  --test-bundle B.xctest  logic tests (no host app), run by the xctest tool
  --ui-test-runner R.app --app A.app
                          UI tests: R's PlugIns/*.xctest drive A (needs the device's xctest feature)
  --spm DIR               a Swift package: swift build --build-tests for the phone's simulator, then its tests
                          (--build-only: the build alone, as xcodebuild build-for-testing)
Options:
  --only-testing T, --skip-testing T
                          Target[/Class[/test]] or Class[/test] (repeatable), as xcodebuild -only-testing:
  --target NAME           only this test target of the .xctestrun (repeatable)
  --platform DIR          a dir holding <Platform>.platform (Xcode's Contents/Developer/Platforms)
  --out DIR               logs, results.json, junit.xml (default $X86SIM_SCRATCH/xctest/<phone>-<time>)
  --result-bundle B.xcresult
                          also write an Xcode result bundle (what xcodebuild -resultBundlePath writes; xcresulttool,
                          xccov and CI tools read it): results, failures, attachments, coverage with --coverage
  --result-stream FILE    with --result-bundle: also its result stream (what xcodebuild -resultStreamPath writes,
                          one event per line), written when the run ends
  --xcodebuild ACTION     end as xcodebuild ACTION (test / test-without-building) does: its closing lines (the
                          result bundle, "Failing tests:" as it names them, ** TEST [EXECUTE ]SUCCEEDED / FAILED **)
  --also-on PHONE         run the same tests on another device too (repeatable: xcodebuild test with several
                          -destination); the devices test at the same time, as xcodebuild's destinations; one result
                          bundle with an action per device
  --record-baselines      set the performance tests' baselines from this run (Xcode's "Set Baseline"): each
                          metric's average into the project's xcshareddata/xcbaselines, for this machine and device
                          (the next build copies them into the test bundle; later runs compare with them)
  --baselines-project P.xcodeproj
                          the project for --record-baselines (default: the .xctestrun's source root and container)
  --parallel-testing[=YES|NO], --parallel-workers N
                          split each target's classes over N worker processes (xcodebuild -parallel-testing-enabled,
                          -parallel-testing-worker-count; default 2; the .xctestrun's ParallelizationEnabled turns it
                          on): logic tests run at once, tests hosted in an app and UI tests the others on clones
  --collect-test-diagnostics on-failure|never
                          on a failure (the default) the result bundle's diagnostics also have the device's logs and
                          the host's version (simctl_diagnostics, as xcodebuild -collect-test-diagnostics); never: not
  --enumerate-tests       list the tests the run would run instead of running them (xcodebuild -enumerate-tests):
                          every test of each selected target, the others "(disabled)"; with
                          --enumeration-style flat|hierarchical, --enumeration-format text|json,
                          --enumeration-output PATH (- : standard output, the default)
  --parallel-clones-only  parallel workers of hosted and UI tests all on clones, as Xcode (the device runs none;
                          default: the first on the device, which saves a boot)
  --test-language L, --test-region R
                          run the tests in language L / region R (xcodebuild -testLanguage / -testRegion with a
                          scheme): the test process gets -AppleLanguages (L), -AppleTextDirection, -AppleLocale
  --serial-destinations   one device after another (xcodebuild -disable-concurrent-destination-testing)
  --max-concurrent-destinations N
                          at most N at once (default 4: xcodebuild -maximum-concurrent-test-simulator-destinations)
  --only-test-configuration NAME, --skip-test-configuration NAME
                          a test plan's configurations to run / leave out (an .xctestrun of a test plan holds
                          one set of targets per configuration; each runs)
  --test-iterations N     run each test N times (xcodebuild -test-iterations; with the two below, their maximum)
  --retry-tests-on-failure
                          run a failed test again, up to 3 times (or --test-iterations): it passes when a run passes
  --run-tests-until-failure
                          run each test until it fails, up to 100 times (or --test-iterations)
  --test-repetition-relaunch
                          each repetition a new test process (xcodebuild -test-repetition-relaunch-enabled YES)
  --test-timeouts-enabled YES|NO, --default-test-execution-time-allowance S, --maximum-test-execution-time-allowance S
                          XCTest's per-test time limits (xcodebuild's options of those names)
  --built                 the products were built for this run (xcodebuild test, not test-without-building): the
                          result bundle's build action succeeded instead of "not requested"
  --build-log FILE        the same, with the build's log and issues (the xcodebuild stand-in's build-log.json); a
                          failed build runs nothing and writes the result bundle Xcode writes then (testing cancelled)
  --json FILE, --junit FILE
                          also write the JSON summary / JUnit XML there ("-": JSON to stdout, nothing else printed)
  --timeout S             per test target (default 1800, or $X86SIM_TEST_TIMEOUT); a test process that prints nothing
                          for $X86SIM_TEST_START_SILENCE s (300) after its launch is ended at once
  --no-screen-recording   UI tests: no screen recording of each test (by default, as Xcode: a failed test keeps one,
                          attachments/<Class>.<test>/Screen_Recording.mp4)
  --shards N | --shard-on PHONE [--shard-by class|target] [--shard-recover N] [--shard-rerun-failed N]
                          x86Sim's own (xcshard.py): the run spread over N pool devices (or the running devices
                          named), whole classes per device, run at once, one merged result (results.json, junit.xml,
                          --result-bundle) and shards.json; --shard-recover: a share whose device died or hung runs
                          again on a fresh device (an infrastructure retry, reported as one); --shard-rerun-failed:
                          failed tests run again, those that pass are reported flaky. Exit 0 / 1 (a test failed or
                          a share could not run) / 2 (nothing ran). `x86sim test --shards 1 --help` for the rest
  --capture-on-failure DIR
                          x86Sim's own (Xcode has none; nothing of it goes into the result bundle or results.json):
                          keep the device's last 12 s of screen while the tests run, and for each failed XCTest test
                          write DIR/<Class>.<test>/: screen.png, video.mp4, ax.txt (accessibility snapshot), app.log
                          (crash report, os_log), state.json, test.log, summary.md, index.html; DIR/index.html lists them
  --coverage              collect code coverage, as xcodebuild -enableCodeCoverage YES: the test processes (and the
                          app a UI test drives) write LLVM profiles; merged into coverage/Coverage.profdata, reported
                          per product and file (coverage/report.txt, coverage.json, lcov.info; "coverage" in
                          results.json). The products must be built with coverage (CLANG_COVERAGE_MAPPING=YES)
  --verbose               everything the test processes print (default: XCTest's own lines)
  --quiet                 only the summary
"""

DV = x86config.get("X86SIM_DVIEW")
ROOT = x86config.ROOT
PLATFORMS = {"ios": "iPhoneSimulator", "tvos": "AppleTVSimulator", "watchos": "WatchSimulator", "xros": "XRSimulator"}
TRIPLES = {"ios": "arm64-apple-ios-simulator", "tvos": "arm64-apple-tvos-simulator",
           "watchos": "arm64-apple-watchos-simulator", "xros": "arm64-apple-xros-simulator"}


def die(msg, code=2):
    print("x86sim test: " + msg, file=sys.stderr)
    sys.exit(code)


# a saved attachment payload's extension by its type (libsimshim's xct_ext(): the same files either way)
PAYLOAD_EXT = {"public.png": "png", "public.jpeg": "jpg", "public.heic": "heic", "public.tiff": "tiff",
               "public.plain-text": "txt", "public.utf8-plain-text": "txt", "public.json": "json",
               "com.apple.property-list": "plist", "public.xml": "xml", "public.html": "html", "public.mpeg-4": "mp4",
               "com.apple.quicktime-movie": "mov", "public.zip-archive": "zip", "com.pkware.zip-archive": "zip",
               "public.data": "bin"}


class IdeLaunches(threading.Thread):
    """IDE mode, UI tests: the apps XCUIApplication has the IDE launch and terminate (host/ideagent's requests, as
    Xcode gets them: _XCT_launchProcessWithPath:bundleID:arguments:environmentVariables:, _XCT_terminateProcess:,
    _XCT_openURL:processPath:bundleID:arguments:environmentVariables: for XCUIApplication.open(_:)), launched as the
    device's own launch request does them (CoreSimulatorBridge, as simctl launch / openurl). A request
    <dir>/<kind>-<n>.json, its answer <dir>/<kind>-<n>.done: the app's pid (the launch's token), 0 if it failed."""

    def __init__(self, simctl, ldir, data, log):
        super().__init__(daemon=True)
        self.simctl, self.dir, self.data, self.log = simctl, ldir, data, log
        self.stop = threading.Event()
        self.apps = {}   # token (pid) -> bundle id
        self.launches = []   # {"bid", "pid", "args", "env", "time"} for the result bundle

    def run(self):
        done = set()
        while not self.stop.is_set():
            try:
                names = sorted(n for n in os.listdir(self.dir) if n.endswith(".json") and n not in done)
            except OSError:
                names = []
            for n in names:
                done.add(n)
                base = os.path.join(self.dir, n[:-len(".json")])
                try:
                    req = json.load(open(base + ".json"))
                except (OSError, ValueError):
                    req = {}
                try:
                    ans = (self.launch(req, base) if n.startswith("launch-") else
                           self.open_url(req, base) if n.startswith("openurl-") else self.terminate(req))
                except (RuntimeError, OSError, SystemExit) as e:
                    self.note("%s: %s" % (n, e))
                    ans = 0
                with open(base + ".done.tmp", "w") as f:
                    f.write(str(ans))
                os.replace(base + ".done.tmp", base + ".done")
            self.stop.wait(0.1)

    def note(self, s):
        with open(self.log, "a") as f:
            f.write(s + "\n")

    def launch(self, req, base, url=None):
        bid = req.get("bundleID")
        args = [str(a) for a in req.get("arguments") or []]
        env = {str(k): str(v) for k, v in (req.get("environment") or {}).items()}
        t0 = time.time()
        out = os.path.relpath(base + ".out", self.data)
        r = self.simctl.request("launch", timeout=50, bundle=bid, env=env, args=args, stdout=out, stderr=out,
                                **({"url": url} if url else {"terminate": True}))
        pid = int(r.get("pid") or 0) if r.get("ok") else 0
        self.note("launch %s%s: %s" % (bid, " with " + url if url else "", r))
        if pid > 0:
            self.apps[pid] = bid
            self.launches.append({"bid": bid, "pid": pid, "args": args, "env": env, "time": t0})
        return pid

    def open_url(self, req, base):
        """XCUIApplication.open(_:) on an app the IDE manages: as Xcode 27.2 does it, the app is launched again (a
        running copy ended first: its pid changes, tests/apps/OpenURL/mac.sh) with the request's arguments and
        environment and the URL in the launch (CoreSimulatorBridge's payload_url, as Xcode's DTDeviceServices passes
        it). The URL opened after a launch instead (open_url), tvOS asks first ("Open in ...?") and watchOS refuses it
        (LaunchServices error 115). The running copy is ended on its own first: with terminate_running_process in the
        same launch, tvOS's copy came up in the background. The answer is its pid, the launch's token."""
        bid, url = req.get("bundleID"), req.get("url")
        if not bid or not url:
            raise RuntimeError("openurl: no bundle id or URL")
        r = self.simctl.request("terminate", timeout=30, bundle=bid)   # (none running: "found nothing to terminate")
        if r.get("ok"):
            self.note("terminate %s: %s" % (bid, r))
        return self.launch(req, base, url=url)

    def terminate(self, req):
        tok = req.get("token")
        bid = self.apps.get(int(tok)) if isinstance(tok, (int, float)) else None
        if not bid:
            return 0
        r = self.simctl.request("terminate", timeout=30, bundle=bid)
        self.note("terminate %s: %s" % (bid, r))
        return 1 if r.get("ok") else 0


class Unmarked:
    """A test process's output without XCTest's IDE marks: in an IDE session XCTest prints XCTestOutputBarrier around
    its lines for the IDE to order output and events; Xcode takes them out, its console and the result bundle have none"""
    MARK = b"XCTestOutputBarrier"

    def __init__(self, f):
        self.f, self.keep = f, b""

    def write(self, b):
        d = (self.keep + b).replace(self.MARK, b"")
        k = next((n for n in range(min(len(self.MARK) - 1, len(d)), 0, -1) if self.MARK.startswith(d[-n:])), 0)
        self.keep = d[len(d) - k:] if k else b""
        self.f.write(d[:len(d) - k])

    def finish(self):
        self.f.write(self.keep)
        self.keep = b""


def dv(p):
    """A Linux path as processes in the device see it."""
    return DV + os.path.realpath(p)


def undv(p):
    return p[len(DV):] if p.startswith(DV + "/") else p


# ---------------------------------------------------------------------------------------------------------------------
# XCTestConfiguration, as NSKeyedArchiver writes it (layout of Xcode 27.2's archive: every key XCTestConfiguration's
# initWithCoder: reads, the nested policy objects with their defaults)

class Obj:
    def __init__(self, classes, fields):
        self.classes, self.fields = classes, fields


class URL:
    def __init__(self, path):
        self.path = path


class Num(int):
    """An NSNumber archived as an object (encodeObject:), not inline"""


class MutableDict(dict):
    """An NSMutableDictionary (XCTest's aggregateStatisticsBeforeCrash is one)"""


class NSUUID:
    def __init__(self, u):
        self.u = u


def archive(root):
    objs = ["$null"]
    classes = {}

    def cls(chain):
        k = tuple(chain)
        if k not in classes:
            objs.append({"$classes": list(chain), "$classname": chain[0]})
            classes[k] = UID(len(objs) - 1)
        return classes[k]

    def enc(v):
        if v is None:
            return UID(0)
        if isinstance(v, (bool, int, float)) and not isinstance(v, Num):
            return v
        return obj(v)

    def item(v):
        """a collection's member: always an object (an NSNumber for a number), never a value inline"""
        if isinstance(v, (bool, int, float)) and not isinstance(v, Num):
            objs.append(v)
            return UID(len(objs) - 1)
        return enc(v)

    def obj(v):
        i = len(objs)
        objs.append(None)
        if isinstance(v, (str, Num)):
            objs[i] = int(v) if isinstance(v, Num) else v
        elif isinstance(v, URL):
            u = v.path if "://" in v.path else "file://" + v.path
            objs[i] = {"NS.base": UID(0), "NS.relative": enc(u), "$class": cls(["NSURL", "NSObject"])}
        elif isinstance(v, NSUUID):
            objs[i] = {"NS.uuidbytes": uuid.UUID(v.u).bytes, "$class": cls(["NSUUID", "NSObject"])}
        elif isinstance(v, (list, tuple)):
            objs[i] = {"NS.objects": [item(x) for x in v], "$class": cls(["NSArray", "NSObject"])}
        elif isinstance(v, (set, frozenset)):
            objs[i] = {"NS.objects": [item(x) for x in sorted(v)], "$class": cls(["NSSet", "NSObject"])}
        elif isinstance(v, dict):
            ks = list(v)
            objs[i] = {"NS.keys": [item(k) for k in ks], "NS.objects": [item(v[k]) for k in ks],
                       "$class": cls(["NSMutableDictionary", "NSDictionary", "NSObject"] if isinstance(v, MutableDict)
                                     else ["NSDictionary", "NSObject"])}
        elif isinstance(v, Obj):
            d = {k: (x if isinstance(x, bool) else enc(x)) for k, x in v.fields.items()}
            d["$class"] = cls(v.classes)
            objs[i] = d
        else:
            raise TypeError(type(v))
        return UID(i)

    top = enc(root)
    return plistlib.dumps({"$archiver": "NSKeyedArchiver", "$objects": objs, "$top": {"root": top}, "$version": 100000},
                          fmt=plistlib.FMT_BINARY)


def test_identifiers(s, skip=False):
    """The identifiers Xcode 27.2 puts in an XCTestConfiguration for an -only-testing / -skip-testing string (read
    from the configuration it hands a test process): XCTest's ("Class": o 3; "Class/method": o 2, "Class/method()":
    o 6, a skip list both) and Swift Testing's (-[XCTTestIdentifier initWithSwiftTestingStringRepresentation:]: the
    components as written, o 0 for a test, 5 for one with labelled arguments "f(x:)", 1 for a suite; "Class" also
    gets o 0). The bits: 1 container (oc), 2 XCTest method (ocm, with argument IDs), 4 Swift (os)."""
    parts = [p for p in s.split("/") if p]
    if not parts:
        return []

    def ident(c, o):
        d = {"a": [] if o & 3 == 2 else None, "c": c, "o": o}
        d.update({k: True for k, bit in (("oc", 1), ("ocm", 2), ("os", 4)) if o & bit})
        return Obj(["XCTTestIdentifier", "NSObject"], d)

    last = parts[-1]
    out = []
    if len(parts) == 1 and not last.endswith(")"):
        out.append(ident(parts, 3))
    elif len(parts) == 2:
        c = [parts[0], re.sub(r"\(.*\)$", "", last)]
        swift = last.endswith(")")
        out += [ident(c, 6)] if swift and not skip else [ident(c, 2)] + ([ident(c, 6)] if skip else [])
    out.append(ident(parts, 5 if last.endswith(":)") else 0 if last.endswith(")") else 1))
    if len(parts) == 1 and not last.endswith(")"):
        out.append(ident(parts, 0))
    return out


def url_part(s):
    return urllib.parse.quote(s, safe="()-._~!$&'*+,;=:@")


def rel_bundle(bundle):
    """testBundleRelativePath: a hosted bundle's path in its host app (PlugIns/<name>.xctest), None for a logic test's"""
    m = re.search(r"\.app/(PlugIns/[^/]+\.xctest)/?$", bundle)
    return m.group(1) if m else None


def identifier_set(ids, skip=False):
    return Obj(["XCTTestIdentifierSet", "NSObject"], {"identifiers": [i for x in ids for i in test_identifiers(x, skip)]})


# Swift Testing's Interop.Mode, as an .xctestrun names it (TestInteropMode). Xcode 27.2 writes "complete" in a
# FormatVersion 1 .xctestrun and no key in a test plan's (v2); the configuration it sends then has "limited" (read on
# the Mac from XCTestConfiguration.activeTestConfiguration: XCTestDemo complete, Probe's plan limited)
INTEROP_MODES = {"none": 0, "limited": 1, "complete": 2, "strict": 3}

# Xcode 27.2's capabilities as an IDE (a runner it started: XCTestDriver.sharedTestDriver.ideSession.IDECapabilities;
# the configuration it sends carries them as IDECapabilities). host/ideagent offers the same to testmanagerd.
XCODE_IDE_CAPABILITIES = {
    "XCTIssue capability": 1, "delayed attachment transfer": 1, "expected failure test capability": 1,
    "in-process test parallelization capability": 1, "lazy test case snapshots": 1,
    "monitoring crash reports for additional processes": 1, "request diagnostics for specific devices": 1,
    "request spindump capability": 1, "runner plan": 1, "skipped suite capability": 1, "skipped test capability": 1,
    "sync crash reporter capability": 1, "test case run configurations": 1, "test iterations": 3,
    "test timeout capability": 1, "traits": 1, "ubiquitous test identifiers": 1, "unified issue recorded": 1}


# lines x86Sim's own pieces print in a test process's output (libsimshim, the translator, dyld_sim's note)
X86SIM_LINE = re.compile(r"^(simshim: |arm64host: |a64: |DYLD_SHARED_REGION=avoid not supported for simulator$)")


# an .xctestrun's SystemAttachmentLifetime / UserAttachmentLifetime as XCTestConfiguration has them (XCTAttachmentLifetime)
LIFETIMES = {"keepAlways": 0, "deleteOnSuccess": 1, "keepNever": 2}


# XCTRepetitionMode as Xcode 27.2 sets it (XCTestConfiguration.repetitionPolicy), and its name in a result bundle
REPETITION = {"until": (1, 100, "RunUntilFailure"), "retry": (2, 3, "RunRetryOnFailure"), "fixed": (3, 1, "FixedIterations")}


# ---- performance baselines (Xcode's xcbaselines: Swift Build copies <project>/xcshareddata/xcbaselines/<target>.xcbaseline
# into the test bundle as xcbaselines/; a run destination is a machine and a device; Xcode matches them exactly)

def host_record():
    """This machine as a baseline's localComputer (Xcode's keys; Linux's facts: /proc/cpuinfo, the DMI product)"""
    kind, cores, packages, physical = "", os.cpu_count() or 1, set(), None
    try:
        for ln in open("/proc/cpuinfo"):
            k, _, v = ln.partition(":")
            k, v = k.strip(), v.strip()
            if k == "model name" and not kind:
                kind = v
            elif k == "physical id":
                packages.add(v)
            elif k == "cpu cores" and physical is None:
                physical = int(v) if v.isdigit() else None
    except OSError:
        pass
    try:
        model = open("/sys/devices/virtual/dmi/id/product_name").read().strip()
    except OSError:
        model = ""
    n = max(1, len(packages))
    return {"busSpeedInMHz": 0, "cpuCount": n, "cpuKind": kind or platform_machine(), "cpuSpeedInMHz": 0,
            "logicalCPUCoresPerPackage": cores // n, "modelCode": model or "Linux",
            "physicalCPUCoresPerPackage": physical or cores // n, "platformIdentifier": "com.x86sim.platform.linux"}


def platform_machine():
    import platform
    return platform.machine()


def baseline_destination(device_code, platform_id):
    return {"localComputer": host_record(), "targetArchitecture": "arm64",
            "targetDevice": {"modelCode": device_code, "platformIdentifier": platform_id}}


def baseline_for(bundle, device_code, platform_id):
    """(relative path, the destination's UUID) of the bundle's baseline for this machine and device, None without one"""
    try:
        with open(os.path.join(bundle, "xcbaselines", "Info.plist"), "rb") as f:
            info = plistlib.load(f)
    except (OSError, ValueError, plistlib.InvalidFileException):
        return None
    want = baseline_destination(device_code, platform_id)
    for u, d in (info.get("runDestinationsByUUID") or {}).items():
        if d == want and os.path.isfile(os.path.join(bundle, "xcbaselines", u + ".plist")):
            return "xcbaselines/%s.plist" % u
    return None


def record_baselines(project, target, tests, device_code, platform_id):
    """Xcode's "Set Baseline" for a target's performance tests: each metric's average into
    <project>/xcshareddata/xcbaselines/<target GUID>.xcbaseline, for this machine and device. Returns the folder."""
    try:
        pbx = open(os.path.join(project, "project.pbxproj"), errors="replace").read()
    except OSError:
        return None
    guid = None   # the target's id: its PBXNativeTarget block names it
    for m in re.finditer(r"([0-9A-Fa-f]{24}) (?:/\*[^*]*\*/ )?= \{\s*isa = PBXNativeTarget;(.*?)\n\s*\};", pbx, re.S):
        if re.search(r'\bname = "?%s"?;' % re.escape(target), m.group(2)):
            guid = m.group(1)
            break
    if not guid:
        return None
    d = os.path.join(project, "xcshareddata", "xcbaselines", guid + ".xcbaseline")
    os.makedirs(d, exist_ok=True)
    try:
        with open(os.path.join(d, "Info.plist"), "rb") as f:
            info = plistlib.load(f)
    except (OSError, ValueError, plistlib.InvalidFileException):
        info = {}
    dests = info.setdefault("runDestinationsByUUID", {})
    want = baseline_destination(device_code, platform_id)
    u = next((k for k, v in dests.items() if v == want), None)
    if u is None:
        u = str(uuid.uuid5(uuid.NAMESPACE_URL, "x86sim-baseline:" + json.dumps(want, sort_keys=True))).upper()
        dests[u] = want
    with open(os.path.join(d, "Info.plist"), "wb") as f:
        plistlib.dump(info, f)
    bp = os.path.join(d, u + ".plist")
    try:
        with open(bp, "rb") as f:
            base = plistlib.load(f)
    except (OSError, ValueError, plistlib.InvalidFileException):
        base = {}
    classes = base.setdefault("classNames", {})
    for t in tests:
        for mt in t.get("metrics") or []:
            vals = [float(v) for v in mt.get("values") or []]
            if not vals:
                continue
            name = t["name"] if t["name"].endswith(")") else t["name"] + "()"
            classes.setdefault(t["class"].split(".")[-1], {}).setdefault(name, {})[mt["id"]] = {
                "baselineAverage": round(sum(vals) / len(vals), 6), "baselineIntegrationDisplayName": "Local Baseline"}
    with open(bp, "wb") as f:
        plistlib.dump(base, f)
    return d


def repetition(a, t=None):
    """(XCTRepetitionMode, XCTMaximumIterations, result bundle name) of x86sim test's options, else of the target's
    test plan configuration (the .xctestrun's TestRepetitionPolicy, as Xcode), None for one run each"""
    kind = "until" if a.get("until_failure") else "retry" if a.get("retry") else "fixed" if a.get("iterations") else None
    if not kind:
        pol = (t or {}).get("TestRepetitionPolicy") or {}
        kind = {1: "until", 2: "retry", 3: "fixed"}.get(pol.get("XCTRepetitionMode"))
        if not kind:
            return None
        return REPETITION[kind][0], int(pol.get("XCTMaximumIterations") or REPETITION[kind][1]), REPETITION[kind][2]
    mode, default, name = REPETITION[kind]
    return mode, a.get("iterations") or default, name


def repetition_mode(a, t=None):
    r = repetition(a, t)
    return r[2] if r else None


def tag_selection(tags):
    """XCTTagSelection of Swift Testing tag names (Xcode 27.2's: mode 1, XCTest's tests not included)"""
    return Obj(["XCTTagSelection", "NSObject"], {
        "XCTTagSelectionIncludeXCTests": False, "XCTTagSelectionMode": 1,
        "XCTTagSelectionTagSet": {Obj(["XCTTag", "NSObject"], {"XCTTagSourceCodeRepresentation": str(x)}) for x in tags or []}})


def xcode_app_env(products, scheme, coverage=False):
    """the environment Xcode 27.2 launches a UI test's app with (its action log's "Launching <app>"): the products
    for dyld, the runtime's Main Thread Checker and RPAC, logging and diagnostics settings. Coverage: x86sim test's own
    LLVM_PROFILE_FILE comes after (profile_env)"""
    return {"__XPC_DYLD_FRAMEWORK_PATH": products, "CA_ASSERT_MAIN_THREAD_TRANSACTIONS": "0",
            "__XCODE_BUILT_PRODUCTS_DIR_PATHS": products, "__XPC_DYLD_LIBRARY_PATH": products,
            "LLVM_PROFILE_FILE": "/dev/null", "CA_DEBUG_TRANSACTIONS": "0", "DYLD_FRAMEWORK_PATH": products,
            "DYLD_INSERT_LIBRARIES": "/usr/lib/libMainThreadChecker.dylib:/usr/lib/libRPAC.dylib:/usr/lib/libRPAC.dylib",
            "XCODE_SCHEME_NAME": scheme or "", "PERFC_SUPPRESS_SYSTEM_REPORTS": "1", "DYLD_LIBRARY_PATH": products,
            "NSUnbufferedIO": "YES", "SWIFT_BACKTRACE": "enable=no", "OS_ACTIVITY_DT_MODE": "YES",
            "APP_DISTRIBUTOR_ID_OVERRIDE": "com.apple.AppStore", "PERFC_RESET_INSERT_LIBRARIES": "1",
            "__XPC_LLVM_PROFILE_FILE": "/dev/null", "TERM": "dumb", "PERFC_ENABLE_PROFILE_MODE": "1",
            "OS_ACTIVITY_MODE": "info", "PERFC_ENABLE_EXTENDED_DIAGNOSTIC_FORMAT": "1", "IDE_CHOSEN_LOGGING_METHOD": "1"}


def configuration(bundle, module, target_path=None, target_bid=None, target_args=(), target_env=None, ui=False,
                  only=None, skip=(), interop=2, t=None, scheme=None, opts=None, baseline=None, ide=False, driven=False):
    """The XCTestConfiguration Xcode 27.2 hands a test process in `xcodebuild test-without-building` (read on the Mac
    from XCTestConfiguration.activeTestConfiguration), less what only its IDE session has (reportResultsToIDE,
    sessionIdentifier, IDECapabilities, testApplicationDependencies). t: the .xctestrun target (attachment
    lifetimes); scheme: Runner.scheme_info() (the project's name and the scheme's products: crash report emphasis,
    symbolication, the apps' bundle infos), None for none. ide: for an IDE session (X86SIM_XCTEST_IDE, host/ideagent):
    what Xcode's has too (results to the IDE, its capabilities, the scheme's apps). driven: a parallel worker's, whose
    tests the IDE hands out a group at a time (testsDrivenByIDE; host/ideagent's queue)."""
    t, scheme, opts = t or {}, scheme or {}, opts or {}
    rep = repetition(opts, t)
    to_run = identifier_set(only) if only is not None else None   # ([]: none)
    sel = Obj(["XCTTestSelection", "NSObject"], {
        "IdentifiersToRun": to_run, "IdentifiersToSkip": identifier_set(skip, skip=True),
        # a test plan target's Swift Testing tags (selectedTags / skippedTags: the .xctestrun's OnlyTestingTags /
        # SkipTestingTags), as Xcode 27.2 hands them over: XCTTag objects by their source name, XCTest's own tests
        # not included (with tags to run, XCTest bypasses its tests, as on Apple's simulator)
        "TagsToRun": tag_selection((t.get("OnlyTestingTags") or {}).get("Tags")) if t.get("OnlyTestingTags") else None,
        "TagsToSkip": tag_selection((t.get("SkipTestingTags") or {}).get("Tags") or [])})
    f = {
        "ApplicationBundleInfos": scheme.get("bundle_infos") if ui else None,
        "EnablePerformanceTestsDiagnostics": None,
        "IDECapabilities": Obj(["XCTCapabilities", "NSObject"], {"capabilities-dictionary": XCODE_IDE_CAPABILITIES})
        if ide else None,
        "IsMemoryTaggingAddressSanitizerEnabled": False,
        "aggregateStatisticsBeforeCrash": MutableDict(XCSuiteRecordsKey=MutableDict()),
        "applicationCrashDetectionPolicy": Obj(["XCTApplicationCrashDetectionPolicy", "NSObject"],
                                               {"XCTApplicationCrashDetectionSeverity": 2}),
        "automationFrameworkPath": scheme.get("automation"),
        "baseTestsURL": URL("test://com.apple.xcode/%s/%s" % (url_part(scheme["project"]), url_part(module)))
        if scheme.get("project") else None,
        # a performance baseline for this machine and device (baseline_for(): the bundle's xcbaselines), as Xcode's
        # harness hands it to XCTest
        "baselineFileRelativePath": baseline[0] if baseline else None,
        "baselineFileURL": URL(baseline[1]) if baseline else None,
        "bundleIDsForCrashReportEmphasis": scheme.get("bundle_ids"),
        "defaultTestExecutionTimeAllowance":
            Num(opts.get("default_allowance") or t.get("DefaultTestExecutionTimeAllowance") or 600),
        "deferSymbolicationToHarness": False, "disablePerformanceMetrics": False, "emitOSLogs": False, "formatVersion": 2,
        "gatherLocalizableStringsData": False,
        "hangDetectionPolicy": Obj(["XCTHangDetectionPolicy", "NSObject"],
                                   {"detectionEnabled": False, "durationThreshold": 1.0, "severity": 0}),
        "inProcessParallelizationEnabled": True, "initializeForMultiDevice": False, "initializeForUITesting": ui,
        "leaksCheckingMode": 0,
        "maximumTestExecutionTimeAllowance": Num(opts.get("max_allowance") or t["MaximumTestExecutionTimeAllowance"])
        if opts.get("max_allowance") or t.get("MaximumTestExecutionTimeAllowance") else None,
        "multiDevicePlatformVersionMap": None,
        "multiDeviceRemoteRunnerPlatformMap": None, "multiDeviceRequirementsFilePath": None,
        "performanceTestConfiguration": None, "preferredScreenCaptureFormat": 1, "productModuleName": module,
        # a test plan's random order (the .xctestrun's TestExecutionOrdering): XCTest's ordering 1 with a seed of
        # this run's, as Xcode picks one
        "randomExecutionOrderingSeed": Num(opts["_seed"]) if (t or {}).get("TestExecutionOrdering") == "random" else None,
        "repetitionPolicy": Obj(["XCTRepetitionPolicy", "NSObject"],
                                {"XCTMaximumIterations": rep[1] if rep else 1,
                                 "XCTRepeatInNewRunnerProcess": bool(rep and opts.get("relaunch")),
                                 "XCTRepetitionMode": rep[0] if rep else 0}),
        # no IDE session: XCTest reports to its log only (reportResultsToIDE / sessionIdentifier unset)
        "reportActivities": True, "reportResultsToIDE": bool(ide), "resultChannelConfiguration": None,
        "runAsMultiDeviceRemoteRunner": False,
        "runtimeDiagnosticsPolicy": Obj(["XCTRuntimeDiagnosticsPolicy", "NSObject"], {}),
        "sessionIdentifier": None, "shouldExtractMultiDeviceRequirements": False,
        "symbolicationImageNames": scheme.get("image_names"),
        # deleteOnSuccess by default, as Xcode: failure screenshots are kept (#50)
        "systemAttachmentLifetime": LIFETIMES.get(t.get("SystemAttachmentLifetime"), 1),
        "targetApplicationArguments": list(target_args),
        "targetApplicationBundleID": target_bid,
        "targetApplicationEnvironment": dict(target_env or {}) if target_path else None,
        # testApplicationDependencies (Xcode: the scheme's apps by bundle id, their build products) only with an IDE
        # session: with it, XCUIApplication has the IDE launch the app ("Failed to launch ... via Xcode: no connection
        # to Xcode exists" without one)
        "targetApplicationPath": target_path, "testApplicationDependencies": scheme.get("app_deps") if ide else None,
        "testApplicationUserOverrides": None,
        "testBundleRelativePath": rel_bundle(bundle), "testBundleURL": URL(bundle.rstrip("/") + "/"),
        "testExecutionOrdering": 1 if (t or {}).get("TestExecutionOrdering") == "random" else 0,
        "testIdentifiersToRun": to_run, "testInstructionsSet": None,
        "testInteropMode": interop, "testSelection": sel, "testTimeoutsEnabled": bool(opts["timeouts"] if opts.get("timeouts") is not None else t.get("TestTimeoutsEnabled")),
        "testsDrivenByIDE": bool(driven and ide), "testsMustRunOnMainThread": ui, "traceCollectionEnabled_v2": None,
        "treatMissingBaselinesAsFailures": False,
        "userAttachmentLifetime": LIFETIMES.get(t.get("UserAttachmentLifetime"), 1),
    }
    return archive(Obj(["XCTestConfiguration", "NSObject"], f))


# ---------------------------------------------------------------------------------------------------------------------
# The phone and XCTest's frameworks

def device_platform(dev):
    try:
        rt = open(os.path.join(dev, "runtime")).read().strip()
    except OSError:
        rt = "ios"
    return rt.split("-")[0] if rt.split("-")[0] in PLATFORMS else "ios", rt


def runtime_root(rt):
    for p in (os.path.join(ROOT, "runtimes", rt, "RuntimeRoot"), x86config.get("X86SIM_RUNTIME")):
        if os.path.isdir(p):
            return os.path.realpath(p)
    die("no runtime %s in runtimes/" % rt)


def find_platform(name, given):
    """Xcode's <name>.platform (holding Developer/Library/Frameworks/XCTest.framework)."""
    xtool = os.path.expanduser("~/.config/swiftpm/swift-sdks/darwin.artifactbundle/Developer/Platforms")
    cands = [given, os.environ.get("X86SIM_XCTEST_PLATFORMS"), os.path.join(ROOT, "sdks"), xtool]
    for c in filter(None, cands):
        for p in (os.path.join(c, name + ".platform"), c):
            if os.path.isdir(os.path.join(p, "Developer/Library/Frameworks/XCTest.framework")):
                return os.path.realpath(p)
    die("no XCTest frameworks for %s: set up the Darwin SDK from an Xcode .xip on this machine (x86sim dev setup sdk "
        "--xip Xcode.xip: Xcode from developer.apple.com, free Apple ID), or point --platform / X86SIM_XCTEST_PLATFORMS "
        "at a copy of Xcode's Contents/Developer/Platforms" % name)


# the parts of <Platform>.platform/Developer a test process loads
PLATFORM_PARTS = ["Library/Frameworks", "Library/PrivateFrameworks/XCTestCore.framework",
                  "Library/PrivateFrameworks/XCTestSupport.framework",
                  "Library/PrivateFrameworks/XCTAutomationSupport.framework", "usr/lib/libXCTestBundleInject.dylib",
                  "usr/lib/libXCTestSwiftSupport.dylib", "usr/lib/lib_TestingInterop.dylib",
                  "Library/Xcode/Agents/xctest"]


def macho_archs(p):
    try:
        with open(p, "rb") as f:
            m = f.read(4)
    except OSError:
        return False
    return m in (b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca")   # fat (universal)


def thin_platform(src, name):
    """An arm64-only copy of what a test process loads from the platform, in the scratch dir. A universal binary is
    started as x86_64 by Darling's posix_spawn (dyld_sim then refuses it: "not compatible with the loaded process"),
    so the xctest agent and, for consistency, every library are thinned. Remade when the source changes."""
    # ("platforms2": with Xcode's xctest agent; an x86Sim without it keeps "platforms", shared by runs of either
    # version on one machine, which kept replacing each other's copy)
    dst_root = os.path.join(x86config.get("X86SIM_SCRATCH"), "xctest", "platforms2")
    dst = os.path.join(dst_root, name + ".platform")
    # Xcode's xctest agent: the platform's own, else the one `x86sim dev setup sdk --xip` took from Xcode.xip (xcrt.py:
    # the Darwin SDK bundle leaves it out); without either, logic tests run in the runtime's /Developer/usr/bin/xctest
    agent = os.path.join(src, "Developer/Library/Xcode/Agents/xctest")
    if not os.path.isfile(agent):
        import xcrt
        agent = next((xcrt.agent(k) for k, v in xcrt.SIM_PLATFORMS.items() if v == name), None) or agent
    stamp = "%s %s %s\n" % (src, os.stat(os.path.join(src, "Developer/Library/Frameworks/XCTest.framework")).st_mtime,
                             os.stat(agent).st_mtime if os.path.isfile(agent) else "-")
    os.makedirs(dst_root, exist_ok=True)
    # Issue #49: runs on several phones at once share this copy. One builds it under a lock, in a sibling directory
    # renamed into place; the others wait for the lock and use the finished copy (they used to find a half-made one:
    # FileExistsError in copytree). A run still using the previous copy keeps its files until it ends (renamed aside).
    with open(os.path.join(dst_root, ".%s.lock" % name), "w") as lk:
        fcntl.flock(lk, fcntl.LOCK_EX)
        try:
            if open(os.path.join(dst, ".x86sim-stamp")).read() == stamp:
                return dst_root
        except OSError:
            pass
        tmp = "%s.tmp.%d" % (dst, os.getpid())
        shutil.rmtree(tmp, ignore_errors=True)
        lipo = shutil.which("llvm-lipo") or shutil.which("lipo")
        for part in PLATFORM_PARTS:
            s, d = os.path.join(src, "Developer", part), os.path.join(tmp, "Developer", part)
            if part == "Library/Xcode/Agents/xctest":
                s = agent
            if not os.path.exists(s):
                continue
            os.makedirs(os.path.dirname(d), exist_ok=True)
            if os.path.isdir(s):
                shutil.copytree(s, d, symlinks=True)
            else:
                shutil.copy2(s, d)
        for dp, _, fs in os.walk(tmp):
            for f in fs:
                p = os.path.join(dp, f)
                if not os.path.islink(p) and macho_archs(p):
                    if not lipo:
                        shutil.rmtree(tmp, ignore_errors=True)
                        die("llvm-lipo is needed to thin %s (install llvm)" % p)
                    subprocess.run([lipo, "-thin", "arm64", p, "-output", p + ".thin"], check=True)
                    os.replace(p + ".thin", p)
        open(os.path.join(tmp, ".x86sim-stamp"), "w").write(stamp)
        old = "%s.old.%d" % (dst, os.getpid())
        if os.path.lexists(dst):
            os.rename(dst, old)
        os.rename(tmp, dst)
        shutil.rmtree(old, ignore_errors=True)
    return dst_root


def macho_exports(p, cputype=0x0100000C):
    """External symbols a Mach-O (arm64; the slice of a universal one) defines, from its symbol table. None when it is
    not one or has none."""
    try:
        with open(p, "rb") as f:
            d = f.read()
    except OSError:
        return None
    off = 0
    if d[:4] == b"\xca\xfe\xba\xbe":   # universal: its arm64 slice
        n = struct.unpack_from(">I", d, 4)[0]
        off = next((struct.unpack_from(">5I", d, 8 + 20 * i)[2] for i in range(n)
                    if struct.unpack_from(">5I", d, 8 + 20 * i)[0] == cputype), None)
        if off is None:
            return None
    if d[off:off + 4] != b"\xcf\xfa\xed\xfe":
        return None
    ncmds = struct.unpack_from("<I", d, off + 16)[0]
    lc = off + 32
    for _ in range(ncmds):
        cmd, size = struct.unpack_from("<II", d, lc)
        if cmd == 2:   # LC_SYMTAB
            symoff, nsyms, stroff = struct.unpack_from("<III", d, lc + 8)
            out = set()
            for i in range(nsyms):
                strx, typ = struct.unpack_from("<IB", d, off + symoff + 16 * i)
                if typ & 0x01 and typ & 0x0e == 0x0e:   # N_EXT, N_SECT: defined here
                    a = off + stroff + strx
                    out.add(d[a:d.index(b"\0", a)].decode(errors="replace"))
            return out
        lc += size
    return None


def simswt_prebuilt(here, plat, testing, srchash):
    """host/simswt/arm64*/libsimswt.dylib (build/mac-build-arm64-shims.sh simswt; what a release has, issue #114) when it
    was built from these sources and this platform's Testing exports every Testing symbol it imports, else None."""
    d = os.path.join(here, "arm64" + ("" if plat == "ios" else "-" + plat))
    lib = os.path.join(d, "libsimswt.dylib")
    try:
        if open(os.path.join(d, "libsimswt.src")).read().strip() != srchash:
            return None
        need = set(open(os.path.join(d, "libsimswt.imports")).read().split())
    except OSError:
        return None
    have = macho_exports(testing)
    if not os.path.isfile(lib) or have is None or not need <= have:
        return None
    return lib


def simswt(src, plat):
    """libsimswt.dylib (host/simswt) for this platform and its Testing.framework: inserted into the test process, it
    writes Swift Testing's events as JSON lines (each test's suite path, issues with their source locations, skips),
    which the console lines do not tell. The prebuilt one (simswt_prebuilt()) when it fits, else built here on first use
    and kept in the scratch dir. None when neither (no Swift toolchain and a Testing the prebuilt one does not fit):
    Swift Testing's results then come from the console."""
    here = os.path.join(ROOT, "host", "simswt")
    tface = os.path.join(src, "Developer/Library/Frameworks/Testing.framework/Modules/Testing.swiftmodule",
                         TRIPLES[plat] + ".swiftinterface")
    srcs = sorted(p for p in glob.glob(os.path.join(here, "*")) if os.path.isfile(p))
    try:
        sh = hashlib.sha256()
        for p in srcs:
            sh.update(open(p, "rb").read())
        pre = simswt_prebuilt(here, plat, os.path.join(src, "Developer/Library/Frameworks/Testing.framework/Testing"),
                              sh.hexdigest()[:16])
        if pre:
            return pre
        h = hashlib.sha256(plat.encode())
        for p in srcs + [tface]:
            h.update(open(p, "rb").read())
    except OSError:
        return None
    d = os.path.join(x86config.get("X86SIM_SCRATCH"), "xctest", "simswt")
    out = os.path.join(d, "libsimswt-%s-%s.dylib" % (plat, h.hexdigest()[:16]))
    if os.path.exists(out):
        return out
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, ".lock"), "w") as lk:   # several phones' runs at once: one builds
        fcntl.flock(lk, fcntl.LOCK_EX)
        if not os.path.exists(out):
            r = subprocess.run([os.path.join(here, "build.sh"), src, plat, out], capture_output=True, text=True)
            if r.returncode:
                # build.sh's own reason (no SDK / Swift toolchain: its first line) or the compiler's errors
                err = r.stderr.strip().splitlines() or ["?"]
                why = next((l for l in err if l.startswith(("simswt:", "linux-swiftc:")) or "error:" in l), err[-1])
                print("x86sim test: libsimswt not built (Swift Testing's results from its console lines): %s"
                      % why, file=sys.stderr)
                return None
    return out


# ---------------------------------------------------------------------------------------------------------------------
# Test targets

def bundle_id(app):
    try:
        return plistlib.load(open(os.path.join(app, "Info.plist"), "rb"))["CFBundleIdentifier"]
    except (OSError, KeyError, plistlib.InvalidFileException):
        raise RuntimeError("%s: no CFBundleIdentifier in its Info.plist" % app)


def bundle_module(b):
    try:
        info = plistlib.load(open(os.path.join(b, "Info.plist"), "rb"))
        return info.get("CFBundleExecutable") or os.path.splitext(os.path.basename(b))[0]
    except (OSError, plistlib.InvalidFileException):
        return os.path.splitext(os.path.basename(b))[0]


def load_xctestrun(path, products):
    with open(path, "rb") as f:
        d = plistlib.load(f)
    root = os.path.realpath(products or os.path.dirname(os.path.abspath(path)))
    meta = d.get("__xctestrun_metadata__", {})
    if meta.get("FormatVersion", 1) >= 2 or "TestConfigurations" in d:
        targets = []
        for c in d.get("TestConfigurations", []):
            for t in c.get("TestTargets", []):
                t = dict(t)
                t.setdefault("_name", t.get("BlueprintName") or t.get("ProductModuleName"))
                # a test plan's configuration (an .xctestrun without one names its only configuration as it likes:
                # Swift Build's "Debug"; Xcode's run is then "Test Scheme Action")
                t["_config"] = c.get("Name") if d.get("TestPlan") else None
                targets.append(t)
    else:
        targets = [dict(v, _name=k) for k, v in d.items() if not k.startswith("__") and isinstance(v, dict)]
    targets.sort(key=lambda t: t.get("RunOrder", 0))
    container = (meta.get("ContainerInfo") or d.get("ContainerInfo") or {}).get("ContainerName")
    for t in targets:
        t["_container"] = container or t.get("BlueprintProviderName")
    return root, targets


def kind_of(t):
    if t.get("IsUITestBundle") or t.get("UITargetAppPath"):
        return "ui"
    host = t.get("TestHostPath", "")
    if not host or host.endswith("/xctest") or "/Agents/" in host:
        return "logic"
    return "hosted"


def solid(text):
    """text without its blank lines and trailing whitespace (an issue's message as the console's lines give it)"""
    return "\n".join(ln.rstrip() for ln in (text or "").split("\n") if ln.strip())


def explicit_targets(a):
    """Targets in the .xctestrun schema from --app / --test-bundle / --ui-test-runner."""
    ts = []
    if a["runner"]:
        if not a["app"]:
            die("--ui-test-runner needs --app (the app the UI tests drive)")
        r = os.path.realpath(a["runner"])
        for b in sorted(x for x in os.listdir(os.path.join(r, "PlugIns")) if x.endswith(".xctest")) \
                if os.path.isdir(os.path.join(r, "PlugIns")) else []:
            ts.append({"_name": b[:-7], "IsUITestBundle": True, "TestHostPath": r,
                       "TestHostBundleIdentifier": bundle_id(r), "TestBundlePath": "__TESTHOST__/PlugIns/" + b,
                       "UITargetAppPath": os.path.realpath(a["app"]), "ProductModuleName": b[:-7]})
        if not ts:
            die("%s has no PlugIns/*.xctest" % a["runner"])
        return os.path.dirname(r), ts
    if a["app"]:
        app = os.path.realpath(a["app"])
        plugins = os.path.join(app, "PlugIns")
        bundles = [os.path.realpath(b) for b in a["bundles"]]
        if not bundles and os.path.isdir(plugins):
            bundles = [os.path.join(plugins, x) for x in sorted(os.listdir(plugins)) if x.endswith(".xctest")]
        if not bundles:
            die("%s has no PlugIns/*.xctest: give --test-bundle" % a["app"])
        for b in bundles:
            inside = b.startswith(app + "/")
            ts.append({"_name": os.path.basename(b)[:-7], "IsAppHostedTestBundle": True, "TestHostPath": app,
                       "TestHostBundleIdentifier": bundle_id(app),
                       "TestBundlePath": "__TESTHOST__" + b[len(app):] if inside else b,
                       "ProductModuleName": bundle_module(b)})
        return os.path.dirname(app), ts
    pkg, scheme = os.environ.get("X86SIM_XCODEBUILD_PACKAGE"), os.environ.get("X86SIM_XCODEBUILD_SCHEME")
    for b in a["bundles"]:
        b = os.path.realpath(b)
        t = {"_name": os.path.basename(b)[:-7], "TestBundlePath": b, "ProductModuleName": bundle_module(b)}
        if pkg:   # (a package's bundle the xcodebuild stand-in built: the environment Xcode 27.2 gives its scheme's)
            prod = os.path.dirname(b)
            t["EnvironmentVariables"] = dict(XCODE_SCHEME_ENV)
            te = {"DYLD_FRAMEWORK_PATH": "%s:%s/PackageFrameworks" % (prod, prod), "DYLD_LIBRARY_PATH": prod,
                  "PERFC_SUPPRESS_SYSTEM_REPORTS": "1", "__XCODE_BUILT_PRODUCTS_DIR_PATHS": prod,
                  "__XPC_DYLD_FRAMEWORK_PATH": prod, "__XPC_DYLD_LIBRARY_PATH": prod}
            if scheme:   # (a package has no test plan: Xcode names its implicit one after the scheme)
                te["XCODE_SCHEME_NAME"] = te["XCODE_TEST_PLAN_NAME"] = scheme
            t["TestingEnvironmentVariables"] = te
        ts.append(t)
    return os.path.dirname(os.path.realpath(a["bundles"][0])), ts


# the environment Xcode 27.2 puts in every scheme's test targets (an .xctestrun's EnvironmentVariables; the xcodebuild
# stand-in's swiftbuild/xctestrun.py writes the same for projects)
XCODE_SCHEME_ENV = {"APP_DISTRIBUTOR_ID_OVERRIDE": "com.apple.AppStore", "IDE_CHOSEN_LOGGING_METHOD": "1",
                    "OS_ACTIVITY_DT_MODE": "YES", "PERFC_ENABLE_EXTENDED_DIAGNOSTIC_FORMAT": "1",
                    "PERFC_ENABLE_PROFILE_MODE": "1", "PERFC_RESET_INSERT_LIBRARIES": "1",
                    "PERFC_SUPPRESS_SYSTEM_REPORTS": "1", "SQLITE_ENABLE_THREAD_ASSERTIONS": "1", "TERM": "dumb"}


def spm_framework_paths(plat, given):
    """the framework search paths Xcode gives a package's targets: <Platform>.platform/Developer/Library/Frameworks,
    then <SDK>/Developer/Library/Frameworks of the SDK the darwin Swift SDK builds with (its swift-sdk.json)"""
    pdir = find_platform(PLATFORMS[plat], given)
    paths = [os.path.join(pdir, "Developer/Library/Frameworks")]
    sdk = None
    bundle = os.path.dirname(os.path.dirname(os.path.dirname(pdir)))   # <bundle>/Developer/Platforms/X.platform
    try:
        root = json.load(open(os.path.join(bundle, "swift-sdk.json")))["targetTriples"][TRIPLES[plat]]["sdkRootPath"]
        sdk = os.path.join(bundle, root)
    except (OSError, ValueError, KeyError):
        sdks = sorted(glob.glob(os.path.join(pdir, "Developer/SDKs", PLATFORMS[plat] + "*.sdk")), key=len)
        sdk = sdks[-1] if sdks else None   # (the versioned name, iPhoneSimulator27.2.sdk, over the plain link)
    if sdk and os.path.isdir(os.path.join(sdk, "Developer/Library/Frameworks")):
        paths.append(os.path.join(sdk, "Developer/Library/Frameworks"))
    return paths


def spm_targets(a, plat):
    """--spm DIR: build the package's tests for the simulator with the Swift SDK of `x86sim dev setup` (xtool's
    darwin SDK) and run the resulting logic bundle. SwiftPM writes the macOS bundle layout (Contents/MacOS) without an
    Info.plist on Linux: a flat iOS-style copy with one is made next to it."""
    d = os.path.realpath(a["spm"])
    triple = TRIPLES[plat]
    desc = spm_describe(d)
    a["spm_project"] = desc.get("name") or os.path.basename(d)   # the result bundle's project, as Xcode names it
    cmd = ["nice", "swift", "build", "--build-system", "native", "--build-tests", "--swift-sdk", "darwin",
           "--triple", triple, "--package-path", d, "-j", os.environ.get("X86SIM_BUILD_JOBS", "3")]
    # Xcode 27.2 (xcodebuild on a package) gives every target, to the compiler and the linker, the platform's
    # Developer/Library/Frameworks (XCTest, Testing's cross-import overlays such as _Testing_UIKit: the SDK's own
    # Testing.framework names them in Testing.swiftcrossimport, only the platform has them) and then the SDK's
    # Developer/Library/Frameworks (StoreKitTest); SwiftPM on Linux has no xcrun to find them: the same paths here
    for fw in spm_framework_paths(plat, a.get("platform")):
        cmd += ["-Xswiftc", "-F", "-Xswiftc", fw, "-Xlinker", "-F", "-Xlinker", fw]
    if a["coverage"]:
        cmd.append("--enable-code-coverage")
    if plat == "xros":
        # SwiftPM links the test bundle for XCTest's minimum OS, which it can't read here for visionOS and takes as
        # 12.0 (clang: "invalid version number in '--target=arm64-apple-xros12.0-simulator'"): the package's own
        # visionOS version instead, else XCTest's (1.0 in the visionOS 27.2 SDK)
        v = next((p.get("version") for p in desc.get("platforms") or [] if p.get("name") == "visionos"), None) or "1.0"
        cmd += ["-Xswiftc", "-target", "-Xswiftc", "arm64-apple-xros%s-simulator" % v]
    print("x86sim test: " + " ".join(cmd[1:]), file=sys.stderr)
    # SwiftPM's output as it comes (xcodebuild test: on stdout, where Xcode prints its build log), kept for its errors
    shown = sys.stdout if a.get("xcodebuild") == "test" else sys.stderr
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    out_lines = []
    for ln in p.stdout:
        out_lines.append(ln)
        shown.write(ln)
        shown.flush()
    if p.wait():
        if a.get("xcodebuild"):   # Xcode's end of a test whose build failed: its errors, testing cancelled
            issues = []
            for ln in out_lines:
                m = re.match(r"^(/.+?):(\d+):(\d+): error: (.*)$", ln.rstrip())
                if m and not any(i["message"] == m.group(4)[:1].upper() + m.group(4)[1:] and i["file"] == m.group(1)
                                 for i in issues):
                    issues.append({"severity": "error", "file": m.group(1), "line": int(m.group(2)),
                                   "column": int(m.group(3)), "message": m.group(4)[:1].upper() + m.group(4)[1:],
                                   "type": "Swift Compiler Error" if m.group(1).endswith(".swift") else None})
            q = dict(a, quiet=True)
            build_failed(q, {"log": {}, "issues": issues, "project": a["spm_project"], "scheme": a["spm_project"],
                             "container": "workspace"})
            # (Xcode 27.2: the bundle on stdout, the verdict on stderr)
            print("\nTest session results, code coverage, and logs:\n\t%s\n" % (
                os.path.abspath(a["result_bundle"]) if a.get("result_bundle") else a.get("out") or ""), flush=True)
            print("Testing failed:\n" + "".join("\t%s\n" % i["message"] for i in issues or [{"message": "the build failed"}])
                  + "\tTesting cancelled because the build failed.\n\n** TEST FAILED **\n", file=sys.stderr, flush=True)
            sys.exit(1)
        die("swift build --build-tests failed", 1)
    out = subprocess.run(cmd[1:] + ["--show-bin-path"], capture_output=True, text=True).stdout.strip().splitlines()
    bindir = out[-1] if out else os.path.join(d, ".build", triple, "debug")
    found = [os.path.join(bindir, x) for x in sorted(os.listdir(bindir)) if x.endswith(".xctest")]
    if not found:
        die("no .xctest in %s" % bindir)
    # SwiftPM puts every test target in one <Package>PackageTests bundle, Xcode makes a bundle per target: selections
    # name the test target (CalcKitTests/meanOfNothing()), and Swift Testing finds a selected or skipped test only
    # when the configuration's productModuleName is that target's module (it matches "<module>.<test>"), while a run
    # with no run list runs every module's tests in the bundle. So the bundle is linked again once per test target
    # from the objects SwiftPM built (spm_split), and each target runs alone as in Xcode: every test once, each
    # selection and skip matched in its own module. The package bundle's name still selects a lone test target.
    tests = [t for t in desc.get("targets") or [] if t.get("type") == "test" and t.get("c99name")]
    modules = [t["c99name"] for t in tests]
    split = spm_split(bindir, found[0], tests) if modules and len(found) == 1 else None
    if split:
        pkg = os.path.splitext(os.path.basename(found[0]))[0]
        return os.path.dirname(split[0][1]), [{"_name": m, "TestBundlePath": b, "ProductModuleName": m,
                                               "_modules": [pkg] if len(split) == 1 else []} for m, b in split]
    if len(modules) > 1:
        print("x86sim test: %s holds %d test targets and could not be linked per target: it runs as one bundle, "
              "where Swift Testing skips match no test target" % (os.path.basename(found[0]), len(modules)),
              file=sys.stderr)
    a["bundles"] = [ios_layout(b) for b in found]
    root, ts = explicit_targets(a)
    out = []
    for t in ts:
        if len(modules) == 1:
            out.append(dict(t, _name=modules[0], ProductModuleName=modules[0], _modules=[t["_name"]]))
        else:
            out.append(dict(t, _modules=modules))
    return root, out


def link_command(manifest, exe):
    """The arguments of the llbuild manifest's (SwiftPM's <config>.yaml) command whose output is exe, or None"""
    try:
        lines = open(manifest).read().splitlines()
    except OSError:
        return None
    hit = False
    for l in lines:
        s = l.strip()
        if s.startswith('"') and s.endswith(":"):   # the next command
            hit = False
        elif s.startswith("outputs: "):
            try:
                hit = exe in json.loads(s[len("outputs: "):])
            except ValueError:
                hit = False
        elif hit and s.startswith("args: "):
            try:
                return json.loads(s[len("args: "):])
            except ValueError:
                return None
    return None


def split_link_args(args, objects, exe, ast_skip):
    """SwiftPM's link of the package's test bundle, made into the link of one test target's bundle: its own object
    list file (objects), output exe, the rpath one level less deep (the flat iOS layout: <bundle>/<exe>, the products
    two up) and no AST paths of the other test targets' modules"""
    out, i = [], 0
    while i < len(args):
        x = args[i]
        if x == "-o" and i + 1 < len(args):
            out += ["-o", exe]
            i += 2
            continue
        if x.startswith("@") and x.endswith(".LinkFileList"):
            out.append("@" + objects)
        elif x == "@loader_path/../../../":
            out.append("@loader_path/../../")
        elif x == "-add_ast_path" and i + 2 < len(args) and args[i + 1] == "-Xlinker" \
                and os.path.basename(args[i + 2]) in ast_skip and out[-1:] == ["-Xlinker"]:
            out.pop()
            i += 3
            continue
        else:
            out.append(x)
        i += 1
    # Xcode links every test bundle with XCTest and its Swift support (that runs Swift Testing's tests): a target
    # with Swift Testing tests only (no `import XCTest`) otherwise runs no test
    return out + ["-framework", "XCTest", "-lXCTestSwiftSupport"]


def target_objects(objs, bindir, tests, module, pkg):
    """The package bundle's objects (its LinkFileList) without those of the test targets other than module and
    without SwiftPM's own runner.swift of the bundle (<pkg>.build/: its XCTest observer for `swift test`, which
    Xcode's bundles don't have). SwiftPM builds a target's objects in <bindir>/<Target>.build/."""
    def owner(o):
        top = os.path.relpath(o.strip('"'), bindir).split(os.sep)[0]
        if top == pkg + ".build":
            return pkg
        return next((t["c99name"] for t in tests if top in (t["c99name"] + ".build", t.get("name", "") + ".build")), None)
    return [o for o in objs if owner(o) in (None, module)]


def spm_split(bindir, bundle, tests):
    """One bundle per test target, as Xcode builds a package's tests: SwiftPM's link of the package bundle again,
    each time without the other test targets' objects, into <bindir>/x86sim-ios/<Target>.xctest (the flat iOS layout,
    with the package bundle's resources and an Info.plist). [(module, bundle)], or None when SwiftPM's link can't be
    found or a link fails (the package bundle then runs as one target)."""
    name = os.path.splitext(os.path.basename(bundle))[0]
    exe = os.path.join(bundle, "Contents", "MacOS", name)
    manifest = os.path.join(os.path.dirname(os.path.dirname(bindir)), os.path.basename(bindir) + ".yaml")
    args = link_command(manifest, exe)
    lfl = next((x[1:] for x in args or [] if x.startswith("@") and x.endswith(".LinkFileList")), None)
    if not args or not lfl:
        return None
    try:
        objs = [l for l in open(lfl).read().splitlines() if l.strip()]
    except OSError:
        return None
    modules = [t["c99name"] for t in tests]
    shutil.rmtree(os.path.join(bindir, "x86sim-ios"), ignore_errors=True)   # ours only: no stale bundles (coverage)
    out = []
    for m in modules:
        flat = os.path.join(bindir, "x86sim-ios", m + ".xctest")
        shutil.rmtree(flat, ignore_errors=True)
        os.makedirs(flat)
        mine = os.path.join(bindir, "x86sim-ios", m + ".LinkFileList")
        with open(mine, "w") as f:
            f.write("".join(o + "\n" for o in target_objects(objs, bindir, tests, m, name)))
        cmd = split_link_args(args, mine, os.path.join(flat, m), {o + ".swiftmodule" for o in modules if o != m})
        r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if r.returncode:
            print("x86sim test: linking %s alone failed:\n%s" % (m, r.stdout[-2000:]), file=sys.stderr)
            return None
        res = os.path.join(bundle, "Contents", "Resources")
        if os.path.isdir(res):
            for x in os.listdir(res):
                (shutil.copytree if os.path.isdir(os.path.join(res, x)) else shutil.copy2)(os.path.join(res, x),
                                                                                       os.path.join(flat, x))
        plistlib.dump(bundle_info(m, os.path.join(bundle, "Contents", "Info.plist")), open(os.path.join(flat, "Info.plist"), "wb"))
        out.append((m, flat))
    return out


def spm_describe(d):
    """swift package describe of the package in d ({} when it can't say)"""
    r = subprocess.run(["swift", "package", "--package-path", d, "describe", "--type", "json"], capture_output=True,
                       text=True)
    try:
        v = json.loads(r.stdout)
        return v if isinstance(v, dict) else {}
    except ValueError:
        return {}


def ios_layout(b):
    exe_dir = os.path.join(b, "Contents", "MacOS")
    if not os.path.isdir(exe_dir):
        return b
    name = os.path.splitext(os.path.basename(b))[0]
    flat = os.path.join(os.path.dirname(b), "x86sim-ios", os.path.basename(b))
    shutil.rmtree(flat, ignore_errors=True)
    os.makedirs(flat)
    shutil.copy2(os.path.join(exe_dir, name), os.path.join(flat, name))
    res = os.path.join(b, "Contents", "Resources")
    if os.path.isdir(res):
        for x in os.listdir(res):
            (shutil.copytree if os.path.isdir(os.path.join(res, x)) else shutil.copy2)(os.path.join(res, x), os.path.join(flat, x))
    plistlib.dump(bundle_info(name, os.path.join(b, "Contents", "Info.plist")), open(os.path.join(flat, "Info.plist"), "wb"))
    return flat


def bundle_info(name, old):
    """The Info.plist of a flat test bundle whose executable is name (SwiftPM writes none on Linux; old: its own)"""
    info = {"CFBundleExecutable": name, "CFBundleIdentifier": "x86sim.spm." + re.sub(r"[^A-Za-z0-9.-]", "-", name),
            "CFBundleName": name, "CFBundlePackageType": "BNDL", "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundleVersion": "1", "CFBundleShortVersionString": "1.0", "CFBundleSupportedPlatforms": ["iPhoneSimulator"]}
    if os.path.exists(old):
        info.update(plistlib.load(open(old, "rb")))
        info["CFBundleExecutable"] = name
    return info


def selection(t, only, skip, names, strict=False):
    """(identifiers to run, identifiers to skip) of a target from -only-testing / -skip-testing (Target, Target/Class,
    Target/Class/test, Target/Suite/test(), or Class[/test] for every target) and the .xctestrun's own lists; None:
    the target is left out. An empty run list means every test. A Swift package's bundle also answers to the names
    of the test targets it holds (_modules). strict (xcodebuild's): the first part is always a target, so a
    -skip-testing of no target skips nothing (an -only-testing of none is refused before: start_error())."""
    mine_names = {t["_name"]} | set(t.get("_modules", ()))

    def mine(ids):
        """('all' | list of Class[/test] for this target | None when none is about this target)"""
        out = []
        for i in ids:
            p = [x for x in i.split("/") if x]
            if not p:
                continue
            if p[0] in names:
                if p[0] not in mine_names:
                    continue
                if len(p) == 1:
                    return "all"
                out.append("/".join(p[1:]))
            elif strict:
                continue
            else:
                out.append("/".join(p))
        return out or None

    o, s = mine(only), mine(skip)
    if s == "all" or (only and o is None):
        return None
    o = [] if o in (None, "all") else o
    s = s or []
    o += list(t.get("OnlyTestIdentifiers", []))
    s += list(t.get("SkipTestIdentifiers", []))
    return o, s


# ---------------------------------------------------------------------------------------------------------------------
# XCTest's log -> results

# an XCTest failure without a location (a thrown error, when XCTest cannot symbolicate the throw in-process)
R_UNLOCATED = re.compile(r"^<unknown>:0: error: -\[(\S+) (\S+)\] : (.*)$")
R_UNLOCATED_XFAIL = re.compile(r"^Expected failure in -\[(\S+) (\S+)\]: (.*)$")
def launch_words(args):
    """an .xctestrun's CommandLineArguments as Xcode launches them: each entry split into words as a shell does (a
    test plan's "-ProbeFrench YES" is two arguments; the .xctestrun keeps the entry whole)"""
    import shlex
    out = []
    for x in args or []:
        try:
            out += shlex.split(x)
        except ValueError:
            out += x.split()
    return out


# a test process that is alive but has printed nothing this long after its launch is stuck (XCTest prints within
# seconds; a cold first launch under the translator takes up to ~1 min): x86sim test's own limit, not Xcode's
START_SILENCE = float(os.environ.get("X86SIM_TEST_START_SILENCE") or 300)

# XCTest's own check of a test's execution time allowance (-test-timeouts-enabled YES), and its os_log copy
R_ALLOWANCE = re.compile(r"^Test Case '-\[(\S+) (\S+)\]' exceeded execution time allowance of (.+?)\. The test may have hung")
R_ALLOWANCE_LOG = re.compile(r"^\S+ \S+ \S+\[\d+:\d+\] \[Default\] Test Case '-\[\S+ \S+\]' exceeded execution time allowance")
R_CASE_START = re.compile(r"^Test Case '-\[(\S+) (\S+)\]' started(?: \(Iteration (\d+) of (\d+)\))?\.")
R_CASE_END = re.compile(r"^Test Case '-\[(\S+) (\S+)\]' (passed|failed|skipped) \((\d+(?:\.\d+)?) seconds\)\.")
R_FAIL = re.compile(r"^(.*?):(\d+): error: -\[(\S+) (\S+)\] : (.*)$")
R_SKIP = re.compile(r"^(.*?):(\d+): -\[(\S+) (\S+)\] : Test skipped(?: - (.*))?$")
# XCTExpectFailure's match: "File.swift:45: Expected failure in -[Mod.Class test]: <message>Reason: (<reason>)" (the
# file without its directory; libsimswt's hook gives the path)
# an expected failure; one without a location (a thrown error's) has no "<file>:<line>: "
R_XFAIL = re.compile(r"^(?:(.*?):(\d+): )?Expected failure in -\[(\S+) (\S+)\]: (.*)$")
R_XFAIL_REASON = re.compile(r"^(.*)Reason: \((.*)\)$", re.S)
R_SUITE = re.compile(r"^Test Suite '(.+)' (started|passed|failed) at ")
R_EXEC = re.compile(r"^\s+Executed (\d+) tests?")
# Swift Testing (run by XCTest's interop): "✔ Test add() passed after 0.001 seconds.", "✘ Test x() recorded an issue at
# File.swift:12:5: Expectation failed: ...", "➜ Test y() skipped: ...", "✔ Test f(x:) with 2 test cases passed after ..."
R_ST_END = re.compile(r"^\S+ Test (.+?)(?: with \d+ test cases?)? (passed|failed|skipped)(?: after (\d+(?:\.\d+)?) seconds)?")
R_ST_ISSUE = re.compile(r"^\S+ Test (.+?) recorded an issue(?: with \d+ arguments? .+?)? at (.+?):(\d+)(?::\d+)?: (.*)$")
R_ST_KNOWN = re.compile(r"^\S+ Test (.+?) recorded a known issue(?: with \d+ arguments? .+?)? at (.+?):(\d+)(?::\d+)?: (.*)$")
R_LOGLINE = re.compile(r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d|arm64host:|simshim:|objc\[|\s+t = )")


# Swift Testing's events (libsimswt, host/simswt): one JSON line per event, {"event": Event.Snapshot, "test":
# Test.Snapshot, "time"}, in Swift Testing's own Codable encoding

ST_ISSUE_KINDS = {"unconditional": "Issue recorded", "knownIssueNotRecorded": "Known issue was not recorded",
                  "apiMisused": "An API was misused", "system": "A system failure occurred",
                  "valueAttachmentFailed": "Caught error while saving attachment"}


def st_source(e):
    """An expression's source code (__Expression's kind: generic(String) / stringLiteral(sourceCode:...))"""
    k = e.get("kind") or {}
    for v in k.values():
        if isinstance(v, dict):
            for key in ("_0", "sourceCode"):
                if isinstance(v.get(key), str):
                    return v[key]
    return e.get("sourceCode") or ""


def st_issue_message(issue):
    """An issue's text as Xcode 27.2 shows it (XCTest's interop; checked against Apple's .xcresult): "Expectation
    failed: <expression>", then "<subexpression> → <value>" for each subexpression whose value is not its own source
    ("<not evaluated>" without a value), "Caught error: <error>", "Issue recorded", then ": <comment>"."""
    kind = issue.get("kind") or {}
    k = next(iter(kind), "")
    v = kind.get(k) or {}
    if k == "expectationFailed":
        x = v.get("expectation") or {}
        e = x.get("evaluatedExpression") or {}
        src = st_source(e)
        mism = x.get("mismatchedErrorDescription")
        lines = ["Expectation failed: " + ("%s: %s" % (mism, src) if mism else src)]
        for sub in e.get("_subexpressions") or []:
            s = st_source(sub)
            rv = sub.get("runtimeValue")
            if rv is None:
                lines.append("%s → <not evaluated>" % s)
            elif rv.get("description") != s:
                lines.append("%s → %s" % (s, rv.get("description")))
        msg = "\n".join(lines)
    elif k == "errorCaught":
        err = v.get("error") or v.get("_0") or {}
        msg = "Caught error: " + (err.get("description") or "")
    elif k == "timeLimitExceeded":
        msg = "Time limit was exceeded"
    elif k == "confirmationMiscounted":
        msg = "Confirmation was confirmed %s time(s), but expected %s" % (v.get("actual"), v.get("expected"))
    else:
        msg = ST_ISSUE_KINDS.get(k, k or "Issue recorded")
    comments = [c for c in issue.get("comments") or [] if c]
    if comments:
        msg += ": " + "\n".join(comments)
    return msg


def st_value(rv):
    """A runtime value (Swift Testing's __Expression.Value) as Xcode keeps it (TestValue): with its "label" (a
    struct's property, an optional's "some", a dictionary pair's "key" / "value") and "children" (an array's
    elements, a dictionary's pairs, an optional's wrapped value, a struct's properties: Swift Testing's Mirror of it),
    each the same, when Swift Testing has them."""
    if rv is None:
        return None
    ti = rv.get("typeInfo") or {}
    v = {"description": rv.get("description") or "", "debug": rv.get("debugDescription"),
         "type": ti.get("unqualifiedName"), "full_type": ti.get("fullyQualifiedName"),
         "is_collection": bool(rv.get("isCollection"))}
    if rv.get("label") is not None:
        v["label"] = rv["label"]
    if rv.get("children") is not None:
        v["children"] = [st_value(c) for c in rv["children"]]
    return v


def st_expression(issue):
    """A failed expectation's expression as Xcode keeps it (ActionTestFailureSummary.expression, TestExpression;
    test-details' "Results" node with a "<subexpression> : <value>" per subexpression): its source code, value and
    subexpressions, each the same (an expression without subexpressions of its own: its value's labelled children,
    "x : 1" under "Point(...)"). None for any other issue."""
    kind = issue.get("kind") or {}
    e = ((kind.get("expectationFailed") or {}).get("expectation") or {}).get("evaluatedExpression")
    if not e:
        return None

    def conv(x):
        subs = x.get("_subexpressions") or []
        if not subs:
            # as Swift Testing's __Expression.subexpressions (Xcode's): without subexpressions of its own, one per
            # child of its value that has a label (a struct's properties, an optional's "some"), named by it
            subs = [{"kind": {"generic": {"_0": c["label"]}}, "runtimeValue": c}
                    for c in (x.get("runtimeValue") or {}).get("children") or [] if c.get("label") is not None]
        return {"source": st_source(x), "value": st_value(x.get("runtimeValue")), "subexpressions": [conv(c) for c in subs]}
    return conv(e)


def st_seconds(instant, clock="suspending"):
    c = (instant or {}).get(clock) or {}
    return c.get("seconds", 0) + c.get("attoseconds", 0) / 1e18


def swift_testing_results(lines):
    """results.json tests from libsimswt's event lines: one per test function, identified as Xcode does (its suite
    path: "Second/Inner/same()", "shared()" for one outside a suite), class "<Module>.<Suite>..." with "suite" the
    path; result, duration (test started -> ended), failures with file:line, skip messages, known issues
    (withKnownIssue) as "expected_failures" with their comment as "reason" (result "expected_failure" when nothing
    else failed, as Xcode's "Expected Failure"); a parameterized test also lists its "arguments" (each test case:
    argument description, id = Xcode's ?args= hash, result, failures). None when no event could be read."""
    tests, order, read = {}, [], False
    suites = {}   # (module, suite path): {"display": its display name (@Suite("...")), "tags": its tags}

    def traits(snap):
        name = snap.get("displayName")
        # (.bug(...) traits: Xcode's tracked issues; the test's comments, a bug's title among them: its documentation)
        bugs = [{"id": b.get("id"), "url": b.get("url"), "title": b.get("title")}
                for b in snap.get("associatedBugs") or [] if isinstance(b, dict)]
        return {"display": name if name else None, "tags": sorted({x.lstrip(".") for x in snap.get("tags") or []}),
                "bugs": bugs, "comments": [c for c in snap.get("comments") or [] if isinstance(c, str) and c]}
    for ln in lines:
        try:
            d = json.loads(ln)
            ev = d["event"]
        except (ValueError, KeyError, TypeError):
            continue   # a line cut short (the process was killed while writing)
        read = True
        tid = ev.get("testID") or {}
        comps = tid.get("nameComponents") or []
        snap = d.get("test") or {}
        kind = ev.get("kind") or {}
        k = next(iter(kind), "")
        # test functions only (a suite's Test.Snapshot has no parameters): a suite's display name and tags are kept
        if not comps or ("parameters" not in snap and not comps[-1].endswith(")")):
            if comps and snap:
                suites.setdefault((tid.get("moduleName"), tuple(comps)), traits(snap))
            continue
        key = (tid.get("moduleName"), tuple(comps))
        t = tests.get(key)
        if t is None:
            if k not in ("testStarted", "testSkipped", "testCaseStarted", "issueRecorded"):
                continue
            mod, suite = tid.get("moduleName") or "", list(comps[:-1])
            loc = snap.get("sourceLocation") or tid.get("sourceLocation") or {}
            t = tests[key] = {"class": ".".join([mod] + suite), "name": comps[-1], "identifier": "/".join(comps),
                              "suite": suite, "swift_testing": True, "result": "running", "duration": None,
                              "failures": [], "source": {"file": loc.get("filePath"), "line": loc.get("line")},
                              "_cases": {}, "_args": {}}
            tr = traits(snap)   # (Xcode shows a test's display name, @Test("..."), and keeps its tags)
            if tr["display"]:
                t["display_name"] = tr["display"]
            if tr["tags"]:
                t["tags"] = tr["tags"]
            if tr["bugs"]:
                t["bugs"] = tr["bugs"]
            if tr["comments"]:
                t["comments"] = tr["comments"]
            for c in snap.get("testCases") or []:
                ids = (c.get("id") or {}).get("argIDs")
                if ids:
                    h = "".join("%02x" % b for a in ids for b in (a.get("bytes") or []))
                    args = []
                    for a in c.get("arguments") or []:
                        pv, vv = a.get("parameter") or {}, a.get("value") or {}
                        pt, vt = pv.get("typeInfo") or {}, vv.get("typeInfo") or {}
                        args.append({"label": pv.get("firstName") or "", "type": pt.get("unqualifiedName") or "",
                                     "full_type": pt.get("fullyQualifiedName") or "",
                                     "value": vv.get("description") or "", "debug": vv.get("debugDescription") or "",
                                     "value_type": vt.get("unqualifiedName") or "",
                                     "value_full_type": vt.get("fullyQualifiedName") or "",
                                     "is_collection": bool(vv.get("isCollection"))})
                    t["_args"][h] = args
            order.append(key)
        ids = (ev.get("testCaseID") or {}).get("argIDs")
        case = None
        if ids:
            h = "".join("%02x" % b for a in ids for b in (a.get("bytes") or []))
            args = t["_args"].get(h) or []
            case = t["_cases"].setdefault(h, {"name": ", ".join(a["value"] for a in args), "id": h, "args": args,
                                              "result": "running", "duration": None, "failures": [], "_start": None})
        now = st_seconds(ev.get("instant"))
        if k == "testStarted":
            t["_start"] = now
            if d.get("time"):
                t["started"] = round(d["time"], 6)   # wall clock (libsimswt's), where the result bundle places it
        elif k == "testCaseStarted" and case is not None:
            case["_start"] = now
            if d.get("time"):
                case["started"] = round(d["time"], 6)
        elif k == "testCaseEnded" and case is not None:
            case["result"] = "failed" if case["failures"] else "expected_failure" if case.get("expected_failures") else "passed"
            if case["_start"] is not None:
                case["duration"] = round(now - case["_start"], 6)
        elif k == "issueRecorded":
            issue = kind[k].get("_0") or {}
            if (issue.get("severity") or {}).keys() - {"error"}:
                continue   # a warning: shown, does not fail the test
            loc = (issue.get("sourceContext") or {}).get("sourceLocation") or {}
            f = {"file": loc.get("filePath"), "line": loc.get("line"), "message": st_issue_message(issue)}
            if not loc:
                f["file"] = f["line"] = None
            x = st_expression(issue)
            if x:
                f["expression"] = x
            if d.get("frames"):
                f["_frames"] = d["frames"]   # its backtrace (libsimswt): Parser.swift_testing symbolicates it
            if issue.get("isKnown"):
                f["reason"] = d.get("known") or None   # withKnownIssue's comment (libsimswt)
                t.setdefault("expected_failures", []).append(f)
                if case is not None:
                    case.setdefault("expected_failures", []).append(f)
                continue
            t["failures"].append(f)
            if case is not None:
                case["failures"].append(f)
        elif k == "testSkipped":
            t["result"] = "skipped"
            info = kind[k].get("_0") or {}
            t["skip_message"] = info.get("comment") or ""
            loc = (info.get("sourceContext") or {}).get("sourceLocation") or {}
            t["skip_file"], t["skip_line"] = loc.get("filePath"), loc.get("line")
            t["duration"] = 0.0
        elif k == "testEnded":
            if t["result"] != "skipped":
                t["result"] = "failed" if t["failures"] else "expected_failure" if t.get("expected_failures") else "passed"
            if t.get("_start") is not None:
                t["duration"] = round(now - t["_start"], 6)
    if not read:
        return None
    out = []
    for key in order:
        t = tests[key]
        # each suite of its path: its display name and tags (the result bundle's groups have them)
        st = [suites.get((key[0], key[1][:i + 1])) or {} for i in range(len(t["suite"]))]
        if any(x.get("display") or x.get("tags") for x in st):
            t["suite_traits"] = st
        cases = list(t.pop("_cases").values())
        t.pop("_args")
        t.pop("_start", None)
        for c in cases:
            c.pop("_start")
        if cases:
            t["arguments"] = cases
        out.append(t)
    return out


_DSYMS = {}   # binary -> its DWARF for llvm-symbolizer (None: none), made once per run


def dsym_of(binary):
    """The test bundle's debug info: its dSYM (beside the bundle, or inside it as SwiftPM puts it), else one dsymutil
    makes from the objects the image's debug map names (a Debug build keeps them: Xcode's DEBUG_INFORMATION_FORMAT
    dwarf), kept in a temporary dir until x86sim test ends."""
    if binary in _DSYMS:
        return _DSYMS[binary]
    b = binary
    while b != os.path.dirname(b) and not b.endswith((".xctest", ".app", ".framework")):
        b = os.path.dirname(b)
    d = next((c for c in (b + ".dSYM", binary + ".dSYM") if os.path.isdir(c)), None)
    ds = None if d else llvm_tool("dsymutil")
    if ds:
        try:
            tmp = tempfile.mkdtemp(prefix="dsym-", dir=x86config.get("X86SIM_SCRATCH"))
            atexit.register(shutil.rmtree, tmp, True)
            d = os.path.join(tmp, os.path.basename(b) + ".dSYM")
            if subprocess.run([ds, binary, "-o", d], capture_output=True, timeout=120).returncode:
                d = None
        except (OSError, subprocess.SubprocessError):
            d = None
    _DSYMS[binary] = d
    return d


def source_frame(chain):
    """(file, line, function) of a symbolicated address as Xcode shows it: llvm-symbolizer's inlining chain (innermost
    first), the first entry whose line is in a source file. A line in a macro's expansion (#expect's
    "@__swiftmacro_..." buffer, @Test's thunks) or the compiler's own code ("<compiler-generated>") is not one: Xcode
    leaves such frames out (an #expect inlined into its test function: the function's line). An address whose only
    source-file entry has no line keeps it at line 0 (Xcode 27.2: XCTSourceCodeContext's initializer, compiled into the
    test bundle from XCTSourceCodeContext.h; a test function's own code that has no line, e.g. where an issue with no
    location is recorded)."""
    real = [e for e in chain or [] if e.get("FileName") and "<compiler-generated>" not in e["FileName"]
            and not os.path.basename(e["FileName"]).startswith("@__swiftmacro_")]
    for e in real:
        if e.get("Line"):
            return e["FileName"], int(e["Line"]), e.get("FunctionName")
    if real:
        return real[0]["FileName"], 0, real[0].get("FunctionName")
    return None


def symbolize(binary, offsets):
    """[(file, line, function) | None] for offsets into a Mach-O image (llvm-symbolizer with the image's DWARF,
    dsym_of()): the frame Xcode shows for each (source_frame()), function as its linkage name."""
    tool = llvm_tool("llvm-symbolizer")
    if not tool or not offsets:
        return [None] * len(offsets)
    args = [tool, "--obj", binary, "--output-style=JSON", "--functions=linkage"]
    d = dsym_of(binary)
    if d:
        args += ["--dsym-hint", d]
    try:
        r = subprocess.run(args + ["0x%x" % o for o in offsets], capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return [None] * len(offsets)
    entries = []
    for ln in r.stdout.splitlines():
        try:
            v = json.loads(ln)
        except ValueError:
            continue
        entries += v if isinstance(v, list) else [v]
    out = [source_frame((e or {}).get("Symbol")) for e in entries[:len(offsets)]]
    return out + [None] * (len(offsets) - len(out))


def text_vmaddr(binary):
    """The arm64 slice's __TEXT address (0x100000000 for an executable, 0 for a bundle / dylib): llvm-symbolizer takes
    addresses, libsimswt's frames are offsets from the image's Mach-O header."""
    try:
        with open(binary, "rb") as f:
            b = f.read(1 << 16)
        base = 0
        if b[:4] == b"\xca\xfe\xba\xbe":   # universal: the arm64 slice
            n = struct.unpack(">I", b[4:8])[0]
            for i in range(n):
                cpu, _, off, _, _ = struct.unpack(">iiIII", b[8 + 20 * i:28 + 20 * i])
                if cpu == 0x0100000c:
                    base = off
            with open(binary, "rb") as f:
                f.seek(base)
                b = f.read(1 << 16)
        if b[:4] != b"\xcf\xfa\xed\xfe":
            return 0
        ncmds = struct.unpack("<I", b[16:20])[0]
        p = 32
        for _ in range(ncmds):
            cmd, size = struct.unpack("<II", b[p:p + 8])
            if cmd == 0x19 and b[p + 8:p + 24].rstrip(b"\0") == b"__TEXT":   # LC_SEGMENT_64
                return struct.unpack("<Q", b[p + 24:p + 32])[0]
            p += size
    except (OSError, struct.error):
        pass
    return 0


def symbol_names(binary, offsets):
    """[function name | None] for offsets into an image without debug info, from its symbol table (llvm-symbolizer:
    "_XCTRunnerRunTests", "main"), as Xcode names a frame of such an image it symbolicates (the UI test runner's).
    None where the image has line information there (symbolize() decides) or no symbol covers it."""
    tool = llvm_tool("llvm-symbolizer")
    if not tool or not offsets:
        return [None] * len(offsets)
    base = text_vmaddr(binary)
    try:
        r = subprocess.run([tool, "--obj", binary, "--default-arch=arm64", "--output-style=JSON", "--functions=linkage"]
                           + ["0x%x" % (base + o) for o in offsets], capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return [None] * len(offsets)
    out = []
    for ln in r.stdout.splitlines():
        try:
            v = json.loads(ln)
        except ValueError:
            continue
        for e in v if isinstance(v, list) else [v]:
            ch = (e or {}).get("Symbol") or [{}]
            out.append(ch[0].get("FunctionName") or None if not ch[0].get("FileName") else None)
    out = out[:len(offsets)]
    return out + [None] * (len(offsets) - len(out))


R_DUMP_FRAME = re.compile(r"^arm64host:\s+#\d+\s+0x[0-9a-f]+\s+(/.+?)\+0x([0-9a-f]+)(?:\s|$)")   # (paths with spaces)


def crash_dump(lines):
    """The translator's last crash dump in a process's output: (its "guest exception" / "no guest handler" line, the
    dump's lines). The dump comes between the translator's "signal N" line and that last line; older translators
    printed it after the line. (None, []) without one."""
    end = max((i for i, l in enumerate(lines) if "guest exception" in l or "no guest handler" in l), default=None)
    if end is None:
        return None, []
    start = max((i for i in range(max(0, end - 400), end) if R_DUMP_SIGNAL.match(lines[i])), default=None)
    body = lines[start:end] if start is not None and any(R_DUMP_ANY.match(x) for x in lines[start:end]) \
        else lines[end + 1:end + 300]
    return lines[end], body


R_DUMP_SIGNAL = re.compile(r"^arm64host: signal \d+")


def crash_site(log, main_exe):
    """The frame Xcode 27.2 names in a crashed test's failure ("Crash: <process> at <frame>"), from the translator's
    stack dump in the test process's output: the first frame in the process's main executable, else the first outside
    the simulator runtime (dyld shared cache frames), the test bundle and the app (Xcode: the hosted XCTestDemoTests'
    +[XCTFailableInvocation invokeStandardConventionInvocation:completion:], the xctest tool's static xctest.main()).
    None without a dump."""
    try:
        lines = open(log, errors="replace").read().splitlines()
    except (OSError, TypeError):
        return None
    head, body = crash_dump(lines)
    if head is None:
        return None
    frames = [(m.group(1), int(m.group(2), 16)) for m in (R_DUMP_FRAME.match(l) for l in body) if m]
    main = os.path.realpath(main_exe) if main_exe and os.path.exists(main_exe) else None

    def is_main(p):   # (an app's: the installed copy, "<App>.app/<executable>")
        return bool(main_exe) and (os.path.realpath(p) == main or p.endswith(main_exe))

    def ours(p):   # x86Sim's own libraries (libsimshim, the translator's), the test bundle, the app
        return p.startswith(ROOT + "/") or ".xctest/" in p or ".app/" in p

    pick = next((f for f in frames if is_main(f[0])), None) or \
        next((f for f in frames if not ours(f[0])), None)
    if not pick:
        return None
    sys.path.insert(0, os.path.join(ROOT, "tools/debug"))
    import bisect
    import gbt
    text, syms = gbt.macho_syms(pick[0])
    i = bisect.bisect_right(syms, (text + pick[1], "\xff")) - 1
    if i < 0:   # a stripped image: the xctest tool's one Swift entry is the frame Xcode names there
        return "static xctest.main()" if os.path.basename(pick[0]) == "xctest" else None
    name = syms[i][1]
    name = name[1:] if name.startswith("_") and not name.startswith("_$s") else name
    if name.startswith("_$s") or name.startswith("$s"):
        name = demangle([name.lstrip("_")]).get(name.lstrip("_"), name)
    return name


def cache_function_starts(cache, mh):
    """The function start addresses of a dyld shared cache image (LC_FUNCTION_STARTS: ULEB deltas from __TEXT)"""
    import struct
    try:
        ncmds, sz = struct.unpack_from("<II", cache.rd(mh, 32), 16)
        cmds = cache.rd(mh + 32, sz)
    except KeyError:
        return []
    off, le, text, fs = 0, None, None, None
    for _ in range(ncmds):
        c, cs = struct.unpack_from("<II", cmds, off)
        if c == 0x19:
            name = cmds[off + 8:off + 24].split(b"\0")[0]
            vm, _, fo = struct.unpack_from("<QQQ", cmds, off + 24)
            if name == b"__LINKEDIT":
                le = vm - fo
            if name == b"__TEXT":
                text = vm
        if c == 0x26:
            fs = struct.unpack_from("<II", cmds, off + 8)
        off += cs
    if not (fs and le is not None and text is not None):
        return []
    b, out, a, i = cache.rd(le + fs[0], fs[1]), [], text, 0
    while i < len(b):
        v, sh = 0, 0
        while True:
            x = b[i]
            i += 1
            v |= (x & 0x7f) << sh
            sh += 7
            if not x & 0x80:
                break
        if v == 0:
            break
        a += v
        out.append(a)
    return out


R_DUMP_ANY = re.compile(r"^arm64host:\s+#-?\d+\s+0x([0-9a-f]+)\s+(?:(/.+?)\+0x([0-9a-f]+)(?:\s|$)|(cache)\s*$)")


def crash_ips(log, proc, pid, proc_path, runtime_root, os_version, model_code):
    """The crash report Xcode attaches to a crashed test's failure (a .ips: its header line, then its JSON body:
    process, exception, the crashing thread's frames by image, offset and symbol, the images), from the translator's
    stack dump in the test process's output. None without a dump."""
    try:
        lines = open(log, errors="replace").read().splitlines()
    except (OSError, TypeError):
        return None
    head, body = crash_dump(lines)
    if head is None:
        return None
    m = re.search(r"\(insn ([0-9a-f]{8})\)", head)
    brk = bool(m and m.group(1)[:3] == "d42")   # (brk: Swift's traps, as fatalError / a failed precondition)
    exc = {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"} if brk else \
        {"type": "EXC_CRASH", "signal": "SIGABRT"} if "SIGABRT" in head else {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV"}
    sys.path.insert(0, os.path.join(ROOT, "tools/debug"))
    import bisect
    import gbt
    cache = None
    try:
        import dscsym
        cp = os.path.join(runtime_root, "System/Library/Caches/com.apple.dyld/dyld_sim_shared_cache_arm64")
        cache = dscsym.Cache(cp) if os.path.exists(cp) else None
    except Exception:   # noqa: BLE001 (no cache reader: those frames by address only)
        cache = None
    images, frames, exports = [], [], {}

    def image(path, base=0):
        i = next((k for k, x in enumerate(images) if x["path"] == path), None)
        if i is None:
            images.append({"source": "P", "arch": "arm64", "base": base, "name": os.path.basename(path), "path": path})
            i = len(images) - 1
        return i
    pc = re.search(r" at pc 0x([0-9a-f]+) (?:(/.+?)\+0x([0-9a-f]+)|(cache))", head)   # (the crashing frame: its pc)
    dump = (["arm64host:   #-1 0x%s %s" % (pc.group(1), "cache" if pc.group(4) else "%s+0x%s" % (pc.group(2), pc.group(3)))]
            if pc else []) + body
    for l in dump:
        m = R_DUMP_ANY.match(l)
        if not m:
            continue
        addr = int(m.group(1), 16)
        sym = None
        if m.group(2):   # a file: its symbol table
            path, off = m.group(2), int(m.group(3), 16)
            text, syms = gbt.macho_syms(path)
            k = bisect.bisect_right(syms, (text + off, "\xff")) - 1
            if k >= 0:
                sym, loc = syms[k][1], text + off - syms[k][0]
            dev = path.split("/data/", 1)[1] if "/var/device-" in path and "/data/" in path else None
            fr = {"imageIndex": image("/" + dev if dev else path), "imageOffset": off}
        elif cache:   # the dyld shared cache: its image, its exports
            img = cache.image_of(addr)
            if not img:
                continue
            if img[0] not in exports:
                exports[img[0]] = (cache.exports(img[0])[0], cache_function_starts(cache, img[0]))
            ex, starts = exports[img[0]]
            k = bisect.bisect_right(ex, (addr, "\xff")) - 1
            j = bisect.bisect_right(starts, addr) - 1
            # named only when the export is the function the address is in (no local symbols in the runtime's
            # cache: other functions stay unnamed, as in an unsymbolicated report)
            if k >= 0 and (not starts or (j >= 0 and starts[j] == ex[k][0])):
                sym, loc = ex[k][1], addr - ex[k][0]
            fr = {"imageIndex": image(img[1], img[0]), "imageOffset": addr - img[0]}
        else:
            continue
        if sym:
            fr["symbol"], fr["symbolLocation"] = sym, loc
        frames.append(fr)
    names = demangle([f["symbol"].lstrip("_") for f in frames if f.get("symbol", "").startswith(("_$s", "$s"))])
    for f in frames:
        n = f.get("symbol")
        if n and n.startswith(("_$s", "$s")):
            f["symbol"] = names.get(n.lstrip("_"), n)
        elif n and n.startswith("_"):
            f["symbol"] = n[1:]
    now = time.time()
    header = {"app_name": proc, "timestamp": time.strftime("%Y-%m-%d %H:%M:%S.00 %z", time.localtime(now)),
              "bug_type": "309", "os_version": os_version, "name": proc, "incident_id": str(uuid.uuid4()).upper()}
    body = {"procName": proc, "procPath": proc_path, "pid": pid, "procRole": "Foreground", "version": 2,
            "modelCode": model_code, "captureTime": time.strftime("%Y-%m-%d %H:%M:%S.0000 %z", time.localtime(now)),
            "exception": exc, "termination": {"namespace": "SIGNAL", "indicator": "Trace/BPT trap: 5" if brk else exc["signal"]},
            "faultingThread": 0, "threads": [{"triggered": True, "id": 0, "frames": frames}], "usedImages": images}
    return json.dumps(header) + "\n" + json.dumps(body, indent=2)


def demangle(names):
    """{linkage name: Xcode's name for it} (swift-demangle --simplified: "closure #1 in Known.thrown()"); names it
    does not demangle (C, ObjC) stay as they are."""
    names = sorted({n for n in names if n})
    tool = llvm_tool("swift-demangle")
    if not tool or not names:
        return {n: n for n in names}
    try:
        r = subprocess.run([tool, "--simplified"], input="\n".join(names) + "\n", capture_output=True, text=True,
                           timeout=60)
    except (OSError, subprocess.SubprocessError):
        return {n: n for n in names}
    out = r.stdout.split("\n")
    return {n: (out[i] if i < len(out) and out[i] else n) for i, n in enumerate(names)}


def frame_parts(fr):
    """(image path on this host, offset, address) of a libsimswt frame ([path, offset] or [path, offset, address])"""
    p, off = fr[0], fr[1]
    return (undv(p) if p else None), off, (fr[2] if len(fr) > 2 else None)


def in_test_bundle(path):
    return bool(path) and ".xctest/" in path and os.path.isfile(path)


def absolute(f, products):
    return os.path.normpath(os.path.join(products, f)) if f and not os.path.isabs(f) and products else f


def app_executable(app):
    """The main executable of an .app (its Info.plist's CFBundleExecutable, else the bundle's name)"""
    try:
        with open(os.path.join(app, "Info.plist"), "rb") as f:
            exe = plistlib.load(f).get("CFBundleExecutable")
    except (OSError, ValueError, plistlib.InvalidFileException):
        exe = None
    return os.path.join(app, exe or os.path.splitext(os.path.basename(app))[0])


def call_stacks(stacks, products=None):
    """Issues' call stacks as Xcode keeps them (ActionTestFailureSummary.sourceCodeContext.callStack): per frame of
    libsimswt's ([image path, offset, address]), {"address"} (Xcode's addressString: the frame's address, one before
    it for a return address), and for a frame in the test bundle that symbolicates to a source line (source_frame())
    also "image" (the image's name), "symbol" (its function, swift-demangle --simplified) and "file", "line". stacks:
    a list of frame lists, symbolicated together (one llvm-symbolizer run per image).
    The test host's executable (the app whose PlugIns/ holds the test bundle: a UI test's XCTRunner) is one of the
    images Xcode has XCTest symbolicate too (XCTestConfiguration.symbolicationImageNames: the scheme's products,
    by image name; XCTestDemo.debug.dylib or the xctest agent are not): a frame there with a source line is named as
    a test bundle's, one in an image without debug info (XCTRunner: "_XCTRunnerRunTests", "main") by its symbol
    alone, {"image", "symbol"} without file and line (symbol_names())."""
    want, apps = {}, set()
    for frames in stacks:
        for fr in frames or []:
            path = frame_parts(fr)[0]
            if in_test_bundle(path) and "/PlugIns/" in path:
                apps.add(path.rsplit("/PlugIns/", 1)[0])
    hosts = {app_executable(a) for a in apps}
    for frames in stacks:
        for i, fr in enumerate(frames or []):
            path, off, _ = frame_parts(fr)
            if in_test_bundle(path) or (path in hosts and os.path.isfile(path)):
                want.setdefault(path, set()).add(off - (1 if i else 0))
    syms, bare = {}, {}
    for path, offs in want.items():
        offs = sorted(offs)
        for o, s in zip(offs, symbolize(path, offs)):
            syms[(path, o)] = s
        if path in hosts:
            rest = [o for o in offs if not syms[(path, o)]]
            for o, n in zip(rest, symbol_names(path, rest)):
                bare[(path, o)] = n
    names = demangle([s[2] for s in syms.values() if s] + [n for n in bare.values() if n])
    out = []
    for frames in stacks:
        st = []
        for i, fr in enumerate(frames or []):
            path, off, addr = frame_parts(fr)
            f = {"address": None if addr is None else addr - (1 if i and addr else 0)}
            k = (path, off - (1 if i else 0))
            s = syms.get(k) if path else None
            if s:
                f.update(image=os.path.basename(path), symbol=names.get(s[2], s[2]) or "", file=absolute(s[0], products),
                         line=s[1])
            elif path and bare.get(k):
                f.update(image=os.path.basename(path), symbol=names.get(bare[k], bare[k]))
            st.append(f)
        out.append(st)
    return out


def symbolicated(stack):
    """a stack with a frame symbolicated to a source line (frames named by symbol alone do not count)"""
    return any("file" in x for x in stack or [])


def throw_location(frames, products=None):
    """(file, line) of a thrown error's issue, as Xcode reports it: the first frame of its call stack (captured where
    the error was thrown) in the test bundle (the image inside a .xctest) that symbolicates to a source line.
    The image's path is the device's view of it (/Volumes/SystemRoot/...); its caller is the frame's return address,
    so the offset looked up is one before it. None when nothing symbolicates."""
    mine = [(i, p, off) for i, (p, off, _) in enumerate(frame_parts(fr) for fr in frames) if in_test_bundle(p)]
    if not mine:
        return None
    binary = mine[0][1]
    mine = [x for x in mine if x[1] == binary]
    syms = symbolize(binary, [off - (1 if i else 0) for i, _, off in mine])
    for (i, _, _), s in zip(mine, syms):
        if s and s[0] and s[1]:
            return absolute(s[0], products), int(s[1])
    # (no frame with a line: the first in a source file, at line 0, as Xcode 27.2 gives an issue recorded with no
    # location, XCTIssue(type: .system) / .thrownError)
    for s in syms:
        if s and s[0]:
            return absolute(s[0], products), 0
    return None


def parent_death_term():
    """(a child's preexec_fn) SIGTERM when x86sim test goes, also killed: a screen recording in its own session
    otherwise outlived a test run stopped by a timeout, recording (and encoding) until the phone stopped"""
    try:
        import ctypes
        ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGTERM, 0, 0, 0)   # PR_SET_PDEATHSIG
    except (OSError, AttributeError):
        pass


class FailureCaptures:
    """--capture-on-failure DIR (x86Sim's own, not Xcode's: written only there, never into the result bundle or
    results.json): the device's frame keeper (core capture.rs) holds its last seconds of screen while the tests run;
    each failed XCTest test gets a capture bundle in DIR/<Class>.<test>[-<device>][-N]/ (screen, those seconds as
    video, the accessibility snapshot, the app's crash report and log, device and app state, the test's log so far),
    taken one after another in a thread so the tests' output is read on; DIR/index.html and summary.md list them.
    It starts at the test's first failure line (a UI test's app is still on screen then; XCUITest closes it before
    the test ends), or at its end for a failure with no such line (a crash); a test that does not end failed (a
    retry that passed) has its bundle removed."""

    def __init__(self, runner, d):
        self.r, self.dir = runner, os.path.abspath(d)
        os.makedirs(self.dir, exist_ok=True)
        self.ax = os.path.join(ROOT, "tools/launcher/target/release/x86sim-ax")
        self.started_keeper = False
        self.jobs, self.taken = [], []
        self.n = 0
        self.started = {}   # id(test) -> its job (a list: [..., dir once taken, discarded])
        self.lock = threading.Lock()
        self.thread = None
        self.app = None   # the app the target's tests drive (UI tests) or are hosted in, set by run_target()
        if not os.path.exists(self.ax):
            print("x86sim test: --capture-on-failure needs tools/launcher built (no %s)" % self.ax, file=sys.stderr)
            self.ax = None
            return
        r = subprocess.run([self.ax, "--phone", runner.dev, "capture", "ring", "start", "--owner", str(os.getpid()),
                            "--json"], capture_output=True, text=True, timeout=30)
        try:
            self.started_keeper = r.returncode == 0 and json.loads(r.stdout).get("started") is True
        except ValueError:
            pass
        if r.returncode:
            print("x86sim test: no video in failure captures: %s" % (r.stderr.strip() or r.stdout.strip()),
                  file=sys.stderr)

    def ended(self, t, log=None):
        """A test ended: failed with no capture yet, one now; not failed, its capture is dropped"""
        job = self.started.pop(id(t), None)
        if t["result"] == "failed":
            if job is None:
                self.failed(t, log)
                self.started.pop(id(t), None)
            return
        if job is not None:
            with self.lock:
                job[7] = True   # (discarded: removed when taken, or not taken)
                if job[6]:
                    shutil.rmtree(job[6], ignore_errors=True)
                    if job[6] in self.taken:
                        self.taken.remove(job[6])

    def failed(self, t, log=None):
        """A test failed: its bundle is taken in the capture thread (now, or after the ones before it)"""
        if not self.ax or id(t) in self.started:
            return
        label = "-[%s %s]" % (t["class"], t["name"])
        note = "\n".join("%s:%s: %s" % (f.get("file") or "<unknown>", f.get("line") or 0, f.get("message") or "")
                         for f in t.get("failures") or []) or "failed"
        snap_log = None
        if log and os.path.exists(log):   # the test's output so far (the file grows on)
            self.n += 1
            snap_log = os.path.join(self.dir, ".log-%d-%s" % (self.n, os.getpid()), "test.log")
            try:
                os.makedirs(os.path.dirname(snap_log), exist_ok=True)
                shutil.copyfile(log, snap_log)
            except OSError:
                snap_log = None
        job = [t["class"].split(".")[-1], t["name"], label, note, self.app, snap_log, None, False]
        self.started[id(t)] = job
        with self.lock:
            self.jobs.append(job)
            if not self.thread or not self.thread.is_alive():
                self.thread = threading.Thread(target=self.work, daemon=True)
                self.thread.start()

    def work(self):
        while True:
            with self.lock:
                if not self.jobs:
                    return
                job = self.jobs.pop(0)
                cls, name, label, note, app, log, _, discarded = job
            if discarded:
                if log:
                    shutil.rmtree(os.path.dirname(log), ignore_errors=True)
                continue
            base = re.sub(r"[^A-Za-z0-9._-]+", "_", "%s.%s" % (cls, name))
            d = os.path.join(self.dir, base)
            for k in range(1, 100):   # (a name taken: by another device's capture of it, or a repetition)
                try:
                    os.mkdir(d)
                    break
                except FileExistsError:
                    d = os.path.join(self.dir, "%s-%s%s" % (base, re.sub(r"[^A-Za-z0-9._-]+", "_", self.r.phone),
                                                            "-%d" % k if k > 1 else ""))
            cmd = [self.ax, "--phone", self.r.dev, "capture", "--out", d, "--label", label, "--note", note]
            if app:
                cmd += ["--app", app]
            if log:
                cmd += ["--attach", log]
            try:
                r = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
                ok = r.returncode == 0
            except subprocess.TimeoutExpired:
                ok, r = False, None
            if log:
                shutil.rmtree(os.path.dirname(log), ignore_errors=True)
            if not ok:
                print("x86sim test: capture of %s failed: %s" % (label, r.stderr.strip()[-300:] if r else "timed out"),
                      file=sys.stderr)
            with self.lock:
                job[6] = d
                if job[7]:   # (the test passed after all while it was taken)
                    shutil.rmtree(d, ignore_errors=True)
                else:
                    self.taken.append(d)

    def finish(self):
        """Waits for the captures still being taken (bounded), writes the index, stops the keeper it started"""
        if self.thread:
            self.thread.join(timeout=60 + 60 * len(self.jobs))
        if self.ax and self.taken:
            subprocess.run([self.ax, "capture", "index", self.dir], capture_output=True, timeout=30)
            print("x86sim test: %d failure capture%s: %s" % (len(self.taken), "" if len(self.taken) == 1 else "s",
                                                             os.path.join(self.dir, "index.html")), file=sys.stderr)
        if self.started_keeper:
            subprocess.run([self.ax, "--phone", self.r.dev, "capture", "ring", "stop"], capture_output=True, timeout=15)


class Recorder:
    """UI tests' screen recordings, as Xcode makes them (the .xctestrun's PreferredScreenCaptureFormat screenRecording,
    Xcode's default for UI tests): the device's screen while each test case runs (x86sim io recordVideo, the
    device's frame ring), kept as the test's "Screen Recording" attachment when the attachment lifetime says so
    (deleteOnSuccess: failed tests only)."""

    def __init__(self, dev, folder):
        self.dev, self.folder = dev, folder
        self.proc = self.test = self.path = None
        self.done = []   # (test, mp4)
        os.makedirs(folder, exist_ok=True)

    def start(self, t):
        self.stop()
        self.test = t
        self.path = os.path.join(self.folder, "%d.mp4" % len(self.done))
        self.proc = subprocess.Popen([os.path.join(ROOT, "cli/x86sim"), "--phone", self.dev, "io", "recordVideo",
                                      "--fps", "30", self.path], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL, start_new_session=True, preexec_fn=parent_death_term)

    def stop(self, t=None):
        if not self.proc:
            return
        self.proc.send_signal(signal.SIGTERM)   # simctl.record finishes the mp4 on SIGTERM
        try:
            self.proc.wait(timeout=60)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        if os.path.getsize(self.path) if os.path.exists(self.path) else 0:
            self.done.append((self.test, self.path))
        self.proc = self.test = None

    def keep(self, base, lifetime):
        """Move the recordings to keep into attachments/<Class>.<test>/ and list them on their tests"""
        self.stop()
        for t, mp4 in self.done:
            keep = lifetime == "keepAlways" or (lifetime != "keepNever" and t["result"] == "failed")
            if not keep:
                continue
            dst = os.path.join(base, "%s.%s" % (t["class"].split(".")[-1], t["name"]), "Screen_Recording.mp4")
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.move(mp4, dst)
            t.setdefault("attachments", []).append({"name": "Screen Recording", "path": dst, "type": "public.mpeg-4",
                                                     "from": "x86sim"})
        shutil.rmtree(self.folder, ignore_errors=True)


class Parser:
    def __init__(self, target):
        self.target = target
        self.tests = []
        self.by_key = {}
        self.current = None
        self.top = None
        self.done = False
        self.last_fail = None
        self.on_start = self.on_end = None   # UI tests' screen recording: called with the test at its start / end
        self.on_fail = None   # --capture-on-failure: called with a test at its first failure
        self.rewrites = {}   # output lines as the console showed them instead (a thrown error's file:line)
        self.seen = {}   # (class, name) -> when its start line was read (a hung test's start: no IDE record ends it)

    def test(self, cls, name):
        k = (cls, name)
        if k not in self.by_key:
            t = {"class": cls, "name": name, "identifier": "%s/%s" % (cls.split(".")[-1], name), "result": "running",
                 "duration": None, "failures": []}
            self.by_key[k] = t
            self.tests.append(t)
        return self.by_key[k]

    def line(self, l):
        """Feed one line; True when it is one of XCTest's own (shown by default)."""
        m = R_CASE_START.match(l)
        if m:
            self.current = self.test(m.group(1), m.group(2))
            self.seen.setdefault((m.group(1), m.group(2)), time.time())
            if m.group(3):   # a repetition (-test-iterations, -retry-tests-on-failure, -run-tests-until-failure)
                self.iteration(self.current, int(m.group(3)), int(m.group(4)))
            self.last_fail = None
            if self.on_start:
                self.on_start(self.current)
            return True
        m = R_CASE_END.match(l)
        if m:
            t = self.test(m.group(1), m.group(2))
            t["result"], t["duration"] = m.group(3), float(m.group(4))
            if t["result"] == "passed" and t.get("expected_failures"):
                t["result"] = "expected_failure"   # XCTest says passed; Xcode: Expected Failure
            self.current = self.last_fail = None
            if self.on_end:
                self.on_end(t)
            return True
        m = R_FAIL.match(l)
        if m:
            t = self.test(m.group(3), m.group(4))
            f = {"file": m.group(1), "line": int(m.group(2)), "message": m.group(5)}
            if f["file"] == "<unknown>":
                f["file"], f["line"] = None, None
            t["failures"].append(f)
            self.last_fail = f
            if self.on_fail and len(t["failures"]) == 1:
                self.on_fail(t)
            return True
        m = R_XFAIL.match(l)
        if m:
            t = self.test(m.group(3), m.group(4))
            f = {"file": m.group(1), "line": int(m.group(2)) if m.group(2) else None, "message": m.group(5),
                 "reason": None}
            t.setdefault("expected_failures", []).append(f)
            self.last_fail = f
            return True
        m = R_SKIP.match(l)
        if m:
            t = self.test(m.group(3), m.group(4))
            t["skip_message"] = m.group(5) or ""
            self.last_fail = None
            return True
        m = R_SUITE.match(l)
        if m:
            if self.top is None and m.group(2) == "started":
                self.top = m.group(1)
            elif m.group(1) == self.top and m.group(2) != "started":
                self.done = True
            self.last_fail = None
            return True
        if R_EXEC.match(l):
            return True
        m = R_ST_ISSUE.match(l)
        if m:
            t = self.test("SwiftTesting", m.group(1))
            f = {"file": m.group(2), "line": int(m.group(3)), "message": m.group(4)}
            t["failures"].append(f)
            self.last_fail = f
            return True
        m = R_ST_KNOWN.match(l)
        if m:
            t = self.test("SwiftTesting", m.group(1))
            f = {"file": m.group(2), "line": int(m.group(3)), "message": m.group(4), "reason": None}
            t.setdefault("expected_failures", []).append(f)
            self.last_fail = f
            return True
        m = R_ST_END.match(l)
        if m and m.group(1).startswith("run with "):   # Swift Testing's closing line ("Test run with N tests ...")
            return True
        if m and not l.startswith("Test "):
            t = self.test("SwiftTesting", m.group(1))
            t["result"] = m.group(2)
            if t["result"] == "passed" and t.get("expected_failures"):
                t["result"] = "expected_failure"
            if m.group(3):
                t["duration"] = float(m.group(3))
            return True
        if l.lstrip().startswith("t = "):
            return True
        # a failure message that goes on over more lines (XCTAssert descriptions, thrown errors' descriptions)
        if self.last_fail is not None and l.strip() and not R_LOGLINE.match(l) and len(self.last_fail["message"]) < 4000:
            self.last_fail["message"] += "\n" + l
            return True
        return False

    def swift_testing(self, path, keep=None, products=None):
        """Swift Testing's results from libsimswt's events (path), in place of what its console lines told: each test
        by its suite path, as Xcode names it, its issues with their call stacks (call_stacks()). Nothing changes when
        no event came (no libsimswt: console lines kept)."""
        try:
            with open(path, encoding="utf-8", errors="replace") as f:
                lines = f.read().splitlines()
        except OSError:
            return
        if not lines:
            return
        if keep:
            shutil.copy(path, keep)
        tests = swift_testing_results(lines)
        if tests is None:
            return
        issues, seen = [], set()
        for t in tests:
            for c in [t] + (t.get("arguments") or []):
                for f in (c.get("failures") or []) + (c.get("expected_failures") or []):
                    if id(f) not in seen:   # a parameterized test's issue is its case's too
                        seen.add(id(f))
                        issues.append(f)
        # without a backtrace (a known issue that was not recorded) no frames, as Xcode has none; frames of which none
        # symbolicates (no debug info here): left out, the .xcresult then has the test's own frame (xcresult.py)
        for f, st in zip(issues, call_stacks([f.pop("_frames", None) for f in issues], products)):
            if not st or symbolicated(st):
                f["stack"] = st
        self.tests = [t for t in self.tests if t["class"] != "SwiftTesting"] + tests
        self.by_key = {k: v for k, v in self.by_key.items() if k[0] != "SwiftTesting"}

    @staticmethod
    def split_reasons(tests):
        """XCTest's console expected failures: "<message>Reason: (<reason>)" -> message, reason."""
        for t in tests:
            for f in t.get("expected_failures") or []:
                if f.get("reason") is None and not t.get("swift_testing"):
                    m = R_XFAIL_REASON.match(f["message"])
                    if m:
                        f["message"], f["reason"] = m.group(1), m.group(2)

    def issue_stacks(self, path, keep=None, products=None):
        """XCTest issues' call stacks (libsimswt writes each issue's), symbolicated here (call_stacks()) and kept with
        the failure they belong to (the test's, by message and location) as its "stack". A failure without a location
        (a thrown error) gets the one Xcode gives it from the stack XCTest captured when the error was thrown: the
        first frame in the test bundle with a source line (left empty when none symbolicates). XCTExpectFailure's
        matches ("expected" lines): in place of the console's, with their path, message, reason and stack."""
        self.split_reasons(self.tests)
        try:
            with open(path, encoding="utf-8", errors="replace") as f:
                lines = f.read().splitlines()
        except OSError:
            return
        if not lines:
            return
        if keep:
            shutil.copy(path, keep)
        recs = []
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            m = re.match(r"-\[(\S+) (\S+)\]$", e.get("test") or "")
            if m:
                recs.append((e, m))
        stacks = call_stacks([e.get("frames") or [] for e, _ in recs], products)
        taken = set()
        for (e, m), st in zip(recs, stacks):
            # XCTest names it -[Class test] here (no module): the test of that class name and method
            t = next((x for k, x in self.by_key.items()
                      if k[1] == m.group(2) and k[0].split(".")[-1] == m.group(1).split(".")[-1]), None)
            if t is None:
                continue
            if e.get("expected"):
                if not t.get("_xfail_hook"):   # the hook's list replaces the console's (the same, in order)
                    t["_xfail_hook"], t["expected_failures"] = True, []
                f = {"file": e.get("file"), "line": e.get("line"), "message": e.get("message") or "",
                     "reason": e.get("reason")}
                if not f["file"]:
                    loc = throw_location(e.get("frames") or [], products)
                    f["file"], f["line"] = loc if loc else (None, None)
                if symbolicated(st):
                    f["stack"] = st
                t["expected_failures"].append(f)
                continue
            first = (e.get("message") or "").split("\n")[0]
            f = next((x for x in t.get("failures", []) if id(x) not in taken
                      and x.get("message", "").split("\n")[0] == first
                      # (a thrown error's: the console line may have its location already, R_UNLOCATED)
                      and (True if not e.get("file") else
                           (os.path.basename(x.get("file") or "") == os.path.basename(e["file"])
                            and x.get("line") == e.get("line")))), None)
            if f is None:
                continue
            taken.add(id(f))
            if isinstance(e.get("time"), (int, float)):   # (when XCTest recorded it: the failure's timestamp)
                f["time"] = e["time"]
            if isinstance(e.get("type"), int):   # (XCTIssue.type: the kind Xcode's report names)
                f["issue_type"] = e["type"]
            if isinstance(e.get("error"), dict):   # (a thrown error's domain and code: Xcode's associated error)
                f["error"] = {"domain": e["error"].get("domain") or "", "code": int(e["error"].get("code") or 0)}
            if f.get("file") is None:
                loc = throw_location(e.get("frames") or [], products)
                if loc:
                    f["file"], f["line"] = loc
            if symbolicated(st):
                f["stack"] = st
        for t in self.tests:
            if t.pop("_xfail_hook", None) and t["result"] == "passed" and t["expected_failures"]:
                t["result"] = "expected_failure"

    PER_RUN = ("result", "duration", "failures", "expected_failures", "skip_message")

    def iteration(self, t, k, total):
        """Iteration k of a repeated test starts: the one before it is kept in t["iterations"] (each {"iteration",
        "result", "duration", "failures", ...}); t's own fields are the current run's until close()."""
        if k > 1:
            t.setdefault("iterations", []).append(self.run_of(t, k - 1))
            for f in self.PER_RUN:
                t.pop(f, None)
            t["result"], t["failures"] = "running", []
        t["_iteration"], t["_total"] = k, total

    def run_of(self, t, k):
        r = {"iteration": k}
        r.update({f: t[f] for f in self.PER_RUN if f in t})
        r["failures"] = list(r.get("failures") or [])
        return r

    def close(self, mode=None):
        """The run's end: each repeated test's last run joins its "iterations", and the test takes Xcode's verdict
        (retry on failure: its last run's; otherwise failed when any run failed) and all the runs' issues."""
        for t in self.tests:
            k = t.pop("_iteration", None)
            total = t.pop("_total", None)
            if k is None:
                continue
            runs = t.get("iterations", []) + [self.run_of(t, k)]
            t["iterations"] = runs
            t["repetition"] = {"mode": mode, "total": total}
            results = [r.get("result") for r in runs]
            if mode == "RunRetryOnFailure":
                t["result"] = results[-1]
            elif "failed" in results:
                t["result"] = "failed"
            t["duration"] = round(sum(float(r.get("duration") or 0) for r in runs), 6)
            t["failures"] = [f for r in runs for f in r.get("failures") or []]
            xf = [f for r in runs for f in r.get("expected_failures") or []]
            if xf:
                t["expected_failures"] = xf

    def finish(self, why=None):
        """The process ended (or was stopped): a test still running failed with `why`."""
        for t in self.tests:
            if t["result"] == "running":
                t["result"] = "failed"
                t["failures"].append({"file": None, "line": None, "message": why or "the test process ended during this test"})


# ---------------------------------------------------------------------------------------------------------------------
# Running

R_ST_RUN_START = re.compile(r"^\S+ Test run started\.\s*$")
R_ST_RUN_END = re.compile(r"^\S+ Test run with \d+ tests?\b.* (?:passed|failed)\b")


class SwtRuns:
    """Swift Testing's runs in a test process: how many started (runStarted) and ended (runEnded), from its event file
    (libsimswt, X86SIM_SWT_EVENTS) read as it grows. Without libsimswt (it could not be built: no Swift toolchain or
    SDK here, issue #114) or before its first event, from Swift Testing's console lines ("Test run started." ...
    "Test run with N tests ... passed/failed"), fed by line()."""

    def __init__(self, path):
        self.path, self.pos, self.buf = path, 0, b""
        self.ev_started = self.ev_ended = 0
        self.con_started = self.con_ended = 0

    def line(self, s):
        if R_ST_RUN_START.match(s):
            self.con_started += 1
        elif R_ST_RUN_END.match(s):
            self.con_ended += 1

    @property
    def started(self):
        return self.ev_started or self.con_started

    @property
    def ended(self):
        # the event file once it has a run (its runEnded is written before the console's last line); else the console
        return self.ev_ended if self.ev_started else self.con_ended

    def poll(self):
        if not self.path:
            return
        try:
            with open(self.path, "rb") as f:
                f.seek(self.pos)
                b = f.read()
        except OSError:
            return
        self.pos += len(b)
        *lines, self.buf = (self.buf + b).split(b"\n")
        for ln in lines:
            if b'"runStarted"' not in ln and b'"runEnded"' not in ln:
                continue
            try:
                k = next(iter(json.loads(ln)["event"]["kind"]), "")
            except (ValueError, KeyError, TypeError, AttributeError):
                continue
            if k == "runStarted":
                self.ev_started += 1
            elif k == "runEnded":
                self.ev_ended += 1

    def running(self):
        return self.started > self.ended


class Simctl:
    """The device's host/openurl requests through `x86sim-ctl simctl`'s internal JSON commands (core simctl.rs): a
    failure prints its message and exits with its status (SystemExit), as simctl's own commands do."""

    def __init__(self, dev):
        self.ctl = os.path.join(x86config.ROOT, "tools/launcher/target/release/x86sim-ctl")
        self.env = dict(os.environ, X86SIM_DEVICE=dev)

    def _run(self, args, timeout):
        r = subprocess.run([self.ctl, "simctl"] + args, env=self.env, capture_output=True, text=True, timeout=timeout)
        if r.returncode not in (0, 1) or (r.returncode == 1 and r.stderr.strip()):
            print(r.stderr.rstrip("\n"), file=sys.stderr)
            sys.exit(r.returncode)
        return r

    def request(self, cmd, timeout=60, **kw):
        """One request; its answer (a dict, ok or not)"""
        return json.loads(self._run(["_request", cmd, json.dumps(kw), "--timeout", str(timeout)], timeout + 30).stdout)

    def check(self, r, what):
        if not r.get("ok"):
            print("x86sim %s: %s" % (what, r.get("error", r)), file=sys.stderr)
            sys.exit(1)
        return r

    def app_info(self, bid):
        return json.loads(self._run(["_app", bid], 90).stdout)

    def pidof(self, bid, wait=0):
        """The running app's Darwin pid, or None"""
        r = self._run(["_pidof", bid, str(wait)], wait + 90)
        return int(r.stdout) if r.returncode == 0 else None


class Runner:
    def __init__(self, a):
        self.a = a
        self.dev = x86config.device()
        self.data = os.path.join(self.dev, "data")
        self.plat, self.rt = device_platform(self.dev)
        self.pname = PLATFORMS[self.plat]
        self.rtroot = runtime_root(self.rt)
        self.simctl = Simctl(self.dev)
        self.phone = (open(os.path.join(self.dev, "name")).read().strip()
                      if os.path.exists(os.path.join(self.dev, "name")) else os.path.basename(self.dev))
        self.work = os.path.join(self.data, "tmp", "x86sim-xctest", uuid.uuid4().hex[:8])
        os.makedirs(self.work, exist_ok=True)
        self.profraw = os.path.join(self.work, "profraw")
        self.out = a["out"] or os.path.join(x86config.get("X86SIM_SCRATCH"), "xctest",
                                            "%s-%s" % (self.phone, time.strftime("%Y%m%d-%H%M%S")))
        os.makedirs(self.out, exist_ok=True)
        self.installed = {}
        self.install_times = {}   # app -> (start, end) of its install (Xcode's "Installing built products")
        self.insert = ""
        try:
            for l in open(os.path.join(self.dev, "sim.env")):
                if l.startswith("DYLD_INSERT_LIBRARIES="):
                    self.insert = l.split("=", 1)[1].strip()
        except OSError:
            pass

    def say(self, msg):
        """x86sim test's progress lines (not as xcodebuild: it says none, unless --verbose)"""
        if not self.a["quiet"] and (not self.a["xcodebuild"] or self.a["verbose"]):
            print(msg, flush=True)

    def setup_platform(self):
        src = find_platform(self.pname, self.a["platform"])
        self.platforms = thin_platform(src, self.pname)
        self.pdev = os.path.join(self.platforms, self.pname + ".platform", "Developer")
        self.swt = None if os.environ.get("X86SIM_XCTEST_NO_SWT") else simswt(src, self.plat)

    def install(self, app):
        app = os.path.realpath(app)
        if app in self.installed:
            return self.installed[app]
        bid = bundle_id(app)
        self.say("Installing %s (%s)" % (os.path.basename(app), bid))
        t0 = time.time()
        r = subprocess.run([os.path.join(HERE, "appinstall.sh"), "install", app], capture_output=True, text=True,
                           env=dict(os.environ, X86SIM_DEVICE=self.dev))
        if r.returncode:
            raise RuntimeError("install %s failed: %s" % (app, (r.stderr or r.stdout).strip()[-500:]))
        path = self.simctl.app_info(bid)["Path"]
        self.installed[app] = (bid, path)
        self.install_times[app] = (t0, time.time())
        return bid, path

    def xcode_env(self):
        """What Xcode 27.2 adds to every test process's environment (its action log's "Environment variables"):
        unbuffered stdio (NSUnbufferedIO: print lands among XCTest's lines, not at the exit), the run destination, the
        Core Animation / SQLite / Swift backtrace settings. Left out: XCTestSessionIdentifier (XCTest then waits for
        Xcode's IDE session and exits: "Failed to establish connection to the IDE"), libRPAC's PERFC_* and
        XCTestBundleInjectPath (Xcode's performance-diagnostics libraries, not loaded here)."""
        if getattr(self, "_xcode_env", None) is None:
            import xcresult
            di = xcresult.device_info({"platform": self.plat, "device": self.dev, "runtime": self.rt,
                                       "phone": self.phone})
            self._xcode_env = {
                "NSUnbufferedIO": "YES", "TERM": "dumb",
                "RUN_DESTINATION_DEVICE_UDID": di["udid"], "RUN_DESTINATION_DEVICE_NAME": di["name"],
                "RUN_DESTINATION_DEVICE_PLATFORM_IDENTIFIER": di["platform"],
                "CA_ASSERT_MAIN_THREAD_TRANSACTIONS": "0", "CA_DEBUG_TRANSACTIONS": "0",
                "SQLITE_ENABLE_THREAD_ASSERTIONS": "1", "SWIFT_BACKTRACE": "enable=no",
                "APP_DISTRIBUTOR_ID_OVERRIDE": "com.apple.AppStore",
                "IDE_CHOSEN_LOGGING_METHOD": "1",
                # (Xcode 27.2 sets them without coverage too; with it, the profile's path: profile_env())
                "LLVM_PROFILE_FILE": "/dev/null", "__XPC_LLVM_PROFILE_FILE": "/dev/null"}
        return self._xcode_env

    def device_ids(self):
        """(model code, platform identifier) of the device, as a baseline's targetDevice names it"""
        import xcresult
        di = xcresult.device_info({"platform": self.plat, "device": self.dev, "runtime": self.rt, "phone": self.phone})
        return di["code"] or di["model"], di["platform"]

    def baseline(self, bundle):
        """(baselineFileRelativePath, baselineFileURL) of the test bundle's baseline for this machine and device"""
        rel = baseline_for(undv(bundle), *self.device_ids())
        return (rel, bundle.rstrip("/") + "/" + rel) if rel else None

    def scheme_info(self, targets):
        """What Xcode puts in every test process's XCTestConfiguration about the scheme (configuration()): the project's
        name (baseTestsURL), its products (DependentProductPaths of the .xctestrun, else each target's bundle and apps)
        by image name (symbolicationImageNames) and bundle id (bundleIDsForCrashReportEmphasis: the test bundles and
        apps, not UI test runners), its apps' bundle infos for UI tests (ApplicationBundleInfos: localizations and the
        supported orientations), XCTAutomationSupport's path."""
        paths = []
        for t in targets:
            deps = [self.local(x) for x in t.get("DependentProductPaths") or []]
            if not deps:
                host = self.local(t["TestHostPath"]) if t.get("TestHostPath") and kind_of(t) != "logic" else None
                b = t.get("TestBundlePath") or ""
                if host and b.startswith("__TESTHOST__/"):
                    b = os.path.join(host, b[len("__TESTHOST__/"):])
                else:
                    b = self.local(b) if b else None
                app = self.local(t["UITargetAppPath"]) if t.get("UITargetAppPath") else None
                deps = [x for x in (app, host, b) if x]
            paths += [x for x in deps if x not in paths and os.path.isdir(x)]
        names, bids, infos, apps = [], [], {}, {}
        for x in paths:
            try:
                with open(os.path.join(x, "Info.plist"), "rb") as f:
                    info = plistlib.load(f)
            except (OSError, ValueError, plistlib.InvalidFileException):
                info = {}
            exe = info.get("CFBundleExecutable") or os.path.splitext(os.path.basename(x))[0]
            if exe not in names:
                names.append(exe)
            bid = info.get("CFBundleIdentifier")
            if not bid:
                continue
            if not bid.endswith(".xctrunner") and bid not in bids:
                bids.append(bid)
            if x.endswith(".app"):
                apps[bid] = x
                locs = sorted(d[:-6] for d in os.listdir(x) if d.endswith(".lproj") and d != "Base.lproj")
                infos[bid] = Obj(["XCTApplicationBundleInfo", "NSObject"], {
                    "localizations": set(locs or [info.get("CFBundleDevelopmentRegion") or "en"]),
                    "info": {k: v for k, v in info.items() if k.startswith("UISupportedInterfaceOrientations")},
                    "infoUnprocessed": True})
        auto = os.path.join(self.rtroot, "Developer/Library/PrivateFrameworks/XCTAutomationSupport.framework")
        project = self.a.get("spm_project") or next((t["_container"] for t in targets if t.get("_container")), None)
        if not project:
            import xcresult
            project = xcresult.guess_project([{"name": t["_name"]} for t in targets])
        # NSSets, as Xcode archives them (XCTest's initWithCoder: refuses an NSArray there)
        return {"project": project, "image_names": set(names) or None, "bundle_ids": set(bids) or None,
                "bundle_infos": infos or None, "automation": dv(auto) if os.path.isdir(auto) else None,
                "app_deps": apps or None}

    def subst(self, s, host=None):
        s = s.replace("__TESTROOT__", dv(self.root)).replace("__PLATFORMS__", dv(self.platforms))
        if host:
            s = s.replace("__TESTHOST__", host)
        return s

    def local(self, s):
        """A product path of the .xctestrun on this machine."""
        return os.path.realpath(s.replace("__TESTROOT__", self.root).replace("__PLATFORMS__", self.platforms))

    def exists_in_device(self, p):
        if p.startswith(DV + "/"):
            return os.path.exists(undv(p))
        return os.path.exists(self.rtroot + p) or os.path.exists(p)

    def environment(self, t, host, products, test_env=True):
        """The test process's environment, as Xcode builds it from the .xctestrun (EnvironmentVariables +
        TestingEnvironmentVariables), with this machine's paths. DYLD_* also go as X86SIM_A64_GENV_* (the translator
        hands them to the guest as is): launchd_sim's own DYLD_INSERT_LIBRARIES (libsimshim) otherwise replaces the
        one FrontBoard passes for an app, and libXCTestBundleInject.dylib was never loaded."""
        env = {}
        env.update(t.get("EnvironmentVariables", {}))
        if test_env:
            env.update(t.get("TestingEnvironmentVariables", {}))
            # xcodebuild hands its own TEST_RUNNER_<NAME> variables to the test runner process as <NAME>
            env.update({k[len("TEST_RUNNER_"):]: v for k, v in os.environ.items()
                        if k.startswith("TEST_RUNNER_") and len(k) > len("TEST_RUNNER_")})
        env = {k: self.subst(str(v), host) for k, v in env.items()}
        pf, pl = dv(os.path.join(self.pdev, "Library")), dv(os.path.join(self.pdev, "usr/lib"))
        fw = [x for x in env.get("DYLD_FRAMEWORK_PATH", "").split(":") if x]
        lib = [x for x in env.get("DYLD_LIBRARY_PATH", "").split(":") if x]
        for x in (dv(products), pf + "/Frameworks", pf + "/PrivateFrameworks"):
            if x not in fw:
                fw.append(x)
        for x in (dv(products), pl):
            if x not in lib:
                lib.append(x)
        env["DYLD_FRAMEWORK_PATH"], env["DYLD_LIBRARY_PATH"] = ":".join(fw), ":".join(lib)
        ins = []
        for x in [y for y in env.get("DYLD_INSERT_LIBRARIES", "").split(":") if y]:
            # the simulator runtime's own libraries (Xcode names the Main Thread Checker by the runtime's path on
            # its machine, .../RuntimeRoot/usr/lib/libMainThreadChecker.dylib): the device's root is the runtime's
            if "/RuntimeRoot/" in x and not x.startswith(DV):
                x = x[x.index("/RuntimeRoot/") + len("/RuntimeRoot"):]
            if x.endswith("/libXCTestBundleInject.dylib") and not self.exists_in_device(x):
                x = pl + "/libXCTestBundleInject.dylib"   # Xcode copies it into the host app first
            if self.exists_in_device(x):
                ins.append(x)
        if kind_of(t) == "hosted" and not any(x.endswith("/libXCTestBundleInject.dylib") for x in ins):
            ins.insert(0, pl + "/libXCTestBundleInject.dylib")
            env.setdefault("XCInjectBundleInto", "unused")
        ins = [x for x in self.insert.split(":") if x] + [x for x in ins if x not in self.insert.split(":")]
        # a sanitizer build (Xcode's -enableAddressSanitizer / Thread / UndefinedBehavior): its runtime, which the
        # build copied into the bundle's (or its host app's) Frameworks, first in the process, as Xcode inserts it
        # (the xctest tool and the app are not linked with it: "Interceptors are not working")
        roots = [self.subst(t.get("TestBundlePath") or "", host)] + ([host] if host else [])
        for r in roots:
            r = undv(r) if r.startswith(DV) else r
            for rt in sorted(glob_dirs(os.path.join(r, "Frameworks"), "libclang_rt.*_dynamic.dylib")) if r else []:
                if dv(rt) not in ins:
                    ins.insert(0, dv(rt))
        if self.swt:   # Swift Testing's events (simswt): loads the platform's Testing.framework (DYLD_FRAMEWORK_PATH)
            ins.append(dv(self.swt))
        if ins:
            env["DYLD_INSERT_LIBRARIES"] = ":".join(ins)
        env.setdefault("OS_ACTIVITY_DT_MODE", "YES")
        for k, v in self.xcode_env().items():
            env.setdefault(k, v)
        env.update(self.profile_env(t["_name"]))
        for k in [k for k in env if k.startswith("DYLD_")]:
            env["X86SIM_A64_GENV_" + k] = env[k]
        return env

    def profile_env(self, name):
        """--coverage: where a process's LLVM profile goes, as Xcode sets it (<dir>/<id>-%p%c.profraw: one file per
        process, in continuous mode, so a process that is killed at the end still leaves its counters)"""
        if not self.a["coverage"]:
            return {}
        os.makedirs(self.profraw, exist_ok=True)
        f = "%s/%s-%%p%%c.profraw" % (dv(self.profraw), re.sub(r"[^A-Za-z0-9._-]", "_", name))
        # (Xcode 27.2 also asks a coverage run's processes to quit without sudden termination: their profiles are
        # written at exit)
        return {"LLVM_PROFILE_FILE": f, "__XPC_LLVM_PROFILE_FILE": f, "NSApplicationQuitWithoutSuddenTermination": "YES"}

    def write_config(self, name, data):
        p = os.path.join(self.work, name + ".xctestconfiguration")
        with open(p, "wb") as f:
            f.write(data)
        return dv(p)

    DONE_GRACE = 20      # s after XCTest's top suite ended with no Swift Testing run: an app that stays up
    RUN_END_GRACE = 2    # s after Swift Testing's runs ended: their last lines

    def session_config(self, stem, kind, make, queue=None):
        """The test process's configuration file (make(ide) -> its archive) and its IDE session (ide_session()) or
        None. An IDE session gets Xcode's configuration for one (configuration(ide=True)); with one, XCUIApplication
        has the IDE launch its app (IdeLaunches)."""
        want = self.ide_wanted()
        path = self.write_config(stem, make(want))
        ide = self.ide_session(stem, path, queue) if want else None
        if want and not ide:
            path = self.write_config(stem, make(False))
        return path, ide

    def restart_note(self):
        """xcodebuild's note on a relaunch (run_relaunching()), once, if one is waiting"""
        note, self._restart_note = getattr(self, "_restart_note", None), None
        if note:
            print(note, flush=True)

    def ide_wanted(self):
        """An IDE session, as Xcode runs tests (default; X86SIM_XCTEST_IDE=0: none, the configuration file and
        libsimshim's records), unless one already failed to open in this run (then none for the other targets)"""
        return os.environ.get("X86SIM_XCTEST_IDE", "1") != "0" and not getattr(self, "_ide_failed", False)

    def ide_failed(self, why):
        """No IDE session in this run: the targets run without one (a configuration file, libsimshim's records). Said
        once; as xcodebuild, not on its own output (Xcode has no such line): in the stand-in's notes, else stderr."""
        self._ide_failed = True
        msg = "x86sim test: no IDE session with testmanagerd (%s): tests run without one" % why
        notes = os.environ.get("X86SIM_XCODEBUILD_NOTES")
        if self.a["xcodebuild"] and notes:
            with open(notes, "a") as f:
                f.write(msg + "\n")
        elif not self.a["xcodebuild"] or self.a["verbose"]:
            print(msg, file=sys.stderr)

    def testmanagerd_socket(self, wait=30.0):
        """testmanagerd's IDE socket in the device (launchctl getenv TESTMANAGERD_SIM_SOCK), or None. Right after a
        boot launchd may not have set it up yet and launchctl's first run in a phone is a cold translation (seconds),
        so it is asked again until `wait` seconds have gone (each answer waited for up to 20 s)"""
        lc = os.path.join(self.rtroot, "bin", "launchctl")
        end = time.monotonic() + wait
        n = 0
        while True:
            n += 1
            out = os.path.join(self.work, "tmsock-%d.txt" % n)
            self.simctl.check(self.simctl.request(
                "spawn", timeout=60, path=dv(lc), args=["getenv", "TESTMANAGERD_SIM_SOCK"], env={},
                stdout=os.path.relpath(out, self.data)), "spawn launchctl")
            t = time.monotonic() + 20
            while not os.path.exists(out + ".exit") and time.monotonic() < t:
                time.sleep(0.1)
            try:
                found = [ln for ln in open(out, errors="replace").read().splitlines() if ln.startswith("/")]
            except OSError:
                found = []
            if found:
                return found[-1]
            if time.monotonic() >= end:
                return None
            time.sleep(1.0)

    def ide_session(self, stem, config, queue=None):
        """X86SIM_XCTEST_IDE=1: Xcode's IDE session with the device's testmanagerd (host/ideagent: Apple's DTX and
        XCTest classes in the phone, over testmanagerd's TESTMANAGERD_SIM_SOCK socket): the agent is started and its
        session opened; {"uuid", "events" (its JSON lines: every message XCTest sends the IDE), "pidfile" (the runner's
        pid goes there)}, or None. queue: a parallel worker's (run_driven(): the workers' shared queue directory)"""
        if not self.ide_wanted():
            return None
        agent = os.environ.get("X86SIM_IDEAGENT") or os.path.join(ROOT, "host", "ideagent", "arm64" if self.plat == "ios"
                                                                  else "arm64-" + self.plat, "ideagent")
        if not os.path.isfile(agent):
            self.ide_failed("no agent at %s" % agent)
            return None
        if not getattr(self, "_tm_sock", None):
            self._tm_sock = self.testmanagerd_socket(wait=45.0)   # (over 10 s right after the test app's install on a loaded host)
            if not self._tm_sock:
                self.ide_failed("testmanagerd has no socket: TESTMANAGERD_SIM_SOCK")
                return None
        sid = str(uuid.uuid4()).upper()
        ldir = os.path.join(self.work, stem + ".ide-launch")   # (the apps the UI tests launch: IdeLaunches)
        shutil.rmtree(ldir, ignore_errors=True)
        os.makedirs(ldir)
        events = os.path.join(self.out, stem + ".ide.jsonl")   # (kept beside the results: the work dir goes)
        pidfile = os.path.join(self.work, stem + ".ide.pid")
        # (spawn's stdout is a device path relative to the data directory: the log goes beside the results afterwards)
        alog = os.path.join(self.work, stem + ".ide.log")
        for f in (events, pidfile):
            try:
                os.unlink(f)
            except OSError:
                pass
        open(alog, "w").close()
        core = os.path.join(self.pdev, "Library/PrivateFrameworks/XCTestCore.framework/XCTestCore")
        fw = ":".join(dv(os.path.join(self.pdev, x)) for x in ("Library/Frameworks", "Library/PrivateFrameworks"))
        self.simctl.check(self.simctl.request(
            "spawn", path=dv(agent), args=[self._tm_sock, sid, dv(core), config if config.startswith(DV) else dv(config), "--pidfile", dv(pidfile)],
            env=dict({"DYLD_FRAMEWORK_PATH": fw, "IDEAGENT_EVENTS": dv(events), "IDEAGENT_LAUNCH": dv(ldir)},
                     **({"IDEAGENT_QUEUE": dv(queue)} if queue else {}),
                     **({"IDEAGENT_DEBUG": "1"} if os.environ.get("IDEAGENT_DEBUG") else {})),
            stdout=os.path.relpath(alog, self.data)),
            "spawn IDE agent")
        end = time.monotonic() + 30
        while time.monotonic() < end:
            if "ready " in open(alog, errors="replace").read():
                return {"uuid": sid, "events": events, "pidfile": pidfile, "log": alog, "launch_dir": ldir}
            if os.path.exists(alog + ".exit"):   # (the agent ended: no session, e.g. testmanagerd unreachable)
                break
            time.sleep(0.1)
        try:
            shutil.copyfile(alog, os.path.join(self.out, os.path.basename(alog)))
        except OSError:
            pass
        self.ide_failed("the session did not open: %s" % os.path.join(self.out, os.path.basename(alog)))
        return None

    def wait(self, parser, outf, timeout, alive, raw, label=None, kill=None, locate=None, events=None,  # noqa: C901
             driven=None):
        """Follow the test process's output file until XCTest's top suite ended and the process is gone, the process
        ended, or the time is up. Returns 'done', 'exited' or 'timeout'. XCTest runs a target's Swift Testing tests
        after its own (issue #99): once Swift Testing's run started (`events`, libsimswt, or its console lines when
        libsimswt is not there: issue #114), the run is done only when every run that started has ended. driven: a
        parallel worker's (the IDE hands it its tests): no top suite ends; done when the IDE told it to shut down and it
        ended (driven() true), else it crashed ("exited")."""
        pos, buf = 0, b""
        start = time.monotonic()
        end = start + timeout
        last_alive, gone_since, done_at = 0.0, None, None
        swt = SwtRuns(events)
        verbose, quiet = self.a["verbose"], self.a["quiet"]
        # xcodebuild prints all of a test process's output, not x86Sim's own lines (libsimshim, the translator)
        xb = bool(self.a["xcodebuild"])
        while True:
            try:
                with open(outf, "rb") as f:
                    f.seek(pos)
                    b = f.read()
            except OSError:
                b = b""
            if b:
                pos += len(b)
                raw.write(b)
                buf += b
                *lines, buf = buf.split(b"\n")
                for l in lines:
                    # (XCTest in an IDE session marks its output for the IDE; Xcode's console has none of the marks)
                    s = l.decode(errors="replace").rstrip("\r").replace("XCTestOutputBarrier", "")
                    swt.line(s)
                    if R_ALLOWANCE_LOG.match(s):
                        continue   # XCTest's os_log copy of the line below (Xcode's console has it once)
                    m = R_UNLOCATED.match(s)
                    if m and locate:
                        # a thrown error: XCTest finds no location in-process here ("<unknown>:0"); Xcode's console has
                        # the throw's file:line, which the stack libsimswt kept for the issue gives (throw_location())
                        loc = locate(m.group(1), m.group(2))
                        if loc:
                            new = "%s:%d: error: -[%s %s] : %s" % (loc[0], loc[1], m.group(1), m.group(2), m.group(3))
                            parser.rewrites[s] = new   # (the result bundle's copy of the output too)
                            s = new
                    m = R_UNLOCATED_XFAIL.match(s)
                    if m and locate:   # (the same for an XCTExpectFailure matched by a thrown error: file name only)
                        loc = locate(m.group(1), m.group(2), True)
                        if loc:
                            new = "%s:%d: %s" % (os.path.basename(loc[0]), loc[1], s)
                            parser.rewrites[s] = new
                            s = new
                    m = R_ALLOWANCE.match(s)
                    if m and kill and not getattr(parser, "hung", None):
                        # past its execution time allowance: Xcode ends the test process (after a spindump) and
                        # relaunches it with the tests left (run_relaunching)
                        parser.hung = m.group(3)
                        try:
                            kill()
                        except (SystemExit, RuntimeError, OSError):
                            pass
                    own = parser.line(s)
                    if own:
                        self.restart_note()
                    if (self.a.get("multi") or self.a.get("_parallel_now")) and xb:
                        # xcodebuild on several destinations: a line per suite start and test end, on the device
                        if not quiet and own:
                            out = multi_line(s, label or self.phone,
                                             self.a.get("_parallel_now") or self.a.get("worker_child"))
                            if out and self.a.get("_parallel_now") and not self.a.get("multi"):
                                # (Xcode 27.2 prints parallel workers' lines after its own closing block and
                                # "Testing started": xcodebuild_report() prints them)
                                PARALLEL_LINES.append(out)
                            elif out:
                                print(out, flush=True)
                    elif not quiet and (verbose or own or (xb and not X86SIM_LINE.match(s))):
                        print(s, flush=True)
                    m = R_LAUNCH.match(s) if xb and not quiet else None
                    if m and m.group(1) == getattr(parser, "ui_bid", None):
                        launch_parameters_lines()   # (Xcode launches the UI tests' target app: its IDE logs it)
                if parser.done and done_at is None:
                    done_at = time.monotonic()
            now = time.monotonic()
            if now - last_alive > 2:
                last_alive = now
                if not alive():
                    gone_since = gone_since or now
                    if now - gone_since > 1.5:   # its last writes are in the file
                        if not b:
                            swt.poll()   # (a process gone during Swift Testing's run crashed: "exited")
                            if driven:
                                return "done" if driven() else "exited"
                            return "done" if parser.done and not swt.running() else "exited"
                else:
                    gone_since = None
            if done_at and not driven:
                swt.poll()
                if swt.running():
                    done_at = now   # Swift Testing's run after XCTest's (no limit but the target's timeout)
                elif now - done_at > (self.RUN_END_GRACE if swt.started else self.DONE_GRACE):
                    return "done"   # finished but still running (an app that stays up): stopped below
            if now > end:
                return "timeout"
            if pos == 0 and now - start > START_SILENCE:
                return "silent"   # alive, but not a line since its launch: XCTest prints within seconds of starting
            time.sleep(0.2)

    def keep_partial(self, parser, res, read, events, issues, stem):
        """A target's run stopped on an error before its end (issue #110: the device did not answer while the test
        process ran): what it already finished is kept. Swift Testing's outcomes come from its event file (libsimswt),
        which the normal path reads only after the wait; read here when it was not, so the report has them and not
        only the console's rows. The run is marked incomplete; a test still running (with no testEnded, e.g. no
        runEnded yet) fails with the error. res["error"] stays: the target fails."""
        if not read:
            try:
                parser.swift_testing(events, os.path.join(self.out, stem + ".swt.jsonl"), self.root)
                parser.issue_stacks(issues, os.path.join(self.out, stem + ".issues.jsonl"), self.root)
            except (OSError, ValueError, subprocess.SubprocessError) as e:   # the report keeps the console's rows
                print("x86sim test: Swift Testing's events not read: %s" % e, file=sys.stderr)
        if parser.tests:
            res["incomplete"] = True
        parser.finish("the run did not complete: %s" % res["error"])

    def run_parallel(self, t):
        """Parallel testing (xcodebuild -parallel-testing-enabled YES, the .xctestrun's ParallelizationEnabled): the
        target's XCTest classes split over workers, each a test process of its own running its classes, as Xcode's
        workers do. Here the workers share the device: logic tests (the xctest tool) run at once, up to
        --parallel-workers; tests hosted in an app (one copy per device) run one worker after another. The classes
        come from the bundle itself (libsimshim: X86SIM_XCTEST_ENUMERATE). The result is the target's, as one run."""
        sel = selection(t, self.a["only"], self.a["skip"], self.names, bool(self.a["xcodebuild"]))
        if sel is None:
            return None
        if sel[0]:   # a selection of tests: they run as chosen, in one process
            return self.run_target(t)
        if kind_of(t) == "logic" and self.ide_wanted():   # (Xcode 27.2: the IDE hands the classes out)
            r = self.run_driven(t)
            if r is not None:
                return r
        listing = os.path.join(self.work, "%s.classes" % re.sub(r"[^A-Za-z0-9._-]+", "_", t["_name"]))
        quiet = self.a["quiet"]
        self.a["quiet"] = True
        try:
            r0 = self.run_target(t, worker=0, extra_env={"X86SIM_XCTEST_ENUMERATE": dv(listing)})
        finally:
            self.a["quiet"] = quiet
        for f in (r0 or {}).get("log"), (r0 or {}).get("session_log"):   # the listing run's files: not a run
            if f and os.path.exists(f):
                os.unlink(f)
        try:
            rows = [ln.split() for ln in open(listing).read().splitlines() if ln.strip()]
        except OSError:
            rows = []
        classes = [(r[0].split(".")[-1], int(r[1])) for r in rows if len(r) >= 2]   # (then its tests' names)
        n = max(1, int(self.a.get("parallel_workers") or 2))
        # (xcodebuild runs a single class on a worker too: its console is the workers')
        if not classes or ((len(classes) < 2 or n < 2) and not self.a["xcodebuild"]):
            return self.run_target(t)
        groups = [[] for _ in range(min(n, len(classes)))]
        load = [0] * len(groups)
        for c, k in sorted(classes, key=lambda x: -x[1]):   # the biggest classes first, each to the lightest worker
            i = load.index(min(load))
            groups[i].append(c)
            load[i] += k
        t0 = time.monotonic()
        self.a["_parallel_now"] = True
        try:
            if kind_of(t) == "logic":   # (no IDE session: the classes split here, the workers at once)
                import concurrent.futures
                with concurrent.futures.ThreadPoolExecutor(max_workers=len(groups)) as ex:
                    runs = list(ex.map(lambda ig: self.run_target(t, worker=ig[0] + 1, classes=ig[1]), enumerate(groups)))
            else:
                runs = self.run_on_clones(t, groups)
        finally:
            self.a["_parallel_now"] = False
        return self.merge_workers(groups, runs, t0)

    def merge_workers(self, groups, runs, t0):
        """The parallel workers' runs (each worker's classes in groups) as the target's one result"""
        groups = [g for g, r in zip(groups, runs) if r]
        runs = [r for r in runs if r]
        if not runs:
            return None
        res = dict(runs[0])
        mine = [(k, x) for k, r in enumerate(runs) for x in r["tests"]]
        mine.sort(key=lambda kx: (kx[1].get("started") or 0))
        res["tests"] = [x for _, x in mine]
        res["attachments"] = [x for r in runs for x in r.get("attachments") or []]
        res["logs"] = [r["log"] for r in runs]
        res["rewrites"] = {k: v for r in runs for k, v in (r.get("rewrites") or {}).items()}
        # each worker: its classes, its process (the action log's section per test process: its own output, its own
        # tests, as indexes into the target's), its launch (the "Launch actions" and coverage's profile directories)
        res["workers"] = [{"classes": g, "pid": r.get("pid"), "log": r["log"], "device": r.get("device_name"),
                           "session_log": r.get("session_log"), "process": r.get("process"),
                           "started": r.get("started"), "duration": r.get("duration"), "rewrites": r.get("rewrites"),
                           "tests": [i for i, (k, _) in enumerate(mine) if k == w]}
                          for w, (g, r) in enumerate(zip(groups, runs))]
        if all(r.get("launch") for r in runs):
            res["launches"] = [r["launch"] for r in runs]
        res["duration"] = round(time.monotonic() - t0, 3)
        errs = [r["error"] for r in runs if r.get("error")]
        if errs:
            res["error"] = "; ".join(errs)
        else:
            res.pop("error", None)
        res["result"] = "failed" if errs or any(x["result"] == "failed" for x in res["tests"]) else "passed"
        return res

    def run_driven(self, t):
        """Parallel logic tests as Xcode 27.2 runs them (its scheduling.log: "Parallelization enabled; test execution
        driven by the IDE"): xctest workers on one clone of the device ("Clone 1 of <device>"), each with an IDE session
        of its own (host/ideagent's queue): the first one's parallelizable groups (its classes, then Swift Testing's
        placeholder) handed out a group at a time to whichever worker is free; the next worker is asked for once the
        groups are known (Xcode: from its worker provider), and gets none when the first one already took them all
        (Xcode cancels it while it bootstraps: launched, no tests). The device itself stands for the clone: logic tests
        install nothing on it. Without an IDE session (it did not open) the first worker runs the target's tests itself."""
        import concurrent.futures
        n = max(1, int(self.a.get("parallel_workers") or 2))
        q = os.path.join(self.work, re.sub(r"[^A-Za-z0-9._-]+", "_", t["_name"]) + ".queue")
        shutil.rmtree(q, ignore_errors=True)
        os.makedirs(q)
        dev0 = self.a.get("console_device")
        if not dev0:
            self.a["console_device"] = "Clone 1 of %s" % self.phone
        t0 = time.monotonic()
        self.a["_parallel_now"] = True
        try:
            with concurrent.futures.ThreadPoolExecutor(max_workers=n) as ex:
                futs = [ex.submit(self.run_target, t, worker=1, queue=q)]
                end = time.monotonic() + self.a["timeout"]
                while not futs[0].done() and not os.path.exists(os.path.join(q, "groups.archive")):
                    if time.monotonic() > end:
                        break
                    time.sleep(0.2)
                try:
                    ngroups = len([x for x in open(os.path.join(q, "groups.txt")).read().splitlines() if x.strip()])
                except OSError:
                    ngroups = 0
                for i in range(2, min(n, ngroups) + 1):
                    futs.append(ex.submit(self.run_target, t, worker=i, queue=q))
                runs = [f.result() for f in futs]
        finally:
            self.a["_parallel_now"] = False
            self.a["console_device"] = dev0
        if not runs[0] or not runs[0].get("queue"):
            return runs[0]   # (no IDE session after all: worker 1 ran the target's tests itself)
        try:   # (kept beside the results: the work dir goes)
            shutil.copyfile(os.path.join(q, "log.txt"), os.path.join(self.out, os.path.basename(q) + ".log"))
        except OSError:
            pass
        given = {}   # each worker's groups, from the scheduler's log (ideagent: "<time> <pid> dispatch <group>")
        sched = []
        try:
            for ln in open(os.path.join(q, "log.txt"), errors="replace"):
                p = ln.rstrip("\n").split(" ", 3)
                if len(p) >= 3:
                    sched.append(p)
                if len(p) == 4 and p[2] == "dispatch":
                    m = re.search(r'\[\"?([^"\]]+)', p[3])
                    given.setdefault(p[1], []).append(m.group(1) if m else p[3])
        except OSError:
            pass
        groups = [[c for c in given.get(str((r or {}).get("pid")), []) if not c.startswith("__SwiftTesting")]
                  for r in runs]
        for r in runs[1:]:   # (a worker that ran nothing: Xcode cancelled it while it bootstrapped, so no profile)
            if r and not r.get("tests") and r.get("pid") and self.a["coverage"]:
                for f in glob.glob(os.path.join(self.profraw, "*-%s*.profraw" % r["pid"])):
                    os.unlink(f)
        for r in runs:
            if r:
                r["device_name"] = self.a.get("console_device") or "Clone 1 of %s" % self.phone
        res = self.merge_workers(groups, runs, t0)
        if res:
            res["schedule"] = sched   # (the scheduling.log's lines: xcresult.scheduling_log())
            try:   # (the groups as the first worker answered them, in its order)
                res["schedule_groups"] = [x for x in open(os.path.join(q, "groups.txt"), errors="replace").read()
                                          .splitlines() if x.strip()]
            except OSError:
                res["schedule_groups"] = []
            res["driven"] = True
        return res

    def run_on_clones(self, t, groups):
        """Workers of a target hosted in an app (one copy per device): the first on this device, each other on a
        clone of it, as Xcode clones the simulator ("Clone 1 of iPhone 18 Pro"): booted phones of the same model and
        OS from an x86sim pool of this device's (x86sim pool up / take: memory permitting), leased for this run and
        stopped after it. A worker without a clone runs here after the others."""
        model = (open(os.path.join(self.dev, "model")).read().strip() if os.path.exists(os.path.join(self.dev, "model"))
                 else "")
        ver = (self.rt.split("-") + ["", ""])[1]
        pool = "xct-%s" % re.sub(r"[^A-Za-z0-9_-]+", "-", self.phone)
        x = os.path.join(ROOT, "cli", "x86sim")
        clones = []
        # --parallel-clones-only: every worker on a clone, as Xcode (the device itself runs none; one boot more)
        want = len(groups) if self.a.get("clones_only") else len(groups) - 1
        if want > 0 and model:
            subprocess.run([x, "pool", "up", str(want), "--pool", pool, "--model", model] +
                           (["--os", ver] if ver else []), capture_output=True, text=True)
            for _ in range(want):
                r = subprocess.run([x, "pool", "take", "--pool", pool, "--pid", str(os.getpid()), "--wait", "120",
                                    "--reset", "apps"], capture_output=True, text=True)
                name = r.stdout.strip().splitlines()[-1] if r.returncode == 0 and r.stdout.strip() else None
                if not name or not device_path(name):
                    break
                clones.append(name)
        if len(groups) > 1 and not clones:
            self.say("x86sim test: no clone of %s could be booted: the workers run here one after another" % self.phone)
        import concurrent.futures
        work = tempfile.mkdtemp(prefix="workers-", dir=x86config.get("X86SIM_SCRATCH"))

        def on_clone(i, name, g):
            js = os.path.join(work, "%d.json" % i)
            label = "Clone %d of %s" % (i, self.phone)
            cmd = [sys.executable, os.path.abspath(__file__)] + strip_args(
                ORIG_ARGV, ("--also-on", "--result-bundle", "--json", "--junit", "--out", "--only-testing",
                            "--skip-testing", "--parallel-workers", "--max-concurrent-destinations"),
                drop=("--parallel-testing", "--multi-child", "--record-baselines"))
            cmd += ["--parallel-testing=NO", "--json", js, "--out", os.path.join(self.out, "clone%d" % i),
                    "--console-device", label, "--worker-child"]
            for c in g:
                cmd += ["--only-testing", "%s/%s" % (t["_name"], c)]
            subprocess.run(cmd, env=dict(os.environ, X86SIM_DEVICE=device_path(name)))
            try:
                with open(js) as f:
                    sm = json.load(f)
                r = next((r for r in sm["targets"] if r["name"] == t["_name"]), None)
                if r:
                    r["device_name"] = label   # (the scheduling log's worker: "Clone 1 of <phone>")
                return r
            except (OSError, ValueError, KeyError):
                return None
        here = 0 if self.a.get("clones_only") and clones else 1   # groups run on the device itself, first
        try:
            with concurrent.futures.ThreadPoolExecutor(max_workers=len(clones) + 1) as ex:
                futs = [ex.submit(on_clone, i + 1, name, groups[i + here]) for i, name in enumerate(clones)
                        if i + here < len(groups)]
                runs = [self.run_target(t, worker=1, classes=groups[0])] if here else []
                runs += [f.result() for f in futs]
            for i, g in enumerate(groups[len(clones) + here:], len(clones) + here + 1):   # no clone for them: here
                runs.append(self.run_target(t, worker=i, classes=g))
        finally:
            for name in clones:
                subprocess.run([x, "pool", "release", name, "--pool", pool, "--reset", "none"], capture_output=True)   # (stopped next: no reset racing the stop)
            if clones:   # Xcode deletes its clones: the phones stop (the pool's template stays for the next run)
                subprocess.run([x, "pool", "down", "--pool", pool], capture_output=True)
            shutil.rmtree(work, ignore_errors=True)
        return runs

    def enumerate(self, targets, t0):
        """xcodebuild -enumerate-tests: each selected target's XCTest tests (libsimshim lists the bundle's classes
        and their tests: X86SIM_XCTEST_ENUMERATE), enabled or not by the selection, sorted by name as Xcode 27.2;
        nothing runs. Swift Testing tests are not listed."""
        tree = []
        self.enum_diag = []
        for t in targets:
            sel = selection(t, self.a["only"], self.a["skip"], self.names, bool(self.a["xcodebuild"]))
            if sel is None:
                continue
            listing = os.path.join(self.work, "%s.tests" % re.sub(r"[^A-Za-z0-9._-]+", "_", t["_name"]))
            swt_listing = listing + ".swt"
            env = {"X86SIM_XCTEST_ENUMERATE": dv(listing)}
            if self.swt:   # (libsimswt lists the Swift Testing tests: Testing's own entry point, "listTests")
                env["X86SIM_SWT_LIST"] = dv(swt_listing)
            # (xcodebuild shows what the processes it launches to list the tests print: a UI runner's "Running
            # tests...", the runtime's warnings; x86sim test alone keeps quiet)
            quiet, self.a["quiet"] = self.a["quiet"], self.a["quiet"] or not self.a["xcodebuild"]
            try:
                r0 = self.run_target(t, rerun=[], extra_env=env)
            finally:
                self.a["quiet"] = quiet
            # the listing process's output and XCTest's debug log: the result bundle's diagnostics, as Xcode keeps them
            # for a listing (<Target>-<UUID>/: Session-...log, StandardOutputAndStandardError.txt)
            self.enum_diag.append({"name": t["_name"], "log": (r0 or {}).get("log"),
                                   "session_log": (r0 or {}).get("session_log"), "started": (r0 or {}).get("started")})
            try:
                rows = [ln.split() for ln in open(listing).read().splitlines() if ln.strip()]
            except OSError:
                rows = []
            swt = []
            try:
                for ln in open(swt_listing):
                    try:
                        j = json.loads(ln)
                    except ValueError:
                        continue
                    if j.get("kind") == "test" and isinstance(j.get("payload"), dict):
                        swt.append(j["payload"])
            except OSError:
                pass
            only, skip = sel

            def norm(x):
                return re.sub(r"\(\)$", "", x)

            def match(ids, path):   # a selection's identifier names this test or a suite / class above it
                for i in ids:
                    p = [norm(x) for x in i.split("/") if x]
                    if p and [norm(x) for x in path[:len(p)]] == p:
                        return True
                return False
            root = {"children": {}}

            def add(path, kind):   # path under the target: [class / suite ..., test]
                node = root
                for k, part in enumerate(path):
                    last = k == len(path) - 1
                    node = node["children"].setdefault(part, {
                        "name": part, "children": {},
                        "kind": kind if last else ("class" if k == 0 else "suite")})
                if not node["children"]:
                    node["disabled"] = bool((only and not match(only, path)) or match(skip, path))
            for r in rows:   # XCTest: class, its tests (a Swift class, Module.Class: tests named with "()", as Xcode)
                full, cls = r[0], r[0].split(".")[-1]
                for x in r[2:]:
                    add([cls, x + ("()" if "." in full else "")], "test")
            mods = {t["_name"]} | set(t.get("_modules", ()))
            for p in swt:   # Swift Testing: suites (nested: "suite") and functions, from their ids
                comps = [c for c in (p.get("id") or "").split("/") if c]
                if comps and re.search(r"\.swift:\d+:\d+$", comps[-1]):
                    comps = comps[:-1]   # (a function's id ends with its source location)
                if not comps or "." not in comps[0] or comps[0].split(".", 1)[0] not in mods:
                    continue
                comps[0] = comps[0].split(".", 1)[1]
                if p.get("kind") == "suite":
                    node = root
                    for k, part in enumerate(comps):
                        node = node["children"].setdefault(part, {"name": part, "children": {},
                                                                  "kind": "class" if k == 0 else "suite"})
                else:
                    add(comps, "test")

            def finish(node):   # sorted children (ASCII, as Xcode), a class / suite disabled when all its tests are
                kids = [finish(c) for _, c in sorted(node["children"].items())]
                out = {"name": node["name"], "kind": node["kind"], "children": kids}
                out["disabled"] = all(c["disabled"] for c in kids) if kids else bool(node.get("disabled"))
                if node["kind"] == "test" and not kids:
                    out.pop("children")
                return out
            tree.append({"name": t["_name"], "kind": "target",
                         "children": [finish(c) for _, c in sorted(root["children"].items())]})
        tree.sort(key=lambda x: x["name"])
        import xcresult
        info = xcresult.xctestrun_info({"xctestrun": self.a.get("xctestrun")}, self.root) if self.a.get("xctestrun") else {}
        s = summary(self, [], t0)
        s["result"] = "passed"
        s["enumeration_diagnostics"] = self.enum_diag
        s["enumeration"] = {"plan": info.get("plan") or info.get("scheme") or info.get("project") or
                            self.a.get("spm_project") or "Tests",
                            "targets": tree, "style": self.a["enum_style"], "format": self.a["enum_format"],
                            "output": self.a["enum_output"]}
        return s

    def spindump(self, pid, out):
        """What Xcode's spindump of a test past its allowance holds, as near as x86Sim has it: the translator's sampler
        on the test process for 2 s (x86sim profile --format text; a test asleep has no samples, as Xcode's own then
        reads "No samples")"""
        try:
            subprocess.run([os.path.join(ROOT, "cli", "x86sim"), "profile", self.dev, str(pid), "--secs", "2",
                                "--format", "text", "--out", out], capture_output=True, text=True, timeout=60)
            if not os.path.exists(out) or not os.path.getsize(out):
                with open(out, "w") as f:   # (nothing sampled: Xcode's spindump then reads the same)
                    f.write("No samples\n")
        except (OSError, subprocess.SubprocessError):
            with open(out, "w") as f:
                f.write("No samples\n")

    def throw_site(self, issues, cls, name, expected=False):
        """(file, line) of the last issue recorded without a location for -[cls name] (libsimswt's issue stacks, as
        issue_stacks() reads them): where the error was thrown, else None"""
        try:
            with open(issues, encoding="utf-8", errors="replace") as f:
                lines = f.read().splitlines()
        except OSError:
            return None
        short = "-[%s %s]" % (cls.split(".")[-1], name)
        for ln in reversed(lines):
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            if e.get("test") in (short, "-[%s %s]" % (cls, name)) and not e.get("file") and \
                    bool(e.get("expected")) == expected:
                return throw_location(e.get("frames") or [], self.root)
        return None

    def run_relaunching(self, t, **kw):
        """A target's run, relaunched after its test process crashed with the tests it had not run yet, as Xcode
        ("Restarting after unexpected exit, crash, or test timeout; summary will include totals from previous
        launches."): the crashed test failed ("Crash: ..."), the runs are one result (logs per launch)"""
        r = self.run_target(t, **kw)
        runs = [r] if r else []
        while r and r.get("crashed") and r.get("planned") and len(runs) < 100:
            # (planned names have no module: "-[CrashProbe testB_crash]")
            done = {"%s %s" % (x["class"].split(".")[-1], x["name"]) for x in (y for q in runs for y in q["tests"])}
            left = []
            for p in r["planned"]:
                m = re.match(r"^-\[(\S+) (\S+)\]$", p)
                if m and "%s %s" % (m.group(1).split(".")[-1], m.group(2)) not in done:
                    left.append("%s/%s" % (m.group(1).split(".")[-1], m.group(2)))
            if not left and not r.get("hung"):
                break   # (after a hang Xcode relaunches even with no test left: its process runs none, Xcode 27.2)
            if not self.a["quiet"]:
                if r.get("hung") and self.a["xcodebuild"]:   # (xcodebuild's note after a test timeout)
                    print("\n\n*** If you believe this error represents a bug, please attach the result bundle at %s\n"
                          % (os.path.abspath(self.a["result_bundle"]) if self.a.get("result_bundle") else self.out),
                          flush=True)
                # (printed as the relaunched process's tests begin: what it logs at its launch comes first, Xcode 27.2)
                self._restart_note = ("\nRestarting after unexpected exit, crash, or test timeout; summary will "
                                      "include totals from previous launches.\n")
            # (Xcode relaunches with the run's own selection, the tests that ran skipped: a suite whose tests all ran
            # still starts and ends, empty, Xcode 27.2's probe-hang)
            ran = sorted({"%s/%s" % (x["class"].split(".")[-1], x["name"]) for q in runs for x in q["tests"]})
            r = self.run_target(t, rerun=left, rerun_skip=ran, launch=len(runs), **kw)
            self.restart_note()
            if r:
                runs.append(r)
        if len(runs) < 2:
            return r if not runs else runs[0]
        res = dict(runs[-1])   # Xcode's action log: the last launch's process (its test results: every launch's)
        res["started"] = runs[0].get("started")
        res["tests"] = [x for q in runs for x in q["tests"]]
        res["logs"] = [q["log"] for q in runs]
        res["rewrites"] = {k: v for q in runs for k, v in (q.get("rewrites") or {}).items()}
        res["launches"] = [q.get("launch") for q in runs if q.get("launch")]
        res["relaunched"] = True   # (one process section of the launches' joined output: xcresult.output())
        res["attachments"] = [x for q in runs for x in q.get("attachments") or []]
        res["duration"] = round(sum(float(q.get("duration") or 0) for q in runs), 3)
        res.pop("crashed", None)
        res.pop("planned", None)
        errs = [q["error"] for q in runs if q.get("error")]
        if errs:
            res["error"] = "; ".join(errs)
        res["result"] = "failed" if errs or any(x["result"] == "failed" for x in res["tests"]) else "passed"
        return res

    def run_repeated(self, t):
        """A target with -test-repetition-relaunch-enabled: each repetition a new test process, as Xcode relaunches it
        ("Running tests repeatedly N times."): fixed iterations run it N times, until-failure until a test fails,
        retry-on-failure again while a test fails (all of them, as Xcode); the runs are kept per test as in-process
        repetitions ("iterations", Xcode's verdicts; none when it ran once)."""
        rep = repetition(self.a, t)
        relaunch = self.a.get("relaunch") or (not repetition(self.a) and
                                              (t.get("TestRepetitionPolicy") or {}).get("XCTRepeatInNewRunnerProcess"))
        if not (rep and relaunch):
            if self.a.get("parallel") or (self.a.get("parallel") is None and t.get("ParallelizationEnabled")):
                return self.run_parallel(t)
            return self.run_relaunching(t)
        mode, total, name = rep
        if selection(t, self.a["only"], self.a["skip"], self.names, bool(self.a["xcodebuild"])) is None:
            return None   # not selected
        # xcodebuild's line for each kind, once (the stand-in prints it where xcodebuild does: before "Writing result
        # bundle at path:", for every repetition run)
        if not self.a["quiet"] and not self.a.get("xcodebuild") and not getattr(self, "_noted", False):
            self._noted = True
            note = {3: "Running tests repeatedly %d times." % total,
                    1: "Running tests multiple times until a failure occurs. Running tests repeatedly up to %d times." % total,
                    2: "Retrying tests on failure. Running tests repeatedly up to %d times." % total}[mode]
            if mode != 3 and not self.a.get("iterations"):
                note += " Pass -test-iterations also to override the default of running up to %d times." % total
            print(note, flush=True)
        runs = []
        for k in range(1, total + 1):
            r = self.run_target(t, iteration=k)
            if r is None:
                break
            runs.append(r)
            failed = [x for x in r["tests"] if x["result"] == "failed"]
            if mode == 1 and failed:
                break   # until failure
            if mode == 2 and not failed:
                break   # retry on failure: Xcode relaunches every test while one fails
        if not runs:
            return None
        res = dict(runs[0])
        if len(runs) == 1:
            return res   # one run: no repetitions to keep (Xcode shows none)
        tests, order = {}, []
        for k, r in enumerate(runs, 1):
            for x in r["tests"]:
                key = (x["class"], x["name"])
                if key not in tests:
                    tests[key] = dict(x, iterations=[])
                    order.append(key)
                tests[key]["iterations"].append(dict({f: x[f] for f in Parser.PER_RUN if f in x}, iteration=k,
                                                     started=x.get("started")))
        for key in order:
            x = tests[key]
            results = [i.get("result") for i in x["iterations"]]
            x["result"] = results[-1] if mode == 2 else "failed" if "failed" in results else results[-1]
            x["failures"] = [f for i in x["iterations"] for f in i.get("failures") or []]
            x["duration"] = round(sum(float(i.get("duration") or 0) for i in x["iterations"]), 6)
            x["repetition"] = {"mode": name, "total": total, "relaunch": True}
        res["tests"] = [tests[k] for k in order]
        res["duration"] = round(sum(r["duration"] for r in runs), 3)
        res["logs"] = [r["log"] for r in runs]
        # each run as Xcode 27.2 keeps it: a launch, a "Test target" section and an Iteration-N diagnostics folder
        res["launches"] = [r["launch"] for r in runs if r.get("launch")]
        res["runs"] = [{k: r.get(k) for k in ("log", "pid", "session_log", "process", "started", "duration",
                                              "rewrites", "tests", "launch", "attachments")} for r in runs]
        res["rewrites"] = {k: v for r in runs for k, v in (r.get("rewrites") or {}).items()}
        res["result"] = "failed" if any(x["result"] == "failed" for x in res["tests"]) or "error" in res else "passed"
        return res

    def run_target(self, t, iteration=None, worker=None, classes=None, extra_env=None, rerun=None, launch=None,
                   queue=None, rerun_skip=None):
        """One run of a target's test process. worker / classes: a parallel worker's number and its test classes
        (run_parallel()); extra_env: more of the test process's environment; queue: a parallel worker whose tests the
        IDE hands out (run_driven())"""
        name, kind = t["_name"], kind_of(t)
        # a test plan's configuration: the target runs once per configuration; its files are named for both
        stem = "%s-%s" % (name, re.sub(r"[^A-Za-z0-9._-]+", "_", t["_config"])) if t.get("_multi") else name
        if iteration and iteration > 1:   # a relaunched repetition's files
            stem += "-run%d" % iteration
        if worker is not None:
            stem += "-w%d" % worker
        if launch:
            stem += "-l%d" % launch
        sel = selection(t, self.a["only"], self.a["skip"], self.names, bool(self.a["xcodebuild"]))
        if sel is not None and classes is not None:
            sel = (list(classes), sel[1])
        if sel is not None and rerun_skip is not None:
            sel = (sel[0], list(sel[1]) + list(rerun_skip))   # a relaunch: the selection, the tests that ran skipped
        elif sel is not None and rerun is not None:
            sel = (list(rerun), [])   # a relaunch after a crash: the tests that did not run yet
        res = {"name": name, "kind": kind, "result": "failed", "tests": [], "duration": 0.0, "log": None}
        if t.get("_config"):
            res["configuration"] = t["_config"]   # the test plan configuration it ran in
        # the language / region it ran in (a test plan configuration's, or -testLanguage / -testRegion): the bundle's
        for k, opt in (("language", "TestLanguage"), ("region", "TestRegion")):   # testable keeps them, as Xcode's
            v = t.get(opt) or self.a.get("test_" + k)
            if v:
                res[k] = v
        if sel is None:
            return None
        only, skip = sel
        # (the tests to run: a relaunch with none left runs none, an empty selection; else the selection, or all)
        want = [] if rerun is not None and not rerun and rerun_skip is None else (only or None)
        t0 = time.monotonic()
        t_wall = time.time()
        res["started"] = round(t_wall, 3)   # the target's real start, for its result bundle's times
        parser = Parser(name)
        main_exe = None
        spin = os.path.join(self.work, stem + ".spindump.txt")   # (a hang's sample, spindump())
        rec = None
        if kind == "ui" and t.get("PreferredScreenCaptureFormat", "screenRecording") == "screenRecording" \
                and not self.a["no_recording"] and shutil.which("ffmpeg"):
            rec = Recorder(self.dev, os.path.join(self.work, "rec-" + stem))
            parser.on_start, parser.on_end = rec.start, rec.stop
        caps = getattr(self, "captures", None)
        if caps:   # --capture-on-failure: a bundle per failed test (FailureCaptures), after the recording's stop
            caps.app = None
            prev_end = parser.on_end

            def on_end(t, prev=prev_end):
                if prev:
                    prev(t)
                caps.ended(t, outf)
            parser.on_end = on_end
            parser.on_fail = lambda t: caps.failed(t, outf)
        log = os.path.join(self.out, stem + ".log")
        res["log"] = log
        # issue #50: libsimshim (simshim_xct.c) writes every XCTest attachment of the test process here
        att = os.path.join(self.out, "attachments", ".raw-" + stem)
        shutil.rmtree(att, ignore_errors=True)
        os.makedirs(att, exist_ok=True)
        outf = os.path.join(self.work, stem + ".out")
        open(outf, "w").close()
        swt_events = os.path.join(self.work, stem + ".swt.jsonl")   # Swift Testing's events (simswt)
        open(swt_events, "w").close()
        swt_issues = os.path.join(self.work, stem + ".issues.jsonl")   # call stacks of unlocated XCTest issues (simswt)
        open(swt_issues, "w").close()
        module = t.get("ProductModuleName") or name
        interop = INTEROP_MODES.get(str(t.get("TestInteropMode", "limited")).lower(), 1)
        products = self.root
        self.say("\n=== %s (%s tests%s)" % (name, kind, ", %s" % t["_config"] if t.get("_multi") else ""))
        swt_read = False   # Swift Testing's events read into the parser (issue #110: also when the run stops on an error)
        ide_apps = None   # (IDE mode, UI tests: the apps the IDE launches for XCUIApplication)
        try:
            if kind == "logic":
                bundle = self.subst(t["TestBundlePath"])
                bundle = bundle if bundle.startswith(DV) else dv(bundle)
                agent = os.path.join(self.pdev, "Library/Xcode/Agents/xctest")
                agent = dv(agent) if os.path.exists(agent) else dv(os.path.join(self.rtroot, "Developer/usr/bin/xctest"))
                env = self.environment(t, None, products)
                env["X86SIM_XCTEST_ATTACHMENTS"] = dv(att)
                env["X86SIM_SWT_EVENTS"] = dv(swt_events)
                env["X86SIM_SWT_ISSUES"] = dv(swt_issues)
                env.update(extra_env or {})
                env["XCTestConfigurationFilePath"], ide = self.session_config(stem, kind, lambda ide: configuration(
                    bundle, module, only=None if queue and ide else want, skip=skip, interop=interop, t=t,
                    scheme=self.scheme, opts=self.a, baseline=self.baseline(bundle), ide=ide, driven=bool(queue)),
                    queue=queue)
                env["XCTestBundlePath"] = bundle
                if ide:   # (Xcode's IDE session: the configuration comes from the IDE, the runner names the session)
                    env["XCTestSessionIdentifier"] = ide["uuid"]
                    env["XCTestConfigurationFilePath"] = ""
                    res["ide_events"], res["ide_log"] = ide["events"], ide["log"]
                    if queue:
                        res["queue"] = queue
                        # (the worker's device: Xcode's clone, by its name)
                        env["RUN_DESTINATION_DEVICE_NAME"] = self.a.get("console_device") or self.phone
                elif queue and worker != 1:
                    return None   # (no session for a later worker: the first one runs the tests, none here)
                # the test process, as Xcode's action log names it (runnable: what Xcode launched)
                res["process"], res["runnable"] = "xctest", undv(agent)
                main_exe = undv(agent)   # (crash_site(): the process's main executable)
                rel = os.path.relpath(outf, self.data)
                t_launch = time.time()
                largs = launch_words(t.get("CommandLineArguments", []))
                r = self.simctl.check(self.simctl.request("spawn", path=agent, args=largs, env=env, stdout=rel), "spawn")
                res["launch"] = {"time": t_launch, "duration": time.time() - t_launch, "path": undv(agent),
                                 "env": env, "pid": r.get("pid"), "args": largs}
                if ide:   # (the agent authorizes the runner's pid, as Xcode does once it launched it)
                    with open(ide["pidfile"], "w") as f:
                        f.write(str(r.get("pid") or 0))
                exitf = outf + ".exit"
                alive = lambda: not os.path.exists(exitf)   # noqa: E731
                bid = None
                pid = r.get("pid")
            else:
                host_local = self.local(t["TestHostPath"])
                if kind == "ui":
                    if not os.path.exists(os.path.join(self.dev, "LaunchDaemons", "com.apple.testmanagerd.plist")):
                        raise RuntimeError(
                            "UI tests need testmanagerd, which this device was not booted with: turn on its xctest "
                            "feature (x86sim-aot --device %s features set xctest on, or MCP feature_set id=xctest) and "
                            "restart it" % self.phone)
                    tapp = self.local(t["UITargetAppPath"])
                    tbid, tpath = self.install(tapp)
                bid, host = self.install(host_local)
                if caps:   # (the app a failure's capture takes the log and state of)
                    caps.app = tbid if kind == "ui" else bid
                res["process"] = os.path.basename(app_executable(host_local))
                res["runnable"] = host_local
                main_exe = "/%s/%s" % (os.path.basename(host_local.rstrip("/")), os.path.basename(app_executable(host_local)))
                bundle = self.subst(t["TestBundlePath"], host)
                if not bundle.startswith(DV):
                    bundle = dv(bundle)
                env = self.environment(t, host, products)
                env["X86SIM_XCTEST_ATTACHMENTS"] = dv(att)
                env["X86SIM_SWT_EVENTS"] = dv(swt_events)
                env["X86SIM_SWT_ISSUES"] = dv(swt_issues)
                env.update(extra_env or {})
                if kind == "ui":
                    # the environment Xcode launches the app under test with (Xcode 27.2's "Launching <app>": its
                    # products for dyld, the Main Thread Checker, logging and diagnostics settings), then the scheme's
                    tenv = xcode_app_env(dv(os.path.dirname(os.path.abspath(tapp))), self.scheme, self.a.get("coverage"))
                    tenv.update({k: self.subst(str(v), host) for k, v in t.get("UITargetAppEnvironmentVariables", {}).items()})
                    shown_env = dict(tenv)   # (what Xcode passes, as its log shows it)
                    # x86Sim's own libraries first: the app gets this list as is (its DYLD_* go as X86SIM_A64_GENV_*,
                    # in place of launchd_sim's, which carries libsimshim)
                    tenv["DYLD_INSERT_LIBRARIES"] = ":".join([x for x in self.insert.split(":") if x] +
                                                             [x for x in tenv["DYLD_INSERT_LIBRARIES"].split(":") if x])
                    tenv.update(self.profile_env(t["_name"] + "-app"))
                    shown_env.update(self.profile_env(t["_name"] + "-app"))   # (coverage's: Xcode's log shows them)
                    # libsimshim: the app's standard output and error (Xcode's StandardOutputAndStandardError-<bid>.txt)
                    appout = os.path.join(att, "app-output")
                    os.makedirs(appout, exist_ok=True)
                    tenv["X86SIM_XCTEST_APP_OUTPUT"] = dv(appout)
                    tenv.setdefault("OS_ACTIVITY_DT_MODE", "YES")   # its os_log with it (libtrace reads it at its start)
                    for k in [k for k in tenv if k.startswith("DYLD_")]:
                        tenv["X86SIM_A64_GENV_" + k] = tenv[k]
                    targs = [self.subst(x, host) for x in t.get("UITargetAppCommandLineArguments", [])]
                    mk = lambda ide: configuration(   # noqa: E731
                        bundle, module, target_path=tpath, target_bid=tbid, target_args=targs, target_env=tenv, ui=True,
                        only=want, skip=skip, interop=interop, t=t, scheme=self.scheme, opts=self.a,
                        baseline=self.baseline(bundle), ide=ide)
                else:
                    mk = lambda ide: configuration(   # noqa: E731
                        bundle, module, only=want, skip=skip, interop=interop, t=t, scheme=self.scheme,
                        opts=self.a, baseline=self.baseline(bundle), ide=ide)
                env["XCTestConfigurationFilePath"], ide = self.session_config(stem, kind, mk)
                env["XCTestBundlePath"] = bundle
                if ide:   # (as for a logic test: the IDE gives the configuration)
                    env["XCTestSessionIdentifier"] = ide["uuid"]
                    env["XCTestConfigurationFilePath"] = ""
                    res["ide_events"], res["ide_log"] = ide["events"], ide["log"]
                    if kind == "ui":
                        ide_apps = IdeLaunches(self.simctl, ide["launch_dir"], self.data,
                                               os.path.join(self.out, stem + ".ide-launches.log"))
                        ide_apps.start()
                rel = os.path.relpath(outf, self.data)
                args = launch_words(t.get("CommandLineArguments", []))
                if rec:
                    # XCTest takes no diagnostic screenshots while a screen recording is on (XCUIAutomation's
                    # XCUIDiagnosticScreenCapturePolicy.allowsScreenshot(withScreenRecordingActive:): only with the
                    # screenshots capture format): Apple's failed UI test has its recording and a UI snapshot, no
                    # screenshots. x86sim records the screen itself (Recorder), so XCTest's recording never starts;
                    # its DisableDiagnosticScreenshots default (the same policy's screenshotsDisabled) does the same.
                    args += ["-DisableDiagnosticScreenshots", "YES"]
                t_launch = time.time()
                # (a UI-test runner in the background, as Xcode 27.2 starts it: never shown, so the app under test
                # coming forward does not snapshot it; tvOS's snapshot of a shown scene fails, logged by the runner)
                r = self.simctl.check(self.simctl.request("launch", timeout=50, bundle=bid, env=env,
                                                          args=args, stdout=rel, stderr=rel,
                                                          terminate=True, **({"suspended": True} if kind == "ui" else {})), "launch")
                pid = r.get("pid")
                if ide:
                    with open(ide["pidfile"], "w") as f:
                        f.write(str(pid or 0))
                # Xcode's "Launch actions": the install of the test host and its launch, with its environment
                ins = self.install_times.get(os.path.realpath(host_local))
                res["launch"] = {"time": t_launch, "duration": time.time() - t_launch, "path": host_local, "bid": bid,
                                 "env": env, "pid": pid, "args": args, "install": list(ins) if ins else None}
                if kind == "ui":   # the app the UI tests launch (XCUIApplication.launch(): Xcode logs each)
                    parser.ui_bid = tbid
                    tins = self.install_times.get(os.path.realpath(tapp))
                    res["launch"]["target"] = {"path": tapp, "bid": tbid, "install": list(tins) if tins else None,
                                               "env": shown_env}
                alive = lambda: self.simctl.pidof(bid) is not None   # noqa: E731
                time.sleep(1)
            label = "%s - %s (%s)" % (self.a.get("console_device") or self.phone, res.get("process") or name, pid)
            with open(log, "wb") as f:
                raw = Unmarked(f)
                ilog = res.get("ide_log") if res.get("queue") else None   # (a driven worker: told to shut down)
                how = self.wait(parser, outf, self.a["timeout"], alive, raw, label, events=swt_events,
                                driven=(lambda: "shutdown ->" in open(ilog, errors="replace").read()) if ilog else None,
                                kill=(lambda: (self.spindump(pid, spin), self.simctl.request("kill", pid=pid)))
                                if pid and pid > 0 else None,
                                locate=lambda c, n, x=False: self.throw_site(swt_issues, c, n, x))
                raw.finish()
            if ide_apps:
                ide_apps.stop.set()
                # each launch as Xcode logs it: what XCUIApplication's launchEnvironment and launchArguments added to
                # the app's environment and arguments (the request carries both, x86Sim's own variables with them)
                for ln in ide_apps.launches:
                    ln["shown_env"] = {k: v for k, v in (ln.get("env") or {}).items()
                                       if tenv.get(k) != v and not k.startswith(("X86SIM_", "DYLD_"))}
                res["ide_launches"] = ide_apps.launches
            swt_read = True
            parser.swift_testing(swt_events, os.path.join(self.out, stem + ".swt.jsonl"), self.root)
            parser.issue_stacks(swt_issues, os.path.join(self.out, stem + ".issues.jsonl"), self.root)
            if how == "timeout":
                parser.finish("timed out after %d s" % self.a["timeout"])
                res["timed_out"] = self.a["timeout"]
            elif how == "silent":
                parser.finish("no output from the test process in %d s" % START_SILENCE)
            elif how == "exited":
                # Xcode's failure for the test that was running ("Crash: <process> at <frame>"; Xcode names a frame
                # of the crash report, here the test itself), and a relaunch of the ones left (run_relaunching)
                cur = next((x for x in parser.tests if x["result"] == "running"), None)
                where = "%s.%s" % (cur["class"].split(".")[-1], cur["name"] if cur["name"].endswith(")")
                                   else cur["name"] + "()") if cur else None
                hung = getattr(parser, "hung", None)
                site = None if hung else crash_site(log, main_exe)
                parser.finish("Test exceeded execution time allowance of %s" % hung if hung and where else
                              "Crash: %s at %s" % (res.get("process") or "xctest", site or where) if where else
                              "the test process exited before XCTest finished (crash? see x86sim logs %s)" % (bid or "xctest"))
                if parser.tests:
                    res["crashed"] = True
                    if hung:
                        res["hung"] = hung
                        for x in parser.tests:   # (the hung test: its time until it was stopped; its failure has no
                            for f in x.get("failures") or []:   # file, as a crash's: line 1, Xcode 27.2)
                                if (f.get("message") or "").startswith("Test exceeded execution time allowance"):
                                    f["crash"] = True
                                    x["_stopped"] = time.time()   # (its duration: below, once its start is known)
                    else:   # (Xcode 27.2 keeps the crash's failure with its error: the operation's, the message)
                        for x in parser.tests:
                            for f in x.get("failures") or []:
                                if (f.get("message") or "").startswith("Crash: ") and not f.get("error"):
                                    f["crash"] = True
                                    f["error"] = {"domain": "XCTHTestOperationCoordinatorErrorDomain", "code": 5,
                                                  "userInfo": {"NSLocalizedDescription": f["message"]}}
                try:
                    with open(os.path.join(att, "planned.txt")) as f:
                        res["planned"] = [ln.strip() for ln in f if ln.strip()]
                except OSError:
                    pass
            elif how == "done":
                # stopped with a test that never ended (issue #99): failed, not left "running" beside a passing target
                parser.finish("the test did not finish before the test process was stopped")
            if bid and how != "exited":
                try:
                    self.simctl.request("terminate", bundle=bid)
                except SystemExit:
                    pass
            elif how in ("timeout", "silent") and pid and pid > 0:   # (a logic test's xctest agent, still running)
                try:
                    self.simctl.request("kill", pid=pid)
                except SystemExit:
                    pass
            if kind == "ui":
                try:
                    self.simctl.request("terminate", bundle=tbid)
                except SystemExit:
                    pass
            if not parser.tests and how == "done" and not res.get("queue") and rerun is None:
                res["note"] = "no test matched (-only-testing: Target/Class/test, the target first)"
                print("x86sim test: %s: %s" % (name, res["note"]), file=sys.stderr)
            if not parser.tests and how == "exited" and not (extra_env or {}).get("X86SIM_XCTEST_ENUMERATE"):
                # Xcode 27.2: a "System Failures" test of the target ("XCTestDemo (60721) encountered an error"),
                # failed with "The test runner crashed before establishing connection: XCTestDemo"; no relaunch
                proc = res.get("process") or "xctest"
                sf = {"name": "%s (%s) encountered an error" % (proc, pid if pid and pid > 0 else 0),
                      "message": "The test runner crashed before establishing connection: %s" % proc, "time": time.time()}
                try:   # (it called exit(): libsimshim kept its status; Xcode's error from its launch, Xcode 27.2)
                    with open(os.path.join(att, "exit-%s" % pid)) as f:
                        code = int(f.read().strip())
                    sf["message"] = "The test runner exited with code %d before establishing connection." % code
                    sf["error"] = {"domain": "XCTHTestOperationCoordinatorErrorDomain", "code": 5,
                                   "userInfo": {"NSLocalizedDescription": sf["message"]}}
                except (OSError, ValueError):
                    pass
                res["system_failure"] = sf
                parser.tests.append({"class": "System Failures", "name": sf["name"], "identifier": sf["name"],
                                     "result": "failed", "duration": 0.0, "system": True, "started": sf["time"],
                                     "failures": [{"file": None, "line": None, "message": sf["message"]}]})
                if not self.a["xcodebuild"]:
                    print("x86sim test: %s: the test process ended before any test ran (see %s)" % (name, log),
                          file=sys.stderr)
            elif not parser.tests and how != "done":
                res["error"] = {"timeout": "no test started in %d s" % self.a["timeout"],
                                "silent": "the test process printed nothing in %d s after its launch" % START_SILENCE,
                                "exited": "the test process ended before any test ran (see %s)" % log}.get(how, how)
            res["pid"] = pid
        except (RuntimeError, OSError, subprocess.CalledProcessError) as e:
            res["error"] = str(e)
            self.keep_partial(parser, res, swt_read, swt_events, swt_issues, stem)
        except SystemExit as e:   # simctl's die(): no answer from the phone
            res["error"] = "the device did not answer (%s)" % e
            self.keep_partial(parser, res, swt_read, swt_events, swt_issues, stem)
        parser.close(repetition_mode(self.a, t))
        if res.get("ide_log"):
            try:
                shutil.copyfile(res["ide_log"], os.path.join(self.out, os.path.basename(res["ide_log"])))
            except OSError:
                pass
        res["tests"] = parser.tests
        if parser.rewrites:
            res["rewrites"] = parser.rewrites
        # XCTest's debug log (libsimshim: Xcode's session log, which XCTest otherwise prints among the output)
        appout = os.path.join(att, "app-output")
        if os.path.isdir(appout):   # the UI tests' app, each launch (libsimshim): in launch order
            outs = sorted((os.path.join(appout, f) for f in os.listdir(appout)), key=os.path.getmtime)
            if outs:
                res["app_output"] = {"bid": tbid, "path": os.path.join(self.out, stem + ".app.log")}
                pids = []
                with open(res["app_output"]["path"], "w") as f:
                    for o in outs:
                        with open(o, errors="replace") as g:
                            text = g.read()
                        f.write(text)
                        m = re.match(r"Standard output and standard error from \S+ with process ID (\d+)", text)
                        pids.append(int(m.group(1)) if m else None)
                res["app_output"]["pids"] = pids   # each launch's process (the action log's "Process with pid N")
            shutil.rmtree(appout, ignore_errors=True)
        sess = os.path.join(att, "session.log")
        res["session_log"] = os.path.join(self.out, stem + ".session.log")
        now = time.time()
        with open(res["session_log"], "w") as f:   # Xcode's first lines: the session, the device
            f.write("%s.%03d x86sim[%d:%d] Beginning test session %s at %s on target %s (%s)\n" % (
                time.strftime("%H:%M:%S", time.localtime(t_wall)), int(t_wall * 1000) % 1000, os.getpid(),
                threading.get_ident() % 100000000, name, time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(t_wall)),
                self.phone, self.rt))
            f.write("%s.%03d x86sim[%d:%d] Test standard output and standard error is at %s\n" % (
                time.strftime("%H:%M:%S", time.localtime(now)), int(now * 1000) % 1000, os.getpid(),
                threading.get_ident() % 100000000, log))
            if os.path.exists(sess):
                with open(sess, errors="replace") as g:
                    f.write(g.read())
        if os.path.exists(sess):
            os.unlink(sess)
        if res.get("ide_events"):   # (IDE mode: the IDE's messages, not libsimshim's records)
            self.ide_records(res["ide_events"], att)
            self.ide_issues(res["ide_events"], parser.tests)
        res["attachments"] = self.attachments(att, parser.tests)
        hung_t = next((x for x in parser.tests if any((f.get("message") or "").startswith("Test exceeded execution time")
                                                      for f in x.get("failures") or [])), None)
        stopped = hung_t.pop("_stopped", None) if hung_t else None
        began = hung_t.get("started") or parser.seen.get((hung_t["class"], hung_t["name"])) if hung_t else None
        if hung_t and hung_t.get("duration") is None and stopped and began:
            hung_t["duration"] = round(max(0.0, stopped - float(began)), 3)   # (until it was stopped)
        if hung_t and os.path.exists(spin):   # Xcode's spindump of a test past its allowance, on its failure
            d = os.path.join(self.out, "attachments", "%s.%s" % (hung_t["class"].split(".")[-1], hung_t["name"]))
            os.makedirs(d, exist_ok=True)
            # (named "<time>-Spindump.txt", its file "<time>-Spindump_0_<activity uuid>.txt", as Xcode 27.2's)
            nm = "%s-Spindump.txt" % time.strftime("%Y-%m-%d %H%M%S +0000", time.gmtime(os.path.getmtime(spin)))
            dst = os.path.join(d, nm)
            shutil.move(spin, dst)
            hung_t.setdefault("attachments", []).append({"name": nm, "path": dst, "type": "public.plain-text",
                                                         "from": "issue", "lifetime": "keepAlways"})
        crashed = next((x for x in parser.tests if any((f.get("message") or "").startswith("Crash: ")
                                                       for f in x.get("failures") or [])), None)
        if crashed and res.get("crashed"):   # Xcode's crash report of it, attached to its failure
            import xcresult
            di = xcresult.device_info({"platform": self.plat, "device": self.dev, "runtime": self.rt, "phone": self.phone})
            ips = crash_ips(log, res.get("process") or "xctest", pid, main_exe, self.rtroot,
                            "%s %s (%s)" % ({"ios": "iPhone OS"}.get(self.plat, self.plat), di["version"], di["build"]),
                            di["code"])
            if ips:
                d = os.path.join(self.out, "attachments", "%s.%s" % (crashed["class"].split(".")[-1], crashed["name"]))
                os.makedirs(d, exist_ok=True)
                p = os.path.join(d, "%s-%s.ips" % (res.get("process") or "xctest", time.strftime("%Y-%m-%d-%H%M%S")))
                with open(p, "w") as f:
                    f.write(ips)
                crashed.setdefault("attachments", []).append({
                    "name": "kXCTAttachmentLegacyDiagnosticReportData", "path": p, "type": "com.apple.ips",
                    "from": "issue", "lifetime": "keepAlways", "original_name": True})
        if rec:
            rec.keep(os.path.join(self.out, "attachments"), t.get("SystemAttachmentLifetime", "deleteOnSuccess"))
        res["duration"] = round(time.monotonic() - t0, 3)
        failed = any(x["result"] == "failed" for x in parser.tests) or "error" in res
        res["result"] = "failed" if failed else "passed"
        if "error" in res and not (extra_env or {}).get("X86SIM_XCTEST_ENUMERATE"):   # (the listing run runs no test)
            print("x86sim test: %s: %s%s" % (name, res["error"], "; incomplete run: the %d test results it had are kept"
                                             % len(parser.tests) if res.get("incomplete") else ""), file=sys.stderr)
        return res

    def attachments(self, raw, tests):
        """Issue #50: the attachments libsimshim saved during a target's run, moved to attachments/<Class>.<test>/ and
        listed in each test's "attachments" (deleteOnSuccess ones of passed tests are dropped, as Xcode does). Those
        added outside a test (class setUp) go to attachments/_run/ and are returned for the target."""
        base = os.path.dirname(raw)
        loose = []
        try:
            lines = open(os.path.join(raw, "index.jsonl")).read().splitlines()
        except OSError:
            lines = []
        self.activities(raw, tests)
        self.start_times(raw, tests)
        self.metrics(raw, tests)
        used = set()
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            if not e.get("file"):
                continue
            src = os.path.join(raw, e["file"])
            m = re.match(r"-\[(\S+) (\S+)\]$", e.get("test") or "")
            t = None
            if m:
                cls, tn = m.group(1).split(".")[-1], m.group(2)
                t = next((x for x in tests if x["name"] == tn and x["class"].split(".")[-1] == cls), None)
            if t and t["result"] in ("passed", "expected_failure") and e.get("lifetime") == 1:
                continue
            folder = "%s.%s" % (t["class"].split(".")[-1], t["name"]) if t else "_run"
            stem = re.sub(r"[^A-Za-z0-9._-]+", "_", e.get("name") or "") or "attachment-%d" % e.get("seq", 0)
            ext = os.path.splitext(e["file"])[1]
            dst = os.path.join(base, folder, stem + ext)
            k = 1
            while dst in used or os.path.exists(dst):
                k += 1
                dst = os.path.join(base, folder, "%s-%d%s" % (stem, k, ext))
            used.add(dst)
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            try:
                shutil.move(src, dst)
            except OSError:
                continue
            item = {"name": e.get("name"), "path": dst, "type": e.get("uti"), "from": e.get("from")}
            if e.get("userInfo"):
                item["userInfo"] = e["userInfo"]
            if isinstance(e.get("issue"), int):
                item["issue"] = e["issue"]   # (which of the test's failures it belongs to)   # XCTAttachment.userInfo (a synthesized event's Scale, DisplayID)
            if e.get("time"):
                item["time"] = e["time"]   # XCTAttachment.timestamp (libsimshim's): when the test made it
            if e.get("activity"):
                item["activity"] = e["activity"]   # the uuid of its activity (its test's "activities")
            (t.setdefault("attachments", []) if t else loose).append(item)
        shutil.rmtree(raw, ignore_errors=True)
        try:
            os.rmdir(base)   # nothing was kept
        except OSError:
            pass
        return loose

    @staticmethod
    def ide_records(events, raw):
        """IDE mode: what XCTest told the IDE (host/ideagent's events: its _XCT_ messages) as the records libsimshim
        keeps in <raw> (activities.jsonl, metrics.jsonl, index.jsonl and the payloads), in place of libsimshim's own:
        Xcode builds a test's activities, attachments and metrics from these messages. XCTest's tests and Swift
        Testing's (Xcode's interop: an attachment Swift Testing records is an "Added attachment name ..." activity of
        its test) alike. False when there are no events."""
        try:
            lines = open(events, errors="replace").read().splitlines()
        except OSError:
            return False
        if not lines:
            return False
        os.makedirs(raw, exist_ok=True)

        def test_of(ident):   # (a test identifier; other messages' first argument is not one: a bundle id, ...)
            c = ident.get("components") or [] if isinstance(ident, dict) else []
            return "-[%s %s]" % (c[-2], c[-1]) if len(c) >= 2 else None

        def when(d):
            return d.get("date") if isinstance(d, dict) else None

        def payload(p):
            if isinstance(p, dict) and isinstance(p.get("text"), str):
                return p["text"].encode("utf-8", "surrogateescape")
            if isinstance(p, dict) and isinstance(p.get("base64"), str):
                return base64.b64decode(p["base64"])
            return None
        acts, mets, idx = [], [], []
        opened, parents, issues_seen = {}, {}, {}   # test -> its open activities; uuid -> its parent; test -> issues
        seq = 0

        def attach(a, test, activity, frm, issue=None):
            nonlocal seq
            seq += 1
            data = payload(a.get("payload"))
            fn = "ide-%d.%s" % (seq, PAYLOAD_EXT.get(a.get("uniformTypeIdentifier"), "bin"))
            if data is not None:
                with open(os.path.join(raw, fn), "wb") as f:
                    f.write(data)
            idx.append({"test": test, "name": a.get("name"), "uti": a.get("uniformTypeIdentifier"), "activity": activity,
                        "time": when(a.get("timestamp")), "lifetime": a.get("lifetime"), "from": frm, "seq": seq,
                        "file": fn if data is not None else None, "issue": issue,
                        "userInfo": a.get("userInfo") if isinstance(a.get("userInfo"), dict) else None})
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            sel, args = e.get("sel") or "", e.get("args") or []
            if not args:
                continue
            test = test_of(args[0])
            if not test:
                continue
            if sel in ("_XCT_testCaseWithIdentifier:willStartActivity:", "_XCT_testCaseWithIdentifier:didFinishActivity:"):
                r = args[1] or {}
                done = sel.endswith("didFinishActivity:")
                # (an activity without a parent, as XCTest sends a failed step's "Failed: ...": the one open when it
                # started, as Xcode nests it)
                st = opened.setdefault(test, [])
                parent = r.get("parentID") or (st[-1] if st and st[-1] != r.get("uuid") else None)
                if not done:
                    st.append(r.get("uuid"))
                elif r.get("uuid") in st:
                    st.remove(r.get("uuid"))
                if r.get("uuid") in parents:
                    parent = parents[r.get("uuid")]   # (its finish: where it started)
                parents[r.get("uuid")] = parent
                acts.append({"test": test, "uuid": r.get("uuid"), "parent": parent, "title": r.get("title"),
                             "type": r.get("activityType"), "start": when(r.get("start")),
                             "finish": when(r.get("finish")) if done else None})
                for a in (r.get("attachments") or []) if done else []:
                    attach(a, test, r.get("uuid"), "activity")
            elif sel in ("_XCT_testCaseWithIdentifier:didRecordIssue:", "_XCT_testWithIdentifier:didRecordIssue:"):
                k = issues_seen.get(test, 0)   # (which of the test's issues: its failure, in order)
                issues_seen[test] = k + 1
                for a in (args[1] or {}).get("attachments") or []:
                    attach(a, test, None, "issue", k)
            elif sel == "_XCT_testCaseWithIdentifier:didRecordExpectedFailure:":
                for a in ((args[1] or {}).get("issue") or {}).get("attachments") or []:
                    attach(a, test, None, "issue")
            elif sel == "_XCT_testCaseWithIdentifier:didMeasureMetric:file:line:":
                m = args[1] or {}
                g = lambda k: m.get("_XCTPerfMetric%sKey" % k)   # noqa: E731
                mets.append({"test": test, "id": g("ID"), "name": g("Name"), "units": g("Units"), "values": g("Values"),
                             "baselineName": g("BaselineName"), "baselineAverage": g("BaselineAverage"),
                             "maxPercentRegression": g("MaxPercentRegression"),
                             "maxPercentRelativeStandardDeviation": g("MaxPercentRelativeStdDev"),
                             "maxRegression": g("MaxRegression"), "maxStandardDeviation": g("MaxStdDev"),
                             "polarity": g("Polarity")})
        for name, rows in (("activities.jsonl", acts), ("metrics.jsonl", mets), ("index.jsonl", idx)):
            with open(os.path.join(raw, name), "w") as f:
                f.writelines(json.dumps(x) + "\n" for x in rows)
        return True

    @staticmethod
    def ide_issues(events, tests):
        """IDE mode: what the IDE learns of each issue (host/ideagent's events) that the test's output does not tell:
        its detailed description and associated error (domain, code, userInfo), on the test's failures and expected
        failures, matched in the order XCTest recorded them (by their message when the counts differ)."""
        try:
            lines = open(events, errors="replace").read().splitlines()
        except OSError:
            return
        per, opened = {}, {}
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            sel, args = e.get("sel") or "", e.get("args") or []
            if len(args) < 2 or not isinstance(args[1], dict):
                continue
            c = args[0].get("components") or [] if isinstance(args[0], dict) else []
            if len(c) < 2:
                continue
            st = opened.setdefault((c[-2], c[-1]), [])
            if sel == "_XCT_testCaseWithIdentifier:willStartActivity:":
                st.append(args[1].get("uuid"))
            elif sel == "_XCT_testCaseWithIdentifier:didFinishActivity:" and args[1].get("uuid") in st:
                st.remove(args[1].get("uuid"))
            if sel in ("_XCT_testCaseWithIdentifier:didRecordIssue:", "_XCT_testWithIdentifier:didRecordIssue:"):
                # (the activity open when it was recorded: a failed UI step's, where Xcode lists the failure)
                per.setdefault((c[-2], c[-1], "failures"), []).append(dict(args[1], _activity=st[-1] if st else None))
            elif sel == "_XCT_testCaseWithIdentifier:didRecordExpectedFailure:" and isinstance(args[1].get("issue"), dict):
                per.setdefault((c[-2], c[-1], "expected_failures"), []).append(args[1]["issue"])
        for (cls, name, kind), issues in per.items():
            t = next((x for x in tests if x["name"] == name and x["class"].split(".")[-1] == cls), None)
            fs = (t or {}).get(kind) or []
            if not fs:
                continue
            if len(fs) == len(issues):
                pairs = zip(fs, issues)
            else:
                left = list(issues)
                pairs = []
                for f in fs:
                    i = next((i for i in left if solid(i.get("compactDescription")) in solid(f.get("message"))), None)
                    if i is not None:
                        left.remove(i)
                        pairs.append((f, i))
            for f, i in pairs:
                # XCTest's own text: the output's lines of it lose what ends it (a trailing newline) and its blank
                # lines (the console's continuation lines are joined without them)
                msg = i.get("compactDescription")
                # (and what the test printed right after the issue, read as more lines of it: XCTest's own text ends it)
                if isinstance(msg, str) and f.get("message") and msg.strip() and \
                        (solid(f["message"]) + "\n").startswith(solid(msg) + "\n"):
                    f["message"] = msg
                if isinstance(i.get("detailedDescription"), str):   # (an empty one too: Xcode keeps it, its views show
                    f["detail"] = i["detailedDescription"]          # the issue's "Complete Issue Description")
                if isinstance(i.get("error"), dict):
                    f["error"] = i["error"]
                if i.get("_activity"):
                    f["activity"] = i["_activity"]

    @staticmethod
    def metrics(raw, tests):
        """A performance test's metrics (libsimshim's metrics.jsonl: XCTest's measure {} / measure(metrics:)): its
        "metrics", each {"id", "name", "units", "values", "baselineName", "baselineAverage", the max regressions and
        deviations, "polarity"} as XCTest reported them; a repeated test's, on the run they were measured in"""
        try:
            lines = open(os.path.join(raw, "metrics.jsonl")).read().splitlines()
        except OSError:
            return
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            m = re.match(r"-\[(\S+) (\S+)\]$", e.pop("test", None) or "")
            if not m:
                continue
            cls, tn = m.group(1).split(".")[-1], m.group(2)
            t = next((x for x in tests if not x.get("swift_testing") and x["name"] == tn
                      and x["class"].split(".")[-1] == cls), None)
            if t is not None:
                t.setdefault("metrics", []).append(e)

    @staticmethod
    def start_times(raw, tests):
        """When each XCTest test really ran (libsimshim's tests.jsonl: -[XCTestCase performTest:]'s start and end, Unix
        times): the test's "started", where its result bundle entry and activities are placed, as Xcode's are."""
        try:
            lines = open(os.path.join(raw, "tests.jsonl")).read().splitlines()
        except OSError:
            return
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            m = re.match(r"-\[(\S+) (\S+)\]$", e.get("test") or "")
            if not m or not e.get("start"):
                continue
            cls, tn = m.group(1).split(".")[-1], m.group(2)
            t = next((x for x in tests if not x.get("swift_testing") and x["name"] == tn
                      and x["class"].split(".")[-1] == cls), None)
            if t is None:
                continue
            # the duration to the microsecond, as Xcode's (XCTest's console line rounds it to milliseconds, and a
            # test's 0.000 would be no duration at all in xcresulttool's views): when it is the console's, rounded
            exact = e["finish"] - e["start"] if isinstance(e.get("finish"), (int, float)) else None

            def precise(x):
                if exact is not None and isinstance(x.get("duration"), (int, float)) and abs(exact - x["duration"]) < 0.002:
                    x["duration"] = round(max(exact, 0.0), 6)
            if "started" not in t:
                t["started"] = round(e["start"], 6)
                if not t.get("iterations"):
                    precise(t)
            # a repeated test: each run's start, in order
            run = next((r for r in t.get("iterations") or [] if "started" not in r), None)
            if run is not None:
                run["started"] = round(e["start"], 6)
                precise(run)
                if "_iteration" not in t:   # (already closed: the test's own is the runs' sum)
                    t["duration"] = round(sum(float(r.get("duration") or 0) for r in t["iterations"]), 6)

    @staticmethod
    def activities(raw, tests):
        """XCTest's activity tree of each test (libsimshim's activities.jsonl: every activity when it finished), as
        Xcode keeps it (ActionTestSummary.activitySummaries): a test's "activities", each {"uuid", "title", "type",
        "start", "finish", "children"}, in the order they started; an attachment's "activity" names its own."""
        try:
            lines = open(os.path.join(raw, "activities.jsonl")).read().splitlines()
        except OSError:
            return
        per = {}
        for ln in lines:
            try:
                e = json.loads(ln)
            except ValueError:
                continue
            m = re.match(r"-\[(\S+) (\S+)\]$", e.get("test") or "")
            if not m or not e.get("uuid"):
                continue
            cls, tn = m.group(1).split(".")[-1], m.group(2)
            t = next((x for x in tests if x["name"] == tn and x["class"].split(".")[-1] == cls), None)
            if t is not None:
                # (libsimshim writes an activity when it starts, "finish": null, and again when it finishes: the
                # finished line wins; one never finished, a failing UI step's, keeps its start line)
                nodes = per.setdefault(id(t), (t, {}))[1]
                if e.get("finish") is None and e["uuid"] in nodes:
                    continue
                nodes[e["uuid"]] = {
                    "uuid": e["uuid"], "parent": e.get("parent"), "title": e.get("title") or nodes.get(e["uuid"], {}).get("title") or "",
                    "type": e.get("type"), "start": e.get("start"), "finish": e.get("finish"), "children": []}
        for t, nodes in per.values():
            roots = []
            # (by start; activities that started together in the order XCTest made them, as Xcode lists them)
            for n in sorted(nodes.values(), key=lambda n: n["start"] or 0):
                p = nodes.get(n.pop("parent"))
                (p["children"] if p else roots).append(n)
            t["activities"] = roots

    def run(self, root, targets):
        self.root = root
        self.setup_platform()
        if self.a["targets"]:
            targets = [t for t in targets if t["_name"] in self.a["targets"]]
            if not targets:
                die("no test target named %s" % ", ".join(self.a["targets"]))
        # a test plan's configurations (-only-test-configuration / -skip-test-configuration)
        if self.a.get("only_config"):
            targets = [t for t in targets if t.get("_config") in self.a["only_config"]]
        if self.a.get("skip_config"):
            targets = [t for t in targets if t.get("_config") not in self.a["skip_config"]]
        if not targets:
            die("no test configuration left to run")
        multi = len({t.get("_config") for t in targets}) > 1
        for t in targets:
            t["_multi"] = multi
        self.names = {n for t in targets for n in [t["_name"]] + list(t.get("_modules", ()))}
        self.scheme = self.scheme_info(targets)
        # (a test plan configuration's repetitions: repetition(a, t), each target its own, as Xcode)
        self.a.setdefault("_seed", random.SystemRandom().randrange(1, 2 ** 32))
        loc = locale_args(self.a.get("test_language"), self.a.get("test_region"), self.data)
        for t in targets if loc else ():
            t["CommandLineArguments"] = list(t.get("CommandLineArguments") or []) + loc
            if t.get("UITargetAppPath"):   # (and the app a UI test launches: XCTestConfiguration's targetApplicationArguments)
                t["UITargetAppCommandLineArguments"] = list(t.get("UITargetAppCommandLineArguments") or []) + loc
        t0 = time.time()
        err = start_error(self.a, self.names)
        if not err and self.a.get("enumerate"):
            return self.enumerate(targets, t0)
        if err:   # xcodebuild's: nothing runs, the bundle's action "failed to start" with the error
            s = summary(self, [], t0)
            s["start_error"] = s["error"] = err
            return s
        self.captures = FailureCaptures(self, self.a["capture_dir"]) if self.a.get("capture_dir") else None
        try:
            results = [r for r in (self.run_repeated(t) for t in targets) if r]
        finally:
            if self.captures:
                self.captures.finish()
        cov = coverage(self.profraw, self.root, os.path.join(self.out, "coverage"), self.say,
                       report_products(self.a.get("xctestrun"))) if self.a["coverage"] else None
        try:
            shutil.rmtree(self.work)
        except OSError:
            pass
        s = summary(self, results, t0)
        if cov is not None:
            s["coverage"] = cov
        return s


# ---------------------------------------------------------------------------------------------------------------------
# code coverage (--coverage): what Xcode does with -enableCodeCoverage YES, with LLVM's tools for its xccov


def llvm_tool(name):
    """llvm-profdata / llvm-cov of the Swift toolchain that built the products (x86sim dev's), else sdks/ or PATH"""
    cands = []
    sw = shutil.which("swift")
    if sw:
        cands.append(os.path.join(os.path.dirname(os.path.realpath(sw)), name))
    cands += sorted(glob_dirs(os.path.join(ROOT, "sdks"), "swift-*/usr/bin/" + name), reverse=True)
    cands.append(shutil.which(name) or "")
    return next((c for c in cands if c and os.access(c, os.X_OK)), None)


def glob_dirs(base, pattern):
    import glob
    return glob.glob(os.path.join(base, pattern))


def covered_binaries(root):
    """Mach-O files under the products with coverage mapping (__llvm_covmap), by product: {product: [path]}"""
    out = {}
    objdump = llvm_tool("llvm-objdump")
    for d, dirs, files in os.walk(root):
        dirs[:] = [x for x in dirs if not x.endswith((".dSYM", ".swiftmodule", "_CodeSignature"))]
        for f in files:
            p = os.path.join(d, f)
            try:
                with open(p, "rb") as h:
                    if h.read(4) not in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"):
                        continue
            except OSError:
                continue
            r = subprocess.run([objdump, "--macho", "--section-headers", p], capture_output=True, text=True) if objdump \
                else None
            if r is None or "__llvm_covmap" not in r.stdout:
                continue
            rel = os.path.relpath(p, root).split(os.sep)
            bundle = next((x for x in rel if x.endswith((".app", ".xctest", ".framework", ".appex"))), rel[-1])
            # a test bundle inside its app is its own product, as in xccov
            inner = [x for x in rel[:-1] if x.endswith((".app", ".xctest", ".framework", ".appex"))]
            out.setdefault(inner[-1] if inner else bundle, []).append(p)
    return out


def report_products(xctestrun):
    """The products a test plan's code coverage reports (its codeCoverage targets: the .xctestrun's
    CodeCoverageBuildableInfos with IncludeInReport, as Xcode writes them), None: every one"""
    try:
        with open(xctestrun, "rb") as f:
            infos = plistlib.load(f).get("CodeCoverageBuildableInfos")
    except (OSError, TypeError, ValueError, plistlib.InvalidFileException):
        return None
    if not infos:
        return None
    return {i.get("Name") for i in infos if i.get("IncludeInReport")}


def coverage(profraw, root, out, say, include=None):
    """Merge the test processes' profiles and report line coverage per product and file, as xccov view --report"""
    os.makedirs(out, exist_ok=True)
    raws = sorted(glob_dirs(profraw, "*.profraw")) if os.path.isdir(profraw) else []
    profdata, cov = llvm_tool("llvm-profdata"), llvm_tool("llvm-cov")
    res = {"profdata": None, "products": [], "lines": {"covered": 0, "executable": 0, "percent": 0.0}}
    if not raws:
        say("\ncoverage: no profiles were written (built without coverage? CLANG_COVERAGE_MAPPING=YES)")
        res["error"] = "no profiles"
        return res
    if not (profdata and cov):
        res["error"] = "llvm-profdata / llvm-cov not found"
        say("\ncoverage: " + res["error"])
        return res
    pd = os.path.join(out, "Coverage.profdata")
    # Xcode's action log ("Generating coverage report"): the profiles, the merge with llvm-profdata's version, times
    res["profiles"], res["started"] = len(raws), round(time.time(), 3)
    v = subprocess.run([profdata, "--version"], capture_output=True, text=True).stdout
    m = re.search(r"version\s+(\S+)", v)
    res["profdata_version"] = m.group(1) if m else None
    r = subprocess.run([profdata, "merge", "-sparse", "-o", pd] + raws, capture_output=True, text=True)
    res["merged"] = round(time.time(), 3)
    if r.returncode:
        res["error"] = "llvm-profdata merge: " + (r.stderr.strip().splitlines() or ["failed"])[-1]
        say("\ncoverage: " + res["error"])
        return res
    res["profdata"] = pd
    lcov = []
    tot_c = tot_n = 0
    for product, bins in sorted(covered_binaries(root).items()):
        if include is not None and product not in include:
            continue   # (not one of the test plan's code coverage targets)
        objs = [x for b in bins for x in ("-object", b)][1:]
        r = subprocess.run([cov, "export", "-format=text", "-summary-only", "-instr-profile", pd] + objs,
                           capture_output=True, text=True)
        try:
            data = json.loads(r.stdout)["data"][0]
        except (ValueError, KeyError, IndexError):
            continue
        files = []
        for f in data.get("files", []):
            ln = f["summary"]["lines"]
            files.append({"file": f["filename"], "covered": ln["covered"], "executable": ln["count"],
                          "percent": round(ln["percent"], 2)})
        ln = data["totals"]["lines"]
        res["products"].append({"name": product, "binaries": bins, "covered": ln["covered"], "executable": ln["count"],
                                "percent": round(ln["percent"], 2), "files": sorted(files, key=lambda x: x["file"])})
        tot_c, tot_n = tot_c + ln["covered"], tot_n + ln["count"]
        r = subprocess.run([cov, "export", "-format=lcov", "-instr-profile", pd] + objs, capture_output=True, text=True)
        lcov.append(r.stdout)
    res["lines"] = {"covered": tot_c, "executable": tot_n, "percent": round(100.0 * tot_c / tot_n, 2) if tot_n else 0.0}
    res["finished"] = round(time.time(), 3)
    with open(os.path.join(out, "lcov.info"), "w") as f:
        f.write("".join(lcov))
    with open(os.path.join(out, "coverage.json"), "w") as f:
        json.dump(res, f, indent=1)
    lines = ["%-70s %s" % ("Name", "Coverage"), "%s %s" % ("-" * 70, "-" * 15)]
    for p in res["products"]:
        lines.append("%-70s %.2f%% (%d/%d)" % (p["name"], p["percent"], p["covered"], p["executable"]))
        for f in p["files"]:
            lines.append("    %-66s %.2f%% (%d/%d)" % (f["file"], f["percent"], f["covered"], f["executable"]))
    with open(os.path.join(out, "report.txt"), "w") as f:
        f.write("\n".join(lines) + "\n")
    say("\nCode coverage (%s):\n" % out + "\n".join(lines))
    return res


RTL = {"ar", "arc", "ckb", "dv", "fa", "he", "iw", "ks", "ku", "pa-Arab", "ps", "sd", "syr", "ug", "ur", "yi"}


def locale_args(language, region, data=None):
    """The test process's arguments for xcodebuild -testLanguage L / -testRegion R (Xcode 27.2 with a scheme):
    "-AppleLanguages (L) -AppleTextDirection YES|NO" (YES: a right-to-left language), "-AppleLocale <lang>_R" (the
    language L, else the device's first)"""
    out = []
    if language:
        base = re.split(r"[-_]", language)[0]
        out += ["-AppleLanguages", "(%s)" % language, "-AppleTextDirection",
                "YES" if base in RTL or language in RTL else "NO"]
    if region:
        lang = language
        if not lang:
            lang = "en"
            try:
                with open(os.path.join(data or "", "Library/Preferences/.GlobalPreferences.plist"), "rb") as f:
                    langs = plistlib.load(f).get("AppleLanguages") or []
                if langs:
                    lang = langs[0]
            except (OSError, ValueError, plistlib.InvalidFileException):
                pass
        out += ["-AppleLocale", "%s_%s" % (re.split(r"[-_]", lang)[0], region)]
    return out


def start_error(a, names):
    """--xcodebuild: Xcode's error for an -only-testing whose first part is no test target of the run (Xcode 27.2
    refuses it, exit 70; x86sim test alone takes a bare Class for every target), else None"""
    if not a["xcodebuild"]:
        return None
    for i in a["only"]:
        p = [x for x in i.split("/") if x]
        if p and p[0] not in names:
            return ("Tests in the target \u201c%s\u201d can\u2019t be run because \u201c%s\u201d isn\u2019t a member of the "
                    "specified test plan or scheme." % (p[0], p[0]))
    return None


def enumeration_text(e, style, fmt):
    """xcodebuild -enumerate-tests' output (Xcode 27.2): text ("Plan P", tab-indented "Target T", then per depth
    "Class C" (a class, a top-level suite, or a free Swift Testing function), "Suite S" (a nested suite) / "Test t()",
    "(disabled)") or JSON (NSJSONSerialization's pretty print: sorted keys, " : "; kinds target / class / suite /
    test), hierarchical or flat ("T/C/t()" identifiers of the tests)"""
    flat = []

    def leaves(n, path):
        if n.get("children"):
            for c in n["children"]:
                leaves(c, path + [c["name"]])
        elif n["kind"] == "test":
            flat.append(("/".join(path), n["disabled"]))
    for t in e["targets"]:
        leaves(t, [t["name"]])
    off = lambda d: " (disabled)" if d else ""   # noqa: E731
    if fmt == "json":
        if style == "flat":
            v = {"disabledTests": [{"identifier": i} for i, d in flat if d],
                 "enabledTests": [{"identifier": i} for i, d in flat if not d], "testPlan": e["plan"]}
        else:
            def node(n):
                out = {"kind": n["kind"], "name": n["name"]}
                if n.get("disabled"):
                    out["disabled"] = True
                if "children" in n:
                    out["children"] = [node(c) for c in n["children"]]
                return out
            v = node({"kind": "plan", "name": e["plan"], "children": e["targets"]})
        return ns_json({"errors": [], "values": [v]})
    if style == "flat":
        return "Plan %s\n" % e["plan"] + "\n".join("\t%s%s" % (i, off(d)) for i, d in flat)
    out = ["Plan %s" % e["plan"]]

    def text(n, depth):
        label = "Class" if depth == 2 else "Suite" if n["kind"] == "suite" else "Test"
        out.append("\t" * depth + "%s %s%s" % (label, n["name"], off(n.get("disabled"))))
        for c in n.get("children") or []:
            text(c, depth + 1)
    for t in e["targets"]:
        out.append("\tTarget %s" % t["name"])
        for c in t["children"]:
            text(c, 2)
    return "\n".join(out) + "\n"


def ns_json(v, ind=0):
    """JSON as Foundation's NSJSONSerialization pretty-prints it (sorted keys, slashes not escaped): 2-space indent,
    " : ", an empty array as "[", a blank line, "]" """
    pad, sub = "  " * ind, "  " * (ind + 1)
    if isinstance(v, dict):
        if not v:
            return "{\n\n%s}" % pad
        return "{\n" + ",\n".join("%s%s : %s" % (sub, json.dumps(k, ensure_ascii=False), ns_json(v[k], ind + 1))
                                   for k in sorted(v)) + "\n%s}" % pad
    if isinstance(v, list):
        if not v:
            return "[\n\n%s]" % pad
        return "[\n" + ",\n".join(sub + ns_json(x, ind + 1) for x in v) + "\n%s]" % pad
    if v is True or v is False:
        return "true" if v else "false"
    return json.dumps(v, ensure_ascii=False)


def summary(run, results, t0):
    tests = [x for r in results for x in r["tests"]]
    counts = {k: sum(1 for x in tests if x["result"] == k) for k in ("passed", "failed", "skipped")}
    counts["expected_failures"] = sum(1 for x in tests if x["result"] == "expected_failure")
    counts["total"] = len(tests)
    ok = results and all(r["result"] == "passed" for r in results)
    return {"phone": run.phone, "device": run.dev, "runtime": run.rt, "platform": run.plat,
            "started": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(t0)), "started_unix": round(t0, 3),
            "duration": round(time.time() - t0, 3),
            "result": "passed" if ok else "failed", "counts": counts, "out": run.out, "targets": results,
            # (the .xctestrun this run used: its test plan names the run, not the products dir's first one)
            "xctestrun": os.path.abspath(run.a["xctestrun"]) if (getattr(run, "a", None) or {}).get("xctestrun") else None}


def failed_start(a):
    """x86sim test --start-error MESSAGE (the xcodebuild stand-in: a run Xcode refuses before it starts, a destination
    no device matches, an unknown test plan): nothing runs; the result bundle is Xcode's for it (the action failed to
    start, MESSAGE its issue; --start-title: its title, else the scheme's first test bundle, as Xcode names it)"""
    out = a["out"] or os.path.join(x86config.get("X86SIM_SCRATCH"), "xctest", "start-" + time.strftime("%Y%m%d-%H%M%S"))
    os.makedirs(out, exist_ok=True)
    t0 = time.time()
    s = {"phone": None, "device": None, "runtime": None, "platform": "ios",
         "started": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(t0)), "started_unix": round(t0, 3),
         "duration": 0.0, "result": "failed", "counts": {"passed": 0, "failed": 0, "skipped": 0, "expected_failures": 0,
                                                         "total": 0},
         "out": out, "targets": [], "start_error": a["start_error"], "error": a["start_error"],
         "start_title": a["start_title"], "xctestrun": os.path.abspath(a["xctestrun"]) if a["xctestrun"] else None}
    # what the xcodebuild stand-in knows of the run Xcode refused (no .xctestrun may say it: an unknown test plan)
    for k, e in (("project", "X86SIM_XCODEBUILD_PROJECT"), ("scheme", "X86SIM_XCODEBUILD_SCHEME"),
                 ("test_plan", "X86SIM_XCODEBUILD_PLAN"), ("source_root", "X86SIM_XCODEBUILD_SOURCE")):
        if os.environ.get(e):
            s[k] = os.environ[e]
    with open(os.path.join(out, "results.json"), "w") as f:
        json.dump(s, f, indent=1)
    if a["result_bundle"]:
        import xcresult
        try:
            xcresult.write(s, a["result_bundle"], None)
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
            print("x86sim test: result bundle not written: %s" % e, file=sys.stderr)
    return 1


def build_failed(a, blog):
    """x86sim test --build-log of a build that failed: no test runs; results.json and the result bundle say what Xcode's
    say then (the build's errors, "Testing cancelled because the build failed.")"""
    try:
        dev = x86config.device()
        plat, rt = device_platform(dev)
    except SystemExit:
        dev, plat, rt = None, "ios", None
    log = blog.get("log") or {}
    t0 = float(log.get("startTime") or time.time())
    out = a["out"] or os.path.join(x86config.get("X86SIM_SCRATCH"), "xctest", "build-" + time.strftime("%Y%m%d-%H%M%S"))
    os.makedirs(out, exist_ok=True)
    s = {"phone": os.path.basename(dev or "").replace("device-a64-", "", 1) or None, "device": dev, "runtime": rt,
         "platform": plat, "started": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(t0)), "started_unix": round(t0, 3),
         "duration": round(time.time() - t0, 3), "result": "failed",
         "counts": {"passed": 0, "failed": 0, "skipped": 0, "expected_failures": 0, "total": 0}, "out": out,
         "targets": [], "build": "failed", "build_log": log, "build_issues": blog.get("issues") or [],
         "error": "the build failed", "source_root": os.getcwd(),   # (xcodebuild's directory: the project's)
         # (the stand-in: the test targets the run would have run; each gets Xcode's cancelled scheduling.log)
         "cancelled_targets": [t for t in os.environ.get("X86SIM_XCODEBUILD_TESTABLES", "").split(",") if t]}
    for k in ("project", "scheme", "container"):
        if blog.get(k):
            s[k] = blog[k]
    with open(os.path.join(out, "results.json"), "w") as f:
        json.dump(s, f, indent=1)
    if a["json"] == "-":
        json.dump(s, sys.stdout, indent=1)
    elif a["json"]:
        with open(a["json"], "w") as f:
            json.dump(s, f, indent=1)
    if a["result_bundle"]:
        import xcresult
        try:
            xcresult.write(s, a["result_bundle"], None)
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
            print("x86sim test: result bundle not written: %s" % e, file=sys.stderr)
    for i in s["build_issues"]:
        if i.get("severity") == "error" and not a["quiet"]:
            print("x86sim test: build error: %s%s" % ("%s:%s: " % (i["file"], i.get("line")) if i.get("file") else "",
                                                     i.get("message")), file=sys.stderr)
    return 1


def junit(s):
    root = ET.Element("testsuites", name="x86sim test", tests=str(s["counts"]["total"]),
                      failures=str(s["counts"]["failed"]), skipped=str(s["counts"]["skipped"]), time="%.3f" % s["duration"])
    for r in s["targets"]:
        by_class = {}
        for t in r["tests"]:
            by_class.setdefault(t["class"], []).append(t)
        if "error" in r and not r["tests"]:
            ts = ET.SubElement(root, "testsuite", name=r["name"], tests="1", failures="0", errors="1", skipped="0", time="%.3f" % r["duration"])
            tc = ET.SubElement(ts, "testcase", classname=r["name"], name="(setup)", time="0")
            ET.SubElement(tc, "error", message=r["error"]).text = r["error"]
            continue
        for cls, ts_ in by_class.items():
            ts = ET.SubElement(root, "testsuite", name="%s.%s" % (r["name"], cls.split(".")[-1]), tests=str(len(ts_)),
                               failures=str(sum(1 for t in ts_ if t["result"] == "failed")), errors="0",
                               skipped=str(sum(1 for t in ts_ if t["result"] == "skipped")),
                               time="%.3f" % sum(t["duration"] or 0 for t in ts_))
            for t in ts_:
                tc = ET.SubElement(ts, "testcase", classname=cls, name=t["name"], time="%.3f" % (t["duration"] or 0))
                if t["result"] == "failed":
                    f0 = t["failures"][0] if t["failures"] else {"message": "failed", "file": None, "line": None}
                    e = ET.SubElement(tc, "failure", message=f0["message"].split("\n")[0])
                    if f0.get("file"):
                        e.set("file", f0["file"])
                        e.set("line", str(f0["line"]))
                    e.text = "\n".join(("%s:%s: %s" % (f["file"], f["line"], f["message"])) if f.get("file") else f["message"]
                                       for f in t["failures"])
                elif t["result"] == "skipped":
                    ET.SubElement(tc, "skipped", message=t.get("skip_message", ""))
                elif t["result"] == "expected_failure":   # not a failure (Xcode: Expected Failure): said in its output
                    ET.SubElement(tc, "system-out").text = "\n".join(
                        "Expected failure%s: %s%s" % (" (%s)" % f["reason"] if f.get("reason") else "",
                                                      "%s:%s: " % (f["file"], f["line"]) if f.get("file") else "",
                                                      f["message"]) for f in t.get("expected_failures") or [])
    ET.indent(root)
    return ET.tostring(root, encoding="unicode", xml_declaration=True) + "\n"


def multi_line(s, where, parallel=False):
    """an XCTest line as xcodebuild prints it when it tests on several destinations ("Test suite 'X' started on
    'iPhone 18 Pro - xctest (7668)'", "Test case 'C.t()' passed on '...' (0.117 seconds)"); None for the others.
    parallel: a parallel testing worker's, where xcodebuild prints the class suites only (no "Selected tests",
    "All tests" or "<bundle>.xctest" one)"""
    m = R_SUITE.match(s)
    if m and m.group(2) == "started":
        if parallel and (m.group(1) in ("Selected tests", "All tests") or m.group(1).endswith(".xctest")):
            return None
        return "Test suite '%s' started on '%s'" % (m.group(1), where)
    m = R_CASE_END.match(s)
    if m:
        name = m.group(2) if m.group(2).endswith(")") else m.group(2) + "()"
        return "Test case '%s.%s' %s on '%s' (%.3f seconds)" % (m.group(1).split(".")[-1], name, m.group(3), where,
                                                               float(m.group(4)))
    return None


def xcodebuild_report(s, action, p):
    """xcodebuild's own closing lines (Xcode 27.2): where the result bundle is, the failing tests as it names them
    (XCTest's "Class.test()", Swift Testing's "<innermost suite>.test()" or the function alone), its verdict"""
    p("")   # (Xcode 27.2: a blank line after the tests' output, every run)
    p("Test session results, code coverage, and logs:")
    p("\t%s" % (s.get("result_bundle") or s["out"]))
    p("")
    names, seen = [], set()   # each failing test once per failure (a test plan runs it once per configuration)
    system = ["%s (%s)" % (r["system_failure"]["name"], r["system_failure"]["message"])
              for r in s["targets"] if r.get("system_failure")]
    def failed_once(t):   # (Xcode 27.2 lists a test that failed in any run, a retried flaky one too)
        return t["result"] == "failed" or any(i.get("result") == "failed" for i in t.get("iterations") or [])
    # a build that failed before the run (build-for-testing test-without-building): its errors first (Xcode 27.2)
    build_errors = [i.get("message") for i in s.get("build_issues") or [] if i.get("severity") == "error"] \
        if s.get("build_action") == "separate" and s.get("build") == "failed" else []
    for r, t in ((r, t) for r in s["targets"] for t in r["tests"] if failed_once(t) and not t.get("system")):
        if t.get("swift_testing"):
            n = ".".join((t.get("suite") or [])[-1:] + [t["name"]])
        else:
            n = "%s.%s" % (t["class"].split(".")[-1], t["name"] if t["name"].endswith(")") else t["name"] + "()")
        # (Xcode 27.2 lists a name once per failure message: two targets' testB_crash() twice, "Crash: XCTestDemo
        # at ..." and "Crash: xctest at ..."; their testB_hang() once, both "Test exceeded execution time ...")
        key = (n, tuple(f.get("message") for f in t.get("failures") or []))
        if key not in seen:
            seen.add(key)
            names.append(n)
    # Xcode 27.2: a passing run's verdict on stdout; a failing run's "Failing tests:" / "Testing failed:" blocks and
    # verdict on stderr, after xcodebuild's IDETestOperationsObserverDebug timing lines (stderr either way)
    e = (lambda *x: print(*x, file=sys.stderr, flush=True)) if p is print else p
    sys.stdout.flush()
    ide_debug_lines(e)
    failed = s["result"] != "passed" or bool(build_errors)
    out = e if failed else p
    if build_errors:
        out("Testing failed:")
        for n in build_errors:
            out("\t%s" % n)
        out("")
    if names and failed:   # (Xcode 27.2: a run that passed, a flaky test passing on retry, lists none)
        out("Failing tests:")
        for n in names:
            out("\t%s" % n)
        out("")
    if system:   # (a test process that ended before any test ran: Xcode's "encountered an error")
        out("Testing failed:")
        for n in system:
            out("\t%s" % n)
        out("")
    out("** TEST %s%s **" % ("EXECUTE " if action == "test-without-building" else "", "FAILED" if failed else "SUCCEEDED"))
    out("")
    sys.stderr.flush()
    if not s.get("_multi"):   # (several destinations: each device's "Testing started" came first)
        p("Testing started")
    for ln in PARALLEL_LINES:
        p(ln)


STARTED = time.time()
PARALLEL_LINES = []


# a UI test's launch of an app (XCTest's activity line)
R_LAUNCH = re.compile(r"^\s+t = +\S+ +Launch (\S+)$")


def nslog_stamp():
    now = time.time()
    return time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(now)) + ".%03d" % int((now % 1) * 1000)


def launch_parameters_lines():
    """xcodebuild's lines (stderr) when it launches the app a UI test asks for, Xcode 27.2's (no debugger: none
    attached to a command line run)"""
    who = "%s xcodebuild[%d:%d] [MT] IDELaunchParametersSnapshot: " % (nslog_stamp(), os.getppid(), threading.get_native_id())
    sys.stdout.flush()
    print("%sdebugger version lookup failed for path '<nil>': noURL\n%sno debugger version" % (who, who),
          file=sys.stderr, flush=True)


def ide_debug_lines(e):
    """xcodebuild's own debug lines at the end of a test run (NSLog format: date, process [pid:thread], subsystem)"""
    el = time.time() - STARTED
    now = time.time()
    stamp = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(now)) + ".%03d" % int((now % 1) * 1000)
    who = "xcodebuild[%d:%d] [MT] IDETestOperationsObserverDebug: " % (os.getppid(), threading.get_native_id())
    e("%s %s%.3f elapsed -- Testing started completed." % (stamp, who, el))
    e("%s %s0.000 sec, +0.000 sec -- start" % (stamp, who))
    e("%s %s%.3f sec, +%.3f sec -- end" % (stamp, who, el, el))


def report(s, quiet, action=None):
    """x86sim test's closing lines: the failing tests and TEST SUCCEEDED / FAILED (--xcodebuild: xcodebuild's own)"""
    c = s["counts"]
    p = (lambda *x: print(*x, file=sys.stderr)) if quiet == "json" else print
    if s.get("enumeration"):   # xcodebuild -enumerate-tests: its closing lines, then the list (or the file)
        e = s["enumeration"]
        text = enumeration_text(e, e.get("style"), e.get("format"))
        listing = (text + "\n").encode() if e.get("output") in (None, "-") and action and p is print else None
        if listing is not None:
            # xcodebuild writes the list into its buffered standard output (4096-byte blocks go out as they fill)
            # and its closing lines straight to it, then the rest of the list at its exit: a list past 4096 bytes is
            # cut there by the closing lines (Xcode 27.2, byte for byte)
            n = len(listing) // 4096 * 4096
            sys.stdout.flush()
            sys.stdout.buffer.write(listing[:n])
            sys.stdout.buffer.flush()
        if action:
            p("")
            p("Test session results, code coverage, and logs:")
            p("\t%s" % (s.get("result_bundle") or s["out"]))
            p("")
            p("** TEST %sSUCCEEDED **" % ("EXECUTE " if action == "test-without-building" else ""))
            p("")
        if listing is not None:
            sys.stdout.flush()
            sys.stdout.buffer.write(listing[n:])
            sys.stdout.buffer.flush()
        elif e.get("output") in (None, "-"):
            p(text)   # (--json -: on stderr, the JSON answer has the tree)
        else:
            with open(e["output"], "w") as f:
                f.write(text)
        return
    if action and s.get("start_error"):   # xcodebuild's one line, no report
        name = s.get("scheme_name") or "Tests"
        # ("project" for xcodebuild -project, "workspace" for -workspace and a package: the stand-in says which)
        print("xcodebuild: error: Failed to build %s %s with scheme %s.: %s" % (
              os.environ.get("X86SIM_XCODEBUILD_CONTAINER") or "workspace", s.get("project_name") or name, name,
              s["start_error"]), file=sys.stderr, flush=True)
        return
    if action:
        return xcodebuild_report(s, action, p)
    p("\nTest session results: %s" % s["out"])
    xf = c.get("expected_failures") or 0
    p("\t%d tests: %d passed, %d failed, %d skipped%s in %.1f s on %s" % (
        c["total"], c["passed"], c["failed"], c["skipped"], ", %d expected failure%s" % (xf, "" if xf == 1 else "s") if xf else "",
        s["duration"], s["phone"]))
    fails = [(r, t) for r in s["targets"] for t in r["tests"] if t["result"] == "failed"]
    errs = [r for r in s["targets"] if "error" in r]
    if fails or errs:
        p("\nFailing tests:")
        for r, t in fails:
            if t.get("swift_testing") or t.get("system"):   # Swift Testing: as Xcode names it (Suite/test()); a
                p("\t%s: %s" % (r["name"], t["identifier"]))          # system failure: its own name
            else:
                n = t["name"] if t["name"].endswith(")") else t["name"] + "()"   # "positive(x:)" keeps its own
                p("\t%s: %s.%s" % (r["name"], t["class"].split(".")[-1], n))
            for f in t["failures"]:
                where = "%s:%s: " % (f["file"], f["line"]) if f.get("file") else ""
                p("\t\t%s%s" % (where, f["message"].split("\n")[0]))
        for r in errs:
            p("\t%s: %s" % (r["name"], r["error"]))
    p("\n** TEST %s **" % ("SUCCEEDED" if s["result"] == "passed" else "FAILED"))


# ---------------------------------------------------------------------------------------------------------------------

def fetch_platform(args):
    """Copy what x86sim test needs of <Platform>.platform from the Darwin SDK `x86sim dev setup sdk --xip Xcode.xip`
    builds on Linux (or --platform DIR, a copy of Xcode's Contents/Developer/Platforms) into sdks/."""
    plat = next((x for x in args if not x.startswith("-")), "ios")
    if plat not in PLATFORMS:
        die("fetch-platform ios|tvos|watchos|xros [--platform DIR]")
    name = PLATFORMS[plat]
    given = args[args.index("--platform") + 1] if "--platform" in args[:-1] else None
    dst = os.path.join(ROOT, "sdks")
    sdk_plat = os.path.join(dst, name + ".platform")
    src = find_platform(name, given)
    if os.path.realpath(src) == os.path.realpath(sdk_plat):
        print(sdk_plat)
        return
    print("x86sim test: copying %s's XCTest files from %s into %s" % (name, src, dst), file=sys.stderr)
    for part in PLATFORM_PARTS + ["usr/lib/XCTest.swiftmodule"]:
        s, d = os.path.join(src, "Developer", part), os.path.join(sdk_plat, "Developer", part)
        if not os.path.exists(s):
            continue
        os.makedirs(os.path.dirname(d), exist_ok=True)
        if os.path.isdir(s):
            shutil.rmtree(d, ignore_errors=True)
            shutil.copytree(s, d, symlinks=True)
        else:
            shutil.copy2(s, d)
    print(sdk_plat)


def parse(argv):
    a = {"xctestrun": None, "products": None, "app": None, "bundles": [], "runner": None, "spm": None, "only": [],
         "skip": [], "targets": [], "platform": None, "out": None, "json": None, "junit": None, "timeout": float(os.environ.get("X86SIM_TEST_TIMEOUT") or 1800),
         "verbose": False, "quiet": False, "coverage": False, "no_recording": False, "result_bundle": None, "result_stream": None,
         "built": False, "build_log": None, "xcodebuild": None, "start_error": None, "start_title": None,
         "iterations": None, "retry": False, "until_failure": False, "timeouts": None, "default_allowance": None,
         "max_allowance": None, "only_config": [], "skip_config": [], "more_phones": [], "multi": False, "relaunch": False,
         "multi_child": False, "serial_destinations": False, "max_destinations": None, "parallel": None,
         "parallel_workers": None, "clones_only": False, "collect_diagnostics": "on-failure", "enumerate": False, "enum_style": "hierarchical", "enum_format": "text",
         "enum_output": "-", "test_language": None, "test_region": None, "record_baselines": False, "baselines_project": None,
         "console_device": None, "worker_child": False, "capture_dir": None}
    it = iter(argv)
    for x in it:
        k, _, v = x.partition("=") if x.startswith("--") else (x, "", "")
        if x.startswith("-only-testing:") or x.startswith("-skip-testing:"):
            a["only" if x[1] == "o" else "skip"].append(x.split(":", 1)[1])
            continue

        def val():
            return v if v else next(it, None) or die("%s needs a value" % k)
        if k == "--xctestrun":
            a["xctestrun"] = val()
        elif k == "--products":
            a["products"] = val()
        elif k == "--app":
            a["app"] = val()
        elif k == "--test-bundle":
            a["bundles"].append(val())
        elif k == "--ui-test-runner":
            a["runner"] = val()
        elif k == "--spm":
            a["spm"] = val()
        elif k == "--only-testing":
            a["only"].append(val())
        elif k == "--skip-testing":
            a["skip"].append(val())
        elif k == "--target":
            a["targets"].append(val())
        elif k == "--platform":
            a["platform"] = val()
        elif k == "--out":
            a["out"] = val()
        elif k == "--json":
            a["json"] = val()
        elif k == "--junit":
            a["junit"] = val()
        elif k == "--console-device":
            a["console_device"] = val()
        elif k == "--worker-child":
            a["worker_child"] = True
        elif k == "--record-baselines":
            a["record_baselines"] = True
        elif k == "--baselines-project":
            a["baselines_project"] = val()
        elif k == "--parallel-testing":
            a["parallel"] = val().upper() in ("YES", "1", "TRUE") if "=" in x else True
        elif k == "--parallel-workers":
            a["parallel_workers"] = int(val())
        elif k == "--build-only":
            a["build_only"] = True
        elif k == "--parallel-clones-only":
            a["clones_only"] = True
        elif k == "--collect-test-diagnostics":
            a["collect_diagnostics"] = val()
        elif k == "--enumerate-tests":
            a["enumerate"] = True
        elif k == "--enumeration-style":
            a["enum_style"] = val()
        elif k == "--enumeration-format":
            a["enum_format"] = val()
        elif k == "--enumeration-output":
            a["enum_output"] = val()
        elif k == "--test-language":
            a["test_language"] = val()
        elif k == "--test-region":
            a["test_region"] = val()
        elif k == "--multi-child":
            a["multi_child"] = True
        elif k == "--serial-destinations":
            a["serial_destinations"] = True
        elif k == "--max-concurrent-destinations":
            a["max_destinations"] = int(val())
        elif k == "--also-on":
            a["more_phones"].append(val())
        elif k == "--only-test-configuration":
            a["only_config"].append(val())
        elif k == "--skip-test-configuration":
            a["skip_config"].append(val())
        elif k == "--test-iterations":
            a["iterations"] = int(val())
        elif k == "--test-repetition-relaunch":
            a["relaunch"] = True
        elif k == "--retry-tests-on-failure":
            a["retry"] = True
        elif k == "--run-tests-until-failure":
            a["until_failure"] = True
        elif k == "--test-timeouts-enabled":
            a["timeouts"] = val().upper() in ("YES", "1", "TRUE")
        elif k == "--default-test-execution-time-allowance":
            a["default_allowance"] = int(float(val()))
        elif k == "--maximum-test-execution-time-allowance":
            a["max_allowance"] = int(float(val()))
        elif k == "--xcodebuild":
            a["xcodebuild"] = val()
            if a["xcodebuild"] not in ("test", "test-without-building"):
                die("--xcodebuild: test or test-without-building")
        elif k == "--built":
            a["built"] = True
        elif k == "--build-log":
            a["build_log"] = val()
        elif k == "--start-error":
            a["start_error"] = val()
        elif k == "--start-title":
            a["start_title"] = val()
        elif k == "--result-bundle":
            a["result_bundle"] = val()
        elif k == "--result-stream":
            a["result_stream"] = os.path.abspath(val())
        elif k == "--timeout":
            a["timeout"] = float(val())
        elif k == "--verbose":
            a["verbose"] = True
        elif k == "--coverage":
            a["coverage"] = True
        elif k == "--capture-on-failure":
            a["capture_dir"] = val()
        elif k == "--no-screen-recording":
            a["no_recording"] = True
        elif k == "--quiet":
            a["quiet"] = True
        elif k in ("-h", "--help", "help"):
            print(USAGE)
            sys.exit(0)
        elif x.endswith(".xctestrun") and not a["xctestrun"]:
            a["xctestrun"] = x
        else:
            die("unknown argument %s\n%s" % (x, USAGE))
    if a["json"] == "-":
        a["quiet"] = "json"
    return a


ORIG_ARGV = []


def main(argv):
    global ORIG_ARGV
    ORIG_ARGV = list(argv)
    if argv and argv[0] == "fetch-platform":
        return fetch_platform(argv[1:])
    if any(x.split("=", 1)[0] in ("--shards", "--shard-on") for x in argv):
        import xcshard   # one run spread over several running devices (x86Sim's own: xcshard.py)
        return xcshard.main(argv)
    a = parse(argv)
    if os.environ.get("X86SIM_XCODEBUILD_PACKAGE") and not a.get("spm_project"):
        # (the stand-in's package built by Swift Build, its test bundles run: the package names the bundle's project)
        a["spm_project"] = os.environ["X86SIM_XCODEBUILD_PACKAGE"]
    blog = None
    if a["start_error"]:
        return failed_start(a)
    if a["build_log"]:
        try:
            with open(a["build_log"]) as f:
                blog = json.load(f)
        except (OSError, ValueError) as e:
            die("--build-log %s: %s" % (a["build_log"], e))
        if blog.get("status") == "failed":
            if os.environ.get("X86SIM_XCODEBUILD_BUILD_ACTION") != "separate":
                return build_failed(a, blog)
            # build-for-testing test-without-building: Xcode runs what was built anyway (its errors in the closing block)
            a["_build_failed"] = True
    if not (a["xctestrun"] or a["app"] or a["bundles"] or a["runner"] or a["spm"]):
        die("nothing to run\n" + USAGE)
    phones = [None] + list(a["more_phones"])   # None: the device x86sim picked (X86SIM_DEVICE)
    a["multi"] = len(phones) > 1 or a["multi_child"] or a["worker_child"]
    first_dev = os.environ.get("X86SIM_DEVICE")
    if len(phones) > 1 and not a["serial_destinations"]:
        return concurrent_destinations(argv, a, phones)
    results = []
    for ph in phones:
        if ph is not None:
            dev = device_path(ph)
            if not dev:
                die("no device %s" % ph)
            os.environ["X86SIM_DEVICE"] = dev
            x86config._cfg = None   # config.sh again, for this device
            if "simctl" in sys.modules:   # simctl binds its device's data dir when imported
                import importlib
                importlib.reload(sys.modules["simctl"])
        b = dict(a)
        if ph is not None and a["out"]:
            b["out"] = "%s-%s" % (a["out"].rstrip("/"), ph)
        s, run, root = run_on_device(b, blog)
        results.append((s, run, root))
    if first_dev is not None:
        os.environ["X86SIM_DEVICE"] = first_dev
        x86config._cfg = None
    summaries = [r[0] for r in results]
    s = summaries[0]
    if a["result_stream"] and len(summaries) == 1:
        s["result_stream"] = a["result_stream"]   # (xcodebuild -resultStreamPath: written with the bundle)
    if a["result_bundle"]:
        import xcresult
        try:
            if len(summaries) > 1:   # one action per device, as xcodebuild with several -destination
                xcresult.write_many(summaries, a["result_bundle"], results[0][2])
            else:
                xcresult.write(s, a["result_bundle"], results[0][2])
            for x in summaries:
                x["result_bundle"] = os.path.abspath(a["result_bundle"])
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
            print("x86sim test: result bundle not written: %s" % e, file=sys.stderr)
    if a["json"] == "-":
        json.dump(s if len(summaries) == 1 else summaries, sys.stdout, indent=1)
        print()
    elif a["json"]:
        with open(a["json"], "w") as f:
            json.dump(s if len(summaries) == 1 else summaries, f, indent=1)
    if a["multi_child"] or a["worker_child"]:
        pass   # one of several destinations / a parallel worker on a clone: the parent reports
    elif len(summaries) == 1:
        report(s, a["quiet"], a["xcodebuild"])
    else:
        merged = dict(s, targets=[t for x in summaries for t in x["targets"]], _multi=True,
                      result="passed" if all(x["result"] == "passed" for x in summaries) else "failed")
        if a["xcodebuild"]:
            report(merged, a["quiet"], a["xcodebuild"])
        else:
            for x in summaries:
                report(x, a["quiet"])
    if any(x.get("start_error") for x in summaries):
        return 70   # xcodebuild's exit status for it
    if all(x.get("enumeration") for x in summaries):
        return 0   # (-enumerate-tests: nothing ran)
    if not all(x["targets"] for x in summaries):
        return 2
    return 0 if all(x["result"] == "passed" for x in summaries) else 1


def strip_args(argv, drop_with_value, drop=()):
    """argv without the options named (and their values)"""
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


def concurrent_destinations(argv, a, phones):
    """Several devices at once, as xcodebuild tests its destinations (at most --max-concurrent-destinations, Xcode's
    -maximum-concurrent-test-simulator-destinations, default 4): an x86sim test of each device in its own process
    (--multi-child: xcodebuild's per-destination lines, its results.json), then one result bundle and the closing
    lines over all of them"""
    import concurrent.futures
    devs = [os.environ.get("X86SIM_DEVICE")] + [device_path(p) for p in phones[1:]]
    for p, d in zip(phones, devs):
        if not d:
            die("no device %s" % p)
    work = tempfile.mkdtemp(prefix="dests-", dir=x86config.get("X86SIM_SCRATCH"))
    base = strip_args(argv, ("--also-on", "--result-bundle", "--json", "--junit", "--out", "--max-concurrent-destinations"))
    limit = a["max_destinations"] or 4
    if a["xcodebuild"] and not a["quiet"]:
        print("Testing on multiple destinations concurrently. Note that it is not possible to run tests in parallel on "
              "individual destinations in this mode. Pass -disable-concurrent-destination-testing instead to allow tests "
              "to run in parallel on each destination, but have the destinations run serially.Maximum concurrent test "
              "device destinations is unlimited. (Adjust this with -maximum-concurrent-test-device-destinations.) "
              "Maximum concurrent test simulator destinations is set to %d. (Adjust this with "
              "-maximum-concurrent-test-simulator-destinations.)" % limit, flush=True)

    def one(i):
        js = os.path.join(work, "%d.json" % i)
        cmd = [sys.executable, os.path.abspath(__file__)] + base + ["--multi-child", "--json", js]
        if a["out"]:
            cmd += ["--out", a["out"] if i == 0 else "%s-%s" % (a["out"].rstrip("/"), phones[i])]
        subprocess.run(cmd, env=dict(os.environ, X86SIM_DEVICE=devs[i]))
        try:
            with open(js) as f:
                return json.load(f)
        except (OSError, ValueError):
            return None
    with concurrent.futures.ThreadPoolExecutor(max_workers=limit) as ex:
        summaries = list(ex.map(one, range(len(devs))))
    shutil.rmtree(work, ignore_errors=True)
    missing = [p or "the first device" for p, x in zip(phones, summaries) if x is None]
    summaries = [x for x in summaries if x is not None]
    if missing:
        print("x86sim test: no results from %s" % ", ".join(missing), file=sys.stderr)
    if not summaries:
        return 2
    if a["result_bundle"]:
        import xcresult
        try:
            products = None
            if a["xctestrun"]:
                products = load_xctestrun(a["xctestrun"], a["products"])[0]
            failed_start = [x for x in summaries if x.get("start_error")]
            if failed_start:   # Xcode's bundle of a run that failed to start: one action, no destination
                xcresult.write(failed_start[0], a["result_bundle"], products)
            elif len(summaries) > 1:
                xcresult.write_many(summaries, a["result_bundle"], products)
            else:
                xcresult.write(summaries[0], a["result_bundle"], products)
            for x in summaries:
                x["result_bundle"] = os.path.abspath(a["result_bundle"])
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as e:
            print("x86sim test: result bundle not written: %s" % e, file=sys.stderr)
    if a["json"]:
        if a["json"] == "-":
            json.dump(summaries, sys.stdout, indent=1)
            print()
        else:
            with open(a["json"], "w") as f:
                json.dump(summaries, f, indent=1)
    if any(x.get("start_error") for x in summaries):   # (the same selection on each device: Xcode's one error)
        report(next(x for x in summaries if x.get("start_error")), a["quiet"], a["xcodebuild"])
        return 70
    ok = all(x["result"] == "passed" for x in summaries) and not missing
    merged = dict(summaries[0], targets=[t for x in summaries for t in x["targets"]], _multi=True,
                  result="passed" if ok else "failed")
    if a["xcodebuild"]:
        report(merged, a["quiet"], a["xcodebuild"])
    else:
        for x in summaries:
            report(x, a["quiet"])
    return 0 if ok else 1


def record_run_baselines(a, run, s):
    """--record-baselines: the run's performance metrics as the project's baselines (record_baselines())"""
    proj = a.get("baselines_project")
    if not proj and a.get("xctestrun"):
        try:
            with open(a["xctestrun"], "rb") as f:
                d = plistlib.load(f)
            md = d.get("__xctestrun_metadata__") or {}
            ci = md.get("ContainerInfo") or d.get("ContainerInfo") or {}
            import xcresult
            src = xcresult.xctestrun_source_root(a["xctestrun"], d)
            if src and ci.get("ContainerName"):
                proj = os.path.join(src, ci["ContainerName"] + ".xcodeproj")
        except (OSError, ValueError, plistlib.InvalidFileException):
            pass
    if not proj or not os.path.isdir(proj):
        print("x86sim test: --record-baselines needs the project (--baselines-project P.xcodeproj)", file=sys.stderr)
        return
    code, pid = run.device_ids()
    for t in s["targets"]:
        if any(x.get("metrics") for x in t["tests"]):
            d = record_baselines(proj, t["name"], t["tests"], code, pid)
            if d:
                s.setdefault("baselines", []).append(d)
                if not a["quiet"]:
                    print("x86sim test: %s: baselines set in %s (rebuild to use them)" % (t["name"], d), file=sys.stderr)
            else:
                print("x86sim test: %s: no target of that name in %s" % (t["name"], proj), file=sys.stderr)


def device_path(name):
    """a device by name (as x86sim names them: var/device-a64-<name>), folder or path"""
    for c in (name, os.path.join(ROOT, "var", name), os.path.join(ROOT, "var", "device-a64-" + name)):
        if os.path.isdir(c) and os.path.exists(os.path.join(c, "runtime")):
            return os.path.realpath(c)
    return None


def run_on_device(a, blog):
    """The run on one device (X86SIM_DEVICE): its summary, written as results.json and junit.xml"""
    run = Runner(a)
    try:
        if a["xctestrun"]:
            root, targets = load_xctestrun(a["xctestrun"], a["products"])
        elif a["spm"]:
            root, targets = spm_targets(a, run.plat)
            if a.get("build_only"):   # (xcodebuild build-for-testing of a package: built, nothing runs)
                sys.exit(0)
        else:
            root, targets = explicit_targets(a)
    except (RuntimeError, OSError, plistlib.InvalidFileException) as e:
        die(str(e))
    if a["multi"] and a["xcodebuild"] and not a["quiet"] and not a["worker_child"]:
        print("Testing started", flush=True)
    s = run.run(root, targets)
    if s.get("start_error"):   # xcodebuild's error line names the .xctestrun's project and scheme
        import xcresult
        info = xcresult.xctestrun_info({"xctestrun": a["xctestrun"]}, root) if a["xctestrun"] else {}
        s["project_name"], s["scheme_name"] = info.get("project"), info.get("scheme")
    if a["built"] or blog:
        s["build"] = "failed" if a.get("_build_failed") else "succeeded"   # the result bundle's build action
    if blog:
        s["build_log"], s["build_issues"] = blog.get("log"), blog.get("issues") or []
    if s.get("build") and os.environ.get("X86SIM_XCODEBUILD_BUILD_ACTION") == "separate":
        # xcodebuild build-for-testing test-without-building on one command line: the build is its own action in the
        # result bundle (Xcode 27.2: a "Build" record, then the run's "Action" record with the build not requested)
        s["build_action"] = "separate"
    s["collect_diagnostics"] = a["collect_diagnostics"]
    if a.get("spm_project"):   # the package: the .xcresult's project and scheme, as Xcode names them
        s.setdefault("container", "workspace")   # (Xcode tests a package as a workspace)
        s.setdefault("project", a["spm_project"])
        if os.environ.get("X86SIM_XCODEBUILD_SCHEME"):   # (the scheme xcodebuild was given: "<Package>-Package")
            s.setdefault("scheme", os.environ["X86SIM_XCODEBUILD_SCHEME"])
    if a["record_baselines"]:
        record_run_baselines(a, run, s)
    with open(os.path.join(run.out, "results.json"), "w") as f:
        json.dump(s, f, indent=1)
    x = junit(s)
    with open(os.path.join(run.out, "junit.xml"), "w") as f:
        f.write(x)
    if a["junit"] and not a["multi"]:
        with open(a["junit"], "w") as f:
            f.write(x)
    if a["multi"] and a["xcodebuild"] and not a["quiet"] and not a["worker_child"]:
        if not s.get("start_error"):
            print("Testing %s on '%s'" % ("passed" if s["result"] == "passed" else "failed", s["phone"]), flush=True)
    return s, run, root


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
