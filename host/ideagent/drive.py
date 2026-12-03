"""Drive the IDE agent prototype: agent in the phone (IDE session with testmanagerd), then the runner with
XCTestSessionIdentifier, its pid handed to the agent. Prints the agent's log."""
import json, os, subprocess, sys, time, uuid
ROOT = "/home/designgears/.t3/worktrees/x86sim/t3-721e940d-c74b6de089912c91"
DEV = "/srv/projects/x86sim/var/device-a64-xctp-iphone"
os.environ["X86SIM_DEVICE"] = DEV


def spawn(what, **kw):
    """A host/openurl spawn request (x86sim-ctl simctl _request, core simctl.rs); its answer, or exit with the error"""
    r = subprocess.run([ROOT + "/tools/launcher/target/release/x86sim-ctl", "simctl", "_request", "spawn", json.dumps(kw)],
                       capture_output=True, text=True, timeout=90)
    a = json.loads(r.stdout) if r.returncode == 0 else {"error": r.stderr.strip()}
    if not a.get("ok"):
        sys.exit("x86sim %s: %s" % (what, a.get("error", a)))
    return a


DATA = os.path.join(DEV, "data")
dv = lambda p: "/Volumes/SystemRoot" + p
H = os.path.expanduser("~/scratch/xctparity/dtx")
sock, cfg = sys.argv[1], sys.argv[2]
U = str(uuid.uuid4()).upper()
work = os.path.join(DATA, "tmp", "dtx")
os.makedirs(work, exist_ok=True)
for n in ("agent.log", "runner.log", "pid"):
    try: os.unlink(os.path.join(work, n))
    except OSError: pass
XC = dv(os.path.expanduser("~/.config/swiftpm/swift-sdks/darwin.artifactbundle/Developer/Platforms/iPhoneSimulator.platform/Developer/Library/PrivateFrameworks/XCTestCore.framework/XCTestCore"))
FW = ":".join(dv(os.path.expanduser("~/.config/swiftpm/swift-sdks/darwin.artifactbundle/Developer/Platforms/iPhoneSimulator.platform/Developer/Library/" + x)) for x in ("Frameworks", "PrivateFrameworks"))
a = spawn("spawn agent", path=dv(H + "/ideagent"), args=[sock, U, XC, dv(cfg), "--pidfile", dv(os.path.join(work, "pid"))],
          env={"DYLD_FRAMEWORK_PATH": FW}, stdout="tmp/dtx/agent.log")
print("agent pid", a.get("pid"))
for _ in range(300):
    if os.path.exists(os.path.join(work, "agent.log")) and "ready" in open(os.path.join(work, "agent.log"), errors="replace").read():
        break
    time.sleep(0.2)
lines = open(H + "/run-args.txt").read().splitlines()
env = dict(l.split("=", 1) for l in lines[1:])
env["XCTestSessionIdentifier"] = U
r = spawn("spawn runner", path=lines[0], args=[], env=env, stdout="tmp/dtx/runner.log")
print("runner pid", r.get("pid"))
open(os.path.join(work, "pid"), "w").write(str(r.get("pid")))
end = time.time() + float(os.environ.get("T", 120))
while time.time() < end:
    t = open(os.path.join(work, "agent.log"), errors="replace").read()
    if "\ndone" in t:
        break
    time.sleep(1)
print(open(os.path.join(work, "agent.log"), errors="replace").read()[-6000:])
print("---- runner")
print(open(os.path.join(work, "runner.log"), errors="replace").read()[-3000:] if os.path.exists(os.path.join(work, "runner.log")) else "")
