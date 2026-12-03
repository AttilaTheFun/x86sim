#!/usr/bin/env python3
"""x86Sim: simctl's device-level commands that were missing (getenv, logverbose, upgrade, monitor, diagnose, darwinup),
with Apple's arguments, output and exit statuses (checked against Xcode 27.2's simctl; docs/PARITY.md).

  getenv <device> <name>          launchd_sim's environment variable (the device's sim.env; booted or not, as Apple's)
  logverbose [<device>] enable|disable
                                  verbose logging of the companion / DTServiceHub daemons, as simctl writes it (their
                                  preferences, in the running device); no <device>: every booted one. Reboot to apply
  upgrade <device> <runtime>      move a device that is off to a newer OS version (com.apple.CoreSimulator.SimRuntime.
                                  iOS-27-2, a build such as 24B8117, or a runtimes/ dir); its data is kept
  monitor                         device-set notifications as they come (device_added / _removed / _renamed / _state,
                                  device_pair_added / _removed), each a dictionary as simctl prints it; until Ctrl-C
  diagnose [-bX] [--timeout=S] [--output=DIR] [--no-archive] [--all-logs] [--data-containers] [--udid=DEVICE]...
                                  x86Sim's and the devices' logs, crash reports, settings and state in one archive
  darwinup [-fnsv] <platform> install|list|uninstall [<archive>...]
                                  -n prints what simctl would hand darwinup (Apple's internal root installer); there is
                                  no darwinup here
"""
import datetime, glob, importlib.util, json, os, plistlib, re, shutil, signal, struct, subprocess, sys, tarfile, time, uuid
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "lib"))
import x86config  # noqa: E402

ROOT = x86config.ROOT
VAR = os.path.join(ROOT, "var")
PLATFORMS = {"ios": "iOS", "tvos": "tvOS", "watchos": "watchOS", "xros": "visionOS"}
# simctl's runtime identifiers: com.apple.CoreSimulator.SimRuntime.<name>-<major>-<minor>
RT_NAMES = {"ios": "iOS", "tvos": "tvOS", "watchos": "watchOS", "xros": "xrOS"}
SIM_ERR = "com.apple.CoreSimulator.SimError"


def die(msg, code=1):
    print(msg, file=sys.stderr)
    sys.exit(code)


def device_a64():
    spec = importlib.util.spec_from_file_location("device_a64", os.path.join(HERE, "arm64", "device-a64.py"))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


CTL = os.path.join(ROOT, "tools/launcher/target/release/x86sim-ctl")


def sim_error(domain, code, lines):
    """An error as simctl prints it (stderr) and its exit status: a CoreSimulator SimError's (40x) less 256 (405 -> 149),
    as core simctl.rs sim_error"""
    print("\n".join(["An error was encountered processing the command (domain=%s, code=%d):" % (domain, code)] + list(lines)),
          file=sys.stderr)
    sys.exit(code - 256 if code > 255 else code)


def nsdesc(d):
    """A value as Foundation's -[NSDictionary description] prints it (core simctl.rs nsdesc)"""
    r = subprocess.run([CTL, "simctl", "_nsdesc"], input=json.dumps(d), capture_output=True, text=True, timeout=30)
    if r.returncode:
        die(r.stderr.strip() or "x86sim: %s simctl _nsdesc failed" % CTL, r.returncode)
    return r.stdout.rstrip("\n")


def read_env(dev):
    env = {}
    try:
        for l in open(os.path.join(dev, "sim.env")):
            if "=" in l:
                k, v = l.rstrip("\n").split("=", 1)
                env[k] = v
    except OSError:
        pass
    return env


def runtime_dir(dev):
    try:
        return open(os.path.join(dev, "runtime")).read().strip() or "ios-27.2-24B8117-arm64"
    except OSError:
        return "ios-27.2-24B8117-arm64"


def runtime_label(rt):
    """runtimes/ dir -> (platform, version, build): ios-27.2-24B8117-arm64 -> ("ios", "27.2", "24B8117")"""
    m = re.match(r"([a-z]+)-([0-9.]+)-([0-9A-Za-z]+)-arm64$", rt)
    return (m[1], m[2], m[3]) if m else ("ios", "?", "?")


def info(dev):
    """a device's name, UDID, platform, version, build, model (its folder's files)"""
    env = read_env(dev)
    plat, ver, build = runtime_label(runtime_dir(dev))
    try:
        name = open(os.path.join(dev, "name")).read().strip()
    except OSError:
        b = os.path.basename(dev.rstrip("/"))
        name = b[len("device-a64-"):] if b.startswith("device-a64-") else b
    try:
        model = open(os.path.join(dev, "model")).read().strip()
    except OSError:
        model = env.get("SIMULATOR_MODEL_IDENTIFIER", "")
    return {"dir": dev, "name": name, "udid": env.get("SIMULATOR_UDID", ""), "platform": plat, "version": ver,
            "build": build, "model": model, "model_id": env.get("SIMULATOR_MODEL_IDENTIFIER", "")}


def all_devices():
    out = []
    for n in sorted(os.listdir(VAR)) if os.path.isdir(VAR) else []:
        d = os.path.join(VAR, n)
        if n.startswith("device-a64") and os.path.isfile(os.path.join(d, "sim.env")) and os.path.isdir(os.path.join(d, "data")):
            out.append(d)
    return out


def find_device(arg):
    """a <device> argument as simctl takes it (UDID, name, folder, path; "booted": the first booted device)"""
    if arg == "booted":
        for d in all_devices():
            if state_of(d) == 3:
                return d
        return None
    for d in all_devices():
        i = info(d)
        if arg in (i["udid"], i["name"], os.path.basename(d), os.path.basename(d)[len("device-a64-"):]) or \
                os.path.realpath(arg) == os.path.realpath(d):
            return d
    return None


def describe(dev):
    """Apple's text for a device in messages: "iOS 27.2 (24B8117) - iPhone 17 Pro" """
    i = info(dev)
    return "%s %s (%s) - %s" % (PLATFORMS.get(i["platform"], i["platform"]), i["version"], i["build"], i["model"])


