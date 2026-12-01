#!/usr/bin/env python3
"""x86Sim: Apple's own xcresulttool on Linux, with no Mac (x86sim xcresulttool, the stand-in's xcrun xcresulttool,
the XCTest parity suite's reader).

Xcode 27.2's xcresulttool (Contents/Developer/usr/bin) is a standalone arm64 Swift program that links only system
libraries every simulator runtime also has (Foundation, CoreFoundation, CoreServices, UniformTypeIdentifiers,
TabularData, OSAnalytics, sqlite, the Swift runtime). So it runs inside an x86Sim device, under the same translator as
the simulator's own programs, once a local copy of it is told it is a simulator program:
  - taken from the user's own Xcode.xip at setup (`x86sim dev setup sdk --xip`, `x86sim account download-xcode`: the
    step after the SDK, mandatory), streamed with the xar / pbzx / cpio reader of
    tools/devicetypes/extract-devicetypes.py (no Mac, never committed), patched there for every simulator platform
  - LC_BUILD_VERSION: macOS -> the device's simulator platform; system framework install names in the simulator's flat
    layout (Foundation.framework/Versions/C/Foundation -> Foundation.framework/Foundation)
  - the one macOS-only Swift runtime entry point it imports (_stdlib_isOSVersionAtLeastOrVariantVersion, zippered
    availability) looked up flat, from a small shim built here (it answers "yes": the OS is new enough); on tvOS and
    watchOS also the volume's "available capacity for important usage" (Foundation's Swift getter and its
    CoreFoundation key: API_UNAVAILABLE there, so dyld refused the tool), from the shim: no value, as for a volume
    that does not report it
  - a batch runner built here (one spawn into the device runs many calls, several at once)
Its output equals the Mac's byte for byte (tests/xctest-parity checks it against Apple's own outputs).
The tools live in $XDG_DATA_HOME/x86sim/xcrt (stamp.json: the Xcode build they came from; `check` says stale when the
Darwin SDK's Xcode differs). They run in a booted device: $X86SIM_XCRT_PHONE, the one x86sim --phone names, else the
first one running.

    x86sim [--phone P] xcresulttool ARGS...      as xcrun xcresulttool ARGS (Linux paths, relative ones too)
    xcrt.py setup --xip Xcode.xip                extract and patch (the dev setup's step)
    xcrt.py check [--json]                       there and from the SDK's Xcode? (exit 1 when not)
"""
import hashlib
import importlib.util
import json
import os
import re
import shlex
import shutil
import struct
import subprocess
import sys
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(ROOT, "cli", "lib"))
import x86config  # noqa: E402

TOOLS = {"xcresulttool": "Xcode.app/Contents/Developer/usr/bin/xcresulttool"}
# Xcode's logic-test agents, one per simulator platform: simulator programs already, used as they are (x86sim test's
# logic tests run in them, as Xcode's do; the Darwin SDK bundle's platforms leave them out)
SIM_PLATFORMS = {"ios": "iPhoneSimulator", "tvos": "AppleTVSimulator", "watchos": "WatchSimulator", "xros": "XRSimulator"}
AGENT = "Developer/Library/Xcode/Agents/xctest"
FLAT = ["_$ss042_stdlib_isOSVersionAtLeastOrVariantVersiondE0yBi1_Bw_BwBwBwBwBwtF"]
# per platform: imports its runtime does not export (tvOS / watchOS: API_UNAVAILABLE there), looked up flat from the shim
PLATFORM_FLAT = {p: ["_$s10Foundation17URLResourceValuesV40volumeAvailableCapacityForImportantUsages5Int64VSgvg",
                     "_NSURLVolumeAvailableCapacityForImportantUsageKey"] for p in ("tvos", "watchos")}
PATCH = 2   # (stamp.json "patch": a setup older than this is redone, as a new Xcode is)
PLATFORM_ID = {"ios": 7, "tvos": 8, "watchos": 9, "xros": 12}   # LC_BUILD_VERSION platforms of the simulators

