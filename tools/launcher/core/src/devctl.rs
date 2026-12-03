//! simctl's device settings and lifecycle for the arm64 devices (as xcrun simctl ui / status_bar / pbcopy / pbpaste /
//! erase / clone / keychain), plus language, time zone, fidelity and an app's logs (`x86sim-ctl devctl`, the MCP
//! server's sim_ui / sim_status_bar / ... / app_logs). A running device is changed through host/openurl (devctl.m:
//! what CoreSimulatorBridge does in a Mac's simulator); a device that is off gets the same preferences written into
//! its data directory (read at its next boot, as `simctl` does for a shutdown device).
//!
//! `run` is the command line (the same arguments, output, files and exit status as the former cli/libexec/devctl.py);
//! its output goes to the writers of an `Io`, so the MCP server calls it without a process.
use crate::aot::{repo_root, scratch};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const USAGE: &str = "x86Sim: simctl's device settings and lifecycle for the arm64 phones (as xcrun simctl ui / status_bar / pbcopy /
pbpaste / erase / clone / keychain), plus language, time zone, fidelity and an app's logs. A running phone is changed
through host/openurl (devctl.m: what CoreSimulatorBridge does in a Mac's simulator); a phone that is off gets the same
preferences written into its data directory (read at its next boot, as `simctl` does for a shutdown device).

  ui [appearance|content_size|increase_contrast|reduce_transparency|reduce_motion] [VALUE]
         no VALUE: print the setting(s). appearance light|dark; content_size extra-small .. extra-extra-extra-large,
         accessibility-medium .. accessibility-extra-extra-extra-large, increment, decrement; the others enabled|disabled
  status_bar override [--time T] [--dataNetwork hide|wifi|3g|4g|lte|lte-a|lte+|5g|5g+|5g-uwb|5g-uc]
         [--wifiMode searching|failed|active] [--wifiBars 0-3] [--cellularMode notSupported|searching|failed|active]
         [--cellularBars 0-4] [--operatorName NAME] [--batteryState charging|charged|discharging] [--batteryLevel 0-100]
         | status_bar clear | status_bar list          (running phone, as simctl; overrides add up until clear)
  pbcopy [--host] [TEXT]      the phone's pasteboard from TEXT, stdin, or (--host) the host clipboard
  pbpaste [--host]            print the phone's pasteboard (--host: also put it on the host clipboard)
  pbsync [--interval S]       keep the phone's pasteboard and the host clipboard the same until Ctrl-C
  keychain reset              delete every keychain item (simctl keychain reset)
  locale [--language xx[-YY]...] [--locale xx_YY]   AppleLanguages / AppleLocale (apps pick it up at their next start)
  timezone [ZONE|host]        the phone's time zone (Olson name, e.g. Europe/Paris; default the host's); next boot
  fidelity [fast|high]        fast: a 3x iPhone at 2x scale (fewer pixels to draw) + Reduce Transparency and Reduce
                              Motion; high: native scale, every effect. The scale applies at the next boot
  erase                       the phone back to a new one (simctl erase; the phone must be off)
  clone NEWNAME               a copy of the phone as a new phone (simctl clone; the phone must be off)
  applog BUNDLEID [--follow] [--relaunch] [--lines N]
                              an app's os_log (data/var/log/oslog.<exe>.*.log) and the crash report of its last run,
                              symbolicated (the translator's guest backtrace: dyld cache exports, the app's symbols)
";

pub const COMMANDS: [&str; 12] = ["ui", "status_bar", "pbcopy", "pbpaste", "pbsync", "keychain", "locale", "timezone", "fidelity", "erase", "clone", "applog"];

/// Where a command's output goes, what it reads as stdin, and when a command that runs until interrupted (pbsync,
/// applog --follow / --relaunch) stops
pub struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    pub stdin: &'a mut dyn Read,
    pub stop: &'a dyn Fn() -> bool,
}

/// A command that failed: its message (stderr) and exit status
#[derive(Debug)]
pub struct Fail {
    pub code: i32,
    pub msg: String,
}

type R<T = ()> = Result<T, Fail>;

fn die<T>(msg: impl Into<String>, code: i32) -> R<T> {
    Err(Fail { code, msg: msg.into() })
}

/// The configured device (cli/lib/config.sh's X86SIM_DEVICE): the environment's, else x86sim.env's, else var/device-a64
pub fn config_device() -> PathBuf {
    if let Some(d) = std::env::var_os("X86SIM_DEVICE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let root = repo_root();
    if let Some(v) = std::fs::read_to_string(root.join("x86sim.env")).ok().and_then(|t| {
        t.lines().rev().find_map(|l| l.trim().strip_prefix("X86SIM_DEVICE=").map(|v| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()))
    }) {
        if !v.is_empty() && !v.contains('$') {
            return PathBuf::from(v);
        }
    }
    root.join("var/device-a64")
}

/// The device as boot-a64.sh boots it (realpath -m): the paths in its data must be that one (a checkout whose var/ is a
/// symlink otherwise rewrote a clone's stores to the symlinked path)
pub fn real(dev: &Path) -> PathBuf {
    std::fs::canonicalize(dev).unwrap_or_else(|_| {
        // realpath -m: the part that exists resolved, the rest as given
        let mut p = dev.to_path_buf();
        let mut tail = vec![];
        while !p.exists() {
            let Some(n) = p.file_name().map(|n| n.to_os_string()) else { break };
            tail.push(n);
            p.pop();
        }
        let mut r = std::fs::canonicalize(&p).unwrap_or(p);
        r.extend(tail.iter().rev());
        r
    })
}

struct Ctx<'a, 'b> {
    dev: PathBuf,
    io: &'a mut Io<'b>,
}

impl Ctx<'_, '_> {
    fn data(&self) -> PathBuf {
        self.dev.join("data")
    }
    fn prefs(&self) -> PathBuf {
        self.dev.join("data/Library/Preferences")
    }
    fn out(&mut self, s: &str) {
        let _ = writeln!(self.io.out, "{s}");
    }
    fn note(&mut self, s: &str) {
        let _ = writeln!(self.io.err, "{s}");
    }
}

/// Runs devctl `cmd` with `args` on `dev`; the exit status (the failure's message written to io.err)
pub fn run(dev: &Path, cmd: &str, args: &[String], io: &mut Io) -> i32 {
    let mut c = Ctx { dev: real(dev), io };
    let r = match cmd {
        "ui" => ui(&mut c, args),
        "status_bar" => status_bar(&mut c, args),
        "pbcopy" => pbcopy(&mut c, args),
        "pbpaste" => pbpaste(&mut c, args),
        "pbsync" => pbsync(&mut c, args),
        "keychain" => keychain(&mut c, args),
        "locale" => locale(&mut c, args),
        "timezone" => timezone(&mut c, args),
        "fidelity" => fidelity(&mut c, args),
        "erase" => erase(&mut c, args),
        "clone" => clone(&mut c, args),
        "applog" => applog(&mut c, args),
        _ => die(USAGE, 2),
    };
    let _ = c.io.out.flush();
    match r {
        Ok(()) => 0,
        Err(f) => {
            // (an empty message: what failed said why already, as device-a64.py check does)
            if !f.msg.is_empty() {
                let _ = writeln!(c.io.err, "{}", f.msg);
            }
            f.code
        }
    }
}

/// `run` with its output collected, as the MCP server answers: Ok(stdout, trimmed at the end), else the error
/// (stderr, or stdout when that is empty)
pub fn run_captured(dev: &Path, cmd: &str, args: &[String], stop: &dyn Fn() -> bool) -> anyhow::Result<String> {
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let code = run(dev, cmd, args, &mut Io { out: &mut o, err: &mut e, stdin: &mut std::io::empty(), stop });
    let text = String::from_utf8_lossy(&o).trim_end().to_string();
    let err = String::from_utf8_lossy(&e).trim().to_string();
    anyhow::ensure!(code == 0, "{}", if err.is_empty() { text } else { err });
    Ok(text)
}

// ---- device state ----

fn read_proc(p: &str) -> Option<Vec<u8>> {
    std::fs::read(p).ok()
}

/// The device's launchd_sim is alive (as the launcher's Monitor finds it)
pub fn running(dev: &Path) -> bool {
    let markers: Vec<String> = [real(dev), dev.to_path_buf()].iter().map(|d| format!("/Volumes/SystemRoot{}/data/var/run/launchd_bootstrap.plist", d.display())).collect();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let p = e.file_name().to_string_lossy().into_owned();
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(comm) = read_proc(&format!("/proc/{p}/comm")) else { continue };
        if String::from_utf8_lossy(&comm).trim() != "launchd_sim" {
            continue;
        }
        let Some(cl) = read_proc(&format!("/proc/{p}/cmdline")) else { continue };
        let cl = String::from_utf8_lossy(&cl);
        if markers.iter().any(|m| cl.contains(m.as_str())) {
            return true;
        }
    }
    false
}