# ---- state: the device's boot processes and launchd_sim, from one /proc scan ----

STATE_NAMES = {0: "Creating", 1: "Shutdown", 2: "Booting", 3: "Booted", 4: "Shutting Down"}


def slurp(path, mode="rb"):
    with open(path, mode) as f:
        return f.read()


def proc_scan():
    """(real dirs whose launchd_sim runs, real dirs with a boot process: boot-a64.sh / anything it started, by its
    A64_DEVICE)"""
    launchd, boot = set(), set()
    default = os.path.realpath(os.path.join(VAR, "device-a64"))
    me = os.getpid()
    for p in os.listdir("/proc"):
        if not p.isdigit() or int(p) == me:
            continue
        try:
            comm = slurp("/proc/%s/comm" % p, "r").strip()
            cmd = slurp("/proc/%s/cmdline" % p)
        except OSError:
            continue
        if comm == "launchd_sim":
            m = re.search(rb"/Volumes/SystemRoot(/[^\x00\s]+?)/data/var/run/launchd_bootstrap\.plist", cmd)
            if m:
                launchd.add(os.path.realpath(m.group(1).decode(errors="replace")))
            continue
        try:
            env = slurp("/proc/%s/environ" % p).split(b"\0")
        except OSError:
            continue
        val = next((e[len(b"A64_DEVICE="):].decode(errors="replace") for e in env if e.startswith(b"A64_DEVICE=")), None)
        if val is not None:
            if not os.path.isabs(val):
                try:
                    val = os.path.join(os.readlink("/proc/%s/cwd" % p), val)
                except OSError:
                    continue
            boot.add(os.path.realpath(val))
        elif b"boot-a64.sh" in cmd:
            boot.add(default)
    return launchd, boot


def state_of(dev, scan=None):
    launchd, boot = scan or proc_scan()
    r = os.path.realpath(dev)
    return 3 if r in launchd else 2 if r in boot else 1


# ---- getenv ----

def getenv(a):
    """simctl getenv: launchd_sim's environment, which CoreSimulator makes for the device whether it runs or not (the
    device's sim.env here: boot-a64.sh hands it to launchd_sim). A name it lacks: "'NAME' not found" on stderr, exit 0,
    as Apple's"""
    if len(a) != 1:
        die("Print an environment variable from a running device.\nUsage: x86sim getenv <device> <variable name>", 2)
    env = read_env(os.path.realpath(x86config.device()))
    if a[0] in env:
        print(env[a[0]])
    else:
        print("'%s' not found" % a[0], file=sys.stderr)


# ---- logverbose ----

# what simctl logverbose writes (`defaults write` in the device; Xcode 27.2's simctl): the companion daemons' and
# DTServiceHub's own logging levels. disable deletes the keys. As strings: simctl passes them as defaults' arguments.
VERBOSE = [("com.apple.gizmoappd", [("FileLoggingLevel", "7"), ("ConsoleLoggingLevel", "7")]),
           ("com.apple.companionappd", [("FileLoggingLevel", "7"), ("ConsoleLoggingLevel", "7")]),
           ("com.apple.DTServiceHub", [("MaxLogLevelInclusive", "5"), ("DTXPCControlServiceLog", "1"), ("DTXPCServiceControllerLog", "1")])]

LOGVERBOSE_USAGE = """enable or disable verbose logging for a device
Usage: x86sim logverbose [<device>] (enable | disable)
\t<device>         The device. If not provided all booted devices are affected.
\tenable           Enables verbose logging
\tdisable          Disables verbose logging

NOTE: You may need to reboot the affected device before logging changes will be effective.
"""


def logverbose(a):
    if not a or a[-1] not in ("enable", "disable") or len(a) > 2:
        die(LOGVERBOSE_USAGE, 2)
    on = a[-1] == "enable"
    if len(a) == 2:
        dev = find_device(a[0])
        if not dev:
            die("Invalid device: %s" % a[0], 148)
        targets = [dev]
        if state_of(dev) != 3:
            print("Device %s is not booted!" % describe(dev), file=sys.stderr)
            sim_error(SIM_ERR, 405, ["Invalid device state"])
    else:
        scan = proc_scan()
        targets = [d for d in all_devices() if state_of(d, scan) == 3]
        if not targets:
            print("There are no booted devices!", file=sys.stderr)
            sim_error(SIM_ERR, 405, ["Invalid device state"])
    for dev in targets:
        # one process per device (its X86SIM_DEVICE)
        r = subprocess.run([sys.executable, os.path.abspath(__file__), "_logverbose1", a[-1]],
                           env=dict(os.environ, X86SIM_DEVICE=dev))
        if r.returncode:
            sys.exit(r.returncode)
    print("Successfully %s verbose logging" % ("enabled" if on else "disabled"))


def logverbose1(a):
    on = a[0] == "enable"
    for dom, keys in VERBOSE:
        for k, v in keys:
            # the runtime's defaults in the device (x86sim-ctl simctl spawn: its exit status; cwd /, so no file here is
            # taken for the program)
            st = subprocess.run([CTL, "simctl", "spawn", "--timeout", "60", "defaults"] +
                                (["write", dom, k, v] if on else ["delete", dom, k]),
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd="/", timeout=120).returncode
            # Apple's prints this for each failed defaults (a delete of a key that is not there, too)
            if st and on:
                print("Error writing to %s, defaults exited with %d" % (describe(os.path.realpath(x86config.device())), st),
                      file=sys.stderr)


# ---- upgrade ----

def runtime_for(arg):
    """simctl's <runtime id> (com.apple.CoreSimulator.SimRuntime.iOS-27-2), a build (24B8117) or a runtimes/ dir ->
    the runtimes/ dir; None when no installed runtime is it"""
    da = device_a64()
    m = re.match(r"com\.apple\.CoreSimulator\.SimRuntime\.([A-Za-z]+)-(\d+)-(\d+)$", arg)
    if m:
        plat = next((p for p, n in RT_NAMES.items() if n.lower() == m[1].lower()), None)
        if not plat:
            return None
        want = "%s.%s" % (m[2], m[3])
        cands = [r for r in da.runtimes(plat) if r[0] == want]
        if not cands:
            return None
        # the version's general build (not one limited to certain models), the default one when it is installed
        best = [r for r in cands if r[2] == da.DEFAULT_RT] or [r for r in cands if not da.restricted_to(r[2])] or cands
        return best[-1][2]
    for plat in PLATFORMS:
        for v, b, d in da.runtimes(plat):
            if arg in (b, d):
                return d
    return None


