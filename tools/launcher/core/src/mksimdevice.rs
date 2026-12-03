//! A device's data dir and launchd setup for launchd_sim, laid out as CoreSimulator makes them on a Mac
//! (research/macref/launchd_bootstrap.xml): <device>/data, LaunchDaemons holding only the given jobs (plus the device's
//! own LaunchAngels dir inside the runtime's), capabilities.plist, data/var/run/launchd_bootstrap.plist and sim.env (the
//! environment launchd_sim starts with). The boot runs it at every boot (`x86sim-ctl mksimdevice`); device create,
//! erase, clone, saved restore and the pool run it in-process. Options come from an [`Env`] (X86SIM_* variables).
use crate::devlife::realpath;
use crate::rundir::DARLING_VIEW as DV;
use anyhow::{Context, Result};
use plist::{Dictionary, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Jobs that stay eager (RunAtLoad / KeepAlive as Apple ships them); every other job with MachServices starts at its
/// first lookup. sleepd: cold-boot BKS/XPC stability. Pineboard / Carousel / SurfBoard: tvOS's, watchOS's and
/// visionOS's SpringBoard; vhmdd, wakeboardd, RealityEnvironment put visionOS's room on the screen before anything looks
/// them up. sharingd fills its share-extension cache at start: on demand, the first share sheet had no app row.
const EAGER: [&str; 15] = [
    "com.apple.SpringBoard", "com.apple.backboardd", "com.apple.runningboardd", "com.apple.configd_sim", "com.apple.syslogd",
    "com.apple.UserEventAgent-System", "com.apple.distnoted.xpc.daemon", "com.apple.sleepd", "com.apple.Pineboard",
    "com.apple.Carousel", "com.apple.SurfBoard", "com.apple.vhmdd", "com.apple.wakeboardd", "com.apple.RealityEnvironment",
    "com.apple.sharingd",
];

/// XPC activities a plist declares that no code registers any more (iOS 27.2): launchd_sim ran them and libxpc held a
/// transaction until a check-in that never came, so searchd stayed dirty (~100 MB) for good
const STALE_ACTIVITIES: [(&str, &[&str]); 1] =
    [("com.apple.searchd", &["com.apple.searchd.loadtrial", "com.apple.searchd.defrag", "com.apple.searchd.sendmlfeedback"])];

/// dyld_sim finds the simulator root by this part of its path (every runtime's shape on a Mac)
const SIMRUNTIME_ROOT: &str = "simruntime/Contents/Resources/RuntimeRoot";

/// The environment the options are read from, in order: sim.env passes X86SIM_A64_* and a few others on in it
#[derive(Clone, Default)]
pub struct Env(Vec<(String, String)>);

impl Env {
    pub fn process() -> Env {
        Env(std::env::vars().collect())
    }

    pub fn of<'a>(vars: impl IntoIterator<Item = (&'a String, &'a String)>) -> Env {
        Env(vars.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect())
    }

    pub fn set(mut self, k: &str, v: impl AsRef<std::ffi::OsStr>) -> Env {
        let v = v.as_ref().to_string_lossy().into_owned();
        match self.0.iter_mut().find(|(n, _)| n == k) {
            Some(e) => e.1 = v,
            None => self.0.push((k.into(), v)),
        }
        self
    }

    pub fn unset(mut self, k: &str) -> Env {
        self.0.retain(|(n, _)| n != k);
        self
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }

    fn is(&self, k: &str, v: &str) -> bool {
        self.get(k) == Some(v)
    }

    fn list(&self, k: &str, sep: char) -> Vec<&str> {
        self.get(k).map(|s| s.split(sep).collect()).unwrap_or_default()
    }

    /// X86SIM_RUNTIME and X86SIM_STATE as cli/lib/config.sh settles them (environment > x86sim.env > default)
    fn config(&self) -> Result<(PathBuf, PathBuf)> {
        if let (Some(r), Some(s)) = (self.get("X86SIM_RUNTIME"), self.get("X86SIM_STATE")) {
            return Ok((r.into(), s.into()));
        }
        let cfg = crate::config::load_with(Some(&self.0.iter().cloned().collect()));
        let (r, st) = cfg.get("X86SIM_RUNTIME").zip(cfg.get("X86SIM_STATE")).context("cli/lib/config.sh gave no X86SIM_RUNTIME")?;
        Ok((r.into(), st.into()))
    }
}

/// Linux path as the simulator sees it
fn dv(p: impl AsRef<Path>) -> String {
    format!("{DV}{}", p.as_ref().display())
}

/// A plist written as XML with its keys sorted at every level (as the devices' tools always wrote them)
pub fn write_xml(path: &Path, v: impl Into<Value>) -> Result<()> {
    let mut v = v.into();
    sort_keys(&mut v);
    let mut b = vec![];
    v.to_writer_xml(&mut b)?;
    b.push(b'\n');
    std::fs::write(path, b).with_context(|| path.display().to_string())
}

pub fn write_binary(path: &Path, v: impl Into<Value>) -> Result<()> {
    let mut v = v.into();
    sort_keys(&mut v);
    v.to_file_binary(path).with_context(|| path.display().to_string())
}

fn sort_keys(v: &mut Value) {
    match v {
        Value::Dictionary(d) => {
            d.sort_keys();
            d.values_mut().for_each(sort_keys);
        }
        Value::Array(a) => a.iter_mut().for_each(sort_keys),
        _ => {}
    }
}

pub fn read_dict(path: &Path) -> Option<Dictionary> {
    Value::from_file(path).ok()?.into_dictionary()
}

fn dict<const N: usize>(kv: [(&str, Value); N]) -> Dictionary {
    kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// A value's truth as the plist's reader takes it (Enabled = 1 or YES)
fn truthy(v: &Value) -> bool {
    match v {
        Value::Boolean(b) => *b,
        Value::Integer(i) => i.as_signed() != Some(0),
        Value::Real(f) => *f != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Dictionary(d) => !d.is_empty(),
        _ => true,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Platform {
    Ios,
    Tvos,
    Watchos,
    Xros,
}

impl Platform {
    /// The runtime's platform, from its SystemVersion.plist ProductName
    pub fn of_runtime(rt: &Path) -> Platform {
        let name = read_dict(&rt.join("System/Library/CoreServices/SystemVersion.plist"))
            .and_then(|d| d.get("ProductName").and_then(Value::as_string).map(String::from))
            .unwrap_or_default();
        match name.as_str() {
            "Apple TVOS" => Platform::Tvos,
            "Watch OS" => Platform::Watchos,
            "xrOS" | "visionOS" => Platform::Xros,
            _ => Platform::Ios,
        }
    }

    pub fn key(self) -> &'static str {
        ["ios", "tvos", "watchos", "xros"][self as usize]
    }

    /// The name in SIMULATOR_VERSION_INFO, as CoreSimulator writes it
    fn version_name(self) -> &'static str {
        ["iOS", "tvOS", "watchOS", "xrOS"][self as usize]
    }
}

/// A model's device type (cli/lib/devicetypes-a64.json, from Xcode's device types) with the runtime's version
#[derive(serde::Deserialize, Clone)]
struct DevType {
    model: String,
    class: String,
    w: String,
    h: String,
    scale: String,
    pitch: String,
    suffix: String,
    json: String,
    #[serde(default)]
    platform: String,
    #[serde(skip)]
    version: String,
    #[serde(skip)]
    build: String,
    #[serde(skip)]
    name: String,
}

fn device_type(root: &Path, dev: &Path, rt: &Path) -> Result<DevType> {
    let read = |f: &str| std::fs::read_to_string(dev.join(f)).ok().map(|s| s.trim().to_string());
    let model = read("model").unwrap_or_else(|| "iPhone 17".into());
    let types: HashMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(root.join("cli/lib/devicetypes-a64.json"))?)?;
    let mut dt: DevType = serde_json::from_value(types.get(&model).cloned().with_context(|| format!("unknown model {model:?}"))?)?;
    let sv = read_dict(&rt.join("System/Library/CoreServices/SystemVersion.plist"));
    let sv = |k: &str| sv.as_ref().and_then(|d| d.get(k)).and_then(Value::as_string).map(String::from);
    (dt.version, dt.build) = match (sv("ProductVersion"), sv("ProductBuildVersion")) {
        (Some(v), Some(b)) => (v, b),
        _ => ("27.0".into(), "24A434".into()),
    };
    dt.name = read("name").map(|n| if n.is_empty() { "x86sim".into() } else { n }).unwrap_or_else(|| "x86sim".into());
    // fidelity "fast": a 3x model's screen at 2x (the same points in 4/9 of the pixels, as Apple's "at 1080p" types)
    if read("fidelity").as_deref() == Some("fast") && dt.scale.parse::<f64>().ok() == Some(3.0) {
        let two_thirds = |s: &str| (s.parse::<i64>().unwrap_or(0) * 2 / 3).to_string();
        (dt.w, dt.h) = (two_thirds(&dt.w), two_thirds(&dt.h));
        dt.scale = "2.000000".into();
        dt.pitch = format!("{:.6}", dt.pitch.parse::<f64>().unwrap_or(0.0) * 2.0 / 3.0);
    }
    Ok(dt)
}

