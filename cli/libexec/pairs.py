#!/usr/bin/env python3
"""x86Sim: a watch paired with an iPhone, as simctl's pair / unpair / pair_activate / list pairs.

  pair <watch> <phone>       pair them; prints the new pair's UUID. The pair becomes the phone's active one.
  unpair <pair UUID>         remove the pair
  pair_activate <pair UUID>  make it the phone's active pair (its other pairs inactive)
  pair_set <pair UUID> --together on|off
                             boot and stop the pair's two devices together (default on: starting either device of the
                             phone's active pair starts the other, stopping one stops the other; tools/launcher core
                             pairs.rs does it for every start and stop: launcher, x86sim serve, MCP, x86sim-aot sim)
  list [--json]              the pairs: "(active|inactive, connected|disconnected)", the watch and the phone

<watch> / <phone>: a device's name, folder (var/device-a64-NAME), path or UDID. A watch is in one pair at most; a
phone can have several, one of them active. As simctl's, this only records the pair (Apple's device_set.plist
DevicePairs, here var/device_pairs.json); the devices pair when they boot (boot-a64.sh's com.x86sim.pairsimhost,
host/pairsimhost), each boot of the pair as on a Mac. Unlike Apple's, a change reaches a booted device only at its next
boot. The NanoRegistry pairing a device keeps in its data outlives an unpair until that device's next boot, which
removes it ("remove pairs that are no longer paired by the host", as CoreSimulatorBridge does).
"""
import json, os, socket, sys, uuid

ROOT = os.environ.get("X86SIM_ROOT") or os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
VAR = os.path.join(ROOT, "var")
STORE = os.path.join(VAR, "device_pairs.json")
# the Linux side of each paired device's socket (its pairsimhost listens there, the peer connects): short, as a Unix
# socket path must be (104 bytes inside Darling, /Volumes/SystemRoot prefixed). /run/user/<uid> first, whatever the
# booting process's XDG_RUNTIME_DIR: both devices of a pair must name the same directory (a boot from a process with
# another XDG_RUNTIME_DIR listened elsewhere, or past the length limit)
_RUN = "/run/user/%d" % os.getuid()
SOCKDIR = os.path.join(_RUN if os.path.isdir(_RUN) else os.environ.get("XDG_RUNTIME_DIR") or "/tmp", "x86sim-pair")


def die(msg, code=2):
    print("x86sim: " + msg, file=sys.stderr)
    sys.exit(code)


def sim_env(d):
    env = {}
    try:
        for line in open(os.path.join(d, "sim.env")):
            if "=" in line:
                k, v = line.rstrip("\n").split("=", 1)
                env[k] = v
    except OSError:
        pass
    return env


def devices():
    """every arm64 device: dir, name, UDID, platform"""
    out = []
    for n in sorted(os.listdir(VAR)) if os.path.isdir(VAR) else []:
        d = os.path.join(VAR, n)
        if not n.startswith("device-a64") or not os.path.isfile(os.path.join(d, "sim.env")):
            continue
        e = sim_env(d)
        try:
            name = open(os.path.join(d, "name")).read().strip()
        except OSError:
            name = n[len("device-a64-"):] if n.startswith("device-a64-") else n
        rt = e.get("DYLD_ROOT_PATH", "")
        plat = "watchos" if "watchOS" in rt else "tvos" if "tvOS" in rt else "xros" if "xrOS" in rt else "ios"
        out.append({"dir": d, "folder": n, "name": name, "udid": e.get("SIMULATOR_UDID", ""), "platform": plat,
                    "model": e.get("SIMULATOR_MODEL_IDENTIFIER", "")})
    return out


def find(arg):
    a = os.path.abspath(arg) if os.sep in arg else None
    for dv in devices():
        if arg in (dv["udid"], dv["name"], dv["folder"], dv["folder"][len("device-a64-"):]) or a == dv["dir"]:
            return dv
    die("no device %s (x86sim device list)" % arg)


def load():
    try:
        with open(STORE) as f:
            return json.load(f)
    except (OSError, ValueError):
        return {"pairs": {}}


def save(st):
    os.makedirs(VAR, exist_ok=True)
    tmp = STORE + ".new"
    with open(tmp, "w") as f:
        json.dump(st, f, indent=1)
    os.replace(tmp, STORE)


def by_udid():
    return {d["udid"]: d for d in devices()}


def up(udid):
    """is that device's pairing job listening (the device booted and paired)"""
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(1)
    try:
        s.connect(os.path.join(SOCKDIR, udid + ".sock"))
        return True
    except OSError:
        return False
    finally:
        s.close()


def mark_cleanup(udid):
    """the device removes NanoRegistry pairings no pair names at its next boot (boot-a64.sh: pairsimhost)"""
    d = by_udid().get(udid)
    if d:
        open(os.path.join(d["dir"], "pair-cleanup"), "w").close()


