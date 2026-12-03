//! simctl's device-level commands that x86Sim answers itself: getenv, logverbose, upgrade, monitor, darwinup
//! (diagnose: crate::diagnose), with Apple's output and exit statuses (Xcode 27.2's simctl; docs/PARITY.md).
use crate::aot::repo_root;
use crate::instance::{self, Instance};
use crate::simctl::{fail, sim_error, Dev, Fail, Res};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SIM_ERR: &str = "com.apple.CoreSimulator.SimError";
const DEFAULT_RT: &str = "ios-27.2-24B8117-arm64";
/// simctl's runtime identifier names (com.apple.CoreSimulator.SimRuntime.<name>-<major>-<minor>)
pub const RT_NAMES: [(&str, &str); 4] = [("ios", "iOS"), ("tvos", "tvOS"), ("watchos", "watchOS"), ("xros", "xrOS")];

/// A device's state as simctl numbers it
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Shutdown = 1,
    Booting = 2,
    Booted = 3,
    ShuttingDown = 4,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Shutdown => "Shutdown",
            State::Booting => "Booting",
            State::Booted => "Booted",
            State::ShuttingDown => "Shutting Down",
        }
    }
}

/// One /proc scan: the device folders whose launchd_sim runs, and those a boot process (its A64_DEVICE) works on
#[derive(Default)]
pub struct Scan {
    launchd: HashSet<PathBuf>,
    boot: HashSet<PathBuf>,
}

impl Scan {
    pub fn now() -> Scan {
        let mut s = Scan::default();
        let default = crate::devlife::realpath(&repo_root().join("var/device-a64"));
        let me = std::process::id().to_string();
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let pid = e.file_name().to_string_lossy().into_owned();
            if !pid.bytes().all(|b| b.is_ascii_digit()) || pid == me {
                continue;
            }
            let (Ok(comm), Ok(cmd)) = (std::fs::read_to_string(e.path().join("comm")), std::fs::read(e.path().join("cmdline"))) else { continue };
            let cmd = String::from_utf8_lossy(&cmd);
            if comm.trim() == "launchd_sim" {
                if let Some(d) = cmd.split('\0').find_map(|a| a.strip_prefix("/Volumes/SystemRoot")?.strip_suffix("/data/var/run/launchd_bootstrap.plist")) {
                    s.launchd.insert(crate::devlife::realpath(Path::new(d)));
                }
                continue;
            }
            let Ok(env) = std::fs::read(e.path().join("environ")) else { continue };
            match env.split(|b| *b == 0).find_map(|v| v.strip_prefix(b"A64_DEVICE=")) {
                Some(v) => {
                    let mut v = PathBuf::from(String::from_utf8_lossy(v).into_owned());
                    if v.is_relative() {
                        let Ok(cwd) = std::fs::read_link(e.path().join("cwd")) else { continue };
                        v = cwd.join(v);
                    }
                    s.boot.insert(crate::devlife::realpath(&v));
                }
                None if cmd.contains("boot-a64.sh") => {
                    s.boot.insert(default.clone());
                }
                None => {}
            }
        }
        s
    }

    pub fn state(&self, dev: &Path) -> State {
        let r = crate::devlife::realpath(dev);
        if self.launchd.contains(&r) {
            State::Booted
        } else if self.boot.contains(&r) {
            State::Booting
        } else {
            State::Shutdown
        }
    }
}

/// Every device (a folder with sim.env and data/), by folder
pub fn devices() -> Vec<Instance> {
    let mut v: Vec<Instance> = instance::list().into_iter().filter(|i| i.dir.join("data").is_dir()).collect();
    v.sort_by(|a, b| a.dir.cmp(&b.dir));
    v
}

/// A <device> argument as simctl takes it: UDID, name, folder, path, or "booted" (the first booted device)
pub fn find(arg: &str, scan: &Scan) -> Option<Instance> {
    if arg == "booted" {
        return devices().into_iter().find(|d| scan.state(&d.dir) == State::Booted);
    }
    crate::pairs::find_device(arg).ok().map(|d| instance::load(&d.dir))
}

/// Apple's text for a device in messages: "iOS 27.2 (24B8117) - iPhone 17 Pro"
pub fn describe(i: &Instance) -> String {
    format!("{} ({}) - {}", i.ios, i.build, i.model)
}