/// Pids of anything booting, running or stopping the device: a process whose environment names it (A64_DEVICE: the
/// launcher's boot-a64.sh, and everything boot-a64.sh starts after it exports it; a relative one resolved against the
/// process's cwd), a boot-a64.sh started without A64_DEVICE (the default device), or its launchd_sim (-1). running()
/// alone missed a device still starting (no launchd_sim yet).
pub fn boot_processes(dev: &Path) -> Vec<i64> {
    let realdev = real(dev);
    let default = real(&repo_root().join("var/device-a64"));
    // ourselves and our ancestors (a shell that exported A64_DEVICE runs this erase) are not the device
    let mut mine = std::collections::HashSet::new();
    let mut q = std::process::id() as i64;
    while q > 1 && mine.insert(q) {
        let Ok(st) = std::fs::read_to_string(format!("/proc/{q}/stat")) else { break };
        match st.rsplit_once(')').and_then(|(_, r)| r.split_whitespace().nth(1)).and_then(|x| x.parse().ok()) {
            Some(pp) => q = pp,
            None => break,
        }
    }
    let mut out = vec![];
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(p) = e.file_name().to_string_lossy().parse::<i64>() else { continue };
        if mine.contains(&p) {
            continue;
        }
        let (Some(env), Some(cmd)) = (read_proc(&format!("/proc/{p}/environ")), read_proc(&format!("/proc/{p}/cmdline"))) else { continue };
        let val = env.split(|b| *b == 0).find_map(|e| e.strip_prefix(b"A64_DEVICE=")).map(|v| String::from_utf8_lossy(v).into_owned());
        match val {
            Some(v) => {
                let mut path = PathBuf::from(&v);
                if !path.is_absolute() {
                    let Ok(cwd) = std::fs::read_link(format!("/proc/{p}/cwd")) else { continue };
                    path = cwd.join(v);
                }
                if real(&path) == realdev {
                    out.push(p);
                }
            }
            None => {
                if cmd.windows(11).any(|w| w == b"boot-a64.sh") && realdev == default {
                    out.push(p);
                }
            }
        }
    }
    if running(dev) {
        out.push(-1);
    }
    out
}

/// An exclusive flock on <device>/.lifecycle.lock while erase / clone work: boot-a64.sh refuses to start a device
/// whose lock is held (it checks after its own process exists, and erase checks for boot processes after taking the
/// lock: whichever comes second sees the other). Released when dropped.
pub struct Lifecycle {
    _lock: std::fs::File,
}

impl Lifecycle {
    pub fn take(dev: &Path, what: &str) -> Result<Lifecycle, Fail> {
        use std::os::fd::AsRawFd;
        let f = std::fs::OpenOptions::new().create(true).append(true).open(dev.join(".lifecycle.lock")).map_err(|e| Fail { code: 1, msg: format!("x86sim {what}: {e}") })?;
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return die(format!("x86sim {what}: the device is being erased or cloned already"), 1);
        }
        if !boot_processes(dev).is_empty() {
            return die(format!("x86sim {what}: stop the device first: it is running, starting or stopping (as simctl: Unable to {what} in current state: Booted)"), 1);
        }
        Ok(Lifecycle { _lock: f })
    }
}

/// The device's platform: ios, tvos, watchos or xros (its runtimes/ dir name)
pub fn platform(dev: &Path) -> &'static str {
    let p = std::fs::read_to_string(dev.join("runtime")).unwrap_or_default();
    match p.trim().split('-').next().unwrap_or("") {
        "tvos" => "tvos",
        "watchos" => "watchos",
        "xros" => "xros",
        _ => "ios",
    }
}

fn runtime_dir(dev: &Path) -> String {
    std::fs::read_to_string(dev.join("runtime")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "ios-27.2-24B8117-arm64".into())
}

// ---- host/openurl ----

/// A request to the device's host/openurl and its answer, which must say ok (else "x86sim <cmd>: <error>")
fn helper(c: &Ctx, cmd: &str, kw: Value, timeout: u64) -> R<Value> {
    let data = c.data();
    let r = match crate::openurl::request(&data, cmd, &kw, Duration::from_secs(timeout)) {
        Ok(Some(r)) => r,
        Ok(None) => return die(format!("x86sim {cmd}: no answer in {timeout} s (is the device booted? see {})", crate::openurl::log(&data).display()), 1),
        Err(e) => return die(format!("x86sim {cmd}: {e}"), 1),
    };
    check(r, cmd)
}

fn check(r: Value, what: &str) -> R<Value> {
    if !py_truthy(&r["ok"]) {
        let e = if r.get("error").is_some() { py_str(&r["error"]) } else { py_repr(&r) };
        return die(format!("x86sim {what}: {e}"), 1);
    }
    Ok(r)
}

fn need_running(c: &Ctx, what: &str) -> R {
    if !running(&c.dev) {
        return die(format!("x86sim {what}: the device is not running"), 1);
    }
    Ok(())
}

// ---- preferences plists ----

fn read_plist(c: &Ctx, name: &str) -> plist::Dictionary {
    plist::Value::from_file(c.prefs().join(name)).ok().and_then(|v| v.into_dictionary()).unwrap_or_default()
}

/// Sets keys of a preferences plist in the device's data (device off: cfprefsd reads it at the next boot); None removes
/// one. Written binary with sorted keys, as Python's plistlib wrote it.
fn edit_plist(c: &Ctx, name: &str, kv: &[(&str, Option<plist::Value>)]) -> R {
    let p = c.prefs().join(name);
    let mut d = read_plist(c, name);
    for (k, v) in kv {
        match v {
            None => {
                d.remove(k);
            }
            Some(v) => {
                d.insert(k.to_string(), v.clone());
            }
        }
    }
    d.sort_keys();
    let io = |e: &dyn std::fmt::Display| Fail { code: 1, msg: format!("x86sim: {}: {e}", p.display()) };
    std::fs::create_dir_all(c.prefs()).map_err(|e| io(&e))?;
    let tmp = PathBuf::from(format!("{}.x86sim-new", p.display()));
    plist::Value::Dictionary(d).to_file_binary(&tmp).map_err(|e| io(&e))?;
    std::fs::rename(&tmp, &p).map_err(|e| io(&e))
}

fn pl_int(v: i64) -> Option<plist::Value> {
    Some(plist::Value::Integer(v.into()))
}

/// A plist value as Python printed it (str() of what plistlib gave)
fn pl_str(v: &plist::Value) -> String {
    match v {
        plist::Value::String(s) => s.clone(),
        plist::Value::Integer(i) => i.as_signed().map(|x| x.to_string()).or_else(|| i.as_unsigned().map(|x| x.to_string())).unwrap_or_default(),
        plist::Value::Boolean(b) => if *b { "True" } else { "False" }.into(),
        plist::Value::Real(f) => crate::hid::py_float(*f),
        o => format!("{o:?}"),
    }
}

fn pl_truthy(v: Option<&plist::Value>) -> bool {
    match v {
        None => false,
        Some(plist::Value::Boolean(b)) => *b,
        Some(plist::Value::Integer(i)) => i.as_signed() != Some(0),
        Some(plist::Value::Real(f)) => *f != 0.0,
        Some(plist::Value::String(s)) => !s.is_empty(),
        Some(plist::Value::Array(a)) => !a.is_empty(),
        Some(plist::Value::Dictionary(d)) => !d.is_empty(),
        Some(plist::Value::Data(d)) => !d.is_empty(),
        Some(_) => true,
    }
}

// ---- ui ----

pub const SIZES: [&str; 12] = [
    "extra-small",
    "small",
    "medium",
    "large",
    "extra-large",
    "extra-extra-large",
    "extra-extra-extra-large",
    "accessibility-medium",
    "accessibility-large",
    "accessibility-extra-large",
    "accessibility-extra-extra-large",
    "accessibility-extra-extra-extra-large",
];
const SIZE_CAT: [&str; 12] = ["XS", "S", "M", "L", "XL", "XXL", "XXXL", "AccessibilityM", "AccessibilityL", "AccessibilityXL", "AccessibilityXXL", "AccessibilityXXXL"];

/// Dynamic Type's size name -> UIKit's content size category (UICTContentSizeCategoryL)
pub fn size_category(name: &str) -> Option<String> {
    SIZES.iter().position(|s| *s == name).map(|i| format!("UICTContentSizeCategory{}", SIZE_CAT[i]))
}