SHIM_C = r'''/* x86Sim xcrt: macOS-only Swift runtime entry points an Xcode tool imports, for running it in a simulator process:
   _stdlib_isOSVersionAtLeastOrVariantVersion (zippered availability): the OS is new enough */
#include <stdbool.h>
bool x_is_at_least_or_variant(long a, long b, long c, long d, long e, long f)
    __asm__("_$ss042_stdlib_isOSVersionAtLeastOrVariantVersiondE0yBi1_Bw_BwBwBwBwBwtF");
bool x_is_at_least_or_variant(long a, long b, long c, long d, long e, long f) { return true; }
#ifdef XCRT_NO_IMPORTANT_USAGE
/* URLResourceValues.volumeAvailableCapacityForImportantUsage: Int64? (unavailable on tvOS / watchOS): nil, and its key
   (asked for, the volume answers nothing for it) */
#include <CoreFoundation/CoreFoundation.h>
struct x_opt_int64 { long long value; long long none; };
struct x_opt_int64 x_important_usage(void)
    __asm__("_$s10Foundation17URLResourceValuesV40volumeAvailableCapacityForImportantUsages5Int64VSgvg");
struct x_opt_int64 x_important_usage(void) { struct x_opt_int64 r = {0, 1}; return r; }
const CFStringRef x_important_usage_key __asm__("_NSURLVolumeAvailableCapacityForImportantUsageKey") =
    CFSTR("NSURLVolumeAvailableCapacityForImportantUsageKey");
#endif
'''

BATCH_C = r'''/* x86Sim xcrt: run a list of commands in the simulator, JOBS at a time: each line of LIST is a command (fields
   separated by TABs, the first the program); its stdout / stderr / status go to OUT/<n>.out, .err, .rc (n from 0) */
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
extern char **environ;
/* (spawn.h marks these unavailable on tvOS / watchOS; the simulator runtimes have them) */
typedef void *posix_spawn_file_actions_t;
int posix_spawn(pid_t *, const char *, const posix_spawn_file_actions_t *, const void *, char *const[], char *const[]);
int posix_spawn_file_actions_init(posix_spawn_file_actions_t *);
int posix_spawn_file_actions_destroy(posix_spawn_file_actions_t *);
int posix_spawn_file_actions_addopen(posix_spawn_file_actions_t *, int, const char *, int, mode_t);
static pid_t pids[4096];
static void reap(const char *out, int n_total, int block) {
    int st; pid_t p = waitpid(-1, &st, block ? 0 : WNOHANG);
    if (p <= 0) return;
    for (int i = 0; i < n_total; i++) if (pids[i] == p) {
        char path[4096]; snprintf(path, sizeof path, "%s/%d.rc", out, i);
        FILE *r = fopen(path, "w");
        if (r) { fprintf(r, "%d\n", WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st)); fclose(r); }
        pids[i] = 0;
    }
}
int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: batch LIST OUTDIR [JOBS]\n"); return 2; }
    int jobs = argc > 3 ? atoi(argv[3]) : 1, running = 0, n = 0;
    if (jobs < 1) jobs = 1;
    FILE *f = fopen(argv[1], "r");
    if (!f) { perror(argv[1]); return 2; }
    char *line = NULL; size_t cap = 0; ssize_t len;
    while ((len = getline(&line, &cap, f)) > 0 && n < 4096) {
        if (line[len - 1] == '\n') line[--len] = 0;
        if (!len) continue;
        while (running >= jobs) { reap(argv[2], n, 1); running = 0; for (int i = 0; i < n; i++) running += pids[i] != 0; }
        char *copy = strdup(line), *args[256]; int k = 0;
        for (char *p = copy, *t; k < 255 && (t = strsep(&p, "\t")); ) args[k++] = t;
        args[k] = NULL;
        char path[4096];
        posix_spawn_file_actions_t fa; posix_spawn_file_actions_init(&fa);
        snprintf(path, sizeof path, "%s/%d.out", argv[2], n);
        posix_spawn_file_actions_addopen(&fa, 1, path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        snprintf(path, sizeof path, "%s/%d.err", argv[2], n);
        posix_spawn_file_actions_addopen(&fa, 2, path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        pid_t pid;
        if (posix_spawn(&pid, args[0], &fa, NULL, args, environ) == 0) { pids[n] = pid; running++; }
        else { snprintf(path, sizeof path, "%s/%d.rc", argv[2], n); FILE *r = fopen(path, "w"); if (r) { fputs("127\n", r); fclose(r); } }
        posix_spawn_file_actions_destroy(&fa);
        n++;
    }
    for (;;) { int any = 0; for (int i = 0; i < n; i++) any |= pids[i] != 0; if (!any) break; reap(argv[2], n, 1); }
    printf("%d commands\n", n);
    return 0;
}
'''