fn invalid_device(arg: &str) -> Fail {
    Fail { msg: format!("Invalid device: {arg}"), code: 148 }
}

/// Apple's NSError line before simctl's error ("Error Domain=... Code=... "msg" UserInfo=...")
fn refuse(code: i64, msg: &str) -> Fail {
    let f = sim_error(SIM_ERR, code, &[msg], None);
    Fail { msg: format!("Error Domain={SIM_ERR} Code={code} \"{msg}\" UserInfo={{NSLocalizedDescription={msg}}}\n{}", f.msg), code: f.code }
}

/// simctl getenv: launchd_sim's environment, the device's sim.env (boot-a64.sh hands it over), booted or not
pub fn getenv(dev: &Path, name: &str) -> Option<String> {
    let t = std::fs::read_to_string(dev.join("sim.env")).ok()?;
    let pre = format!("{name}=");
    t.lines().filter_map(|l| l.strip_prefix(&pre)).last().map(String::from)
}

// ---- logverbose: the companion daemons' and DTServiceHub's logging levels, as simctl writes them (`defaults`)

const VERBOSE: [(&str, &[(&str, &str)]); 3] = [
    ("com.apple.gizmoappd", &[("FileLoggingLevel", "7"), ("ConsoleLoggingLevel", "7")]),
    ("com.apple.companionappd", &[("FileLoggingLevel", "7"), ("ConsoleLoggingLevel", "7")]),
    ("com.apple.DTServiceHub", &[("MaxLogLevelInclusive", "5"), ("DTXPCControlServiceLog", "1"), ("DTXPCServiceControllerLog", "1")]),
];

pub const LOGVERBOSE_USAGE: &str = "enable or disable verbose logging for a device
Usage: x86sim logverbose [<device>] (enable | disable)
\t<device>         The device. If not provided all booted devices are affected.
\tenable           Enables verbose logging
\tdisable          Disables verbose logging

NOTE: You may need to reboot the affected device before logging changes will be effective.
";

/// The devices `logverbose [<device>]` acts on: the named one (booted), else every booted one
pub fn logverbose_targets(arg: Option<&str>) -> Res<Vec<Instance>> {
    let scan = Scan::now();
    let not_booted = |what: String| {
        let e = sim_error(SIM_ERR, 405, &["Invalid device state"], None);
        Fail { msg: format!("{what}\n{}", e.msg), code: e.code }
    };
    match arg {
        Some(a) => {
            let d = find(a, &scan).ok_or_else(|| invalid_device(a))?;
            if scan.state(&d.dir) != State::Booted {
                return Err(not_booted(format!("Device {} is not booted!", describe(&d))));
            }
            Ok(vec![d])
        }
        None => {
            let v: Vec<Instance> = devices().into_iter().filter(|d| scan.state(&d.dir) == State::Booted).collect();
            if v.is_empty() {
                return Err(not_booted("There are no booted devices!".into()));
            }
            Ok(v)
        }
    }
}

/// Writes (or deletes) the verbose logging preferences in a running device; Apple's line for each `defaults write`
/// that failed goes to `warn`. Applies at the next boot.
pub fn logverbose(d: &Instance, on: bool, warn: &mut dyn FnMut(String)) -> Res<()> {
    let dev = Dev::new(&d.dir);
    for (domain, keys) in VERBOSE {
        for (k, v) in keys {
            let args: Vec<String> = if on { vec!["write".into(), domain.into(), k.to_string(), v.to_string()] } else { vec!["delete".into(), domain.into(), k.to_string()] };
            let st = crate::simctl::spawn(&dev, "defaults", &args, &Default::default(), 60.0, &mut |_| {}, &mut |_| {})?;
            let code = crate::simctl::spawn_exit(st);
            if code != 0 && on {
                warn(format!("Error writing to {}, defaults exited with {code}", describe(d)));
            }
        }
    }
    Ok(())
}

// ---- upgrade

/// An installed runtime (runtimes/<platform>-<version>-<build>-arm64)
#[derive(Clone, Debug)]
pub struct Runtime {
    pub platform: &'static str,
    pub version: String,
    pub build: String,
    pub dir: String,
}

pub fn vkey(v: &str) -> Vec<u32> {
    v.split('.').filter_map(|x| x.parse().ok()).collect()
}

