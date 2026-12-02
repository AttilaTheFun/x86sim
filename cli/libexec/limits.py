#!/usr/bin/env python3
"""x86Sim: host resource limits for booting devices (docs/LIMITS.md).

Host-wide limits (x86sim.env, ~/.config/x86sim/limits.env, or the environment; cli/lib/config.sh reads them):
  X86SIM_MAX_DEVICES     devices running at once, from every entry point and every checkout (0 = no limit)
  X86SIM_COUNT_WATCHES   1: a running Apple Watch counts toward X86SIM_MAX_DEVICES (0: watches are free)
  X86SIM_MIN_FREE_MEM    a boot starts only while MemAvailable is at least this (e.g. 5G; 0 = off)
  X86SIM_MAX_LOAD        a boot starts only while the 1-minute load average is below this: "2x" = 2 x nproc, or a
                         plain number (0 = off)
  X86SIM_TOTAL_MEM_MAX   memory for all devices together: MemoryMax of x86sim.slice, the parent of every device's
                         systemd scope (cli/libexec/limited.sh; empty = none)
  X86SIM_DEVICE_SWAP     auto | on | off: may devices swap (auto: only when every active swap is zram; limited.sh)
Per device (its launcher.json, the environment, else the host-wide value of the same name; limited.sh applies them):
  X86SIM_MEM_MAX (mem_max), X86SIM_CPU_QUOTA (cpu_quota, e.g. 400%), X86SIM_CPU_WEIGHT (cpu_weight),
  X86SIM_IO_MAX (io_max), X86SIM_IO_IOPS (io_iops)

Commands:
  gate DEVICE [--owner PID] [--ttl S] [--wait S] [--json]
      may DEVICE boot now? Under a host-wide lock: count the running devices and the boots already let through
      (claims), check memory and load, and claim a slot for DEVICE (owned by PID, default the parent process; --ttl:
      the claim also ends S seconds after it was made). Exit 0: go; 3: a limit is reached (the reason on stderr, or
      in the JSON); with --wait, try again every 2 s for up to S seconds first.
  check [DEVICE] [--json]   as gate, but claims nothing
  status [--json]           the limits and what is in use
  set KEY=VALUE...          host-wide settings in ~/.config/x86sim/limits.env (VALUE empty: remove it)
  device DEVICE [FIELD=VALUE...] [--json]
                            a device's own caps (launcher.json: mem_max cpu_quota cpu_weight io_max io_iops;
                            empty: the host-wide default)
  device-env DEVICE         `export K=V` lines for the per-device limits in DEVICE's launcher.json that the
                            environment does not set (boot-a64.sh evaluates them before reading the config)

State: <run dir>/x86sim-limits/{lock,claims.json} (the user's runtime dir: shared by every checkout and worktree).
A device counts while its darlingserver runs (X86SIM_DEVICE in its environment) or while a boot that passed the
gate is still starting (its claim: the owner process lives, and --ttl has not run out). Two boots that race for the
last slot take the lock in turn: the second sees the first's claim.
"""
import fcntl
import json
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "lib"))
import x86config  # noqa: E402

GLOBAL_KEYS = ("X86SIM_MAX_DEVICES", "X86SIM_COUNT_WATCHES", "X86SIM_MIN_FREE_MEM", "X86SIM_MAX_LOAD",
               "X86SIM_TOTAL_MEM_MAX", "X86SIM_DEVICE_SWAP")
# launcher.json field -> variable (limited.sh / boot-a64.sh)
DEVICE_KEYS = (("mem_max", "X86SIM_MEM_MAX"), ("cpu_quota", "X86SIM_CPU_QUOTA"), ("cpu_weight", "X86SIM_CPU_WEIGHT"),
               ("io_max", "X86SIM_IO_MAX"), ("io_iops", "X86SIM_IO_IOPS"))