/// launchd's {"#IfFeatureFlagEnabled": flag, "#Then": a, "#Else": b} values (also #IfFeatureFlagDisabled, #IfVariant
/// and the merged form among ordinary keys) resolved with the runtime's FeatureFlags, as the code in the simulator
/// sees them: launchd_sim judged them by the host's (none: off) and rejects #IfFeatureFlagDisabled / #IfVariant
struct Flags<'a> {
    runtime: &'a Path,
    data: &'a Path,
    domains: HashMap<(bool, String), Option<Dictionary>>,
}

const CONDS: [&str; 3] = ["#IfFeatureFlagEnabled", "#IfFeatureFlagDisabled", "#IfVariant"];

impl Flags<'_> {
    /// "Domain/flag": the device's override, else the runtime's Enabled, else on when FeatureComplete
    fn enabled(&mut self, name: &str) -> bool {
        let (dom, flag) = name.split_once('/').unwrap_or((name, ""));
        let (rt, data) = (self.runtime, self.data);
        let mut domain = |device: bool| {
            self.domains
                .entry((device, dom.to_string()))
                .or_insert_with(|| {
                    let dir = if device { data.join("Library/Preferences/FeatureFlags/Domain") } else { rt.join("System/Library/FeatureFlags/Domain") };
                    read_dict(&dir.join(format!("{dom}.plist")))
                })
                .as_ref()
                .and_then(|d| d.get(flag))
                .and_then(Value::as_dictionary)
                .cloned()
        };
        if let Some(e) = domain(true).and_then(|o| o.get("Enabled").cloned()) {
            return truthy(&e);
        }
        match domain(false) {
            Some(e) => e.get("Enabled").map(truthy).unwrap_or_else(|| e.get("DevelopmentPhase").and_then(Value::as_string) == Some("FeatureComplete")),
            None => false,
        }
    }

    fn cond(&mut self, d: &Dictionary) -> bool {
        if let Some(f) = d.get(CONDS[0]).and_then(Value::as_string) {
            return self.enabled(f);
        }
        if let Some(f) = d.get(CONDS[1]).and_then(Value::as_string) {
            return !self.enabled(f);
        }
        false // #IfVariant (HasInternalContent, ...): a customer build has none
    }

    fn resolve(&mut self, v: Value) -> Value {
        match v {
            Value::Dictionary(d) if CONDS.iter().any(|c| d.contains_key(c)) => {
                let branch = d.get(if self.cond(&d) { "#Then" } else { "#Else" }).cloned().unwrap_or(Value::Boolean(false));
                let rest: Dictionary = d.into_iter().filter(|(k, _)| !k.starts_with('#')).collect();
                if rest.is_empty() {
                    return self.resolve(branch);
                }
                let mut out = self.resolve(Value::Dictionary(rest));
                if let (Some(o), Value::Dictionary(b)) = (out.as_dictionary_mut(), branch) {
                    if let Value::Dictionary(b) = self.resolve(Value::Dictionary(b)) {
                        o.extend(b);
                    }
                }
                out
            }
            Value::Dictionary(d) => Value::Dictionary(
                d.into_iter()
                    .filter_map(|(k, x)| {
                        let conditional = x.as_dictionary().is_some_and(|x| CONDS.iter().any(|c| x.contains_key(c)));
                        let r = self.resolve(x);
                        // a conditional key whose branch is false ("#Else": false, or no #Else) is left out
                        (!(conditional && r == Value::Boolean(false))).then_some((k, r))
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| self.resolve(x)).collect()),
            v => v,
        }
    }
}

/// A job argument: a runtime job's label, or `label=program[|arg|...|mach:<service>|env:K=V|load]`, a RunAtLoad job
/// running one of our programs (mach: entries are its MachServices, which make it on demand unless `load`)
enum Job<'a> {
    Runtime(&'a str),
    Ours { label: &'a str, program: &'a str, args: Vec<&'a str>, mach: Vec<&'a str>, env: Vec<(&'a str, &'a str)>, load: bool },
}

impl<'a> Job<'a> {
    fn parse(s: &'a str) -> Job<'a> {
        let Some((label, spec)) = s.split_once('=') else { return Job::Runtime(s) };
        let mut parts = spec.split('|');
        let program = parts.next().unwrap_or_default();
        let (mut args, mut mach, mut env, mut load) = (vec![], vec![], vec![], false);
        for p in parts {
            if let Some(m) = p.strip_prefix("mach:") {
                mach.push(m);
            } else if let Some(kv) = p.strip_prefix("env:") {
                let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                env.retain(|(n, _)| *n != k);
                env.push((k, v));
            } else if p == "load" {
                load = true;
            } else {
                args.push(p);
            }
        }
        Job::Ours { label, program, args, mach, env, load }
    }
}

/// Everything one run needs
struct Ctx<'a> {
    env: &'a Env,
    root: PathBuf,
    dev: PathBuf,
    data: PathBuf,
    runtime: PathBuf,
    platform: Platform,
    /// "/.." enough times that xpcproxy_sim's RuntimeRoot + program climbs back to /
    climb: String,
}

impl Ctx<'_> {
    /// The build of one of our in-simulator programs for this platform (host/<name>/... -> host/<name>/arm64[-<os>]/...),
    /// if it exists: dyld_sim loads only Mach-Os built for its own platform
    fn host_path(&self, rel: &str) -> Option<PathBuf> {
        let mut it = rel.splitn(3, '/');
        let (a, b, rest) = (it.next()?, it.next()?, it.next()?);
        let arch = if self.platform == Platform::Ios { "arm64".to_string() } else { format!("arm64-{}", self.platform.key()) };
        Some(self.root.join(a).join(b).join(arch).join(rest)).filter(|p| p.exists())
    }

    fn program(&self, p: &Path) -> String {
        format!("{}{}", self.climb, dv(p))
    }

    fn log(&self, label: &str) -> Value {
        dv(self.data.join(format!("var/log/{label}.log"))).into()
    }
}

/// The device's frame ring as the guest sees it: $SIMFB_RING, else the phone's own ring in the run dir
fn frame_ring(env: &Env, dev: &Path) -> String {
    match env.get("SIMFB_RING") {
        Some(r) if !r.is_empty() => r.into(),
        _ => dv(crate::rundir::run_dir().join(crate::rundir::ring_name(&dev.file_name().unwrap_or_default().to_string_lossy()))),
    }
}

/// webinspectord's debugger socket (host path) next to the frame ring (the launcher's rwi.rs looks there)
fn rwi_socket(ring: &str, udid: &str) -> PathBuf {
    Path::new(ring.strip_prefix(DV).unwrap_or(ring)).with_file_name(format!("x86sim-rwi-{udid}.sock"))
}

