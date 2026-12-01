#!/usr/bin/env python3
"""x86Sim XCTest parity suite: run a plan's builds and scenarios. The same script runs on both sides: on the comparison
Mac with Apple's xcodebuild (parity.py --refresh-apple ships it there with the plan) and here with the xcodebuild
stand-in first on PATH. Only plain xcodebuild command lines: what differs between the sides is which xcodebuild runs.

    runner.py PLAN.json

PLAN: {"builds": [{"key", "cwd", "argv", "marker"}], "scenarios": [{"id", "cwd", "argv", "env", "work", "copy_src",
       "mutate", "timeout"}]}
A build runs when its marker file is missing (products cached by source hash); a scenario's work dir is made anew
and gets exit / stdout.txt / stderr.txt / time.
"""
import json
import os
import shutil
import subprocess
import sys
import time

# source changes a scenario makes to its copy of the fixture (both sides alike): (file, old, new)
MUTATIONS = {
    # a type error and an unknown identifier in the app's sources: the test build fails
    "break-build": [("XCTestDemo/App.swift", "public static func add(_ a: Int, _ b: Int) -> Int { a + b }",
                     "public static func add(_ a: Int, _ b: Int) -> Int { a + b + \"x\" }\n"
                     "    public static func gone() -> Int { noSuchThing }")],
}


def say(*a):
    print("runner:", *a, file=sys.stderr, flush=True)


def wait_or_stall(p, limit, outputs):
    """p's exit status; TimeoutExpired past `limit` seconds (capped by $XCTPARITY_MAX_TIMEOUT) or once none of its
    output files grew for $XCTPARITY_STALL seconds (off when unset): a hung run ends in a minute, not in half an hour"""
    limit = min(limit, float(os.environ.get("XCTPARITY_MAX_TIMEOUT") or limit))
    stall = float(os.environ.get("XCTPARITY_STALL") or 0)
    t0 = last = time.time()
    sizes = None
    while True:
        try:
            return p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass
        now = time.time()
        cur = [os.path.getsize(f) if os.path.exists(f) else 0 for f in outputs]
        if cur != sizes:
            sizes, last = cur, now
        if now - t0 > limit or (stall and now - last > stall):
            say("ending the run: %s" % ("no output for %.0f s" % (now - last) if now - t0 <= limit else "past %.0f s" % limit))
            raise subprocess.TimeoutExpired(p.args, limit)


def run_build(b):
    if os.path.exists(b["marker"]):
        return True
    os.makedirs(os.path.dirname(b["marker"]), exist_ok=True)
    say("build", b["key"])
    t = time.time()
    log = b["marker"] + ".log"
    with open(log, "w") as f:
        r = subprocess.run(b["argv"], cwd=b["cwd"], stdout=f, stderr=subprocess.STDOUT,
                           env=dict(os.environ, **b.get("env", {})))
    if r.returncode != 0:
        say("build FAILED (%d), see %s" % (r.returncode, log))
        with open(log) as f:
            sys.stderr.write("".join(f.readlines()[-30:]))
        return False
    with open(b["marker"], "w") as f:
        f.write("%.1f\n" % (time.time() - t))
    say("built %s in %.0f s" % (b["key"], time.time() - t))
    return True