def say(msg):
    print("xcrt: " + msg, file=sys.stderr, flush=True)


def tools_dir():
    return os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"), "x86sim", "xcrt")


def sdk_xcode_build():
    """the Xcode build the Darwin SDK was made from (its version.plist), or None"""
    import glob
    import plistlib
    for base in (os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), os.path.expanduser("~")):
        for v in glob.glob(os.path.join(base, "*swiftpm/swift-sdks/darwin.artifactbundle/version.plist")):
            try:
                return plistlib.load(open(v, "rb")).get("ProductBuildVersion")
            except (OSError, ValueError, plistlib.InvalidFileException):
                pass
    return None


def extract(xip, out, members, named=None):
    """members (paths in the xip) into out/<basename>.orig, named ({path in the xip: file name}) into out/<name>;
    Xcode's version.plist too"""
    named = dict(named or {})
    members = list(members) + ["Xcode.app/Contents/version.plist"]
    spec = importlib.util.spec_from_file_location("edt", os.path.join(ROOT, "tools/devicetypes/extract-devicetypes.py"))
    edt = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(edt)
    want_paths = {m: os.path.join(out, os.path.basename(m) + ".orig") for m in members}
    want_paths.update({m: os.path.join(out, n) for m, n in named.items()})
    members += list(named)
    got = {}
    say("reading %s for %s (the archive is streamed; a few minutes)" % (xip, ", ".join(os.path.basename(m) for m in members)))
    with open(xip, "rb") as f:
        m = edt.xar_members(f)

        def want(name):
            n = name[2:] if name.startswith("./") else name
            if len(got) == len(want_paths):
                return "stop"
            if n in want_paths:
                fh = open(want_paths[n], "wb")
                got[n] = fh
                return fh.write
            return None
        edt.cpio(edt.member_stream(f, m["Content"]), want)
    for fh in got.values():
        fh.close()
    missing = [m for m in members if m not in got]
    if missing:
        raise SystemExit("xcrt: not in %s: %s" % (xip, ", ".join(missing)))


def retarget(src, dst, platform, flat=()):
    """an arm64 macOS Mach-O as a simulator program (see the module's doc)"""
    b = bytearray(open(src, "rb").read())
    magic = struct.unpack_from(">I", b, 0)[0]
    if magic in (0xcafebabe, 0xcafebabf):
        for i in range(struct.unpack_from(">I", b, 4)[0]):
            if magic == 0xcafebabe:
                cpu, _, o, size, _ = struct.unpack_from(">IIIII", b, 8 + 20 * i)
            else:
                cpu, _, o, size, _, _ = struct.unpack_from(">IIQQII", b, 8 + 32 * i)
            if cpu == 0x0100000c:
                b = b[o:o + size]
                break
    if struct.unpack_from("<I", b, 0)[0] != 0xfeedfacf:
        raise SystemExit("xcrt: %s is not an arm64 Mach-O" % src)
    ncmds = struct.unpack_from("<I", b, 16)[0]
    p = 32
    for _ in range(ncmds):
        cmd, size = struct.unpack_from("<II", b, p)
        if cmd == 0x32:   # LC_BUILD_VERSION
            struct.pack_into("<III", b, p + 8, PLATFORM_ID[platform], 27 << 16, (27 << 16) | (2 << 8))
        elif cmd in (0xc, 0x80000018, 0x8000001f, 0x80000023):
            noff = struct.unpack_from("<I", b, p + 8)[0]
            raw = bytes(b[p + noff:p + size])
            name = raw.split(b"\0", 1)[0].decode()
            new = re.sub(r"(/System/Library/(?:Private)?Frameworks/([^/]+)\.framework)/Versions/[A-Z]/\2$", r"\1/\2", name)
            if new != name:
                b[p + noff:p + size] = new.encode() + b"\0" * (len(raw) - len(new))
        elif cmd == 0x80000034 and flat:   # LC_DYLD_CHAINED_FIXUPS: these imports looked up flat
            h = struct.unpack_from("<I", b, p + 8)[0]
            _, _, imports, symbols, count, ifmt, _ = struct.unpack_from("<IIIIIII", b, h)
            width = {1: 4, 2: 8, 3: 16}[ifmt]
            for i in range(count):
                e = h + imports + i * width
                if ifmt == 3:
                    v = struct.unpack_from("<Q", b, e)[0]
                    nameoff = (v >> 32) & 0xffffffff
                else:
                    v = struct.unpack_from("<I", b, e)[0]
                    nameoff = v >> 9
                s = h + symbols + nameoff
                if bytes(b[s:b.index(b"\0", s)]).decode() in flat:
                    if ifmt == 3:
                        struct.pack_into("<Q", b, e, (v & ~0xffff) | 0xfffe)
                    else:
                        struct.pack_into("<I", b, e, (v & ~0xff) | 0xfe)
        p += size
    with open(dst, "wb") as f:
        f.write(b)
    os.chmod(dst, 0o755)


