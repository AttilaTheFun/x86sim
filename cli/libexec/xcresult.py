#!/usr/bin/env python3
"""x86Sim: write an `x86sim test` run (its results.json) as an Xcode .xcresult bundle, the format Xcode 27.2 writes
(legacy commands format 3.60, storage "fileBacked2"), so that a Mac's `xcrun xcresulttool` reads it like one Xcode made:
`get test-results summary|tests|test-details|activities`, `export attachments`, `get object --legacy`, `get log`.

    python3 cli/libexec/xcresult.py results.json OUT.xcresult [--products DIR]
    xcresult.write(summary, bundle_path, products_root=None)

The bundle is Info.plist + Data/. Format facts (measured on bundles Xcode 27.2 wrote, checked with its xcresulttool):

- Every object is a pair of files: Data/data.<id> (the stored bytes) and Data/refs.<id> (the ids it references).
  id = "0~" + base64url(BLAKE2b-512(R + stored)), with padding, where R is the concatenation of the refs file's entries
  (each 0x00 + the referenced object's 64-byte digest) and `stored` is the file's bytes as written (compressed or
  not): an object's id covers the ids it points to, so the graph is a Merkle tree written leaves first.
- refs.<id>: a count, then per reference a length (65) and 0x00 + digest. Counts and lengths are DER-style: below
  0x80 one byte, else 0x80|n followed by n big-endian bytes (0x81 0xce = 206 refs). No refs: the single byte 0x00.
  Typed objects list their refs sorted by id string (no duplicates); directory objects in entry order.
- data.<id> is zstd (one frame, content size in the header) or raw: Xcode stores incompressible payloads (mp4, tiny
  objects) as they are; xcresulttool tells them apart by the zstd magic 28 b5 2f fd.
- Typed objects ("[T" ...): `[` type fields `]`. type: `T` + typedef the first time a type is used as an object's
  type in that data blob, `S<len>:Name` after. typedef: `[K2:_nV<len>:Name]`, with `K2:_s` + the supertype's typedef
  before the `]` (ActionTestSummary <- ActionTestSummaryIdentifiableObject <- ActionAbstractTestSummary); a type
  defined only as a supertype is not "seen" (it is spelled out again in every subtype's T). Fields: `K<len>:key`
  value, keys sorted. Values are objects; leaf values (String, Int, Double, Bool, Date) are `[<type>K2:_vV<len>:text]`
  (Bool "true"/"false", Date "2026-11-27T19:58:17.688-0700"); Array is the type then its elements, nothing else; a
  missing optional is left out. Every <len> is the UTF-8 byte length.
- Directories (diagnostics, coverage archives) are JSON data objects: [{"name": ..., "type": 1 file | 2 dir}], the
  referenced objects in the same order as the entries.
- xcresulttool's test-results commands are computed from the legacy graph (no database in the bundle): root
  ActionsInvocationRecord -> actions[ActionRecord].actionResult.testsRef -> ActionTestPlanRunSummaries ->
  testableSummaries (one per target) -> ActionTestSummaryGroup "All tests" -> "<Target>.xctest" -> class ->
  ActionTestMetadata.summaryRef -> ActionTestSummary (failureSummaries, skipNoticeSummary, activitySummaries with the
  attachments' payloadRef). Its "Unit test bundle" / "UI test bundle" node comes from testKind ("app hosted",
  "xctest-tool hosted", "UI"); test ids are "Class/test()" for Swift tests ("()" from Xcode's naming, not XCTest's log).
- Expected failures (XCTExpectFailure, Swift Testing's withKnownIssue; results.json's result "expected_failure" and
  "expected_failures"): testStatus "Expected Failure", ActionTestSummary.expectedFailures = ActionTestExpectedFailure
  {failureReason: the reason / known issue's comment (left out without one), failureSummary: the issue's
  ActionTestFailureSummary with isTopLevelFailure false, isTopLevelFailure true, uuid}; a failed test keeps its
  expected failures too. They are not in the issues' testFailureSummaries, nor in ResultMetrics (xcresulttool's
  summary counts them, "expectedFailures", from the statuses); test-results tests names each by its reason, else
  "<file name>:<line>: <message>". A known issue that did not occur is a failure of issueType "Unmatched Expected
  Failure" ("Expected failure 'why' but none recorded", "Known issue was not recorded").
- Issues' call stacks (sourceCodeContext.callStack): every frame of the stack XCTest / Swift Testing captured, as
  SourceCodeFrame {addressString: the address in decimal, one before it for a return address}; only frames in the
  test bundle that symbolicate to a source line have symbolInfo {imageName: the image's name, symbolName: swift-demangle
  --simplified ("closure #1 in Known.thrown()"), location}: macro expansions (#expect, @Test's thunks) and
  compiler-generated code have none. The UI test runner's frames (an image Xcode lists in symbolicationImageNames,
  without debug info) have symbolInfo without a location: "_XCTRunnerRunTests", the runTestsInBackground: block,
  "main"; test-details does not show them. test-details shows the frames with a location as "Source Code Reference"s; a
  known issue that was not recorded has no stack (test-details: one reference named "" at the issue's location).
- A failed #expect / #require: ActionTestFailureSummary.expression = TestExpression {sourceCode, value: TestValue
  {description, debugDescription, typeName, fullyQualifiedTypeName, isCollection, label, children: TestValue}: an
  array's elements and a dictionary's (key: value) pairs (unlabelled, each pair's children labelled "key" / "value"),
  an optional's "some", a struct's properties by name; subexpressions: the same, nested, and for an expression with
  none of its own one per labelled child of its value (source = the label: "x", "y" under "Point(x: 1, y: 2)")}
  (test-details: "Results" with "<subexpression> : <value>", "_" for one whose value is its source, a collection's
  "<source> : 3 elements" with "0 : 1" ... under it). XCTest's assertions have none.
- Line numbers: ActionTestFailureSummary.lineNumber is 1-based; the TestFailureIssueSummary's document URL
  (#StartingLineNumber=) is 0-based, one less.
- The screen recording's attachment is named "kXCTAttachmentScreenRecording" (xcresulttool shows "Screen Recording
  <date>.mp4"); XCTest's automatic screenshots keep their kXCTAttachmentLegacyScreenImageData name.
- A UI test's activities (results.json's test "activities", XCTest's tree from libsimshim): ActionTestActivitySummary
  {title, activityType, uuid (XCTest's), start, finish, attachments, subactivities}, every activity XCTest ran
  ("Start Test at ...", "Set Up", "Open ...", ..., "Tear Down"), each attachment in the activity it was added to
  (inActivityIdentifier = its index there, filename "<name>_<index>_<activity uuid>.<ext>", the extension after a
  "." in the name: "App UI hierarchy for com.x_0_<uuid>.y"; an element snapshot "Snapshot_<index>_<uuid>"), the
  screen recording in "Start Test at". A failed UI test of Apple's has no failure screenshot while the screen is
  recorded: its "Collecting debug information to assist test failure triage" activity holds "App UI hierarchy for
  <bundle id>" (text) and kXCTAttachmentLegacySnapshot (xcresulttool: "UI Snapshot <date>").
- The summary's environmentDescription is "<scheme> · Built with macOS <localComputerRecord.operatingSystemVersion>",
  "macOS" whatever the platform record says: the Linux host's record leaves that version empty (just "<scheme>").
- Code coverage (CodeCoverageInfo): reportRef = an NSKeyedArchiver XCTHCodeCoverage (buildableCoverageObjects:
  XCTHCodeCoverageTarget per product: name, productPath, buildableIdentifier, sourceFiles: XCTHCodeCoverageFile per
  file: name, documentLocation (the path), executable/covered lines, functions); functions is an NSData: u32 count,
  per function <u32 covered lines, u32 executable lines, u32 first line, u32 lines spanned, u64 execution count>, then
  the names (swift-demangle --simplified), NUL-terminated, in llvm-cov's order. archiveRef = a directory (xccov
  extracts it as action.xccovarchive and needs all three files, even for --report): Metadata.plist {formatVersion 1},
  Index (u32 file count; per file u64 offset of its path in Index, u64 offset of its data in Coverage; the paths,
  each u16 length + UTF-8), Coverage (per file: u32 run count; per run a u64: bit 63 executable, bits 48-62 length-1,
  the low bits the line's execution count; then u32 subrange count and per subrange u32 line, u32 column, u32
  length (0: to the end of the line), u64 count). The subranges are the column stretches between llvm-cov's
  segments whose count is not the line's (see subranges()). From the run's Coverage.profdata and products (llvm-cov
  export), xccov view --report / --functions-for-file / --archive --file print what they print for Xcode's bundle.

Left out, as x86Sim has no such thing: the build log and build result's log, the Mac's machine record (the local
computer record describes this Linux host), crash/diagnostic files other than the targets' logs (Diagnostics:
<Target>/StandardOutputAndStandardError.txt); without XCTest's activity tree (a results.json without "activities")
each attachment gets an activity of its own.
"""
import base64, datetime, hashlib, json, os, platform, plistlib, re, shutil, struct, subprocess, sys, time, uuid
import urllib.parse

try:
    from compression import zstd as _zstd   # Python 3.14
except ImportError:   # pragma: no cover
    _zstd = None

# supertype chains, as Xcode's typedefs spell them
SUPER = {
    "ActionTestMetadata": ["ActionTestSummaryIdentifiableObject", "ActionAbstractTestSummary"],
    "ActionTestSummary": ["ActionTestSummaryIdentifiableObject", "ActionAbstractTestSummary"],
    "ActionTestSummaryGroup": ["ActionTestSummaryIdentifiableObject", "ActionAbstractTestSummary"],
    "ActionTestPlanRunSummary": ["ActionAbstractTestSummary"],
    "ActionTestableSummary": ["ActionAbstractTestSummary"],
    "ActivityLogCommandInvocationSection": ["ActivityLogSection"],
    "ActivityLogMajorSection": ["ActivityLogSection"],
    "ActivityLogUnitTestSection": ["ActivityLogSection"],
    "TestFailureIssueSummary": ["IssueSummary"],
}

# Xcode's note on each launch: how it gets the process's output. True here too: os_log is mirrored to stderr
# (OS_ACTIVITY_DT_MODE) and stdout / stderr are read from the files they go to. (Xcode also launches suspended and
# resumes the process; x86sim test launches it running, so those two notes are left out.)
CONSOLE_POLICY = "Console logging policy: Mirror os_logs to std:err, and read stdio from File Descriptors"
PLATFORMS = {   # x86sim platform -> (platform identifier, description, sdk prefix, OS name)
    "ios": ("com.apple.platform.iphonesimulator", "iOS Simulator", "iphonesimulator", "iOS"),
    "tvos": ("com.apple.platform.appletvsimulator", "tvOS Simulator", "appletvsimulator", "tvOS"),
    "watchos": ("com.apple.platform.watchsimulator", "watchOS Simulator", "watchsimulator", "watchOS"),
    "xros": ("com.apple.platform.xrsimulator", "visionOS Simulator", "xrsimulator", "visionOS"),
}
KINDS = {"logic": "xctest-tool hosted", "hosted": "app hosted", "ui": "UI"}
RUN_NAME = "Test Scheme Action"
# an attachment's file extension by its type, as Xcode 27.2 names the files of attachments
TYPE_EXT = {"com.apple.xml-property-list": ".plist", "com.apple.property-list": ".plist", "public.plain-text": ".txt",
            "public.utf8-plain-text": ".txt", "public.png": ".png", "public.jpeg": ".jpeg", "public.json": ".json",
            "public.patch-file": ".patch", "com.apple.ips": ".ips", "public.mpeg-4": ".mp4", "public.html": ".html"}
LIB = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "lib")


# ---------------------------------------------------------------------------------------------------------------------
# values

class V:
    """A leaf value: String, Int, Double, Bool, Date."""
    __slots__ = ("t", "v")

    def __init__(self, t, v):
        self.t, self.v = t, v


class O:
    """A typed object; fields that are None are left out."""
    __slots__ = ("t", "f")

    def __init__(self, t, **f):
        self.t, self.f = t, f


class Ref:
    __slots__ = ("id", "target")

    def __init__(self, oid, target=None):
        self.id, self.target = oid, target


def S(s):
    return None if s is None else V("String", str(s))


def I(n):
    return None if n is None else V("Int", str(int(n)))


def D(x):
    return None if x is None else V("Double", repr(float(x)))


def B(b):
    return V("Bool", "true" if b else "false")


def T(ts):
    """Date from a Unix time: local time with its offset, milliseconds (as Xcode writes them)."""
    if ts is None:
        return None
    d = datetime.datetime.fromtimestamp(ts).astimezone()
    return V("Date", d.strftime("%Y-%m-%dT%H:%M:%S.") + "%03d" % (d.microsecond // 1000) + d.strftime("%z"))


class Encoder:
    def __init__(self):
        self.seen, self.refs, self.out = set(), set(), []

    @staticmethod
    def lstr(tag, s):
        b = s.encode("utf-8")
        return tag + str(len(b)).encode() + b":" + b

    def typedef(self, name, sup):
        b = b"[K2:_n" + self.lstr(b"V", name)
        if sup:
            b += b"K2:_s" + self.typedef(sup[0], sup[1:])
        return b + b"]"

    def head(self, name):
        if name in self.seen:
            return b"[" + self.lstr(b"S", name)
        self.seen.add(name)
        return b"[T" + self.typedef(name, SUPER.get(name, []))

    def enc(self, x):
        if isinstance(x, V):
            return self.head(x.t) + b"K2:_v" + self.lstr(b"V", x.v) + b"]"
        if isinstance(x, list):
            return self.head("Array") + b"".join(self.enc(e) for e in x) + b"]"
        if isinstance(x, Ref):
            self.refs.add(x.id)
            return self.enc(O("Reference", id=S(x.id),
                              targetType=O("TypeDefinition", name=S(x.target)) if x.target else None))
        if isinstance(x, O):
            b = self.head(x.t)
            for k in sorted(x.f):
                v = x.f[k]
                if v is not None:
                    b += self.lstr(b"K", k) + self.enc(v)
            return b + b"]"
        raise TypeError("cannot encode %r" % (x,))


def encode(obj):
    """(bytes, [referenced ids]) for a typed object."""
    e = Encoder()
    data = e.enc(obj)
    return data, sorted(e.refs)


# ---------------------------------------------------------------------------------------------------------------------
# storage

def derlen(n):
    if n < 0x80:
        return bytes([n])
    b = n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([0x80 | len(b)]) + b


def compress(raw):
    if _zstd is not None:
        return _zstd.compress(raw, level=3)
    if shutil.which("zstd"):
        return subprocess.run(["zstd", "-q", "-3", "-c"], input=raw, capture_output=True, check=True).stdout
    return raw   # no zstd here: stored as is, as Xcode stores incompressible payloads (xcresulttool reads the magic)


class Store:
    def __init__(self, bundle):
        self.dir = os.path.join(bundle, "Data")
        os.makedirs(self.dir, exist_ok=True)
        self.ids = set()

    def put(self, raw, refs=(), squeeze=True):
        stored = raw
        if squeeze and len(raw) > 32:
            z = compress(raw)
            if len(z) < len(raw) * 0.95:
                stored = z
        ents = [b"\x00" + base64.urlsafe_b64decode(r[2:]) for r in refs]
        oid = "0~" + base64.urlsafe_b64encode(hashlib.blake2b(b"".join(ents) + stored).digest()).decode()
        if oid not in self.ids:
            self.ids.add(oid)
            with open(os.path.join(self.dir, "data." + oid), "wb") as f:
                f.write(stored)
            with open(os.path.join(self.dir, "refs." + oid), "wb") as f:
                f.write(derlen(len(ents)) + b"".join(derlen(len(e)) + e for e in ents))
        return oid

    def obj(self, o):
        data, refs = encode(o)
        return self.put(data, refs)

    def file(self, path):
        with open(path, "rb") as f:
            raw = f.read()
        ext = os.path.splitext(path)[1].lower()
        return self.put(raw, squeeze=ext not in (".mp4", ".mov", ".jpg", ".jpeg", ".png", ".heic", ".gz", ".zip")), len(raw)

    def directory(self, entries):
        """entries: [(name, ("file", id) | ("dir", id))], written as Xcode's JSON directory listing."""
        entries = sorted(entries)
        listing = [{"name": n, "type": 1 if k == "file" else 2} for n, (k, _) in entries]
        return self.put(json.dumps(listing, separators=(",", ":")).encode(), [i for _, (_, i) in entries])


# ---------------------------------------------------------------------------------------------------------------------
# what results.json does not say

def parse_time(s):
    try:
        return time.mktime(time.strptime(s, "%Y-%m-%dT%H:%M:%S"))
    except (TypeError, ValueError):
        return time.time()


def root_suite_name(target):
    """XCTest's top suite of a target's run, from its log: "All tests" or "Selected tests" """
    for p in [target.get("log")] + list(target.get("logs") or []):
        try:
            with open(p, encoding="utf-8", errors="replace") as f:
                for ln in f:
                    m = re.match(r"Test Suite '(All tests|Selected tests)' started", ln)
                    if m:
                        return m.group(1)
        except (OSError, TypeError):
            continue
    return "All tests"


def test_tags(tags):
    """Swift Testing tags as the result bundle keeps them (TestTag: the name, no identifier, no anchors)"""
    return [O("TestTag", identifier=S(""), name=S(x), anchors=[]) for x in sorted(tags or [])]


def xctestrun_source_root(path, d):
    """The project's directory for an .xctestrun: Swift Build's metadata, else the derived data's info.plist
    (WorkspacePath, as Xcode writes it next to Build/: <dd>/Build/Products/F.xctestrun), else the common directory
    of its coverage infos' sources"""
    md = (d or {}).get("__xctestrun_metadata__") or {}
    if md.get("SweetPadSourceRoot"):
        return md["SweetPadSourceRoot"]
    dd = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(path))))
    try:
        with open(os.path.join(dd, "info.plist"), "rb") as f:
            ws = plistlib.load(f).get("WorkspacePath")
        if ws:
            return os.path.dirname(ws)
    except (OSError, ValueError, plistlib.InvalidFileException):
        pass
    srcs = []
    for i in (d or {}).get("CodeCoverageBuildableInfos") or md.get("CodeCoverageBuildableInfos") or []:
        pre = i.get("SourceFilesCommonPathPrefix") or ""
        srcs += [pre + f for f in i.get("SourceFiles") or [] if (pre + f).startswith("/")]
    return os.path.commonpath(srcs) if srcs else None