/// The host's network configuration as a Mac's configd publishes it (keys -> values; host/netconfig loads it into
/// com.x86sim.host-configd, whose store configd_sim's SimulatorSupport mirrors): the interface of the IPv4 default
/// route with the lowest metric
fn host_network() -> Dictionary {
    let ip = |a: &[&str]| -> Vec<serde_json::Value> {
        let o = std::process::Command::new("ip").arg("-j").args(a).output().map(|o| o.stdout).unwrap_or_default();
        serde_json::from_slice(&o).unwrap_or_default()
    };
    let mut keys = Dictionary::new();
    let route = ip(&["-4", "route", "show", "default"]).into_iter().filter(|r| r["gateway"].is_string()).min_by_key(|r| r["metric"].as_u64().unwrap_or(0));
    let ifname = route.as_ref().and_then(|r| r["dev"].as_str()).map(String::from);
    if let (Some(r), Some(ifn)) = (&route, &ifname) {
        let (mut a4, mut m4, mut a6, mut p6) = (vec![], vec![], vec![], vec![]);
        for a in ip(&["addr", "show", "dev", ifn]).iter().flat_map(|i| i["addr_info"].as_array().cloned().unwrap_or_default()) {
            let (local, len) = (a["local"].as_str().unwrap_or_default().to_string(), a["prefixlen"].as_u64().unwrap_or(0));
            match a["family"].as_str() {
                Some("inet") => {
                    a4.push(Value::from(local));
                    m4.push(Value::from(std::net::Ipv4Addr::from(u32::MAX.checked_shl(32 - len as u32).unwrap_or(0)).to_string()));
                }
                Some("inet6") if a["scope"] == "global" => {
                    a6.push(Value::from(local));
                    p6.push(Value::from(len));
                }
                _ => {}
            }
        }
        let (mut dns, mut search) = (vec![], vec![]);
        for l in std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default().lines() {
            let mut w = l.split_whitespace();
            match w.next() {
                Some("nameserver") => dns.extend(w.next().map(Value::from)),
                Some("search" | "domain") => search.extend(w.map(Value::from)),
                _ => {}
            }
        }
        let sid = uuid5_url(format!("x86sim-net-{ifn}").as_bytes());
        let (svc, st, i) = (format!("Setup:/Network/Service/{sid}"), format!("State:/Network/Service/{sid}"), format!("State:/Network/Interface/{ifn}"));
        let eth = || Value::from("Ethernet");
        let mut sdns = dict([("ServerAddresses", dns.into())]);
        if !search.is_empty() {
            sdns.insert("SearchDomains".into(), search.into());
        }
        let router = Value::from(r["gateway"].as_str().unwrap_or_default());
        for (k, v) in [
            ("Setup:/Network/Global/IPv4".into(), dict([("ServiceOrder", vec![Value::from(sid.clone())].into())])),
            (svc.clone(), dict([("UserDefinedName", eth())])),
            (format!("{svc}/Interface"), dict([("DeviceName", ifn.as_str().into()), ("Hardware", eth()), ("Type", eth()), ("UserDefinedName", eth())])),
            (format!("{svc}/IPv4"), dict([("ConfigMethod", "DHCP".into())])),
            (format!("{svc}/IPv6"), dict([("ConfigMethod", "Automatic".into())])),
            (format!("{svc}/DNS"), Dictionary::new()),
            (format!("{st}/IPv4"), dict([("Addresses", a4.clone().into()), ("SubnetMasks", m4.clone().into()), ("Router", router), ("InterfaceName", ifn.as_str().into())])),
            (format!("{st}/DNS"), sdns),
            (format!("{i}/Link"), dict([("Active", true.into())])),
            (format!("{i}/IPv4"), dict([("Addresses", a4.into()), ("SubnetMasks", m4.into())])),
        ] {
            keys.insert(k, v.into());
        }
        if !a6.is_empty() {
            keys.insert(format!("{st}/IPv6"), dict([("Addresses", a6.clone().into()), ("PrefixLength", p6.clone().into()), ("InterfaceName", ifn.as_str().into())]).into());
            keys.insert(format!("{i}/IPv6"), dict([("Addresses", a6.into()), ("PrefixLength", p6.into())]).into());
        }
    }
    // configd's InterfaceNamer: when it named the interfaces and found them quiet (CFAbsoluteTime strings).
    // SCNetworkInterfaceCopyAll() waits for *QUIET* with no timeout of its own: without it MultipeerConnectivity hung.
    let now = Value::from(format!("{:.6}", crate::services::now() - 978307200.0));
    let mut namer = dict([("*START*", now.clone()), ("*STACK*", now.clone()), ("*QUIET*", now.clone()), ("*QUIET&NAMED*", now.clone())]);
    if let Some(ifn) = ifname {
        namer.insert(ifn, now);
    }
    keys.insert("Plugin:InterfaceNamer".into(), namer.into());
    keys
}

/// CoreSimulator's device UDID: a name-based UUID (v5, URL namespace) of the device's resolved path
pub fn udid(dev: &Path) -> String {
    uuid5_url(dev.as_os_str().as_encoded_bytes())
}

/// uuid5(NAMESPACE_URL, name), upper case
pub fn uuid5_url(name: &[u8]) -> String {
    const URL_NS: [u8; 16] = [0x6b, 0xa7, 0xb8, 0x11, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8];
    let mut h = sha1_smol::Sha1::new();
    h.update(&URL_NS);
    h.update(name);
    let mut b: [u8; 16] = h.digest().bytes()[..16].try_into().unwrap_or_default();
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    let x: String = b.iter().map(|v| format!("{v:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &x[..8], &x[8..12], &x[12..16], &x[16..20], &x[20..])
}

/// A RuntimeRoot that is a plain directory has no ".simruntime/Contents/Resources/RuntimeRoot" in its real path, so
/// dyld_sim strips no root and CFBundle finds no executable for cache-only bundles (accessibility, WebKit: #94). Moves
/// such a directory to where a download puts it and links RuntimeRoot there; paths through RuntimeRoot keep working.
fn runtime_root_shape(runtime: &Path) {
    let real = realpath(runtime);
    if real.to_string_lossy().ends_with(SIMRUNTIME_ROOT) {
        return;
    }
    let rt = real.parent().unwrap_or(Path::new("/")).to_path_buf();
    let bundle = format!("{}.simruntime", rt.file_name().unwrap_or_default().to_string_lossy());
    let rel = Path::new("extracted/Library/Developer/CoreSimulator/Profiles/Runtimes").join(bundle).join("Contents/Resources/RuntimeRoot");
    let dst = rt.join(&rel);
    let warn = |why: &str| eprintln!("  warning: {} {why}: apps will not find the cache's accessibility bundles or WebKit (dyld_sim looks for {SIMRUNTIME_ROOT})", real.display());
    if real.file_name().is_none_or(|n| n != "RuntimeRoot") || dst.symlink_metadata().is_ok() {
        return warn("is not in a .simruntime bundle");
    }
    let moved = std::fs::create_dir_all(dst.parent().unwrap_or(&rt)).and_then(|_| std::fs::rename(&real, &dst)).and_then(|_| std::os::unix::fs::symlink(&rel, &real));
    match moved {
        Ok(()) => eprintln!("  runtime root moved into {} (dyld_sim needs a .simruntime bundle path)", rel.display()),
        Err(e) => warn(&format!("could not be moved into a .simruntime bundle ({e})")),
    }
}

/// Copies what `from` has into `to`, leaving files `to` already has (contents, mode and times, as the runtime has them)
fn copy_missing(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_missing(&src, &dst)?;
        } else if dst.symlink_metadata().is_err() {
            std::fs::copy(&src, &dst)?;
            let md = std::fs::metadata(&src)?;
            std::fs::File::options().write(true).open(&dst)?.set_times(std::fs::FileTimes::new().set_accessed(md.accessed()?).set_modified(md.modified()?))?;
        }
    }
    Ok(())
}