DEFAULTS = {"X86SIM_MAX_DEVICES": "0", "X86SIM_COUNT_WATCHES": "1", "X86SIM_MIN_FREE_MEM": "3G",
            "X86SIM_MAX_LOAD": "2x", "X86SIM_TOTAL_MEM_MAX": "", "X86SIM_DEVICE_SWAP": "auto",
            "X86SIM_MEM_MAX": "12G", "X86SIM_CPU_QUOTA": "", "X86SIM_CPU_WEIGHT": "40", "X86SIM_IO_MAX": "40M",
            "X86SIM_IO_IOPS": "4000"}
EXIT_LIMIT = 3


def size_mb(v):
    """'5G' / '512M' / '5120' (MB) / '' -> MB (0 = off); None if unreadable"""
    v = str(v).strip().upper().rstrip("B")
    if v in ("", "0", "OFF", "NONE", "INFINITY"):
        return 0.0
    mul = {"K": 1 / 1024, "M": 1, "G": 1024, "T": 1024 * 1024}
    try:
        if v[-1] in mul:
            return float(v[:-1]) * mul[v[-1]]
        return float(v)
    except (ValueError, IndexError):
        return None


def load_max(v, ncpu):
    """'2x' -> 2 * ncpu; '24' -> 24; '0' / '' -> 0 (off); None if unreadable"""
    v = str(v).strip().lower()
    if v in ("", "0", "off"):
        return 0.0
    try:
        return float(v[:-1]) * ncpu if v.endswith("x") else float(v)
    except ValueError:
        return None


def limits():
    """the host-wide limits in effect (environment > x86sim.env > ~/.config/x86sim/limits.env > defaults)"""
    cfg = x86config.load()
    out = {k: (cfg.get(k) if cfg.get(k) is not None else DEFAULTS[k]) for k in GLOBAL_KEYS}
    ncpu = os.cpu_count() or 1
    try:
        maxd = int(out["X86SIM_MAX_DEVICES"] or 0)
    except ValueError:
        maxd = 0
    return {
        "max_devices": max(maxd, 0),
        "count_watches": out["X86SIM_COUNT_WATCHES"] not in ("0", "no", "false", "off"),
        "min_free_mb": size_mb(out["X86SIM_MIN_FREE_MEM"]) or 0.0,
        "max_load": load_max(out["X86SIM_MAX_LOAD"], ncpu) or 0.0,
        "total_mem_max": out["X86SIM_TOTAL_MEM_MAX"] or "",
        "raw": out,
        "nproc": ncpu,
    }


# ---- what runs ----

def state_dir():
    d = os.environ.get("X86SIM_LIMITS_DIR") or os.path.join(x86config.run_dir(), "x86sim-limits")
    os.makedirs(d, mode=0o700, exist_ok=True)
    return d


def proc_start(pid):
    """start time of pid (clock ticks since boot), None when it is gone (or a zombie)"""
    try:
        with open("/proc/%d/stat" % pid) as f:
            rest = f.read().rsplit(")", 1)[1].split()
    except (OSError, IndexError, ValueError):
        return None
    if rest[0] in ("Z", "X"):
        return None
    return int(rest[19])


def _environ(pid, proc="/proc"):
    try:
        with open(os.path.join(proc, str(pid), "environ"), "rb") as f:
            raw = f.read()
    except OSError:
        return {}
    return dict(kv.split("=", 1) for kv in raw.decode("utf-8", "replace").split("\0") if "=" in kv)


def is_watch(device):
    try:
        with open(os.path.join(device, "runtime")) as f:
            return f.read().strip().startswith("watchos-")
    except OSError:
        return False


