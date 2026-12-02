#!/usr/bin/env python3
"""x86Sim: a device's test environment in one command (x86sim env; MCP sim_env).

    x86sim env [PHONE] [--file ENV.json|ENV.toml] [settings...] [--restart] [--dry-run] [--json]
    x86sim env [PHONE] show [--json]

Settings (flags, or the same keys in the file; flags win over the file):
  --appearance light|dark          --content-size SIZE (large, extra-large, accessibility-medium, ...)
  --increase-contrast on|off       --reduce-motion on|off       --reduce-transparency on|off
  --language fr-CA,en              --locale fr_CA               --timezone Europe/Paris|host
  --status-bar KEY=VALUE[,...]     (time, dataNetwork, wifiMode, wifiBars, cellularMode, cellularBars, operatorName,
                                    batteryState, batteryLevel; repeatable)  --status-bar clear
  --location LAT,LON | clear | "scenario:City Run"
  --grant SERVICE=BUNDLEID   --revoke SERVICE=BUNDLEID   --reset-privacy SERVICE[=BUNDLEID]   (repeatable)
  --keychain-reset

The file is JSON or TOML with the keys appearance, content_size, increase_contrast, reduce_motion,
reduce_transparency, languages (list), locale, timezone, status_bar (table, or "clear"), location ([lat, lon],
"clear" or {"scenario": NAME}), privacy (list of {"action", "service", "bundle_id"}), keychain_reset (bool).

Each setting runs the x86sim command that already sets it (ui, locale, timezone, status_bar, location, privacy,
keychain), in an order that works: settings that are read at boot first, then the ones a running device takes.
On a device that is off, ui / locale / timezone / keychain are written for its next boot; status bar, location and
privacy need it running (reported as failed, exit 1). timezone applies at the next boot and languages / locale at
each app's next start: --restart restarts a running device at the end when one of those changed.
The clock cannot be set (neither can Apple's simctl): status_bar's time only changes the time the bar shows.
Exit: 0 every setting applied; 1 one failed (the others still ran); 2 a bad argument or file.
"""
import json
import os
import subprocess
import sys

ROOT = os.environ.get("X86SIM_ROOT") or os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
X86SIM = os.path.join(ROOT, "cli/x86sim")
DEV = os.environ.get("X86SIM_DEVICE", "")

UI_KEYS = ("appearance", "content_size", "increase_contrast", "reduce_motion", "reduce_transparency")
BAR_KEYS = ("time", "dataNetwork", "wifiMode", "wifiBars", "cellularMode", "cellularBars", "operatorName",
            "batteryState", "batteryLevel")
KEYS = UI_KEYS + ("languages", "locale", "timezone", "status_bar", "location", "privacy", "keychain_reset", "clock")
STEP_TIMEOUT = 60


def die(msg, code=2):
    print("x86sim env: " + msg, file=sys.stderr)
    sys.exit(code)


def onoff(v, key):
    s = str(v).strip().lower()
    if s in ("1", "on", "true", "yes", "enabled"):
        return "enabled"
    if s in ("0", "off", "false", "no", "disabled"):
        return "disabled"
    die("%s: on or off, not %r" % (key, v))


def load_file(path):
    try:
        raw = open(path, "rb").read()
    except OSError as e:
        die("%s: %s" % (path, e.strerror))
    try:
        if path.endswith(".toml"):
            import tomllib
            spec = tomllib.loads(raw.decode())
        else:
            spec = json.loads(raw)
    except Exception as e:  # noqa: BLE001 - any parse error is the file's
        die("%s: not valid %s: %s" % (path, "TOML" if path.endswith(".toml") else "JSON", e))
    if not isinstance(spec, dict):
        die("%s: a table / object of settings" % path)
    return spec


def kv_pairs(s):
    out = {}
    for part in s.split(","):
        if not part.strip():
            continue
        k, sep, v = part.partition("=")
        if not sep:
            die("--status-bar %s: KEY=VALUE" % part)
        out[k.strip()] = v.strip()
    return out


def priv_item(action, s):
    svc, _, bid = s.partition("=")
    return {"action": action, "service": svc.strip(), "bundle_id": bid.strip() or None}