def xctestrun_info(summary, products_root):
    """ContainerInfo (project, scheme) and the source root from the run's .xctestrun, when there is one."""
    cands = []
    if summary.get("xctestrun"):
        cands.append(summary["xctestrun"])
    if products_root and os.path.isdir(products_root):
        cands += sorted(os.path.join(products_root, n) for n in os.listdir(products_root) if n.endswith(".xctestrun"))
    for p in cands:
        try:
            with open(p, "rb") as f:
                d = plistlib.load(f)
        except (OSError, plistlib.InvalidFileException, ValueError):
            continue
        ci = d.get("ContainerInfo") or {}
        md = d.get("__xctestrun_metadata__") or {}
        plan = d.get("TestPlan") or {}
        ci = ci or md.get("ContainerInfo") or {}
        return {"project": ci.get("ContainerName"), "scheme": ci.get("SchemeName"), "plan": plan.get("Name"),
                "source": xctestrun_source_root(p, d)}
    return {}


def guess_project(targets):
    names = [t["name"] for t in targets if t.get("name")]
    if not names:
        return "Tests"
    p = os.path.commonprefix(names)
    if len(names) == 1 or len(p) < 2:
        p = re.sub(r"(UI)?Tests?$", "", names[0]) or names[0]
    return p


def device_info(summary):
    plat = summary.get("platform") or "ios"
    pid, pdesc, sdk, osname = PLATFORMS.get(plat, PLATFORMS["ios"])
    m = re.match(r"^[a-z]+-([\d.]+)-([0-9A-Za-z]+)-([a-z0-9_]+)$", summary.get("runtime") or "")
    ver, build, arch = (m.group(1), m.group(2), m.group(3)) if m else ("", "", "arm64")
    dev = summary.get("device") or ""
    model = ""
    try:
        model = open(os.path.join(dev, "model")).read().strip()
    except OSError:
        pass
    code = ""
    try:
        with open(os.path.join(LIB, "devicetypes-a64.json")) as f:
            types = json.load(f)
        if not model:
            model = "iPhone 17" if plat == "ios" else ""
        code = (types.get(model) or {}).get("model", "")
    except (OSError, ValueError):
        pass
    # Xcode names the model by its product description (the device type's ArtworkDeviceProductDescription: "Apple
    # Watch Series 11" for the "Apple Watch Series 11 (46mm)" device type), not by the device type's name
    try:
        with open(os.path.join(LIB, "devicetype-%s.json" % code.lower())) as f:
            desc = ((json.load(f).get("capabilities") or {}).get("ArtworkTraits") or {}).get("ArtworkDeviceProductDescription")
        model = desc or model
    except (OSError, ValueError, AttributeError):
        pass
    udid = str(uuid.uuid5(uuid.NAMESPACE_URL, os.path.abspath(dev))).upper() if dev else \
        str(uuid.uuid5(uuid.NAMESPACE_URL, "x86sim:" + (summary.get("phone") or ""))).upper()
    name = summary.get("phone") or model or "x86Sim"
    return {"platform": pid, "pdesc": pdesc, "sdk": sdk + ver, "sdkname": "Simulator - %s %s" % (osname, ver),
            "version": ver, "build": build, "arch": arch, "model": model or name, "code": code, "udid": udid,
            "name": name}


def device_record(di):
    return O("ActionDeviceRecord", name=S(di["name"]), isConcreteDevice=B(True), operatingSystemVersion=S(di["version"]),
             operatingSystemVersionWithBuildNumber=S("%s (%s)" % (di["version"], di["build"]) if di["build"] else di["version"]),
             nativeArchitecture=S(di["arch"]), modelName=S(di["model"]), modelCode=S(di["code"]), modelUTI=S(""),
             identifier=S(di["udid"]), isWireless=B(False), cpuKind=S(""), cpuCount=I(0), cpuSpeedInMHz=I(0),
             busSpeedInMHz=I(0), ramSizeInMegabytes=I(0), physicalCPUCoresPerPackage=I(0),
             logicalCPUCoresPerPackage=I(0), platformRecord=O("ActionPlatformRecord", identifier=S(di["platform"]),
                                                               userDescription=S(di["pdesc"])))


def host_record():
    """This Linux host, as the run's local computer (Xcode: the Mac)."""
    u = platform.uname()
    ram = 0
    try:
        ram = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") // (1024 * 1024)
    except (ValueError, OSError):
        pass
    ncpu = os.cpu_count() or 1
    # operatingSystemVersion stays empty: xcresulttool's summary says "<scheme> · Built with macOS <it>" for any
    # non-empty one (whatever the platform record says), just "<scheme>" without
    return O("ActionDeviceRecord", name=S("x86Sim host"), isConcreteDevice=B(True), operatingSystemVersion=S(""),
             operatingSystemVersionWithBuildNumber=S("Linux %s" % u.release), nativeArchitecture=S(u.machine),
             modelName=S("Linux"), modelCode=S("Linux"), modelUTI=S(""), identifier=S(""), isWireless=B(False),
             cpuKind=S(u.processor or u.machine), cpuCount=I(1), cpuSpeedInMHz=I(0), busSpeedInMHz=I(0),
             ramSizeInMegabytes=I(ram), physicalCPUCoresPerPackage=I(ncpu), logicalCPUCoresPerPackage=I(ncpu),
             platformRecord=O("ActionPlatformRecord", identifier=S("org.x86sim.platform.linux"), userDescription=S("Linux")))


R_SKIP = re.compile(r"^(.*?):(\d+): -\[(\S+) (\S+)\] : Test skipped")


def skip_locations(log):
    out = {}
    for one in log if isinstance(log, list) else [log]:   # (several: a target relaunched after a crash)
        try:
            with open(one, errors="replace") as f:
                for ln in f:
                    m = R_SKIP.match(ln)
                    if m:
                        out[(m.group(3), m.group(4))] = (m.group(1), int(m.group(2)))
        except (OSError, TypeError):
            pass
    return out


def is_swift(t):
    return "." in (t.get("class") or "") or t.get("class") == "SwiftTesting"


def test_name(t):
    n = t["name"]
    return n if "(" in n or not is_swift(t) else n + "()"


def url_part(s):
    return urllib.parse.quote(s, safe="()-._~!$&'*+,;=:@")


# XCTIssue.type (XCTIssueType) as Xcode 27.2's report names it
XCT_ISSUE_TYPES = {0: "Assertion Failure", 1: "Thrown Error", 2: "Uncaught Exception", 3: "Performance Regression",
                   4: "System", 5: "Unmatched Expected Failure", 103: "UI Automation Failure"}   # (103: XCUIAutomation's)


def issue_type(msg, f=None, swift=False):
    """an issue's kind as Xcode names it: XCTIssue.type when libsimswt recorded it; a Swift Testing issue's from its
    message (Issue.record and #expect: Assertion Failure); else from XCTest's message"""
    t = (f or {}).get("issue_type")
    if isinstance(t, int) and t in XCT_ISSUE_TYPES:
        return XCT_ISSUE_TYPES[t]
    if swift and not msg.startswith(("Caught error: ", "Known issue was not recorded")):
        return "Assertion Failure"
    if msg.startswith(("failed: caught error", "Caught error: ")):
        return "Thrown Error"
    if re.match(r"(Expected failure( '.*')? but none recorded|Known issue was not recorded)", msg, re.S):
        return "Unmatched Expected Failure"
    # XCTFail("why"): "failed - why" (Apple's: Assertion Failure)
    if msg.startswith(("XCT", "failed - ")) or msg == "failed" or " failed" in msg.split("\n")[0][:60]:
        return "Assertion Failure"
    return "Uncategorized"


def local_ms(ts):
    return time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(ts)) + ".%03d" % int((ts % 1) * 1000)


def uid(*parts):
    return str(uuid.uuid5(uuid.NAMESPACE_URL, "x86sim-xcresult:" + "\x00".join(str(p) for p in parts))).upper()


# ---------------------------------------------------------------------------------------------------------------------
# code coverage: the report (xccov view --report), from the run's profile and products

class KObj:
    def __init__(self, classes, **fields):
        self.classes, self.fields = classes, fields


def keyed_archive(root):
    """NSKeyedArchiver's binary plist for KObj / str / int / list (NSArray; ("mutable", list): NSMutableArray) /
    bytes (NSMutableData)."""
    objs, classes = ["$null"], {}

    def cls(chain):
        if chain not in classes:
            objs.append({"$classes": list(chain), "$classname": chain[0]})
            classes[chain] = plistlib.UID(len(objs) - 1)
        return classes[chain]

    def enc(v):
        if isinstance(v, (bool, int, float)):
            return v
        i = len(objs)
        objs.append(None)
        if isinstance(v, str):
            objs[i] = v
        elif isinstance(v, bytes):
            objs[i] = {"NS.data": v, "$class": cls(("NSMutableData", "NSData", "NSObject"))}
        elif isinstance(v, tuple) and v and v[0] == "mutable":
            objs[i] = {"NS.objects": [enc(x) for x in v[1]], "$class": cls(("NSMutableArray", "NSArray", "NSObject"))}
        elif isinstance(v, list):
            objs[i] = {"NS.objects": [enc(x) for x in v], "$class": cls(("NSArray", "NSObject"))}
        elif isinstance(v, KObj):
            d = {k: enc(x) for k, x in v.fields.items()}
            d["$class"] = cls(tuple(v.classes))
            objs[i] = d
        else:
            raise TypeError(type(v))
        return plistlib.UID(i)

    top = enc(root)
    return plistlib.dumps({"$archiver": "NSKeyedArchiver", "$objects": objs, "$top": {"root": top}, "$version": 100000},
                          fmt=plistlib.FMT_BINARY, sort_keys=False)


def toolchain_tool(name):
    """llvm-cov / swift-demangle of the Swift toolchain (as xctest.py's llvm_tool): PATH's swift, sdks/, PATH."""
    cands = []
    sw = shutil.which("swift")
    if sw:
        cands.append(os.path.join(os.path.dirname(os.path.realpath(sw)), name))
    root = os.path.dirname(os.path.dirname(LIB))
    sdks = os.path.join(root, "sdks")
    if os.path.isdir(sdks):
        cands += [os.path.join(sdks, d, "usr", "bin", name) for d in sorted(os.listdir(sdks), reverse=True)
                  if d.startswith("swift-")]
    cands.append(shutil.which(name) or "")
    return next((c for c in cands if c and os.access(c, os.X_OK)), None)


def demangle(names):
    tool = toolchain_tool("swift-demangle")
    if not tool or not names:
        return {n: n for n in names}
    r = subprocess.run([tool, "--simplified"], input="\n".join(names) + "\n", capture_output=True, text=True)
    out = r.stdout.split("\n")
    return {n: (out[i] if i < len(out) and out[i] else n) for i, n in enumerate(names)}


FUNC_ENTRY = "<IIIIQ"   # per function: covered lines, executable lines, first line, lines spanned, execution count


def functions_blob(funcs):
    """XCTHCodeCoverageFile.functions: u32 count, the entries (FUNC_ENTRY), then the names, each NUL-terminated."""
    b = struct.pack("<I", len(funcs))
    for f in funcs:
        b += struct.pack(FUNC_ENTRY, f["covered"], f["executable"], f["line"], f["span"], f["count"])
    return b + b"".join(f["name"].encode("utf-8") + b"\0" for f in funcs)


def subranges(da, segments):
    """The column ranges xccov shows inside a line, from llvm-cov's segments [line, col, count, hasCount, ...]: per
    line, the stretches between segments (from the count in force at column 1) whose count is not the line's (any
    counted stretch of a line that is not executable itself); length 0 = to the end of the line."""
    out, active, by_line = [], None, {}
    for sg in segments:
        by_line.setdefault(sg[0], []).append(sg)
    last = max(list(da) + list(by_line) or [0])
    for n in range(1, last + 1):
        segs = by_line.get(n, [])
        if not segs and active is None:
            continue
        cols = [(1, active)] + [(sg[1], sg[2] if sg[3] else None) for sg in segs]
        for i, (col, cnt) in enumerate(cols):
            end = cols[i + 1][0] if i + 1 < len(cols) else None
            if end is not None and end <= col:
                continue
            if cnt is not None and (n not in da or cnt != da[n]):
                out.append((n, col, 0 if end is None else end - col, cnt))
        if segs:
            active = cols[-1][1]
    return out


def line_runs(da, subs=()):
    """One source file's part of the archive's Coverage file: its lines 1..last as runs, then the subranges."""
    runs = []
    for n in range(1, max(da) + 1 if da else 1):
        key = (n in da, da.get(n, 0))
        if runs and runs[-1][0] == key and runs[-1][1] < 0x8000:
            runs[-1][1] += 1
        else:
            runs.append([key, 1])
    b = struct.pack("<I", len(runs))
    for (ex, cnt), ln in runs:
        b += struct.pack("<Q", (1 << 63 if ex else 0) | (ln - 1) << 48 | min(cnt, (1 << 48) - 1))
    b += struct.pack("<I", len(subs))
    return b + b"".join(struct.pack("<IIIQ", n, col, ln, cnt) for n, col, ln, cnt in subs)


def coverage_archive(per_file, segs):
    """action.xccovarchive's Coverage and Index files from {path: {line: count}} (executable lines only) and
    {path: llvm-cov segments}."""
    paths = sorted(per_file)
    cov, offs = b"", []
    for p in paths:
        offs.append(len(cov))
        cov += line_runs(per_file[p], subranges(per_file[p], segs.get(p) or []))
    names = [p.encode("utf-8") for p in paths]
    head = 4 + 16 * len(paths)
    idx, at = struct.pack("<I", len(paths)), head
    for n, o in zip(names, offs):
        idx += struct.pack("<QQ", at, o)
        at += 2 + len(n)
    idx += b"".join(struct.pack("<H", len(n)) + n for n in names)
    return cov, idx


def function_line_count(regs, n):
    """A line's count in one function, as xccov counts it per function: from that function's own code regions
    (llvm-cov export's [line, col, end line, end col, count, file, expanded file, kind]): the largest count of its
    regions that start on the line, else the count of its innermost region over the line. (The file's line counts mix
    in other functions on the same line: a closure that never ran on a line that did was covered.)"""
    code = [x for x in regs if len(x) < 8 or x[7] == 0]
    starts = [x[4] for x in code if x[0] == n]
    if starts:
        return max(starts)
    over = [x for x in code if x[0] <= n <= x[2]]
    if not over:
        return 0
    return min(over, key=lambda x: (x[2] - x[0], -x[1]))[4]


def coverage_report(cov):
    """(report bytes, covered, executable) from results.json's "coverage" (profdata + products' binaries), with
    llvm-cov export: per product, file and function, as xccov reports them. None without the tools or data."""
    pd = (cov or {}).get("profdata")
    tool = toolchain_tool("llvm-cov")
    if not pd or not os.path.isfile(pd) or not tool:
        return None
    targets, tot_c, tot_n, per_file, segs = [], 0, 0, {}, {}
    for prod in cov.get("products") or []:
        bins = [b for b in prod.get("binaries") or [] if os.path.isfile(b)]
        if not bins:
            continue
        objs = [x for b in bins for x in ("-object", b)][1:]
        r = subprocess.run([tool, "export", "-format=text", "-skip-expansions", "-instr-profile", pd] + objs,
                           capture_output=True, text=True)
        try:
            data = json.loads(r.stdout)["data"][0]
        except (ValueError, KeyError, IndexError):
            continue
        r = subprocess.run([tool, "export", "-format=lcov", "-instr-profile", pd] + objs, capture_output=True, text=True)
        lines, cur = {}, None
        for ln in r.stdout.splitlines():
            if ln.startswith("SF:"):
                cur = lines.setdefault(ln[3:], {})
            elif ln.startswith("DA:") and cur is not None:
                n, c = ln[3:].split(",")[:2]
                cur[int(n)] = max(cur.get(int(n), 0), int(c))
        names = demangle(sorted({f["name"] for f in data.get("functions", [])}))
        files, pc, pn = [], 0, 0
        for f in sorted(data.get("files", []), key=lambda f: f["filename"]):
            da = lines.get(f["filename"], {})
            segs.setdefault(f["filename"], f.get("segments") or [])
            merged = per_file.setdefault(f["filename"], {})
            for n, c in da.items():
                merged[n] = merged.get(n, 0) + c
            funcs = []
            for fn in data.get("functions", []):
                if f["filename"] not in fn.get("filenames", [])[:1] or not fn.get("regions"):
                    continue
                regs = [x for x in fn["regions"] if x[5] == 0]
                first, last = min(x[0] for x in regs), max(x[2] for x in regs)
                ex = [n for n in da if first <= n <= last]
                funcs.append({"name": names.get(fn["name"], fn["name"]), "line": first, "span": last - first + 1,
                              "count": fn.get("count", 0), "executable": len(ex),
                              "covered": sum(1 for n in ex if function_line_count(regs, n) > 0)})
            funcs.sort(key=lambda x: x["line"])   # stable: llvm-cov's order within a line, as xccov's
            ln = f["summary"]["lines"]
            files.append(KObj(("XCTHCodeCoverageFile", "XCTHCoverageDataContainer", "NSObject"),
                              coveredLines=ln["covered"], functions=functions_blob(funcs), documentLocation=f["filename"],
                              name=os.path.basename(f["filename"]), executableLines=ln["count"]))
            pc, pn = pc + ln["covered"], pn + ln["count"]
        main = bins[0][:-len(".debug.dylib")] if bins[0].endswith(".debug.dylib") else bins[0]   # the app's executable
        targets.append(KObj(("XCTHCodeCoverageTarget", "XCTHCoverageDataContainer", "NSObject"),
                            productPath=main, coveredLines=pc, buildableIdentifier="%s:primary" % prod["name"],
                            sourceFiles=("mutable", files), name=prod["name"], executableLines=pn))
        tot_c, tot_n = tot_c + pc, tot_n + pn
    if not targets:
        return None
    root = KObj(("XCTHCodeCoverage", "XCTHCoverageDataContainer", "NSObject"), coveredLines=tot_c, creationErrors=[],
                name=uid("coverage", pd), executableLines=tot_n, buildableCoverageObjects=targets)
    return keyed_archive(root), tot_c, tot_n, coverage_archive(per_file, segs)


