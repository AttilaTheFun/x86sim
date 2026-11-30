#!/usr/bin/env python3
"""x86Sim: Apple's own simulator parts for the phones, out of the user's Xcode.xip, on Linux.

    tools/applesim/extract-applesim.py SOURCE [--out DIR]
    tools/applesim/extract-applesim.py --check [--out DIR]     exit 1 (and why) when they are missing or incomplete

SOURCE is Xcode.xip (developer.apple.com, free Apple ID; the file `x86sim dev setup sdk --xip` and `x86sim account
download-xcode` take), its Contents/Resources/Packages/XcodeSystemResources.pkg, or an unpacked Xcode.app. Xcode installs
CoreSimulator from that package; CoreSimulator.framework/Resources/Platforms/<iphoneos|appletvos|watchos|xros> holds
what its simulators run inside each device: SimulatorHID.framework (backboardd's input), CoreSimulatorBridge and its
LaunchDaemon plist, SimFramebuffer, CoreSimulatorUtilities and the dt* daemons. x86Sim's phones run these as they
are (no patch is needed today); x86Sim's own code only talks to them (host/indigohid, ...). They are Apple's: never
committed or shipped with x86Sim, each user's own Xcode gives them, into DIR (default $XDG_DATA_HOME/x86sim/applesim;
X86SIM_APPLESIM overrides), as DIR/Platforms/<platform>/... plus DIR/stamp.json (CoreSimulator's version, the source).
The .xip is read as a stream with the standard library (extract-devicetypes.py's xar / pbzx / cpio readers); the
whole archive may be read before the package turns up, a few minutes. The new tree replaces the old one at once.
"""
import importlib.util
import json
import os
import plistlib
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PKG = "Contents/Resources/Packages/XcodeSystemResources.pkg"
CS = "Library/Developer/PrivateFrameworks/CoreSimulator.framework/Versions/A/Resources/"
PLATFORMS = ("iphoneos", "appletvos", "watchos", "xros")
# what a phone needs from each platform (checked by --check, mksimdevice and the host check)
REQUIRED = ("Library/Frameworks/SimulatorHID.framework/SimulatorHID", "Library/Frameworks/SimulatorHID.framework/Info.plist",
            "usr/libexec/CoreSimulatorBridge", "Library/LaunchDaemons/com.apple.CoreSimulator.bridge.plist")
FORMAT = 1   # bump when what is extracted (or how it is patched) changes: an older tree counts as missing


def die(msg):
    sys.exit("extract-applesim: " + msg)


def readers():
    p = os.path.join(os.path.dirname(HERE), "devicetypes", "extract-devicetypes.py")
    spec = importlib.util.spec_from_file_location("extract_devicetypes", p)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def default_out():
    if os.environ.get("X86SIM_APPLESIM"):
        return os.environ["X86SIM_APPLESIM"]
    data = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    return os.path.join(data, "x86sim", "applesim")


def check(out):
    """None when out holds a complete tree of this FORMAT, else why not"""
    try:
        with open(os.path.join(out, "stamp.json")) as f:
            st = json.load(f)
    except (OSError, ValueError):
        return "no %s/stamp.json (run: x86sim dev setup sdk --xip <Xcode.xip>)" % out
    if st.get("format") != FORMAT:
        return "%s is from an older x86Sim (format %s, now %d): extract it again" % (out, st.get("format"), FORMAT)
    for p in PLATFORMS:
        for r in REQUIRED:
            if not os.path.exists(os.path.join(out, "Platforms", p, r)):
                return "%s: Platforms/%s/%s is missing" % (out, p, r)
    return None


class Tree:
    """members of the package's Payload under CoreSimulator's Resources, written below a temporary root"""

    def __init__(self, root):
        self.root, self.n, self.version = root, 0, None

    def member(self, name, mode, data):
        name = name[2:] if name.startswith("./") else name
        if not name.startswith(CS):
            return
        rel = name[len(CS):]
        if rel == "version.plist":
            self.version = plistlib.loads(data)
            return
        if not rel.startswith("Platforms/"):
            return
        p = os.path.join(self.root, rel)
        kind = mode & 0o170000
        if kind == 0o040000:
            os.makedirs(p, exist_ok=True)
            return
        os.makedirs(os.path.dirname(p), exist_ok=True)
        if kind == 0o120000:
            if not os.path.lexists(p):
                os.symlink(data.decode(), p)
        elif kind == 0o100000:
            with open(p, "wb") as f:
                f.write(data)
            os.chmod(p, mode & 0o777)
            self.n += 1