def compile_c(src_text, out, platform, dylib=False, flags=""):
    triple = {"ios": "arm64-apple-ios27.0-simulator", "tvos": "arm64-apple-tvos27.0-simulator",
              "watchos": "arm64-apple-watchos27.0-simulator", "xros": "arm64-apple-xros27.0-simulator"}[platform]
    sdk = {"ios": "iphonesimulator", "tvos": "appletvsimulator", "watchos": "watchsimulator", "xros": "xrsimulator"}[platform]
    c = out + ".c"
    with open(c, "w") as f:
        f.write(src_text)
    env = dict(os.environ, X86SIM_ROOT=ROOT)
    cmd = ". %s/build/linux-env.sh >/dev/null 2>&1; xcrun -sdk %s clang -target %s -O1 %s -o %s %s" % (
        shlex.quote(ROOT), sdk, triple, ("-dynamiclib -install_name /usr/lib/libxcrtshim.dylib " + flags) if dylib else flags,
        shlex.quote(out), shlex.quote(c))
    r = subprocess.run(["bash", "-c", cmd], env=env, capture_output=True, text=True)
    if r.returncode or not os.path.exists(out):
        raise SystemExit("xcrt: building %s failed:\n%s" % (out, r.stderr[-2000:]))


def setup(xip):
    """extract and patch every tool for every simulator platform into tools_dir(); stamp.json"""
    import plistlib
    d = tools_dir()
    tmp = d + ".new"
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    agents = {"Xcode.app/Contents/Developer/Platforms/%s.platform/%s" % (n, AGENT): "agent-xctest-%s" % p
              for p, n in SIM_PLATFORMS.items()}
    extract(xip, tmp, list(TOOLS.values()), agents)
    for n in agents.values():
        os.chmod(os.path.join(tmp, n), 0o755)
    ver = plistlib.load(open(os.path.join(tmp, "version.plist.orig"), "rb"))
    for platform in PLATFORM_ID:
        for t in TOOLS:
            retarget(os.path.join(tmp, t + ".orig"), os.path.join(tmp, "%s-%s" % (t, platform)), platform,
                     FLAT + PLATFORM_FLAT.get(platform, []))
        compile_c(SHIM_C, os.path.join(tmp, "libxcrtshim-%s.dylib" % platform), platform, dylib=True,
                  flags="-DXCRT_NO_IMPORTANT_USAGE -framework CoreFoundation" if platform in PLATFORM_FLAT else "")
        compile_c(BATCH_C, os.path.join(tmp, "batch-%s" % platform), platform)
    for n in os.listdir(tmp):
        if n.endswith(".orig") or n.endswith(".c"):
            os.unlink(os.path.join(tmp, n))
    with open(os.path.join(tmp, "stamp.json"), "w") as f:
        json.dump({"xcode": ver.get("CFBundleShortVersionString"), "build": ver.get("ProductBuildVersion"),
                   "xip": os.path.basename(xip), "patch": PATCH, "tools": sorted(TOOLS), "platforms": sorted(PLATFORM_ID),
                   "agents": sorted(agents.values())}, f, indent=1)
    shutil.rmtree(d, ignore_errors=True)
    os.rename(tmp, d)
    say("Apple's %s and xctest agents (Xcode %s %s) ready in %s" % (", ".join(TOOLS), ver.get("CFBundleShortVersionString"),
                                                   ver.get("ProductBuildVersion"), d))