def cmd_pair(watch, phone):
    w, p = find(watch), find(phone)
    if w["platform"] != "watchos":
        die("%s is not an Apple Watch" % w["name"])
    if p["platform"] != "ios" or not p["model"].startswith("iPhone"):
        die("%s is not an iPhone (a watch pairs with an iPhone)" % p["name"])
    st = load()
    for pid, pr in st["pairs"].items():
        if pr["gizmo"] == w["udid"]:
            die("%s is already paired (pair %s); unpair it first" % (w["name"], pid))
    for pr in st["pairs"].values():
        if pr["companion"] == p["udid"]:
            pr["active"] = False
    pid = str(uuid.uuid4()).upper()
    st["pairs"][pid] = {"companion": p["udid"], "gizmo": w["udid"], "active": True, "together": True}
    save(st)
    print(pid)


def get_pair(st, pid):
    for k in st["pairs"]:
        if k.upper() == pid.upper():
            return k
    die("no pair %s (x86sim list pairs)" % pid)


def cmd_unpair(pid):
    st = load()
    k = get_pair(st, pid)
    pr = st["pairs"].pop(k)
    save(st)
    mark_cleanup(pr["companion"])
    mark_cleanup(pr["gizmo"])


def cmd_activate(pid):
    st = load()
    k = get_pair(st, pid)
    for o, pr in st["pairs"].items():
        if pr["companion"] == st["pairs"][k]["companion"]:
            pr["active"] = o == k
    save(st)


def cmd_set(pid, args):
    st = load()
    k = get_pair(st, pid)
    if len(args) != 2 or args[0] != "--together" or args[1] not in ("on", "off"):
        die("usage: x86sim pair_set <pair> --together on|off")
    st["pairs"][k]["together"] = args[1] == "on"
    save(st)


def pairs_info():
    devs = by_udid()
    out = []
    for pid, pr in sorted(load()["pairs"].items()):
        w, p = devs.get(pr["gizmo"], {}), devs.get(pr["companion"], {})
        conn = bool(w and p and up(pr["gizmo"]) and up(pr["companion"]))
        out.append({"pair": pid, "active": pr["active"], "connected": conn, "together": pr.get("together", True),
                    "watch": {"udid": pr["gizmo"], "name": w.get("name", "(deleted)"), "folder": w.get("folder")},
                    "phone": {"udid": pr["companion"], "name": p.get("name", "(deleted)"), "folder": p.get("folder")}})
    return out


def cmd_list(js):
    info = pairs_info()
    if js:
        print(json.dumps({"pairs": info}, indent=1))
        return
    print("== Device Pairs ==")
    for i in info:
        print("%s (%s, %s)" % (i["pair"], "active" if i["active"] else "inactive",
                               "connected" if i["connected"] else "disconnected"))
        print("    Watch: %s (%s)" % (i["watch"]["name"], i["watch"]["udid"]))
        print("    Phone: %s (%s)" % (i["phone"]["name"], i["phone"]["udid"]))


def boot_env(udid):
    """for boot-a64.sh: shell assignments PAIR_PEER, PAIR_ACTIVE, PAIR_ROLE, PAIR_CLEAN for the device with UDID"""
    peer, active, role = "", 0, ""
    best = None
    for pid, pr in sorted(load()["pairs"].items()):
        if udid in (pr["gizmo"], pr["companion"]):
            # a phone with several pairs: the active one (Apple connects only the active pair's watch)
            if best is None or (pr["active"] and not best[1]["active"]):
                best = (pid, pr)
    if best:
        pr = best[1]
        role = "phone" if pr["companion"] == udid else "watch"
        peer = pr["gizmo"] if role == "phone" else pr["companion"]
        active = 1 if pr["active"] else 0
    print("PAIR_PEER=%s PAIR_ACTIVE=%d PAIR_ROLE=%s PAIR_SOCKDIR=%s" % (peer, active, role, SOCKDIR))


def main(a):
    if not a or a[0] in ("-h", "--help", "help"):
        print(__doc__)
        return
    c = a[0]
    if c == "pair" and len(a) == 3:
        cmd_pair(a[1], a[2])
    elif c == "unpair" and len(a) == 2:
        cmd_unpair(a[1])
    elif c == "pair_activate" and len(a) == 2:
        cmd_activate(a[1])
    elif c == "pair_set" and len(a) >= 2:
        cmd_set(a[1], a[2:])
    elif c == "list":
        cmd_list("--json" in a[1:] or "-j" in a[1:])
    elif c == "boot-env" and len(a) == 2:
        boot_env(a[1])
    else:
        die("usage: x86sim pair <watch> <phone> | unpair <pair> | pair_activate <pair> | pair_set <pair> --together on|off | list pairs [--json]")


if __name__ == "__main__":
    main(sys.argv[1:])