def vkey(v):
    return [int(x) for x in v.split(".") if x.isdigit()]


def boot_processes(dev):
    """Pids of anything booting, running or stopping the device (-1: its launchd_sim): x86sim-ctl's (core devlife.rs),
    the one implementation"""
    ctl = CTL
    r = subprocess.run([ctl, "devctl", "boot_processes"], env=dict(os.environ, X86SIM_DEVICE=dev), capture_output=True, text=True, timeout=30)
    if r.returncode != 0:
        die("x86sim: %s devctl boot_processes: %s" % (ctl, r.stderr.strip() or r.returncode))
    return [int(p) for p in r.stdout.split()]

def upgrade(a):
    """simctl upgrade <device> <runtime>: the device (off) moves to a newer OS version of its platform, its data kept
    (the new version's first boot migrates it, as Apple's data migration does). Apple's answers: the same version:
    nothing, exit 0; booted: 405 "Unable to upgrade device in current state: Booted"; an older version: 401 "Invalid
    runtime"; another platform or a model the version refuses: 403 "Incompatible device"; unknown: "Invalid runtime: X"."""
    if len(a) != 1:
        die("Upgrade a device to a newer runtime.\nUsage: x86sim upgrade <device> <runtime id>", 2)
    dev = os.path.realpath(x86config.device())
    i = info(dev)
    new = runtime_for(a[0])
    if not new:
        die("Invalid runtime: %s" % a[0], 145)
    if boot_processes(dev):
        st = state_of(dev)
        msg = "Unable to upgrade device in current state: %s" % STATE_NAMES.get(st if st != 1 else 3)
        print("Error Domain=%s Code=405 \"%s\" UserInfo={NSLocalizedDescription=%s}" % (SIM_ERR, msg, msg), file=sys.stderr)
        sim_error(SIM_ERR, 405, [msg])
    cur = runtime_dir(dev)
    if new == cur:
        return
    nplat, nver, _ = runtime_label(new)

    def refuse(code, msg):
        print("Error Domain=%s Code=%d \"%s\" UserInfo={NSLocalizedDescription=%s}" % (SIM_ERR, code, msg, msg), file=sys.stderr)
        sim_error(SIM_ERR, code, [msg])
    da = device_a64()
    if nplat != i["platform"] or (i["model_id"] and not da.runtime_takes(new, i["model_id"])):
        refuse(403, "Incompatible device")
    if vkey(nver) < vkey(i["version"]):
        refuse(401, "Invalid runtime")
    # the device keeps its UDID, as Apple's: mksimdevice.py derives it from the folder's path, so it gets the path the
    # UDID was made from (a device created through a symlinked var/ has that one)
    import uuid
    path = next((p for p in (os.path.abspath(x86config.device()), dev, os.path.join(VAR, os.path.basename(dev)))
                 if str(uuid.uuid5(uuid.NAMESPACE_URL, p)).upper() == i["udid"]), dev)
    with devctl.Lifecycle(dev, "upgrade"):
        with open(os.path.join(dev, "runtime.new"), "w") as f:
            f.write(new + "\n")
        os.replace(os.path.join(dev, "runtime.new"), os.path.join(dev, "runtime"))
        try:
            devctl.regenerate(path)
        except subprocess.CalledProcessError:
            with open(os.path.join(dev, "runtime"), "w") as f:
                f.write(cur + "\n")
            devctl.regenerate(path)
            die("x86sim upgrade: could not make the device's files for %s; it stays on %s" % (new, cur))


# ---- monitor ----

def pair_desc(pid, p):
    return "%s => (%s, %s)" % (pid, p.get("gizmo", ""), p.get("companion", ""))


def load_pairs():
    try:
        with open(os.path.join(VAR, "device_pairs.json")) as f:
            return json.load(f).get("pairs", {})
    except (OSError, ValueError):
        return {}


def state_path(old, new):
    """the device_state steps from one polled state to the next: Apple's go Shutdown -> Booting -> Booted -> Shutting
    Down -> Shutdown, so a step a poll missed is told too"""
    if old == new:
        return []
    return {(1, 3): [2, 3], (3, 1): [4, 1], (4, 3): [1, 2, 3], (2, 4): [3, 4]}.get((old, new), [new])


