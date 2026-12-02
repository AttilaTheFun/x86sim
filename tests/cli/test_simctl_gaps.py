"""simctl's commands that were gaps (cli/libexec/simctl.py appinfo / install_app_data / icloud_sync, simdevice.py getenv /
logverbose / upgrade / monitor / diagnose / darwinup): their output and exit statuses as Xcode 27.2's simctl gives them
(captured on a Mac, 2026-11-29). Offline: fake devices in a temporary X86SIM_ROOT, nothing runs on a phone.

Rows:
  1  nsdesc: an app's info printed as simctl appinfo prints it (Apple's WebSheet answer, its paths swapped for ours):
     keys sorted, quoting, empty / nested containers; a dictionary inside an array (Foundation's double indent)
  2  appinfo_dict: Apple's keys from host/openurl's answer + the bundle's files (CFBundleName from en.lproj
     InfoPlist~iphone.strings, SBAppTags hidden -> IsHidden, NSAppClip, a User app's BundleContainer, file URLs)
  3  exit statuses: Invalid device (148); off device: 405 -> 149 for appinfo / install_app_data / icloud_sync / logverbose
     ("Device ... is not booted!"); usage
  4  getenv: a device's variable, booted or not; a missing one "'X' not found" on stderr, exit 0; by UDID
  5  upgrade: unknown runtime "Invalid runtime: X" 145; another platform 403 -> 147; an older version 401 -> 145; the
     same version: nothing, 0
  6  monitor: device_pair_added for each pair at the start; device_added / device_renamed (the new name, as Apple's) /
     device_removed (as last seen) +
     availableDevices_changed; state steps a poll missed are told (Shutdown -> Booting -> Booted)
  7  darwinup: -n prints the arguments; an unknown platform: Apple's "Unable to find rootPaths" + NSPOSIXErrorDomain 2
  8  diagnose --no-archive --all-logs on the fake devices: the folder has each device's device.plist, sim.env and logs,
     the crash reports, x86Sim's host logs
  9  spawn's program in the simulator (runtime_program): a name in the runtime's PATH (`spawn log stream`), a path in
     the runtime's root, nothing for a missing one, a ".." path or a root outside Darling's view
"""
import json, os, plistlib, shutil, subprocess, sys, tempfile, threading, time, unittest, uuid

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LIBEXEC = os.path.join(REPO, "cli/libexec")
HAVE_RT = os.path.isdir(os.path.join(REPO, "runtimes/ios-27.2-24B8117-arm64/RuntimeRoot"))


def fake_root():
    """a temporary X86SIM_ROOT: the repo's cli/ and runtimes/, a var/ of its own"""
    r = tempfile.mkdtemp(prefix="simctlgaps-", dir=os.path.expanduser("~/scratch") if os.path.isdir(os.path.expanduser("~/scratch")) else None)
    os.symlink(os.path.join(REPO, "cli"), os.path.join(r, "cli"))
    if os.path.isdir(os.path.join(REPO, "runtimes")):
        os.symlink(os.path.realpath(os.path.join(REPO, "runtimes")), os.path.join(r, "runtimes"))
    os.makedirs(os.path.join(r, "var"))
    open(os.path.join(r, "x86sim.env"), "w").close()
    return r


def fake_device(root, name, rt="ios-27.2-24B8117-arm64", model="iPhone 17 Pro", mid="iPhone18,1"):
    d = os.path.join(root, "var", "device-a64-" + name)
    os.makedirs(os.path.join(d, "data/Library/Logs/DiagnosticReports"))
    os.makedirs(os.path.join(d, "data/var/log"))
    udid = str(uuid.uuid5(uuid.NAMESPACE_URL, d)).upper()
    with open(os.path.join(d, "sim.env"), "w") as f:
        f.write("HOME=/Volumes/SystemRoot%s/data\nSIMULATOR_UDID=%s\nSIMULATOR_MODEL_IDENTIFIER=%s\nSIMULATOR_RUNTIME_VERSION=27.2\n"
                "SIMULATOR_LEGACY_ASSET_SUFFIX=iphone\n" % (d, udid, mid))
    for n, v in (("runtime", rt), ("name", name), ("model", model)):
        with open(os.path.join(d, n), "w") as f:
            f.write(v + "\n")
    with open(os.path.join(d, "data/Library/Logs/DiagnosticReports/App-2026-11-29-101010.ips"), "w") as f:
        f.write("{}\n")
    with open(os.path.join(d, "data/var/log/com.x86sim.openurl.log"), "w") as f:
        f.write("started\n")
    return d, udid