def cpio_members(r, chunks, cb):
    """every member of an odc cpio stream with its mode and contents"""
    c = r.Chunks(chunks)
    while True:
        h = c.read(76)
        if len(h) < 76 or h[:6] != b"070707":
            raise ValueError("not an odc cpio archive" if h else "cpio archive ended early")
        mode, nsize, fsize = int(h[18:24], 8), int(h[59:65], 8), int(h[65:76], 8)
        name = c.read(nsize)[:-1].decode(errors="replace")
        if name == "TRAILER!!!":
            return
        data = c.read(fsize)
        if len(data) < fsize:
            raise ValueError("cpio archive ended early")
        cb(name, mode, data)


def from_pkg(path, tree):
    r = readers()
    with open(path, "rb") as f:
        m = r.xar_members(f)
        if "Payload" not in m:
            die("%s: no Payload in the package" % path)
        cpio_members(r, r.member_stream(f, m["Payload"]), tree.member)


def from_xip(path, tree, scratch):
    r = readers()
    pkg = os.path.join(scratch, "XcodeSystemResources.pkg")
    state = {"found": False}
    with open(path, "rb") as f, open(pkg, "wb") as out:
        m = r.xar_members(f)
        if "Content" not in m:
            die("%s: no Content member (not an Xcode .xip?)" % path)

        def want(name):
            if state["found"]:
                return "stop"
            if name.endswith("/" + PKG) or name == PKG:
                state["found"] = True
                return out.write
            return None
        print("reading %s (the archive is streamed until XcodeSystemResources.pkg)" % path, file=sys.stderr)
        r.cpio(r.member_stream(f, m["Content"]), want)
    if not state["found"]:
        die("%s: no %s in it" % (path, PKG))
    from_pkg(pkg, tree)


def from_app(path, tree):
    if os.path.isfile(os.path.join(path, PKG)):
        return from_pkg(os.path.join(path, PKG), tree)
    die("%s: no %s (give the .xip or Xcode.app)" % (path, PKG))


def extract(src, out):
    parent = os.path.dirname(os.path.abspath(out)) or "."
    os.makedirs(parent, exist_ok=True)
    scratch = os.environ.get("X86SIM_SCRATCH") or os.path.expanduser("~/scratch")
    os.makedirs(scratch, exist_ok=True)
    tmp = tempfile.mkdtemp(dir=parent, prefix=".applesim.")
    try:
        tree = Tree(tmp)
        if os.path.isdir(src):
            from_app(src, tree)
        else:
            with open(src, "rb") as f:
                head = f.read(4)
            if head != b"xar!":
                die("%s: not a .xip / .pkg (xar) archive" % src)
            r = readers()
            with open(src, "rb") as f:
                names = r.xar_members(f)
            if "Content" in names:
                with tempfile.TemporaryDirectory(dir=scratch, prefix="applesim.") as s:
                    from_xip(src, tree, s)
            else:
                from_pkg(src, tree)
        if not tree.n:
            die("%s: no CoreSimulator platform files in it" % src)
        st = os.stat(src)
        stamp = {"format": FORMAT, "coresimulator": (tree.version or {}).get("CFBundleVersion"),
                 "source": os.path.abspath(src), "source_size": st.st_size, "source_mtime": int(st.st_mtime),
                 "files": tree.n, "patched": []}
        with open(os.path.join(tmp, "stamp.json"), "w") as f:
            json.dump(stamp, f, indent=1)
        why = check(tmp)
        if why:
            die(why.replace(tmp, src))
        old = out + ".old"
        if os.path.exists(out):
            shutil.rmtree(old, ignore_errors=True)
            os.rename(out, old)
        os.rename(tmp, out)
        shutil.rmtree(old, ignore_errors=True)
        return stamp
    finally:
        if os.path.exists(tmp):
            shutil.rmtree(tmp, ignore_errors=True)


def main():
    a, src, out, do_check = sys.argv[1:], None, None, False
    while a:
        o = a.pop(0)
        if o == "--out" and a:
            out = a.pop(0)
        elif o == "--check":
            do_check = True
        elif o.startswith("-") or src:
            sys.exit(__doc__)
        else:
            src = o
    out = out or default_out()
    if do_check:
        why = check(out)
        if why:
            print("Apple's simulator parts: " + why)
            sys.exit(1)
        with open(os.path.join(out, "stamp.json")) as f:
            st = json.load(f)
        print("Apple's simulator parts: CoreSimulator %s from %s (%s)" % (st.get("coresimulator"), st.get("source"), out))
        return
    if not src:
        sys.exit(__doc__)
    st = extract(src, out)
    print("Apple's simulator parts: CoreSimulator %s, %d files in %s" % (st["coresimulator"], st["files"], out))


if __name__ == "__main__":
    main()
