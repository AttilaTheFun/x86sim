//! Jetsam stand-in (`x86sim-ctl jetsam`, started by boot-a64.sh; X86SIM_JETSAM=0 off). The simulator has no
//! memorystatus and every process here carries 100-500 MB, so this reclaims what a device's jetsam would, as soon as
//! something has been idle a while:
//!   - an extension (.appex) suspended > X86SIM_JETSAM_EXT s (10); WebKit's helpers go with their host app (RAM 12)
//!   - a background app after X86SIM_JETSAM_APP s (30), the X86SIM_JETSAM_KEEP (1) most recent after
//!     X86SIM_JETSAM_LAST s (90); only on a positive background signal (suspended, darwin bg/role, or openurl's
//!     RunningBoard view), re-checked with a fresh answer right before the kill. Never: an app touched in the last
//!     X86SIM_JETSAM_INPUT s (60), any app while a UI test's runner lives, an app under LLDB, an audio-mode app that
//!     streams (issue #60). Going to the background touches the memory-warning file (RAM 12).
//!   - UI services (Spotlight, DockFolderViewService) showing nothing, after X86SIM_JETSAM_UISVC s (60)
//!   - idle-exit daemons (tracked, clean, CPU-idle) after X86SIM_JETSAM_IDLE s (30); HOT ones after
//!     X86SIM_JETSAM_IDLE_HOT s (600) while an app is in front or the phone was touched lately (RAM 9); DEMAND daemons
//!     and .xpc services as idle-exit ones; DIRTY_OK ones even dirty after X86SIM_JETSAM_DIRTY_IDLE s (300)
//! Each quick relaunch after a kill doubles that grace (up to X86SIM_JETSAM_MAX s); a daemon back within
//! X86SIM_JETSAM_INSTANT s twice is kept for the boot. Inputs (Darling's libsystem_kernel, in the container):
//! private/var/run/x86sim-suspended/<pid> and x86sim-jetsam/<pid> ("<band> <dirty flags> <user data> <darwin bg>
//! <role>"; dirty 1 tracked, 2 idle exit, 4 dirty). The policy runs over a [`World`]: [`Live`] (the phone) or a
//! recorded scenario (`--simulate`, tests/cli/jetsam-guards.py).
use super::{hms, now, realpath};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

const POLL: f64 = 2.0;
const FRONT_EVERY: f64 = 10.0;
/// RBSTaskStateRunningSuspended
const RB_SUSPENDED: i64 = 3;
/// CPU s a process may use per CPU_WIN and still count as idle
const CPU_IDLE: f64 = 0.2;
const CPU_WIN: f64 = 10.0;
const RELAUNCH: f64 = 60.0;
/// a launching app has no scene yet: the scene signal counts once the process is this old
const SCENE_SETTLE: f64 = 20.0;
const NS_KEEP: f64 = 60.0;
const VIEW: &str = "/Volumes/SystemRoot";

/// daemons every app launch / the home screen talks to
const HOT: &str = "containermanagerd,containermanagerd_system,trustd,securityd,iconservicesagent,fontservicesd,pkd,\
appprotectiond,tccd,systemstatusd,usernotificationsd,sleepd,diagnosticd,mobilegestalt,UserEventAgent,nsurlsessiond,cloudd";
/// on-demand daemons only a feature in use needs (RAM 5: not mobileassetd, whose relaunch wakes ~8 Siri daemons)
const DEMAND: &str = "passd,assistant_cdmd,ContextService,STExtractionService,localspeechrecognition,com.apple.datamigrator,\
com.apple.MobileAsset.DownloadService.Builtin,siriactionsd,assetsubscriptiond,AppIntentsLiveEntityService";
/// kept although idle-exit-able: relaunched at once by a client (RAM 7, RAM 9), or losing state on a kill (axassetsd's
/// voice database), or slowing every Settings open (assistantd, Launch 1)
const RESIDENT: &str = "UserFontManager,fontservicesd,nsurlsessiond,axassetsd,assistantd";
/// reclaimed even while dirty (an XPC transaction nobody ends; RAM 4, RAM 10)
const DIRTY_OK: &str = "siriactionsd,corespeechd";
/// system apps and UI angels: never reclaimed, never "the app in front" (Platforms 1/2, RAM 14: visionOS shell apps,
/// watch / TV home, the iPad widget renderer)
const NEVER: &[&str] = &[
    "SpringBoard.app/", "PosterBoard.app/", "InputUI.app/", "Campo.app/", "Carousel.app/", "ClockFace.app/",
    "PineBoard.app/", "HeadBoard.app/", "TVSystemUIService.app/", "WidgetRenderer_Default.app/", "SurfBoard.app/",
    "RealityEnvironment.app/", "RealityLauncher.app/", "RealityChrome.app/", "RealityHUD.app/", "RealityKeyboard.app/",
    "RealityNotifications.app/", "RealityCoverSheet.app/", "RealityControlCenter.app/", "RealityBreakthrough.app/",
    "RealityWidgets.app/",
];
/// the wallpaper's poster extension: SpringBoard needs it at every wake and unlock
const NEVER_EXT: &[&str] = &["MercuryPosterExtension.appex/"];
/// UI services reclaimed like background apps once they show nothing (RAM 4, RAM 15)
const UISVC: &[&str] = &["Spotlight.app/", "DockFolderViewService.app/"];

#[derive(Clone, Debug)]
pub struct Proc {
    pub lpid: i64,
    pub exe: String,
    pub start: f64,
    pub cpu: f64,
}

/// Darling pid -> process, in /proc's order
pub type Procs = Vec<(i64, Proc)>;
/// pid -> (mtime, numbers) of a marks directory's files
pub type Marks = HashMap<i64, (f64, Vec<i64>)>;