def x86sim(root, *args, stdin=subprocess.DEVNULL):
    env = dict(os.environ, X86SIM_ROOT=root, X86SIM_CONFIG=os.path.join(root, "x86sim.env"))
    env.pop("X86SIM_DEVICE", None)
    return subprocess.run([os.path.join(REPO, "cli/x86sim")] + list(args), env=env, capture_output=True, text=True,
                          stdin=stdin, timeout=120)


sys.path.insert(0, LIBEXEC)


class Format(unittest.TestCase):
    def test_spawn_runtime_program(self):
        import simctl
        r = tempfile.mkdtemp(prefix="spawnrt-", dir=os.path.expanduser("~/scratch") if os.path.isdir(os.path.expanduser("~/scratch")) else None)
        try:
            for p in ("usr/bin/log", "bin/launchctl", "usr/libexec/testmanagerd"):
                os.makedirs(os.path.dirname(os.path.join(r, p)), exist_ok=True)
                open(os.path.join(r, p), "w").close()
            root = "/Volumes/SystemRoot" + r
            self.assertEqual(simctl.runtime_program(root, "log"), root + "/usr/bin/log")
            self.assertEqual(simctl.runtime_program(root, "launchctl"), root + "/bin/launchctl")
            self.assertEqual(simctl.runtime_program(root, "/usr/libexec/testmanagerd"), root + "/usr/libexec/testmanagerd")
            self.assertIsNone(simctl.runtime_program(root, "testmanagerd"))      # (not in PATH)
            self.assertIsNone(simctl.runtime_program(root, "nosuch"))
            self.assertIsNone(simctl.runtime_program(root, "/usr/bin/../libexec/testmanagerd"))
            self.assertIsNone(simctl.runtime_program(r, "log"))                  # (not a Darling path)
            self.assertIsNone(simctl.runtime_program("", "log"))
        finally:
            shutil.rmtree(r, ignore_errors=True)

    def test_nsdesc_websheet(self):
        import simctl
        d = {"ApplicationType": "System", "Bundle": "file:///r/iOS%2027.2.simruntime/RuntimeRoot/Applications/WebSheet.app/",
             "CFBundleDisplayName": "WebSheet", "CFBundleExecutable": "WebSheet", "CFBundleIdentifier": "com.apple.WebSheet",
             "CFBundleName": "WebSheet", "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1.0", "GroupContainers": {},
             "IsAppClip": 0, "IsDeveloperApp": 0, "IsFirstParty": 1, "IsHidden": 1, "IsRemovable": 0,
             "Path": "/r/iOS 27.2.simruntime/RuntimeRoot/Applications/WebSheet.app", "SBAppTags": ["hidden"]}
        want = """{
    ApplicationType = System;
    Bundle = "file:///r/iOS%2027.2.simruntime/RuntimeRoot/Applications/WebSheet.app/";
    CFBundleDisplayName = WebSheet;
    CFBundleExecutable = WebSheet;
    CFBundleIdentifier = "com.apple.WebSheet";
    CFBundleName = WebSheet;
    CFBundleShortVersionString = "1.0";
    CFBundleVersion = "1.0";
    GroupContainers =     {
    };
    IsAppClip = 0;
    IsDeveloperApp = 0;
    IsFirstParty = 1;
    IsHidden = 1;
    IsRemovable = 0;
    Path = "/r/iOS 27.2.simruntime/RuntimeRoot/Applications/WebSheet.app";
    SBAppTags =     (
        hidden
    );
}"""
        self.assertEqual(simctl.nsdesc(d), want)
        # Apple's monitor lines: quoted keys with '_', numbers bare; Foundation's array-of-dictionary indent
        self.assertEqual(simctl.nsdesc({"new_state": 2, "notification": "device_state"}),
                         '{\n    "new_state" = 2;\n    notification = "device_state";\n}')
        self.assertEqual(simctl.nsdesc([{"a": 1}]), "(\n        {\n        a = 1;\n    }\n)")
        self.assertEqual(simctl.nsdesc("café \"x\""), '"caf\\U00e9 \\"x\\""')
        self.assertEqual(simctl.file_url("/a/iOS 27.2.simruntime/X.app"), "file:///a/iOS%2027.2.simruntime/X.app/")

    def test_appinfo_dict(self):
        import simctl
        root = fake_root()
        try:
            d, _ = fake_device(root, "fmt")
            app = os.path.join(d, "data/Containers/Bundle/Application/AAAA/Demo.app")
            os.makedirs(os.path.join(app, "en.lproj"))
            with open(os.path.join(app, "Info.plist"), "wb") as f:
                plistlib.dump({"CFBundleIdentifier": "com.example.demo", "CFBundleName": "Plain", "SBAppTags": ["hidden"],
                               "NSAppClip": {"NSAppClipRequestEphemeralUserNotification": False}}, f, fmt=plistlib.FMT_BINARY)
            with open(os.path.join(app, "en.lproj/InfoPlist~iphone.strings"), "wb") as f:
                plistlib.dump({"CFBundleName": "Demo Local"}, f)
            dc = os.path.join(d, "data/Containers/Data/Application/BBBB")
            os.environ["X86SIM_DEVICE"] = d
            simctl.x86config._cfg = None
            simctl.x86config.load()["X86SIM_DEVICE"] = d
            info = {"ApplicationType": "User", "CFBundleIdentifier": "com.example.demo", "CFBundleDisplayName": "Demo",
                    "CFBundleExecutable": "Demo", "CFBundleVersion": "1", "Path": "/Volumes/SystemRoot" + app,
                    "DataContainer": "/Volumes/SystemRoot" + dc, "GroupContainers": {"group.example": "/Volumes/SystemRoot/g x"}}
            r = simctl.appinfo_dict(info)
            self.assertEqual(r["CFBundleName"], "Demo Local")
            self.assertEqual((r["IsHidden"], r["IsAppClip"], r["IsDeveloperApp"], r["IsFirstParty"], r["IsRemovable"]), (1, 1, 1, 0, 1))
            self.assertEqual(r["Path"], app)
            self.assertEqual(r["Bundle"], "file://%s/" % app)
            self.assertEqual(r["BundleContainer"], "file://%s/" % os.path.dirname(app))
            self.assertEqual(r["DataContainer"], "file://%s/" % dc)
            self.assertEqual(r["GroupContainers"], {"group.example": "file:///g%20x/"})
            self.assertNotIn("CFBundleShortVersionString", r)
        finally:
            os.environ.pop("X86SIM_DEVICE", None)
            simctl.x86config._cfg = None
            shutil.rmtree(root)


