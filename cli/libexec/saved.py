#!/usr/bin/env python3
"""x86Sim: saved device states (x86sim saved; MCP sim_saved; pool up --from; x86sim test --from-saved).

    saved save PHONE NAME [--replace]    keep PHONE's state (off) under NAME: var/saved/<name>/ (a reflink copy: no
                                         space until one of them changes, on btrfs / XFS)
    saved list [--sizes] [--json]        the saved states: model, OS, from which device, when (--sizes, --json: size)
    saved delete NAME
    saved restore NAME NEWPHONE [--replace]
                                         a new device NEWPHONE made from it (its own paths and UDID, as clone);
                                         --replace: NEWPHONE exists and is off: it is deleted first (back to the state)
    saved test NAME [x86sim test args...]
                                         x86sim test on a fresh device made from NAME: made, booted, the tests run,
                                         then stopped and deleted (kept with --keep-device); exit = the tests' exit

A saved state is a device folder taken while the device is off, with its apps, data and settings (the same copy that
x86sim clone makes, kept apart from the devices). One saved after the device reached its home screen boots its copies
without the first boot's work. Disk: on a file system without reflinks every save and restore is a full copy (the
size `saved list` shows).
"""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "lib"))
import x86config  # noqa: E402

ROOT = x86config.ROOT
X86SIM = os.path.join(ROOT, "cli/x86sim")
VAR = os.path.realpath(os.path.join(ROOT, "var"))
SAVED = os.path.join(VAR, "saved")


def die(msg, code=1):
    print("x86sim saved: " + msg, file=sys.stderr)
    sys.exit(code)


def slug(name):
    s = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")[:24].strip("-")
    if not s:
        die("give it a name (letters or digits)", 2)
    return s


def devctl():
    """devctl.py as a module (running(), Lifecycle, regenerate()); it reads X86SIM_DEVICE at import, harmless here"""
    import importlib.util
    spec = importlib.util.spec_from_file_location("devctl", os.path.join(HERE, "devctl.py"))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def device_dir(key):
    """a device's folder by name, folder name or path (pickdevice.sh's rules), or None"""
    if "/" in key:
        p = os.path.realpath(key)
        return p if os.path.isfile(os.path.join(p, "runtime")) else None
    for d in sorted(os.listdir(VAR)):
        p = os.path.join(VAR, d)
        if not d.startswith("device-a64") or not os.path.isfile(os.path.join(p, "runtime")):
            continue
        try:
            name = open(os.path.join(p, "name")).read().strip()
        except OSError:
            name = ""
        if key in (d, d[len("device-a64-"):]) or key.lower() == name.lower():
            return p
    return None


def read(path, default=""):
    try:
        return open(path).read().strip()
    except OSError:
        return default


def model_of(dev):
    return read(os.path.join(dev, "model"))


def size_mb(path):
    r = subprocess.run(["du", "-sm", "--apparent-size", path], capture_output=True, text=True, timeout=120)
    try:
        return int(r.stdout.split()[0])
    except (ValueError, IndexError):
        return None


def clean_copy(d):
    """what must not travel with a copy: logs, run state, sockets, locks (as clone)"""
    for x in ("data/var/log", "data/var/run", "data/tmp"):
        shutil.rmtree(os.path.join(d, x), ignore_errors=True)
        os.makedirs(os.path.join(d, x), exist_ok=True)
    for x in ("data/simhid.sock", "data/framebuffer.bgra", "launcher.json.lock", ".lifecycle.lock"):
        try:
            os.unlink(os.path.join(d, x))
        except OSError:
            pass


def copy(src, dst):
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    try:
        os.mkdir(dst)
    except FileExistsError:
        die("%s exists" % dst)
    r = subprocess.run(["cp", "-a", "--reflink=auto", src + "/.", dst])
    if r.returncode != 0:
        shutil.rmtree(dst, ignore_errors=True)
        die("copying %s failed" % src)
    clean_copy(dst)


def meta(s):
    try:
        return json.load(open(os.path.join(SAVED, s, "saved.json")))
    except (OSError, ValueError):
        return None


def cmd_save(a):
    replace = "--replace" in a
    a = [x for x in a if x != "--replace"]
    if len(a) != 2:
        die("usage: x86sim saved save PHONE NAME [--replace]", 2)
    src = device_dir(a[0])
    if not src:
        die("no device %s (x86sim device list)" % a[0], 2)
    name, s = a[1], slug(a[1])
    dc = devctl()
    if dc.running(src):
        die("%s is running: stop it first (x86sim stop %s); a saved state is taken from a device that is off" % (a[0], a[0]))
    dst = os.path.join(SAVED, s)
    if os.path.exists(dst):
        if not replace:
            die("%s is saved already (--replace to save over it)" % name)
        shutil.rmtree(dst)
    # a device just stopped can have processes still going away (x86sim stop answers first): wait for them
    end = time.time() + 60
    while dc.boot_processes(src) and time.time() < end:
        time.sleep(1)
    t0 = time.time()
    with dc.Lifecycle(src, "save"):
        copy(src, os.path.join(dst, "device"))
    m = {"name": name, "from": read(os.path.join(src, "name")) or os.path.basename(src), "from_path": src,
         "model": model_of(src), "runtime": read(os.path.join(src, "runtime")),
         "home_reached": os.path.exists(os.path.join(src, ".home-reached")), "created": int(time.time())}
    with open(os.path.join(dst, "saved.json"), "w") as f:
        json.dump(m, f, indent=2)
    print("saved %s as %s (%s, %.1f s)%s" % (m["from"], name, dst, time.time() - t0,
                                             "" if m["home_reached"] else "; it never reached its home screen: its copies boot as new"))