/// The device's language and region (AppleLanguages + AppleLocale, which CoreSimulator writes into a new device), from
/// the Linux locale: without them the locale was en_001 and region-dependent API failed
fn locale(env: &Env) -> String {
    let loc = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| env.get(k)).find(|v| !v.is_empty()).unwrap_or("");
    let loc = loc.split(['.', '@']).next().unwrap_or("");
    let ok = loc.split_once('_').is_some_and(|(l, r)| (2..=3).contains(&l.len()) && l.bytes().all(|c| c.is_ascii_lowercase()) && r.len() == 2 && r.bytes().all(|c| c.is_ascii_uppercase()));
    if ok { loc.into() } else { "en_US".into() }
}

/// The data dir's first-boot contents and per-boot fixes (sample content, Siri's language, the device's locale)
fn prepare_data(c: &Ctx) -> Result<()> {
    let data = &c.data;
    for d in ["tmp", "var/run", "var/db", "var/log", "Library/Preferences", "Library/Logs", "Library/Application Support/Simulator", "Library/LaunchDaemons",
        // Automation Mode's state folder (CoreSimulator makes it): without it UI tests on a watch lost the app
        "var/db/com.apple.dt.automationmode"]
    {
        std::fs::create_dir_all(data.join(d))?;
    }
    std::fs::OpenOptions::new().create(true).append(true).open(data.join("var/run/memory_warning_simulation"))?;
    // the runtime's sample content (photos, contacts), copied into a new or erased device; the marker keeps a device
    // whose user deleted them from getting them back
    let sample = realpath(&c.runtime).join("../SampleContent");
    let marker = data.join("Library/.x86sim-samplecontent");
    if sample.is_dir() && !marker.exists() {
        if !data.join("Media/PhotoData/Photos.sqlite").exists() && !data.join("Library/AddressBook/AddressBook.sqlitedb").exists() {
            copy_missing(&sample, data)?;
        }
        std::fs::File::create(&marker)?;
    }
    // tvOS / watchOS run no photos daemon to make it, and the watch's Photos face threw on the missing folder
    if c.platform != Platform::Ios {
        std::fs::create_dir_all(data.join("Media/PhotoData"))?;
    }
    // Siri's session language (assistantd sets it on a Mac): without it AFPreferences recomputed it in a loop
    let ap = data.join("Library/Preferences/com.apple.assistant.backedup.plist");
    let mut prefs = read_dict(&ap).unwrap_or_default();
    if !prefs.contains_key("Session Language") {
        prefs.insert("Session Language".into(), "en-US".into());
        write_binary(&ap, prefs)?;
    }
    let gp = data.join("Library/Preferences/.GlobalPreferences.plist");
    let prefs = match Value::from_file(&gp) {
        Ok(v) => v.into_dictionary(),
        Err(e) if e.as_io().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => Some(Dictionary::new()),
        Err(_) => None, // unreadable: left alone
    };
    if let Some(mut prefs) = prefs.filter(|p| !p.contains_key("AppleLanguages") || !p.contains_key("AppleLocale")) {
        let loc = locale(c.env);
        if !prefs.contains_key("AppleLocale") {
            prefs.insert("AppleLocale".into(), loc.clone().into());
        }
        if !prefs.contains_key("AppleLanguages") {
            prefs.insert("AppleLanguages".into(), Value::Array(vec![loc.replace('_', "-").into()]));
        }
        write_binary(&gp, prefs)?;
    }
    Ok(())
}

/// A job's EnvironmentVariables, made when it has none
fn env_vars(p: &mut Dictionary) -> Option<&mut Dictionary> {
    if !p.contains_key("EnvironmentVariables") {
        p.insert("EnvironmentVariables".into(), Dictionary::new().into());
    }
    p.get_mut("EnvironmentVariables").and_then(Value::as_dictionary_mut)
}

/// A runtime job's plist as this device runs it
fn runtime_job(c: &Ctx, flags: &mut Flags, job: &str, angels: &Path, udid: &str, ring: &str) -> Result<()> {
    let rt = &c.runtime;
    // the system's jobs, the developer ones (testmanagerd), the paired-watch ones (enabled as CoreSimulator does), angels
    let found = [
        rt.join("System/Library/LaunchDaemons"),
        rt.join("Developer/Library/LaunchDaemons"),
        rt.join("System/Library/NanoLaunchDaemons"),
        rt.join("System/Library/NanoLaunchDaemonsAltAccount"),
    ]
    .into_iter()
    .map(|d| d.join(format!("{job}.plist")))
    .find(|p| p.exists());
    let (src, dst) = match found {
        Some(p) => (p, c.dev.join("LaunchDaemons")),
        None => (rt.join(format!("System/Library/LaunchAngels/{job}.plist")), angels.to_path_buf()),
    };
    if !src.exists() {
        anyhow::bail!("job {job}: the runtime has no plist for it ({})", rt.display());
    }
    let mut v = Value::from_file(&src).with_context(|| format!("job {job}: {}", src.display()))?;
    if !c.env.list("X86SIM_FF_SKIP", ',').contains(&job) {
        v = flags.resolve(v);
    }
    let p = v.as_dictionary_mut().with_context(|| format!("{}: not a dictionary", src.display()))?;
    if src.to_string_lossy().contains("/NanoLaunchDaemons") {
        p.remove("Disabled");
    }
    // launchd_sim's system domain never leaves bootstrap mode here: system-only jobs go into the user domain
    if p.get("LimitLoadToSessionType").and_then(Value::as_string) == Some("System") {
        p.remove("LimitLoadToSessionType");
    }
    // slim by default: what RunAtLoad / KeepAlive starts at boot runs whether used or not (~100 MB each); jobs with
    // MachServices start at their first lookup instead, except EAGER (X86SIM_EAGER=1: Apple's; X86SIM_EAGER_JOBS: more)
    let eager = EAGER.contains(&job) || c.env.list("X86SIM_EAGER_JOBS", ',').contains(&job);
    if !c.env.is("X86SIM_EAGER", "1") && !eager && p.get("MachServices").is_some_and(truthy) {
        p.remove("RunAtLoad");
        let ka = p.get("KeepAlive");
        if ka == Some(&Value::Boolean(true)) || ka.and_then(Value::as_dictionary).is_some_and(|d| d.contains_key("SuccessfulExit")) {
            p.remove("KeepAlive");
        }
    }
    // X86SIM_DELAY_SB=1: SpringBoard not at load (the caller kickstarts it after backboardd)
    if job == "com.apple.SpringBoard" && c.env.is("X86SIM_DELAY_SB", "1") {
        p.remove("RunAtLoad");
    }
    let mut envs: Vec<(String, String)> = vec![];
    if c.env.is("X86SIM_JOBLOG", "1") {
        p.insert("StandardOutPath".into(), c.log(job));
        p.insert("StandardErrorPath".into(), c.log(job));
        // os_log DT mode (formatted log lines in the job's log) unless X86SIM_NODT lists the job or "all" ("-label":
        // kept for that one); X86SIM_OS_LOG=off: os_log off in every job
        let nodt = c.env.list("X86SIM_NODT", ',');
        if nodt.contains(&format!("-{job}").as_str()) || (!nodt.contains(&job) && !nodt.contains(&"all")) {
            envs.push(("OS_ACTIVITY_DT_MODE".into(), "1".into()));
        } else if c.env.is("X86SIM_OS_LOG", "off") {
            envs.push(("OS_ACTIVITY_MODE".into(), "disable".into()));
        }
    }
    // X86SIM_ASSISTANTD=dictation: the old slim assistantd (experiments; it turns features off)
    if job == "com.apple.assistantd" && c.env.is("X86SIM_ASSISTANTD", "dictation") {
        p.remove("LaunchEvents");
        let keep = c.env.get("X86SIM_ASSISTANTD_MACH").unwrap_or("com.apple.assistant.dictation").split(',').map(String::from).collect::<Vec<_>>();
        let mach: Dictionary = p.get("MachServices").and_then(Value::as_dictionary).into_iter().flat_map(|d| d.keys()).filter(|k| keep.contains(k)).map(|k| (k.clone(), Value::Boolean(true))).collect();
        p.insert("MachServices".into(), mach.into());
    }
    for (_, acts) in STALE_ACTIVITIES.iter().filter(|(l, _)| *l == job) {
        if let Some(a) = p.get_mut("LaunchEvents").and_then(Value::as_dictionary_mut).and_then(|d| d.get_mut("com.apple.xpc.activity")).and_then(Value::as_dictionary_mut) {
            acts.iter().for_each(|x| drop(a.remove(x)));
        }
    }
    // webinspectord: no Sockets entry (Darling truncates launchd_sim's long socket paths); libsimshim binds its socket at
    // X86SIM_RWI_SOCKET, a short path next to the frame ring where the launcher's rwi.rs connects
    if job == "com.apple.webinspectord" {
        p.remove("Sockets");
        envs.push(("X86SIM_RWI_SOCKET".into(), dv(rwi_socket(ring, udid))));
    }
    // X86SIM_JOBENV="label:K=V;label:K=V": extra environment for runtime jobs (experiments)
    for kv in c.env.list("X86SIM_JOBENV", ';') {
        if let Some((k, v)) = kv.split_once(':').filter(|(l, _)| *l == job).and_then(|(_, e)| e.split_once('=')) {
            envs.push((k.into(), v.into()));
        }
    }
    if !envs.is_empty() {
        if let Some(e) = env_vars(p) {
            envs.into_iter().for_each(|(k, v)| drop(e.insert(k, v.into())));
        }
    }
    write_xml(&dst.join(format!("{job}.plist")), v)
}