class Cli(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = fake_root()
        cls.dev, cls.udid = fake_device(cls.root, "gapa")
        cls.dev27, _ = fake_device(cls.root, "gapb", rt="ios-27.0-24A434-arm64")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.root)

    def test_exit_statuses(self):
        r = x86sim(self.root, "appinfo", "nope", "com.apple.mobilesafari")
        self.assertEqual((r.returncode, r.stderr.strip()), (148, "Invalid device: nope"))
        for args in (("appinfo", "gapa", "com.apple.mobilesafari"), ("install_app_data", "gapa", "/x.xcappdata"), ("icloud_sync", "gapa")):
            r = x86sim(self.root, *args)
            self.assertEqual(r.returncode, 149, args)
            self.assertEqual(r.stderr, "An error was encountered processing the command (domain=com.apple.CoreSimulator.SimError, "
                                       "code=405):\nUnable to lookup in current state: Shutdown\n", args)
        r = x86sim(self.root, "logverbose", "gapa", "enable")
        self.assertEqual(r.returncode, 149)
        self.assertTrue(r.stderr.startswith("Device iOS 27.2 (24B8117) - iPhone 17 Pro is not booted!\n"), r.stderr)
        r = x86sim(self.root, "logverbose", "enable")
        self.assertEqual(r.returncode, 149)
        self.assertTrue(r.stderr.startswith("There are no booted devices!\n"), r.stderr)
        self.assertEqual(x86sim(self.root, "logverbose", "gapa", "maybe").returncode, 2)

    def test_getenv(self):
        r = x86sim(self.root, "getenv", "gapa", "SIMULATOR_UDID")
        self.assertEqual((r.returncode, r.stdout), (0, self.udid + "\n"))
        r = x86sim(self.root, "getenv", self.udid, "HOME")
        self.assertEqual(r.stdout, "/Volumes/SystemRoot%s/data\n" % self.dev)
        r = x86sim(self.root, "getenv", "gapa", "NOPE_X")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", "'NOPE_X' not found\n"))

    @unittest.skipUnless(HAVE_RT, "no iOS 27.2 runtime in runtimes/")
    def test_upgrade_refusals(self):
        r = x86sim(self.root, "upgrade", "gapa", "com.apple.CoreSimulator.SimRuntime.iOS-99-0")
        self.assertEqual((r.returncode, r.stderr), (145, "Invalid runtime: com.apple.CoreSimulator.SimRuntime.iOS-99-0\n"))
        r = x86sim(self.root, "upgrade", "gapa", "com.apple.CoreSimulator.SimRuntime.iOS-27-2")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        if os.path.isdir(os.path.join(REPO, "runtimes/tvos-27.2-24K150-arm64/RuntimeRoot")):
            r = x86sim(self.root, "upgrade", "gapa", "com.apple.CoreSimulator.SimRuntime.tvOS-27-2")
            self.assertEqual(r.returncode, 147)
            self.assertIn("code=403):\nIncompatible device", r.stderr)
        if os.path.isdir(os.path.join(REPO, "runtimes/ios-27.0-24A434-arm64/RuntimeRoot")):
            r = x86sim(self.root, "upgrade", "gapa", "com.apple.CoreSimulator.SimRuntime.iOS-27-0")
            self.assertEqual(r.returncode, 145)
            self.assertIn("code=401):\nInvalid runtime", r.stderr)
        self.assertEqual(open(os.path.join(self.dev, "runtime")).read().strip(), "ios-27.2-24B8117-arm64")

    def test_darwinup(self):
        r = x86sim(self.root, "darwinup", "bogus", "list")
        self.assertEqual(r.returncode, 2)
        self.assertTrue(r.stderr.startswith("Unable to find rootPaths for platform: bogus\nAn error was encountered processing the "
                                            "command (domain=NSPOSIXErrorDomain, code=2):"), r.stderr)
        if HAVE_RT:
            r = x86sim(self.root, "darwinup", "-n", "iphonesimulator", "list")
            self.assertEqual(r.returncode, 0)
            self.assertRegex(r.stdout, r"^Would have run darwinup with arguments: -dv -p \S+/ios-27\.2-24B8117-arm64/RuntimeRoot list\n$")

    def test_diagnose(self):
        out = os.path.join(self.root, "diag")
        r = x86sim(self.root, "diagnose", "-b", "--no-archive", "--all-logs", "--output=" + out)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Successfully wrote files to '%s'" % out, r.stdout)
        u = os.path.join(out, self.udid)
        with open(os.path.join(u, "device.plist"), "rb") as f:
            p = plistlib.load(f)
        self.assertEqual((p["UDID"], p["name"], p["runtime"], p["state"]), (self.udid, "gapa", "com.apple.CoreSimulator.SimRuntime.iOS-27-2", 1))
        for f in ("sim.env", "var_log/com.x86sim.openurl.log", "logs/DiagnosticReports/App-2026-11-29-101010.ips"):
            self.assertTrue(os.path.isfile(os.path.join(u, f)), f)
        self.assertTrue(os.path.isfile(os.path.join(out, "DiagnosticReports/App-2026-11-29-101010.ips")))
        for f in ("diagnose.log", "x86sim_version.log", "host_version.log", "simctl_list.log", "device_set.plist"):
            self.assertTrue(os.path.isfile(os.path.join(out, f)), f)
        # the archive
        out2 = os.path.join(self.root, "diag2")
        r = x86sim(self.root, "diagnose", "--udid=" + self.udid, "--output=" + out2)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Successfully wrote simctl diagnose archive to '%s.tar.gz'" % out2, r.stdout)
        self.assertTrue(os.path.isfile(out2 + ".tar.gz") and not os.path.exists(out2))