def parse_args(argv):
    spec, file_spec, opts = {}, {}, {"restart": False, "dry_run": False, "json": False, "show": False}
    i = 0

    def val():
        nonlocal i
        if i + 1 >= len(argv):
            die("%s needs a value" % argv[i])
        i += 1
        return argv[i]
    while i < len(argv):
        a = argv[i]
        if a == "show":
            opts["show"] = True
        elif a in ("--file", "-f"):
            file_spec = load_file(val())
        elif a == "--appearance":
            spec["appearance"] = val()
        elif a == "--content-size":
            spec["content_size"] = val()
        elif a in ("--increase-contrast", "--reduce-motion", "--reduce-transparency"):
            spec[a[2:].replace("-", "_")] = val()
        elif a in ("--language", "--languages"):
            spec["languages"] = [x for x in val().split(",") if x]
        elif a == "--locale":
            spec["locale"] = val()
        elif a in ("--timezone", "--time-zone"):
            spec["timezone"] = val()
        elif a == "--status-bar":
            v = val()
            if v == "clear":
                spec["status_bar"] = "clear"
            else:
                sb = spec.get("status_bar") if isinstance(spec.get("status_bar"), dict) else {}
                sb.update(kv_pairs(v))
                spec["status_bar"] = sb
        elif a == "--location":
            v = val()
            if v == "clear":
                spec["location"] = "clear"
            elif v.startswith("scenario:"):
                spec["location"] = {"scenario": v[len("scenario:"):]}
            else:
                try:
                    spec["location"] = [float(x) for x in v.split(",")]
                except ValueError:
                    die("--location %s: LAT,LON, clear or scenario:NAME" % v)
        elif a in ("--grant", "--revoke", "--reset-privacy"):
            spec.setdefault("privacy", []).append(priv_item({"--reset-privacy": "reset"}.get(a, a[2:]), val()))
        elif a == "--keychain-reset":
            spec["keychain_reset"] = True
        elif a == "--clock":
            spec["clock"] = val()
        elif a == "--restart":
            opts["restart"] = True
        elif a == "--dry-run":
            opts["dry_run"] = True
        elif a == "--json":
            opts["json"] = True
        elif a in ("-h", "--help", "help"):
            print(__doc__.strip())
            sys.exit(0)
        else:
            die("unknown argument %s (x86sim env --help)" % a)
        i += 1
    merged = dict(file_spec)
    # privacy entries add up; the rest: flags win
    priv = list(file_spec.get("privacy") or []) + list(spec.pop("privacy", []))
    merged.update(spec)
    if priv:
        merged["privacy"] = priv
    return merged, opts


def plan(spec):
    """[(name, x86sim args, when)] in the order they run; when: boot (read at boot / app start) or live"""
    bad = [k for k in spec if k not in KEYS]
    if bad:
        die("unknown setting(s) %s; known: %s" % (", ".join(bad), ", ".join(KEYS)))
    if "clock" in spec:
        die("clock: the device's clock cannot be set (Apple's simctl has no override for it either); "
            "status_bar time changes only the time the status bar shows")
    steps = []
    for k in UI_KEYS:
        if k in spec:
            v = str(spec[k]) if k in ("appearance", "content_size") else onoff(spec[k], k)
            steps.append(("ui." + k, ["ui", k, v], "live"))
    if "languages" in spec or "locale" in spec:
        a = []
        langs = spec.get("languages")
        if langs:
            if isinstance(langs, str):
                langs = [x for x in langs.split(",") if x]
            a += ["--language", ",".join(langs)]
        if spec.get("locale"):
            a += ["--locale", str(spec["locale"])]
        steps.append(("locale", ["locale"] + a, "app"))
    if "timezone" in spec:
        steps.append(("timezone", ["timezone", str(spec["timezone"])], "boot"))
    if spec.get("keychain_reset"):
        steps.append(("keychain_reset", ["keychain", "reset"], "live"))
    sb = spec.get("status_bar")
    if sb == "clear":
        steps.append(("status_bar", ["status_bar", "clear"], "running"))
    elif isinstance(sb, dict) and sb:
        bad = [k for k in sb if k not in BAR_KEYS]
        if bad:
            die("status_bar: unknown field(s) %s; known: %s" % (", ".join(bad), ", ".join(BAR_KEYS)))
        steps.append(("status_bar", ["status_bar", "override"] + ["--%s=%s" % (k, v) for k, v in sb.items()], "running"))
    elif sb is not None:
        die("status_bar: a table of fields or \"clear\"")
    loc = spec.get("location")
    if loc == "clear":
        steps.append(("location", ["location", "clear"], "running"))
    elif isinstance(loc, dict) and loc.get("scenario"):
        steps.append(("location", ["location", "run", str(loc["scenario"])], "running"))
    elif isinstance(loc, (list, tuple)) and len(loc) == 2:
        lat, lon = float(loc[0]), float(loc[1])
        if not (-90 <= lat <= 90 and -180 <= lon <= 180):
            die("location %s,%s: out of range" % (lat, lon))
        steps.append(("location", ["location", "set", "%s,%s" % (lat, lon)], "running"))
    elif loc is not None:
        die("location: [lat, lon], \"clear\" or {\"scenario\": NAME}")
    for p in spec.get("privacy") or []:
        if isinstance(p, str):
            parts = p.split()
            p = {"action": parts[0] if parts else "", "service": parts[1] if len(parts) > 1 else "",
                 "bundle_id": parts[2] if len(parts) > 2 else None}
        act, svc, bid = p.get("action", ""), p.get("service", ""), p.get("bundle_id")
        if act not in ("grant", "revoke", "reset") or not svc or (act != "reset" and not bid):
            die("privacy %r: action grant|revoke|reset, service, and bundle_id (optional for reset)" % (p,))
        if bid and bid.startswith("-"):
            die("privacy: bundle id %r" % bid)
        steps.append(("privacy.%s.%s" % (act, svc), ["privacy", act, svc] + ([bid] if bid else []), "running"))
    if not steps:
        die("nothing to set (x86sim env --help)")
    return steps