def run_scenario(s):
    if s.get("phone_stop"):
        subprocess.run(s["phone_stop"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    w = s["work"]
    shutil.rmtree(w, ignore_errors=True)
    os.makedirs(w)
    cwd = s["cwd"]
    if s.get("copy_src"):
        cwd = os.path.join(w, "src")
        shutil.copytree(s["copy_src"], cwd, symlinks=True, ignore=shutil.ignore_patterns(".build", ".swiftpm"))
        for rel, old, new in MUTATIONS.get(s.get("mutate") or "", []):
            p = os.path.join(cwd, rel)
            text = open(p, encoding="utf-8").read()
            if old not in text:
                raise SystemExit("mutation %s: %r not in %s" % (s["mutate"], old, rel))
            with open(p, "w", encoding="utf-8") as f:
                f.write(text.replace(old, new))
    for name, text in (s.get("write") or {}).items():
        with open(os.path.join(w, name), "w") as f:
            f.write(text)
    say("scenario", s["id"])
    t = time.time()
    env = dict(os.environ, **s.get("env", {}))
    argv = [a.replace("{W}", w).replace("{SRC}", cwd) for a in s["argv"]]
    with open(os.path.join(w, "stdout.txt"), "wb") as o, open(os.path.join(w, "stderr.txt"), "wb") as e:
        # its own process group: past the scenario's time limit, the whole run it started is ended (that group's id,
        # never a name pattern)
        p = subprocess.Popen(argv, cwd=cwd, stdout=o, stderr=e, env=env, start_new_session=True)
        try:
            rc = wait_or_stall(p, s.get("timeout") or 1800, [o.name, e.name])
        except subprocess.TimeoutExpired:
            import signal
            try:
                os.killpg(p.pid, signal.SIGTERM)
                p.wait(timeout=30)
            except (OSError, subprocess.TimeoutExpired):
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
            rc = "timeout"
    with open(os.path.join(w, "exit"), "w") as f:
        f.write("%s\n" % rc)
    with open(os.path.join(w, "time"), "w") as f:
        f.write("%.1f\n" % (time.time() - t))
    with open(os.path.join(w, "argv.json"), "w") as f:
        json.dump({"argv": argv, "cwd": cwd, "work": w}, f)
    if s.get("products"):
        record_products(argv, w)
    say("  exit %s in %.0f s" % (rc, time.time() - t))


def record_products(argv, w):
    """what build-for-testing left in the products dir (names, and every .xctestrun's content: CI passes it on)"""
    import plistlib
    if "-derivedDataPath" not in argv:
        return
    prod = os.path.join(argv[argv.index("-derivedDataPath") + 1], "Build", "Products")
    out = {"files": sorted(os.listdir(prod)) if os.path.isdir(prod) else None, "xctestrun": {}}
    for n in out["files"] or []:
        if n.endswith(".xctestrun"):
            try:
                out["xctestrun"][n] = plistlib.load(open(os.path.join(prod, n), "rb"))
            except Exception as e:
                out["xctestrun"][n] = {"_error": str(e)}
    # the derived data dir's layout as tools see it: its top level, and what is in Logs/, TestResults/, Build/Products/
    dd = os.path.dirname(os.path.dirname(prod))
    tree = []
    for dp, dns, fns in os.walk(dd):
        rel = os.path.relpath(dp, dd)
        parts = [] if rel == "." else rel.split(os.sep)
        if parts and (parts[0] not in ("Logs", "TestResults", "Build") or parts[:2] == ["Build", "Intermediates.noindex"]
                      or len(parts) > 3):
            dns[:] = []
            continue
        if parts[:2] == ["Build", "Products"] and len(parts) > 2:
            dns[:] = []
        for n in sorted(dns):
            tree.append(os.path.join(rel, n) + "/" if parts else n + "/")
        for n in sorted(fns):
            if not n.startswith(".parity-built"):
                tree.append(os.path.join(rel, n) if parts else n)
    out["derived_data"] = sorted(tree)
    with open(os.path.join(w, "products.json"), "w") as f:
        json.dump(out, f, sort_keys=True, default=str)


def main():
    plan = json.load(open(sys.argv[1]))
    failed = set()
    for b in plan.get("builds", []):
        if not run_build(b):
            failed.add(b["key"])
    if os.environ.get("XCTPARITY_BUILDS_ONLY"):
        return
    for s in plan.get("scenarios", []):
        if s.get("needs") in failed:
            say("scenario %s skipped: build %s failed" % (s["id"], s["needs"]))
            os.makedirs(s["work"], exist_ok=True)
            with open(os.path.join(s["work"], "exit"), "w") as f:
                f.write("build-failed\n")
            continue
        run_scenario(s)


if __name__ == "__main__":
    main()
