#!/usr/bin/env python3
"""x86Sim: simctl's developer commands (x86sim launch/terminate/get_app_container/listapps/push/location/addmedia/log/io/
pidof/spawn/appinfo/install_app_data/icloud_sync) are x86sim-ctl simctl (tools/launcher/core/src/simctl.rs); run as a
script, this execs it with the same arguments.

Imported, it is the library the Python tools not ported yet still use (devctl.py, simdevice.py, lldbattach.py,
xctest.py, host/ideagent/drive.py): requests to host/openurl (the com.x86sim.openurl job inside the device) as one line
"req <id> <json>" in <data>/tmp/x86sim-openurl, the answer the log line "result <id> <json>" in
<data>/var/log/x86sim-openurl.log; pidof, app_info, run_in_device, the os_log follow, simctl's error and dictionary
formats. Each is the same as its Rust counterpart in simctl.rs.
"""
import fcntl, json, os, sys, time, uuid
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "lib"))
import x86config  # noqa: E402

DATA = x86config.data()
LOG = os.path.join(DATA, "var/log/x86sim-openurl.log")
Q = os.path.join(DATA, "tmp/x86sim-openurl")



def die(msg, code=1):
    print(msg, file=sys.stderr)
    sys.exit(code)



def request(cmd, timeout=60, **kw):
    """Send one request to host/openurl and return its answer (a dict)."""
    rid = uuid.uuid4().hex[:12]
    kw["cmd"] = cmd
    try:
        start = os.path.getsize(LOG)
    except OSError:
        start = 0
    line = "req %s %s\n" % (rid, json.dumps(kw, separators=(",", ":")))
    # x86Sim: the helper takes the file whole and removes it; wait while an earlier request is still queued. Two
    # commands at once (pidof while another x86sim command runs) both saw no file and the second rename replaced the
    # first request (lost: "no answer in 60 s"), and a shared "<Q>.new" staging file made one rename fail (a
    # traceback, empty output): a staging file of our own, and the wait + rename under a lock between our clients
    tmp = "%s.new.%d.%s" % (Q, os.getpid(), rid)
    with open(tmp, "w") as f:
        f.write(line)
    with open(Q + ".lock", "a") as lk:
        fcntl.flock(lk, fcntl.LOCK_EX)
        for _ in range(100):
            if not os.path.exists(Q):
                break
            time.sleep(0.1)
        os.rename(tmp, Q)
    key = "result %s " % rid
    end = time.monotonic() + timeout
    # most answers come within tens of ms: poll fast first, then back off to 0.2 s (a fixed 0.2 s added up to that
    # much to every command)
    d = 0.01
    while time.monotonic() < end:
        time.sleep(d)
        d = min(0.2, d * 1.5)
        try:
            with open(LOG, errors="replace") as f:
                f.seek(start)
                for l in f:
                    if l.startswith(key):
                        try:
                            return json.loads(l[len(key):])
                        except ValueError:
                            break   # x86Sim: read while the helper was still writing the line: read it again
        except OSError:
            pass
    die("x86sim %s: no answer in %d s (is the device booted? see %s)" % (cmd, timeout, LOG))



def check(r, what):
    if not r.get("ok"):
        die("x86sim %s: %s" % (what, r.get("error", r)))
    return r



def oslog_env():
    """Environment for an app whose os_log goes to <data>/var/log/oslog.<executable>.<pid>.log: libsimshim's built-in
    os_log formatter (host/simshim/diag/oslogdiag.m, -DSIMSHIM_OSLOG) turns on for X86SIM_OSLOG, without logd or
    diagnosticd (OS_ACTIVITY_DT_MODE would stream to diagnosticd, which isn't run; the boot doesn't stall on it)."""
    return {"X86SIM_OSLOG": "all", "X86SIM_OSLOG_DIR": x86config.get("X86SIM_DVIEW") + os.path.join(DATA, "var/log")}



def app_info(bid):
    return check(request("container", bundle=bid), "get_app_container")["app"]