def device_running():
    """launchd_sim of this device is alive (devctl.py running(): as the launcher's monitor finds it)"""
    marks = ["/Volumes/SystemRoot%s/data/var/run/launchd_bootstrap.plist" % d for d in {os.path.realpath(DEV), DEV}]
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


def x86sim(args):
    try:
        r = subprocess.run([X86SIM, "--phone", DEV] + args, capture_output=True, text=True, timeout=STEP_TIMEOUT,
                           stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        return False, "no answer in %d s" % STEP_TIMEOUT
    out = (r.stdout.strip() + ("\n" if r.stdout.strip() and r.stderr.strip() else "") + r.stderr.strip()).strip()
    return r.returncode == 0, out


def show():
    out = {}
    for name, args in (("ui", ["ui"]), ("locale", ["locale"]), ("timezone", ["timezone"]), ("status_bar", ["status_bar", "list"])):
        ok, t = x86sim(args)
        out[name] = t if ok else {"error": t}
    return out


def main():
    if any(a in ("-h", "--help", "help") for a in sys.argv[1:]):
        print(__doc__.strip())
        return 0
    if not DEV or not os.path.isdir(DEV):
        die("no device (x86sim env PHONE ...)")
    spec, opts = parse_args(sys.argv[1:])
    if opts["show"]:
        s = show()
        print(json.dumps(s, indent=2) if opts["json"] else "\n".join("%s:\n  %s" % (k, str(v).replace("\n", "\n  ")) for k, v in s.items()))
        return 0
    steps = plan(spec)
    if opts["dry_run"]:
        res = {"phone": os.path.basename(DEV).replace("device-a64-", ""), "steps": [{"setting": n, "command": "x86sim " + " ".join(a), "applies": w} for n, a, w in steps]}
        print(json.dumps(res, indent=2) if opts["json"] else "\n".join("%-28s x86sim %s" % (s["setting"], s["command"][7:]) for s in res["steps"]))
        return 0
    running = device_running()
    results, failed, needs_restart = [], 0, False
    for name, args, when in steps:
        if when == "running" and not running:
            ok, out = False, "needs a running device (x86sim start %s)" % os.path.basename(DEV).replace("device-a64-", "")
        else:
            ok, out = x86sim(args)
        r = {"setting": name, "ok": ok, "applies": {"live": "now" if running else "next boot", "boot": "next boot",
                                                     "app": "each app's next start", "running": "now"}[when]}
        if out:
            r["output" if ok else "error"] = out
        results.append(r)
        failed += not ok
        if ok and running and when in ("boot", "app"):
            needs_restart = True
    restarted = False
    if opts["restart"] and needs_restart:
        r = subprocess.run([X86SIM, "stop", DEV], capture_output=True, text=True, timeout=180)
        r2 = subprocess.run([X86SIM, "start", DEV, "--wait", "120"], capture_output=True, text=True, timeout=600) if r.returncode == 0 else r
        restarted = r2.returncode == 0
        if not restarted:
            failed += 1
            results.append({"setting": "restart", "ok": False, "error": (r2.stderr or r2.stdout).strip()})
    summary = {"phone": os.path.basename(DEV).replace("device-a64-", ""), "running": running, "ok": failed == 0,
               "failed": failed, "restarted": restarted, "restart_needed": needs_restart and not restarted, "steps": results}
    if opts["json"]:
        print(json.dumps(summary, indent=2))
    else:
        for r in results:
            print("%-4s %-28s %s%s" % ("ok" if r["ok"] else "FAIL", r["setting"], r.get("applies", ""),
                                       ("  " + r["error"].splitlines()[-1]) if not r["ok"] and r.get("error") else ""))
        if summary["restart_needed"]:
            print("restart the device for the time zone / language to take effect everywhere (or pass --restart)")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