// the preferences each setting is kept in (what Apple's simulator writes: see devctl.m), for a device that is off
const AX: &str = "com.apple.Accessibility.plist";
const AX_KEYS: [(&str, &str); 3] = [("increase_contrast", "DarkenSystemColors"), ("reduce_transparency", "EnhancedBackgroundContrastEnabled"), ("reduce_motion", "ReduceMotionEnabled")];
const STYLE: &str = "com.apple.uikitservices.userInterfaceStyleMode.plist";
pub const WHATS: [&str; 5] = ["appearance", "content_size", "increase_contrast", "reduce_transparency", "reduce_motion"];
// Apple's tvOS and watchOS simulators have no appearance setting and no status bar overrides: simctl ui appearance
// prints "unsupported" and setting it, like status_bar override, fails with ENOTSUP ("Runtime does not support
// userInterfaceStyle"; Xcode 27.2). visionOS has both.
fn no_style(p: &str) -> Option<&'static str> {
    match p {
        "tvos" => Some("tvOS"),
        "watchos" => Some("watchOS"),
        _ => None,
    }
}

type State = Vec<(String, String)>;

fn ui_offline_state(c: &Ctx) -> State {
    let style = read_plist(c, STYLE);
    let dark = match style.get("UserInterfaceStyleMode") {
        Some(plist::Value::Integer(i)) => i.as_signed() == Some(2),
        Some(plist::Value::Real(f)) => *f == 2.0,
        _ => false,
    };
    let cat = read_plist(c, "com.apple.UIKit.plist").get("UIPreferredContentSizeCategoryName").map(pl_str).unwrap_or_else(|| "UICTContentSizeCategoryL".into());
    let size = SIZES.iter().find(|s| size_category(s).as_deref() == Some(cat.as_str())).map(|s| s.to_string()).unwrap_or(cat);
    let ax = read_plist(c, AX);
    let mut st = vec![("appearance".to_string(), if dark { "dark" } else { "light" }.to_string()), ("content_size".into(), size)];
    for (k, key) in AX_KEYS {
        st.push((k.into(), if pl_truthy(ax.get(key)) { "enabled" } else { "disabled" }.into()));
    }
    st
}

fn ui_set_offline(c: &Ctx, what: &str, value: &str) -> R {
    match what {
        "appearance" => {
            if !matches!(value, "light" | "dark") {
                return die("x86sim ui appearance: light or dark", 2);
            }
            edit_plist(c, STYLE, &[("UserInterfaceStyleMode", pl_int(if value == "dark" { 2 } else { 1 }))])
        }
        "content_size" => {
            let mut value = value.to_string();
            if value == "increment" || value == "decrement" {
                let cur = ui_offline_state(c).into_iter().find(|kv| kv.0 == "content_size").map(|kv| kv.1).unwrap_or_default();
                let i = SIZES.iter().position(|s| *s == cur).unwrap_or(3);
                value = SIZES[if value == "increment" { (i + 1).min(SIZES.len() - 1) } else { i.saturating_sub(1) }].to_string();
            }
            let Some(cat) = size_category(&value) else {
                return die(format!("x86sim ui content_size: one of {}, increment, decrement", SIZES.join(", ")), 2);
            };
            edit_plist(c, "com.apple.UIKit.plist", &[("UIPreferredContentSizeCategoryName", Some(plist::Value::String(cat)))])?;
            if value.starts_with("accessibility-") {
                edit_plist(c, AX, &[("LargeTextUsesExtendedRange", pl_int(1))])?;
            }
            Ok(())
        }
        w => match AX_KEYS.iter().find(|k| k.0 == w) {
            Some((_, key)) => {
                let on = match value {
                    "enabled" | "on" | "1" => 1,
                    "disabled" | "off" | "0" => 0,
                    _ => return die(format!("x86sim ui {what}: enabled or disabled"), 2),
                };
                edit_plist(c, AX, &[(key, pl_int(on))])
            }
            None => die(format!("x86sim ui: {}", WHATS.join(" | ")), 2),
        },
    }
}

fn ui(c: &mut Ctx, a: &[String]) -> R {
    let what = a.first().map(String::as_str).filter(|s| !s.is_empty());
    let value = a.get(1).map(String::as_str).filter(|s| !s.is_empty());
    if what.is_some_and(|w| !WHATS.contains(&w)) {
        return die(format!("usage: x86sim ui [{}] [VALUE]", WHATS.join("|")), 2);
    }
    let plat = platform(&c.dev);
    if what == Some("appearance") {
        if let Some(pn) = no_style(plat) {
            if value.is_some() {
                return die(format!("x86sim ui appearance: Operation not supported (the {pn} runtime does not support userInterfaceStyle, as in Apple's simulator)"), 45);
            }
            c.out("unsupported");
            return Ok(());
        }
    }
    let mut st: State;
    if running(&c.dev) {
        let r = helper(c, "ui", json!({"what": what.unwrap_or(""), "value": value.unwrap_or("")}), 30)?;
        st = WHATS.iter().filter(|k| r.get(**k).is_some()).map(|k| (k.to_string(), py_str(&r[*k]))).collect();
        if let (Some("content_size"), Some(v)) = (what, value) {
            let now = st.iter().find(|kv| kv.0 == "content_size").map(|kv| kv.1.clone());
            if v != "increment" && v != "decrement" && now.as_deref() != Some(v) {
                return die(format!("x86sim ui: content_size is {}, not {v}", now.unwrap_or_else(|| "None".into())), 1);
            }
        }
    } else {
        if let Some(v) = value {
            ui_set_offline(c, what.unwrap_or(""), v)?;
        }
        st = ui_offline_state(c);
        st.push(("note".into(), "device off: applies at its next boot".into()));
    }
    if no_style(plat).is_some() {
        match st.iter_mut().find(|kv| kv.0 == "appearance") {
            Some(kv) => kv.1 = "unsupported".into(),
            None => st.push(("appearance".into(), "unsupported".into())),
        }
    }
    if let (Some(w), None) = (what, value) {
        match st.iter().find(|kv| kv.0 == w) {
            Some(kv) => {
                let v = kv.1.clone();
                c.out(&v)
            }
            None => return die(format!("x86sim ui: the device did not report {w}"), 1),
        }
    } else if a.iter().any(|x| x == "--json") {
        let body: Vec<String> = st.iter().map(|(k, v)| format!(" {}: {}", py_json_str(k), py_json_str(v))).collect();
        c.out(&format!("{{\n{}\n}}", body.join(",\n")));
    } else {
        let t: Vec<String> = st.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        c.out(&t.join("\n"));
    }
    Ok(())
}

// ---- status bar ----

pub const SB_OPTS: [&str; 9] = ["time", "dataNetwork", "wifiMode", "wifiBars", "cellularMode", "cellularBars", "operatorName", "batteryState", "batteryLevel"];

fn status_bar(c: &mut Ctx, a: &[String]) -> R {
    let Some(action) = a.first().filter(|x| matches!(x.as_str(), "override" | "clear" | "list")) else {
        return die("usage: x86sim status_bar override [--time T] [--dataNetwork N] [--wifiMode M] [--wifiBars 0-3] [--cellularMode M] [--cellularBars 0-4] [--operatorName S] [--batteryState S] [--batteryLevel 0-100] | clear | list", 2);
    };
    if let Some(pn) = no_style(platform(&c.dev)) {
        if action == "list" {
            c.out("Current Status Bar Overrides:\n=============================");
            return Ok(());
        }
        return die(format!("x86sim status_bar: Operation not supported (no status bar overrides on {pn}, as in Apple's simulator)"), 45);
    }
    if !running(&c.dev) {
        return die("x86sim status_bar: the device is not running (overrides live in the running SpringBoard, as in Apple's simulator)", 1);
    }
    let mut kw = serde_json::Map::new();
    kw.insert("action".into(), json!(action));
    let mut rest = a[1..].iter();
    while let Some(o) = rest.next() {
        let (k, v) = o.trim_start_matches('-').split_once('=').unwrap_or((o.trim_start_matches('-'), ""));
        if !SB_OPTS.contains(&k) {
            return die(format!("x86sim status_bar: unknown option {o}"), 2);
        }
        let v = if v.is_empty() {
            match rest.next() {
                Some(v) => v.as_str(),
                None => return die(format!("x86sim status_bar: {o} needs a value"), 2),
            }
        } else {
            v
        };
        let val = if matches!(k, "wifiBars" | "cellularBars" | "batteryLevel") {
            match py_int(v) {
                Some(n) => json!(n),
                None => return die(format!("x86sim status_bar: {k}: {v:?} is not a number"), 1),
            }
        } else {
            json!(v)
        };
        kw.insert(k.into(), val);
    }
    let r = helper(c, "statusbar", Value::Object(kw), 30)?;
    if let Some(ov) = r.get("overrides").and_then(|o| o.as_object()) {
        let mut keys: Vec<&String> = ov.keys().collect();
        keys.sort();
        for k in keys {
            c.out(&format!("{k}: {}", py_str(&ov[k])));
        }
    }
    Ok(())
}