def pidof(bid, wait=0):
    """Darwin pid (the pid inside Darling's pid namespace) of the running app, from /proc (executable path), or None.
    x86Sim: the app's process has other command lines on its way up, all one pid: launchd_sim's fork, then per exec an
    empty one, "xpcproxy_sim UIKitApplication:<bid>[..]", "mldr!..arm64host <app path>" and last the app's own. The
    xpcproxy_sim and arm64host stages count too (they were "not running": run.sh then took a starting app for an exited
    one), and a scan that finds nothing is repeated twice (0.25 s apart: an exec in progress)."""
    app = app_info(bid)
    exe = "/" + app["CFBundleExecutable"]
    path = dview_to_linux(app["Path"])
    label = ":%s[" % bid   # launchd job label UIKitApplication:<bid>[<n>][rb-legacy]

    def is_app(argv):
        if argv[0].endswith(exe) and path in argv[0]:   # the app, and mldr loading it
            return True
        if len(argv) < 2:
            return False
        if argv[0].endswith("/arm64host") and argv[1].endswith(exe) and path in argv[1]:
            return True
        return any(a.endswith("xpcproxy_sim") for a in argv[:2]) and any(label in a for a in argv[1:3])

    end = time.monotonic() + wait
    tries = 0
    while True:
        for d in os.listdir("/proc"):
            if not d.isdigit():
                continue
            try:
                with open("/proc/%s/cmdline" % d, "rb") as f:
                    argv = f.read(8192).split(b"\0", 3)[:3]
                if is_app([a.decode(errors="replace") for a in argv]):
                    with open("/proc/%s/status" % d) as f:
                        for l in f:
                            if l.startswith("NSpid:"):
                                return int(l.split()[-1])
            except OSError:
                continue
        tries += 1
        if tries >= 3 and time.monotonic() >= end:
            return None
        time.sleep(0.25 if tries < 3 else 0.5)



def dview_to_linux(p):
    """A path inside Darling (/Volumes/SystemRoot/<linux path>) as the Linux path."""
    v = x86config.get("X86SIM_DVIEW")
    if p.startswith(v + "/"):
        return p[len(v):]
    if p.startswith("/private" + v + "/"):
        return p[len("/private" + v):]
    return p



def cmd_log(a):
    if a[:1] != ["stream"]:
        die("usage: x86sim log stream [--app <bundle id>] [--process NAME] [--match TEXT]", 2)
    a = a[1:]
    proc = None
    match = a[a.index("--match") + 1] if "--match" in a else None
    if "--process" in a:
        proc = a[a.index("--process") + 1]
    if "--app" in a:
        bid = a[a.index("--app") + 1]
        proc = proc or app_info(bid).get("CFBundleExecutable")
        r = check(request("launch", timeout=50, bundle=bid, env=oslog_env(), terminate=True), "launch")
        print("x86sim: %s relaunched with os_log to a file (pid %s)" % (bid, r.get("pid")), file=sys.stderr, flush=True)
    d = os.path.join(DATA, "var/log")
    # x86Sim: os_log of processes the diag shim formats (liboslogdiag: --oslog launches, X86SIM_INSERT boots with
    # data/oslog.filter): data/var/log/oslog.<prog>.<pid>.log. Follow the ones written from now on.
    t0 = time.time() - 2
    pos = {}
    try:
        while True:
            for n in os.listdir(d):
                if not n.startswith("oslog.") or (proc and not n.startswith("oslog.%s." % proc)):
                    continue
                p = os.path.join(d, n)
                if p not in pos:
                    try:
                        pos[p] = 0 if os.path.getmtime(p) >= t0 else os.path.getsize(p)
                    except OSError:
                        continue
                with open(p, "rb") as f:
                    f.seek(pos[p])
                    b = f.read()
                if b:
                    pos[p] += len(b)
                    tag = n[len("oslog."):-len(".log")]
                    for l in b.decode(errors="replace").splitlines():
                        if match and match not in l:
                            continue
                        print("%s  %s" % (tag, l), flush=True)
            time.sleep(0.3)
    except KeyboardInterrupt:
        pass