def monitor(a, interval=1.0, ticks=None, out=None):
    """simctl monitor: the device set's notifications as they happen, each the dictionary simctl prints. Polls the
    device folders (added / removed / renamed), each device's state (boot-a64.sh and its launchd_sim) and the pairs.
    Starts, as Apple's does, with a device_pair_added for each pair there is. Not here: Apple's boot-status and
    disk-image notifications."""
    if a:
        die("List notifications as they arrive.\nUsage: x86sim monitor", 2)
    out = out or (lambda d: (print(nsdesc(d), flush=True)))

    def desc(dev, st):
        i = info(dev)
        return "%s (%s, %s %s, %s)" % (i["name"], i["udid"], PLATFORMS.get(i["platform"], i["platform"]), i["version"], STATE_NAMES[st])
    pairs = load_pairs()
    for pid, p in sorted(pairs.items()):
        out({"devicePair": pair_desc(pid, p), "notification": "device_pair_added"})
    scan = proc_scan()
    known = {d: (info(d)["name"], state_of(d, scan)) for d in all_devices()}
    last = {d: desc(d, st) for d, (_, st) in known.items()}
    n = 0
    try:
        while ticks is None or n < ticks:
            n += 1
            time.sleep(interval)
            scan = proc_scan()
            now = {}
            for d in all_devices():
                st = state_of(d, scan)
                # boot processes without launchd_sim after it ran: the device is stopping, not starting
                if st == 2 and known.get(d, ("", 1))[1] in (3, 4):
                    st = 4
                now[d] = (info(d)["name"], st)
            changed = False
            for d in now:
                last[d] = desc(d, now[d][1])
            for d in sorted(set(now) - set(known)):
                out({"device": desc(d, now[d][1]), "notification": "device_added"})
                changed = True
            for d in sorted(set(known) & set(now)):
                (on, ost), (nn, nst) = known[d], now[d]
                if on != nn:
                    out({"device": desc(d, ost), "new_name": nn, "notification": "device_renamed", "prev_name": on})
                    changed = True
                prev = ost
                for s in state_path(ost, nst):
                    out({"device": desc(d, s), "new_state": s, "notification": "device_state", "prev_state": prev})
                    prev = s
            for d in sorted(set(known) - set(now)):
                # its folder is gone: told as it was last seen
                out({"device": last.get(d) or "%s (%s)" % (known[d][0], os.path.basename(d)), "notification": "device_removed"})
                last.pop(d, None)
                changed = True
            if changed:
                out({"notification": "availableDevices_changed"})
            np = load_pairs()
            for pid in sorted(set(np) - set(pairs)):
                out({"devicePair": pair_desc(pid, np[pid]), "notification": "device_pair_added"})
            for pid in sorted(set(pairs) - set(np)):
                out({"devicePair": pair_desc(pid, pairs[pid]), "notification": "device_pair_removed"})
            known, pairs = now, np
    except KeyboardInterrupt:
        pass


# ---- diagnose ----

DIAG_USAGE = """Collect diagnostic information and logs.
Usage: x86sim diagnose [-bX] [--timeout=<duration>] [--output=<path>] [--no-archive] [--all-logs] [--data-containers] [--udid=<device> [--udid=<device> [...]]]

\t-b                Accepted (Apple's: do not show the archive in Finder).
\t-X                Run all diagnostics with no timeout. It ignores the --timeout value if it is specified.
\t--timeout         Specify a duration (in seconds) to wait for the log collection before timeout (default 300).
\t--output          Specify the output directory (default ~/.cache/x86sim/diagnose/simctl_diagnose_<time>).
\t--no-archive      Do not create an archive, leave the collected files uncompressed.
\t--all-logs        Include all device logs, even for non-booted devices.
\t--data-containers Include the selected devices' data directories (apps' data: may hold private information).
\t--udid            Collect diagnostics only from the specified device (UDID or name; more than once for several).
\t                  The --all-logs option causes all --udid options to be ignored.

NOTE: If there are booted devices only logs from those devices are collected by default, otherwise --all-logs is assumed.
"""

NOTICE = """This collects x86Sim's own logs and the devices' logs, crash reports, settings and state into an archive for a
bug report. The files can hold personal information: your user name, file paths and names, app names and their logs,
network addresses. Look through it before you share it.
"""


class Diag:
    def __init__(self, out, deadline):
        self.out, self.deadline, self.log = out, deadline, open(os.path.join(out, "diagnose.log"), "a")

    def note(self, s):
        print(s, flush=True)
        self.log.write(s + "\n")
        self.log.flush()

    def left(self):
        return None if self.deadline is None else max(1.0, self.deadline - time.monotonic())

    def run(self, path, argv, env=None):
        """a command's output into a file (its errors too); bounded by the deadline"""
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            try:
                subprocess.run(argv, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, timeout=self.left(),
                               env=env, cwd=ROOT)
            except subprocess.TimeoutExpired:
                f.write(b"\n(timed out)\n")
            except OSError as e:
                f.write(("(%s)\n" % e).encode())

    def copy(self, src, dst):
        """a file or a tree (symlinks kept, sockets and the like skipped), missing ones ignored"""
        try:
            if os.path.isdir(src) and not os.path.islink(src):
                shutil.copytree(src, dst, symlinks=True, ignore_dangling_symlinks=True, dirs_exist_ok=True,
                                ignore=lambda d, names: [n for n in names if not (os.path.isdir(os.path.join(d, n)) or
                                                                                  os.path.isfile(os.path.join(d, n)) or
                                                                                  os.path.islink(os.path.join(d, n)))])
            elif os.path.exists(src):
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                shutil.copy2(src, dst)
        except (OSError, shutil.Error) as e:
            self.log.write("copy %s: %s\n" % (src, e))


def state_dir(dev):
    b = os.path.basename(dev.rstrip("/"))
    return os.path.join(VAR, "run-a64" + b[len("device-a64"):])


def prefix_of(dev):
    sfx = os.path.basename(dev)[len("device-a64"):]
    if sfx and not sfx.startswith("-"):
        sfx = "-" + sfx
    return os.path.join(x86config.get("X86SIM_SCRATCH"), "a64prefix" + sfx)


CRASH = re.compile(r"no guest handler|SIGABRT \(code|fatal native fault|guest fault at pc|stack overflow|translator fatal: ")


# Apple's layout: what simctl diagnose gathers (and xcodebuild's -collect-test-diagnostics on-failure puts in a result
# bundle as simctl_diagnostics), checked against Xcode 27.2's for an iOS 27.2 device. Each file holds x86Sim's own
# counterpart of Apple's (x86Sim's device set, its runtimes, its host, its logs). Not here, nothing in x86Sim to gather:
# SharedWebCredentialsState.txt and lsaw.csstoredump (CoreSimulator asks swcd / lsd for a dump through host-side SPI;
# the runtime has no tool that writes them), dyld_cache_logs (no simulator dyld cache is built), simdiskimaged.log (no
# disk images), Simulator.log (Simulator.app's own log). DiagnosticReports: the devices' crash reports (Apple's: every
# report of the Mac's ~/Library/Logs/DiagnosticReports).