/// openurl's answer (host/openurl frontmost()): SpringBoard's frontmost id, the display layout, per pid (visible,
/// task state, visible scenes) and the RunningBoard state dumps asked for
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Front {
    pub front: Option<String>,
    pub layout: Option<HashSet<String>>,
    #[serde(default)]
    pub pids: HashMap<i64, (i64, i64, i64)>,
    #[serde(default)]
    pub dumps: HashMap<i64, Vec<String>>,
}

/// What the policy sees and does
pub trait World {
    fn now(&mut self) -> f64;
    fn procs(&mut self) -> Procs;
    /// the suspended (false) or jetsam (true) marks
    fn marks(&mut self, jetsam: bool) -> Marks;
    fn ask_front(&mut self, pids: &[i64]);
    /// openurl's last answer (None: none, or stale)
    fn front_state(&mut self) -> Option<Front>;
    /// a fresh answer right before a kill (None: none in time)
    fn wait_front(&mut self, pids: &[i64], dumps: &[(i64, String)]) -> Option<Front>;
    /// a Linux process's start (epoch s), 0 if gone
    fn start_of(&mut self, lpid: i64) -> f64;
    fn kill(&mut self, lpid: i64) -> bool;
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

fn env_f(k: &str, d: f64) -> Result<f64, String> {
    env(k).map_or(Ok(d), |v| v.trim().parse().map_err(|_| format!("{k}={v}: not a number")))
}

fn set_of(k: &str, d: &str) -> HashSet<String> {
    env(k).as_deref().unwrap_or(d).split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn on(k: &str) -> bool {
    env(k).as_deref() != Some("0")
}

#[derive(Clone, Debug)]
pub struct Config {
    pub prefix: String,
    pub dir: PathBuf,
    pub jdir: PathBuf,
    pub ext: f64,
    pub app: f64,
    pub last: f64,
    pub keep: i64,
    pub idle: f64,
    pub idle_hot: f64,
    pub daemons: bool,
    pub backoff_max: f64,
    pub hot: HashSet<String>,
    pub demand: HashSet<String>,
    pub resident: HashSet<String>,
    pub dirty_ok: HashSet<String>,
    pub xpc_idle: bool,
    pub dirty_idle: f64,
    pub front_req: PathBuf,
    pub front: PathBuf,
    pub input: PathBuf,
    pub input_keep: f64,
    pub warn: bool,
    pub warn_every: f64,
    pub warn_file: PathBuf,
    pub webkit_with_app: bool,
    pub uisvc_grace: f64,
    pub instant: f64,
    pub udid: Option<String>,
    /// sim.env's X86SIM_A64_DEBUG_DIR (None: this user's run dir)
    pub dbg_dir: Option<String>,
    pub audio_out: PathBuf,
    pub parked: Vec<String>,
}

impl Config {
    /// From the boot's environment and config.sh (X86SIM_DPREFIX, X86SIM_SCRATCH)
    pub fn from_env() -> Result<Config, String> {
        let cfg = crate::limits::config_env();
        let prefix = cfg.get("X86SIM_DPREFIX").cloned().ok_or("X86SIM_DPREFIX is not set")?;
        let runtime = env("X86SIM_RUNTIME").unwrap_or_default();
        let mut resident = set_of("X86SIM_JETSAM_RESIDENT", RESIDENT);
        if env("X86SIM_JETSAM_RESIDENT").is_none() {
            // asked for again at once after every kill: the watch face's chronod and healthd, visionOS pointeruid,
            // gamecontrollerd everywhere (Idle 1)
            resident.insert("gamecontrollerd".into());
            if runtime.contains("/watchos-") {
                resident.extend(["chronod".into(), "healthd".into()]);
            }
            if runtime.contains("/xros-") {
                resident.insert("pointeruid".into());
            }
        }
        let device = PathBuf::from(env("X86SIM_DEVICE").unwrap_or_default());
        let data = device.join("data");
        let simenv: HashMap<String, String> = std::fs::read_to_string(device.join("sim.env"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
            .collect();
        // parked executables (X86SIM_A64_SLIM_PARK) hold next to no memory: killing one frees nothing
        let park = match env("X86SIM_A64_SLIM_PARK") {
            Some(v) => v,
            None => cfg.get("X86SIM_SCRATCH").and_then(|s| std::fs::read_to_string(Path::new(s).join("a64-slim-park")).ok()).unwrap_or_default(),
        };
        let keep = env("X86SIM_JETSAM_KEEP").map_or(Ok(1), |v| v.trim().parse().map_err(|_| format!("X86SIM_JETSAM_KEEP={v}: not a number")))?;
        Ok(Config {
            dir: Path::new(&prefix).join("private/var/run/x86sim-suspended"),
            jdir: Path::new(&prefix).join("private/var/run/x86sim-jetsam"),
            prefix,
            ext: env_f("X86SIM_JETSAM_EXT", 10.0)?,
            app: env_f("X86SIM_JETSAM_APP", 30.0)?,
            last: env_f("X86SIM_JETSAM_LAST", 90.0)?,
            keep,
            idle: env_f("X86SIM_JETSAM_IDLE", 30.0)?,
            idle_hot: env_f("X86SIM_JETSAM_IDLE_HOT", 600.0)?,
            daemons: on("X86SIM_JETSAM_DAEMONS"),
            backoff_max: env_f("X86SIM_JETSAM_MAX", 1800.0)?,
            hot: set_of("X86SIM_JETSAM_HOT", HOT),
            demand: set_of("X86SIM_JETSAM_DEMAND", DEMAND),
            resident,
            dirty_ok: set_of("X86SIM_JETSAM_DIRTY", DIRTY_OK),
            xpc_idle: on("X86SIM_JETSAM_XPC"),
            dirty_idle: env_f("X86SIM_JETSAM_DIRTY_IDLE", 300.0)?,
            front_req: data.join("tmp/x86sim-frontmost.req"),
            front: data.join("tmp/x86sim-frontmost"),
            input: data.join("tmp/x86sim-input"),
            input_keep: env_f("X86SIM_JETSAM_INPUT", 60.0)?,
            warn: on("X86SIM_JETSAM_WARN"),
            warn_every: env_f("X86SIM_JETSAM_WARN_EVERY", 10.0)?,
            warn_file: data.join("var/run/memory_warning_simulation"),
            webkit_with_app: on("X86SIM_JETSAM_WEBKIT"),
            uisvc_grace: env_f("X86SIM_JETSAM_UISVC", 60.0)?,
            instant: env_f("X86SIM_JETSAM_INSTANT", 5.0)?,
            udid: simenv.get("SIMULATOR_UDID").filter(|v| !v.is_empty()).cloned(),
            dbg_dir: simenv.get("X86SIM_A64_DEBUG_DIR").filter(|v| !v.is_empty()).cloned(),
            // simaudio marks each process with an output stream open
            audio_out: PathBuf::from(env("X86SIM_STATE").unwrap_or_default()).join("simaudio-out"),
            parked: park.trim().split(',').filter(|k| !k.is_empty()).map(str::to_string).collect(),
        })
    }
}

fn mtime(p: &Path) -> Option<f64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.mtime() as f64 + m.mtime_nsec() as f64 / 1e9)
}

/// A marks directory: pid -> (mtime, the numbers in the file when `fields`)
pub fn read_marks(d: &Path, fields: bool) -> Marks {
    let mut out = Marks::new();
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<i64>() else { continue };
        let Some(mt) = mtime(&e.path()) else { continue };
        let nums = if fields {
            let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
            let Ok(v) = t.split_whitespace().map(str::parse).collect::<Result<Vec<i64>, _>>() else { continue };
            v
        } else {
            Vec::new()
        };
        out.insert(pid, (mt, nums));
    }
    out
}

/// openurl's answer file: the frontmost id on line 1, then "pid <pid> <visible> <task> [<scenes>]", "layout <n> <ids>"
/// and "dump <pid> ..." lines (a dump's continuation lines belong to it)
pub fn parse_front(text: &str) -> Front {
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or("").trim();
    let mut out = Front { front: (!first.is_empty() && first != "?").then(|| first.to_string()), ..Default::default() };
    let mut dump: Option<i64> = None;
    for l in lines {
        let f: Vec<&str> = l.split_whitespace().collect();
        match f.first() {
            Some(&"dump") if f.len() > 2 => dump = Some(f[1].parse().unwrap_or(-1)),
            Some(&"pid") | Some(&"layout") => dump = None,
            _ => {}
        }
        if let Some(k) = dump {
            out.dumps.entry(k).or_default().push(l.trim().to_string());
            continue;
        }
        let n = |i: usize| f.get(i).and_then(|x| x.parse::<i64>().ok());
        match f.first() {
            Some(&"layout") if n(1).is_some_and(|v| v >= 0) => out.layout = Some(f[2..].iter().map(|s| s.to_string()).collect()),
            Some(&"pid") => {
                let scenes = if f.len() > 4 { n(4) } else { Some(-1) };
                if let (Some(p), Some(v), Some(t), Some(s)) = (n(1), n(2), n(3), scenes) {
                    out.pids.insert(p, (v, t, s));
                }
            }
            _ => {}
        }
    }
    out
}

/// openurl's last answer, None when missing, older than 3 × FRONT_EVERY or than `newer_than`
pub fn front_state(path: &Path, newer_than: f64) -> Option<Front> {
    let mt = mtime(path)?;
    let text = std::fs::read(path).ok()?;
    (now() - mt <= 3.0 * FRONT_EVERY && mt >= newer_than).then(|| parse_front(&String::from_utf8_lossy(&text)))
}

fn stat_fields(s: &str) -> Option<Vec<&str>> {
    Some(s.rsplit_once(')')?.1.split_whitespace().collect())
}

fn proc_pids() -> Vec<String> {
    std::fs::read_dir("/proc").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|p| p.parse::<u32>().is_ok()).collect()
}