def running_devices(proc="/proc"):
    """{real device path: darlingserver pid} of every running device on this host (any checkout).

    A device runs when its darlingserver hosts the runtime's launchd_sim, the rule the hub uses: a darlingserver
    that only names a device in its environment (an AOT builder's or another private prefix started from a device's
    shell inherits X86SIM_DEVICE) is not a phone. A phone still booting, before launchd_sim, is counted by its claim."""
    out = {}
    if os.environ.get("X86SIM_LIMITS_SCAN", "1") == "0":   # tests: claims only
        return out
    comm, children = {}, {}
    for e in os.listdir(proc):
        if not e.isdigit():
            continue
        try:
            with open(os.path.join(proc, e, "comm")) as f:
                c = f.read().strip()
            with open(os.path.join(proc, e, "stat")) as f:
                ppid = int(f.read().rsplit(")", 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            continue
        comm[int(e)] = c
        children.setdefault(ppid, []).append(int(e))

    def hosts_phone(pid):
        work = list(children.get(pid, ()))
        while work:
            p = work.pop()
            if comm.get(p) == "launchd_sim":
                return True
            work.extend(children.get(p, ()))
        return False

    for pid, c in comm.items():
        if c != "darlingserver":
            continue
        dev = _environ(pid, proc).get("X86SIM_DEVICE")
        if dev and hosts_phone(pid):
            out[os.path.realpath(dev)] = pid
    return out


def _read_claims(d):
    try:
        with open(os.path.join(d, "claims.json")) as f:
            c = json.load(f)
        return c if isinstance(c, dict) else {}
    except (OSError, ValueError):
        return {}


def _write_claims(d, claims):
    p = os.path.join(d, "claims.json")
    with open(p + ".tmp", "w") as f:
        json.dump(claims, f, indent=1)
    os.replace(p + ".tmp", p)


def claim_valid(c, now=None):
    now = time.time() if now is None else now
    if c.get("ttl") and now - c.get("t", 0) > c["ttl"]:
        return False
    s = proc_start(int(c.get("pid", 0)))
    return s is not None and s == c.get("start")


class Lock:
    """the host-wide limits lock (flock, exclusive): held while a gate reads, decides and claims"""

    def __init__(self, d):
        self.f = open(os.path.join(d, "lock"), "a")

    def __enter__(self):
        fcntl.flock(self.f, fcntl.LOCK_EX)
        return self

    def __exit__(self, *a):
        fcntl.flock(self.f, fcntl.LOCK_UN)
        self.f.close()


def usage(lim, d, claims):
    """devices counted now: running ones and live claims (each device once)"""
    run = running_devices()
    live = {k: v for k, v in claims.items() if claim_valid(v)}
    devs = set(run) | set(live)
    counted = sorted(x for x in devs if lim["count_watches"] or not is_watch(x))
    return run, live, counted


def mem_available_mb():
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                if line.startswith("MemAvailable:"):
                    return int(line.split()[1]) / 1024.0
    except OSError:
        pass
    return 0.0


def load1():
    if os.environ.get("X86SIM_LIMITS_LOAD"):   # tests
        return float(os.environ["X86SIM_LIMITS_LOAD"])
    return os.getloadavg()[0]


def reasons_for(lim, device, counted):
    """why `device` may not boot now ([] = it may)"""
    why = []
    others = [x for x in counted if x != device]
    if lim["max_devices"] and (lim["count_watches"] or not is_watch(device)) and len(others) >= lim["max_devices"]:
        why.append("%d of %d devices running (X86SIM_MAX_DEVICES): %s" % (
            len(others), lim["max_devices"], ", ".join(os.path.basename(x).replace("device-a64-", "") for x in others)))
    if lim["min_free_mb"]:
        avail = float(os.environ.get("X86SIM_LIMITS_MEMAVAIL_MB") or mem_available_mb())   # (tests)
        if avail < lim["min_free_mb"]:
            why.append("%.1f GB of memory available, a boot needs %.1f GB free (X86SIM_MIN_FREE_MEM)" % (
                avail / 1024, lim["min_free_mb"] / 1024))
    if lim["max_load"]:
        l1 = load1()
        if l1 >= lim["max_load"]:
            why.append("load %.1f, a boot needs it under %.1f (X86SIM_MAX_LOAD=%s, %d CPUs)" % (
                l1, lim["max_load"], lim["raw"]["X86SIM_MAX_LOAD"], lim["nproc"]))
    return why


def try_gate(device, owner, ttl, claim=True):
    """one attempt: (ok, reasons). With `claim`, a slot is claimed for `device` when ok."""
    if os.environ.get("X86SIM_LIMITS") == "0":   # no limits (the only way past them)
        return True, []
    lim = limits()
    d = state_dir()
    with Lock(d):
        claims = _read_claims(d)
        run, live, counted = usage(lim, d, claims)
        # this device already runs or was let through (the launcher's gate before its boot-a64.sh, a restart): it
        # holds its slot; the boot takes the claim over
        held = device in run or device in live
        why = [] if held else reasons_for(lim, device, counted)
        if claim:
            claims = live   # drop ended claims
            if not why:
                s = proc_start(owner)
                if s is not None:
                    claims[device] = {"pid": owner, "start": s, "t": time.time(), "ttl": ttl or 0}
            _write_claims(d, claims)
        return not why, why


def gate(device, owner, ttl, wait_s, claim=True, say=None):
    t0 = time.monotonic()
    last = None
    while True:
        ok, why = try_gate(device, owner, ttl, claim)
        if ok or time.monotonic() - t0 >= wait_s:
            return ok, why
        if say and why != last:
            say("x86sim: waiting to boot %s: %s" % (os.path.basename(device), "; ".join(why)))
        last = why
        time.sleep(min(2.0, max(0.1, wait_s - (time.monotonic() - t0))))


def release(device, owner=None):
    """drop the claim of `device` (a boot that gave up before its container started)"""
    d = state_dir()
    with Lock(d):
        claims = _read_claims(d)
        c = claims.get(device)
        if c and (owner is None or c.get("pid") == owner):
            del claims[device]
            _write_claims(d, claims)


def slice_status():
    import subprocess
    try:
        r = subprocess.run(["systemctl", "--user", "show", "x86sim.slice", "-p", "MemoryCurrent", "-p", "MemoryMax"],
                           capture_output=True, text=True, timeout=5)
    except (OSError, subprocess.SubprocessError):
        return {}
    kv = dict(line.split("=", 1) for line in r.stdout.splitlines() if "=" in line)
    num = lambda v: int(v) if v.isdigit() else None   # noqa: E731
    return {"memory_current": num(kv.get("MemoryCurrent", "")), "memory_max": num(kv.get("MemoryMax", ""))}


def swaps():
    """active swap devices from /proc/swaps: [(name, is_zram)]"""
    try:
        lines = open("/proc/swaps").read().splitlines()[1:]
    except OSError:
        return []
    return [(l.split()[0], l.split()[0].startswith("/dev/zram")) for l in lines if l.split()]


def device_swap(setting):
    """(devices may swap, why) for X86SIM_DEVICE_SWAP auto|on|off (limited.sh decides the same way)"""
    v = (setting or "auto").strip().lower()
    if v in ("on", "yes", "1", "true"):
        return True, "on"
    if v in ("off", "no", "0", "false"):
        return False, "off"
    sw = swaps()
    if not sw:
        return False, "auto: no swap"
    disk = [n for n, z in sw if not z]
    if disk:
        return False, "auto: disk swap %s active (zram only lets devices swap)" % ", ".join(disk)
    return True, "auto: zram only"


def status():
    lim = limits()
    d = state_dir()
    with Lock(d):
        run, live, counted = usage(lim, d, _read_claims(d))
    name = lambda x: os.path.basename(x).replace("device-a64-", "")   # noqa: E731
    return {
        "limits": {
            "max_devices": lim["max_devices"], "count_watches": lim["count_watches"],
            "min_free_mb": round(lim["min_free_mb"]), "max_load": round(lim["max_load"], 1),
            "total_mem_max": lim["total_mem_max"],
            "device_swap": device_swap(lim["raw"].get("X86SIM_DEVICE_SWAP"))[0],
            "device_swap_why": device_swap(lim["raw"].get("X86SIM_DEVICE_SWAP"))[1],
            "settings": lim["raw"],
        },
        "usage": {
            "devices": len(counted),
            "running": sorted(name(x) for x in run),
            "starting": sorted(name(x) for x in live if x not in run),
            "watches": sorted(name(x) for x in set(run) | set(live) if is_watch(x)),
            "mem_available_mb": round(float(os.environ.get("X86SIM_LIMITS_MEMAVAIL_MB") or mem_available_mb())),
            "load1": round(load1(), 2),
            "nproc": lim["nproc"],
            "slice": slice_status(),
        },
        "can_boot": not reasons_for(lim, "", counted),
        "reasons": reasons_for(lim, "", counted),
    }


def device_env(device):
    """export lines for the per-device limits in launcher.json the environment does not set"""
    try:
        with open(os.path.join(device, "launcher.json")) as f:
            s = json.load(f)
    except (OSError, ValueError):
        s = {}
    out = []
    for field, var in DEVICE_KEYS:
        v = str(s.get(field) or "").strip()
        if v and var not in os.environ and all(c.isalnum() or c in "%.-_" for c in v):
            out.append("export %s=%s" % (var, v))
    return out


SETTABLE = GLOBAL_KEYS + ("X86SIM_MEM_MAX", "X86SIM_CPU_QUOTA", "X86SIM_CPU_WEIGHT", "X86SIM_IO_MAX", "X86SIM_IO_IOPS")


def valid_value(v):
    """safe in a sourced sh file and in a systemd property (as limits.rs valid_value)"""
    return len(v) <= 32 and all(c.isalnum() and c.isascii() or c in "%.-_" for c in v)


def config_path():
    return os.environ.get("X86SIM_LIMITS_CONFIG") or os.path.join(
        os.environ.get("XDG_CONFIG_HOME") or os.path.join(os.path.expanduser("~"), ".config"), "x86sim", "limits.env")


def set_config(changes):
    """KEY -> value ("" removes it) in limits.env; other lines stay"""
    for k, v in changes.items():
        if k not in SETTABLE:
            raise SystemExit("x86sim limits: %s is not a limits setting (%s)" % (k, ", ".join(SETTABLE)))
        if not valid_value(v):
            raise SystemExit("x86sim limits: %s=%r is not a size, number or percentage" % (k, v))
    p = config_path()
    try:
        with open(p) as f:
            lines = f.read().splitlines()
    except OSError:
        lines = []
    lines = [ln for ln in lines if ln.split("=", 1)[0].strip() not in changes] or \
        ["# x86Sim host-wide resource limits (docs/LIMITS.md); x86sim.env and the environment override them"]
    lines += ["%s=%s" % (k, v) for k, v in changes.items() if v]
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p + ".tmp", "w") as f:
        f.write("\n".join(lines) + "\n")
    os.replace(p + ".tmp", p)
    return p


def device_settings(device, changes):
    """a device's own caps in its launcher.json (field -> value, "" = the host-wide default); returns them all"""
    p = os.path.join(device, "launcher.json")
    try:
        with open(p) as f:
            s = json.load(f)
    except (OSError, ValueError):
        s = {}
    fields = [f for f, _ in DEVICE_KEYS]
    for k, v in changes.items():
        if k not in fields:
            raise SystemExit("x86sim limits device: %s is not a device limit (%s)" % (k, ", ".join(fields)))
        if not valid_value(v):
            raise SystemExit("x86sim limits device: %s=%r is not a size, number or percentage" % (k, v))
        s[k] = v
    if changes:
        if not os.path.isdir(device):
            raise SystemExit("x86sim limits device: no device %s" % device)
        with open(p + ".tmp", "w") as f:
            json.dump(s, f, indent=2)
        os.replace(p + ".tmp", p)
    return {f: s.get(f, "") for f in fields}


def device_of(arg):
    """a device dir, folder name (device-a64-x) or name (x) -> its real path"""
    if os.path.sep not in arg:
        arg = os.path.join(x86config.ROOT, "var", arg if arg.startswith("device-a64") else "device-a64-" + arg)
    return os.path.realpath(arg)


def main(argv):
    import argparse
    ap = argparse.ArgumentParser(prog="limits.py")
    sub = ap.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("gate")
    g.add_argument("device")
    g.add_argument("--owner", type=int, default=os.getppid())
    g.add_argument("--ttl", type=float, default=0)
    g.add_argument("--wait", type=float, default=0)
    g.add_argument("--json", action="store_true")
    c = sub.add_parser("check")
    c.add_argument("device", nargs="?", default="")
    c.add_argument("--json", action="store_true")
    r = sub.add_parser("release")
    r.add_argument("device")
    r.add_argument("--owner", type=int)
    s = sub.add_parser("status")
    s.add_argument("--json", action="store_true")
    e = sub.add_parser("device-env")
    e.add_argument("device")
    st_ = sub.add_parser("set")
    st_.add_argument("pairs", nargs="+", metavar="KEY=VALUE")
    dv = sub.add_parser("device")
    dv.add_argument("device")
    dv.add_argument("pairs", nargs="*", metavar="FIELD=VALUE")
    dv.add_argument("--json", action="store_true")
    a = ap.parse_args(argv)
    if a.cmd in ("set", "device"):
        ch = {}
        for kv in a.pairs:
            if "=" not in kv:
                raise SystemExit("x86sim limits: %s: KEY=VALUE expected" % kv)
            k, v = kv.split("=", 1)
            ch[k.strip()] = v.strip()
        if a.cmd == "set":
            print("x86sim limits: %s" % set_config(ch))
            return 0
        d = device_of(a.device)
        out = device_settings(d, ch)
        if a.json:
            print(json.dumps({"device": os.path.basename(d), "limits": out}))
        else:
            for k, v in out.items():
                print("%-10s %s" % (k, v or "(host default)"))
            if ch:
                print("applies at the device's next start")
        return 0
    if a.cmd in ("gate", "check"):
        dev = device_of(a.device) if a.device else ""
        say = (lambda m: print(m, file=sys.stderr, flush=True)) if not a.json else None
        if a.cmd == "gate":
            ok, why = gate(dev, a.owner, a.ttl, a.wait, True, say)
        else:
            ok, why = gate(dev, 0, 0, 0, False)
        if a.json:
            print(json.dumps({"ok": ok, "reasons": why}))
        elif not ok:
            print("x86sim: not booting %s: %s" % (os.path.basename(dev) or "a device", "; ".join(why)), file=sys.stderr)
        return 0 if ok else EXIT_LIMIT
    if a.cmd == "release":
        release(device_of(a.device), a.owner)
        return 0
    if a.cmd == "device-env":
        for line in device_env(device_of(a.device)):
            print(line)
        return 0
    st = status()
    if a.json:
        print(json.dumps(st, indent=1))
        return 0
    L, U = st["limits"], st["usage"]
    print("devices    %d running%s / %s%s" % (U["devices"], " (%s starting)" % ", ".join(U["starting"]) if U["starting"] else "",
                                             L["max_devices"] or "no limit", "" if L["count_watches"] else " (watches not counted)"))
    if U["running"]:
        print("           %s" % ", ".join(U["running"]))
    print("memory     %.1f GB available / boot needs %s" % (U["mem_available_mb"] / 1024, "%.1f GB" % (L["min_free_mb"] / 1024) if L["min_free_mb"] else "no floor"))
    print("load       %.1f / boot needs under %s (%d CPUs)" % (U["load1"], L["max_load"] or "no limit", U["nproc"]))
    sl = U["slice"]
    cur = "%.1f GB" % (sl["memory_current"] / 2**30) if sl.get("memory_current") else "-"
    print("all devs   %s used / %s (x86sim.slice)" % (cur, L["total_mem_max"] or "no cap"))
    print("swap       devices %s (X86SIM_DEVICE_SWAP %s)" % ("may swap" if L.get("device_swap") else "do not swap", L.get("device_swap_why", "")))
    print("boot now   %s" % ("yes" if st["can_boot"] else "no: " + "; ".join(st["reasons"])))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
