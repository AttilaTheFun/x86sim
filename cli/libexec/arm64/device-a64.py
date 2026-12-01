#!/usr/bin/env python3
"""x86Sim (Speed 22): arm64 devices of other phone models.

    device-a64.py models                         the models (cli/lib/devicetypes-a64.json, from Xcode 27.2: tools/devicetypes/extract-devicetypes.py)
    device-a64.py list                           var/device-a64* with model and screen
    device-a64.py create --model MODEL [--ios 27.x] [NAME]
                                                 new var/device-a64-<name>: <device>/model, runtime (+ name), sim.env
    device-a64.py runtimes                       the iOS versions in runtimes/ (version, build, dir)
    device-a64.py check DEVICE                   exit 1 with the reason when DEVICE's runtime refuses its model
                                                 (CoreSimulator's "unavailable": boot-a64.sh and clone refuse it)

Platforms 1: Apple TV and Apple Watch models (devicetypes-a64.json "platform": tvos / watchos) get the newest runtime of
their platform in runtimes/ (tvos-<ver>-<build>-arm64, watchos-...; runtime-fetch.py list all); --ios also picks one of
those by version or build (--os is the same option).

A new device gets a copy (reflinks) of var/device-a64's data/ when that has booted once (apps registered, setup
done), so its first boot is a normal boot (device-repath.py moves its absolute paths to the new device); mksimdevice.py writes the model's screen, identifiers and capabilities.
What the base phone's keyboard learned is not copied (FRESH_KEYBOARD, issue #113).
Speed 24: --ios picks the runtime (default 27.2); <device>/runtime names its runtimes/ dir and boot-a64.sh boots the
device on it. Only a device on var/device-a64's runtime gets the copy (another version's data has its own first boot).
Boot one with A64_DEVICE=var/device-a64-<name> cli/libexec/arm64/boot-a64.sh (or the launcher).
"""
import json
import os
import re
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
TYPES = os.path.join(ROOT, "cli/lib/devicetypes-a64.json")
VAR = os.path.join(ROOT, "var")
BASE = os.path.join(VAR, "device-a64")


def models():
    with open(TYPES) as f:
        return json.load(f)


DEFAULT_RT = "ios-27.2-24B8117-arm64"
MAX_SLUG = 24  # device-a64-<slug>: see create


PLATFORM_NAMES = {"ios": "iOS", "tvos": "tvOS", "watchos": "watchOS", "xros": "visionOS"}


def platform_of_model(t):
    """Platforms 1: a devicetypes-a64.json entry's platform (none: iOS)"""
    return t.get("platform", "ios") if isinstance(t, dict) else "ios"


def runtimes(platform="ios"):
    """[(version, build, dir)] of the arm64 runtimes of this platform in runtimes/, oldest first."""
    out = []
    for d in os.listdir(os.path.join(ROOT, "runtimes")):
        m = re.match(re.escape(platform) + r"-([0-9.]+)-([0-9A-Za-z]+)-arm64$", d)
        if m and os.path.isdir(os.path.join(ROOT, "runtimes", d, "RuntimeRoot")):
            out.append((m[1], m[2], d))
    return sorted(out, key=lambda r: ([int(x) for x in r[0].split(".")], bool(restricted_to(r[2])), r[1]))


def profile_models(rt, key):
    """The model ids under <key> in a runtime's profile ([] without the key). The profile is a binary plist; its
    strings are plain ASCII, and a profile has only one of the two keys that list models."""
    root = os.path.realpath(os.path.join(ROOT, "runtimes", rt, "RuntimeRoot"))
    try:
        with open(os.path.join(os.path.dirname(root), "profile.plist"), "rb") as f:
            b = f.read()
    except OSError:
        return []
    if key not in b:
        return []
    # its ASCII string objects (marker 0x5N, N = length; 0x5F 0x10 LEN for 15 and up) that are model ids, of every
    # platform ("Watch8,4", "AppleTV18,1", "RealityDevice14,1"): a scan for "iPhone"/"iPad" alone made a tvOS / watchOS /
    # visionOS build limited to some devices look like one that takes them all
    out, i = set(), 0
    while i < len(b):
        c, i0 = b[i], i
        i += 1
        if c & 0xF0 != 0x50:
            continue
        n, s = c & 0x0F, i0 + 1
        if n == 0x0F:
            if b[i0 + 1:i0 + 2] != b"\x10" or i0 + 2 >= len(b):
                continue
            n, s = b[i0 + 2], i0 + 3
        t = b[s:s + n]
        if len(t) == n and re.fullmatch(rb"[A-Za-z]+[0-9]+,[0-9]+", t):
            out.add(t.decode())
            i = s + n  # past it: its own bytes can look like markers ("W" is 0x57: "atch8,4" inside "Watch8,4")
    return sorted(out)


def restricted_to(rt):
    """Models 2: the model ids a runtime is limited to (its profile's restrictedToDeviceTypes; [] = any). iOS 27.2
    24B91016s is the iPhone Duo's (iPhone19,4) build."""
    return profile_models(rt, b"restrictedToDeviceTypes")