/// The phone: /proc, the container's marks, openurl's answers, SIGKILL
pub struct Live {
    cfg: Config,
    boot: f64,
    clk: f64,
    start: f64,
    ns: Option<String>,
    ns_t: f64,
}

impl Live {
    pub fn new(cfg: Config, start: f64) -> Live {
        let up: f64 = std::fs::read_to_string("/proc/uptime").ok().and_then(|t| t.split_whitespace().next()?.parse().ok()).unwrap_or(0.0);
        // SAFETY: sysconf has no preconditions
        let clk = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
        Live { cfg, boot: now() - up, clk, start, ns: None, ns_t: 0.0 }
    }

    /// The pid namespace of this prefix's container (most of its darlingserver's children are in it: several phones'
    /// Darling pids overlap). Kept NS_KEEP s once found, rescanned every sweep in the first minute (Idle 1).
    fn container_ns(&mut self) -> Option<String> {
        let t = now();
        if self.ns.is_none() || t - self.ns_t > NS_KEEP || t - self.start < NS_KEEP {
            self.ns = self.container_ns_scan();
            self.ns_t = t;
        }
        self.ns.clone()
    }

    fn container_ns_scan(&self) -> Option<String> {
        let prefix = realpath(&self.cfg.prefix);
        let mut servers: Vec<String> = Vec::new();
        let mut kids: HashMap<String, Vec<String>> = HashMap::new();
        for p in proc_pids() {
            let Ok(st) = std::fs::read_to_string(format!("/proc/{p}/stat")) else { continue };
            let Some(ppid) = stat_fields(&st).and_then(|f| f.get(1).map(|s| s.to_string())) else { continue };
            kids.entry(ppid).or_default().push(p.clone());
            if std::fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.trim() == "darlingserver") {
                let cmd = std::fs::read(format!("/proc/{p}/cmdline")).unwrap_or_default();
                if cmd.split(|&b| b == 0).nth(1).is_some_and(|a| realpath(&String::from_utf8_lossy(a)) == prefix) {
                    servers.push(p);
                }
            }
        }
        let mut count: Vec<(String, usize)> = Vec::new();
        for k in servers.iter().flat_map(|s| kids.get(s).into_iter().flatten()) {
            let Ok(ns) = std::fs::read_link(format!("/proc/{k}/ns/pid")) else { continue };
            let ns = ns.to_string_lossy().into_owned();
            match count.iter_mut().find(|c| c.0 == ns) {
                Some(c) => c.1 += 1,
                None => count.push((ns, 1)),
            }
        }
        // (the first of the largest, so a tie goes as it always did)
        count.iter().fold(None::<&(String, usize)>, |b, c| if b.is_none_or(|b| c.1 > b.1) { Some(c) } else { b }).map(|b| b.0.clone())
    }
}