/// Python's int() of a string: surrounding space, a sign, digits (with single underscores between them)
fn py_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, d) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if d.is_empty() || d.starts_with('_') || d.ends_with('_') || d.contains("__") || !d.chars().all(|c| c.is_ascii_digit() || c == '_') {
        return None;
    }
    let n: i64 = d.replace('_', "").parse().ok()?;
    Some(if neg { -n } else { n })
}

// ---- pasteboard ----

fn which(p: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|d| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(d.join(p)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

fn host_clip_cmd(write: bool) -> R<Vec<&'static str>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) && which("wl-copy") {
        return Ok(if write { vec!["wl-copy"] } else { vec!["wl-paste", "--no-newline"] });
    }
    if which("xclip") {
        return Ok(if write { vec!["xclip", "-selection", "clipboard"] } else { vec!["xclip", "-selection", "clipboard", "-o"] });
    }
    if which("xsel") {
        return Ok(if write { vec!["xsel", "--clipboard", "--input"] } else { vec!["xsel", "--clipboard", "--output"] });
    }
    die("x86sim: no host clipboard tool (wl-clipboard, xclip or xsel)", 1)
}

fn host_get() -> R<String> {
    let cmd = host_clip_cmd(false)?;
    let mut ch = Command::new(cmd[0]).args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| Fail { code: 1, msg: format!("x86sim: {}: {e}", cmd[0]) })?;
    let mut so = ch.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let end = std::time::Instant::now() + Duration::from_secs(5);
    let st = loop {
        if let Ok(Some(st)) = ch.try_wait() {
            break st;
        }
        if std::time::Instant::now() >= end {
            let _ = ch.kill();
            let _ = ch.wait();
            return die(format!("x86sim: {} did not answer in 5 s", cmd[0]), 1);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let b = reader.join().unwrap_or_default();
    Ok(if st.success() { String::from_utf8_lossy(&b).into_owned() } else { String::new() })
}

fn host_set(s: &str) -> R {
    // wl-copy stays in the background to serve the selection: don't wait for it
    use std::os::unix::process::CommandExt;
    let cmd = host_clip_cmd(true)?;
    let mut ch = unsafe {
        Command::new(cmd[0])
            .args(&cmd[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .pre_exec(|| {
                libc::setsid();
                Ok(())
            })
            .spawn()
    }
    .map_err(|e| Fail { code: 1, msg: format!("x86sim: {}: {e}", cmd[0]) })?;
    if let Some(mut i) = ch.stdin.take() {
        let _ = i.write_all(s.as_bytes());
    }
    // reaped by whoever outlives it (a CLI exits now; a server's children are collected by its own wait loop)
    std::thread::spawn(move || ch.wait());
    Ok(())
}

fn pbcopy(c: &mut Ctx, a: &[String]) -> R {
    need_running(c, "pbcopy")?;
    // "--": everything after it is the text, even "--host"
    let (opts, text): (Vec<&String>, Vec<&String>) = match a.iter().position(|x| x == "--") {
        Some(i) => (a[..i].iter().collect(), a[i + 1..].iter().collect()),
        None => a.iter().partition(|x| *x == "--host"),
    };
    let s = if opts.iter().any(|x| *x == "--host") {
        host_get()?
    } else if !text.is_empty() {
        text.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ")
    } else {
        let mut b = Vec::new();
        let _ = c.io.stdin.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    };
    helper(c, "pasteboard", json!({"action": "set", "string": s}), 30)?;
    Ok(())
}

fn pbpaste(c: &mut Ctx, a: &[String]) -> R {
    need_running(c, "pbpaste")?;
    let r = helper(c, "pasteboard", json!({"action": "get"}), 30)?;
    let s = r["string"].as_str().unwrap_or("").to_string();
    if a.iter().any(|x| x == "--host") {
        host_set(&s)?;
    }
    let _ = c.io.out.write_all(s.as_bytes());
    let _ = c.io.out.flush();
    Ok(())
}

/// Both ways, by polling: the device's changeCount and the host clipboard's text; the newer change wins
fn pbsync(c: &mut Ctx, a: &[String]) -> R {
    need_running(c, "pbsync")?;
    let every = match a.iter().position(|x| x == "--interval") {
        Some(i) => match a.get(i + 1).and_then(|v| v.trim().parse::<f64>().ok()) {
            Some(v) => v,
            None => return die("x86sim pbsync: --interval takes seconds", 1),
        },
        None => 1.0,
    };
    let r = helper(c, "pasteboard", json!({"action": "get"}), 30)?;
    let (mut count, mut phone) = (r["changeCount"].clone(), r["string"].as_str().unwrap_or("").to_string());
    let mut host = host_get()?;
    c.note("x86sim pbsync: syncing the device's pasteboard with the host clipboard (Ctrl-C to stop)");
    loop {
        let end = std::time::Instant::now() + Duration::from_secs_f64(every.max(0.0));
        while std::time::Instant::now() < end {
            if (c.io.stop)() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50).min(end.saturating_duration_since(std::time::Instant::now())));
        }
        if (c.io.stop)() {
            return Ok(());
        }
        let h = host_get()?;
        if h != host && h != phone {
            let r = helper(c, "pasteboard", json!({"action": "set", "string": h}), 30)?;
            count = r["changeCount"].clone();
            phone = h.clone();
            host = h.clone();
            c.note(&format!("host -> device: {} chars", h.chars().count()));
            continue;
        }
        host = h;
        let n = helper(c, "pasteboard", json!({"action": "count"}), 30)?["changeCount"].clone();
        if n != count {
            let r = helper(c, "pasteboard", json!({"action": "get"}), 30)?;
            count = r["changeCount"].clone();
            if let Some(s) = r["string"].as_str() {
                if s != host {
                    host_set(s)?;
                    host = s.to_string();
                    c.note(&format!("device -> host: {} chars", s.chars().count()));
                }
                phone = s.to_string();
            }
        }
    }
}

// ---- keychain / locale / time zone ----

fn keychain(c: &mut Ctx, a: &[String]) -> R {
    if a.first().map(String::as_str) != Some("reset") {
        return die("usage: x86sim keychain reset", 2);
    }
    if running(&c.dev) {
        helper(c, "keychain", json!({}), 30)?;
    } else {
        let mut n = 0;
        let mut ents: Vec<PathBuf> = std::fs::read_dir(c.data().join("Library/Keychains")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        // glob's *: not the hidden ones
        ents.retain(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')));
        for f in ents {
            let r = if f.is_dir() && !f.is_symlink() { std::fs::remove_dir_all(&f) } else { std::fs::remove_file(&f) };
            r.map_err(|e| Fail { code: 1, msg: format!("x86sim keychain: {}: {e}", f.display()) })?;
            n += 1;
        }
        c.note(&format!("x86sim keychain: removed {n} keychain files (device off)"));
    }
    c.out("keychain reset");
    Ok(())
}

/// A language code as AppleLanguages takes it: en, fr-CA, zh-Hans
pub fn valid_language(l: &str) -> bool {
    let mut parts = l.split(['-', '_']);
    let first = parts.next().unwrap_or("");
    (2..=3).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_lowercase()) && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// A locale as AppleLocale takes it: en_US, fr_FR, sr_Latn_RS@calendar=gregorian
pub fn valid_locale(l: &str) -> bool {
    let base = l.split_once('@').map(|x| x.0).unwrap_or(l);
    let mut parts = base.split('_');
    let first = parts.next().unwrap_or("");
    (2..=3).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_lowercase()) && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn locale(c: &mut Ctx, a: &[String]) -> R {
    let (mut langs, mut loc): (Vec<String>, Option<String>) = (vec![], None);
    let usage = || die("usage: x86sim locale [--language xx[-YY][,..]] [--locale xx_YY]", 2);
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--language" | "--languages" => {
                let Some(v) = a.get(i + 1) else { return usage() };
                langs.extend(v.split(',').filter(|x| !x.is_empty()).map(String::from));
                i += 2;
            }
            "--locale" => {
                let Some(v) = a.get(i + 1) else { return usage() };
                loc = Some(v.clone());
                i += 2;
            }
            _ => return usage(),
        }
    }
    for l in &langs {
        if !valid_language(l) {
            return die(format!("x86sim locale: {} is not a language code (en, fr-CA, zh-Hans)", py_repr_str(l)), 2);
        }
    }
    if let Some(l) = loc.as_deref().filter(|l| !l.is_empty()) {
        if !valid_locale(l) {
            return die(format!("x86sim locale: {} is not a locale (en_US, fr_FR)", py_repr_str(l)), 2);
        }
    }
    let loc = loc.filter(|l| !l.is_empty());
    let (langs_now, loc_now): (Vec<String>, String);
    if running(&c.dev) {
        let mut kw = serde_json::Map::new();
        if !langs.is_empty() {
            kw.insert("languages".into(), json!(langs));
        }
        if let Some(l) = &loc {
            kw.insert("locale".into(), json!(l));
        }
        let set = !kw.is_empty();
        let r = helper(c, "globalprefs", Value::Object(kw), 30)?;
        langs_now = r["languages"].as_array().map(|v| v.iter().map(py_str).collect()).unwrap_or_default();
        loc_now = r["locale"].as_str().map(String::from).unwrap_or_default();
        if set {
            c.note("x86sim locale: set; running apps take it at their next start (SpringBoard: x86sim restart)");
        }
    } else {
        let mut kv: Vec<(&str, Option<plist::Value>)> = vec![];
        if !langs.is_empty() {
            kv.push(("AppleLanguages", Some(plist::Value::Array(langs.iter().map(|l| plist::Value::String(l.clone())).collect()))));
        }
        if let Some(l) = &loc {
            kv.push(("AppleLocale", Some(plist::Value::String(l.clone()))));
        }
        if !kv.is_empty() {
            edit_plist(c, ".GlobalPreferences.plist", &kv)?;
        }
        let gp = read_plist(c, ".GlobalPreferences.plist");
        langs_now = gp.get("AppleLanguages").and_then(|v| v.as_array()).map(|v| v.iter().map(pl_str).collect()).unwrap_or_default();
        loc_now = gp.get("AppleLocale").map(pl_str).unwrap_or_default();
    }
    c.out(&format!("languages: {}\nlocale: {loc_now}", langs_now.join(",")));
    Ok(())
}