/// The device's own folder of angels inside its runtime's LaunchAngels: `.x86sim-<device folder>`
pub fn angels_dir(runtime: &Path, dev: &Path) -> PathBuf {
    realpath(&runtime.join("System/Library/LaunchAngels")).join(format!("{ANGELS_PREFIX}{}", realpath(dev).file_name().unwrap_or_default().to_string_lossy()))
}

/// [`angels_dir`]'s name before the device folder
pub const ANGELS_PREFIX: &str = ".x86sim-";

/// Makes or refreshes `dev` with these jobs; returns its UDID. `dev` must be a device already (crate::sim::is_device:
/// device create, clone, the pool and saved restore make the folder): a boot of a missing one made a skeleton device.
pub fn make(dev: &Path, jobs: &[String], env: &Env) -> Result<String> {
    if !crate::sim::is_device(dev) {
        return Err(crate::sim::no_device(dev));
    }
    let root = crate::aot::repo_root();
    // resolved, as the boot resolves A64_DEVICE: the UDID comes from this path
    let dev = realpath(dev);
    let (runtime, state) = env.config()?;
    runtime_root_shape(&runtime);
    let platform = Platform::of_runtime(&runtime);
    let udid = udid(&dev);
    let data = dev.join("data");
    let climb = "/..".repeat(dv(realpath(&runtime)).trim_matches('/').split('/').count());
    let c = Ctx { env, root: root.clone(), dev: dev.clone(), data: data.clone(), runtime: runtime.clone(), platform, climb };
    prepare_data(&c)?;

    let daemons = dev.join("LaunchDaemons");
    let _ = std::fs::remove_dir_all(&daemons);
    std::fs::create_dir_all(&daemons)?;
    // the device's angels (UI services launched on demand, as PosterBoard) in its own hidden dir of the runtime's real
    // LaunchAngels: launchd_sim makes a job an angel only if its plist's canonical path is under
    // <SimulatorRuntimeRoot>/System/Library/LaunchAngels/ (else SpringBoard's Siri scene asserted)
    let _ = std::fs::remove_dir_all(dev.join("LaunchAngels"));
    let angels = angels_dir(&runtime, &dev);
    let _ = std::fs::remove_dir_all(&angels);
    std::fs::create_dir_all(&angels)?;
    let ring = frame_ring(env, &dev);
    let mut flags = Flags { runtime: &runtime, data: &data, domains: HashMap::new() };
    for job in jobs {
        match Job::parse(job) {
            Job::Runtime(label) => runtime_job(&c, &mut flags, label, &angels, &udid, &ring)?,
            Job::Ours { label, program, args, mach, env: envs, load } => {
                let program = std::path::absolute(program)?;
                let mut p = dict([
                    ("Label", label.into()),
                    ("ProgramArguments", Value::Array(std::iter::once(c.program(&program)).chain(args.iter().map(|a| a.to_string())).map(Value::from).collect())),
                    ("RunAtLoad", (load || mach.is_empty()).into()),
                    ("StandardOutPath", c.log(label)),
                    ("StandardErrorPath", c.log(label)),
                    // X86SIM_KEEPALIVE=1: respawn every 10 s (to attach debuggers)
                    ("KeepAlive", env.is("X86SIM_KEEPALIVE", "1").into()),
                    ("ThrottleInterval", 10.into()),
                ]);
                if !mach.is_empty() {
                    p.insert("MachServices".into(), mach.iter().map(|m| (m.to_string(), Value::Boolean(true))).collect::<Dictionary>().into());
                }
                if !envs.is_empty() {
                    p.insert("EnvironmentVariables".into(), envs.iter().map(|(k, v)| (k.to_string(), Value::from(*v))).collect::<Dictionary>().into());
                }
                write_xml(&daemons.join(format!("{label}.plist")), p)?;
            }
        }
    }

    // Apple's CoreSimulatorBridge (the user's Xcode.xip) as the device's job, as CoreSimulator adds it: simctl's launch,
    // install, openurl talk to its host_support. X86SIM_BRIDGE=0 leaves it out.
    let pdir = crate::applesim::platform_dir(platform.key());
    let bridge = pdir.join("Library/LaunchDaemons/com.apple.CoreSimulator.bridge.plist");
    if !env.is("X86SIM_BRIDGE", "0") && bridge.is_file() {
        let mut v = Value::from_file(&bridge)?;
        if let Some(p) = v.as_dictionary_mut() {
            if let Some(a) = p.get_mut("ProgramArguments").and_then(Value::as_array_mut).and_then(|a| a.first_mut()) {
                *a = c.program(&pdir.join("usr/libexec/CoreSimulatorBridge")).into();
            }
            if let Some(e) = env_vars(p) {
                e.insert("DYLD_FRAMEWORK_PATH".into(), dv(pdir.join("Library/PrivateFrameworks")).into());
            }
            p.insert("StandardOutPath".into(), c.log("com.apple.CoreSimulator.bridge"));
            p.insert("StandardErrorPath".into(), c.log("com.apple.CoreSimulator.bridge"));
        }
        write_xml(&daemons.join("com.apple.CoreSimulator.bridge.plist"), v)?;
    }

    // the device type's capabilities (cli/lib/devicetype-<model>.json) as a plist for MobileGestalt
    let dt = device_type(&root, &dev, &runtime)?;
    let caps_path = dev.join("capabilities.plist");
    let mut caps: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("cli/lib").join(&dt.json))?)?;
    let disp = fit_display(&mut caps, &dt);
    // no always-on display: SimFramebuffer shows every frame as drawn, so the flipbook showed clocks minutes ahead
    if !env.is("X86SIM_ALWAYS_ON", "1") {
        if let Some(v) = caps.pointer_mut("/capabilities/always-on-time") {
            *v = false.into();
        }
    }
    write_xml(&caps_path, json_plist(&caps))?;

    // the host's configd for configd_sim's SimulatorSupport plugin: a second configd_sim without plugins under its name
    let mut hostcfg = dict([
        ("Label", "com.x86sim.host-configd".into()),
        ("ProgramArguments", Value::Array(vec!["/usr/libexec/configd_sim".into(), "-b".into()])),
        ("EnvironmentVariables", dict([("SCD_SERVER", "com.apple.SystemConfiguration.configd".into())]).into()),
        ("MachServices", dict([("com.apple.SystemConfiguration.configd", true.into())]).into()),
    ]);
    if env.is("X86SIM_JOBLOG", "1") {
        hostcfg.insert("StandardOutPath".into(), c.log("com.x86sim.host-configd"));
        hostcfg.insert("StandardErrorPath".into(), c.log("com.x86sim.host-configd"));
        if let Some(e) = hostcfg.get_mut("EnvironmentVariables").and_then(Value::as_dictionary_mut) {
            e.insert("OS_ACTIVITY_DT_MODE".into(), "1".into());
        }
    }
    write_xml(&daemons.join("com.x86sim.host-configd.plist"), hostcfg)?;

    // the host's network configuration (host_network) into that store, mirrored by SimulatorSupport (X86SIM_NETCONFIG=0: off)
    if let Some(netconfig) = c.host_path("host/netconfig/netconfig").filter(|_| env.get("X86SIM_NETCONFIG").unwrap_or("1") != "0") {
        let hostnet = data.join("var/run/x86sim-hostnet.plist");
        let _ = write_xml(&hostnet, host_network());
        write_xml(
            &daemons.join("com.x86sim.netconfig.plist"),
            dict([
                ("Label", "com.x86sim.netconfig".into()),
                ("ProgramArguments", Value::Array(vec![c.program(&netconfig).into(), dv(&hostnet).into()])),
                ("EnvironmentVariables", dict([("X86SIM_HOST_STORE", "1".into()), ("OS_ACTIVITY_MODE", "disable".into())]).into()),
                ("RunAtLoad", true.into()),
                ("StandardOutPath", c.log("com.x86sim.netconfig")),
                ("StandardErrorPath", c.log("com.x86sim.netconfig")),
            ]),
        )?;
    }

    // the Metal stand-in (host/metalhostd, serving on mtlvk). X86SIM_METAL=1: for the test client mtlprobe;
    // name,name: those processes (plus iconservicesagent, whose CoreUI needs a device); all: every process
    let metal = env.get("X86SIM_METAL").unwrap_or("");
    let metal_all = metal.split(',').any(|m| m == "all");
    if let Some(mhd) = c.host_path("host/metalhostd/metalhostd").filter(|_| !metal.is_empty() && metal != "0") {
        let mut procs: Vec<&str> = if metal == "1" { vec!["mtlprobe"] } else { metal.split(',').filter(|p| !p.is_empty() && *p != "all").collect() };
        if metal != "1" && !metal_all && !procs.contains(&"iconservicesagent") {
            procs.push("iconservicesagent");
        }
        let mut names: Vec<String> = procs.iter().map(|p| format!("com.apple.metal.simulator.{p}")).collect();
        if metal_all {
            names.push("com.apple.metal.simulator".into());
        }
        let mtlvk = env.get("X86SIM_MTLVK_SOCKET").filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| state.join("mtlvk.sock").display().to_string());
        let mut menv = dict([("X86SIM_METAL_NAMES", names.join(",").into()), ("OS_ACTIVITY_MODE", "disable".into()), ("X86SIM_MTLVK_SOCKET", mtlvk.into())]);
        for k in ["X86SIM_VKMTL_LOG", "X86SIM_VKMTL_DUMP", "X86SIM_METAL_PROFILE"] {
            if let Some(v) = env.get(k).filter(|v| !v.is_empty()) {
                menv.insert(k.into(), v.into());
            }
        }
        // RunAtLoad: started on demand under the JIT, CoreAnimation could time out waiting for it
        write_xml(
            &daemons.join("com.x86sim.metalhostd.plist"),
            dict([
                ("Label", "com.x86sim.metalhostd".into()),
                ("ProgramArguments", Value::Array(vec![c.program(&mhd).into()])),
                ("MachServices", names.iter().map(|n| (n.clone(), Value::Boolean(true))).collect::<Dictionary>().into()),
                ("EnvironmentVariables", menv.into()),
                ("RunAtLoad", true.into()),
                ("KeepAlive", true.into()),
                ("StandardOutPath", c.log("com.x86sim.metalhostd")),
                ("StandardErrorPath", c.log("com.x86sim.metalhostd")),
            ]),
        )?;
    }

    // cross-process IOSurfaces (host/iosurfaced serves com.apple.IOSurface.Remote); X86SIM_IOSURFACE=0: per process
    let iosurfaced = c.host_path("host/iosurfaced/iosurfaced").filter(|_| !matches!(env.get("X86SIM_IOSURFACE").unwrap_or("1"), "" | "0"));
    if let Some(isd) = &iosurfaced {
        let mut ienv = dict([("OS_ACTIVITY_MODE", "disable".into())]);
        if env.get("X86SIM_IOSURFACE_LOG").is_some_and(|v| !v.is_empty()) {
            ienv.insert("X86SIM_IOSURFACE_LOG".into(), "1".into());
        }
        write_xml(
            &daemons.join("com.x86sim.iosurfaced.plist"),
            dict([
                ("Label", "com.x86sim.iosurfaced".into()),
                ("ProgramArguments", Value::Array(vec![c.program(isd).into()])),
                ("MachServices", dict([("com.apple.IOSurface.Remote", true.into())]).into()),
                ("EnvironmentVariables", ienv.into()),
                ("KeepAlive", true.into()),
                ("StandardOutPath", c.log("com.x86sim.iosurfaced")),
                ("StandardErrorPath", c.log("com.x86sim.iosurfaced")),
            ]),
        )?;
    }

    // X86SIM_BOOTSTRAP_SYSTEM=1: experimental job asking launchd_sim to bootstrap the system domain
    if env.is("X86SIM_BOOTSTRAP_SYSTEM", "1") {
        write_xml(
            &daemons.join("com.x86sim.bootstrap-system.plist"),
            dict([
                ("Label", "com.x86sim.bootstrap-system".into()),
                ("ProgramArguments", Value::Array(vec!["/bin/launchctl".into(), "bootstrap".into(), "system".into(), dv(&daemons).into()])),
                ("RunAtLoad", true.into()),
                ("StandardOutPath", c.log("com.x86sim.bootstrap-system")),
                ("StandardErrorPath", c.log("com.x86sim.bootstrap-system")),
            ]),
        )?;
    }

    // CoreSimulator's audio settings and devices (SIMULATOR_AUDIO_SETTINGS_PATH / _DEVICES_PLIST_PATH, values as
    // Apple's 27.2 simulator writes them): the ringer and volume the device had, the UIDs CoreSimulator gives
    let uids = [("sim_input_device_uid", "__sim__hostUseSystemDefaultDeviceUID"), ("sim_output_device_uid", "BuiltInSpeakerDevice")];
    let audio_devices = data.join("var/run/com.apple.coresimulator.audio.plist");
    let mut ad: Dictionary = uids.iter().map(|(k, v)| (k.to_string(), Value::from(*v))).collect();
    ad.insert("useHostDefaultInputDevice".into(), true.into());
    ad.insert("useHostDefaultOutputDevice".into(), true.into());
    write_xml(&audio_devices, ad)?;
    let audio_settings = data.join("var/run/simulatoraudio/audiosettings.plist");
    let mut settings = dict([("sim_ringer_state", 1.into()), ("sim_volume", 60.into())]);
    settings.extend(read_dict(&audio_settings).unwrap_or_default());
    settings.extend(uids.iter().map(|(k, v)| (k.to_string(), Value::from(*v))));
    std::fs::create_dir_all(audio_settings.parent().unwrap_or(&data))?;
    write_xml(&audio_settings, settings)?;

    let host = |rel: &str| c.host_path(rel).map(dv);
    let rt = dv(realpath(&runtime));
    let home = dv(&data);
    let audio_socket = env.get("X86SIM_AUDIO_SOCKET").filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| state.join("simaudio.sock").display().to_string());
    let insert: Vec<String> = [host("host/simshim/compat/libsimshim.dylib"), host("host/simaudio/libsimaudio.dylib")]
        .into_iter()
        .flatten()
        .chain(env.list("X86SIM_INSERT", ':').into_iter().filter(|p| !p.is_empty()).map(|p| dv(std::path::absolute(p).unwrap_or_else(|_| p.into()))))
        .collect();
    let mut child: Vec<(String, String)> = vec![
        ("SIMULATOR_AUDIO_SETTINGS_PATH".into(), dv(&audio_settings)),
        ("SIMULATOR_AUDIO_DEVICES_PLIST_PATH".into(), dv(&audio_devices)),
        // libsimshim (stand-ins for host services), libsimaudio (the audio devices), X86SIM_INSERT (diagnostics)
        ("DYLD_INSERT_LIBRARIES".into(), insert.join(":")),
    ];
    // simax (the accessibility reader for agents) and simnet (network capture), dlopened by libsimshim
    child.extend(host("host/simax/libsimax.dylib").map(|p| ("X86SIM_AX_DYLIB".into(), p)));
    child.extend(host("host/simnet/libsimnet.dylib").map(|p| ("X86SIM_NET_DYLIB".into(), p)));
    child.extend([
        ("X86SIM_NET_DIR".into(), dv(data.join("x86sim-net"))),
        ("CFFIXED_USER_HOME".into(), home.clone()),
        ("HOME".into(), home.clone()),
        ("TMPDIR".into(), format!("{home}/tmp/")),
        ("DYLD_FALLBACK_FRAMEWORK_PATH".into(), format!("{rt}/System/Library/Frameworks")),
        ("DYLD_FALLBACK_LIBRARY_PATH".into(), format!("{rt}/usr/lib")),
    ]);
    let mut sim = child.clone();
    let mut set = |k: &str, v: String| match sim.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = v,
        None => sim.push((k.into(), v)),
    };
    for (k, v) in [("DYLD_ROOT_PATH", &rt), ("IPHONE_SIMULATOR_ROOT", &rt), ("SIMULATOR_ROOT", &rt), ("IPHONE_SHARED_RESOURCES_DIRECTORY", &home), ("SIMULATOR_SHARED_RESOURCES_DIRECTORY", &home)] {
        set(k, v.clone());
    }
    set("PATH", ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(|p| format!("{rt}{p}")).join(":"));
    set("SIMULATOR_ARCHS", "arm64".into());
    // libarm64jit's log per process, inside the container; the device's translator settings (`x86sim translator`)
    set("X86SIM_A64_LOG", "/private/var/tmp/x86sim-a64".into());
    set("X86SIM_A64_DEVICE_CONF", dev.join("translator.conf").display().to_string());
    // two glibc malloc arenas for libarm64jit's process (one per thread kept tens of MB of freed JIT metadata)
    set("GLIBC_TUNABLES", ["glibc.malloc.arena_max=2:glibc.malloc.trim_threshold=1048576", env.get("A64_GLIBC_TUNABLES_EXTRA").unwrap_or("")].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(":"));
    set("SIMFB_RING", ring.clone());
    // libarm64jit's debug stub and profiler requests: the host's run dir, where the tools look
    set("X86SIM_A64_DEBUG_DIR", env.get("X86SIM_A64_DEBUG_DIR").filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| crate::rundir::run_dir().display().to_string()));
    // launchd jobs only see Bootstrap.Child: the JIT's flags and its scratch dir go through it
    for (k, v) in &env.0 {
        if (k.starts_with("X86SIM_A64_") && k != "X86SIM_A64_EXE" && k != "X86SIM_A64_LOG") || ["SIMFB_HZ", "X86SIM_SCRATCH", "X86SIM_OSLOG", "X86SIM_OSLOG_DIR"].contains(&k.as_str()) {
            set(k, v.clone());
        }
    }
    let boot_time = std::fs::metadata(&data)?.modified()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    for (k, v) in [
        ("SIMULATOR_UDID", udid.clone()),
        ("SIMULATOR_DEVICE_NAME", dt.name.clone()),
        ("SIMULATOR_RUNTIME_VERSION", dt.version.clone()),
        ("SIMULATOR_RUNTIME_BUILD_VERSION", dt.build.clone()),
        ("SIMULATOR_MODEL_IDENTIFIER", dt.model.clone()),
        ("SIMULATOR_PRODUCT_CLASS", dt.class.clone()),
        ("SIMULATOR_MAINSCREEN_WIDTH", dt.w.clone()),
        ("SIMULATOR_MAINSCREEN_HEIGHT", dt.h.clone()),
        ("SIMULATOR_MAINSCREEN_SCALE", dt.scale.clone()),
        ("SIMULATOR_MAINSCREEN_PITCH", dt.pitch.clone()),
        ("SIMULATOR_LEGACY_ASSET_SUFFIX", dt.suffix.clone()),
        ("SIMULATOR_CAPABILITIES", dv(&caps_path)),
        ("SIMULATOR_HOST_HOME", home.clone()),
        ("SIMULATOR_LOG_ROOT", format!("{home}/Library/Logs")),
        // libdispatch's memory-pressure source watches this file (without it: registered on fd -1, a crash)
        ("SIMULATOR_MEMORY_WARNINGS", format!("{home}/var/run/memory_warning_simulation")),
        ("SIMULATOR_BOOT_TIME", boot_time.to_string()),
        ("SIMULATOR_VERSION_INFO", format!("x86Sim - Device: x86sim ({udid}) - Runtime: {} {} ({})", platform.version_name(), dt.version, dt.build)),
        // no XPC_SERVICE_NAME: launchd_sim gives each job its own label only when its environment has none
        ("XPC_SIMULATOR_LAUNCHD_NAME", format!("com.apple.CoreSimulator.SimDevice.{udid}")),
        ("LS_ENABLE_BUNDLE_LOCALIZATION_CACHING", "1".into()),
    ] {
        set(k, v);
    }
    if iosurfaced.is_none() {
        set("IOSURFACE_REMOTE_EMULATED", "1".into());
    }
    // metalhostd runs in the simulator: simshim skips sim2host framing for com.apple.metal.simulator*
    if !metal.is_empty() {
        set("X86SIM_METAL_IN_SIM", "1".into());
    }
    for k in ["X86SIM_SIMSHIM_XPC_LOG", "X86SIM_SHIMLOG"] {
        if env.get(k).is_some_and(|v| !v.is_empty()) {
            set(k, "1".into());
        }
    }
    // X86SIM_AUDIO_SOCKET=none: the devices stay, silent (AVPlayer refused every item with audio without an output device)
    if audio_socket != "none" {
        set("X86SIM_AUDIO_SOCKET", dv(&audio_socket));
    }
    if env.get("X86SIM_AUDIO_LOG").is_some_and(|v| !v.is_empty()) {
        set("X86SIM_AUDIO_LOG", "1".into());
    }
    if let Some(fb) = host("host/simfb/SimFramebuffer.framework/SimFramebuffer") {
        set("SIMULATOR_FRAMEBUFFER_FRAMEWORK", fb);
    }
    // Apple's SimulatorHID (the user's Xcode.xip) for backboardd; a device with two integrated displays (iPhone Duo)
    // gets host/indigohid's hinge bundle, which runs Apple's and adds the hinge. X86SIM_HID=0 leaves it out.
    if let Some(hid) = crate::applesim::simulator_hid(platform.key()).filter(|_| !env.is("X86SIM_HID", "0")) {
        match host("host/indigohid/X86SimHinge.framework").filter(|_| disp > 1) {
            Some(hinge) => {
                set("SIMULATOR_HID_SYSTEM_MANAGER", hinge);
                set("X86SIM_APPLE_SIMHID", dv(&hid));
            }
            None => set("SIMULATOR_HID_SYSTEM_MANAGER", dv(&hid)),
        }
    }

    let pairs = |v: &[(String, String)]| v.iter().map(|(k, x)| (k.clone(), Value::from(x.as_str()))).collect::<Dictionary>();
    // HOME, CFFIXED_USER_HOME and TMPDIR only as defaults, as CoreSimulator: an app's own (its container) wins
    let child_env: Vec<(String, String)> = sim.iter().filter(|(k, _)| !["HOME", "CFFIXED_USER_HOME", "TMPDIR"].contains(&k.as_str())).cloned().collect();
    let mut bootstrap = dict([
        ("AbortOnUnknownIPC", true.into()),
        ("CrashOnSIGTERMTimeout", false.into()),
        ("ExtensionWatchdog", 0.into()),
        ("LogServiceLifecycle", true.into()),
        ("LogToFlatFile", true.into()),
        ("RequireDomainBinding", true.into()),
        ("SIGTERMTimeout", 3.into()),
        ("UseGuardMalloc", false.into()),
        (
            "Bootstrap",
            dict([
                ("BinaryOrderPreference", "arm64".into()),
                ("CheckedAllocationsPosixSpawnFlagsGlobal", false.into()),
                ("Child", pairs(&child_env).into()),
                ("ChildDefaults", pairs(&child).into()),
                ("Self", pairs(&sim).into()),
                ("Paths", Value::Array(vec![dv(&daemons).into(), dv(&angels).into()])),
                // the canonical runtime path, as a Mac's mounted runtime: dyld_sim strips only its realpath
                ("SimulatorRuntimeRoot", rt.clone().into()),
            ])
            .into(),
        ),
    ]);
    // X86SIM_LAUNCHD_LOGIPC=1: launchd_sim logs its IPC and every bootstrap error
    if env.is("X86SIM_LAUNCHD_LOGIPC", "1") {
        bootstrap.insert("LogIPC".into(), true.into());
        bootstrap.insert("LogAllBootstrapErrors".into(), true.into());
    }
    write_xml(&data.join("var/run/launchd_bootstrap.plist"), bootstrap)?;
    std::fs::write(dev.join("sim.env"), sim.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>())?;
    // the last boot's leftovers: its orientation (the device boots upright), Web Inspector and simax sockets
    let _ = std::fs::remove_file(data.join("orientation"));
    let rwi = rwi_socket(&ring, &udid);
    let _ = std::fs::remove_file(&rwi);
    let ax = format!("x86sim-ax-{udid}-");
    for e in rwi.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&ax) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(udid)
}