impl World for Live {
    fn now(&mut self) -> f64 {
        now()
    }

    fn procs(&mut self) -> Procs {
        let mut out: Procs = Vec::new();
        let mut at: HashMap<i64, usize> = HashMap::new();
        let want = self.container_ns();
        for p in proc_pids() {
            if let Some(w) = &want {
                if !std::fs::read_link(format!("/proc/{p}/ns/pid")).is_ok_and(|ns| ns.to_string_lossy() == w.as_str()) {
                    continue;
                }
            }
            let Ok(status) = std::fs::read_to_string(format!("/proc/{p}/status")) else { continue };
            let ns: Vec<&str> = status.lines().find_map(|l| l.strip_prefix("NSpid:")).map(|l| l.split_whitespace().collect()).unwrap_or_default();
            if ns.len() < 2 {
                continue;
            }
            let Ok(cmd) = std::fs::read(format!("/proc/{p}/cmdline")) else { continue };
            let exe = String::from_utf8_lossy(cmd.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
            let Ok(st) = std::fs::read_to_string(format!("/proc/{p}/stat")) else { continue };
            let Some(st) = stat_fields(&st).filter(|f| f.len() > 19) else { continue };
            // a zombie is not a process to reclaim (its empty cmdline once had "" killed every 2 s)
            if st[0] == "Z" || st[0] == "X" {
                continue;
            }
            let n = |s: &str| s.parse::<i64>().ok();
            let (Some(t0), Some(ut), Some(stt), Some(dpid), Some(lpid)) = (n(st[19]), n(st[11]), n(st[12]), n(ns[ns.len() - 1]), n(&p)) else { continue };
            let pr = Proc { lpid, exe, start: self.boot + t0 as f64 / self.clk, cpu: (ut + stt) as f64 / self.clk };
            match at.get(&dpid) {
                Some(&i) => out[i].1 = pr,
                None => {
                    at.insert(dpid, out.len());
                    out.push((dpid, pr));
                }
            }
        }
        out
    }

    fn marks(&mut self, jetsam: bool) -> Marks {
        read_marks(if jetsam { &self.cfg.jdir } else { &self.cfg.dir }, jetsam)
    }

    fn ask_front(&mut self, pids: &[i64]) {
        self.ask(pids, &[]);
    }

    fn front_state(&mut self) -> Option<Front> {
        front_state(&self.cfg.front, 0.0)
    }

    fn wait_front(&mut self, pids: &[i64], dumps: &[(i64, String)]) -> Option<Front> {
        let t = now();
        self.ask(pids, dumps);
        while now() < t + 4.0 {
            if let Some(fs) = front_state(&self.cfg.front, t) {
                return Some(fs);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        None
    }

    fn start_of(&mut self, lpid: i64) -> f64 {
        let st = std::fs::read_to_string(format!("/proc/{lpid}/stat")).unwrap_or_default();
        stat_fields(&st).and_then(|f| f.get(19)?.parse::<i64>().ok()).map_or(0.0, |t| self.boot + t as f64 / self.clk)
    }

    fn kill(&mut self, lpid: i64) -> bool {
        // SAFETY: kill(2) has no memory preconditions
        i32::try_from(lpid).is_ok_and(|p| p > 0 && unsafe { libc::kill(p, libc::SIGKILL) } == 0)
    }
}

impl Live {
    /// openurl's request: the Darling pids to report and the (pid, bundle id) whose RunningBoard state to dump
    fn ask(&self, pids: &[i64], dumps: &[(i64, String)]) {
        let mut body: String = pids.iter().map(|p| format!("{p}\n")).collect();
        body.extend(dumps.iter().map(|(p, b)| format!("dump {p} {b}\n")));
        let tmp = self.cfg.front_req.with_extension("req.new");
        if std::fs::write(&tmp, body).is_ok() {
            let _ = std::fs::rename(&tmp, &self.cfg.front_req);
        }
    }
}

#[derive(Default, Debug)]
struct Seen {
    cpu: Vec<(f64, f64)>,
    bg: Option<f64>,
    why: String,
    uisvc: bool,
    fg_seen: f64,
    clean: Option<f64>,
}

type Key = (i64, u64);

/// The policy and what it remembers between sweeps
pub struct Jetsam {
    pub cfg: Config,
    start: f64,
    resident: HashSet<String>,
    dbg_dir: Option<String>,
    warned: f64,
    front_asked: f64,
    plists: HashMap<String, Option<plist::Dictionary>>,
    runner: HashMap<String, bool>,
    /// executable -> quick relaunches (each doubles its grace)
    kills: HashMap<String, i32>,
    killed_at: HashMap<String, f64>,
    instant: HashMap<String, i32>,
    seen: HashMap<Key, Seen>,
}

struct Row {
    dpid: i64,
    lpid: i64,
    exe: String,
    start: f64,
    key: Key,
    sm: Option<(f64, Vec<i64>)>,
    jm: Option<(f64, Vec<i64>)>,
    idle: bool,
}

fn has_any(exe: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| exe.contains(k))
}

pub fn name_of(exe: &str) -> &str {
    exe.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

fn host_path(p: &str) -> &str {
    if p.starts_with("/Volumes/SystemRoot/") { &p[VIEW.len()..] } else { p }
}

impl Jetsam {
    pub fn new(cfg: Config, start: f64) -> Jetsam {
        Jetsam {
            resident: cfg.resident.clone(),
            dbg_dir: cfg.dbg_dir.clone(),
            cfg,
            start,
            warned: 0.0,
            front_asked: 0.0,
            plists: HashMap::new(),
            runner: HashMap::new(),
            kills: HashMap::new(),
            killed_at: HashMap::new(),
            instant: HashMap::new(),
            seen: HashMap::new(),
        }
    }

    /// An XCTest runner (issue #48): its bundle carries an .xctest plug-in, or it is <Target>-Runner / XCTRunner
    fn test_runner(&mut self, exe: &str) -> bool {
        if let Some(&r) = self.runner.get(exe) {
            return r;
        }
        let app = exe.find(".app/").map_or("", |i| &exe[..i + 4]);
        let plug = std::fs::read_dir(Path::new(host_path(app)).join("PlugIns")).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".xctest"));
        let r = plug || app.ends_with("-Runner.app") || app.ends_with("/XCTRunner.app");
        self.runner.insert(exe.to_string(), r);
        r
    }

    /// LLDB is attached (issue #60): its gdbstub socket, newer than the process (Darling pids are reused)
    fn debugged(&mut self, dpid: i64, start: f64) -> bool {
        let Some(udid) = &self.cfg.udid else { return false };
        let dir = self.dbg_dir.get_or_insert_with(|| crate::rundir::run_dir().to_string_lossy().into_owned());
        mtime(&Path::new(dir).join(format!("x86sim-dbg-{udid}-{dpid}.sock"))).is_some_and(|mt| mt + 1.0 >= start)
    }

    fn info(&mut self, exe: &str) -> Option<&plist::Dictionary> {
        self.plists
            .entry(exe.to_string())
            .or_insert_with(|| {
                let dir = Path::new(host_path(exe)).parent()?.to_path_buf();
                plist::Value::from_file(dir.join("Info.plist")).ok()?.into_dictionary()
            })
            .as_ref()
    }

    fn bundle_id(&mut self, exe: &str) -> Option<String> {
        self.info(exe)?.get("CFBundleIdentifier")?.as_string().map(str::to_string)
    }

    /// an audio-mode app streaming output (issue #60)
    fn playing(&mut self, exe: &str, lpid: i64) -> bool {
        let audio = self.info(exe).and_then(|d| d.get("UIBackgroundModes")?.as_array().cloned()).is_some_and(|a| a.iter().any(|m| m.as_string() == Some("audio")));
        audio && self.cfg.audio_out.join(lpid.to_string()).exists()
    }

    fn parked(&self, exe: &str) -> bool {
        let base = exe.rsplit('/').next().unwrap_or(exe);
        self.cfg.parked.iter().any(|k| base.contains(k.as_str()))
    }

    fn last_input(&self) -> f64 {
        mtime(&self.cfg.input).unwrap_or(0.0)
    }

    /// (background, foreground) evidence for an app: positive signals only; foreground wins
    fn app_view(&mut self, exe: &str, dpid: i64, sm: bool, jm: Option<&(f64, Vec<i64>)>, fs: Option<&Front>, age: f64) -> (Vec<String>, Vec<String>) {
        let field = |i: usize| jm.and_then(|j| j.1.get(i).copied()).unwrap_or(-1);
        let (bg, role) = (field(3), field(4));
        let (mut back, mut fore): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        if sm {
            back.push("suspended".into());
        }
        if bg == 1 {
            back.push("darwin bg".into());
        }
        if role == 3 || role == 6 {
            back.push(format!("role {role}"));
        }
        if let Some(fs) = fs {
            let bid = self.bundle_id(exe);
            let (vis, task, scenes) = fs.pids.get(&dpid).copied().unwrap_or((-1, -1, -1));
            // FrontBoard's per-scene visibility tells an app left at the home screen from one on screen (RAM 4)
            match (scenes, vis) {
                (s, _) if s > 0 => fore.push("scene visible".into()),
                (0, 1) if age > SCENE_SETTLE => back.push("no visible scene".into()),
                (0, 1) => fore.push("launching".into()),
                (_, 1) => fore.push("visible".into()),
                (_, 0) => back.push("not visible".into()),
                _ => {}
            }
            if task == RB_SUSPENDED {
                back.push("rb suspended".into());
            }
            if let (Some(layout), Some(b)) = (&fs.layout, &bid) {
                if layout.contains(b) { &mut fore } else { &mut back }.push("layout".into());
            }
            if let (Some(front), Some(b)) = (&fs.front, &bid) {
                if front == b { &mut fore } else { &mut back }.push(format!("frontmost {front}"));
            }
        }
        (back, fore)
    }

    /// The simulator's memory-pressure event (RAM 12): touched when an app goes to the background, at most every
    /// WARN_EVERY s
    fn memory_warning(&mut self, now: f64) {
        if !self.cfg.warn || now - self.warned < self.cfg.warn_every {
            return;
        }
        self.warned = now;
        let Ok(c) = std::ffi::CString::new(self.cfg.warn_file.as_os_str().as_encoded_bytes()) else { return };
        // SAFETY: c is a valid path; NULL times means now
        if unsafe { libc::utimes(c.as_ptr(), std::ptr::null()) } == 0 {
            println!("{} jetsam: memory warning", hms());
        }
    }

    fn grace(&self, exe: &str, base: f64) -> f64 {
        self.cfg.backoff_max.min(base * 2f64.powi(self.kills.get(exe).copied().unwrap_or(0)))
    }

    /// Records a CPU sample; true when the process used under CPU_IDLE s over the last CPU_WIN s
    fn cpu_idle(&mut self, key: Key, now: f64, cpu: f64) -> bool {
        let h = &mut self.seen.entry(key).or_default().cpu;
        h.push((now, cpu));
        while h.len() > 2 && h[1].0 <= now - CPU_WIN {
            h.remove(0);
        }
        h[0].0 <= now - CPU_WIN + POLL && cpu - h[0].1 < CPU_IDLE
    }

    /// CPU samples only (--status samples CPU_WIN first)
    pub fn sample(&mut self, w: &mut dyn World) {
        for (dpid, p) in w.procs() {
            let t = w.now();
            self.cpu_idle((dpid, p.start.to_bits()), t, p.cpu);
        }
    }

    fn kept(&mut self, w: &mut dyn World, r: &Row, fresh: Option<&Front>, susp: &Marks, js: &Marks) -> Option<(Vec<String>, Vec<String>, bool)> {
        let s0 = w.start_of(r.lpid);
        let sm = susp.get(&r.dpid).is_some_and(|m| m.0 + 1.0 >= s0);
        let jm = js.get(&r.dpid).filter(|m| m.0 + 1.0 >= s0);
        let age = w.now() - s0;
        let (back, mut fore) = self.app_view(&r.exe, r.dpid, sm, jm, fresh, age);
        if self.debugged(r.dpid, s0) {
            fore.push("debugger".into());
        }
        if self.playing(&r.exe, r.lpid) {
            fore.push("playing audio".into());
        }
        Some((back, fore, sm))
    }

    /// One sweep: reclaims what is due (status: prints what would be and when). Returns the Linux pids killed.
    pub fn sweep(&mut self, w: &mut dyn World, verbose: bool, status: bool) -> Vec<i64> {
        let now = w.now();
        let (susp, js, procs) = (w.marks(false), w.marks(true), w.procs());
        // relaunched soon after its kill: something needs it, back off
        for (_, p) in &procs {
            let Some(&k) = self.killed_at.get(&p.exe) else { continue };
            if k < p.start && p.start < k + RELAUNCH {
                let n = *self.kills.entry(p.exe.clone()).and_modify(|n| *n += 1).or_insert(1);
                self.killed_at.remove(&p.exe);
                let name = name_of(&p.exe);
                if p.start < k + self.cfg.instant && !p.exe.contains(".app/") && !p.exe.contains(".appex/") {
                    let i = *self.instant.entry(p.exe.clone()).and_modify(|n| *n += 1).or_insert(1);
                    if i >= 2 && self.resident.insert(name.to_string()) {
                        println!("{} jetsam: {name} is in use (back at once twice): kept from now on", hms());
                    }
                }
                println!("{} jetsam: {name} came back {:.0} s after its kill; grace now x{}", hms(), p.start - k, 1u64 << n.min(63));
            } else if p.start >= k + RELAUNCH {
                self.killed_at.remove(&p.exe);
            }
        }
        let live: HashSet<Key> = procs.iter().map(|(d, p)| (*d, p.start.to_bits())).collect();
        self.seen.retain(|k, _| live.contains(k));
        let mut rows = Vec::new();
        for (dpid, p) in &procs {
            let key = (*dpid, p.start.to_bits());
            // (a mark older than the process is a reused pid's)
            let sm = susp.get(dpid).filter(|m| m.0 + 1.0 >= p.start).cloned();
            let jm = js.get(dpid).filter(|m| m.0 + 1.0 >= p.start).cloned();
            let idle = self.cpu_idle(key, now, p.cpu);
            rows.push(Row { dpid: *dpid, lpid: p.lpid, exe: p.exe.clone(), start: p.start, key, sm, jm, idle });
        }
        rows.retain(|r| !self.parked(&r.exe));
        let mut app_rows: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].exe.contains(".app/") && !rows[i].exe.contains(".appex/") && !has_any(&rows[i].exe, NEVER)).collect();
        // issue #60: no app is reclaimed while a UI test's runner lives (Apple's simulator has no jetsam in a test)
        let runners: Vec<bool> = app_rows.iter().map(|&i| self.test_runner(&rows[i].exe.clone())).collect();
        let testing = runners.contains(&true);
        let mut it = runners.into_iter();
        app_rows.retain(|_| !it.next().unwrap_or(false));
        let mut fg_app = testing;
        if testing {
            for &i in &app_rows {
                self.seen.get_mut(&rows[i].key).unwrap().bg = None;
            }
        }
        let judged: Vec<usize> = if testing { Vec::new() } else { app_rows.clone() };
        if !judged.is_empty() && now - self.front_asked > FRONT_EVERY {
            self.front_asked = now;
            w.ask_front(&judged.iter().map(|&i| rows[i].dpid).collect::<Vec<_>>());
        }
        let fs = w.front_state();
        let inp = self.last_input();
        let mut apps: Vec<(bool, f64, usize)> = Vec::new(); // (not a UI service, background since, row)
        for &i in &judged {
            let r = &rows[i];
            let (back, mut fore) = self.app_view(&r.exe, r.dpid, r.sm.is_some(), r.jm.as_ref(), fs.as_ref(), now - r.start);
            if self.debugged(r.dpid, r.start) {
                fore.push("debugger".into());
            }
            if self.playing(&r.exe, r.lpid) {
                fore.push("playing audio".into());
            }
            let uisvc = has_any(&r.exe, UISVC);
            if !back.is_empty() && fore.is_empty() {
                if self.seen[&r.key].bg.is_none() {
                    self.memory_warning(now);
                }
                let st = self.seen.get_mut(&r.key).unwrap();
                let since = *st.bg.get_or_insert(r.sm.as_ref().map_or(now, |m| m.0));
                st.why = back.join(", ");
                st.uisvc |= uisvc;
                apps.push((!st.uisvc, since, i));
                continue;
            }
            let st = self.seen.get_mut(&r.key).unwrap();
            st.bg = None;
            st.fg_seen = now;
            fg_app |= !uisvc;
        }
        // most recently backgrounded first; UI services last (stable, as the order seen)
        apps.sort_by(|a, b| (b.0, b.1).partial_cmp(&(a.0, a.1)).unwrap_or(std::cmp::Ordering::Equal));
        let mut due: Vec<(usize, String)> = Vec::new();
        for (n, &(_, since, i)) in apps.iter().enumerate() {
            let r = &rows[i];
            let st = &self.seen[&r.key];
            let base = if st.uisvc { self.cfg.uisvc_grace } else if (n as i64) < self.cfg.keep { self.cfg.last } else { self.cfg.app };
            let g = self.grace(&r.exe, base);
            // touched or typed while this app was in front: kept INPUT_KEEP s
            let used = inp != 0.0 && now - inp < self.cfg.input_keep && st.fg_seen >= inp - 2.0 * POLL;
            if now - since > g && !used {
                due.push((i, format!("app in the background {:.0} s ({})", now - since, st.why)));
            } else if status {
                println!("  app    {:<40} {:5.0} s of {:.0} ({}){}", name_of(&r.exe), now - since, g, st.why, if used { ", in use" } else { "" });
            }
        }
        let mut killed: Vec<(i64, i64, String, String)> = Vec::new();
        if !due.is_empty() && !status {
            // right before the kill: RunningBoard's and SpringBoard's view again, fresh; anything in front now is kept
            let pids: Vec<i64> = due.iter().map(|d| rows[d.0].dpid).collect();
            let mut dumps = Vec::new();
            for d in &due {
                let exe = rows[d.0].exe.clone();
                dumps.extend(self.bundle_id(&exe).map(|b| (rows[d.0].dpid, b)));
            }
            self.front_asked = w.now();
            let fresh = w.wait_front(&pids, &dumps);
            let (susp2, js2) = (w.marks(false), w.marks(true));
            for (i, why) in due {
                let r = &rows[i];
                let Some((back, fore, sm2)) = self.kept(w, r, fresh.as_ref(), &susp2, &js2) else { continue };
                // without a fresh answer only the Linux-side signals count (issue #60)
                if fresh.is_none() && fore.is_empty() && back.is_empty() {
                    continue;
                }
                if !fore.is_empty() || back.is_empty() {
                    let what = if fore.is_empty() { "no background signal any more".into() } else { format!("foreground ({})", fore.join(", ")) };
                    println!("{} jetsam: kept {} (pid {}): {what}", hms(), name_of(&r.exe), r.dpid);
                    self.seen.get_mut(&r.key).unwrap().bg = None;
                    continue;
                }
                // killed on RunningBoard's view alone: its full state, for the log
                if !(sm2 || back.iter().any(|b| b == "darwin bg" || b.starts_with("role"))) {
                    let d = fresh.as_ref().and_then(|f| f.dumps.get(&r.dpid)).map(|v| v.join(" ")).unwrap_or_default();
                    let flat: String = d.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(4000).collect();
                    println!("{} jetsam: {} (pid {}) state: {}", hms(), name_of(&r.exe), r.dpid, if flat.is_empty() { "-" } else { &flat });
                }
                killed.push((r.lpid, r.dpid, r.exe.clone(), why));
            }
        }
        // HOT's long grace is for app opens: not at an untouched home screen (RAM 9)
        let warm = now - self.last_input().max(self.start) < self.cfg.idle_hot;
        let host_apps = app_rows.iter().any(|&i| !has_any(&rows[i].exe, UISVC));
        for r in &rows {
            if r.exe.contains(".appex/") {
                if (self.cfg.webkit_with_app && r.exe.contains("com.apple.WebKit.") && host_apps) || has_any(&r.exe, NEVER_EXT) {
                    continue;
                }
                if let Some(sm) = &r.sm {
                    if now - sm.0 > self.grace(&r.exe, self.cfg.ext) && !self.debugged(r.dpid, r.start) {
                        killed.push((r.lpid, r.dpid, r.exe.clone(), format!("extension suspended {:.0} s", now - sm.0)));
                    }
                }
                continue;
            }
            let Some(jm) = r.jm.as_ref().filter(|j| j.1.len() >= 2) else { continue };
            let (dirty, name) = (jm.1[1], name_of(&r.exe));
            if r.exe.contains(".app/") || !self.cfg.daemons || self.resident.contains(name) {
                continue;
            }
            let idle_exit = dirty & 2 != 0 || self.cfg.demand.contains(name) || (self.cfg.xpc_idle && r.exe.contains(".xpc/"));
            if dirty & 1 == 0 || !idle_exit {
                continue;
            }
            let st = self.seen.get_mut(&r.key).unwrap();
            if !r.idle || (dirty & 4 != 0 && !self.cfg.dirty_ok.contains(name)) {
                st.clean = None;
                continue;
            }
            // clean since its last dirty flip and since it was seen idle
            let since = jm.0.max(*st.clean.get_or_insert(now));
            let base = if dirty & 4 != 0 {
                self.cfg.dirty_idle.max(if fg_app { self.cfg.idle_hot } else { 0.0 })
            } else if fg_app || (self.cfg.hot.contains(name) && warm) {
                self.cfg.idle_hot
            } else {
                self.cfg.idle
            };
            let g = self.grace(&r.exe, base);
            if now - since > g {
                killed.push((r.lpid, r.dpid, r.exe.clone(), format!("daemon {} and idle {:.0} s", if dirty & 4 != 0 { "dirty" } else { "clean" }, now - since)));
            } else if status {
                println!("  daemon {name:<40} {:5.0} s of {g:.0}", now - since);
            }
        }
        if status {
            println!("  foreground app: {}{}", if fg_app { "True" } else { "False" }, if testing { " (a UI test runs: no app is reclaimed)" } else { "" });
            return Vec::new();
        }
        let mut done = Vec::new();
        for (lpid, dpid, exe, why) in &killed {
            if w.kill(*lpid) {
                self.killed_at.insert(exe.clone(), w.now());
                println!("{} jetsam: killed {} (pid {dpid}, {why})", hms(), name_of(exe));
                done.push(*lpid);
            }
        }
        if verbose {
            println!("{} suspended, {} tracked, {} killed", susp.len(), js.len(), killed.len());
        }
        done
    }
}