/// The host's time zone: /etc/localtime's target below .../zoneinfo/
pub fn host_zone() -> String {
    let p = std::fs::canonicalize("/etc/localtime").unwrap_or_else(|_| PathBuf::from("/etc/localtime")).to_string_lossy().into_owned();
    match p.rfind("/zoneinfo/") {
        Some(i) => p[i + "/zoneinfo/".len()..].to_string(),
        None => p,
    }
}

fn timezone(c: &mut Ctx, a: &[String]) -> R {
    let f = c.dev.join("timezone");
    if let Some(z) = a.first() {
        if z == "host" {
            let _ = std::fs::remove_file(&f);
        } else {
            if z.starts_with(['/', '-']) || z.contains("..") || !Path::new("/usr/share/zoneinfo").join(z).is_file() {
                return die(format!("x86sim timezone: unknown zone {} (an Olson name such as Europe/Paris, or host)", py_repr_str(z)), 2);
            }
            std::fs::write(&f, format!("{z}\n")).map_err(|e| Fail { code: 1, msg: format!("x86sim timezone: {e}") })?;
        }
        if running(&c.dev) {
            c.note("x86sim timezone: applies at the device's next boot (x86sim restart)");
        }
    }
    match std::fs::read_to_string(&f) {
        Ok(t) => c.out(&format!("{} (this device's)", t.trim())),
        Err(_) => c.out(&format!("{} (the host's)", host_zone())),
    }
    Ok(())
}

// ---- fidelity ----

fn sim_env(dev: &Path) -> std::collections::HashMap<String, String> {
    std::fs::read_to_string(dev.join("sim.env")).unwrap_or_default().lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect()
}

fn fidelity(c: &mut Ctx, a: &[String]) -> R {
    let f = c.dev.join("fidelity");
    if let Some(p) = a.first() {
        if p != "fast" && p != "high" {
            return die("usage: x86sim fidelity [fast|high]", 2);
        }
        std::fs::write(&f, format!("{p}\n")).map_err(|e| Fail { code: 1, msg: format!("x86sim fidelity: {e}") })?;
        let v = if p == "fast" { "enabled" } else { "disabled" };
        if running(&c.dev) {
            for w in ["reduce_transparency", "reduce_motion"] {
                helper(c, "ui", json!({"what": w, "value": v}), 30)?;
            }
            c.note("x86sim fidelity: effects changed now; the screen scale applies at the next boot (x86sim restart)");
        } else {
            for w in ["reduce_transparency", "reduce_motion"] {
                ui_set_offline(c, w, v)?;
            }
        }
    }
    let p = std::fs::read_to_string(&f).map(|s| s.trim().to_string()).unwrap_or_else(|_| "high".into());
    let env = sim_env(&c.dev);
    let g = |k: &str| env.get(k).cloned().unwrap_or_else(|| "?".into());
    let scale = g("SIMULATOR_MAINSCREEN_SCALE");
    let scale = scale.trim_end_matches('0');
    let scale = scale.strip_suffix('.').unwrap_or(scale);
    c.out(&format!("{p} (screen {}x{} at {scale}x)", g("SIMULATOR_MAINSCREEN_WIDTH"), g("SIMULATOR_MAINSCREEN_HEIGHT")));
    Ok(())
}

// ---- erase / clone ----

fn python() -> &'static str {
    "python3"
}

/// sim.env, capabilities, LaunchDaemons for the device (mksimdevice.py, as device-a64.py create runs it)
fn regenerate(dev: &Path) -> R {
    let root = repo_root();
    let st = Command::new(python())
        .arg(root.join("cli/libexec/mksimdevice.py"))
        .arg(dev)
        .env("X86SIM_ARCH", "arm64")
        .env("X86SIM_DEVICE", dev)
        .env("X86SIM_RUNTIME", root.join("runtimes").join(runtime_dir(dev)).join("RuntimeRoot"))
        .env("X86SIM_JOBLOG", "1")
        .env_remove("X86SIM_STATE")
        .stdout(Stdio::null())
        .status();
    match st {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => die(format!("x86sim: mksimdevice.py {} failed ({s})", dev.display()), 1),
        Err(e) => die(format!("x86sim: mksimdevice.py: {e}"), 1),
    }
}

/// erase / clone act on an arm64 device's own dir only (var/device-a64*), never on another configured device
fn own_phone(c: &Ctx, what: &str) -> R {
    let base = c.dev.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !base.starts_with("device-a64") || !c.dev.join("runtime").exists() {
        return die(format!("x86sim {what}: {} is not an arm64 device (x86sim device list)", c.dev.display()), 1);
    }
    Ok(())
}

pub fn is_default(dev: &Path) -> bool {
    dev.file_name().is_some_and(|n| n == "device-a64")
}

fn erase(c: &mut Ctx, a: &[String]) -> R {
    own_phone(c, "erase")?;
    if is_default(&c.dev) && !a.iter().any(|x| x == "--force") {
        return die("x86sim erase: this is the main device (var/device-a64); add --force to erase it anyway", 1);
    }
    let _lock = Lifecycle::take(&c.dev, "erase")?;
    let dev = c.dev.clone();
    let fail = |e: std::io::Error, p: &Path| Fail { code: 1, msg: format!("x86sim erase: {}: {e}", p.display()) };
    let data = dev.join("data");
    if data.is_dir() {
        std::fs::remove_dir_all(&data).map_err(|e| fail(e, &data))?;
    }
    for f in [".home-reached", "capabilities.plist", "sim.env"] {
        let _ = std::fs::remove_file(dev.join(f));
    }
    let _ = std::fs::remove_dir_all(dev.join("LaunchDaemons"));
    regenerate(&dev)?;
    // the pre-translated code of apps that were only on this device goes at the next upkeep; prune now (best effort)
    let aot = repo_root().join("tools/launcher/target/release/x86sim-aot");
    if aot.exists() {
        let _ = Command::new(aot).arg("--device").arg(&dev).args(["app", "prune"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    c.out(&format!("erased {} (its next boot is a first boot)", dev.display()));
    Ok(())
}

/// The folder name a clone named `name` gets (device-a64-<slug>): lowercase letters and digits, '-' between, at most 24
pub fn clone_slug(name: &str) -> String {
    let mut s = String::new();
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            s.push(ch);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(24).collect();
    s.trim_matches('-').to_string()
}

/// Runs a helper script, its output passed on to ours
fn run_forward(c: &mut Ctx, cmd: &mut Command, keep_out: bool) -> std::io::Result<std::process::ExitStatus> {
    let o = cmd.stdin(Stdio::null()).output()?;
    if keep_out {
        let _ = c.io.out.write_all(&o.stdout);
    }
    let _ = c.io.err.write_all(&o.stderr);
    Ok(o.status)
}

fn clone(c: &mut Ctx, a: &[String]) -> R {
    let a = if a.first().map(String::as_str) == Some("--") { &a[1..] } else { a };
    if a.is_empty() {
        return die("usage: x86sim clone NEWNAME", 2);
    }
    let name = a.join(" ");
    own_phone(c, "clone")?;
    // as simctl clone: not a device its runtime refuses (device-a64.py check: CoreSimulator's "unavailable")
    let dev = c.dev.clone();
    let ok = run_forward(c, Command::new(python()).arg(repo_root().join("cli/libexec/arm64/device-a64.py")).arg("check").arg(&dev), true).map(|s| s.success()).unwrap_or(false);
    if !ok {
        return die("", 1);
    }
    let slug = clone_slug(&name);
    if slug.is_empty() {
        return die("x86sim clone: give the new device a name", 2);
    }
    let _lock = Lifecycle::take(&dev, "clone")?;
    let var = real(&repo_root().join("var"));
    let new = var.join(format!("device-a64-{slug}"));
    // made here (atomically: a second clone of the same name fails), then filled
    match std::fs::create_dir(&new) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return die(format!("x86sim clone: {} exists", new.display()), 1),
        Err(e) => return die(format!("x86sim clone: {}: {e}", new.display()), 1),
    }
    // reflinks: a clone costs no space until it changes; the source is never written
    let src = format!("{}/.", dev.display());
    let st = run_forward(c, Command::new("cp").args(["-a", "--reflink=auto"]).arg(&src).arg(&new), true);
    if !st.is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&new);
        return die("x86sim clone: copying failed", 1);
    }
    for x in ["var/log", "var/run", "tmp"] {
        let d = new.join("data").join(x);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).map_err(|e| Fail { code: 1, msg: format!("x86sim clone: {}: {e}", d.display()) })?;
    }
    for x in ["data/simhid.sock", "data/framebuffer.bgra", "launcher.json.lock", ".lifecycle.lock"] {
        let _ = std::fs::remove_file(new.join(x));
    }
    std::fs::write(new.join("name"), format!("{name}\n")).map_err(|e| Fail { code: 1, msg: format!("x86sim clone: {e}") })?;
    // its stores keep the source's absolute paths (lsd's csstore, FrontBoard's db): rewritten to the clone's own
    let _ = run_forward(c, Command::new(python()).arg(repo_root().join("cli/libexec/arm64/device-repath.py")).arg(&new).arg(&dev), false);
    regenerate(&new)?; // sim.env with its own paths and UDID (from its path)
    c.out(&new.display().to_string());
    Ok(())
}