/// Fits the capabilities' main display to the device type's screen (a type sharing a model's capabilities but not its
/// screen, as "Apple TV 4K (at 1080p)"); returns the number of integrated displays
fn fit_display(caps: &mut serde_json::Value, dt: &DevType) -> usize {
    use serde_json::Value as J;
    let num = |s: &str| s.parse::<f64>().unwrap_or(0.0);
    // a whole number as an integer, as the model files write them
    let n = |v: f64| if v.fract() == 0.0 { J::from(v as i64) } else { J::from(v) };
    let (w, h, scale) = (num(&dt.w), num(&dt.h), num(&dt.scale));
    let Some(c) = caps.get_mut("capabilities") else { return 0 };
    let integrated = c.get("displays").and_then(J::as_array).map(|d| d.iter().filter(|x| x["displayType"] == "integrated").count()).unwrap_or(0);
    let Some(d0) = c.get_mut("displays").and_then(|d| d.get_mut(0)) else { return integrated };
    let width = &d0["width"];
    if width.as_f64() == Some(w) && !width.to_string().contains('.') {
        return integrated;
    }
    // the same panel at fewer pixels: tvOS's dpi goes down with them, as in Apple's "at 1080p" profiles
    let ratio = w / width.as_f64().filter(|x| *x != 0.0).unwrap_or(w);
    if dt.platform == "tvos" {
        for k in ["hdpi", "vdpi"] {
            if let Some(v) = d0.get(k).and_then(J::as_f64) {
                d0[k] = n(v * ratio);
            }
        }
    }
    d0["width"] = J::from(w as i64);
    d0["height"] = J::from(h as i64);
    // Vision Pro "at 1080p" also halves the scale
    let new_scale = d0.get("scale").and_then(J::as_f64).filter(|s| *s != scale).map(|_| n(scale));
    if let Some(s) = &new_scale {
        d0["scale"] = s.clone();
    }
    if let Some(sd) = c.get_mut("ScreenDimensionsCapability").and_then(J::as_object_mut) {
        sd.insert("main-screen-width".into(), dt.w.clone().into());
        sd.insert("main-screen-height".into(), dt.h.clone().into());
        if let Some(s) = new_scale {
            sd.insert("main-screen-scale".into(), s);
            sd.insert("main-screen-pitch".into(), J::from(num(&dt.pitch)));
        }
    }
    integrated
}