/// `x86sim-ctl jetsam [--once] [-v] [--status]`
pub fn run(once: bool, verbose: bool, status: bool) -> Result<(), String> {
    if env("X86SIM_JETSAM").as_deref() == Some("0") {
        return Ok(());
    }
    let cfg = Config::from_env()?;
    let start = now();
    let mut w = Live::new(cfg.clone(), start);
    let mut j = Jetsam::new(cfg, start);
    if status {
        while now() < start + CPU_WIN + POLL {
            j.sample(&mut w);
            std::thread::sleep(Duration::from_secs_f64(POLL));
        }
        j.sweep(&mut w, false, true);
        return Ok(());
    }
    loop {
        j.sweep(&mut w, verbose, false);
        if once {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs_f64(POLL));
    }
}

// ---- a recorded scenario (tests, the old-vs-new oracle) ----

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// `--simulate FILE`: {"start": T, "sweeps": [Sweep]}; the rest (Info.plists, debug sockets, simaudio's marks, the
/// input mark) is read for real. Prints the log, then "sweep N killed: [lpids]" after each sweep.
#[derive(Deserialize)]
struct Scenario {
    start: Option<f64>,
    sweeps: Vec<Sweep>,
}

#[derive(Deserialize, Clone)]
struct Sweep {
    now: f64,
    /// [dpid, lpid, exe, start, cpu]
    procs: Vec<(i64, i64, String, f64, f64)>,
    /// [pid, mtime] (absent: the real directory)
    susp: Option<Vec<(i64, f64)>>,
    /// [pid, mtime, fields]
    jetsam: Option<Vec<(i64, f64, Vec<i64>)>>,
    #[serde(default)]
    front: Option<Front>,
    /// absent: as front
    #[serde(default, deserialize_with = "present")]
    fresh: Option<Option<Front>>,
    #[serde(default)]
    start_of: HashMap<String, f64>,
    #[serde(default)]
    status: bool,
    #[serde(default)]
    verbose: bool,
}