fn root_of(dir: &str) -> PathBuf {
    repo_root().join("runtimes").join(dir).join("RuntimeRoot")
}

/// A platform's installed runtimes, oldest first (a version's builds limited to some models after its general one)
pub fn runtimes(platform: &str) -> Vec<Runtime> {
    let mut v: Vec<(Vec<u32>, bool, Runtime)> = std::fs::read_dir(repo_root().join("runtimes"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.file_name().to_string_lossy().into_owned();
            let (p, version, build) = crate::sim::parse_runtime_dir(dir.strip_suffix("-arm64")?)?;
            (p == platform && root_of(&dir).is_dir()).then(|| Runtime { platform: p, version, build, dir })
        })
        .map(|r| (vkey(&r.version), !crate::sim::runtime_restricted_to(&root_of(&r.dir)).is_empty(), r))
        .collect();
    v.sort_by(|a, b| (&a.0, a.1, &a.2.build).cmp(&(&b.0, b.1, &b.2.build)));
    v.into_iter().map(|x| x.2).collect()
}

/// Of several runtimes, the one a device gets: the default build, else the newest general one (not limited to some
/// models), else the newest
fn general(rts: Vec<Runtime>) -> Option<Runtime> {
    let pick = |f: &dyn Fn(&Runtime) -> bool| rts.iter().filter(|r| f(r)).next_back().cloned();
    pick(&|r| r.dir == DEFAULT_RT).or_else(|| pick(&|r| crate::sim::runtime_restricted_to(&root_of(&r.dir)).is_empty())).or_else(|| rts.last().cloned())
}

/// simctl's <runtime id> (com.apple.CoreSimulator.SimRuntime.iOS-27-2), a build (24B8117) or a runtimes/ dir
pub fn runtime_for(arg: &str) -> Option<Runtime> {
    if let Some(id) = arg.strip_prefix("com.apple.CoreSimulator.SimRuntime.") {
        let mut it = id.split('-');
        let (name, major, minor) = (it.next()?, it.next()?, it.next()?);
        if it.next().is_some() || !(major.bytes().all(|b| b.is_ascii_digit()) && minor.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let plat = RT_NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name))?.0;
        let want = format!("{major}.{minor}");
        return general(runtimes(plat).into_iter().filter(|r| r.version == want).collect());
    }
    crate::sim::PLATFORMS.iter().flat_map(|p| runtimes(p)).find(|r| r.build == arg || r.dir == arg)
}