# ---------------------------------------------------------------------------------------------------------------------
# the graph

def call_frame(x):
    """A call stack frame (results.json's {"address", "image", "symbol", "file", "line"}): SourceCodeFrame, with
    symbolInfo for a frame symbolicated to a source line (Xcode shows those as the issue's "Source Code Reference"s)"""
    sym = None
    if x.get("symbol") is not None:
        sym = O("SourceCodeSymbolInfo", imageName=S(x.get("image")), symbolName=S(x["symbol"]),
                location=O("SourceCodeLocation", filePath=S(x.get("file")), lineNumber=I(x.get("line")))
                if x.get("file") else None)
    return O("SourceCodeFrame", addressString=S(None if x.get("address") is None else str(x["address"])), symbolInfo=sym)


def tracked_issues(bugs):
    """A Swift Testing test's .bug(...) traits: IssueTrackingMetadata (Xcode 27.2: the bug's title as its comment,
    an empty summary), xcresulttool's test-details "bugs" """
    return [O("IssueTrackingMetadata", identifier=S(b.get("id")),
              url=V("URL", b["url"]) if b.get("url") else None, comment=S(b.get("title")),
              summary=S("")) for b in bugs or []]


def test_documentation(comments):
    """A Swift Testing test's comments (a bug's title among them): TestDocumentation, plain text each"""
    return [O("TestDocumentation", content=S(c), format=S("plain")) for c in comments or []]


def test_value(v):
    if not v:
        return None
    return O("TestValue", description=S(v.get("description") or ""), debugDescription=S(v.get("debug")),
             typeName=S(v.get("type")), fullyQualifiedTypeName=S(v.get("full_type")),
             isCollection=B(bool(v.get("is_collection"))), label=S(v.get("label")),
             children=None if v.get("children") is None else [test_value(c) for c in v["children"]])


def expression(x):
    """A failed #expect / #require's expression (results.json's {"source", "value", "subexpressions"}): TestExpression,
    which test-details shows as the issue's "Results" (each subexpression "<source> : <value>")"""
    if not x:
        return None
    return O("TestExpression", sourceCode=S(x.get("source") or ""), value=test_value(x.get("value")),
             subexpressions=[expression(c) for c in x.get("subexpressions") or []])



# Swift Testing's closing line ("✔ Test run with 1 test in 1 suite passed after 0.001 seconds."): Xcode 27.2's console
# has it, the process's output in the bundle (the worker section's emittedOutput) never does (demo-unit, demo-all,
# demo-sel-forms: Xcode's capture of the run ends with Swift Testing's run-ended event, before the line is printed)
R_SWT_RUN_END = re.compile(r"^\S+ Test run with \d+ tests?\b.* (passed|failed)\b")


def worker_output(out):
    ls = (out or "").split("\n")
    for i, ln in enumerate(ls):
        if R_SWT_RUN_END.match(ln):
            return "\n".join(ls[:i]) + ("\n" if i else "")
    return out


def run_views(t):
    """A target's runs as Xcode 27.2 shows them: one, or each repetition run in a new process (x86sim test's "runs":
    -test-repetition-relaunch-enabled) as a target of its own (its process, output, tests, launch, Iteration-N)"""
    rs = t.get("runs") or []
    if len(rs) < 2:
        return [t]
    return [dict(t, log=r.get("log"), logs=None, pid=r.get("pid"), session_log=r.get("session_log"),
                 process=r.get("process") or t.get("process"), started=r.get("started"), duration=r.get("duration"),
                 rewrites=r.get("rewrites") or {}, tests=r.get("tests") or [], launch=r.get("launch"),
                 launches=[r["launch"]] if r.get("launch") else None, runs=None, _iteration=k)
            for k, r in enumerate(rs, 1)]


RESTART_NOTE = ("Restarting after unexpected exit, crash, or test timeout; summary will include totals from previous "
                "launches.")
R_CASE_STARTED = re.compile(r"^Test Case '.*' started\.$")
R_SUITE_STARTED = re.compile(r"^Test Suite '.*' started at ")
R_ALLOWANCE_LINE = re.compile(r"^Test Case '.*' exceeded execution time allowance of ")