def run_in_device(path, args, env=None, timeout=120, out=None):
    """Run a program in the device (host/openurl posix_spawns it; path: in the device, or relative to its data dir),
    its stdout + stderr passed to out(bytes) as they come; its wait status, None when it outlived `timeout`."""
    rid = uuid.uuid4().hex[:8]
    o = "tmp/x86sim-spawn-%s.out" % rid
    r = check(request("spawn", path=path, args=list(args), env=env or {}, stdout=o), "spawn")
    exitf, outf = os.path.join(DATA, o + ".exit"), os.path.join(DATA, o)
    pos, end = 0, time.monotonic() + timeout
    st = None
    while True:
        done = os.path.exists(exitf)
        try:
            with open(outf, "rb") as f:
                f.seek(pos)
                b = f.read()
                pos += len(b)
                if b and out:
                    out(b)
        except OSError:
            pass
        if done:
            st = int(open(exitf).read().strip() or 0)
            break
        if time.monotonic() > end:
            print("x86sim spawn: still running after %d s (pid %s)" % (timeout, r.get("pid")), file=sys.stderr)
            break
        time.sleep(0.2)
    for p in (outf, exitf):
        try:
            os.unlink(p)
        except OSError:
            pass
    return st



def sim_error(domain, code, lines, underlying=None, rc=None):
    """An error as simctl prints it (stderr) and its exit status: "An error was encountered processing the command
    (domain=D, code=C):", the message lines, then "Underlying error (domain=, code=):" and its lines tab-indented.
    simctl exits with the code, a CoreSimulator SimError's (40x) less 256 (405 -> 149)."""
    out = ["An error was encountered processing the command (domain=%s, code=%d):" % (domain, code)] + list(lines)
    if underlying:
        out.append("Underlying error (domain=%s, code=%d):" % (underlying[0], underlying[1]))
        out += ["\t" + l for l in underlying[2]]
    print("\n".join(out), file=sys.stderr)
    sys.exit(rc if rc is not None else code - 256 if code > 255 else code)



def nsdesc(v, level=0):
    """A value as Foundation's -[NSDictionary description] prints it (what simctl appinfo / listapps / monitor print):
    old-style plist, keys sorted, 4 spaces per level, a nested container's brace on its key's line after 4 spaces, an
    array's elements one per line; strings quoted unless only letters and digits (\\" \\\\ \\n \\t and \\Uxxxx escaped)."""
    ind, inner = "    " * level, "    " * (level + 1)

    def nested(x):   # a container inside another starts after one more indent (Foundation's layout)
        return (inner if isinstance(x, (dict, list, tuple)) else "") + nsdesc(x, level + 1)
    if isinstance(v, dict):
        body = "".join("%s%s = %s;\n" % (inner, nsdesc(str(k)), nested(v[k])) for k in sorted(v, key=str))
        return "{\n%s%s}" % (body, ind)
    if isinstance(v, (list, tuple)):
        items = ",\n".join(inner + nested(e) for e in v)
        return "(\n%s%s)" % (items + "\n" if items else "", ind)
    if isinstance(v, bool):
        return "1" if v else "0"
    if isinstance(v, (int, float)):
        return repr(v) if isinstance(v, float) else str(v)
    s = str(v)
    if s and s.isascii() and s.isalnum():
        return s
    esc = {'"': '\\"', "\\": "\\\\", "\n": "\\n", "\t": "\\t"}
    return '"%s"' % "".join(esc.get(c, c if c.isascii() else "\\U%04x" % ord(c)) for c in s)


if __name__ == "__main__":
    ctl = os.path.join(x86config.ROOT, "tools/launcher/target/release/x86sim-ctl")
    try:
        os.execv(ctl, [ctl, "simctl"] + sys.argv[1:])
    except OSError as e:
        die("x86sim: %s: %s (build the launcher first: cd tools/launcher && cargo build --release)" % (ctl, e))
