"""Apple's own simulator parts that x86Sim's phones run (tools/applesim/extract-applesim.py takes them from the user's
Xcode.xip into $XDG_DATA_HOME/x86sim/applesim, X86SIM_APPLESIM overrides): where they are and whether they are there.

    applesim.platform_dir("ios")    .../applesim/Platforms/iphoneos
    applesim.problem()              None, or why a phone would run without them
"""
import json
import os

# x86Sim's platform names -> CoreSimulator's Platforms/<name>
PLATFORM_DIRS = {"ios": "iphoneos", "tvos": "appletvos", "watchos": "watchos", "xros": "xros"}
FORMAT = 1   # tools/applesim/extract-applesim.py's FORMAT
FIX = "x86sim dev setup sdk --xip <Xcode.xip> (or x86sim account download-xcode)"


def root():
    if os.environ.get("X86SIM_APPLESIM"):
        return os.environ["X86SIM_APPLESIM"]
    data = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    return os.path.join(data, "x86sim", "applesim")


def platform_dir(platform):
    return os.path.join(root(), "Platforms", PLATFORM_DIRS[platform])


def simulator_hid(platform):
    """Apple's SimulatorHID.framework for the platform (backboardd's SIMULATOR_HID_SYSTEM_MANAGER), or None"""
    p = os.path.join(platform_dir(platform), "Library/Frameworks/SimulatorHID.framework")
    return p if os.path.isfile(os.path.join(p, "SimulatorHID")) else None


def stamp():
    try:
        with open(os.path.join(root(), "stamp.json")) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def problem(platform=None):
    """None when Apple's parts are there for the platform (every platform when None), else why not and the fix"""
    st = stamp()
    if not st:
        return "Apple's simulator parts (SimulatorHID, CoreSimulatorBridge) are not set up: " + FIX
    if st.get("format") != FORMAT:
        return "Apple's simulator parts in %s are from an older x86Sim: %s" % (root(), FIX)
    for p in [platform] if platform else PLATFORM_DIRS:
        if not simulator_hid(p):
            return "Apple's SimulatorHID for %s is missing in %s: %s" % (p, root(), FIX)
    return None