/// JSON as a plist (integers stay integers, numbers with a fraction or exponent are reals)
fn json_plist(v: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match v {
        J::Null => Value::String(String::new()),
        J::Bool(b) => (*b).into(),
        J::Number(n) => n.as_i64().map(Value::from).or_else(|| n.as_u64().map(Value::from)).unwrap_or_else(|| n.as_f64().unwrap_or(0.0).into()),
        J::String(s) => s.as_str().into(),
        J::Array(a) => Value::Array(a.iter().map(json_plist).collect()),
        J::Object(o) => o.iter().map(|(k, x)| (k.clone(), json_plist(x))).collect::<Dictionary>().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udid_is_uuid5_of_the_path() {
        // uuid.uuid5(uuid.NAMESPACE_URL, "/srv/projects/x86sim/var/device-a64")
        assert_eq!(udid(Path::new("/srv/projects/x86sim/var/device-a64")), "20E9856F-3080-5154-B2D2-C1472F9CBC99");
    }

    #[test]
    fn job_specs() {
        let Job::Ours { label, program, args, mach, env, load } = Job::parse("com.x86sim.a=host/a/a|-v|mach:x.y|env:K=1|env:K=2|load") else { panic!() };
        assert_eq!((label, program, args, mach, env, load), ("com.x86sim.a", "host/a/a", vec!["-v"], vec!["x.y"], vec![("K", "2")], true));
        assert!(matches!(Job::parse("com.apple.lsd"), Job::Runtime("com.apple.lsd")));
    }

    #[test]
    fn feature_flag_values() {
        let dir = std::env::temp_dir().join(format!("mksim-ff-{}", std::process::id()));
        let dom = dir.join("System/Library/FeatureFlags/Domain");
        std::fs::create_dir_all(&dom).unwrap();
        write_xml(&dom.join("UIKit.plist"), dict([("on", dict([("DevelopmentPhase", "FeatureComplete".into())]).into()), ("off", dict([("Enabled", false.into())]).into())])).unwrap();
        let mut f = Flags { runtime: &dir, data: &dir.join("data"), domains: HashMap::new() };
        let cond = |k: &str, flag: &str, then: Value, els: Option<Value>| {
            let mut d = dict([(k, flag.into()), ("#Then", then)]);
            if let Some(e) = els {
                d.insert("#Else".into(), e);
            }
            Value::from(d)
        };
        let v = dict([
            ("a", cond("#IfFeatureFlagEnabled", "UIKit/on", "yes".into(), Some("no".into()))),
            ("b", cond("#IfFeatureFlagEnabled", "UIKit/off", "yes".into(), None)),
            ("c", cond("#IfFeatureFlagDisabled", "UIKit/off", 1.into(), None)),
            ("d", cond("#IfVariant", "HasInternalContent", 1.into(), Some(2.into()))),
            ("e", dict([("#IfVariant", "x".into()), ("#Then", dict([("t", 1.into())]).into()), ("keep", 3.into())]).into()),
        ]);
        let want = dict([("a", "yes".into()), ("c", 1.into()), ("d", 2.into()), ("e", dict([("keep", 3.into())]).into())]);
        assert_eq!(f.resolve(v.into()), Value::from(want));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn locales() {
        let e = |v: &str| Env::default().set("LANG", v);
        assert_eq!(locale(&e("de_DE.UTF-8")), "de_DE");
        assert_eq!(locale(&e("C.UTF-8")), "en_US");
        assert_eq!(locale(&e("sr_RS@latin")), "sr_RS");
        assert_eq!(locale(&Env::default().set("LANG", "fr_FR").set("LC_ALL", "")), "fr_FR");
    }
}