class Writer:
    def __init__(self, summary, bundle, products_root, final=None):
        self.s = summary
        self.final = final or bundle   # where the bundle ends up (Xcode names its staging diagnostics by it)
        self.multi_config = len({t.get("configuration") for t in summary.get("targets") or []}) > 1
        self.st = Store(bundle)
        info = xctestrun_info(summary, products_root)
        self.project = summary.get("project") or info.get("project") or guess_project(summary.get("targets") or [])
        self.scheme = summary.get("scheme") or info.get("scheme") or self.project
        self.plan = summary.get("test_plan") or info.get("plan") or self.scheme
        self.plan_used = bool(summary.get("test_plan") or info.get("plan"))   # (a test plan's .xctestrun, FormatVersion 2)
        self.source = summary.get("source_root") or info.get("source")
        self.di = device_info(summary)
        self.t0 = float(summary["started_unix"]) if summary.get("started_unix") else parse_time(summary.get("started"))
        self.issues = []
        # what -resultStreamPath's events say (xcstream.py): the tests' summaries by identifier, the suites' by name
        self.stream_tests, self.stream_groups = {}, {}
        self.stream_log = self.stream_meta = self.stream_record = self.stream_action = self.stream_build = None
        self.stream_action_index = 0

    def screen_scale(self):
        """the device's screen scale (its sim.env), 3 when unknown"""
        try:
            for ln in open(os.path.join(self.s.get("device") or "", "sim.env")):
                if ln.startswith("SIMULATOR_MAINSCREEN_SCALE="):
                    return int(round(float(ln.split("=", 1)[1])))
        except (OSError, ValueError):
            pass
        return 3

    def url(self, *parts):
        return "test://com.apple.xcode/" + "/".join(url_part(p) for p in (self.project,) + parts)

    def attachment(self, a, start, end, lifetime, slot=None):
        """(ActionTestAttachment, its time): the file's mtime (when the test added it), kept inside the test's run.
        slot: (its index in its activity, the activity's uuid), for its inActivityIdentifier and filename as Xcode
        writes them ("<name>_<index>_<activity uuid>.<ext>", the extension the name's own after a "." in it, an element
        snapshot's "Snapshot_<index>_<activity uuid>")."""
        path = a.get("path")
        if not path or not os.path.isfile(path):
            return None
        oid, size = self.st.file(path)
        # an attachment without a name: Xcode names it by its type ("public.plain-text_0_<uuid>.txt"), an issue's too
        name = a.get("name") or (a.get("type") if a.get("from") in ("test", "activity", "issue") and a.get("type") else None) \
            or os.path.basename(path)
        info = None
        lt = a.get("lifetime")
        if lt in (0, 1, "0", "1"):
            lifetime = "keepAlways" if str(lt) == "0" else "deleteOnSuccess"
        elif isinstance(lt, str) and lt:
            lifetime = lt
        if a.get("from") == "x86sim" and (a.get("type") or "").startswith("public.mpeg-4"):
            name = "kXCTAttachmentScreenRecording"   # xctest.py's recording of the test: XCTest's own name for it
            when = start
            # XCTest's recording info (Xcode 27.2): the screen's scale, on iOS the interface's orientation at the
            # start (1: portrait) and the device's (0: unknown, as a simulator reports it before a rotation); visionOS
            # both 0 (no orientation); tvOS and watchOS the scale alone
            orient = {"ios": ((("initialDeviceOrientation", 0), ("initialInterfaceOrientation", 1))),
                      "xros": (("initialDeviceOrientation", 0), ("initialInterfaceOrientation", 0))}.get(
                self.s.get("platform") or "ios", ())
            info = O("SortedKeyValueArray", storage=[
                O("SortedKeyValueArrayPair", key=S(k), value=S(str(v))) for k, v in
                tuple(orient) + (("scale", self.screen_scale()),)])
        else:
            try:   # XCTAttachment.timestamp (x86sim test's "time"), else when its file was written
                when = min(max(float(a.get("time") or os.path.getmtime(path)), start), end)
            except (OSError, ValueError):
                when = end
            if isinstance(a.get("userInfo"), dict) and a["userInfo"]:   # XCTAttachment.userInfo, as Xcode keeps it
                info = O("SortedKeyValueArray", storage=[
                    O("SortedKeyValueArrayPair", key=S(k), value=S(str(v))) for k, v in sorted(a["userInfo"].items())])
        u = uid("attachment", path)
        ext = os.path.splitext(path)[1]
        if ext in ("", ".bin"):   # (a payload saved without a type's extension: the one Xcode names it with)
            ext = TYPE_EXT.get(a.get("type") or "", ext)
        idx, au = slot or (0, u)
        au = au or u
        if a.get("original_name"):   # (a crash report: its own file name, as Xcode keeps it, and says so)
            fn = os.path.basename(path)
            info = info or O("SortedKeyValueArray", storage=[
                O("SortedKeyValueArrayPair", key=S("HasOriginalFileName"), value=B(True))])   # (a Bool, as Xcode's)
        elif a.get("type") == "com.apple.dt.xctest.element-snapshot":
            fn = "Snapshot_%d_%s" % (idx, au)
        elif name == "kXCTAttachmentLegacySynthesizedEvent":   # (a UI step's synthesized event, as Xcode names it)
            fn = "SynthesizedEvent_%d_%s" % (idx, au)
        elif "." in name and not name.startswith(("public.", "com.")):   # ("probe-file.txt": probe-file_0_<uuid>.txt)
            stem, _, sfx = name.rpartition(".")
            fn = "%s_%d_%s.%s" % (stem, idx, au, sfx)
        else:
            fn = "%s_%d_%s%s" % (name, idx, au, ext)
        # (an unnamed attachment, an issue's or XCTestCase.add(_:)'s, has no name in Xcode 27.2's record: its activity
        # shows none; its file is named by its type all the same)
        shown = None if a.get("from") in ("issue", "test", "activity") and not a.get("name") else name
        return O("ActionTestAttachment", uniformTypeIdentifier=S(a.get("type") or "public.data"), name=S(shown),
                 uuid=S(u), timestamp=T(when), userInfo=info, lifetime=S(lifetime), inActivityIdentifier=I(idx),
                 filename=S(fn), payloadRef=Ref(oid), payloadSize=I(size)), when

    @staticmethod
    def activity(a, att, when, start, key):
        """The activity an attachment is shown in."""
        label = a.get("name") or os.path.basename(a["path"])
        if att.f.get("name") is not None and att.f["name"].v == "kXCTAttachmentScreenRecording":
            title, kind = "Start Test at %s" % local_ms(start), "internal"
        elif a.get("from") == "test" and not a.get("name"):   # XCTestCase.add(_:) of an unnamed one
            title, kind = "Added attachment of type '%s'" % (a.get("type") or "public.data"), "attachmentContainer"
        elif a.get("from") == "test":   # XCTestCase.add(_:)
            title, kind = "Added attachment named '%s'" % label, "attachmentContainer"
        else:   # an XCTest activity's (automatic screenshots, debug descriptions): its title is not known here
            title, kind = label, "internal"
        return O("ActionTestActivitySummary", title=S(title), activityType=S("com.apple.dt.xctest.activity-type." + kind),
                 uuid=S(uid("activity", *key)), start=T(when), finish=T(when), attachments=[att], subactivities=[],
                 failureSummaryIDs=[], expectedFailureIDs=[], warningSummaryIDs=[])

    def activity_tree(self, nodes, atts, start, end, lifetime, fails=None):
        """XCTest's activities (results.json's test "activities": {"uuid", "title", "type", "start", "finish",
        "children"}) as Xcode keeps them, each with the attachments added to it (atts: {activity uuid: [attachment]})
        and the failures recorded in it (fails: {activity uuid: [failure summary uuid]})"""
        fails = fails or {}
        out = []
        for n in nodes:
            mine = []
            for i, a in enumerate(atts.get(n["uuid"]) or []):
                r = self.attachment(a, start, end, lifetime, (i, n["uuid"]))
                if r:
                    mine.append(r[0])
            out.append(O("ActionTestActivitySummary", title=S(n.get("title") or ""),
                         activityType=S(n.get("type") or "com.apple.dt.xctest.activity-type.internal"),
                         # (an activity XCTest never finished, a failed UI step's, has no finish, as Xcode's)
                         uuid=S(n["uuid"]), start=T(n.get("start")), finish=T(n.get("finish")),
                         attachments=mine,
                         subactivities=self.activity_tree(n.get("children") or [], atts, start, end, lifetime, fails),
                         failureSummaryIDs=[S(u) for u in fails.get(n["uuid"], [])], expectedFailureIDs=[],
                         warningSummaryIDs=[]))
        return out

    def test_summary(self, target, t, start, skips, arg=None, run=None):
        """A test's ActionTestMetadata (+ its summary). Swift Testing's (x86sim test's "swift_testing" entries) are
        identified by their suite path (Second/Inner/same()), as Xcode does; arg: one test case of a parameterized one
        (Xcode keeps each: the same identifier, ?args=<argument ID hash> in its URL, its arguments)."""
        swift = bool(t.get("swift_testing"))
        rep = t.get("repetition")
        if run:   # one run of a repeated test (-test-iterations, retries): Xcode keeps each, ?i=<run> in its URL
            t = dict(t, result=run.get("result"), duration=run.get("duration"), failures=run.get("failures") or [],
                     expected_failures=run.get("expected_failures") or [], skip_message=run.get("skip_message"))
        if arg:
            t = dict(t, result=arg.get("result"), duration=arg.get("duration"), failures=arg.get("failures") or [],
                     expected_failures=arg.get("expected_failures") or [])
        dur = float(t.get("duration") or 0.0)
        name = test_name(t)
        cls = (t.get("class") or "").split(".")[-1]
        ident = t["identifier"] if swift else "%s/%s" % (cls, name)
        symbol = ".".join(list(t.get("suite") or []) + [name]) if swift else "%s.%s" % (cls, name)
        url = self.url(target["name"], *ident.split("/")) if swift else self.url(target["name"], cls, t["name"])
        query = []
        if target.get("configuration") and self.multi_config:   # Xcode: a test plan's configuration, ?config=<name>
            query.append("config=" + url_part(target["configuration"]))
        if arg:
            query.append("args=" + arg["id"])
        if run:
            query.append("i=%d" % run["iteration"])
        if query:
            url += "?" + "&".join(query)
        key = ident + ("?" + arg["id"] if arg else "") + ("?i=%d" % run["iteration"] if run else "")
        status = {"passed": "Success", "failed": "Failure", "skipped": "Skipped",
                  "expected_failure": "Expected Failure"}.get(t.get("result"), "Failure")
        lifetime = "deleteOnSuccess" if status == "Failure" else "keepAlways"
        fails, issue_atts, acts = [], {}, []   # issue_atts: failure index -> its attachments
        # XCTest's activity tree (libsimshim's): each attachment in its activity, the screen recording (x86sim's) in
        # "Start Test at ...", as XCTest's own recording is; the others as before
        tree = [] if arg else t.get("activities") or []
        uuids, placed, stack = set(), {}, list(tree)
        while stack:
            n = stack.pop()
            uuids.add(n["uuid"])
            stack += n.get("children") or []
        first = tree[0]["uuid"] if tree and tree[0].get("title", "").startswith("Start Test at ") else None
        rest = []
        for a in t.get("attachments") or []:
            u = a.get("activity") if a.get("activity") in uuids else \
                first if a.get("from") == "x86sim" and (a.get("type") or "").startswith("public.mpeg-4") else None
            if u:
                placed.setdefault(u, []).append(a)
            else:
                rest.append(a)
        for i, a in enumerate(rest):
            mine = a.get("from") == "issue" and t.get("failures")
            # (an issue's attachments numbered in it, as Xcode names them: "public.plain-text_0_...", "..._1_...")
            k = a.get("issue") if isinstance(a.get("issue"), int) and a["issue"] < len(t.get("failures") or []) else 0
            r = self.attachment(a, start, start + dur, lifetime, (len(issue_atts.get(k, [])), None) if mine else None)
            if not r:
                continue
            att, when = r
            if mine:
                issue_atts.setdefault(k, []).append(att)   # the failure's own (its screenshot), shown with the failure
                continue
            acts.append((when, self.activity(a, att, when, start, (target["name"], target.get("configuration"), key, i))))
        if tree:
            # (a failure recorded in an activity, a failed UI step's: listed in it, as Xcode lists it)
            in_act = {}
            for i, f in enumerate(t.get("failures") or []):
                if f.get("activity"):
                    in_act.setdefault(f["activity"], []).append(
                        uid("failure", target["name"], target.get("configuration"), key, i))
            for n, o in zip(tree, self.activity_tree(tree, placed, start, start + dur, lifetime, in_act)):
                acts.append((n.get("start") or start, o))
        acts = [x for _, x in sorted(acts, key=lambda p: p[0])]
        def failure(f, u, atts, top):
            msg = f.get("message") or ""
            loc = O("SourceCodeLocation", filePath=S(f.get("file")), lineNumber=I(f.get("line"))) if f.get("file") else None
            if "stack" in f:   # the issue's call stack (x86sim test symbolicated it: its frames in the test bundle)
                stack = [call_frame(x) for x in f["stack"]]
            else:   # the test method's frame, as Xcode symbolicates it (its "Source Code Reference")
                stack = [O("SourceCodeFrame", addressString=S("0"), symbolInfo=O(
                    "SourceCodeSymbolInfo", imageName=S(target["name"]), symbolName=S(symbol), location=loc))] if loc else []
            err = f.get("error")   # (a thrown error: its NSError domain and code, userInfo as Xcode keeps an empty one)
            return O("ActionTestFailureSummary", message=S(msg), fileName=S(f.get("file") or ""),
                     # (a crash's failure: line 1, an assertion failure, Xcode 27.2)
                     lineNumber=I(f.get("line") or (1 if f.get("crash") else 0)), isPerformanceFailure=B(False), uuid=S(u),
                     issueType=S("Assertion Failure" if f.get("crash") else issue_type(msg, f, bool(t.get("swift_testing")))),
                     attachments=atts,
                     detailedDescription=S(f.get("detail")),
                     # (its userInfo as Xcode keeps it: string values by key, sorted)
                     associatedError=O("TestAssociatedError", domain=S(err.get("domain")), code=I(err.get("code")),
                                       userInfo=O("SortedKeyValueArray", storage=[
                                           O("SortedKeyValueArrayPair", key=S(k), value=S(v))
                                           for k, v in sorted((err.get("userInfo") or {}).items())]))
                     if isinstance(err, dict) else None,
                     sourceCodeContext=O("SourceCodeContext", location=loc, callStack=stack),
                     # (when XCTest recorded it, libsimswt's time: before the test's tear down, as Xcode's)
                     timestamp=T(min(max(float(f["time"]), start), start + dur) if f.get("time") else start + dur),
                     isTopLevelFailure=B(top), expression=expression(f.get("expression")))
        expected = [O("ActionTestExpectedFailure", failureReason=S(f.get("reason") or None),
                      failureSummary=failure(f, uid("expected-issue", target["name"], target.get("configuration"), key, i), [], False),
                      isTopLevelFailure=B(True), uuid=S(uid("expected", target["name"], target.get("configuration"), key, i)))
                    for i, f in enumerate(t.get("expected_failures") or [])]
        for i, f in enumerate(t.get("failures") or []):
            msg = f.get("message") or ""
            fails.append(failure(f, uid("failure", target["name"], target.get("configuration"), key, i), issue_atts.get(i, []),
                                 not (f.get("activity") and tree)))   # (not top level when in an activity)
            doc = None
            if f.get("file"):
                doc = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"), url=S(issue_url(f["file"], f.get("line"))))
            elif f.get("crash"):   # (a crash's: a location with no file, Xcode 27.2)
                doc = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"), url=S(""))
            # (Xcode 27.2's has no producingTarget; one per test, message and place: a failure repeated by
            # repetitions, retries, relaunches or test plan configurations is listed once)
            seen = self.__dict__.setdefault("_issue_keys", set())
            ikey = (symbol, msg, f.get("file"), f.get("line"))
            if ikey not in seen:
                seen.add(ikey)
                self.issues.append(O("TestFailureIssueSummary", issueType=S("Uncategorized"), message=S(msg),
                                     documentLocationInCreatingWorkspace=doc, testCaseName=S(symbol)))
        skip = None
        # (a skip notice whenever the test skipped: also one that had failed first, XCTSkip after a failure; Xcode
        # 27.2 keeps both, the test failed)
        if status == "Skipped" or t.get("skip_message") is not None:
            m = t.get("skip_message")
            fl = skips.get((t.get("class"), t["name"]), ("", 0))
            if swift:   # Swift Testing's skip (.disabled("why")): Apple's text, at the trait
                fl = ((t.get("skip_file") or ""), int(t.get("skip_line") or 0))
            skip = O("ActionTestNoticeSummary", message=S(("Test skipped: %s" if swift else "Test skipped - %s") % m if m else "Test skipped"),
                     fileName=S(fl[0]), lineNumber=I(fl[1]), timestamp=T(start + dur))
        args = [O("TestArgument", description=S(""),
                  parameter=O("TestParameter", label=S(a.get("label")), typeName=S(a.get("type")),
                              fullyQualifiedTypeName=S(a.get("full_type"))),
                  value=O("TestValue", description=S(a.get("value")), debugDescription=S(a.get("debug")),
                          typeName=S(a.get("value_type")), fullyQualifiedTypeName=S(a.get("value_full_type")),
                          isCollection=B(bool(a.get("is_collection")))))
                for a in (arg or {}).get("args") or []]
        reps = O("ActionTestRepetitionPolicySummary", iteration=I(run["iteration"]), totalIterations=I((rep or {}).get("total")),
                 repetitionMode=S((rep or {}).get("mode"))) if run else None
        perf = [performance_metric(m) for m in (t.get("metrics") or []) if not run] if not swift else []
        # (a Swift Testing test's display name is the summary Xcode shows; its tags, its suites' too, as TestTags)
        summ = O("ActionTestSummary", name=S(name), identifier=S(ident), identifierURL=S(url),
                 testStatus=S(status), duration=D(dur), performanceMetrics=perf, failureSummaries=fails, expectedFailures=expected,
                 skipNoticeSummary=skip, activitySummaries=acts, arguments=args, warningSummaries=[],
                 summary=S(t["display_name"]) if swift and t.get("display_name") else None,
                 documentation=test_documentation(t.get("comments")) if swift else [],
                 trackedIssues=tracked_issues(t.get("bugs")) if swift else [],
                 tags=test_tags(t.get("tags")) if swift else [], repetitionPolicySummary=reps)
        ref = self.st.obj(summ)
        meta = O("ActionTestMetadata", name=S(name), identifier=S(ident), identifierURL=S(url),
                 testStatus=S(status), duration=D(dur), summaryRef=Ref(ref, "ActionTestSummary"),
                 performanceMetricsCount=I(len(perf)), failureSummariesCount=I(len(fails)), activitySummariesCount=I(len(acts)))
        self.__dict__.setdefault("stream_tests", {}).setdefault(ident, meta)
        return meta, dur

    def group(self, target, ident, name, subtests, dur, traits=None):
        traits = traits or {}
        g = O("ActionTestSummaryGroup", name=S(name), identifier=S(ident), identifierURL=S(self.url(target, *ident.split("/"))),
                 duration=D(dur), subtests=subtests, failureSummaries=[], warningSummaries=[], expectedFailures=[],
                 activitySummaries=[], summary=S(traits["display"]) if traits.get("display") else None, documentation=[],
                 trackedIssues=[], tags=test_tags(traits.get("tags")))
        self.__dict__.setdefault("stream_groups", {}).setdefault(name, g)
        return g

    def testable(self, target, start):
        skips = skip_locations(target.get("logs") or target.get("log"))
        classes, order = {}, []
        tests = target.get("tests") or []
        # each test where it really started (x86sim test's "started": libsimshim's / libsimswt's wall clock); without
        # that, the tests run after the process is up and end when the target's run ends
        clock = max(start, start + float(target.get("duration") or 0) - sum(float(t.get("duration") or 0) for t in tests))

        def when(t):
            return max(float(t["started"]), start) if t.get("started") else clock
        # Swift Testing's tests: beside "All tests", in their suites' groups (nested, as Xcode keeps them)
        swift = {"tests": [], "suites": {}, "order": []}
        i0 = len(self.issues)
        for t in tests:
            if not t.get("swift_testing"):
                continue
            node = swift
            for i, s in enumerate(t.get("suite") or []):
                if s not in node["suites"]:
                    node["suites"][s] = {"tests": [], "suites": {}, "order": [], "ident": "/".join(t["suite"][:i + 1]),
                                         "traits": (t.get("suite_traits") or [{}] * (i + 1))[i]}
                    node["order"].append(s)
                node = node["suites"][s]
            for a in t.get("arguments") or [None]:
                at = when(a or t)
                md, dur = self.test_summary(target, t, at, skips, a)
                clock = at + dur
                node["tests"].append((md, dur))
        # (the run's issues in the order they happened: XCTest's tests run first, Swift Testing's after)
        swift_issues, self.issues[i0:] = self.issues[i0:], []

        def swift_nodes(node):
            out, total = [], 0.0
            for s in node["order"]:
                sub, d = swift_nodes(node["suites"][s])
                out.append(self.group(target["name"], node["suites"][s]["ident"], s, sub, d, node["suites"][s].get("traits")))
                total += d
            out += [m for m, _ in node["tests"]]
            return out, total + sum(d for _, d in node["tests"])
        for t in tests:
            if t.get("swift_testing") or t.get("system"):
                continue
            cls = (t.get("class") or "").split(".")[-1]
            if cls not in classes:
                classes[cls] = []
                order.append(cls)
            for r in t.get("iterations") or [None]:
                at = when(r) if r and r.get("started") else when(t) if not r or r["iteration"] == 1 else clock
                md, dur = self.test_summary(target, t, at, skips, run=r)
                clock = at + dur
                classes[cls].append((md, dur))
        groups, total = [], 0.0
        for cls in order:
            dur = sum(d for _, d in classes[cls])
            total += dur
            groups.append(self.group(target["name"], cls, cls, [m for m, _ in classes[cls]], dur))
        self.issues += swift_issues
        bundle = self.group(target["name"], target["name"] + ".xctest", target["name"] + ".xctest", groups, total)
        swift_tests, _ = swift_nodes(swift)
        # attachments added outside a test (class setUp): the bundle's own activities
        end = start + float(target.get("duration") or 0)
        for i, a in enumerate(target.get("attachments") or []):
            r = self.attachment(a, start, end, "keepAlways")
            if r:
                bundle.f["activitySummaries"].append(self.activity(a, r[0], r[1], start, (target["name"], target.get("configuration"), "_run", i)))
        sf = target.get("system_failure")
        if sf and not groups and not swift_tests:
            # the test process ended before any test ran: Xcode 27.2's "System Failures" group, its one failed test
            # ("XCTestDemo (60721) encountered an error"), the failure also the target's own (top-level)
            err = sf.get("error")   # (the runner exited: Xcode's error from the launch, with its message)
            fail = O("ActionTestFailureSummary", message=S(sf["message"]), fileName=S(""), lineNumber=I(1),
                     isPerformanceFailure=B(False), issueType=S("System"), isTopLevelFailure=B(True),
                     timestamp=T(float(sf.get("time") or start)), uuid=S(uid("sysfail", target["name"], sf["name"])),
                     attachments=[] if err else None,
                     associatedError=O("TestAssociatedError", domain=S(err.get("domain")), code=I(err.get("code")),
                                       userInfo=O("SortedKeyValueArray", storage=[
                                           O("SortedKeyValueArrayPair", key=S(k), value=S(v))
                                           for k, v in sorted((err.get("userInfo") or {}).items())]))
                     if err else None)
            test = O("ActionTestSummary", name=S(sf["name"]), identifier=S(sf["name"]), testStatus=S("Failure"),
                     duration=D(0.0), failureSummaries=[fail], activitySummaries=[], arguments=[], documentation=[],
                     expectedFailures=[], performanceMetrics=[], tags=[], trackedIssues=[], warningSummaries=[])
            group = O("ActionTestSummaryGroup", name=S("System Failures"), identifier=S("System Failures"),
                      duration=D(0.0), subtests=[test], failureSummaries=[], warningSummaries=[], expectedFailures=[],
                      activitySummaries=[], documentation=[], trackedIssues=[], tags=[])
            return O("ActionTestableSummary", name=S(target["name"]), identifierURL=S(self.url(target["name"])),
                     projectRelativePath=S(self.project + ".xcodeproj"), targetName=S(target["name"]),
                     testKind=S(KINDS.get(target.get("kind"), "app hosted")), tests=[group],
                     diagnosticsDirectoryName=S(""), failureSummaries=[fail], testLanguage=S(""), testRegion=S(""))
        # Xcode: a target without XCTest tests has an empty "All tests"; the group is named as XCTest named its top
        # suite ("Selected tests" when the run had a selection of the target's tests)
        root = root_suite_name(target)
        top = self.group(target["name"], root, root,
                         [bundle] if groups or bundle.f["activitySummaries"] or not swift_tests else [], total)
        # tests run in parallel workers: no process ran a whole "All tests" suite, and Xcode keeps the classes'
        # groups directly under the target (Xcode 27.2)
        tests = list(groups) + swift_tests if target.get("workers") and groups else [top] + swift_tests
        return O("ActionTestableSummary", name=S(target["name"]), identifierURL=S(self.url(target["name"])),
                 projectRelativePath=S(self.project + ".xcodeproj"), targetName=S(target["name"]),
                 testKind=S(KINDS.get(target.get("kind"), "app hosted")), tests=tests, diagnosticsDirectoryName=S(""),
                 failureSummaries=[], testLanguage=S(target.get("language") or ""), testRegion=S(target.get("region") or ""))

    def build_log(self, log):
        """The build's ActivityLogSection (log: `xcresulttool get log --type build`'s shape, which the xcodebuild
        stand-in writes from Swift Build's tasks): its id"""
        def message(m):
            loc = None
            if (m.get("location") or {}).get("path"):
                lc = m["location"]
                loc = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"),
                        url=S(text_location(lc["path"], lc.get("line"), lc.get("column"), lc.get("time"))))
            return O("ActivityLogMessage", type=S(m.get("type") or "notice"), title=S(m.get("title")),
                     shortTitle=S(m.get("shortTitle")), category=S(m.get("category")), location=loc,
                     annotations=[O("ActivityLogMessageAnnotation", title=S(a.get("title")))
                                  for a in m.get("annotations") or []])

        def section(n, top=False):
            f = dict(domainType=S(n.get("domainType")), title=S(n.get("title")), startTime=T(n.get("startTime")),
                     duration=D(n.get("duration") or 0), result=S(n.get("result")),
                     subsections=[section(x) for x in n.get("subsections") or []],
                     messages=[message(m) for m in n.get("messages") or []],
                     # (a task's metrics: Swift Build's, as Xcode keeps them, "com.apple.dt.ActivityLogSectionAttachment.TaskMetrics")
                     attachments=[O("ActivityLogSectionAttachment", identifier=S(x.get("uniformTypeIdentifier")),
                                    majorVersion=V("UInt8", str(x.get("typeMajorVersion", 1))),
                                    minorVersion=V("UInt8", str(x.get("typeMinorVersion", 0))),
                                    data=V("Data", x.get("data") or ""))
                                  for x in n.get("attachments") or []])
            c = n.get("commandInvocationDetails")
            if c and not top:
                f.update(commandDetails=S(c.get("commandDetails")), emittedOutput=S(c.get("emittedOutput") or ""),
                         exitCode=I(c.get("exitCode") or 0))
                if n.get("location"):
                    f["location"] = O("DocumentLocation", concreteTypeName=S("DVTDocumentLocation"),
                                      url=S("file://" + urllib.parse.quote(n["location"])))
                return O("ActivityLogCommandInvocationSection", **f)
            return O("ActivityLogSection", **f)

        return self.st.obj(section(log, True))

    @staticmethod
    def output(target):
        """A test process's output as Xcode keeps it: without the lines x86Sim's own pieces print (libsimshim,
        the translator, dyld_sim's note on DYLD_SHARED_REGION). Relaunched after a crash or a hang: one output of the
        launches, as Xcode 27.2 joins them (output_of_launches())."""
        if target.get("relaunched") and len(target.get("logs") or []) > 1:
            return Writer.output_of_launches(target)
        return Writer.output_of(target.get("log"), target.get("rewrites") or {})

    @staticmethod
    def output_of(log, rw):
        try:
            with open(log or "", errors="replace") as f:
                return "".join(rw[ln.rstrip("\n")] + "\n" if ln.rstrip("\n") in rw else ln
                               for ln in f if not X86SIM_LINE.match(ln) and not ALLOWANCE_LOG.match(ln))
        except OSError:
            return ""

    @staticmethod
    def output_of_launches(target, console=False):
        """The launches' output as Xcode 27.2 keeps it after relaunching a crashed or hung test process (probe-crash,
        probe-fatal, probe-hang): a crashed launch's output up to its crashed test's start (what the process wrote as it
        died does not reach Xcode: Swift's "Fatal error" line); a hung one's whole (it is stopped after its allowance
        line); each relaunch's from after its suites' starts (the starts and the app's launch lines are not repeated).
        console: as the diagnostics' StandardOutputAndStandardError.txt has them, as xcodebuild's console: each relaunch
        whole, xcodebuild's restart note before its first suite (a crashed launch's last lines kept: Xcode 27.2's file
        has Swift's "Fatal error" line, its action log not)."""
        rw = target.get("rewrites") or {}
        logs = target["logs"]
        parts = []
        for k, log in enumerate(logs):
            ls = Writer.output_of(log, rw).splitlines(True)
            if k + 1 < len(logs) and not console and not any(R_ALLOWANCE_LINE.match(x) for x in ls):   # (crashed)
                last = max((i for i, x in enumerate(ls) if R_CASE_STARTED.match(x)), default=None)
                if last is not None:
                    ls = ls[:last + 1]
            if k and console:
                first = next((i for i, x in enumerate(ls) if R_SUITE_STARTED.match(x)), len(ls))
                ls = ls[:first] + ["\n", RESTART_NOTE + "\n", "\n"] + ls[first:]
            elif k:
                last = max((i for i, x in enumerate(ls) if R_SUITE_STARTED.match(x)), default=None)
                ls = ls[last + 1:] if last is not None else ls
            parts += ls
        return "".join(parts)

    def log_section(self, target, start):
        """The target's part of the action log, as Xcode keeps it: "Test target T" > the test process ("XCTestDemo
        (pid)", "xctest (pid)", "T-Runner (pid)": its runnable, its whole output, Xcode's tests-passed line) > "Run
        test suite All tests" > ... > "Run test case t()", each with its own lines of the output, its summary line, a
        test case's failures ("test failure") and skip ("test skipped") as messages (log_tree()). Parallel workers: a
        process section each, with its own output and tests (a worker that got none: its diagnostic log line only)."""
        workers = target.get("workers") or []
        if len(workers) > 1 and all(w.get("log") and "tests" in w for w in workers):
            tests = target.get("tests") or []
            views = [dict(target, log=w["log"], logs=None, pid=w.get("pid"), session_log=w.get("session_log"),
                          process=w.get("process") or target.get("process"), rewrites=w.get("rewrites") or {},
                          tests=[tests[i] for i in w["tests"] if i < len(tests)],
                          duration=w.get("duration") if w.get("duration") is not None else target.get("duration"))
                     for w in workers]
        else:
            views = [target]
        res = "succeeded"   # (see worker_section())
        return O("ActivityLogUnitTestSection", domainType=S("com.apple.dt.unit.cocoaUnitTest"),
                 title=S("Test target %s" % target["name"]), startTime=T(start),
                 duration=D(float(target.get("duration") or 0)), result=S(res),
                 subsections=[self.worker_section(v, start) for v in views], messages=[], attachments=[],
                 wasSkipped=B(False))

    def worker_section(self, target, start):
        """A test process's section of the action log (log_section())"""
        out = self.output(target)
        # Xcode's sections say the run happened, not whether its tests passed: "succeeded" even for a target whose
        # process crashed or ended before its tests (Xcode 27.2; only a run that never started says "failed")
        res = "succeeded"
        tests = target.get("tests") or []
        suites = log_tree(out, tests, start, skip_locations(target.get("logs") or target.get("log")))
        top = next((n for n in suites if n["kind"] == "suite"), None)
        swift = swift_log_tree(out, tests, start)
        passed = top["passed_string"] if top else "%d test%s total, %d passed" % (
            len(tests), "" if len(tests) == 1 else "s", sum(1 for t in tests if t.get("result") == "passed"))
        tops = [n for n in suites if n["kind"] == "suite"]
        if len(tops) > 1:   # (a parallel worker: the classes' suites at the top, no "All tests"; Xcode counts them all)
            passed = passed_string(*[sum(n["counts"][i] for n in tops) for i in range(5)])
        if swift:
            # Xcode counts the XCTest suite and Swift Testing's top-level suites (not free test functions)
            counts = [top["counts"]] if top else []
            counts += [n["counts"] for n in swift if n["kind"] == "suite"]
            passed = passed_string(*[sum(c[i] for c in counts) for i in range(5)])
        suites = suites + swift
        dur = float(target.get("duration") or 0)
        subs = [self.log_node(n, res) for n in suites]
        sf = target.get("system_failure")
        msgs = []
        if sf and not any(not x.get("system") for x in tests):
            # the runner ended before it connected (Xcode 27.2): the error is the process's output and its message,
            # no test ran
            line = "%s (%s)" % (sf["name"], sf["message"])
            out = line
            passed = "0 tests total, 0 passed"
            msgs = [O("ActivityLogMessage", type=S("error"), title=S(line), shortTitle=S(line), annotations=[])]
        if target.get("session_log"):
            # Xcode: where it writes the session log (in the bundle's staging area, while it runs)
            # (the action's number: 2 after build-for-testing's own action on the same command line, Xcode 27.2)
            n = 2 if self.s.get("build_action") == "separate" and self.s.get("build") else 1
            sess = "%s/Staging/%d_Test/Diagnostics/%s/%s" % (self.final, n, "/".join(self.diag_dirs(target)),
                                                               self.session_name(target))
            subs.insert(0, O("ActivityLogCommandInvocationSection", domainType=S("com.apple.dt.IDE.UnitTestLogSection"),
                             title=S("Writing diagnostic log for test runner launch."), startTime=T(start),
                             duration=D(0.0), result=S("succeeded"), subsections=[], attachments=[],
                             commandDetails=S(sess), emittedOutput=S(""), exitCode=I(0),
                             messages=[O("ActivityLogMessage", type=S("notice"), title=S(sess), shortTitle=S(sess),
                                         location=O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"),
                                                    url=S("file://" + urllib.parse.quote(sess))), annotations=[])]))
        return O("ActivityLogUnitTestSection", domainType=S("com.apple.dt.IDE.UnitTestLogSection.Worker"),
                 title=S("%s (%s)" % (target.get("process") or target["name"], target.get("pid") or 0)),
                 startTime=T(start), duration=D(dur), result=S(res),
                 subsections=subs, messages=msgs, attachments=[],
                 # (a parallel worker that got no tests: no output at all, Xcode 27.2)
                 emittedOutput=S(worker_output(out) if out or not target.get("workers") else None),
                 testsPassedString=S(passed), wasSkipped=B(False),
                 runnablePath=S(target.get("runnable")),
                 runnableUTI=S(("com.apple.application-bundle" if (target.get("runnable") or "").endswith(".app")
                                else "public.unix-executable") if target.get("runnable") else None))

    def log_node(self, n, res):
        msgs = []
        first = None
        for m in n.get("messages") or []:
            loc = None
            if m.get("file"):
                url = issue_url(m["file"], m.get("line"))
                first = first or url
                loc = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"), url=S(url))
            elif m.get("bare_location"):   # (a crash's failure: a location with no file, Xcode 27.2)
                loc = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"), url=S(""))
            msgs.append(O("ActivityLogMessage", type=S(m["type"]), title=S(m["title"]), shortTitle=S(m["title"]),
                          location=loc, annotations=[]))
        # Xcode 27.2: a test case's section has a location once an earlier run of the same test (a repetition, a
        # retry, a relaunch, another test plan configuration) failed somewhere: that failure's location
        learned = self.__dict__.setdefault("_learned", {})
        key = (n.get("suite"), n.get("test")) if n["kind"] != "suite" else None
        known = learned.get(key) if key else None
        if key and first and key not in learned:
            learned[key] = first
        f = dict(domainType=S("com.apple.dt.IDE.UnitTestLogSection"), title=S(n["title"]), startTime=T(n["start"]),
                 duration=D(n["duration"]), result=S(res), subsections=[self.log_node(c, res) for c in n["children"]],
                 messages=msgs, attachments=[], emittedOutput=S(n["output"]), summary=S(n["summary"]),
                 suiteName=S(n["suite"]), wasSkipped=B(n.get("skipped", False)))
        if n["kind"] == "suite":
            f["testsPassedString"] = S(n["passed_string"])
        else:
            f["testName"] = S(n["test"])
            if known:
                f["location"] = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"), url=S(known))
        return O("ActivityLogUnitTestSection", **f)

    @staticmethod
    def app_launches(target, bid):
        """(start, end) of every "Launch <bid>" activity of the target's tests"""
        out = []

        def walk(nodes):
            for n in nodes or []:
                if n.get("title") == "Launch " + bid and n.get("start"):
                    out.append((float(n["start"]), float(n.get("finish") or n["start"])))
                walk(n.get("children"))
        for t in target.get("tests") or []:
            walk(t.get("activities"))
        return out

    def launch_actions(self, targets):
        """Xcode's "Launch actions": per test target, the device, the install of its host ("Installing built
        products") and the launch of its test process ("Launching T": its environment, path and pid), from x86sim
        test's "launch" records"""
        di = self.di
        dev = [("Platform: %s" % di["pdesc"]), "Device Identifier: %s" % di["udid"],
               "Operating System Version: %s (%s)" % (di["version"], di["build"]) if di["build"] else
               "Operating System Version: %s" % di["version"],
               "Model: %s (%s)" % (di["model"], di["code"]) if di["code"] else "Model: %s" % di["model"],
               "Target Architecture: %s" % di["arch"]]

        def notes(lines):
            return [O("ActivityLogMessage", type=S("notice"), title=S(x), shortTitle=S(x), annotations=[]) for x in lines]
        subs = []
        for t, ln in ((t, ln) for t in targets for ln in (t.get("launches") or [t.get("launch")])):
            if not ln:   # (a target relaunched after a crash: each launch)
                continue
            start = float(ln["time"])
            kids = []
            ins = ln.get("install") or [start, start]   # Xcode installs before every launch (a logic test's: nothing)
            if ins:
                kids.append(O("ActivityLogCommandInvocationSection", domainType=S("com.apple.dt.IDE.LogSection"),
                              title=S("Installing built products"), startTime=T(ins[0]), duration=D(ins[1] - ins[0]),
                              result=S("succeeded"), subsections=[], attachments=[], commandDetails=S(""),
                              emittedOutput=S(""), exitCode=I(0),
                              messages=notes(["Installing on %s" % di["name"], "Successfully installed"])))
            env = "\n".join("%s=%s" % (k, v) for k, v in (ln.get("env") or {}).items()
                           if not k.startswith(("X86SIM_",)))
            details = "Environment variables:\n" + env
            args = list(ln.get("args") or [])
            if args[-2:] == ["-DisableDiagnosticScreenshots", "YES"]:   # (x86sim test's own, not Xcode's: see xctest.py)
                args = args[:-2]
            if args:   # (Xcode 27.2: its launch arguments first, a blank line, then the environment)
                details = "Launch arguments:\n" + "".join("%s\n" % x for x in args) + "\n" + details
            what = ln.get("bid") or t["name"]
            kids.append(O("ActivityLogCommandInvocationSection", domainType=S("com.apple.dt.IDE.LogSection"),
                          title=S("Launching %s" % t["name"]), startTime=T(start), duration=D(ln.get("duration") or 0),
                          result=S("succeeded"), subsections=[], attachments=[], commandDetails=S(details),
                          emittedOutput=S(""), exitCode=I(0),
                          messages=notes(["Launching %s" % (t["name"] if not ln.get("bid") else what),
                                          "Launching from %s" % ln.get("path"),
                                          "Successfully launched %s" % t["name"]]
                                         + (["Process with pid %s launched" % ln["pid"]] if ln.get("pid") else [])
                                         + [CONSOLE_POLICY])))
            first = min([start] + ([ins[0]] if ins else []))
            subs.append(O("ActivityLogSection", domainType=S("com.apple.dt.IDE.LogSection"), title=S("Launch %s" % t["name"]),
                          startTime=T(first), duration=D(start + float(ln.get("duration") or 0) - first),
                          result=S("succeeded"), subsections=kids, messages=notes(dev), attachments=[]))
            # each launch of the app under test (XCUIApplication: the tests' "Launch <bundle id>" activities)
            tg = ln.get("target")
            if tg and ln is (t.get("launches") or [t.get("launch")])[-1]:   # (the tests' app launches: once per target)
                app = os.path.splitext(os.path.basename(tg["path"]))[0]
                pids = (t.get("app_output") or {}).get("pids") or []
                ide = [x for x in t.get("ide_launches") or [] if x.get("bid") == tg["bid"]]
                for k, x in enumerate(sorted(self.app_launches(t, tg["bid"]))):
                    pid = pids[k] if k < len(pids) else None
                    # (this launch's own environment and arguments: XCUIApplication's launchEnvironment and
                    # launchArguments, the IDE session's launch request)
                    lr = ide[k] if k < len(ide) else {}
                    env = dict(tg.get("env") or {}, **(lr.get("shown_env") or {}))
                    largs = list(lr.get("args") or [])
                    details = "Environment variables:\n" + "\n".join("%s=%s" % kv for kv in env.items()) if env else ""
                    if largs:   # (Xcode 27.2: its launch arguments first, a blank line, then the environment)
                        details = "Launch arguments:\n" + "".join("%s\n" % a for a in largs) + "\n" + details
                    subs.append(O("ActivityLogSection", domainType=S("com.apple.dt.IDE.LogSection"), title=S("Launch %s" % app),
                                  startTime=T(x[0]), duration=D(x[1] - x[0]), result=S("succeeded"), messages=notes(dev),
                                  attachments=[], subsections=[
                        O("ActivityLogCommandInvocationSection", domainType=S("com.apple.dt.IDE.LogSection"),
                          title=S("Installing built products"), startTime=T(x[0]), duration=D(0.0), result=S("succeeded"),
                          subsections=[], attachments=[], commandDetails=S(""), emittedOutput=S(""), exitCode=I(0),
                          messages=notes(["Installing on %s" % di["name"], "Successfully installed"])),
                        O("ActivityLogCommandInvocationSection", domainType=S("com.apple.dt.IDE.LogSection"),
                          title=S("Launching %s" % app), startTime=T(x[0]), duration=D(x[1] - x[0]), result=S("succeeded"),
                          subsections=[], attachments=[], emittedOutput=S(""), exitCode=I(0),
                          commandDetails=S(details),
                          messages=notes(["Launching %s" % tg["bid"], "Launching from %s" % tg["path"],
                                          "Successfully launched %s" % app]
                                         + (["Process with pid %s launched" % pid] if pid else []) + [CONSOLE_POLICY]))]))
        if not subs:
            return None
        t0 = min(float(t["launch"].get("install", [t["launch"]["time"]])[0] if t["launch"].get("install") else t["launch"]["time"])
                 for t in targets if t.get("launch"))
        t1 = max(float(t["launch"]["time"]) + float(t["launch"].get("duration") or 0) for t in targets if t.get("launch"))
        return O("ActivityLogSection", domainType=S("Xcode.IDEActivityLogDomainType.LaunchLog"), title=S("Launch actions"),
                 startTime=T(t0), duration=D(t1 - t0), result=S("succeeded"), subsections=subs, messages=[], attachments=[])

    @staticmethod
    def profile_sources(targets):
        """Xcode's "Downloading profiles for <process> from N directories": each instrumented process with a profile
        directory per launch (the xctest tool for logic tests, a hosted test's app, a UI test's runner and its app at
        each XCUIApplication launch), the ones launched fewest times first (Xcode 27.2's order for XCTestDemo)"""
        counts = {}
        for t in targets:
            lns = [x for x in (t.get("launches") or [t.get("launch")]) if x]   # (relaunched after a crash: each)
            if not lns:
                continue
            ln = lns[-1]
            key = ln.get("bid") or "xctest command-line tool"
            counts[key] = counts.get(key, 0) + len(lns)
            tg = ln.get("target")
            if tg:
                n = len((t.get("app_output") or {}).get("pids") or []) or len(Writer.app_launches(t, tg["bid"]))
                if n:
                    counts[tg["bid"]] = counts.get(tg["bid"], 0) + n
        order = list(counts)
        return sorted(counts.items(), key=lambda kv: (kv[1], order.index(kv[0])))

    def coverage_log(self, cov, targets=()):
        """Xcode's "Generating coverage report" steps (from x86sim test's coverage record): the profiles, their merge
        with llvm-profdata, the source files with line coverage, an entry per product"""
        if not cov or not cov.get("started") or not cov.get("products"):
            return None

        def notes(lines):
            return [O("ActivityLogMessage", type=S("notice"), title=S(x), shortTitle=S(x), annotations=[]) for x in lines]

        def step(title, t0, t1, msgs=(), details=True):
            f = dict(domainType=S("com.apple.dt.IDE.UnitTestLogSection.Coverage"), title=S(title), startTime=T(t0),
                     duration=D(max(0.0, t1 - t0)), result=S("succeeded"), subsections=[], attachments=[],
                     messages=notes(msgs))
            if not details:   # (Xcode 27.2: the merge step is a plain section, no test details)
                return O("ActivityLogSection", **f)
            f["wasSkipped"] = B(False)
            return O("ActivityLogUnitTestSection", **f)
        t0, tm, t1 = float(cov["started"]), float(cov.get("merged") or cov["started"]), float(cov.get("finished") or cov["started"])
        files = sorted({f["file"] for p in cov["products"] for f in p.get("files") or []})
        ver = " (%s)" % cov["profdata_version"] if cov.get("profdata_version") else ""
        dl = ["Downloading profiles for %s from %d director%s" % (k, n, "y" if n == 1 else "ies")
              for k, n in self.profile_sources(targets)]
        # (parallel workers ran on a clone: Xcode downloads the profiles from it)
        dev = next((w.get("device") for t in targets for w in t.get("workers") or [] if w.get("device")),
                   self.di["name"])
        subs = [step("Downloading profiles from %s" % dev, t0, t0, dl),
                step("Merging %d profile%s using llvm-profdata%s" % (cov.get("profiles") or 0,
                                                                     "" if (cov.get("profiles") or 0) == 1 else "s", ver),
                     t0, tm, details=False),
                step("Pre-processing target built products", tm, tm),
                step("Processing source file data", tm, t1,
                     ["Archived line-level coverage for %d file(s):\n%s" % (len(files), "\n".join(files))]),
                step("Generating target entries", t1, t1,
                     ["Generating entry for target %s" % p["name"] for p in cov["products"]])]
        return O("ActivityLogUnitTestSection", domainType=S("com.apple.dt.IDE.UnitTestLogSection.Coverage"),
                 title=S("Generating coverage report"), startTime=T(t0), duration=D(max(0.0, t1 - t0)),
                 result=S("succeeded"), subsections=subs, messages=[], attachments=[], wasSkipped=B(False))

    @staticmethod
    def session_name(target):
        """Xcode's name for a target's session log: Session-<Target>-<YYYY-MM-DD_HHMMSS>-<6 letters>.log"""
        when = time.strftime("%Y-%m-%d_%H%M%S", time.localtime(float(target.get("started") or 0) or time.time()))
        tag = base64.b64encode(hashlib.sha256(("%s %s" % (target["name"], when)).encode()).digest()).decode()
        return "Session-%s-%s-%s.log" % (target["name"], when, re.sub(r"[^A-Za-z0-9]", "x", tag)[:6])

    def diag_dirs(self, target):
        """Xcode's diagnostics folders of a test target: <T>-<UUID>-Configuration-Test Scheme Action-Iteration-1 /
        <T>-<UUID>"""
        k = int(target.get("_iteration") or 1)   # (repetitions in new processes: a folder each, Iteration-N)
        u1 = uid("diag-config", self.s.get("out"), target["name"], target.get("configuration"))
        u2 = uid("diag-run", self.s.get("out"), target["name"], target.get("configuration"), *([k] if k > 1 else []))
        return ("%s-%s-Configuration-%s-Iteration-%d" % (target["name"], u1, target.get("configuration") or RUN_NAME, k),
                "%s-%s" % (target["name"], u2))

    def diagnostics(self):
        """Diagnostics, laid out as Xcode does (diag_dirs()): the test process's output
        (StandardOutputAndStandardError.txt), the UI tests' app's (StandardOutputAndStandardError-<bundle id>.txt,
        libsimshim's) and XCTest's debug log (the session log: x86sim test's <Target>.session.log, libsimshim's)"""
        ents = []
        for t in [v for t in self.s.get("targets") or [] for v in run_views(t)]:
            files = []
            if t.get("session_log") and os.path.isfile(t["session_log"]):
                oid, _ = self.st.file(t["session_log"])
                files.append((self.session_name(t), ("file", oid)))
            if t.get("log") and os.path.isfile(t["log"]):
                files.append(("StandardOutputAndStandardError.txt", ("file", self.st.put(
                    (self.output_of_launches(t, console=True) if t.get("relaunched") and len(t.get("logs") or []) > 1
                     else self.output(t)).encode()))))
            ao = t.get("app_output") or {}
            if ao.get("path") and os.path.isfile(ao["path"]):
                files.append(("StandardOutputAndStandardError-%s.txt" % ao.get("bid"),
                              ("file", self.st.put(self.output({"log": ao["path"]}).encode()))))
            if files:
                outer, inner = self.diag_dirs(t)
                sched = self.scheduling_log(t)
                inners = [(inner, ("dir", self.st.directory(files)))]
                if t.get("driven") and len(t.get("workers") or []) > 1:
                    inners = self.worker_diagnostics(t, inner)
                ents.append((outer, ("dir", self.st.directory(
                    inners + ([("scheduling.log", ("file", self.st.put(sched.encode())))] if sched else [])))))
        # a test action whose build failed (Xcode 27.2): per target it would have run, <Target>-<UUID>-Configuration-
        # Test Scheme Action-Iteration-1/scheduling.log saying the run was cancelled; no simctl diagnostics
        for name in self.s.get("cancelled_targets") or []:
            outer, _ = self.diag_dirs({"name": name, "started": self.s.get("started")})
            stamp = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(self.t0)) + ".%03d" % int((self.t0 % 1) * 1000)
            sched = "%s: Test operation cancelled\n%s: Finished executing tests (cancelled: Yes)\n" % (stamp, stamp)
            ents.append((outer, ("dir", self.st.directory([("scheduling.log", ("file", self.st.put(sched.encode())))]))))
        # a test listing (-enumerate-tests): per target its listing process's output and XCTest's debug log, in
        # <Target>-<UUID>/ (no configuration folder: nothing ran)
        for e in self.s.get("enumeration_diagnostics") or []:
            files = []
            if e.get("session_log") and os.path.isfile(e["session_log"]):
                oid, _ = self.st.file(e["session_log"])
                files.append((self.session_name({"name": e["name"], "started": e.get("started")}), ("file", oid)))
            if e.get("log") and os.path.isfile(e["log"]):
                files.append(("StandardOutputAndStandardError.txt", ("file", self.st.put(self.output({"log": e["log"]}).encode()))))
            if files:
                ents.append(("%s-%s" % (e["name"], uid("diag-run", self.s.get("out"), e["name"], None)),
                             ("dir", self.st.directory(files))))
        # the device's testmanagerd log, in a folder named for the device (Xcode: <device name>_<UDID>/testmanagerd.log,
        # every test run, listings too): here the log of the phone's own testmanagerd job
        tm = os.path.join(self.s.get("device") or "", "data", "var", "log", "com.apple.testmanagerd.log")
        if self.s.get("device") and (ents or self.s.get("enumeration")) and not testing_cancelled(self.s):
            data = open(tm, "rb").read() if os.path.isfile(tm) else b""
            # (the devices the tests ran on: a clone's for parallel workers there, Xcode 27.2; the clone's UDID is the
            # device's here, as the clone is the device itself)
            ts_ = self.s.get("targets") or []
            names = []
            for t in ts_:
                for d in ([w.get("device") or self.di["name"] for w in t.get("workers")] if t.get("workers")
                          else [self.di["name"]]):
                    if d not in names:
                        names.append(d)
            for d in names or [self.di["name"]]:
                ents.append(("%s_%s" % (d, self.di["udid"]),
                             ("dir", self.st.directory([("testmanagerd.log", ("file", self.st.put(data)))]))))
        extra = self.failure_diagnostics()
        if extra:
            ents.append(("simctl_diagnostics", ("dir", extra)))
        return self.st.directory(ents) if ents else None

    def scheduling_log(self, t):
        """Xcode's scheduling.log of a test target: each test process ("worker") it ran, when it was up, how the
        tests went to it (one process: "driven by the test process"; parallel workers: a class at a time), when it
        ended. From x86sim test's launch records (the process's pid, its device)."""
        def ts(x):
            return time.strftime("%Y-%m-%d %H:%M:%S +0000", time.gmtime(float(x)))
        name, udid = self.di["name"], self.di["udid"]
        workers = t.get("workers")
        out = []
        if workers and t.get("driven") and t.get("schedule") is not None:
            out = self.driven_schedule(t, ts)
        elif workers:
            ws = []
            for k, w in enumerate(workers):
                dev = w.get("device") or name
                tag = "<XCTHTestRunner: 0x%010x, PID: %%s, device: %s (%s)>" % (
                    int(hashlib.sha256(("%s %s %d" % (t["name"], dev, k)).encode()).hexdigest()[:8], 16) << 4, dev,
                    w.get("udid") or udid)
                ws.append((tag, w))
            t0 = float(t.get("started") or self.t0)
            for tag, w in ws:
                out.append("%s: Received worker from worker provider: %s" % (ts(t0), tag % 0))
            for tag, w in ws:
                out.append("%s: Worker %s finished bootstrapping" % (ts(t0), tag % w.get("pid")))
            out.append("%s: Parallelization enabled; test execution driven by the IDE" % ts(t0))
            for tag, w in ws:
                for c in w.get("classes") or []:
                    out.append("%s: Dispatching tests <XCTTestIdentifier container, class [\"%s\"]> to worker: %s" % (
                        ts(t0), c, tag % w.get("pid")))
            end = t0 + float(t.get("duration") or 0)
            out.append("%s: Scheduler finished dispatching test classes" % ts(end))
            for tag, w in ws:
                out.append("%s: Worker %s finished successfully" % (ts(end), tag % w.get("pid")))
        else:
            lns = [x for x in (t.get("launches") or [t.get("launch")]) if x]
            if not lns:
                return None
            if t.get("relaunched"):   # (relaunched after a crash or hang: the last launch's worker only, Xcode 27.2)
                lns = lns[-1:]
            end = float(t.get("started") or self.t0) + float(t.get("duration") or 0)
            for k, ln in enumerate(lns):
                tag = "<XCTHTestRunner: 0x%010x, PID: %%s, device: %s (%s)>" % (
                    int(hashlib.sha256(("%s %d" % (t["name"], k)).encode()).hexdigest()[:8], 16) << 4, name, udid)
                up = float(ln["time"]) + float(ln.get("duration") or 0)
                out.append("%s: Received worker from worker provider: %s" % (ts(ln["time"]), tag % 0))
                err = (t.get("system_failure") or {}).get("error")
                if err and k + 1 == len(lns):   # (it ended before connecting: no bootstrap, Xcode 27.2)
                    m = (err.get("userInfo") or {}).get("NSLocalizedDescription") or ""
                    out.append('%s: Worker %s finished with error: Error Domain=%s Code=%s "%s" UserInfo={%s}' % (
                        ts(up), tag % ln.get("pid"), err.get("domain"), err.get("code"), m,
                        ", ".join("%s=%s" % kv for kv in sorted((err.get("userInfo") or {}).items()))))
                    continue
                out.append("%s: Worker %s finished bootstrapping" % (ts(up), tag % ln.get("pid")))
                out.append("%s: Parallelization disabled; test execution driven by the test process" % ts(up))
                if k + 1 < len(lns):   # it crashed: the next launch runs the tests left
                    out.append("%s: Worker %s finished with failure" % (ts(lns[k + 1]["time"]), tag % ln.get("pid")))
                else:
                    out.append("%s: Worker %s finished successfully" % (ts(end), tag % ln.get("pid")))
        out.append("%s: Finished executing tests (cancelled: No)" % ts(float(t.get("started") or self.t0) +
                                                                       float(t.get("duration") or 0)))
        return "\n".join(out) + "\n"

    def worker_diagnostics(self, t, inner):
        """Parallel workers' diagnostics folders (<Target>-<UUID>, one per worker, Xcode 27.2): each its session log
        and its output; a worker Xcode cancelled while it bootstrapped (no tests) has xcodebuild's note as its output"""
        out = []
        tests = t.get("tests") or []
        for k, w in enumerate(t["workers"]):
            name = inner if k == 0 else "%s-%s" % (t["name"], uid("diag-run", self.s.get("out"), t["name"],
                                                                  t.get("configuration"), "worker", k))
            files = []
            if w.get("session_log") and os.path.isfile(w["session_log"]):
                oid, _ = self.st.file(w["session_log"])
                files.append((self.session_name(dict(t, started=w.get("started") or t.get("started"))), ("file", oid)))
            ran = [i for i in w.get("tests") or [] if i < len(tests)]
            text = (self.output_of(w.get("log"), w.get("rewrites") or {}) if ran or k == 0 else
                    "\n\n*** If you believe this error represents a bug, please attach the result bundle at %s\n\n"
                    % self.final)
            files.append(("StandardOutputAndStandardError.txt", ("file", self.st.put(text.encode()))))
            out.append((name, ("dir", self.st.directory(files))))
        return out

    def driven_schedule(self, t, ts):
        """scheduling.log of parallel workers the IDE drives (x86sim test's run_driven(): host/ideagent's queue log,
        "<time> <pid> fetch|groups|dispatch|finished|shutdown [<group>]"), in Xcode 27.2's words and order"""
        udid = self.di["udid"]
        workers = t["workers"]
        tags = {}
        for k, w in enumerate(workers):
            dev = w.get("device") or self.di["name"]
            tags[str(w.get("pid"))] = "<XCTHTestRunner: 0x%010x, PID %%s, device: %s (%s)>" % (
                int(hashlib.sha256(("%s %s %d" % (t["name"], dev, k)).encode()).hexdigest()[:8], 16) << 4, dev,
                w.get("udid") or udid)
        pids = [str(w.get("pid")) for w in workers]

        def tag(pid, zero=False):
            tg = tags.get(pid) or next(iter(tags.values()))
            return tg.replace("PID %s", "PID: 0") if zero else tg % pid
        ev = [(float(e[0]), e[1], e[2], e[3] if len(e) > 3 else None) for e in t["schedule"]]
        t0 = float(t.get("started") or self.t0)
        first = ev[0][0] if ev else t0
        end = t0 + float(t.get("duration") or 0)
        w1 = pids[0]
        out = ["%s: Received worker from worker provider: %s" % (ts(t0), tag(w1, True)),
               "%s: Worker %s finished bootstrapping" % (ts(first), tag(w1)),
               "%s: Parallelization enabled; test execution driven by the IDE" % ts(first),
               "%s: Requesting parallelizable groups from worker %s" % (ts(first), tag(w1))]
        got = next((e[0] for e in ev if e[2] == "groups"), first)
        listing = "(\n%s\n)" % ",\n".join('    "%s"' % g.replace('"', '\\"') for g in t.get("schedule_groups") or [])
        out.append("%s: Received parallelizable groups from worker %s: %s" % (ts(got), tag(w1), listing))
        out.append("%s: Executing test groups %s; skipping tests " % (ts(got), listing))
        # (Xcode asks its provider for the next workers while the first group goes out, and says the classes are all
        # dispatched as Swift Testing's group goes out: both race with the dispatches on Apple's simulator, which
        # logs them in varying places from run to run; here in the places Apple's runs show most)
        busy = {e[1] for e in ev if e[2] == "dispatch"}
        classes_done, asked = False, False
        for at, pid, what, grp in ev:
            if what != "dispatch" and what != "finished":
                continue
            is_class = bool(grp) and ", class [" in grp
            if what == "dispatch":
                out.append("%s: Dispatching tests %s to worker: %s" % (ts(at), grp, tag(pid)))
                if not asked:
                    for p in pids[1:]:
                        out.append("%s: Received worker from worker provider: %s" % (ts(at), tag(p, True)))
                    asked = True
                if not is_class and not classes_done:
                    out.append("%s: Scheduler finished dispatching test classes" % ts(at))
                    classes_done = True
                if not is_class:   # (Swift Testing's group goes out last: the idle workers are let go)
                    for p in pids:
                        if p not in busy:
                            out.append("%s: Cancelling bootstrapping worker: %s" % (ts(at), tag(p)))
            else:
                out.append("%s: Worker %s finished successfully." % (ts(at), tag(pid)))
        if not asked:
            for p in pids[1:]:
                out.append("%s: Received worker from worker provider: %s" % (ts(got), tag(p, True)))
        if not classes_done:
            out.append("%s: Scheduler finished dispatching test classes" % ts(end))
        for p in pids:
            if p in busy:
                out.append("%s: Telling worker %s to shutdown" % (ts(end), tag(p)))
        for p in pids:
            if p not in busy:
                out.append("%s: Worker %s finished with cancellation" % (ts(end), tag(p)))
        for p in pids:
            if p in busy:
                out.append("%s: Worker %s finished successfully" % (ts(end), tag(p)))
        return out

    def failure_diagnostics(self):
        """-collect-test-diagnostics on-failure (Xcode's default) when a test failed: simctl diagnose's files of the
        device (x86sim-ctl simdevice _gather, core diagnose.rs: Apple's layout, x86Sim's counterpart of each file)"""
        s = self.s
        # (on-failure: a test failed in any run, a flaky one that passed on retry too, as Xcode 27.2 gathers them)
        failed_once = s.get("result") != "passed" or any(
            x.get("result") == "failed" or any(i.get("result") == "failed" for i in x.get("iterations") or [])
            for t in s.get("targets") or [] for x in t.get("tests") or [])
        if (s.get("collect_diagnostics") or "on-failure") != "on-failure" or not failed_once \
                or testing_cancelled(s):   # (no test ran: Xcode gathers nothing)
            return None
        dev = s.get("device")
        if not dev or not os.path.isdir(os.path.join(dev, "data")):
            return None
        root = {}

        def node(rel):
            d = root
            parts = rel.split("/")
            for x in parts[:-1]:
                d = d.setdefault(x, {})
            return d, parts[-1]
        # (Xcode waits for simctl diagnose; a stuck step does not hold the run: 120 s)
        here = os.path.dirname(os.path.abspath(__file__))
        ctl = os.path.join(os.environ.get("X86SIM_ROOT") or os.path.dirname(os.path.dirname(here)), "tools/launcher/target/release/x86sim-ctl")
        scratch = os.environ.get("X86SIM_SCRATCH") or os.path.expanduser("~/.cache/x86sim")   # (not /tmp: RAM)
        os.makedirs(scratch, exist_ok=True)
        tmp = os.path.join(scratch, "diagnose-%d-%d" % (os.getpid(), time.time_ns()))
        try:
            r = subprocess.run([ctl, "simdevice", "_gather", dev, tmp, "120"], capture_output=True, text=True, timeout=180)
            notes = r.stdout.splitlines()
            for dp, _, fns in os.walk(tmp):
                for n in fns:
                    d, k = node(os.path.relpath(os.path.join(dp, n), tmp))
                    d[k] = ("file", self.st.file(os.path.join(dp, n))[0])
        except (OSError, subprocess.TimeoutExpired):
            notes = []
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
        d, k = node("diagnose.log")
        d[k] = ("file", self.st.put("".join(n + "\n" for n in notes if not n.endswith("crash reports...")).encode()))

        def build(d):
            ents = [(k, ("dir", build(v)) if isinstance(v, dict) else v) for k, v in sorted(d.items())]
            return self.st.directory(ents)
        return build(root) if root else None

    def write_failed_start(self):
        """Xcode's bundle of a test run refused before it started (x86sim test --xcodebuild's start_error: an
        -only-testing of no test target): the action "failedToStart" with the error, the build "succeeded" without a
        log, an empty run destination, an action log of the error alone (Xcode 27.2's)"""
        err = self.s["start_error"]
        # its title: the scheme's first test bundle (Xcode 27.2: "XCTestDemoTests.xctest"), or what the refusal names
        # (an unknown test plan: the scheme)
        title = self.s.get("start_title") or os.environ.get("X86SIM_XCODEBUILD_FIRST_TESTABLE") or \
            first_test_bundle(self.s.get("xctestrun")) or self.scheme
        issue = O("IssueSummary", issueType=S("Uncategorized"), message=S(err))
        log_ref = self.st.obj(O("ActivityLogSection", domainType=S("com.apple.dt.unit.cocoaUnitTest"), title=S(title),
                                startTime=T(self.t0), duration=D(0.0), result=S("failed"), subsections=[], attachments=[],
                                messages=[O("ActivityLogMessage", type=S("error"), title=S(err), shortTitle=S(err),
                                            annotations=[])]))

        def metrics(errors):
            return O("ResultMetrics", analyzerWarningCount=I(0), errorCount=I(errors), warningCount=I(0),
                     testsCount=I(0), testsFailedCount=I(0), testsSkippedCount=I(0))

        def issues(errors):
            return O("ResultIssueSummaries", analyzerWarningSummaries=[], errorSummaries=errors, testFailureSummaries=[],
                     warningSummaries=[], testWarningSummaries=[])

        nocov = O("CodeCoverageInfo", hasCoverageData=B(False))

        def nodev():
            return O("ActionDeviceRecord", name=S(""), isConcreteDevice=B(False), operatingSystemVersion=S(""),
                     operatingSystemVersionWithBuildNumber=S(""), nativeArchitecture=S(""), modelName=S(""),
                     modelCode=S(""), modelUTI=S(""), identifier=S(""), isWireless=B(False), cpuKind=S(""),
                     platformRecord=O("ActionPlatformRecord", identifier=S(""), userDescription=S("")))
        dest = O("ActionRunDestinationRecord", displayName=S(""), targetArchitecture=S(""), targetDeviceRecord=nodev(),
                 localComputerRecord=nodev(), targetSDKRecord=O("ActionSDKRecord", name=S(""), identifier=S(""),
                                                                 operatingSystemVersion=S(""), isInternal=B(False)))
        action = O("ActionResult", resultName=S("All Tests"), status=S("failedToStart"), metrics=metrics(1),
                   issues=issues([issue]), coverage=nocov, logRef=Ref(log_ref, "ActivityLogSection"))
        build = O("ActionResult", resultName=S("Build Succeeded"), status=S("succeeded"), metrics=metrics(0),
                  issues=issues([]), coverage=nocov)
        rec = O("ActionRecord", schemeCommandName=S("Test"), schemeTaskName=S("BuildAndAction"), title=S(title),
                startedTime=T(self.t0), endedTime=T(self.t0), runDestination=dest, buildResult=build, actionResult=action,
                testPlanName=S(self.plan) if self.plan_used else None)   # (a scheme without plans: none)
        ws = os.path.join(self.source, self.project + ".xcodeproj") if self.source else self.project + ".xcodeproj"
        meta = self.st.obj(O("ActionsInvocationMetadata", creatingWorkspaceFilePath=S(ws),
                             uniqueIdentifier=S(uid("run", self.s.get("out"), self.s.get("started"))),
                             schemeIdentifier=O("EntityIdentifier", entityName=S(self.scheme),
                                                containerName=S("%s project" % self.project), entityType=S("scheme"),
                                                sharedState=S("shared"))))
        top, iss = metrics(1), issues([issue])
        self.parts = {"action": rec, "metrics": top, "issues": iss, "meta": meta}
        return self.st.obj(O("ActionsInvocationRecord", metadataRef=Ref(meta, "ActionsInvocationMetadata"), metrics=top,
                             issues=iss, actions=[rec]))

    def write(self):
        s, di = self.s, self.di
        if s.get("start_error"):
            return self.write_failed_start()
        targets = s.get("targets") or []
        clock, logs = self.t0, []
        runs = {}   # a test plan's configurations: one run summary each, in the order they ran
        groups = {}   # a test plan's run: each configuration's targets in a "Testing <configuration>" group (Xcode 27.2)
        for t in targets:
            at = max(float(t["started"]), self.t0) if t.get("started") else clock   # its real start (x86sim test's)
            runs.setdefault(t.get("configuration") or RUN_NAME, []).append(self.testable(t, at))
            for v in run_views(t):   # (repetitions in new processes: a section each)
                sec = self.log_section(v, max(float(v["started"]), self.t0) if v is not t and v.get("started") else at)
                if self.plan_used:
                    g = groups.get(t.get("configuration") or RUN_NAME)
                    if g is None:
                        g = groups[t.get("configuration") or RUN_NAME] = {"start": at, "end": at, "logs": []}
                        logs.append(g)
                    g["logs"].append(sec)
                    g["end"] = max(g["end"], at + float(t.get("duration") or 0))
                else:
                    logs.append(sec)
            clock = at + float(t.get("duration") or 0)
        logs = [O("ActivityLogMajorSection", domainType=S("Xcode.IDEActivityLogDomainType.TestLogConfigurationGroup"),
                  title=S("Testing %s" % n), subtitle=S("Test plan %s" % self.plan), startTime=T(g["start"]),
                  duration=D(g["end"] - g["start"]), result=S("succeeded"), subsections=g["logs"], messages=[],
                  attachments=[]) if isinstance(g, dict) else g
                for n, g in [(next((k for k, v in groups.items() if v is x), None), x) for x in logs]]
        launches, covlog = self.launch_actions(targets), self.coverage_log(s.get("coverage"), targets)
        if covlog:
            logs.insert(0, covlog)
        if launches:
            logs.insert(0, launches)
        end = self.t0 + float(s.get("duration") or (clock - self.t0))
        cancelled = testing_cancelled(s)
        # (a test action whose build failed, Xcode 27.2: no test plan run, its log's error, an empty "Launch actions")
        tests_ref = self.st.obj(O("ActionTestPlanRunSummaries", summaries=[] if cancelled else [
            O("ActionTestPlanRunSummary", name=S(n), testableSummaries=ts) for n, ts in (runs.items() or [(RUN_NAME, [])])]))
        failed = s.get("result") != "passed"   # (the action's status; its log says "succeeded", as Xcode's)
        if cancelled and not logs:
            logs = [O("ActivityLogSection", domainType=S("Xcode.IDEActivityLogDomainType.LaunchLog"), title=S("Launch actions"),
                      startTime=T(self.t0), duration=D(0.0), result=S("succeeded"), subsections=[], messages=[],
                      attachments=[])]
        msg = "Testing cancelled because the build failed."
        self.stream_log = O("ActivityLogSection", domainType=S("com.apple.dt.unit.cocoaUnitTest"),
                            title=S("Test %s" % self.scheme), startTime=T(self.t0), duration=D(end - self.t0),
                            result=S("succeeded"), subsections=logs, attachments=[],
                            messages=[O("ActivityLogMessage", type=S("error"), title=S(msg), shortTitle=S(msg),
                                        annotations=[])] if cancelled else [])
        log_ref = self.st.obj(self.stream_log)
        diag = self.diagnostics()
        all_tests = [x for t in targets for x in t.get("tests") or []]
        c = s.get("counts") or {}
        # (the "System Failures" test of a runner that ended before connecting: not a test run, Xcode 27.2's metrics)
        nsys = sum(1 for x in all_tests if x.get("system"))
        n = c.get("total", len(all_tests)) - nsys
        nf = c.get("failed", sum(1 for x in all_tests if x.get("result") == "failed")) - nsys
        ns = c.get("skipped", sum(1 for x in all_tests if x.get("result") == "skipped"))

        # the build's errors and warnings (the xcodebuild stand-in's build log: x86sim test --build-log), and Xcode's
        # own error when the build failed: the test action is cancelled
        b_err = [build_issue(i) for i in s.get("build_issues") or [] if i.get("severity") == "error"]
        b_warn = [build_issue(i) for i in s.get("build_issues") or [] if i.get("severity") == "warning"]
        built_failed = testing_cancelled(s)
        a_err = [O("IssueSummary", issueType=S("Uncategorized"), message=S("Testing cancelled because the build failed."))] \
            if built_failed else []
        a_err += [O("IssueSummary", issueType=S("Uncategorized"),   # (a test process that ended before any test ran)
                    message=S("%s (%s)" % (t["system_failure"]["name"], t["system_failure"]["message"])))
                  for t in targets if t.get("system_failure")]

        def metrics(tests=True, errors=0, warnings=0):
            return O("ResultMetrics", analyzerWarningCount=I(0), errorCount=I(errors), warningCount=I(warnings),
                     testsCount=I(n if tests else 0), testsFailedCount=I(nf if tests else 0),
                     testsSkippedCount=I(ns if tests else 0))

        def issues(fails, errors=(), warnings=()):
            return O("ResultIssueSummaries", analyzerWarningSummaries=[], errorSummaries=list(errors),
                     testFailureSummaries=fails, warningSummaries=list(warnings), testWarningSummaries=[])

        nocov = O("CodeCoverageInfo", hasCoverageData=B(False))
        cov, pct = nocov, None
        rep = coverage_report(s.get("coverage")) if s.get("coverage") else None
        if rep:
            covfile, index = rep[3]
            arch = self.st.directory([("Coverage", ("file", self.st.put(covfile))), ("Index", ("file", self.st.put(index))),
                                      ("Metadata.plist", ("file", self.st.put(plistlib.dumps({"formatVersion": 1}))))])
            cov = O("CodeCoverageInfo", hasCoverageData=B(True), reportRef=Ref(self.st.put(rep[0])), archiveRef=Ref(arch))
            pct = rep[1] / rep[2] if rep[2] else 0.0
        self.coverage_fraction = pct
        action = O("ActionResult", resultName=S("action"),
                   status=S("cancelled" if built_failed else "failed" if failed else "succeeded"),
                   metrics=metrics(errors=len(a_err)),
                   issues=issues(self.issues, a_err), coverage=cov, logRef=Ref(log_ref, "ActivityLogSection"),
                   testsRef=Ref(tests_ref, "ActionTestPlanRunSummaries"), diagnosticsRef=Ref(diag) if diag else None)
        if s.get("enumeration"):   # xcodebuild -enumerate-tests: nothing ran (Xcode's: no tests, no action log; its
            action.f.pop("testsRef", None)   # diagnostics: each listing process's)
            action.f.pop("logRef", None)
        # Xcode's build action: "notRequested" for test-without-building (x86sim test), "succeeded" / "failed" when the
        # run built the products first (the xcodebuild stand-in's test: x86sim test --built / --build-log), with the
        # build's activity log when there is one
        blog = self.build_log(s.get("build_log")) if s.get("build_log") else None
        build = O("ActionResult", resultName=S("build"), status=S(s.get("build") or "notRequested"),
                  metrics=metrics(False, len(b_err), len(b_warn)), issues=issues([], b_err, b_warn), coverage=nocov,
                  logRef=Ref(blog, "ActivityLogSection") if blog else None)

        def dest():
            return O("ActionRunDestinationRecord", displayName=S(di["name"]), targetArchitecture=S(di["arch"]),
                     targetDeviceRecord=device_record(di), localComputerRecord=host_record(),
                     targetSDKRecord=O("ActionSDKRecord", name=S(di["sdkname"]), identifier=S(di["sdk"]),
                                       operatingSystemVersion=S(di["version"]), isInternal=B(False)))
        records = []
        separate = s.get("build_action") == "separate" and s.get("build")
        if separate:
            # build-for-testing test-without-building (one command line): Xcode 27.2 records the build as its own
            # action ("Build", titled Build for Testing "<scheme>", the run's destination, no test action), then the
            # run as test-without-building's (its build not requested)
            records.append(O("ActionRecord", schemeCommandName=S("Test"), schemeTaskName=S("Build"),
                             title=S('Build for Testing "%s"' % self.scheme), startedTime=T(self.t0), endedTime=T(self.t0),
                             runDestination=dest(), buildResult=build,
                             actionResult=O("ActionResult", resultName=S("action"), status=S("notRequested"),
                                            metrics=metrics(False), issues=issues([]), coverage=nocov)))
            build = O("ActionResult", resultName=S("build"), status=S("notRequested"), metrics=metrics(False),
                      issues=issues([]), coverage=nocov)
        built_here = s.get("build") and not separate
        # test-without-building: "Action", no title; xcodebuild test: "BuildAndAction", titled with the project (a
        # package: Xcode's "workspace") (Xcode 27.2)
        records.append(O("ActionRecord", schemeCommandName=S("Test"), schemeTaskName=S("BuildAndAction" if built_here else "Action"),
                         title=S("Testing %s %s with scheme %s" % (s.get("container") or "project", self.project, self.scheme))
                         if built_here else None,
                         startedTime=T(self.t0),
                         endedTime=T(end), runDestination=dest(), buildResult=build, actionResult=action,
                         testPlanName=S(self.plan)))
        rec = records[-1]
        ws = os.path.join(self.source, self.project + ".xcodeproj") if self.source else self.project + ".xcodeproj"
        self.stream_meta = O("ActionsInvocationMetadata", creatingWorkspaceFilePath=S(ws),
                             uniqueIdentifier=S(uid("run", s.get("out"), s.get("started"))),
                             schemeIdentifier=O("EntityIdentifier", entityName=S(self.scheme),
                                                containerName=S("%s project" % self.project), entityType=S("scheme"),
                                                sharedState=S("shared")))
        meta = self.st.obj(self.stream_meta)
        self.stream_record, self.stream_action_index = rec, len(records) - 1
        self.stream_action, self.stream_build = action, rec.f.get("buildResult")
        top = metrics(errors=len(b_err) + len(a_err), warnings=len(b_warn))
        top.f["totalCoveragePercentage"] = D(pct)
        iss = issues(self.issues, b_err + a_err, b_warn)
        self.parts = {"action": rec, "metrics": top, "issues": iss, "meta": meta}   # for merge()
        root = self.st.obj(O("ActionsInvocationRecord", metadataRef=Ref(meta, "ActionsInvocationMetadata"),
                             metrics=top, issues=iss, actions=records))
        return root