/// uuid5(NAMESPACE_URL, name), upper case (mksimdevice.py's UDID of a device folder)
pub fn uuid5_url(name: &str) -> String {
    let mut h = sha1_smol::Sha1::new();
    h.update(&[0x6b, 0xa7, 0xb8, 0x11, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8]);
    h.update(name.as_bytes());
    let mut b: [u8; 16] = h.digest().bytes()[..16].try_into().unwrap();
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    let x: String = b.iter().map(|v| format!("{v:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &x[..8], &x[8..12], &x[12..16], &x[16..20], &x[20..])
}

/// simctl upgrade: a device that is off moves to a newer OS version of its platform, its data kept (the first boot
/// migrates it). Apple's answers: the same version: nothing; booted: 405; older: 401; another platform or a model the
/// runtime refuses: 403; unknown: "Invalid runtime: X" (145).
pub fn upgrade(dev: &Path, runtime: &str) -> Res<()> {
    let real = crate::devlife::realpath(dev);
    let i = instance::load(&real);
    let new = runtime_for(runtime).ok_or_else(|| Fail { msg: format!("Invalid runtime: {runtime}"), code: 145 })?;
    if !crate::devlife::boot_processes(&real, &repo_root()).is_empty() {
        let st = Scan::now().state(&real);
        return Err(refuse(405, &format!("Unable to upgrade device in current state: {}", if st == State::Shutdown { State::Booted } else { st }.name())));
    }
    let cur = crate::devlife::runtime_dir(&real);
    if new.dir == cur {
        return Ok(());
    }
    if new.platform != i.platform || (!i.model_id.is_empty() && !crate::sim::runtime_allows(&root_of(&new.dir), &i.model_id)) {
        return Err(refuse(403, "Incompatible device"));
    }
    if vkey(&new.version) < vkey(crate::sim::parse_runtime_dir(&cur).map(|x| x.1).as_deref().unwrap_or("0")) {
        return Err(refuse(401, "Invalid runtime"));
    }
    // the device keeps its UDID: mksimdevice.py derives it from the folder's path, so it gets the path the UDID was
    // made from (a device created through a symlinked var/ has that one)
    let abs = if dev.is_absolute() { dev.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(dev) };
    let path = [abs, real.clone(), repo_root().join("var").join(real.file_name().unwrap_or_default())].into_iter().find(|p| uuid5_url(&p.to_string_lossy()) == i.udid).unwrap_or_else(|| real.clone());
    let _lock = crate::devlife::Lifecycle::take(&real, &repo_root(), "upgrade").map_err(|m| Fail { msg: m, code: 1 })?;
    let set = |rt: &str| std::fs::write(real.join("runtime.new"), format!("{rt}\n")).and_then(|_| std::fs::rename(real.join("runtime.new"), real.join("runtime")));
    set(&new.dir).map_err(|e| Fail { msg: format!("x86sim upgrade: {e}"), code: 1 })?;
    if crate::devlife::regenerate(&path, &repo_root()).is_ok_and(|s| s.success()) {
        return Ok(());
    }
    let _ = set(&cur);
    let _ = crate::devlife::regenerate(&path, &repo_root());
    fail(format!("x86sim upgrade: could not make the device's files for {}; it stays on {cur}", new.dir), 1)
}

// ---- monitor

/// The device_state steps from one polled state to the next (Apple's go Shutdown -> Booting -> Booted -> Shutting
/// Down -> Shutdown, so a step a poll missed is told too)
pub fn state_path(old: State, new: State) -> Vec<State> {
    use State::*;
    match (old, new) {
        _ if old == new => vec![],
        (Shutdown, Booted) => vec![Booting, Booted],
        (Booted, Shutdown) => vec![ShuttingDown, Shutdown],
        (ShuttingDown, Booted) => vec![Shutdown, Booting, Booted],
        (Booting, ShuttingDown) => vec![Booted, ShuttingDown],
        _ => vec![new],
    }
}

fn pairs() -> BTreeMap<String, String> {
    crate::pairs::parse(&std::fs::read_to_string(crate::pairs::store_path()).unwrap_or_default()).into_iter().map(|p| (p.id.clone(), format!("{} => ({}, {})", p.id, p.watch, p.phone))).collect()
}

/// simctl monitor: the device set's notifications as they happen (each the dictionary simctl prints), until `stop`:
/// a device_pair_added for each pair first, then devices added / removed / renamed, their states and the pairs, polled
/// every `interval`. Not here: Apple's boot-status and disk-image notifications.
pub fn monitor(interval: Duration, out: &mut dyn FnMut(Value), stop: &dyn Fn() -> bool) {
    let desc = |i: &Instance, st: State| format!("{} ({}, {}, {})", i.name, i.udid, i.ios, st.name());
    let mut prs = pairs();
    for p in prs.values() {
        out(json!({"devicePair": p, "notification": "device_pair_added"}));
    }
    let poll = |known: &BTreeMap<PathBuf, (Instance, State)>| {
        let scan = Scan::now();
        devices()
            .into_iter()
            .map(|d| {
                let mut st = scan.state(&d.dir);
                // boot processes without launchd_sim after it ran: stopping, not starting
                if st == State::Booting && known.get(&d.dir).is_some_and(|k| k.1 >= State::Booted) {
                    st = State::ShuttingDown;
                }
                (d.dir.clone(), (d, st))
            })
            .collect::<BTreeMap<_, _>>()
    };
    let mut known = poll(&BTreeMap::new());
    while !stop() {
        crate::simctl::sleep_unless(interval, stop);
        if stop() {
            break;
        }
        let now = poll(&known);
        let mut changed = false;
        for (d, (i, st)) in &now {
            match known.get(d) {
                None => {
                    out(json!({"device": desc(i, *st), "notification": "device_added"}));
                    changed = true;
                }
                Some((old, ost)) => {
                    if old.name != i.name {
                        out(json!({"device": desc(i, *ost), "new_name": i.name, "notification": "device_renamed", "prev_name": old.name}));
                        changed = true;
                    }
                    let mut prev = *ost;
                    for s in state_path(*ost, *st) {
                        out(json!({"device": desc(i, s), "new_state": s as u8, "notification": "device_state", "prev_state": prev as u8}));
                        prev = s;
                    }
                }
            }
        }
        for (d, (i, st)) in &known {
            if !now.contains_key(d) {
                // its folder is gone: told as it was last seen
                out(json!({"device": desc(i, *st), "notification": "device_removed"}));
                changed = true;
            }
        }
        if changed {
            out(json!({"notification": "availableDevices_changed"}));
        }
        let np = pairs();
        for (id, p) in &np {
            if !prs.contains_key(id) {
                out(json!({"devicePair": p, "notification": "device_pair_added"}));
            }
        }
        for (id, p) in &prs {
            if !np.contains_key(id) {
                out(json!({"devicePair": p, "notification": "device_pair_removed"}));
            }
        }
        (known, prs) = (now, np);
    }
}

// ---- darwinup

const SIMPLATFORMS: [(&str, &str, &str); 4] =
    [("iphonesimulator", "ios", "iPhoneSimulator"), ("appletvsimulator", "tvos", "AppleTVSimulator"), ("watchsimulator", "watchos", "WatchSimulator"), ("xrsimulator", "xros", "XRSimulator")];

pub const DARWINUP_USAGE: &str = "Invoke darwinup to install a root for the specified simulator runtime.\nUsage: x86sim darwinup [-fnsv] <platform> <command> [<archive> ...]";

/// simctl darwinup: Apple's internal root installer (on Apple-internal Macs only) given a runtime root. -n prints its
/// arguments as Apple's does; without -n: there is no darwinup here (Apple's simctl crashes without one).
pub fn darwinup(args: &[String]) -> Res<String> {
    let flags: String = args.iter().take_while(|a| a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| "fnsv".contains(c))).map(|a| &a[1..]).collect();
    let rest = &args[args.iter().take_while(|a| a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| "fnsv".contains(c))).count()..];
    let [plat, cmd, roots @ ..] = rest else { return fail(DARWINUP_USAGE, 2) };
    if !["install", "list", "uninstall"].contains(&cmd.as_str()) {
        return fail(DARWINUP_USAGE, 2);
    }
    let has = |c| flags.contains(c);
    let root = match SIMPLATFORMS.iter().find(|s| s.0 == plat) {
        Some((_, _, sdk)) if has('s') => Some(repo_root().join("sdks").join(format!("{sdk}.sdk"))),
        Some((_, p, _)) => general(runtimes(p)).map(|r| root_of(&r.dir)),
        None if Path::new(plat).is_dir() && !has('s') => Some(Some(Path::new(plat).join("RuntimeRoot")).filter(|r| r.is_dir()).unwrap_or_else(|| plat.into())),
        None => None,
    };
    let Some(root) = root.filter(|r| r.is_dir()) else {
        let e = sim_error("NSPOSIXErrorDomain", 2, &["The operation couldn’t be completed. Could not find the SDK root for that platform", "Could not find the SDK root for that platform"], None);
        return fail(format!("Unable to find rootPaths for platform: {plat}\n{}", e.msg), e.code);
    };
    let mut a = vec![format!("-d{}", if has('v') || has('n') { "v" } else { "" })];
    if has('f') {
        a.push("-f".into());
    }
    a.extend(["-p".into(), root.display().to_string(), cmd.clone()]);
    a.extend(roots.iter().cloned());
    if has('n') {
        return Ok(format!("Would have run darwinup with arguments: {}", a.join(" ")));
    }
    fail(format!("x86sim darwinup: there is no darwinup on this computer (Apple's root installer ships only inside Apple). A runtime's files are in {}", root.display()), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_steps() {
        use State::*;
        assert_eq!(state_path(Shutdown, Booted), [Booting, Booted]);
        assert_eq!(state_path(Booted, Shutdown), [ShuttingDown, Shutdown]);
        assert_eq!(state_path(Booting, Booting), []);
        assert_eq!(state_path(Shutdown, Booting), [Booting]);
    }

    #[test]
    fn udid_of_a_path() {
        // Python: str(uuid.uuid5(uuid.NAMESPACE_URL, "/srv/projects/x86sim/var/device-a64-rust-apps")).upper()
        assert_eq!(uuid5_url("/srv/projects/x86sim/var/device-a64-rust-apps"), "2365B724-462A-571A-AB11-3A2B212AC450");
    }
}