def check(agents=True):
    """(ok, detail): the tools (and the agents) are there, for every platform, from the SDK's Xcode"""
    d = tools_dir()
    try:
        st = json.load(open(os.path.join(d, "stamp.json")))
    except (OSError, ValueError):
        return False, "missing: x86sim dev setup sdk --xip Xcode.xip (Apple's xcresulttool comes from it)"
    missing = [n for p in PLATFORM_ID for n in ["%s-%s" % (t, p) for t in TOOLS] + (["agent-xctest-%s" % p] if agents else [])
               if not os.path.exists(os.path.join(d, n))]
    if missing:
        return False, "incomplete (%s): x86sim dev setup sdk --xip Xcode.xip" % ", ".join(missing[:3])
    if st.get("patch", 1) < PATCH:
        return False, "stale (an older x86Sim's patching): x86sim dev setup sdk --xip Xcode.xip"
    sdk = sdk_xcode_build()
    if sdk and st.get("build") != sdk:
        return False, "stale: from Xcode %s, the SDK is from %s: x86sim dev setup sdk --xip Xcode.xip" % (st.get("build"), sdk)
    return True, "Xcode %s (%s): %s" % (st.get("xcode"), st.get("build"), ", ".join(st.get("tools") or []))


def agent(platform):
    """Xcode's xctest agent for a simulator platform (from the setup), or None"""
    p = os.path.join(tools_dir(), "agent-xctest-%s" % platform)
    return p if os.path.isfile(p) else None


def prepare(platform="ios"):
    """the setup's files for a platform: {xcresulttool, shim, batch}"""
    ok, detail = check(agents=False)
    if not ok:
        raise SystemExit("xcrt: Apple's xcresulttool is " + detail)
    d = tools_dir()
    out = {t: os.path.join(d, "%s-%s" % (t, platform)) for t in TOOLS}
    out["shim"] = os.path.join(d, "libxcrtshim-%s.dylib" % platform)
    out["batch"] = os.path.join(d, "batch-%s" % platform)
    return out


DV = x86config.get("X86SIM_DVIEW") or "/Volumes/SystemRoot"


def dv(p):
    return DV + os.path.realpath(p)