// ---- app logs ----

/// (bundle path, executable) of an installed or system app, from the files (the device may be off)
pub fn app_bundle(dev: &Path, bid: &str) -> Option<(PathBuf, String)> {
    let rr = repo_root().join("runtimes").join(runtime_dir(dev)).join("RuntimeRoot");
    let apps_in = |d: PathBuf| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "app") && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect() };
    let mut cands = vec![];
    for c in std::fs::read_dir(dev.join("data/Containers/Bundle/Application")).into_iter().flatten().flatten() {
        cands.extend(apps_in(c.path()));
    }
    cands.extend(apps_in(rr.join("Applications")));
    cands.extend(apps_in(rr.join("System/Library/CoreServices")));
    for app in cands {
        let Some(info) = plist::Value::from_file(app.join("Info.plist")).ok().and_then(|v| v.into_dictionary()) else { continue };
        if info.get("CFBundleIdentifier").and_then(|v| v.as_string()) == Some(bid) {
            let exe = info.get("CFBundleExecutable").and_then(|v| v.as_string()).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| app.file_stem().unwrap_or_default().to_string_lossy().into_owned());
            return Some((app, exe));
        }
    }
    None
}

fn prefix_dir(dev: &Path) -> PathBuf {
    if let Some(p) = std::env::var_os("A64_DPREFIX").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = dev.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut sfx = base.strip_prefix("device-a64").unwrap_or("").to_string();
    if !sfx.is_empty() && !sfx.starts_with('-') {
        sfx = format!("-{sfx}");
    }
    scratch().join(format!("a64prefix{sfx}"))
}

/// Files `<dir>/<exe>.*.log` in each dir
fn logs_of(dirs: &[PathBuf], exe: &str) -> Vec<PathBuf> {
    let pre = format!("{exe}.");
    let mut v = vec![];
    for d in dirs {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(&pre) && n.ends_with(".log") && n.len() >= pre.len() + 4 && !(n.starts_with('.') && !exe.starts_with('.')) {
                v.push(e.path());
            }
        }
    }
    v
}

fn mtime(p: &Path) -> std::time::SystemTime {
    std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH)
}

fn newest_first(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    v.sort_by_key(|p| std::cmp::Reverse(mtime(p)));
    v
}

const CRASH: [&str; 5] = ["no guest handler", "SIGABRT (code", "fatal native fault", "guest fault at pc", "translator fatal: "];

/// Where the first sign of a crash is in a translator log
pub fn crash_at(txt: &str) -> Option<usize> {
    CRASH.iter().filter_map(|m| txt.find(m)).min()
}

fn translator_dirs(dev: &Path) -> Vec<PathBuf> {
    let p = prefix_dir(dev);
    vec![p.join("private/var/tmp/x86sim-a64"), p.join("private/var/tmp/x86sim-a64.prev")]
}

/// The newest translator log of `exe` (this boot's or the last one's) that records a crash
fn last_crash(dev: &Path, exe: &str) -> Option<(PathBuf, String)> {
    for p in newest_first(logs_of(&translator_dirs(dev), exe)) {
        let Ok(b) = std::fs::read(&p) else { continue };
        let txt = String::from_utf8_lossy(&b).into_owned();
        if crash_at(&txt).is_some() {
            return Some((p, txt));
        }
    }
    None
}

/// An abort_with_payload / abort_with_reason line as the translator and libsimshim log it: (namespace, code, why)
pub fn parse_abort(l: &str) -> Option<(String, String, String)> {
    let mut from = 0;
    while let Some(i) = l[from..].find("abort_with_") {
        let at = from + i;
        from = at + 1;
        let r = &l[at + "abort_with_".len()..];
        let Some(r) = r.strip_prefix("payload").or_else(|| r.strip_prefix("reason")) else { continue };
        let r = r.strip_prefix(':').unwrap_or(r);
        let Some(r) = r.strip_prefix(" namespace ") else { continue };
        let nd = r.bytes().take_while(|b| b.is_ascii_digit()).count();
        if nd == 0 {
            continue;
        }
        let (ns, r) = r.split_at(nd);
        let Some(r) = r.strip_prefix(" code ") else { continue };
        // \S+ then ": ": the code is the token before a ':' that ends it, followed by a space
        let tok_end = r.find(char::is_whitespace).unwrap_or(r.len());
        let tok = &r[..tok_end];
        if tok.len() < 2 || !tok.ends_with(':') || !r[tok_end..].starts_with(' ') {
            continue;
        }
        let code = &tok[..tok.len() - 1];
        let mut why = &r[tok_end + 1..];
        // a trailing " (lr 0x<hex>)" is not part of it
        if let Some(k) = why.rfind(" (lr 0x") {
            let hex = &why[k + " (lr 0x".len()..];
            if let Some(h) = hex.strip_suffix(')') {
                if !h.is_empty() && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    why = &why[..k];
                }
            }
        }
        return Some((ns.to_string(), code.to_string(), why.to_string()));
    }
    None
}

/// Why the newest run of `exe` that aborted did: libsimshim's records (data/var/log/x86sim-exit/<exe>.<pid>.log) and
/// the translator's process logs (dyld's halts come before libsimshim loads)
fn last_abort(dev: &Path, exe: &str) -> Option<(PathBuf, String)> {
    let mut dirs = vec![dev.join("data/var/log/x86sim-exit")];
    dirs.extend(translator_dirs(dev));
    for p in newest_first(logs_of(&dirs, exe)) {
        let Ok(b) = std::fs::read(&p) else { continue };
        let txt = String::from_utf8_lossy(&b);
        let lines: Vec<&str> = txt.lines().collect();
        // the translator's own fatal message (jit.cpp log_fatal) is why that process died: before any abort_with_*
        if let Some(f) = lines.iter().rev().find_map(|l| l.split_once("translator fatal: ").map(|x| x.1.trim())) {
            return Some((p.clone(), format!("translator: {f}")));
        }
        for l in lines.iter().rev() {
            if let Some((ns, code, why)) = parse_abort(l) {
                return Some((p.clone(), if ns == "6" { format!("dyld: {why}") } else { format!("namespace {ns} code {code}: {why}") }));
            }
        }
    }
    None
}

fn apple_reports(dev: &Path, exe: &str) -> Vec<PathBuf> {
    let d = dev.join("data/Library/Logs");
    let mut out = vec![];
    for (dir, suffix) in [("DiagnosticReports", Some(".ips")), ("DiagnosticReports", Some(".crash")), ("CrashReporter", None)] {
        for e in std::fs::read_dir(d.join(dir)).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(exe) && suffix.is_none_or(|s| n.ends_with(s)) && !(n.starts_with('.') && !exe.starts_with('.')) {
                out.push(e.path());
            }
        }
    }
    out.sort_by_key(|p| mtime(p));
    out
}