def unsupported(rt):
    """The model ids a runtime refuses (its profile's unsupportedDeviceTypes): iOS 27.2 24B8117 refuses the iPhone Duo,
    as `simctl create` does ("Incompatible device"). A Duo on it boots, but its SpringBoard predates the Duo: it treats
    the inner screen as a second display to activate by hand ("Activate Display" / "Power Off Display" on every
    unfold), where the Duo's own build (24B91016s) switches screens with the hinge."""
    return profile_models(rt, b"unsupportedDeviceTypes")


def runtime_takes(rt, mid):
    """Whether a runtime takes a model, as CoreSimulator decides it from the runtime's profile"""
    r = restricted_to(rt)
    return (not r or mid in r) and mid not in unsupported(rt)


def runtime_of(dev):
    try:
        return open(os.path.join(dev, "runtime")).read().strip() or DEFAULT_RT
    except OSError:
        return DEFAULT_RT


def env_of(dev):
    try:
        return dict(l.split("=", 1) for l in open(os.path.join(dev, "sim.env")).read().splitlines() if "=" in l)
    except OSError:
        return {}


def unavailable(dev):
    """Why a device can't run on its runtime (the runtime's profile refuses its model: runtime_takes), None when it
    can. CoreSimulator lists such a device as unavailable and won't boot or clone it."""
    try:
        model = open(os.path.join(dev, "model")).read().strip()
    except OSError:
        return None
    t = models().get(model)
    mid = t.get("model", "") if isinstance(t, dict) else ""
    rt = runtime_of(dev)
    if not mid or not os.path.isdir(os.path.join(ROOT, "runtimes", rt)) or runtime_takes(rt, mid):
        return None
    m = re.match(r"(ios|tvos|watchos|xros)-([0-9.]+)-([0-9A-Za-z]+)-", rt)
    return (f"{PLATFORM_NAMES[m[1]]} {m[2]} ({m[3]}) does not support {model} (Apple's simulator refuses it): make a new {model}, "
            f"it gets the build that supports it" if m else f"{rt} does not support {model}")


def cmd_list():
    names = {v["model"]: k for k, v in models().items()}
    for d in sorted(os.listdir(VAR)):
        p = os.path.join(VAR, d)
        if d.startswith("device-a64") and os.path.exists(os.path.join(p, "sim.env")):
            e = env_of(p)
            m = e.get("SIMULATOR_MODEL_IDENTIFIER", "")
            rt = re.match(r"(ios|tvos|watchos|xros)-([0-9.]+)-", runtime_of(p))
            print(f"{d:24} {names.get(m, m):24} {e.get('SIMULATOR_MAINSCREEN_WIDTH')}x{e.get('SIMULATOR_MAINSCREEN_HEIGHT')}"
                  f"  {PLATFORM_NAMES[rt[1]] if rt else 'iOS':7} {rt[2] if rt else '?':5} {e.get('SIMULATOR_DEVICE_NAME', '')}")


# Issue #113: what the keyboard learned on the base phone stays there. A new device in Apple's simulator has none of it
# (no Library/Keyboard and no com.apple.keyboard*.plist until the keyboard is used; checked with Xcode 27.2, iOS 27.2).
# The copy carried HardwareKeyboardLastSeen and AutomaticMinimizationEnabled (UIKit writes them at the first key from a
# hardware keyboard, on Apple too). With them and a connected hardware keyboard, UIKit keeps the software keyboard
# minimized (off screen, still in the accessibility tree), so a new device's UI test saw a keyboard that no drag could
# dismiss, where the same test on a new Apple device sees the keyboard come up and go. Apple behaves the same once its
# device has had a hardware key. Also dropped: the learned words (Library/Keyboard) and the base phone's Connect Hardware
# Keyboard choice (<data>/hwkeyboard: a new device starts at the default).
FRESH_KEYBOARD = ("Library/Keyboard", "Library/Preferences/com.apple.keyboard.preferences.plist",
                  "Library/Preferences/com.apple.keyboard.plist", "hwkeyboard")


def fresh_keyboard(data):
    for x in FRESH_KEYBOARD:
        p = os.path.join(data, x)
        if os.path.isdir(p) and not os.path.islink(p):
            shutil.rmtree(p, ignore_errors=True)
        else:
            try:
                os.unlink(p)
            except FileNotFoundError:
                pass