class DirSink:
    """gather()'s files into a folder (simctl diagnose --no-archive)"""
    def __init__(self, out, dg=None):
        self.out, self.dg = out, dg

    def put(self, rel, data):
        p = os.path.join(self.out, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(data)

    def file(self, rel, src):
        p = os.path.join(self.out, rel)
        try:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            shutil.copy2(src, p)
        except OSError as e:
            if self.dg:
                self.dg.log.write("copy %s: %s\n" % (src, e))


def capture(argv, left=None, env=None):
    """a command's output and errors, bounded by the time left"""
    try:
        r = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                           timeout=left() if left else None, env=env, cwd=ROOT)
        return r.stdout
    except subprocess.TimeoutExpired as e:
        return (e.stdout or b"") + b"\n(timed out)\n"
    except OSError as e:
        return ("(%s)\n" % e).encode()


def files_under(d, skip=None):
    """(path relative to d, path) of every regular file under d, sorted"""
    out = []
    for dp, dns, fns in os.walk(d):
        dns.sort()
        for n in sorted(fns):
            p = os.path.join(dp, n)
            if os.path.isfile(p) and not os.path.islink(p) and not (skip and skip(n)):
                out.append((os.path.relpath(p, d), p))
    return out


def logarchive_files(db):
    """the device's unified log as the system.logarchive simctl diagnose gathers: its logd's tracev3 stores and
    uuidtext, an Info.plist from its timesync boot records (Apple's `log show --archive` reads it):
    [(relative path, source path or bytes)]"""
    diag, uuidtext = os.path.join(db, "diagnostics"), os.path.join(db, "uuidtext")
    if not os.path.isdir(diag):
        return []
    ents = []
    for n in ("Persist", "Special", "Signpost", "HighVolume", "timesync"):
        for rel, p in files_under(os.path.join(diag, n), lambda f: f.endswith((".log", ".jsonl", ".txt"))):
            ents.append((os.path.join(n, rel), p))
    for rel, p in files_under(uuidtext) if os.path.isdir(uuidtext) else []:
        if "/" in rel:
            ents.append((rel, p))
    info_ = logarchive_info(os.path.join(diag, "timesync"))
    if info_:
        ents.append(("Info.plist", plistlib.dumps(info_)))
    return ents


def host_version():
    """system_profiler SPSoftwareDataType's text, of the machine x86Sim runs on"""
    u = os.uname()
    try:
        osr = dict(l.rstrip("\n").split("=", 1) for l in open("/etc/os-release") if "=" in l)
        name = osr.get("PRETTY_NAME", "").strip('"') or u.sysname
    except OSError:
        name = u.sysname
    up = ""
    try:
        s = int(float(open("/proc/uptime").read().split()[0]))
        up = "%d days, %d hours, %d minutes" % (s // 86400, s % 86400 // 3600, s % 3600 // 60)
    except (OSError, ValueError):
        pass
    return ("Software:\n\n    System Software Overview:\n\n      System Version: %s (%s)\n      Kernel Version: %s %s\n"
            "      Computer Name: %s\n      Time since boot: %s\n\n" % (name, u.release, u.sysname, u.release, u.nodename, up)).encode()


def launchd_sim_pid(dev):
    want = "/Volumes/SystemRoot%s/data/var/run/launchd_bootstrap.plist" % os.path.realpath(dev)
    for p in os.listdir("/proc"):
        if not p.isdigit():
            continue
        try:
            if slurp("/proc/%s/comm" % p, "r").strip() == "launchd_sim" and want.encode() in slurp("/proc/%s/cmdline" % p):
                return int(p)
        except OSError:
            pass
    return None


def host_launchd_state(dev, i):
    """launchctl print's text of the host's job running the device (Apple: user/<uid>/com.apple.CoreSimulator.
    SimDevice.<UDID>, launchd_sim's trampoline): here the Linux process running its launchd_sim"""
    pid = launchd_sim_pid(dev)
    if not pid:
        return None
    try:
        argv = [x.decode(errors="replace") for x in slurp("/proc/%d/cmdline" % pid).split(b"\0") if x]
        exe = os.readlink("/proc/%d/exe" % pid)
    except OSError:
        return None
    lines = ["user/%d/com.apple.CoreSimulator.SimDevice.%s = {" % (os.getuid(), i["udid"]), "\tstate = running", "",
             "\tprogram = %s" % exe, "\targuments = {"] + ["\t\t%s" % x for x in argv] + \
            ["\t}", "", "\tenvironment = {", "\t\tXPC_SERVICE_NAME => com.apple.CoreSimulator.SimDevice.%s" % i["udid"],
             "\t}", "", "\tdomain = user/%d" % os.getuid(), "\tpid = %d" % pid, "}", ""]
    return "\n".join(lines).encode()


def io_enumerate(dev, i):
    """simctl io enumerate's text: the device's IO ports (x86Sim: its main display, simfb's framebuffer)"""
    env = read_env(dev)
    w, h = env.get("SIMULATOR_MAINSCREEN_WIDTH"), env.get("SIMULATOR_MAINSCREEN_HEIGHT")
    if not (w and h):
        return b""
    u = str(uuid.uuid5(uuid.NAMESPACE_URL, "x86sim:display:" + i["udid"])).upper()
    return ("Port:\n    UUID: %s\n    Class: Display\n    Port Identifier: com.apple.framebuffer.display\n"
            "    Power state: On\n    Display class: 0\n    Default width: %s\n    Default height: %s\n"
            "    Default pixel format: 'BGRA'\n" % (u, w, h)).encode()


def device_plist(dev, i, st):
    """CoreSimulator's device.plist of the device (its keys, Xcode 27.2)"""
    try:
        used = datetime.datetime.fromtimestamp(os.path.getmtime(os.path.join(dev, "data")), datetime.timezone.utc)
    except OSError:
        used = datetime.datetime.now(datetime.timezone.utc)
    return plistlib.dumps({"UDID": i["udid"], "deviceType": "com.apple.CoreSimulator.SimDeviceType." + re.sub(r"[^A-Za-z0-9]+", "-", i["model"]).strip("-"),
                           "isDeleted": False, "isEphemeral": False, "lastUsedAt": used.replace(tzinfo=None, microsecond=0),
                           "name": i["name"], "runtime": "com.apple.CoreSimulator.SimRuntime.%s-%s" % (RT_NAMES.get(i["platform"], "iOS"), i["version"].replace(".", "-")),
                           "runtimePolicy": "System", "state": st})


DEVICE_SDKS = (("appletvos", "AppleTVOS", "tvos", "com.apple.platform.appletvos"),
               ("iphoneos", "iPhoneOS", "ios", "com.apple.platform.iphoneos"),
               ("watchos", "WatchOS", "watchos", "com.apple.platform.watchos"),
               ("xros", "XROS", "xros", "com.apple.platform.xros"))


def runtime_match_list():
    """simctl runtime match list -v's text: each device SDK of the Darwin SDK bundle and the runtime its builds run
    on here (the newest installed runtime of its platform)"""
    bundle = None
    for base in (os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), os.path.expanduser("~")):
        for sub in ("swiftpm/swift-sdks/darwin.artifactbundle", ".swiftpm/swift-sdks/darwin.artifactbundle"):
            if os.path.isdir(os.path.join(base, sub)):
                bundle = bundle or os.path.join(base, sub)
    rts = {}
    for d in sorted(os.listdir(os.path.join(ROOT, "runtimes"))) if os.path.isdir(os.path.join(ROOT, "runtimes")) else []:
        m = re.match(r"([a-z]+)-([0-9.]+)-([0-9A-Za-z]+)-arm64$", d)
        if m and os.path.isdir(os.path.join(ROOT, "runtimes", d, "RuntimeRoot")):
            rts.setdefault(m[1], []).append((tuple(int(x) for x in m[2].split(".")), m[2], m[3]))
    known, evals = [], []
    for canon, pdir, plat, pid in DEVICE_SDKS:
        sdks = sorted(glob.glob(os.path.join(bundle or "/nonexistent", "Developer/Platforms/%s.platform/Developer/SDKs/%s[0-9]*.sdk" % (pdir, pdir))))
        if not sdks:
            continue
        sdk = sdks[-1]
        try:
            sv = plistlib.load(open(os.path.join(sdk, "System/Library/CoreServices/SystemVersion.plist"), "rb"))
        except (OSError, ValueError, plistlib.InvalidFileException):
            sv = {}
        ver = re.search(r"([0-9.]+)\.sdk$", sdk).group(1)
        name = canon + ver
        known.append(name)
        build = sv.get("ProductBuildVersion", "")
        best = max(rts.get(plat, []), default=None)
        chosen = "%s %s (%s - %s) - com.apple.CoreSimulator.SimRuntime.%s-%s" % (
            PLATFORMS[plat], best[1], best[1], best[2], RT_NAMES[plat], best[1].replace(".", "-")) if best else "(null)"
        evals.append("%s:\n    SDK Version: %s\n    SDK Build: %s\n    SDK Directory: %s\n    Platform: %s\n"
                     "    Chosen Runtime: %s\n        User Override: (null)\n        Preferred: (null)\n"
                     "        Default: %s\n" % (name, ver, build, sdk, pid, chosen, build))
    return ("== Known SDKs ==\n%s\n\n== Preferred Build Map ==\n(None)\n\n\n== User Overrides ==\n(None)\n\n\n"
            "== Evaluation Results ==\n%s" % ("".join("    %s\n" % k for k in known), "\n".join(evals))).encode()


