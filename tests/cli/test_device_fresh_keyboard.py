#!/usr/bin/env python3
"""x86Sim: a new device does not get the base phone's keyboard state (issue #113), checked on a fake data dir (no phone
needed): device-a64.py's fresh_keyboard drops Library/Keyboard, com.apple.keyboard*.plist and <data>/hwkeyboard, and
nothing else of the copy.
    tests/cli/test_device_fresh_keyboard.py"""
import importlib.util
import os
import plistlib
import shutil
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
spec = importlib.util.spec_from_file_location("device_a64", os.path.join(ROOT, "cli/libexec/arm64/device-a64.py"))
d = importlib.util.module_from_spec(spec)
spec.loader.exec_module(d)

scratch = os.path.expanduser("~/scratch")
T = tempfile.mkdtemp(prefix="fresh-keyboard.", dir=scratch if os.path.isdir(scratch) else None)
try:
    data = os.path.join(T, "data")
    prefs = os.path.join(data, "Library/Preferences")
    os.makedirs(prefs)
    os.makedirs(os.path.join(data, "Library/Keyboard/en-dynamic.lm"))
    open(os.path.join(data, "Library/Keyboard/user_model_database.sqlite"), "wb").write(b"x")
    with open(os.path.join(prefs, "com.apple.keyboard.preferences.plist"), "wb") as f:
        plistlib.dump({"HardwareKeyboardLastSeen": True, "AutomaticMinimizationEnabled": True}, f, fmt=plistlib.FMT_BINARY)
    with open(os.path.join(prefs, "com.apple.keyboard.plist"), "wb") as f:
        plistlib.dump({"CPDidDiscover": False}, f, fmt=plistlib.FMT_BINARY)
    open(os.path.join(data, "hwkeyboard"), "w").write("connected\n")
    # kept: other preferences, the text replacement store, apps' containers
    keep = ["Library/Preferences/com.apple.Preferences.plist",
            "Library/Preferences/com.apple.textInput.keyboardServices.textReplacement.plist",
            "Containers/Data/Application/X/Library/Preferences/com.example.plist"]
    for k in keep:
        os.makedirs(os.path.dirname(os.path.join(data, k)), exist_ok=True)
        open(os.path.join(data, k), "w").write("k")

    d.fresh_keyboard(data)
    d.fresh_keyboard(data)  # a second pass (nothing left) is fine

    fails = [x for x in d.FRESH_KEYBOARD if os.path.lexists(os.path.join(data, x))]
    fails += ["lost " + k for k in keep if not os.path.exists(os.path.join(data, k))]
    for x in fails:
        print("FAIL", x)
    print("fresh keyboard: %s" % ("FAIL" if fails else "ok"))
    sys.exit(1 if fails else 0)
finally:
    shutil.rmtree(T, ignore_errors=True)