/// A time as Python's time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(t)) writes it
fn local_time(t: std::time::SystemTime) -> String {
    let s = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&s, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// Guest backtrace lines symbolicated: dyld cache addresses by the cache's exports (the nearest export below, if the
/// address is in that image's __TEXT), file addresses by the file's symbol table
pub struct Symbolizer {
    cache: Option<crate::dyldcache::Cache>,
    images: Vec<(u64, String)>,
    exports: std::collections::HashMap<u64, (Vec<(u64, String)>, Option<(u64, u64)>)>,
    files: std::collections::HashMap<String, (u64, Vec<(u64, String)>)>,
}

impl Symbolizer {
    pub fn new(runtime_root: &Path) -> Symbolizer {
        let cache = crate::dyldcache::Cache::open(runtime_root).ok();
        let mut images: Vec<(u64, String)> = cache.as_ref().map(|c| c.images.iter().map(|i| (i.addr, i.path.clone())).collect()).unwrap_or_default();
        images.sort();
        Symbolizer { cache, images, exports: Default::default(), files: Default::default() }
    }

    fn cache_sym(&mut self, a: u64) -> String {
        let Some(c) = &self.cache else { return String::new() };
        let k = self.images.partition_point(|i| i.0 <= a);
        if k == 0 {
            return String::new();
        }
        let (mh, path) = self.images[k - 1].clone();
        let (exps, text) = self.exports.entry(mh).or_insert_with(|| c.exports(mh));
        let s = exps.partition_point(|e| e.0 <= a).checked_sub(1).map(|i| &exps[i]);
        let name = path.rsplit('/').next().unwrap_or(&path);
        let inside = text.is_some_and(|(t, n)| t <= a && a < t + n);
        match s {
            Some((e, n)) if inside => format!("{name}  {n} + {}", a - e),
            _ => format!("{name}  "),
        }
    }

    fn file_sym(&mut self, path: &str, off: u64) -> String {
        let p = path.strip_prefix("/Volumes/SystemRoot").unwrap_or(path).to_string();
        let (text, syms) = self.files.entry(p.clone()).or_insert_with(|| macho_syms(Path::new(&p)));
        let vm = text.wrapping_add(off);
        let base = p.rsplit('/').next().unwrap_or(&p);
        match syms.partition_point(|s| s.0 <= vm).checked_sub(1) {
            Some(i) => format!("{base}  {} + {}", syms[i].1, vm - syms[i].0),
            None => format!("{base}  "),
        }
    }

    /// One line of a translator log: a frame ("#3 0x... cache", "lr 0x... /path+0x...") with its symbol, else as is
    pub fn line(&mut self, l: &str) -> String {
        let Some((pre, hex, rest)) = frame_parts(l) else { return l.to_string() };
        let Ok(a) = u64::from_str_radix(hex, 16) else { return l.to_string() };
        let rest_t = rest.trim_end();
        if rest_t == "cache" {
            let s = self.cache_sym(a);
            return format!("{pre}0x{hex}  {}", if s.is_empty() { "(dyld cache)".into() } else { s });
        }
        if rest_t.starts_with('/') && !rest_t.contains(char::is_whitespace) {
            if let Some(k) = rest_t.rfind("+0x") {
                let (path, off) = (&rest_t[..k], &rest_t[k + 3..]);
                if path.len() > 1 && !off.is_empty() && off.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    if let Ok(o) = u64::from_str_radix(off, 16) {
                        return format!("{pre}0x{hex}  {}", self.file_sym(path, o));
                    }
                }
            }
        }
        l.to_string()
    }
}

/// "<space>#N<space>0x<hex><space>REST" or "<space>lr<space>0x<hex><space>REST": (prefix up to 0x, hex, REST)
fn frame_parts(l: &str) -> Option<(&str, &str, &str)> {
    let t = l.trim_start();
    let lead = l.len() - t.len();
    let tag_len = if let Some(r) = t.strip_prefix('#') {
        let r2 = r.strip_prefix('-').unwrap_or(r);
        let d = r2.bytes().take_while(|b| b.is_ascii_digit()).count();
        if d == 0 {
            return None;
        }
        1 + (r.len() - r2.len()) + d
    } else if t.starts_with("lr") {
        2
    } else {
        return None;
    };
    let after = &t[tag_len..];
    let ws = after.len() - after.trim_start().len();
    if ws == 0 {
        return None;
    }
    let pre = &l[..lead + tag_len + ws];
    let r = after.trim_start().strip_prefix("0x")?;
    let h = r.bytes().take_while(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)).count();
    if h == 0 {
        return None;
    }
    let rest = &r[h..];
    let rest2 = rest.trim_start();
    if rest2.len() == rest.len() {
        return None;
    }
    Some((pre, &r[..h], rest2))
}

/// (__TEXT vmaddr, sorted [(vmaddr, name)]) of a thin or fat arm64 Mach-O, from LC_SYMTAB: defined section symbols
/// with an address, no debug entries; (0, []) when it can't be read
fn macho_syms(p: &Path) -> (u64, Vec<(u64, String)>) {
    let Ok(b) = std::fs::read(p) else { return (0, vec![]) };
    let Some((o, n)) = crate::macho::arm64_slice(&b) else { return (0, vec![]) };
    let s = &b[o..o + n];
    let Some(h) = crate::macho::Header::parse(s) else { return (0, vec![]) };
    let text = h.segments.iter().find(|g| g.name == "__TEXT").map(|g| g.vmaddr).unwrap_or(0);
    let mut syms = vec![];
    if let Some((symoff, nsyms, stroff, _)) = h.symtab {
        for k in 0..nsyms as usize {
            let e = symoff as usize + 16 * k;
            if e + 16 > s.len() {
                break;
            }
            let (sx, ty, sect, v) = (crate::macho::u32le(s, e) as usize, s[e + 4], s[e + 5], crate::macho::u64le(s, e + 8));
            if sect != 0 && ty & 0xe0 == 0 && v != 0 {
                let st = stroff as usize + sx;
                if st >= s.len() {
                    continue;
                }
                let end = s[st..].iter().position(|&c| c == 0).map(|z| st + z).unwrap_or(s.len());
                syms.push((v, String::from_utf8_lossy(&s[st..end]).into_owned()));
            }
        }
    }
    syms.sort();
    (text, syms)
}

fn applog(c: &mut Ctx, a: &[String]) -> R {
    let Some(bid) = a.first().cloned() else {
        return die("usage: x86sim logs BUNDLEID [--follow] [--relaunch] [--lines N]", 2);
    };
    let mut follow = a.iter().any(|x| x == "--follow" || x == "-f");
    let relaunch = a.iter().any(|x| x == "--relaunch");
    let n: i64 = match a.iter().position(|x| x == "--lines") {
        Some(i) => match a.get(i + 1).and_then(|v| py_int(v)) {
            Some(n) => n,
            None => return die("x86sim logs: --lines takes a number", 1),
        },
        None => 40,
    };
    let dev = c.dev.clone();
    let devname = dev.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let Some((_app, exe)) = app_bundle(&dev, &bid) else {
        return die(format!("x86sim logs: no app {bid} on {devname} (x86sim listapps)"), 1);
    };
    c.out(&format!("== {bid} ({devname}, executable {exe})"));
    // crash report of the last run that crashed
    let crash = last_crash(&dev, &exe);
    let reports = apple_reports(&dev, &exe);
    if let Some(r) = reports.last() {
        c.out(&format!("\n== crash report {}", r.display()));
        let t = String::from_utf8_lossy(&std::fs::read(r).unwrap_or_default()).into_owned();
        let skip = t.chars().count().saturating_sub(20000);
        let tail: String = t.chars().skip(skip).collect();
        let _ = c.io.out.write_all(tail.as_bytes());
    }
    if let Some((path, txt)) = &crash {
        let ps = path.display().to_string();
        let pid = ps.rsplitn(3, '.').nth(1).unwrap_or("");
        c.out(&format!("\n== crash of {exe} pid {pid}, {} (translator log {ps})", local_time(mtime(path))));
        let mut sym = Symbolizer::new(&repo_root().join("runtimes").join(runtime_dir(&dev)).join("RuntimeRoot"));
        let at = crash_at(txt).unwrap_or(0);
        let start = txt[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
        for l in txt[start..].lines().take(80) {
            let s = sym.line(l);
            c.out(&s);
        }
    } else if reports.is_empty() {
        c.out(&format!("\n== no crash recorded for {exe} (this boot or the last)"));
    }
    // why its last run that aborted did (abort_with_payload / abort_with_reason, dyld's halts)
    if let Some((apath, why)) = last_abort(&dev, &exe) {
        c.out(&format!("\n== abort reason, {} ({})\n{why}", local_time(mtime(&apath)), apath.display()));
    }
    // os_log
    let d = dev.join("data/var/log");
    let mut logs: Vec<PathBuf> = std::fs::read_dir(&d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(&format!("oslog.{exe}.")) && f.to_string_lossy().ends_with(".log")))
        .collect();
    logs.sort_by_key(|p| mtime(p));
    if relaunch {
        need_running(c, "logs --relaunch")?;
        let data = c.data();
        let r = match crate::openurl::request(&data, "launch", &json!({"bundle": bid, "env": crate::openurl::oslog_env(&data), "terminate": true}), Duration::from_secs(50)) {
            Ok(Some(r)) => check(r, "launch")?,
            Ok(None) => return die(format!("x86sim launch: no answer in 50 s (is the device booted? see {})", crate::openurl::log(&data).display()), 1),
            Err(e) => return die(format!("x86sim launch: {e}"), 1),
        };
        c.out(&format!("\n== {bid} relaunched with its os_log to a file (pid {})", py_str(&r["pid"])));
        let _ = c.io.out.flush();
        follow = true;
    } else if let Some(l) = logs.last() {
        c.out(&format!("\n== os_log {} (last {n} lines)", l.display()));
        let t = String::from_utf8_lossy(&std::fs::read(l).unwrap_or_default()).into_owned();
        let lines: Vec<&str> = t.split_inclusive('\n').collect();
        // Python's lines[-n:]: the last n; 0 and below count from the start
        let from = if n > 0 { lines.len().saturating_sub(n as usize) } else { (n.unsigned_abs() as usize).min(lines.len()) };
        for l in &lines[from..] {
            let _ = c.io.out.write_all(l.as_bytes());
        }
    } else {
        c.out(&format!("\n== no os_log file for {exe}: x86sim logs {bid} --relaunch (or x86sim launch --oslog) records it"));
    }
    if follow {
        let _ = c.io.out.flush();
        let data = c.data();
        let stop = c.io.stop;
        crate::openurl::follow_oslog(&data, Some(&exe), None, c.io.out, stop);
    }
    Ok(())
}