def gather(sink, pick, devs=None, scan=None, note=print, left=None, archive=True):
    """Apple's simctl diagnose files of the devices pick into sink (put(rel, bytes), file(rel, src))"""
    scan = scan or proc_scan()
    devs = all_devices() if devs is None else devs
    reports = []
    for d in pick:
        i = info(d)
        st = state_of(d, scan)
        who = "%s (%s)" % (describe(d), i["udid"])
        u = i["udid"] or os.path.basename(d)
        note("Gathering device info for %s" % who)
        sink.put(u + "/device.plist", device_plist(d, i, st))
        if archive:
            ents = logarchive_files(os.path.join(d, "data", "var", "db"))
            if ents:
                note("Gathering logarchive for %s" % who)
                for rel, src in ents:
                    (sink.put if isinstance(src, bytes) else sink.file)(u + "/system.logarchive/" + rel, src)
        if st == 3:
            note("Gathering launchd state for %s" % who)
            launchctl = os.path.join(ROOT, "runtimes", runtime_dir(d), "RuntimeRoot", "bin", "launchctl")
            sink.put(u + "/launchd_state.log", capture([os.path.join(ROOT, "cli/x86sim"), "--phone", d, "spawn",
                                                        "--timeout", str(int(left() if left else 120)), launchctl, "dumpstate"], left))
        note("Gathering io enumerate for %s" % who)
        sink.put(u + "/io_enumerate.log", io_enumerate(d, i))
        hl = host_launchd_state(d, i) if st == 3 else None
        if hl:
            note("Gathering host launchd state for %s" % who)
            sink.put(u + "/hostLaunchd_state.log", hl)
        note("Gathering device launchd bootstrap logs for %s" % who)
        bp = os.path.join(d, "data/var/run/launchd_bootstrap.plist")
        if os.path.isfile(bp):
            sink.file(u + "/launchd_bootstrap.plist", bp)
        note("Gathering logs for %s" % who)
        for rel, p in files_under(os.path.join(d, "data/Library/Logs")):
            sink.file(u + "/logs/" + rel, p)
        for pat in ("data/Library/Logs/DiagnosticReports/*", "data/Library/Logs/CrashReporter/*.ips"):
            reports += [r for r in glob.glob(os.path.join(d, pat)) if os.path.isfile(r)]
        if left and left() <= 1.0:
            note("TIMEOUT - Waited for all devices to finish gathering but they never did.")
            break
    sink.put("host_version.log", host_version())
    sink.put("simulator_version.log", ("Bundle 'x86Sim':\n\tpath: %s\n\tversion:%s\n\n" % (
        ROOT, capture(["git", "-C", ROOT, "describe", "--always", "--tags"]).decode(errors="replace").strip())).encode())
    fork = os.path.join(ROOT, "external/omarchy-apple-dev/linux-bin")
    if os.path.isfile(os.path.join(fork, "xcodebuild")):
        sink.put("xcode_version.log", capture([os.path.join(fork, "xcodebuild"), "-version"], left) +
                 b"\n" + capture([os.path.join(fork, "xcodebuild"), "-showsdks"], left))
    sink.put("simctl_list.log", capture([sys.executable, os.path.join(HERE, "arm64/device-a64.py"), "list"], left))
    sink.put("simctl_runtime_match_list.log", runtime_match_list())
    sink.put("simctl_runtime_list.log", capture([sys.executable, os.path.join(HERE, "arm64/device-a64.py"), "runtimes"], left))
    lg = os.path.join(VAR, "launcher.log")
    if os.path.isfile(lg):
        with open(lg, "rb") as f:   # (x86Sim's device service: its last 8 MB)
            f.seek(max(0, os.path.getsize(lg) - (8 << 20)))
            sink.put("CoreSimulator.log", f.read())
    # Apple's device_set.plist: the default devices, the pairs, its version
    sink.put("device_set.plist", plistlib.dumps({
        "DefaultDevices": {"version": 0},
        "DevicePairs": {pid: {"active": bool(p.get("active")), "companion": p.get("companion", ""), "gizmo": p.get("gizmo", "")}
                        for pid, p in load_pairs().items()},
        "Version": 0}))
    if reports:
        note("Gathering %d crash reports..." % len(reports))
    for r in reports:
        sink.file("DiagnosticReports/" + os.path.basename(r), r)