def testing_cancelled(s):
    """the run's build failed and no test ran: Xcode cancels the test action ("Testing cancelled because the build
    failed."). Not build-for-testing test-without-building on one command line: Xcode 27.2 runs what did build after
    the failed build (its own action in the bundle), and the run's action is that run's"""
    return s.get("build") == "failed" and s.get("build_action") != "separate"


def first_test_bundle(xctestrun):
    """the first test target's bundle name of an .xctestrun ("XCTestDemoTests.xctest"), or None"""
    try:
        with open(xctestrun, "rb") as f:
            d = plistlib.load(f)
    except (OSError, TypeError, ValueError, plistlib.InvalidFileException):
        return None
    tts = [t for c in d.get("TestConfigurations") or [] for t in c.get("TestTargets") or []] or \
        [v for k, v in sorted(d.items()) if isinstance(v, dict) and v.get("TestBundlePath")]
    p = (tts[0].get("TestBundlePath") or "") if tts else ""
    return os.path.basename(p.rstrip("/")) or None


def issue_url(path, line):
    """A test issue's DVTTextDocumentLocation URL (0-based line); an issue at line 0 (one recorded with no location:
    Xcode 27.2 gives it its test's file from the call stack) has none: the file alone"""
    if line is not None and int(line) == 0:
        return "file://%s" % urllib.parse.quote(path)
    ln = max(0, int(line or 1) - 1)
    return "file://%s#EndingLineNumber=%d&StartingLineNumber=%d" % (urllib.parse.quote(path), ln, ln)


