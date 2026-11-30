#!/usr/bin/env python3
"""x86Sim: Apple's own xcresulttool on Linux, with no Mac (x86sim xcresulttool, the stand-in's xcrun xcresulttool,
the XCTest parity suite's reader).

Xcode 27.2's xcresulttool (Contents/Developer/usr/bin) is a standalone arm64 Swift program that links only system
libraries every simulator runtime also has (Foundation, CoreFoundation, CoreServices, UniformTypeIdentifiers,
TabularData, OSAnalytics, sqlite, the Swift runtime). So it runs inside an x86Sim device, under the same translator as
the simulator's own programs, once a local copy of it is told it is a simulator program:
  - taken from the user's Xcode.xip ($XCODE_XIP, else the newest ~/Downloads/Xcode*.xip), streamed with the xar /
    pbzx / cpio reader of tools/devicetypes/extract-devicetypes.py (no Mac, nothing committed)
  - LC_BUILD_VERSION: macOS -> the device's simulator platform; system framework install names in the simulator's flat
    layout (Foundation.framework/Versions/C/Foundation -> Foundation.framework/Foundation)
  - the one macOS-only Swift runtime entry point it imports (_stdlib_isOSVersionAtLeastOrVariantVersion, zippered
    availability) looked up flat, from a small shim built here (it answers "yes": the OS is new enough)
  - a batch runner built here (one spawn into the device runs many calls, several at once)
Its output equals the Mac's byte for byte (tests/xctest-parity checks it against Apple's own outputs).
The prepared tools are cached in ~/.cache/x86sim/xcrt/<xip key>/ (built once, minutes: the xip is streamed). It runs
in a booted device: $X86SIM_XCRT_PHONE, the one x86sim --phone names, else the first one running.

    x86sim [--phone P] xcresulttool ARGS...      as xcrun xcresulttool ARGS (Linux paths, relative ones too)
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
FLAT = ["_$ss042_stdlib_isOSVersionAtLeastOrVariantVersiondE0yBi1_Bw_BwBwBwBwBwtF"]
PLATFORM_ID = {"ios": 7, "tvos": 8, "watchos": 9, "xros": 12}   # LC_BUILD_VERSION platforms of the simulators

SHIM_C = r'''/* x86Sim xcrt: macOS-only Swift runtime entry points an Xcode tool imports, for running it in a simulator process:
   _stdlib_isOSVersionAtLeastOrVariantVersion (zippered availability): the OS is new enough */
#include <stdbool.h>
bool x_is_at_least_or_variant(long a, long b, long c, long d, long e, long f)
    __asm__("_$ss042_stdlib_isOSVersionAtLeastOrVariantVersiondE0yBi1_Bw_BwBwBwBwBwtF");
bool x_is_at_least_or_variant(long a, long b, long c, long d, long e, long f) { return true; }
'''

BATCH_C = r'''/* x86Sim xcrt: run a list of commands in the simulator, JOBS at a time: each line of LIST is a command (fields
   separated by TABs, the first the program); its stdout / stderr / status go to OUT/<n>.out, .err, .rc (n from 0) */
#include <fcntl.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
extern char **environ;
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


def find_xip():
    x = os.environ.get("XCODE_XIP")
    if x and os.path.isfile(x):
        return x
    import glob
    c = sorted(glob.glob(os.path.expanduser("~/Downloads/Xcode*.xip")), key=os.path.getmtime)
    return c[-1] if c else None


def cache_dir(xip):
    st = os.stat(xip)
    key = hashlib.sha256(("%s:%d:%d" % (os.path.basename(xip), st.st_size, int(st.st_mtime))).encode()).hexdigest()[:12]
    return os.path.join(os.environ.get("XDG_CACHE_HOME") or os.path.expanduser("~/.cache"), "x86sim", "xcrt", key)


def extract(xip, out, members):
    spec = importlib.util.spec_from_file_location("edt", os.path.join(ROOT, "tools/devicetypes/extract-devicetypes.py"))
    edt = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(edt)
    want_paths = {m: os.path.join(out, os.path.basename(m) + ".orig") for m in members}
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


def compile_c(src_text, out, platform, dylib=False):
    triple = {"ios": "arm64-apple-ios27.0-simulator", "tvos": "arm64-apple-tvos27.0-simulator",
              "watchos": "arm64-apple-watchos27.0-simulator", "xros": "arm64-apple-xros27.0-simulator"}[platform]
    sdk = {"ios": "iphonesimulator", "tvos": "appletvsimulator", "watchos": "watchsimulator", "xros": "xrsimulator"}[platform]
    c = out + ".c"
    with open(c, "w") as f:
        f.write(src_text)
    env = dict(os.environ, X86SIM_ROOT=ROOT)
    cmd = ". %s/build/linux-env.sh >/dev/null 2>&1; xcrun -sdk %s clang -target %s -O1 %s -o %s %s" % (
        shlex.quote(ROOT), sdk, triple, "-dynamiclib -install_name /usr/lib/libxcrtshim.dylib" if dylib else "",
        shlex.quote(out), shlex.quote(c))
    r = subprocess.run(["bash", "-c", cmd], env=env, capture_output=True, text=True)
    if r.returncode or not os.path.exists(out):
        raise SystemExit("xcrt: building %s failed:\n%s" % (out, r.stderr[-2000:]))


def prepare(platform="ios"):
    """the cache dir with xcresulttool-<platform>, libxcrtshim-<platform>.dylib, batch-<platform>"""
    xip = find_xip()
    if not xip:
        raise SystemExit("xcrt: no Xcode.xip (set XCODE_XIP; developer.apple.com, a free Apple ID)")
    d = cache_dir(xip)
    os.makedirs(d, exist_ok=True)
    origs = {t: os.path.join(d, os.path.basename(m) + ".orig") for t, m in TOOLS.items()}
    if not all(os.path.exists(p) for p in origs.values()):
        extract(xip, d, list(TOOLS.values()))
    out = {}
    for t, p in origs.items():
        dst = os.path.join(d, "%s-%s" % (t, platform))
        if not os.path.exists(dst):
            retarget(p, dst, platform, FLAT)
        out[t] = dst
    out["shim"] = os.path.join(d, "libxcrtshim-%s.dylib" % platform)
    if not os.path.exists(out["shim"]):
        compile_c(SHIM_C, out["shim"], platform, dylib=True)
    out["batch"] = os.path.join(d, "batch-%s" % platform)
    if not os.path.exists(out["batch"]):
        compile_c(BATCH_C, out["batch"], platform)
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