struct Simulated {
    cfg: Config,
    s: Sweep,
    killed: Vec<i64>,
}

impl World for Simulated {
    fn now(&mut self) -> f64 {
        self.s.now
    }

    fn procs(&mut self) -> Procs {
        self.s.procs.iter().map(|p| (p.0, Proc { lpid: p.1, exe: p.2.clone(), start: p.3, cpu: p.4 })).collect()
    }

    fn marks(&mut self, jetsam: bool) -> Marks {
        match (jetsam, &self.s.susp, &self.s.jetsam) {
            (false, Some(m), _) => m.iter().map(|m| (m.0, (m.1, Vec::new()))).collect(),
            (true, _, Some(m)) => m.iter().map(|m| (m.0, (m.1, m.2.clone()))).collect(),
            _ => read_marks(if jetsam { &self.cfg.jdir } else { &self.cfg.dir }, jetsam),
        }
    }

    fn ask_front(&mut self, _: &[i64]) {}

    fn front_state(&mut self) -> Option<Front> {
        self.s.front.clone()
    }

    fn wait_front(&mut self, _: &[i64], _: &[(i64, String)]) -> Option<Front> {
        self.s.fresh.clone().unwrap_or_else(|| self.s.front.clone())
    }

    fn start_of(&mut self, lpid: i64) -> f64 {
        self.s.start_of.get(&lpid.to_string()).copied().or_else(|| self.s.procs.iter().find(|p| p.1 == lpid).map(|p| p.3)).unwrap_or(0.0)
    }