def text_location(path, line=None, column=None, when=None):
    """A DVTTextDocumentLocation URL as Xcode writes one for a build issue (0-based line and column)"""
    frag = []
    if line:
        ln = max(0, int(line) - 1)
        col = max(0, int(column or 1) - 1)
        frag = ["EndingColumnNumber=%d" % col, "EndingLineNumber=%d" % ln, "StartingColumnNumber=%d" % col,
                "StartingLineNumber=%d" % ln]
        if when:
            frag.append("Timestamp=%.6f" % (when - 978307200))   # seconds since 2001 (Apple's reference date)
    return "file://%s%s" % (urllib.parse.quote(path), "#" + "&".join(frag) if frag else "")


def build_issue(i):
    """IssueSummary of a build error / warning (the xcodebuild stand-in's build-log.json "issues")"""
    doc = None
    if i.get("file"):
        doc = O("DocumentLocation", concreteTypeName=S("DVTTextDocumentLocation"),
                url=S(text_location(i["file"], i.get("line"), i.get("column"), i.get("time"))))
    return O("IssueSummary", issueType=S(i.get("type") or "Uncategorized"), message=S(i.get("message") or ""),
             documentLocationInCreatingWorkspace=doc)


X86SIM_LINE = re.compile(r"^(simshim: |arm64host: |a64: |DYLD_SHARED_REGION=avoid not supported for simulator$)")
# XCTest's os_log copy of its "exceeded execution time allowance" line (no IDE session here: Xcode's has it once)
ALLOWANCE_LOG = re.compile(r"^\S+ \S+ \S+\[\d+:\d+\] \[Default\] Test Case '-\[\S+ \S+\]' exceeded execution time allowance")
SUITE_START = re.compile(r"^Test Suite '(.+)' started at (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+)\.?$")
SUITE_END = re.compile(r"^Test Suite '(.+)' (passed|failed) at (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+)\.?$")
EXECUTED = re.compile(r"^\s+Executed (\d+) tests?, with (?:(\d+) tests? skipped and )?(\d+) failures? \((\d+) unexpected\)")
ISSUE_LINE = re.compile(r"^.*:\d+: (?:(?:error|warning): )?-\[")   # an issue or a skip, as XCTest prints them
CASE_START = re.compile(r"^Test Case '-\[(\S+) (\S+)\]' started(?: \(Iteration (\d+) of \d+\))?\.$")
CASE_END = re.compile(r"^Test Case '-\[(\S+) (\S+)\]' (passed|failed|skipped) \((\d+\.\d+) seconds\)\.$")