class Device:
    """xcresulttool in an x86Sim device: many(list of argument lists) -> [(rc, stdout, stderr)]"""

    def cached(self):
        import glob
        name = os.path.basename(self.t["xcresulttool"])
        return bool(glob.glob(os.path.join(x86config.get("X86SIM_SCRATCH") or os.path.expanduser("~/scratch/x86sim"),
                                           "jc-*", "*.%s.bin" % name)))

    def __init__(self, phone, platform="ios", jobs=6, scratch=None):
        self.phone, self.jobs = phone, jobs
        self.t = prepare(platform)
        self.scratch = scratch or os.path.expanduser(os.environ.get("XCTPARITY_SCRATCH") or "~/scratch/xctparity")
        os.makedirs(self.scratch, exist_ok=True)

    PATH_OPTS = ("--path", "--output-path", "--baseline-path", "--result-bundle-path")

    def guest_args(self, args):
        """Linux paths (an existing one, or a new one in an existing directory; relative ones from here) as the
        device sees them: an option's path value, a path given alone (merge's bundles)"""
        out = []
        for i, a in enumerate(args):
            after_opt = i > 0 and args[i - 1] in self.PATH_OPTS
            bundle = not a.startswith("-") and a.rstrip("/").endswith(".xcresult")   # (merge's / compare's bundles)
            if (after_opt or bundle) and (os.path.exists(a) or (after_opt and os.path.isdir(
                    os.path.dirname(os.path.abspath(a))))):
                a = dv(os.path.abspath(a))
            out.append(a)
        return out

    def many(self, cmds):
        if not cmds:
            return []
        rid = uuid.uuid4().hex[:8]
        work = os.path.join(self.scratch, "xcrt-" + rid)
        os.makedirs(work)
        try:
            with open(os.path.join(work, "list"), "w") as f:
                for a in cmds:
                    line = "\t".join([dv(self.t["xcresulttool"])] + self.guest_args(a))
                    if "\n" in line:
                        raise SystemExit("xcrt: a newline in an argument")
                    f.write(line + "\n")
            shim = dv(self.t["shim"])
            env = ["--env", "DYLD_INSERT_LIBRARIES=" + shim, "--env", "X86SIM_A64_GENV_DYLD_INSERT_LIBRARIES=" + shim]
            if self.cached():   # (the tool's translations are saved once: every call saving them again cost ~1.5 s)
                env += ["--env", "X86SIM_A64_JITCACHE_AUTOSAVE=0"]
            r = subprocess.run([os.path.join(ROOT, "cli/x86sim"), "--phone", self.phone, "spawn", "--timeout",
                                str(max(300, 3 * len(cmds)))] + env + [self.t["batch"],
                                dv(os.path.join(work, "list")), dv(work), str(self.jobs)],
                               capture_output=True, text=True)
            out = []
            for i in range(len(cmds)):
                def rd(ext):
                    try:
                        return open(os.path.join(work, "%d.%s" % (i, ext)), encoding="utf-8", errors="replace").read()
                    except OSError:
                        return None
                rc = rd("rc")
                # (the translator's own lines on the tool's stderr are not the tool's)
                err = "".join(ln for ln in (rd("err") or "").splitlines(True) if not ln.startswith("arm64host: "))
                out.append((int(rc) if rc and rc.strip().lstrip("-").isdigit() else 125, rd("out") or "",
                            err if rc else "xcrt: no status (%s)" % r.stdout[-300:]))
            return out
        finally:
            shutil.rmtree(work, ignore_errors=True)


def running_device():
    """(device dir, platform) to run in: $X86SIM_XCRT_PHONE, x86sim --phone's, else the first running one"""
    want = os.environ.get("X86SIM_XCRT_PHONE") or (os.environ.get("X86SIM_DEVICE") if os.environ.get("X86SIM_PHONE_GIVEN") else None)
    aot = os.path.join(ROOT, "tools/launcher/target/release/x86sim-aot")
    try:
        rows = json.loads(subprocess.run([aot, "--json", "sim", "status"], capture_output=True, text=True,
                                         timeout=60).stdout or "[]")
    except (OSError, ValueError, subprocess.SubprocessError):
        rows = []
    for d in rows:
        if want and want not in (d.get("name"), d.get("id"), d.get("path")) and \
                os.path.realpath(want) != os.path.realpath(d.get("path") or "/nonexistent"):
            continue
        if d.get("state") not in (None, "off") or want:
            try:
                rt = open(os.path.join(d["path"], "runtime")).read().split("-")[0]
            except OSError:
                rt = "ios"
            return d["path"], rt
    return None, None


def main():
    a = sys.argv[1:]
    if a[:1] == ["setup"]:
        if a[1:2] != ["--xip"] or len(a) < 3:
            raise SystemExit("usage: xcrt.py setup --xip Xcode.xip")
        setup(a[2])
        return
    if a[:1] == ["check"]:
        ok, detail = check()
        print(json.dumps({"state": "ok" if ok else "missing", "detail": detail}) if "--json" in a else detail)
        sys.exit(0 if ok else 1)
    dev, plat = running_device()
    if not dev:
        sys.stderr.write("x86sim xcresulttool: Apple's xcresulttool runs in a booted device: start one (x86sim boot, "
                         "the launcher) or name it ($X86SIM_XCRT_PHONE)\n")
        sys.exit(1)
    rc, out, err = Device(dev, platform=plat).many([a])[0]
    sys.stdout.write(out)
    # (the translator's own lines are not the tool's)
    sys.stderr.write(err)
    sys.exit(rc)


if __name__ == "__main__":
    main()
