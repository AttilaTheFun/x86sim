#!/usr/bin/env python3
"""x86Sim: end-to-end checks of everyday device tools through x86sim-mcp:

  check      host_check (aot=false): ready, the host checks there (Darling, GPU for phones, runtimes) and the phone
             listed as running with SpringBoard answering
  hung       SpringBoard stopped (SIGSTOP by its pid, SIGCONT after): phones_list reports the phone unresponsive (not
             running), a tool failing on it says so and names sim_restart; back to running once it answers

Usage: tests/ax/everyday_e2e.py --phone NAME [--mcp PATH] [--only check,documents,...] [--out DIR]
  --phone: a running iPhone of yours. The apps: $X86SIM_SCRATCH/apps/{x86signin,x86forms}.app (tests/apps/build.sh).
Exit status: failed checks.
"""
import argparse
import http.server
import json
import os
import shutil
import signal
import socketserver
import sys
import tarfile
import threading
import time
import unicodedata
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_e2e import Mcp  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
APPS = os.path.join(os.environ.get("X86SIM_SCRATCH", os.path.expanduser("~/scratch/x86sim")), "apps")
FILES = "com.apple.DocumentsApp"
NFD = lambda s: unicodedata.normalize("NFD", s)
NFC = lambda s: unicodedata.normalize("NFC", s)


class Run:
    def __init__(self, m, out):
        self.m, self.out, self.fails = m, out, []

    def check(self, name, ok, detail=""):
        print("%s %s %s" % ("PASS" if ok else "FAIL", name, detail), flush=True)
        if not ok:
            self.fails.append(name)

    def phone(self):
        for p in json.loads(self.m.call("phones_list")[0])["phones"]:
            if p.get("name") == self.m.phone:
                return p
        return {}

    def labels(self):
        st, _ = self.m.snap()
        return [e.get("label") or "" for e in st["elements"]]

    def files_home(self):
        """Files open at On My iPhone (it comes back where it was left: a document open in Quick Look is closed)"""
        self.m.call("app_terminate", bundle_id=FILES)
        self.m.call("app_launch", bundle_id=FILES)
        self.m.call("wait_for", target="Browse", timeout=20)
        if any(e.get("id") == "QLOverlayDoneButtonAccessibilityIdentifier" for e in self.m.snap()[0]["elements"]):
            self.m.call("tap", target="id:QLOverlayDoneButtonAccessibilityIdentifier")
        self.m.call("tap", target="Browse")
        text, _, err, _ = self.m.call("tap", target="On My iPhone")
        return not err, text

    def springboard_pid(self):
        """SpringBoard's Linux pid on this phone: its process whose environment names the phone's device folder"""
        dev = "device-a64-" + self.m.phone
        for p in os.listdir("/proc"):
            if not p.isdigit():
                continue
            try:
                cmd = open("/proc/%s/cmdline" % p, "rb").read()
                if b"SpringBoard.app/SpringBoard" in cmd and dev.encode() + b"/" in open("/proc/%s/environ" % p, "rb").read():
                    return int(p)
            except OSError:
                pass
        return 0

    # -- check
    def check_host(self):
        text, st, err, dt = self.m.call("host_check", aot=False)
        st = st or {}
        names = [c["name"] for c in st.get("checks", [])]
        self.check("check: answers, ready", not err and st.get("ready") is True, "%.1f s" % dt)
        self.check("check: host, Darling, GPU and runtimes checked", all(any(n.startswith(w) for n in names) for w in ("Processor", "Memory", "Darling", "GPU for phones", "Runtime")), ", ".join(names))
        me = [p for p in st.get("phones", []) if p["name"] == self.m.phone]
        self.check("check: this phone running, SpringBoard answering", bool(me) and me[0]["state"] == "running" and me[0]["responsive"] is True, json.dumps(me)[:300])
        self.check("check: short text lines", "ready: a phone can boot here" in st.get("text", ""), st.get("text", "")[-200:])

    # -- hung
    def hung(self):
        pid = self.springboard_pid()
        self.check("hung: SpringBoard's pid", bool(pid), str(pid))
        if not pid:
            return
        os.kill(pid, signal.SIGSTOP)
        try:
            state, t0 = "", time.monotonic()
            while time.monotonic() - t0 < 60:
                state = self.phone().get("state")
                if state == "unresponsive":
                    break
                time.sleep(3)
            self.check("hung: phones_list says unresponsive", state == "unresponsive", "after %.0f s" % (time.monotonic() - t0))
            text, _, err, _ = self.m.call("tap", target="Settings")
            self.check("hung: a tool failing on it says unresponsive and names sim_restart", err and "unresponsive" in text and "sim_restart" in text, text[-300:])
        finally:
            os.kill(pid, signal.SIGCONT)
        state, t0 = "", time.monotonic()
        while time.monotonic() - t0 < 30:
            state = self.phone().get("state")
            if state == "running":
                break
            time.sleep(3)
        self.check("hung: running again once it answers", state == "running", state)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--phone", required=True)
    ap.add_argument("--mcp", default=os.path.join(ROOT, "tools/launcher/target/release/x86sim-mcp"))
    ap.add_argument("--only", default="")
    ap.add_argument("--out", default=os.path.expanduser("~/scratch/x86sim/ax-everyday"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    log = open(os.path.join(a.out, "mcp-%s.log" % a.phone), "w")
    m = Mcp(a.mcp, a.phone, log)
    r = Run(m, a.out)
    only = set(filter(None, a.only.split(",")))
    try:
        for name, fn in [("check", r.check_host), ("hung", r.hung)]:
            if not only or name in only:
                fn()
    finally:
        m.close()
    print("%d failed: %s" % (len(r.fails), ", ".join(r.fails)))
    sys.exit(len(r.fails))


if __name__ == "__main__":
    main()