def log_time(ts):
    try:
        return datetime.datetime.strptime(ts, "%Y-%m-%d %H:%M:%S.%f").timestamp()
    except ValueError:
        return None


def passed_string(n, skipped, failures, unexpected, expected=0):
    """Xcode's tests-passed line from XCTest's "Executed N tests, with S skipped and F failures (U unexpected)": the
    passed count leaves out the skipped, failed and unexpected ones, failures are not named, an unexpected one (a
    thrown error) is an "uncaught exception" """
    out = "%d test%s total, %d passed" % (n, "" if n == 1 else "s", max(0, n - skipped - failures - unexpected - expected))
    if skipped:
        out += ", %d skipped" % skipped
    if expected:   # tests with a known issue / XCTExpectFailure (Xcode counts them, failed or not)
        out += ", %d expected failure%s" % (expected, "" if expected == 1 else "s")
    if unexpected:
        out += ", %d uncaught exception%s" % (unexpected, "" if unexpected == 1 else "s")
    return out


def swift_log_tree(text, tests, start):
    """Swift Testing's suites and tests in Xcode's action log (beside XCTest's "All tests"): "Run test suite <Suite>"
    (nested as the suite path; tests-passed line over its tests), "Run test case <name>" (one per argument of a
    parameterized test; a test outside any suite at the top, without a suite name): its console lines (Swift
    Testing's "◇ / ✔ / ✘ / ➜ Test name ..."), the last as its summary, its issues ("test failure") and skip ("test
    skipped: Test skipped: <comment>"). Swift Testing runs tests in parallel, and Xcode's own summaries of them are
    lines of other tests; these are the test's own."""
    lines = text.splitlines(True)
    suites, roots = {}, []

    def suite(path):
        if path in suites:
            return suites[path]
        n = {"kind": "suite", "title": "Run test suite " + path[-1], "suite": path[-1], "test": None, "start": start,
             "duration": 0.0, "output": "", "summary": "", "passed_string": "", "messages": [], "children": [],
             "counts": [0, 0, 0, 0, 0], "skipped": False}
        suites[path] = n
        (suite(path[:-1])["children"] if len(path) > 1 else roots).append(n)
        return n

    for t in tests:
        if not t.get("swift_testing"):
            continue
        name = t.get("name") or ""
        own = [i for i, ln in enumerate(lines) if re.search(r"(Test|Suite) %s( |$)" % re.escape(name), ln)
               and re.match(r"^[◇✔✘➜↳━􀟈􁁛􀢄􀙟􀄵]", ln.lstrip("\u200b").lstrip())]
        # what the console printed from the test's start to its end, as Xcode slices the output it receives (a test
        # alone: its own lines; tests running in parallel: others' lines between, as on Apple's)
        mine = lines[own[0]:own[-1] + 1] if own else []
        path = tuple(t.get("suite") or ())
        for a in t.get("arguments") or [None]:
            r = (a or t).get("result") or t.get("result")
            fails = (a or {}).get("failures") if a else t.get("failures")
            n = {"kind": "case", "title": "Run test case " + name, "suite": path[-1] if path else None, "test": name,
                 "start": float((a or t).get("started") or t.get("started") or start),
                 "duration": float((a or t).get("duration") or 0.0), "output": "".join(mine),
                 "summary": mine[-1] if mine else "", "messages": [], "children": [], "skipped": r == "skipped"}
            for f in ((a or {}).get("expected_failures") if a else t.get("expected_failures")) or []:
                n["messages"].append({"type": "test expected failure", "title": "Expected failure: %s" % (f.get("message") or ""),
                                      "file": f.get("file"), "line": f.get("line")})
            for f in fails or []:
                n["messages"].append({"type": "test failure", "title": f.get("message") or "", "file": f.get("file"),
                                      "line": f.get("line")})
            if r == "skipped":
                m = t.get("skip_message")
                n["messages"].append({"type": "test skipped", "title": "Test skipped: %s" % m if m else "Test skipped"})
            (suite(path)["children"] if path else roots).append(n)
        for k in range(1, len(path) + 1):   # Xcode's count: one per test function
            c = suite(path[:k])["counts"]
            c[0] += 1
            c[1] += t.get("result") == "skipped"
            c[2] += t.get("result") == "failed"
            c[4] += bool(t.get("expected_failures"))
    run_start = next((i for i, ln in enumerate(lines) if re.match(r"^\u200b*◇ Test run started\.", ln)), None)
    prev_end = [run_start]
    tops = set(id(r) for r in roots)
    order = []
    for n in suites.values():
        own = [i for i, ln in enumerate(lines) if re.search(r"Suite %s (started|passed|failed)" % re.escape(n["suite"]), ln)]
        order.append((own[-1] if own else -1, n, own))
    for end, n, own in sorted(order, key=lambda x: x[0]):
        # the console from the suite's start to its end; a top-level suite's from where the one before it ended
        # (the first's: from Swift Testing's "Test run started." header), as Xcode slices its output
        if own:
            first = own[0]
            if id(n) in tops and prev_end[0] is not None and prev_end[0] < first:
                first = prev_end[0]
            n["output"], n["summary"] = "".join(lines[first:end + 1]), lines[end]
            if id(n) in tops:
                prev_end[0] = end + 1
        else:
            n["output"], n["summary"] = "", ""
        n["counts"] = tuple(n["counts"])
        n["passed_string"] = passed_string(*n["counts"])
        kids = [c for c in n["children"]]
        if kids:
            n["start"] = min(c["start"] for c in kids)
            n["duration"] = max(c["start"] + c["duration"] for c in kids) - n["start"]
    return roots