// ---- Python's text forms (the former script's output, kept) ----

/// Python's repr() of a str: single quotes unless it has ' and no "
pub fn py_repr_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut o = String::new();
    o.push(q);
    for ch in s.chars() {
        match ch {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..0xa0).contains(&(c as u32)) => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

/// Python's repr() of what json.loads gives
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.as_i64().map(|i| i.to_string()).or_else(|| n.as_u64().map(|u| u.to_string())).unwrap_or_else(|| crate::hid::py_float(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => py_repr_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}: {}", py_repr_str(k), py_repr(v))).collect::<Vec<_>>().join(", ")),
    }
}

/// Python's str() of what json.loads gives
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        o => py_repr(o),
    }
}

fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A JSON string as Python's json.dumps writes it (non-ASCII as \u escapes)
fn py_json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut b = [0u16; 2];
                for u in c.encode_utf16(&mut b) {
                    o.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validators() {
        for l in ["en", "fr-CA", "zh-Hans", "sr_Latn_RS", "haw"] {
            assert!(valid_language(l), "{l}");
        }
        for l in ["EN", "e", "english", "fr-", "fr--CA", "fr CA", ""] {
            assert!(!valid_language(l), "{l}");
        }
        for l in ["en_US", "fr_FR", "en", "sr_Latn_RS@calendar=gregorian", "en@x"] {
            assert!(valid_locale(l), "{l}");
        }
        for l in ["french", "en-US", "EN_us", "en_", "en__US"] {
            assert!(!valid_locale(l), "{l}");
        }
        assert_eq!(py_int(" 42 "), Some(42));
        assert_eq!(py_int("-3"), Some(-3));
        assert_eq!(py_int("1_0"), Some(10));
        assert_eq!(py_int("x"), None);
        assert_eq!(py_int("1__0"), None);
    }

    #[test]
    fn slugs_and_sizes() {
        assert_eq!(clone_slug("My Phone 2"), "my-phone-2");
        assert_eq!(clone_slug("  --Ünïcode!! "), "n-code");
        assert_eq!(clone_slug("!!!"), "");
        assert_eq!(clone_slug("a very long device name that goes on"), "a-very-long-device-name");
        assert_eq!(size_category("accessibility-large").as_deref(), Some("UICTContentSizeCategoryAccessibilityL"));
        assert_eq!(size_category("huge"), None);
    }

    #[test]
    fn abort_lines() {
        assert_eq!(
            parse_abort("x86sim: abort_with_reason namespace 1 code 0x2a: x86forms test abort: the reason (lr 0x1c9b17384)"),
            Some(("1".into(), "0x2a".into(), "x86forms test abort: the reason".into()))
        );
        assert_eq!(parse_abort("abort_with_payload: namespace 6 code 4: Library not loaded: @rpath/X"), Some(("6".into(), "4".into(), "Library not loaded: @rpath/X".into())));
        assert_eq!(parse_abort("abort_with_reason namespace x code 1: y"), None);
        assert_eq!(parse_abort("nothing here"), None);
        assert_eq!(crash_at("a\nb SIGABRT (code -6) c\nguest fault at pc"), Some(4));
    }

    #[test]
    fn frames() {
        assert_eq!(frame_parts("  #2 0x1c9b17384 cache"), Some(("  #2 ", "1c9b17384", "cache")));
        assert_eq!(frame_parts("  lr 0x7ffff589b80c /Volumes/SystemRoot/x/libsimshim.dylib+0x1234"), Some(("  lr ", "7ffff589b80c", "/Volumes/SystemRoot/x/libsimshim.dylib+0x1234")));
        assert_eq!(frame_parts("  #-1 0xab  cache  "), Some(("  #-1 ", "ab", "cache  ")));
        assert_eq!(frame_parts("  #6 0x7ffff5a82800 anon+0x7f800"), Some(("  #6 ", "7ffff5a82800", "anon+0x7f800")));
        assert_eq!(frame_parts("guest pc 0x2fff01adc"), None);
        let mut s = Symbolizer { cache: None, images: vec![], exports: Default::default(), files: Default::default() };
        assert_eq!(s.line("  #6 0x7ffff5a82800 anon+0x7f800"), "  #6 0x7ffff5a82800 anon+0x7f800");
        assert_eq!(s.line("  #2 0x1c9b17384 cache"), "  #2 0x1c9b17384  (dyld cache)");
        assert_eq!(s.line("  lr 0x10 /nonexistent/libx.dylib+0x10"), "  lr 0x10  libx.dylib  ");
    }

    #[test]
    fn python_forms() {
        assert_eq!(py_repr_str("EN"), "'EN'");
        assert_eq!(py_repr_str("it's"), "\"it's\"");
        assert_eq!(py_repr_str("a'b\"c\n"), "'a\\'b\"c\\n'");
        assert_eq!(py_repr(&json!({"ok": false, "n": 1})), "{'n': 1, 'ok': False}");
        assert_eq!(py_json_str("é\"x"), "\"\\u00e9\\\"x\"");
    }

    #[test]
    fn offline_ui_writes_plists() {
        let t = std::env::temp_dir().join(format!("x86sim-devctl-{}", std::process::id()));
        std::fs::create_dir_all(t.join("data")).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut io = Io { out: &mut out, err: &mut err, stdin: &mut std::io::empty(), stop: &|| true };
        assert_eq!(run(&t, "ui", &["appearance".into(), "dark".into()], &mut io), 0);
        assert_eq!(run(&t, "ui", &["content_size".into(), "accessibility-large".into()], &mut io), 0);
        assert_eq!(run(&t, "ui", &["content_size".into(), "increment".into()], &mut io), 0);
        assert_eq!(run(&t, "ui", &["reduce_motion".into(), "on".into()], &mut io), 0);
        assert_eq!(run(&t, "ui", &["reduce_motion".into(), "maybe".into()], &mut io), 2);
        assert_eq!(run(&t, "locale", &["--language".into(), "fr-CA,en".into(), "--locale".into(), "fr_CA".into()], &mut io), 0);
        let s = String::from_utf8(out).unwrap();
        assert!(s.ends_with(
            "appearance: dark\ncontent_size: accessibility-extra-large\nincrease_contrast: disabled\nreduce_transparency: disabled\nreduce_motion: enabled\nnote: device off: applies at its next boot\nlanguages: fr-CA,en\nlocale: fr_CA\n"
        ), "{s}");
        assert_eq!(String::from_utf8(err).unwrap(), "x86sim ui reduce_motion: enabled or disabled\n");
        let ax = plist::Value::from_file(t.join("data/Library/Preferences").join(AX)).unwrap().into_dictionary().unwrap();
        assert_eq!(ax.keys().cloned().collect::<Vec<_>>(), ["LargeTextUsesExtendedRange", "ReduceMotionEnabled"]);
        assert_eq!(std::fs::read(t.join("data/Library/Preferences").join(STYLE)).unwrap()[..8], *b"bplist00");
        std::fs::remove_dir_all(&t).unwrap();
    }
}