    fn kill(&mut self, lpid: i64) -> bool {
        self.killed.push(lpid);
        true
    }
}

pub fn simulate(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sc: Scenario = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let cfg = Config::from_env()?;
    let mut j = Jetsam::new(cfg.clone(), sc.start.unwrap_or_else(now));
    for (n, s) in sc.sweeps.into_iter().enumerate() {
        let (verbose, status) = (s.verbose, s.status);
        let mut w = Simulated { cfg: cfg.clone(), s, killed: Vec::new() };
        j.sweep(&mut w, verbose, status);
        println!("sweep {n} killed: [{}]", w.killed.iter().map(i64::to_string).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// `--front`: openurl's last answer for this device, parsed (JSON; null when none or stale)
pub fn front_json() -> Result<String, String> {
    let cfg = Config::from_env()?;
    serde_json::to_string(&front_state(&cfg.front, 0.0)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_answer_parsed() {
        let f = parse_front("com.apple.Maps\npid 7 1 4 0\ndump 7 state <RBS| task:running\n  endowments: x>\ndump 7 bks 8 (null)\npid 8 0 3\nlayout 2 a b\nlayout -1 c\npid x 1 2 3\n");
        assert_eq!(f.front.as_deref(), Some("com.apple.Maps"));
        assert_eq!(f.pids.get(&7), Some(&(1, 4, 0)));
        assert_eq!(f.pids.get(&8), Some(&(0, 3, -1)));
        assert_eq!(f.dumps[&7].len(), 3);
        assert_eq!(f.dumps[&7][1], "endowments: x>");
        assert_eq!(f.layout, Some(["a", "b"].iter().map(|s| s.to_string()).collect()));
        assert_eq!(parse_front("?\n").front, None);
    }

    #[test]
    fn names() {
        assert_eq!(name_of("/Volumes/SystemRoot/x/Foo.app/Foo"), "Foo");
        assert_eq!(name_of("/usr/libexec/trustd/"), "trustd");
        assert_eq!(host_path("/Volumes/SystemRoot/a/b"), "/a/b");
    }
}