def logarchive_info(timesync):
    """A .logarchive's Info.plist (Apple's keys) from a device's timesync files: its newest boot's UUID, the oldest
    and newest time references (continuous and wall time)"""
    boots = {}
    for f in sorted(os.listdir(timesync)) if os.path.isdir(timesync) else []:
        b = open(os.path.join(timesync, f), "rb").read()
        i, cur = 0, None
        while i + 4 <= len(b):
            if struct.unpack_from("<H", b, i)[0] == 0xBBB0:   # a boot record: its UUID, timebase, wall time
                hs = struct.unpack_from("<H", b, i + 2)[0]
                cur = str(uuid.UUID(bytes=b[i + 8:i + 24])).upper()
                boots.setdefault(cur, []).append((0, struct.unpack_from("<q", b, i + 32)[0]))
                i += hs or 48
            elif b[i:i + 4] == b"Ts \x00":   # a time sample: continuous and wall time
                if cur:
                    boots[cur].append(struct.unpack_from("<Qq", b, i + 8))
                i += 32
            else:
                i += 1
    if not boots:
        return None
    u, ts = max(boots.items(), key=lambda kv: max(w for _, w in kv[1]))
    ts = sorted(ts, key=lambda x: x[1])

    def ref(t):
        return {"ContinuousTime": t[0], "UUID": u, "WallTime": t[1]}
    d = {"ArchiveIdentifier": str(uuid.uuid4()).upper(), "EndTimeRef": ref(ts[-1]), "OSArchiveVersion": 6,
         "OSLoggingSupportProject": "libtrace-1966.40.15.0.2", "OSLoggingSupportVersion": 1966.4,
         "SourceIdentifier": str(uuid.uuid4()).upper()}
    for k in ("HighVolume", "Live", "Persist", "Signpost", "Special"):
        d[k + "Metadata"] = {"OldestTimeRef": ref(ts[0])}
        if k != "Live":
            d[k + "SizeLimit"] = 2 ** 63 - 1
    d["SpecialMetadata"]["TTL"] = {}
    return d