def entries():
    out = []
    if not os.path.isdir(SAVED):
        return out
    for s in sorted(os.listdir(SAVED)):
        m = meta(s)
        if m is None:
            continue
        m["id"] = s
        m["path"] = os.path.join(SAVED, s)
        out.append(m)
    return out


def cmd_list(a):
    es = entries()
    if "--sizes" in a or "--json" in a:
        for e in es:
            e["size_mb"] = size_mb(os.path.join(e["path"], "device"))
    if "--json" in a:
        print(json.dumps(es, indent=2))
        return
    if not es:
        print("no saved states (x86sim saved save PHONE NAME)")
        return
    for e in es:
        print("%-20s %-24s %-28s from %-16s %s%s" % (e["name"], e.get("model", ""), e.get("runtime", ""), e.get("from", ""),
                                                   time.strftime("%Y-%m-%d %H:%M", time.localtime(e.get("created", 0))),
                                                   "  %d MB" % e["size_mb"] if e.get("size_mb") is not None else ""))


def find(name):
    s = slug(name)
    m = meta(s)
    if m is None:
        die("no saved state %s (x86sim saved list)" % name, 2)
    return s, m


def cmd_delete(a):
    if len(a) != 1:
        die("usage: x86sim saved delete NAME", 2)
    s, m = find(a[0])
    shutil.rmtree(os.path.join(SAVED, s))
    print("deleted %s" % m["name"])


def restore(name, new, replace=False, quiet=False):
    s, m = find(name)
    ns = slug(new)
    dst = os.path.join(VAR, "device-a64-" + ns)
    if os.path.exists(dst):
        if not replace:
            die("device %s exists (--replace: delete it first and make it again)" % new)
        if devctl().running(dst):
            die("device %s is running: stop it first" % new)
        r = subprocess.run([X86SIM, "device", "delete", dst], capture_output=True, text=True, timeout=300)
        if r.returncode != 0 or os.path.exists(dst):
            die("deleting %s failed: %s" % (new, (r.stderr or r.stdout).strip()))
    t0 = time.time()
    copy(os.path.join(SAVED, s, "device"), dst)
    with open(os.path.join(dst, "name"), "w") as f:
        f.write(new + "\n")
    # the copy's stores hold the saved device's absolute paths: rewritten to its own (as clone)
    subprocess.run([sys.executable, os.path.join(HERE, "arm64/device-repath.py"), dst, m["from_path"]], stdout=subprocess.DEVNULL)
    devctl().regenerate(dst)   # sim.env with its own paths and UDID
    if not quiet:
        print(dst)
        print("made %s from %s in %.1f s" % (new, m["name"], time.time() - t0), file=sys.stderr)
    return dst


def cmd_restore(a):
    replace = "--replace" in a
    a = [x for x in a if x != "--replace"]
    if len(a) != 2:
        die("usage: x86sim saved restore NAME NEWPHONE [--replace]", 2)
    restore(a[0], a[1], replace)


def cmd_test(a):
    """x86sim test on a fresh device made from a saved state; the device goes when the run ends"""
    if not a or a[0].startswith("-"):
        die("usage: x86sim saved test NAME [x86sim test args...]  (or x86sim test --from-saved NAME ...)", 2)
    name, rest = a[0], a[1:]
    keep = "--keep-device" in rest
    rest = [x for x in rest if x != "--keep-device"]
    boot_wait = 600
    new = "%s-run-%d" % (slug(name)[:14], os.getpid())
    dst = restore(name, new, quiet=True)
    print("x86sim test: on %s, made from saved %s" % (new, name), file=sys.stderr)
    code = 1
    child = None

    def stop(*_):
        if child and child.poll() is None:
            child.send_signal(signal.SIGINT)
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, stop)
    try:
        r = subprocess.run([X86SIM, "start", dst, "--wait", "300"], timeout=boot_wait)
        if r.returncode != 0:
            die("%s did not start (host limits? x86sim limits check)" % new)
        # a home screen before the tests (as x86sim test expects of a booted device)
        r = subprocess.run([X86SIM, "--phone", dst, "wait", "home", "300"], timeout=360)
        if r.returncode != 0:
            die("%s did not reach its home screen in 300 s" % new)
        child = subprocess.Popen([X86SIM, "test", dst] + rest)
        code = child.wait()
    except KeyboardInterrupt:
        code = 130
    finally:
        subprocess.run([X86SIM, "stop", dst], capture_output=True, timeout=180)
        if keep:
            print("x86sim test: kept %s (x86sim device delete %s)" % (new, new), file=sys.stderr)
        else:
            subprocess.run([X86SIM, "device", "delete", dst, "--stop"], capture_output=True, timeout=300)
    return code


def main():
    a = sys.argv[1:]
    if not a or a[0] in ("-h", "--help", "help"):
        print(__doc__.strip())
        return 0
    cmd, rest = a[0], a[1:]
    fn = {"save": cmd_save, "list": cmd_list, "ls": cmd_list, "delete": cmd_delete, "rm": cmd_delete,
          "restore": cmd_restore, "test": cmd_test}.get(cmd)
    if not fn:
        die("unknown command %s (x86sim saved help)" % cmd, 2)
    return fn(rest) or 0


if __name__ == "__main__":
    sys.exit(main())