class Monitor(unittest.TestCase):
    def test_notifications(self):
        import simdevice
        self.assertEqual(simdevice.state_path(1, 3), [2, 3])
        self.assertEqual(simdevice.state_path(3, 1), [4, 1])
        self.assertEqual(simdevice.state_path(2, 2), [])
        root = fake_root()
        try:
            with open(os.path.join(root, "var/device_pairs.json"), "w") as f:
                json.dump({"pairs": {"P1": {"companion": "PHONE", "gizmo": "WATCH", "active": True}}}, f)
            old = simdevice.VAR
            simdevice.VAR = os.path.join(root, "var")
            got = []
            t = threading.Thread(target=simdevice.monitor, args=([],), kwargs={"interval": 0.2, "ticks": 25, "out": got.append})
            t.start()
            time.sleep(0.5)
            d, udid = fake_device(root, "mon")
            time.sleep(0.6)
            with open(os.path.join(d, "name"), "w") as f:
                f.write("mon2\n")
            time.sleep(0.6)
            shutil.rmtree(d)
            t.join()
            simdevice.VAR = old
        finally:
            shutil.rmtree(root)
        kinds = [g["notification"] for g in got]
        self.assertEqual(got[0], {"devicePair": "P1 => (WATCH, PHONE)", "notification": "device_pair_added"})
        self.assertIn({"device": "mon (%s, iOS 27.2, Shutdown)" % udid, "notification": "device_added"}, got)
        # as Apple's: the device under its new name
        self.assertIn({"device": "mon2 (%s, iOS 27.2, Shutdown)" % udid, "new_name": "mon2", "notification": "device_renamed",
                       "prev_name": "mon"}, got)
        self.assertIn({"device": "mon2 (%s, iOS 27.2, Shutdown)" % udid, "notification": "device_removed"}, got)
        self.assertEqual(kinds.count("availableDevices_changed"), 3)


if __name__ == "__main__":
    unittest.main()