def diagnose(a):
    opts = {"timeout": 300.0, "output": None, "archive": True, "all": False, "data": False, "udids": []}
    for x in a:
        if re.fullmatch(r"-[bX]+", x):
            if "X" in x:
                opts["timeout"] = None
        elif x.startswith("--timeout="):
            if opts["timeout"] is not None:
                opts["timeout"] = float(x.split("=", 1)[1])
        elif x.startswith("--output="):
            opts["output"] = os.path.abspath(os.path.expanduser(x.split("=", 1)[1]))
        elif x == "--no-archive":
            opts["archive"] = False
        elif x in ("--all-logs", "-l"):
            opts["all"] = True
        elif x in ("--data-containers", "--data-container"):
            opts["data"] = True
        elif x.startswith("--udid="):
            opts["udids"].append(x.split("=", 1)[1])
        else:
            die(DIAG_USAGE, 2)
    print(NOTICE)
    if sys.stdin.isatty():
        print("Press ENTER to continue", flush=True)
        try:
            input()
        except (EOFError, KeyboardInterrupt):
            sys.exit(1)
    stamp = time.strftime("%Y_%m_%d__%H-%M-%S%z")
    out = opts["output"] or os.path.join(os.environ.get("XDG_CACHE_HOME") or os.path.expanduser("~/.cache"),
                                         "x86sim/diagnose", "simctl_diagnose_" + stamp)
    os.makedirs(out, exist_ok=True)
    dg = Diag(out, None if opts["timeout"] is None else time.monotonic() + opts["timeout"])
    dg.note("Writing to %s" % out)
    scan = proc_scan()
    devs = all_devices()
    booted = [d for d in devs if state_of(d, scan) == 3]
    if opts["all"] or (not opts["udids"] and not booted):
        pick = devs
    elif opts["udids"]:
        pick = []
        for u in opts["udids"]:
            d = find_device(u)
            if not d:
                die("Invalid device: %s" % u, 148)
            pick.append(d)
    else:
        pick = booted
    x = os.path.join(ROOT, "cli/x86sim")
    dg.note("Getting x86Sim component versions...")
    dg.run(os.path.join(out, "x86sim_version.log"), ["sh", "-c", "git -C \"$0\" describe --always --dirty --tags; "
                                                     "git -C \"$0\" log -1 --format='%H %ci %s'; git -C \"$0\" submodule status", ROOT])
    dg.note("Collecting x86Sim host logs...")
    aot = os.path.join(ROOT, "tools/launcher/target/release/x86sim-aot")
    if os.path.exists(aot):
        dg.run(os.path.join(out, "host_check.log"), [aot, "check", "--no-aot"])
    for p in glob.glob(os.path.join(VAR, "*.log")):
        dg.copy(p, os.path.join(out, "host_logs", os.path.basename(p)))
    dg.note("Collecting device information (this may take some time)...")
    if dg.deadline is not None:
        dg.note("This operation will time-out after %d seconds." % opts["timeout"])
    gather(DirSink(out, dg), pick, devs=devs, scan=scan, note=dg.note, left=dg.left)
    # x86Sim's own: what a bug report on x86Sim needs besides Apple's files (each device's x86Sim settings, its other
    # logs, the boot's state folder, the translator's crash logs, processes, apps)
    for d in pick:
        i = info(d)
        st = state_of(d, scan)
        u = os.path.join(out, i["udid"] or os.path.basename(d))
        for n in ("sim.env", "features.json", "translator.conf", "launcher.json", "capabilities.plist", "gpu", "runtime", "model", "name"):
            dg.copy(os.path.join(d, n), os.path.join(u, n))
        dg.copy(os.path.join(prefix_of(d), "private/var/tmp/com.apple.CoreSimulator.SimDevice.%s/launchd.log" % i["udid"]),
                os.path.join(u, "launchd.log"))
        dg.copy(os.path.join(d, "data/var/log"), os.path.join(u, "var_log"))
        dg.copy(state_dir(d), os.path.join(u, "state"))
        # the translator's process logs that record a crash (this boot's and the last one's)
        for sub in ("private/var/tmp/x86sim-a64", "private/var/tmp/x86sim-a64.prev"):
            for p in glob.glob(os.path.join(prefix_of(d), sub, "*.log")):
                try:
                    if os.path.getsize(p) < 64 << 20 and CRASH.search(open(p, errors="replace").read()):
                        dg.copy(p, os.path.join(u, "translator", os.path.basename(sub), os.path.basename(p)))
                except OSError:
                    pass
        if st == 3:
            dg.note("Gathering process list for %s (%s)" % (describe(d), i["udid"]))
            dg.run(os.path.join(u, "processes.log"), [x, "--phone", d, "ps"])
            dg.run(os.path.join(u, "listapps.json"), [x, "listapps", d, "--json"])
        if opts["data"] and st == 3:
            dg.note("Gathering data container for %s (%s)" % (describe(d), i["udid"]))
            dg.run(os.path.join(u, "data.copy.log"), ["cp", "-a", "--reflink=auto", os.path.join(d, "data"), os.path.join(u, "data")])
        if dg.deadline is not None and time.monotonic() > dg.deadline:
            dg.note("TIMEOUT - Waited %d seconds for all devices to finish gathering but they never did." % opts["timeout"])
            break
    dg.log.close()
    if not opts["archive"]:
        print("Successfully wrote files to '%s'" % out)
        return
    print("Compressing Archive...", flush=True)
    arc = out.rstrip("/") + ".tar.gz"
    try:
        with tarfile.open(arc, "w:gz") as t:
            t.add(out, arcname=os.path.basename(out.rstrip("/")))
    except OSError as e:
        die("Error creating archive at '%s'. Files are still in %s (%s)" % (arc, out, e))
    shutil.rmtree(out, ignore_errors=True)
    print("Successfully wrote simctl diagnose archive to '%s'" % arc)


# ---- darwinup ----

SIMPLATFORMS = {"iphonesimulator": ("ios", "iPhoneSimulator"), "appletvsimulator": ("tvos", "AppleTVSimulator"),
                "watchsimulator": ("watchos", "WatchSimulator"), "xrsimulator": ("xros", "XRSimulator")}


def darwinup(a):
    """simctl darwinup: hands Apple's internal root installer (/usr/bin/darwinup, on Apple-internal Macs only) a runtime
    root. -n prints those arguments as Apple's does; anything else answers that there is no darwinup (Apple's simctl
    crashes without it: exit 139)."""
    flags = ""
    while a and re.fullmatch(r"-[fnsv]+", a[0]):
        flags += a.pop(0)[1:]
    if len(a) < 2 or a[1] not in ("install", "list", "uninstall"):
        die("Invoke darwinup to install a root for the specified simulator runtime.\n"
            "Usage: x86sim darwinup [-fnsv] <platform> <command> [<archive> ...]", 2)
    plat, cmd, roots = a[0], a[1], a[2:]
    if plat in SIMPLATFORMS:
        p, sdk = SIMPLATFORMS[plat]
        if "s" in flags:
            root = os.path.join(ROOT, "sdks", sdk + ".sdk")
        else:
            da = device_a64()
            rts = da.runtimes(p)
            # the newest general build (not one limited to some models), the default one first
            rts = [r for r in rts if r[2] == da.DEFAULT_RT] or [r for r in rts if not da.restricted_to(r[2])] or rts
            root = os.path.join(ROOT, "runtimes", rts[-1][2], "RuntimeRoot") if rts else None
    elif os.path.isdir(plat) and "s" not in flags:
        root = os.path.join(plat, "RuntimeRoot") if os.path.isdir(os.path.join(plat, "RuntimeRoot")) else plat
    else:
        root = None
    if not root or not os.path.isdir(root):
        print("Unable to find rootPaths for platform: %s" % plat, file=sys.stderr)
        sim_error("NSPOSIXErrorDomain", 2, ["The operation couldn’t be completed. Could not find the SDK root for that platform",
                                            "Could not find the SDK root for that platform"])
    args = ["-d" + ("v" if "v" in flags or "n" in flags else "")] + (["-f"] if "f" in flags else []) + ["-p", root, cmd] + roots
    if "n" in flags:
        print("Would have run darwinup with arguments: %s" % " ".join(args))
        return
    die("x86sim darwinup: there is no darwinup on this computer (Apple's root installer ships only inside Apple). "
        "A runtime's files are in %s" % root)


CMDS = {"getenv": getenv, "logverbose": logverbose, "_logverbose1": logverbose1, "upgrade": upgrade, "monitor": monitor,
        "diagnose": diagnose, "darwinup": darwinup}

if __name__ == "__main__":
    if len(sys.argv) < 2 or sys.argv[1] not in CMDS:
        die(__doc__, 2)
    signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    CMDS[sys.argv[1]](sys.argv[2:])