def log_tree(text, tests, start, skips=None):
    """XCTest's suites and test cases in a test process's output, as Xcode's action log nests them: [{"kind" (suite /
    case), "title", "suite", "test", "start", "duration", "output" (its lines), "summary", "passed_string",
    "messages", "skipped", "children"}]. A test case's start is when x86sim test saw it run ("started"), its failures
    and skip message from results.json."""
    by_name = {}
    for t in tests:
        if not t.get("swift_testing"):
            by_name[((t.get("class") or "").split(".")[-1], t.get("name"))] = t
    roots, stack = [], []
    lines = text.splitlines(True)
    clock = start

    def crashed(node):
        # a test case that started and never ended (its process crashed or was stopped; a relaunch went on with the
        # next): its failure ("Crash: ..."), no summary, its time from results.json (Xcode 27.2, probe-crash)
        t = node.pop("_t", None)
        node.pop("_base", None)
        node.pop("tail", None)
        node["summary"] = ""
        if t:
            node["duration"] = float(t.get("duration") or 0.0)
            for f in t.get("failures") or []:
                node["messages"].append({"type": "test failure", "title": f.get("message") or "",
                                         "file": f.get("file"), "line": f.get("line"), "bare_location": True})
    pre = []   # what the process printed before XCTest's first suite (a UI runner's "Running tests...")
    i = 0
    while i < len(lines):
        ln = lines[i]
        bare = ln.rstrip("\n")
        for n in stack:
            n["output"] += ln
        if not stack and not roots and not SUITE_START.match(bare):
            pre.append(ln)
        if stack and stack[-1]["kind"] == "case":
            # a test case's summary: its lines after the last issue (Xcode's), its end line with them
            stack[-1]["tail"] = "" if ISSUE_LINE.match(bare) else stack[-1]["tail"] + ln
        m = SUITE_START.match(bare)
        if m:
            at = log_time(m.group(2)) or clock
            # (the first suite's output from the process's start, as Xcode slices what it receives)
            node = {"kind": "suite", "title": "Run test suite " + m.group(1), "suite": m.group(1), "test": None,
                    "start": at, "duration": 0.0, "output": ("".join(pre) if not stack and not roots else "") + ln,
                    "summary": "", "passed_string": "", "messages": [], "children": [], "counts": (0, 0, 0, 0, 0)}
            (stack[-1]["children"] if stack else roots).append(node)
            stack.append(node)
            i += 1
            continue
        m = SUITE_END.match(bare)
        if m and stack and stack[-1]["kind"] == "case" and any(n["kind"] == "suite" and n["suite"] == m.group(1)
                                                               for n in stack):
            node = stack.pop()   # (a hung test's suite ended in the relaunch: the test never ended, see crashed())
            if node["output"].endswith(ln):
                node["output"] = node["output"][:-len(ln)]
            crashed(node)
        if m and stack and stack[-1]["kind"] == "suite" and stack[-1]["suite"] == m.group(1):
            node = stack.pop()
            summary = ln
            nxt = lines[i + 1] if i + 1 < len(lines) else ""
            e = EXECUTED.match(nxt)
            if e:
                summary += nxt
                for n in stack + [node]:
                    n["output"] += nxt
                i += 1
                def expected(n):
                    return sum(expected(c) for c in n["children"]) if n["kind"] == "suite" else int(n.get("expected", False))
                node["counts"] = (int(e.group(1)), int(e.group(2) or 0), int(e.group(3)), int(e.group(4)), expected(node))
                node["passed_string"] = passed_string(*node["counts"])
            node["summary"] = summary
            at = log_time(m.group(3))
            if at:
                node["duration"] = max(0.0, at - node["start"])
                clock = at
            i += 1
            continue
        m = CASE_START.match(bare)
        if m and stack and stack[-1]["kind"] == "case":   # (the one before never ended: see crashed())
            node = stack.pop()
            if node["output"].endswith(ln):   # (this start line is the next case's, not the crashed one's)
                node["output"] = node["output"][:-len(ln)]
            crashed(node)
        if m:
            cls = m.group(1).split(".")[-1]
            t = base = by_name.get((cls, m.group(2)))
            if t and m.group(3) and t.get("iterations"):   # a repetition: that run's own results (Xcode: a node each)
                k = int(m.group(3)) - 1
                t = t["iterations"][k] if k < len(t["iterations"]) else t
            at = float(t["started"]) if t and t.get("started") else clock
            node = {"kind": "case", "title": "Run test case %s()" % m.group(2), "suite": cls, "test": m.group(2) + "()",
                    "start": at, "duration": 0.0, "output": ln, "summary": "", "messages": [], "children": [],
                    "skipped": False, "_t": t, "_base": base, "tail": ""}
            (stack[-1]["children"] if stack else roots).append(node)
            stack.append(node)
            i += 1
            continue
        m = CASE_END.match(bare)
        if m and stack and stack[-1]["kind"] == "case":
            node = stack.pop()
            node["summary"] = node.pop("tail")
            node["duration"] = float(m.group(4))
            clock = node["start"] + node["duration"]
            t = node.pop("_t")
            base = node.pop("_base", None) or t
            if t:
                node["expected"] = bool(t.get("expected_failures"))
                for f in t.get("expected_failures") or []:
                    node["messages"].append({"type": "test expected failure", "title": "Expected failure: %s" % (f.get("message") or ""),
                                             "file": f.get("file"), "line": f.get("line")})
                for f in t.get("failures") or []:
                    node["messages"].append({"type": "test failure", "title": f.get("message") or "",
                                             "file": f.get("file"), "line": f.get("line")})
                if m.group(3) == "skipped":
                    node["skipped"] = True
                    msg = t.get("skip_message")
                    fl = (skips or {}).get((base.get("class"), base.get("name"))) or (None, None)   # (where XCTSkip was thrown)
                    node["messages"].append({"type": "test skipped",
                                             "title": "Test skipped - %s" % msg if msg else "Test skipped",
                                             "file": fl[0] or None, "line": fl[1] or None})
            i += 1
            continue
        i += 1
    for n in stack:   # the process ended inside a suite (crash, timeout)
        if n["kind"] == "case":
            crashed(n)
        n.pop("_t", None)
        n.pop("tail", None)
    return roots


POLARITY = {-1: "prefers smaller", 0: "unspecified", 1: "prefers larger"}   # XCTPerformanceMetricPolarity


def performance_metric(m):
    """ActionTestPerformanceMetricSummary of one metric of a performance test (x86sim test's "metrics": XCTest's
    measure {} values, libsimshim's)"""
    def num(x):
        return D(x) if x is not None else None
    return O("ActionTestPerformanceMetricSummary", displayName=S(m.get("name")), unitOfMeasurement=S(m.get("units")),
             measurements=[D(v) for v in m.get("values") or []], identifier=S(m.get("id")),
             baselineName=S(m.get("baselineName") or ""), baselineAverage=num(m.get("baselineAverage") or 0.0),
             maxPercentRegression=num(m.get("maxPercentRegression")),
             maxPercentRelativeStandardDeviation=num(m.get("maxPercentRelativeStandardDeviation")),
             # Xcode 27.2 keeps the relative standard deviation's limit as maxStandardDeviation too (10.0, not 0.1)
             maxRegression=num(m.get("maxRegression")), maxStandardDeviation=num(m.get("maxPercentRelativeStandardDeviation")),
             polarity=S(POLARITY.get(m.get("polarity"), "unspecified")))


def merge_objects(objs):
    """ResultMetrics / ResultIssueSummaries of several runs as one: counts added, issue lists joined"""
    out = O(objs[0].t, **dict(objs[0].f))
    for o in objs[1:]:
        for k, v in o.f.items():
            cur = out.f.get(k)
            if isinstance(v, V) and v.t == "Int" and isinstance(cur, V):
                out.f[k] = I(int(cur.v) + int(v.v))
            elif isinstance(v, list):
                out.f[k] = list(cur or []) + v
            elif cur is None:
                out.f[k] = v
    return out


def write_many(summaries, bundle_path, products_root=None):
    """One .xcresult of several runs of the same tests on different devices (xcodebuild test with several
    -destination: an action per device, as Xcode 27.2 writes it); summaries: x86sim test's results.json of each"""
    if os.path.lexists(bundle_path):
        shutil.rmtree(bundle_path) if os.path.isdir(bundle_path) and not os.path.islink(bundle_path) else os.unlink(bundle_path)
    tmp = bundle_path.rstrip("/") + ".tmp-%d" % os.getpid()
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    try:
        ws = []
        for s in summaries:
            w = Writer(s, tmp, products_root, os.path.abspath(bundle_path.rstrip("/")))
            w.write()
            ws.append(w)
        st = ws[0].st
        root = st.obj(O("ActionsInvocationRecord", metadataRef=Ref(ws[0].parts["meta"], "ActionsInvocationMetadata"),
                        metrics=merge_objects([w.parts["metrics"] for w in ws]),
                        issues=merge_objects([w.parts["issues"] for w in ws]),
                        actions=[w.parts["action"] for w in ws]))
        info = {"dateCreated": datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None, microsecond=0),
                "directoryImportMode": "concurrent", "externalLocations": [], "rootId": {"hash": root},
                "storage": {"backend": "fileBacked2", "compression": "standard"}, "version": {"major": 3, "minor": 60}}
        with open(os.path.join(tmp, "Info.plist"), "wb") as f:
            plistlib.dump(info, f)
        os.rename(tmp, bundle_path)
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    return root


def write(summary, bundle_path, products_root=None):
    """Write `summary` (what x86sim test writes as results.json) as the .xcresult bundle `bundle_path` (replaced if it
    is there). products_root: where the run's products and .xctestrun are (the project and scheme names come from its
    ContainerInfo). Returns the root object's id."""
    if os.path.lexists(bundle_path):
        if os.path.isdir(bundle_path) and not os.path.islink(bundle_path):
            if not (bundle_path.rstrip("/").endswith(".xcresult") or os.path.isfile(os.path.join(bundle_path, "Info.plist"))):
                raise OSError("%s is there and is not an .xcresult bundle" % bundle_path)
            shutil.rmtree(bundle_path)
        else:
            os.unlink(bundle_path)
    tmp = bundle_path.rstrip("/") + ".tmp-%d" % os.getpid()
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    try:
        w = Writer(summary, tmp, products_root, os.path.abspath(bundle_path.rstrip("/")))
        root = w.write()
        if summary.get("result_stream") and w.stream_record is not None:   # xcodebuild -resultStreamPath
            import xcstream
            xcstream.write(w, root, summary["result_stream"])
        info = {"dateCreated": datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None, microsecond=0),
                "directoryImportMode": "concurrent", "externalLocations": [], "rootId": {"hash": root},
                "storage": {"backend": "fileBacked2", "compression": "standard"}, "version": {"major": 3, "minor": 60}}
        with open(os.path.join(tmp, "Info.plist"), "wb") as f:
            plistlib.dump(info, f)
        os.rename(tmp, bundle_path)
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    return root


def main(argv):
    args, products = [], None
    i = 0
    while i < len(argv):
        if argv[i] == "--products" and i + 1 < len(argv):
            products = argv[i + 1]
            i += 2
            continue
        if argv[i] in ("-h", "--help"):
            print("usage: xcresult.py results.json [results.json ...] OUT.xcresult [--products DIR]")
            return 0
        args.append(argv[i])
        i += 1
    if len(args) < 2:
        print("usage: xcresult.py results.json [results.json ...] OUT.xcresult [--products DIR]", file=sys.stderr)
        return 2
    summaries = []
    for p in args[:-1]:
        with open(p) as f:
            summaries.append(json.load(f))
    if len(summaries) > 1:   # runs on several devices: an action each
        write_many(summaries, args[-1], products)
    else:
        write(summaries[0], args[-1], products)
    args = [args[0], args[-1]]
    print(args[1])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