def cmd_create(args):
    model, name, ios = None, None, None
    while args:
        a = args.pop(0)
        if a in ("--model", "--ios", "--os"):
            v = args.pop(0)
            if a == "--model":
                model = v
            else:
                ios = v
        elif a.startswith("--model="):
            model = a.split("=", 1)[1]
        elif a.startswith(("--ios=", "--os=")):
            ios = a.split("=", 1)[1]
        else:
            name = a
    types = models()
    if model not in types:
        sys.exit(f"device create: --model one of: {', '.join(types)}")
    plat = platform_of_model(types[model])
    rts = runtimes(plat)
    # Models 2: a runtime limited to some models (the iPhone Duo's 27.2 build) is taken for them, never for others
    mid = types[model].get("model", "") if isinstance(types[model], dict) else ""
    # and never on a runtime that refuses the model (iOS 27.2 24B8117: the iPhone Duo), as simctl create
    fits = [r for r in rts if runtime_takes(r[2], mid)]
    own = [r for r in fits if mid in restricted_to(r[2])]
    if not fits:
        refused = [f"{r[0]} ({r[1]})" for r in rts if mid in unsupported(r[2])]
        why = f" ({', '.join(refused)} does not support it)" if refused else ""
        sys.exit(f"device create: {model} needs a {PLATFORM_NAMES[plat]} runtime that supports it in runtimes/{why} "
                 f"(cli/libexec/arm64/runtime-fetch.py list {plat}, then fetch BUILD)")
    # Platforms 1: an Apple TV / Watch takes the newest runtime of its platform
    rt = own[0][2] if own else DEFAULT_RT if plat == "ios" and any(r[2] == DEFAULT_RT for r in fits) else fits[-1][2]
    if ios:
        hit = [r for r in fits if ios in (r[0], r[1], r[2])]
        if not hit:
            refused = [f"{r[0]} ({r[1]})" for r in rts if ios in (r[0], r[1], r[2]) and mid in unsupported(r[2])]
            if refused:
                sys.exit(f"device create: {PLATFORM_NAMES[plat]} {refused[0]} does not support {model} (Apple's simulator refuses it too); "
                         f"--ios one of: {', '.join(r[1] for r in fits)}")
            sys.exit(f"device create: --ios one of: {', '.join(r[0] for r in fits)}")
        rt = ([r for r in hit if r in own] or hit)[0][2]
    name = name or model
    # the folder name is capped (the name itself is kept whole in <device>/name): every path in the phone grows with
    # it, and Unix socket paths are short (simhid's socket; host/indigohid also handles a path that is still too long)
    full = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    slug = full[:MAX_SLUG].strip("-")
    dev = os.path.join(VAR, "device-a64-" + slug)
    n = 2
    while slug != full and os.path.exists(dev):  # two long names that start alike
        dev = os.path.join(VAR, "device-a64-%s-%d" % (full[:MAX_SLUG - 3].strip("-"), n))
        n += 1
    if os.path.exists(dev):
        sys.exit(f"device create: {dev} exists")
    os.makedirs(dev)
    with open(os.path.join(dev, "model"), "w") as f:
        f.write(model + "\n")
    with open(os.path.join(dev, "name"), "w") as f:
        f.write(name + "\n")
    with open(os.path.join(dev, "runtime"), "w") as f:
        f.write(rt + "\n")
    if rt == runtime_of(BASE) and os.path.isdir(os.path.join(BASE, "data/var/db/lsd")):
        subprocess.run(["cp", "-a", "--reflink=auto", os.path.join(BASE, "data"), os.path.join(dev, "data")], check=True)
        for x in ("var/log", "var/run", "tmp"):
            shutil.rmtree(os.path.join(dev, "data", x), ignore_errors=True)
            os.makedirs(os.path.join(dev, "data", x))
        for x in ("simhid.sock", "framebuffer.bgra"):
            try:
                os.unlink(os.path.join(dev, "data", x))
            except OSError:
                pass
        fresh_keyboard(os.path.join(dev, "data"))
        # the copy's stores keep var/device-a64's absolute paths (lsd's csstore: every app's data container): its
        # apps ran in the base phone's containers. device-repath.py rewrites them / drops the caches that hold them.
        # its report ("relinked ...", "rewrote ...") goes to stderr: stdout is only the new device's path, which callers
        # (sim.rs create_device, the MCP sim_add_device) take whole as a path
        subprocess.run([sys.executable, os.path.join(ROOT, "cli/libexec/arm64/device-repath.py"), dev, BASE], stdout=sys.stderr)
    env = dict(os.environ, X86SIM_ARCH="arm64", X86SIM_DEVICE=dev,
               X86SIM_RUNTIME=os.path.join(ROOT, "runtimes", rt, "RuntimeRoot"),
               X86SIM_STATE=os.environ.get("A64_STATE", os.path.join(VAR, "run-a64")), X86SIM_JOBLOG="1")
    subprocess.run([sys.executable, os.path.join(ROOT, "cli/libexec/mksimdevice.py"), dev], env=env, check=True,
                   stdout=subprocess.DEVNULL)
    print(dev)


def main():
    a = sys.argv[1:] or ["list"]
    if a[0] == "models":
        for k, v in models().items():
            print(f"{k:34} {v['model']:12} {v['w']}x{v['h']} @{float(v['scale']):g}x"
                  f"{'  ' + PLATFORM_NAMES[platform_of_model(v)] if platform_of_model(v) != 'ios' else ''}")
    elif a[0] == "runtimes":
        for plat in PLATFORM_NAMES:
            for v, b, d in runtimes(plat):
                print(f"{PLATFORM_NAMES[plat]:8} {v:6} {b:10} {d}")
    elif a[0] == "list":
        cmd_list()
    elif a[0] == "create":
        cmd_create(a[1:])
    elif a[0] == "check" and len(a) == 2:
        why = unavailable(a[1])
        if why:
            sys.exit(f"{os.path.basename(a[1].rstrip('/'))} is unavailable: {why}")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
