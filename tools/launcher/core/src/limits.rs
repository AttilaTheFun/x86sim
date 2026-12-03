//! Host resource limits (docs/LIMITS.md): how many devices run at once, the free memory and load a boot needs, all
//! devices' memory together, and each device's caps. This is the one implementation: `x86sim-ctl limits` (the CLI's
//! `x86sim limits`, boot-a64.sh's `gate` and `device-env`) and the launcher / web hub / MCP / pool call it.
//! (cli/libexec/limits.py is a shim that runs `x86sim-ctl limits`.)
//!
//! Host-wide limits (x86sim.env, ~/.config/x86sim/limits.env, or the environment; cli/lib/config.sh reads them):
//!   X86SIM_MAX_DEVICES     devices running at once, from every entry point and every checkout (0 = no limit)
//!   X86SIM_COUNT_WATCHES   1: a running Apple Watch counts toward X86SIM_MAX_DEVICES (0: watches are free)
//!   X86SIM_MIN_FREE_MEM    a boot starts only while MemAvailable is at least this (e.g. 5G; 0 = off)
//!   X86SIM_MAX_LOAD        a boot starts only while the 1-minute load average is below this: "2x" = 2 x nproc, or a
//!                          plain number (0 = off)
//!   X86SIM_TOTAL_MEM_MAX   memory for all devices together: MemoryMax of x86sim.slice, the parent of every device's
//!                          systemd scope (cli/libexec/limited.sh; empty = none)
//!   X86SIM_DEVICE_SWAP     auto | on | off: may devices swap (auto: only when every active swap is zram; limited.sh)
//! Per device (its launcher.json, the environment, else the host-wide value of the same name; limited.sh applies them):
//!   X86SIM_MEM_MAX (mem_max), X86SIM_CPU_QUOTA (cpu_quota, e.g. 400%), X86SIM_CPU_WEIGHT (cpu_weight),
//!   X86SIM_IO_MAX (io_max), X86SIM_IO_IOPS (io_iops)
//!
//! State: <run dir>/x86sim-limits/{lock,claims.json} (the user's runtime dir: shared by every checkout and worktree,
//! and by the Python limits.py of older checkouts: the same lock, the same claims). A device counts while its
//! darlingserver runs (X86SIM_DEVICE in its environment, hosting launchd_sim) or while a boot that passed the gate is
//! still starting (its claim: the owner process lives, and its TTL has not run out). Two boots that race for the last
//! slot take the lock in turn: the second sees the first's claim.
//!
//! - [`gate`]: before the launcher / web hub / MCP / pool / CLI spawn boot-a64.sh, so a boot at a limit fails at once
//!   with the reason (or waits for room), instead of in the boot log. The claim it makes is taken over by that
//!   boot-a64.sh's own gate.
//! - the host-wide settings file, ~/.config/x86sim/limits.env (the web hub's Settings and `x86sim limits set` write it;
//!   x86sim.env and the environment override it).
use crate::aot::repo_root;
use crate::devlife::realpath;
use crate::pyjson::{self, dict, Py};
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The exit status at a limit (`x86sim limits gate` / `check`, boot-a64.sh)
pub const EXIT_LIMIT: i32 = 3;
/// how long the launcher's claim holds a slot for the boot-a64.sh it spawns, until that one's own gate takes it over
const CLAIM_TTL_S: u64 = 120;

/// Host-wide settings (limits.env): name, default, what it is (tooltips, MCP)
pub const GLOBAL: [(&str, &str, &str); 10] = [
    ("X86SIM_MAX_DEVICES", "0", "Devices running at once, from every entry point (0 = no limit)"),
    ("X86SIM_COUNT_WATCHES", "1", "A running Apple Watch counts toward the device limit (1) or not (0)"),
    ("X86SIM_MIN_FREE_MEM", "3G", "Free memory (MemAvailable) a boot needs, e.g. 5G (0 = off)"),
    ("X86SIM_MAX_LOAD", "2x", "1-minute load a boot must be under: 2x = twice the CPUs, or a number (0 = off)"),
    ("X86SIM_TOTAL_MEM_MAX", "", "Memory for all devices together (x86sim.slice MemoryMax), e.g. 24G (empty = none)"),
    ("X86SIM_MEM_MAX", "12G", "Default memory cap of each device (MemoryMax)"),
    ("X86SIM_CPU_QUOTA", "", "Default CPU cap of each device (CPUQuota), e.g. 400% = four cores (empty = none)"),
    ("X86SIM_CPU_WEIGHT", "40", "Default CPU weight of each device (desktop apps: 100)"),
    ("X86SIM_IO_MAX", "40M", "Default disk read/write cap of each device, bytes/s (0 = no scope at all)"),
    ("X86SIM_DEVICE_SWAP", "auto", "May devices swap: auto (only when every active swap is zram), on, off"),
];

/// The host-wide limits the gate reads
pub const GLOBAL_KEYS: [&str; 6] = ["X86SIM_MAX_DEVICES", "X86SIM_COUNT_WATCHES", "X86SIM_MIN_FREE_MEM", "X86SIM_MAX_LOAD", "X86SIM_TOTAL_MEM_MAX", "X86SIM_DEVICE_SWAP"];
/// launcher.json field -> variable (limited.sh / boot-a64.sh)
pub const DEVICE_KEYS: [(&str, &str); 5] = [("mem_max", "X86SIM_MEM_MAX"), ("cpu_quota", "X86SIM_CPU_QUOTA"), ("cpu_weight", "X86SIM_CPU_WEIGHT"), ("io_max", "X86SIM_IO_MAX"), ("io_iops", "X86SIM_IO_IOPS")];
/// What `x86sim limits set` takes
pub const SETTABLE: [&str; 11] = [
    "X86SIM_MAX_DEVICES",
    "X86SIM_COUNT_WATCHES",
    "X86SIM_MIN_FREE_MEM",
    "X86SIM_MAX_LOAD",
    "X86SIM_TOTAL_MEM_MAX",
    "X86SIM_DEVICE_SWAP",
    "X86SIM_MEM_MAX",
    "X86SIM_CPU_QUOTA",
    "X86SIM_CPU_WEIGHT",
    "X86SIM_IO_MAX",
    "X86SIM_IO_IOPS",
];

fn default_of(k: &str) -> &'static str {
    match k {
        "X86SIM_MAX_DEVICES" => "0",
        "X86SIM_COUNT_WATCHES" => "1",
        "X86SIM_MIN_FREE_MEM" => "3G",
        "X86SIM_MAX_LOAD" => "2x",
        "X86SIM_DEVICE_SWAP" => "auto",
        "X86SIM_MEM_MAX" => "12G",
        "X86SIM_CPU_WEIGHT" => "40",
        "X86SIM_IO_MAX" => "40M",
        "X86SIM_IO_IOPS" => "4000",
        _ => "",
    }
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

fn env_set(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// Python's float() of a setting: None when unreadable
fn pyfloat(s: &str) -> Option<f64> {
    let t = s.trim();
    let t = t.replace('_', "");
    match t.to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => Some(f64::NAN),
        _ if t.is_empty() || t.contains(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E') => None,
        _ => t.parse().ok(),
    }
}

/// '5G' / '512M' / '5120' (MB) / '' -> MB (0 = off); None if unreadable
pub fn size_mb(v: &str) -> Option<f64> {
    let v = v.trim().to_uppercase();
    let v = v.trim_end_matches('B');
    if matches!(v, "" | "0" | "OFF" | "NONE" | "INFINITY") {
        return Some(0.0);
    }
    let last = v.chars().last()?;
    let mul = match last {
        'K' => Some(1.0 / 1024.0),
        'M' => Some(1.0),
        'G' => Some(1024.0),
        'T' => Some(1024.0 * 1024.0),
        _ => None,
    };
    match mul {
        Some(m) => pyfloat(&v[..v.len() - 1]).map(|f| f * m),
        None => pyfloat(v),
    }
}

/// '2x' -> 2 * ncpu; '24' -> 24; '0' / '' -> 0 (off); None if unreadable
pub fn load_max(v: &str, ncpu: usize) -> Option<f64> {
    let v = v.trim().to_lowercase();
    if matches!(v.as_str(), "" | "0" | "off") {
        return Some(0.0);
    }
    match v.strip_suffix('x') {
        Some(n) => pyfloat(n).map(|f| f * ncpu as f64),
        None => pyfloat(&v),
    }
}

/// The CPUs online (Python's os.cpu_count())
pub fn nproc() -> usize {
    // SAFETY: plain libc call
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    if n > 0 { n as usize } else { 1 }
}

/// The environment cli/lib/config.sh makes of this one (environment > x86sim.env > limits.env): every tool reads the
/// configuration through it. Read each time, never kept: a long-lived process (the hub) sees a changed limits.env.
pub fn config_env() -> HashMap<String, String> {
    let root = repo_root();
    let out = Command::new("sh")
        .arg("-c")
        .arg(r#". "$1" >/dev/null 2>&1; env -0"#)
        .arg("sh")
        .arg(root.join("cli/lib/config.sh"))
        .env("X86SIM_ROOT", &root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).split('\0').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        _ => std::env::vars().collect(),
    }
}

/// The host-wide limits in effect
#[derive(Debug, Clone)]
pub struct Limits {
    pub max_devices: u64,
    pub count_watches: bool,
    pub min_free_mb: f64,
    pub max_load: f64,
    pub total_mem_max: String,
    /// the GLOBAL_KEYS' values (setting or default)
    pub raw: Vec<(String, String)>,
    pub nproc: usize,
}

impl Limits {
    pub fn raw(&self, k: &str) -> &str {
        self.raw.iter().find(|r| r.0 == k).map(|r| r.1.as_str()).unwrap_or("")
    }
}

pub fn limits() -> Limits {
    limits_from(&config_env())
}

pub fn limits_from(cfg: &HashMap<String, String>) -> Limits {
    let raw: Vec<(String, String)> = GLOBAL_KEYS.iter().map(|k| (k.to_string(), cfg.get(*k).cloned().unwrap_or_else(|| default_of(k).to_string()))).collect();
    let get = |k: &str| raw.iter().find(|r| r.0 == k).map(|r| r.1.clone()).unwrap_or_default();
    let ncpu = nproc();
    let md = get("X86SIM_MAX_DEVICES");
    let maxd: i64 = if md.is_empty() { 0 } else { md.trim().parse().unwrap_or(0) };
    Limits {
        max_devices: maxd.max(0) as u64,
        count_watches: !matches!(get("X86SIM_COUNT_WATCHES").as_str(), "0" | "no" | "false" | "off"),
        min_free_mb: size_mb(&get("X86SIM_MIN_FREE_MEM")).filter(|v| *v != 0.0).unwrap_or(0.0),
        max_load: load_max(&get("X86SIM_MAX_LOAD"), ncpu).filter(|v| *v != 0.0).unwrap_or(0.0),
        total_mem_max: get("X86SIM_TOTAL_MEM_MAX"),
        raw,
        nproc: ncpu,
    }
}

// ---- what runs ----

/// <run dir>/x86sim-limits (X86SIM_LIMITS_DIR: tests), made 0700
pub fn state_dir() -> PathBuf {
    let d = env_set("X86SIM_LIMITS_DIR").map(PathBuf::from).unwrap_or_else(|| crate::rundir::run_dir().join("x86sim-limits"));
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&d);
    d
}

/// Start time of pid (clock ticks since boot), None when it is gone (or a zombie)
pub fn proc_start(pid: i64) -> Option<i64> {
    let s = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let s = String::from_utf8_lossy(&s);
    let rest: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
    if matches!(rest.first(), Some(&"Z") | Some(&"X")) {
        return None;
    }
    rest.get(19)?.parse().ok()
}

fn environ(pid: u32, proc: &Path) -> HashMap<String, String> {
    let Ok(raw) = std::fs::read(proc.join(pid.to_string()).join("environ")) else { return HashMap::new() };
    String::from_utf8_lossy(&raw).split('\0').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// A device folder (path) whose runtime is a watchOS one
pub fn is_watch(device: &str) -> bool {
    std::fs::read_to_string(Path::new(device).join("runtime")).is_ok_and(|r| r.trim().starts_with("watchos-"))
}

/// {real device path: darlingserver pid} of every running device on this host (any checkout).
///
/// A device runs when its darlingserver hosts the runtime's launchd_sim, the rule the hub uses: a darlingserver that
/// only names a device in its environment (an AOT builder's or another private prefix started from a device's shell
/// inherits X86SIM_DEVICE) is not a phone. A phone still booting, before launchd_sim, is counted by its claim.
/// X86SIM_LIMITS_SCAN=0: none (tests: claims only); X86SIM_LIMITS_PROC: another /proc (tests).
pub fn running_devices() -> BTreeMap<String, u32> {
    if env("X86SIM_LIMITS_SCAN").as_deref() == Some("0") {
        return BTreeMap::new();
    }
    let proc = env_set("X86SIM_LIMITS_PROC").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/proc"));
    running_devices_in(&proc)
}

pub fn running_devices_in(proc: &Path) -> BTreeMap<String, u32> {
    let mut comm: HashMap<u32, String> = HashMap::new();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in std::fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().filter(|s| s.bytes().all(|b| b.is_ascii_digit())).and_then(|s| s.parse::<u32>().ok()) else { continue };
        let (Ok(c), Ok(st)) = (std::fs::read_to_string(e.path().join("comm")), std::fs::read_to_string(e.path().join("stat"))) else { continue };
        let Some(ppid) = st.rsplit_once(')').and_then(|r| r.1.split_whitespace().nth(1)).and_then(|p| p.parse::<u32>().ok()) else { continue };
        comm.insert(pid, c.trim().to_string());
        children.entry(ppid).or_default().push(pid);
    }
    let hosts_phone = |pid: u32| {
        let mut work: Vec<u32> = children.get(&pid).cloned().unwrap_or_default();
        while let Some(p) = work.pop() {
            if comm.get(&p).map(String::as_str) == Some("launchd_sim") {
                return true;
            }
            work.extend(children.get(&p).into_iter().flatten());
        }
        false
    };
    let mut out = BTreeMap::new();
    for (pid, c) in &comm {
        if c != "darlingserver" {
            continue;
        }
        if let Some(dev) = environ(*pid, proc).get("X86SIM_DEVICE").filter(|d| !d.is_empty()) {
            if hosts_phone(*pid) {
                out.insert(realpath(Path::new(dev)).display().to_string(), *pid);
            }
        }
    }
    out
}

fn read_claims(d: &Path) -> Py {
    pyjson::load(&d.join("claims.json")).filter(Py::is_dict).unwrap_or_else(Py::dict)
}

fn write_claims(d: &Path, claims: &Py) -> std::io::Result<()> {
    pyjson::dump_atomic(&d.join("claims.json"), claims, Some(1), ".tmp")
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// A claim still holds: its owner lives (the same process: its start time) and its TTL (if any) has not run out
pub fn claim_valid(c: &Py, now: f64) -> bool {
    if let Some(ttl) = c.get("ttl").filter(|t| t.truthy()) {
        if now - c.get("t").and_then(Py::as_f64).unwrap_or(0.0) > ttl.as_f64().unwrap_or(0.0) {
            return false;
        }
    }
    let pid = c.get("pid").and_then(Py::as_i64).unwrap_or(0);
    let start = match c.get("start") {
        Some(Py::Int(s)) => Some(*s),
        Some(Py::Float(f)) if f.fract() == 0.0 => Some(*f as i64),
        _ => None,
    };
    proc_start(pid).is_some_and(|s| Some(s) == start)
}

/// The host-wide limits lock (flock, exclusive): held while a gate reads, decides and claims
struct Lock(std::fs::File);

impl Lock {
    fn take(d: &Path) -> std::io::Result<Lock> {
        let f = std::fs::OpenOptions::new().append(true).create(true).open(d.join("lock"))?;
        loop {
            // SAFETY: a valid open descriptor
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(Lock(f));
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: a valid open descriptor
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Devices counted now: (running ones, live claims, the counted devices sorted; each device once)
fn usage(lim: &Limits, claims: &Py) -> (BTreeMap<String, u32>, Py, Vec<String>) {
    let run = running_devices();
    let t = now();
    let live = Py::Dict(claims.entries().iter().filter(|(_, v)| claim_valid(v, t)).cloned().collect());
    let devs: BTreeSet<String> = run.keys().cloned().chain(live.keys().into_iter().map(String::from)).collect();
    let counted = devs.into_iter().filter(|x| lim.count_watches || !is_watch(x)).collect();
    (run, live, counted)
}

pub fn mem_available_mb() -> f64 {
    let Ok(s) = std::fs::read_to_string("/proc/meminfo") else { return 0.0 };
    s.lines().find_map(|l| l.strip_prefix("MemAvailable:")).and_then(|r| r.split_whitespace().next()).and_then(|k| k.parse::<f64>().ok()).map(|k| k / 1024.0).unwrap_or(0.0)
}

fn mem_avail() -> f64 {
    env_set("X86SIM_LIMITS_MEMAVAIL_MB").and_then(|v| pyfloat(&v)).unwrap_or_else(mem_available_mb)
}

pub fn load1() -> f64 {
    if let Some(v) = env_set("X86SIM_LIMITS_LOAD") {
        return pyfloat(&v).unwrap_or(0.0);
    }
    let mut l = [0f64; 3];
    // SAFETY: l holds 3 values
    unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
    l[0]
}

fn short(x: &str) -> String {
    Path::new(x).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default().replace("device-a64-", "")
}

fn basename(x: &str) -> String {
    Path::new(x).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Why `device` may not boot now ([] = it may)
pub fn reasons_for(lim: &Limits, device: &str, counted: &[String]) -> Vec<String> {
    let mut why = vec![];
    let others: Vec<&String> = counted.iter().filter(|x| *x != device).collect();
    if lim.max_devices > 0 && (lim.count_watches || !is_watch(device)) && others.len() as u64 >= lim.max_devices {
        why.push(format!("{} of {} devices running (X86SIM_MAX_DEVICES): {}", others.len(), lim.max_devices, others.iter().map(|x| short(x)).collect::<Vec<_>>().join(", ")));
    }
    if lim.min_free_mb != 0.0 {
        let avail = mem_avail();
        if avail < lim.min_free_mb {
            why.push(format!("{:.1} GB of memory available, a boot needs {:.1} GB free (X86SIM_MIN_FREE_MEM)", avail / 1024.0, lim.min_free_mb / 1024.0));
        }
    }
    if lim.max_load != 0.0 {
        let l1 = load1();
        if l1 >= lim.max_load {
            why.push(format!("load {l1:.1}, a boot needs it under {:.1} (X86SIM_MAX_LOAD={}, {} CPUs)", lim.max_load, lim.raw("X86SIM_MAX_LOAD"), lim.nproc));
        }
    }
    why
}

/// One attempt: (ok, reasons). With `claim`, a slot is claimed for `device` (a real path) when ok, owned by `owner`
/// (for `ttl` seconds too when not 0).
pub fn try_gate(device: &str, owner: i64, ttl: f64, claim: bool) -> Result<(bool, Vec<String>)> {
    if env("X86SIM_LIMITS").as_deref() == Some("0") {
        // no limits (the only way past them)
        return Ok((true, vec![]));
    }
    let lim = limits();
    let d = state_dir();
    let _l = Lock::take(&d).with_context(|| format!("{}/lock", d.display()))?;
    let claims = read_claims(&d);
    let (run, mut live, counted) = usage(&lim, &claims);
    // this device already runs or was let through (the launcher's gate before its boot-a64.sh, a restart): it holds
    // its slot; the boot takes the claim over
    let held = run.contains_key(device) || live.contains(device);
    let why = if held { vec![] } else { reasons_for(&lim, device, &counted) };
    if claim {
        // ended claims go
        if why.is_empty() {
            if let Some(s) = proc_start(owner) {
                let ttl = if ttl != 0.0 { Py::Float(ttl) } else { Py::Int(0) };
                live.set(device, dict([("pid", Py::Int(owner)), ("start", Py::Int(s)), ("t", Py::Float(now())), ("ttl", ttl)]));
            }
        }
        write_claims(&d, &live).with_context(|| format!("{}/claims.json", d.display()))?;
    }
    Ok((why.is_empty(), why))
}

/// Gates `device` (a real path), trying again every 2 s for up to `wait_s` seconds while at a limit; `say` hears each
/// new reason it waits for.
pub fn gate_wait(device: &str, owner: i64, ttl: f64, wait_s: f64, claim: bool, say: Option<&dyn Fn(&str)>) -> Result<(bool, Vec<String>)> {
    let t0 = std::time::Instant::now();
    let mut last: Option<Vec<String>> = None;
    loop {
        let (ok, why) = try_gate(device, owner, ttl, claim)?;
        let el = t0.elapsed().as_secs_f64();
        if ok || el >= wait_s {
            return Ok((ok, why));
        }
        if let Some(say) = say {
            if last.as_ref() != Some(&why) {
                say(&format!("x86sim: waiting to boot {}: {}", basename(device), why.join("; ")));
            }
        }
        last = Some(why);
        let rest = wait_s - t0.elapsed().as_secs_f64();
        std::thread::sleep(std::time::Duration::from_secs_f64(rest.clamp(0.1, 2.0)));
    }
}

/// Drops the claim of `device` (a boot that gave up before its container started); only `owner`'s when given
pub fn release(device: &str, owner: Option<i64>) -> Result<()> {
    let d = state_dir();
    let _l = Lock::take(&d)?;
    let mut claims = read_claims(&d);
    if let Some(c) = claims.get(device) {
        if owner.is_none() || c.get("pid").and_then(Py::as_i64) == owner {
            claims.remove(device);
            write_claims(&d, &claims)?;
        }
    }
    Ok(())
}

/// x86sim.slice's memory now and its cap (bytes), from systemd ({} when systemctl does not answer)
fn slice_status() -> Py {
    let out = crate::devlife::output_within(Command::new("systemctl").args(["--user", "show", "x86sim.slice", "-p", "MemoryCurrent", "-p", "MemoryMax"]), std::time::Duration::from_secs(5));
    let Some(o) = out else { return Py::dict() };
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let kv: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once('=')).collect();
    let num = |k: &str| kv.get(k).filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).and_then(|v| v.parse::<i64>().ok()).map(Py::Int).unwrap_or(Py::Null);
    dict([("memory_current", num("MemoryCurrent")), ("memory_max", num("MemoryMax"))])
}

/// Active swap devices from /proc/swaps: (name, is zram)
pub fn swaps() -> Vec<(String, bool)> {
    let Ok(s) = std::fs::read_to_string("/proc/swaps") else { return vec![] };
    s.lines().skip(1).filter_map(|l| l.split_whitespace().next()).map(|n| (n.to_string(), n.starts_with("/dev/zram"))).collect()
}

/// (devices may swap, why) for X86SIM_DEVICE_SWAP auto|on|off (limited.sh decides the same way)
pub fn device_swap(setting: &str) -> (bool, String) {
    let v = setting.trim().to_lowercase();
    let v = if setting.is_empty() { "auto".to_string() } else { v };
    if matches!(v.as_str(), "on" | "yes" | "1" | "true") {
        return (true, "on".into());
    }
    if matches!(v.as_str(), "off" | "no" | "0" | "false") {
        return (false, "off".into());
    }
    let sw = swaps();
    if sw.is_empty() {
        return (false, "auto: no swap".into());
    }
    let disk: Vec<&str> = sw.iter().filter(|s| !s.1).map(|s| s.0.as_str()).collect();
    if !disk.is_empty() {
        return (false, format!("auto: disk swap {} active (zram only lets devices swap)", disk.join(", ")));
    }
    (true, "auto: zram only".into())
}

/// The limits and what is in use, as `x86sim limits status --json` prints it
pub fn status_py() -> Result<Py> {
    let lim = limits();
    let d = state_dir();
    let (run, live, counted) = {
        let _l = Lock::take(&d)?;
        usage(&lim, &read_claims(&d))
    };
    let names = |it: &mut dyn Iterator<Item = &str>| -> Py {
        let mut v: Vec<String> = it.map(short).collect();
        v.sort();
        Py::from(v)
    };
    let live_keys = live.keys();
    let all: BTreeSet<&str> = run.keys().map(String::as_str).chain(live_keys.iter().copied()).collect();
    let (swap, swap_why) = device_swap(lim.raw("X86SIM_DEVICE_SWAP"));
    let reasons = reasons_for(&lim, "", &counted);
    Ok(dict([
        (
            "limits",
            dict([
                ("max_devices", Py::Int(lim.max_devices as i64)),
                ("count_watches", Py::Bool(lim.count_watches)),
                ("min_free_mb", Py::Int(pyjson::round(lim.min_free_mb, 0) as i64)),
                ("max_load", Py::Float(pyjson::round(lim.max_load, 1))),
                ("total_mem_max", Py::str(&lim.total_mem_max)),
                ("device_swap", Py::Bool(swap)),
                ("device_swap_why", Py::str(swap_why)),
                ("settings", Py::Dict(lim.raw.iter().map(|(k, v)| (k.clone(), Py::str(v))).collect())),
            ]),
        ),
        (
            "usage",
            dict([
                ("devices", Py::Int(counted.len() as i64)),
                ("running", names(&mut run.keys().map(String::as_str))),
                ("starting", names(&mut live_keys.iter().copied().filter(|x| !run.contains_key(*x)))),
                ("watches", names(&mut all.iter().copied().filter(|x| is_watch(x)))),
                ("mem_available_mb", Py::Int(pyjson::round(mem_avail(), 0) as i64)),
                ("load1", Py::Float(pyjson::round(load1(), 2))),
                ("nproc", Py::Int(lim.nproc as i64)),
                ("slice", slice_status()),
            ]),
        ),
        ("can_boot", Py::Bool(reasons.is_empty())),
        ("reasons", Py::from(reasons)),
    ]))
}

/// `x86sim limits status`'s text
pub fn status_text(st: &Py) -> String {
    let (l, u) = (st.get("limits").cloned().unwrap_or_else(Py::dict), st.get("usage").cloned().unwrap_or_else(Py::dict));
    let g = |d: &Py, k: &str| d.get(k).cloned().unwrap_or(Py::Null);
    let strs = |v: Py| -> Vec<String> {
        match v {
            Py::List(a) => a.iter().map(Py::py_str).collect(),
            _ => vec![],
        }
    };
    let starting = strs(g(&u, "starting"));
    let running = strs(g(&u, "running"));
    let or = |v: Py, alt: &str| if v.truthy() { v.py_str() } else { alt.to_string() };
    let mut s = String::new();
    s += &format!(
        "devices    {} running{} / {}{}\n",
        g(&u, "devices").py_str(),
        if starting.is_empty() { String::new() } else { format!(" ({} starting)", starting.join(", ")) },
        or(g(&l, "max_devices"), "no limit"),
        if g(&l, "count_watches").truthy() { "" } else { " (watches not counted)" }
    );
    if !running.is_empty() {
        s += &format!("           {}\n", running.join(", "));
    }
    let mem = g(&u, "mem_available_mb").as_f64().unwrap_or(0.0);
    let floor = g(&l, "min_free_mb").as_f64().unwrap_or(0.0);
    s += &format!("memory     {:.1} GB available / boot needs {}\n", mem / 1024.0, if floor != 0.0 { format!("{:.1} GB", floor / 1024.0) } else { "no floor".into() });
    s += &format!("load       {:.1} / boot needs under {} ({} CPUs)\n", g(&u, "load1").as_f64().unwrap_or(0.0), or(g(&l, "max_load"), "no limit"), g(&u, "nproc").py_str());
    let sl = g(&u, "slice");
    let cur = sl.get("memory_current").filter(|v| v.truthy()).and_then(Py::as_f64).map(|c| format!("{:.1} GB", c / (1u64 << 30) as f64)).unwrap_or_else(|| "-".into());
    s += &format!("all devs   {cur} used / {} (x86sim.slice)\n", or(g(&l, "total_mem_max"), "no cap"));
    s += &format!(
        "swap       devices {} (X86SIM_DEVICE_SWAP {})\n",
        if g(&l, "device_swap").truthy() { "may swap" } else { "do not swap" },
        l.get("device_swap_why").map(Py::py_str).unwrap_or_default()
    );
    let reasons = strs(g(st, "reasons"));
    s += &format!("boot now   {}\n", if g(st, "can_boot").truthy() { "yes".to_string() } else { format!("no: {}", reasons.join("; ")) });
    s
}

/// `export K=V` lines for the per-device limits in the device's launcher.json that the environment does not set
/// (boot-a64.sh evaluates them before it reads the configuration)
pub fn device_env(device: &Path) -> Vec<String> {
    let s = pyjson::load(&device.join("launcher.json")).filter(Py::is_dict).unwrap_or_else(Py::dict);
    let mut out = vec![];
    for (field, var) in DEVICE_KEYS {
        let v = s.get(field).filter(|v| v.truthy()).map(Py::py_str).unwrap_or_default();
        let v = v.trim();
        if !v.is_empty() && std::env::var_os(var).is_none() && v.chars().all(|c| c.is_alphanumeric() || "%.-_".contains(c)) {
            out.push(format!("export {var}={v}"));
        }
    }
    out
}

/// A value that is safe in a sourced sh file and in systemd properties
pub fn valid_value(v: &str) -> bool {
    v.chars().count() <= 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || "%.-_".contains(c))
}

/// ~/.config/x86sim/limits.env (X86SIM_LIMITS_CONFIG overrides, as cli/lib/config.sh)
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("X86SIM_LIMITS_CONFIG").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("x86sim/limits.env")
}

/// KEY -> value ("" removes it) in limits.env, in this order; other lines stay. Err: `x86sim limits set`'s message.
pub fn set_config(changes: &[(String, String)]) -> std::result::Result<PathBuf, String> {
    for (k, v) in changes {
        if !SETTABLE.contains(&k.as_str()) {
            return Err(format!("x86sim limits: {k} is not a limits setting ({})", SETTABLE.join(", ")));
        }
        if !valid_value(v) {
            return Err(format!("x86sim limits: {k}={} is not a size, number or percentage", pyjson::str_repr(v)));
        }
    }
    let p = config_path();
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let mut lines: Vec<String> = old.lines().filter(|l| !changes.iter().any(|(k, _)| l.split('=').next().unwrap_or("").trim() == k)).map(String::from).collect();
    if lines.is_empty() {
        lines.push("# x86Sim host-wide resource limits (docs/LIMITS.md); x86sim.env and the environment override them".into());
    }
    lines.extend(changes.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={v}")));
    let w = || -> std::io::Result<()> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("env.tmp");
        std::fs::write(&tmp, lines.join("\n") + "\n")?;
        std::fs::rename(&tmp, &p)
    };
    w().map_err(|e| format!("x86sim limits: {}: {e}", p.display()))?;
    Ok(p)
}

/// The settings in limits.env (only the GLOBAL names; others are kept as they are on save)
pub fn load_config() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(config_path()).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| GLOBAL.iter().any(|g| g.0 == *k))
        .map(|(k, v)| (k.to_string(), v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()))
        .collect()
}

/// Sets (Some) or removes (None / "") GLOBAL settings in limits.env (the web hub's Settings); other lines stay
pub fn save_config(changes: &BTreeMap<String, Option<String>>) -> Result<()> {
    for (k, v) in changes {
        anyhow::ensure!(GLOBAL.iter().any(|g| g.0 == k), "{k} is not a limits setting");
        if let Some(v) = v {
            anyhow::ensure!(valid_value(v), "{k}: {v:?} is not a size, number or percentage");
        }
    }
    let ch: Vec<(String, String)> = changes.iter().map(|(k, v)| (k.clone(), v.clone().unwrap_or_default())).collect();
    set_config(&ch).map_err(anyhow::Error::msg)?;
    Ok(())
}

/// A device's own caps in its launcher.json (field -> value, "" = the host-wide default), changed by `changes`;
/// returns them all (field order). Err: `x86sim limits device`'s message.
pub fn device_settings(device: &Path, changes: &[(String, String)]) -> std::result::Result<Vec<(String, Py)>, String> {
    let p = device.join("launcher.json");
    let mut s = pyjson::load(&p).filter(Py::is_dict).unwrap_or_else(Py::dict);
    let fields: Vec<&str> = DEVICE_KEYS.iter().map(|f| f.0).collect();
    for (k, v) in changes {
        if !fields.contains(&k.as_str()) {
            return Err(format!("x86sim limits device: {k} is not a device limit ({})", fields.join(", ")));
        }
        if !valid_value(v) {
            return Err(format!("x86sim limits device: {k}={} is not a size, number or percentage", pyjson::str_repr(v)));
        }
        s.set(k, Py::str(v));
    }
    if !changes.is_empty() {
        if !device.is_dir() {
            return Err(format!("x86sim limits device: no device {}", device.display()));
        }
        pyjson::dump_atomic(&p, &s, Some(2), ".tmp").map_err(|e| format!("x86sim limits device: {}: {e}", p.display()))?;
    }
    Ok(fields.iter().map(|f| (f.to_string(), s.get(f).cloned().unwrap_or_else(|| Py::str("")))).collect())
}

/// A device dir, folder name (device-a64-x) or name (x) -> its real path
pub fn device_of(arg: &str) -> PathBuf {
    let p = if arg.contains('/') {
        PathBuf::from(arg)
    } else {
        repo_root().join("var").join(if arg.starts_with("device-a64") { arg.to_string() } else { format!("device-a64-{arg}") })
    };
    realpath(&p)
}

// ---- for the launcher, hub, MCP and pool ----

fn verdict(ok: bool, why: Vec<String>) -> Result<()> {
    anyhow::ensure!(ok, "host limit reached: {}", why.join("; "));
    Ok(())
}

/// Claims a slot for `device` to boot (owned by this process for CLAIM_TTL_S), waiting up to `wait_s` for room.
/// Err at a limit: "host limit reached: <reasons>".
pub fn gate(device: &Path, wait_s: u64) -> Result<()> {
    let d = realpath(device).display().to_string();
    let (ok, why) = gate_wait(&d, std::process::id() as i64, (CLAIM_TTL_S + wait_s) as f64, wait_s as f64, true, None)?;
    verdict(ok, why)
}

/// Would `device` (None: any device) be let through now? Claims nothing. Err with the reasons when not.
pub fn check(device: Option<&Path>) -> Result<()> {
    let d = device.map(|d| realpath(d).display().to_string()).unwrap_or_default();
    let (ok, why) = gate_wait(&d, 0, 0.0, 0.0, false, None)?;
    verdict(ok, why)
}

/// The limits and what is in use (`x86sim limits status --json`)
pub fn status() -> Result<Value> {
    Ok(status_py()?.to_value())
}

/// (free memory a boot needs in MB, devices that may still start: None = no device limit) from `status`
pub fn headroom(st: &Value) -> (f64, Option<usize>) {
    let l = &st["limits"];
    let floor = l["min_free_mb"].as_f64().unwrap_or(0.0);
    let max = l["max_devices"].as_u64().unwrap_or(0) as usize;
    let used = st["usage"]["devices"].as_u64().unwrap_or(0) as usize;
    (floor, (max > 0).then(|| max.saturating_sub(used)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert!(valid_value("5G") && valid_value("400%") && valid_value("2x") && valid_value("1.5x") && valid_value(""));
        assert!(!valid_value("5G; rm -rf /") && !valid_value("$(id)") && !valid_value("a b"));
    }

    #[test]
    fn sizes_and_loads() {
        assert_eq!(size_mb("5G"), Some(5120.0));
        assert_eq!(size_mb("512M"), Some(512.0));
        assert_eq!(size_mb("512mb"), Some(512.0));
        assert_eq!(size_mb("2048"), Some(2048.0));
        assert_eq!(size_mb(""), Some(0.0));
        assert_eq!(size_mb("0"), Some(0.0));
        assert_eq!(size_mb("lots"), None);
        assert_eq!(load_max("2x", 16), Some(32.0));
        assert_eq!(load_max("1.5x", 8), Some(12.0));
        assert_eq!(load_max("24", 16), Some(24.0));
        assert_eq!(load_max("0", 16), Some(0.0));
        assert_eq!(load_max("high", 16), None);
    }

    #[test]
    fn limits_parse() {
        let mut c = HashMap::new();
        c.insert("X86SIM_MAX_DEVICES".to_string(), "junk".to_string());
        c.insert("X86SIM_COUNT_WATCHES".to_string(), "off".to_string());
        c.insert("X86SIM_MIN_FREE_MEM".to_string(), "lots".to_string());
        let l = limits_from(&c);
        assert_eq!((l.max_devices, l.count_watches, l.min_free_mb), (0, false, 0.0));
        assert_eq!(l.raw("X86SIM_MAX_LOAD"), "2x");
        assert_eq!(l.raw.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), GLOBAL_KEYS);
    }

    #[test]
    fn claims() {
        let me = std::process::id() as i64;
        let start = proc_start(me).unwrap();
        let c = |ttl: Py, t: f64| dict([("pid", Py::Int(me)), ("start", Py::Int(start)), ("t", Py::Float(t)), ("ttl", ttl)]);
        assert!(claim_valid(&c(Py::Int(0), 0.0), now()));
        assert!(claim_valid(&c(Py::Float(30.0), now() - 10.0), now()));
        assert!(!claim_valid(&c(Py::Float(30.0), now() - 40.0), now()));
        let other = dict([("pid", Py::Int(me)), ("start", Py::Int(start + 1)), ("t", Py::Float(0.0)), ("ttl", Py::Int(0))]);
        assert!(!claim_valid(&other, now()), "a reused pid is not the owner");
    }

    #[test]
    fn scan_counts_phones_only() {
        let base = std::env::temp_dir().join(format!("x86sim-limits-proc-{}", std::process::id()));
        let p = |pid: u32, ppid: u32, comm: &str, env: &str| {
            let d = base.join(pid.to_string());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
            std::fs::write(d.join("stat"), format!("{pid} ({comm}) S {ppid} 0 0\n")).unwrap();
            std::fs::write(d.join("environ"), env).unwrap();
        };
        // a phone: darlingserver -> launchd -> launchd_sim
        p(10, 1, "darlingserver", "X86SIM_DEVICE=/v/device-a64-phone\0");
        p(11, 10, "launchd", "");
        p(12, 11, "launchd_sim", "");
        // a private prefix started from a device's shell: names the device, hosts no launchd_sim
        p(20, 1, "darlingserver", "X86SIM_DEVICE=/v/device-a64\0");
        p(21, 20, "launchd", "");
        p(22, 21, "shellspawn", "");
        // an AOT builder prefix: names no device
        p(30, 1, "darlingserver", "");
        p(31, 30, "launchd_sim", "");
        let r = running_devices_in(&base);
        assert_eq!(r.into_iter().collect::<Vec<_>>(), vec![("/v/device-a64-phone".to_string(), 10)]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn config_roundtrip() {
        let dir = PathBuf::from(std::env::var("HOME").unwrap()).join("scratch").join(format!("x86sim-limits-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("limits.env");
        std::fs::write(&p, "# mine\nX86SIM_MAX_DEVICES=2\nOTHER=1\n").unwrap();
        // SAFETY: this test alone sets this variable
        unsafe { std::env::set_var("X86SIM_LIMITS_CONFIG", &p) };
        assert_eq!(load_config().get("X86SIM_MAX_DEVICES").map(String::as_str), Some("2"));
        let mut c = BTreeMap::new();
        c.insert("X86SIM_MAX_DEVICES".to_string(), Some("3".to_string()));
        c.insert("X86SIM_MIN_FREE_MEM".to_string(), Some("5G".to_string()));
        save_config(&c).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("# mine") && text.contains("OTHER=1") && text.contains("X86SIM_MAX_DEVICES=3") && !text.contains("X86SIM_MAX_DEVICES=2"));
        c.clear();
        c.insert("X86SIM_MIN_FREE_MEM".to_string(), None);
        save_config(&c).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("MIN_FREE"));
        c.insert("X86SIM_MAX_LOAD".to_string(), Some("1; id".to_string()));
        assert!(save_config(&c).is_err());
        c.clear();
        c.insert("PATH".to_string(), Some("x".to_string()));
        assert!(save_config(&c).is_err());
        assert!(set_config(&[("X86SIM_IO_IOPS".into(), "300".into())]).is_ok(), "the CLI also sets the per-device defaults");
        assert!(set_config(&[("X86SIM_MAX_LOAD".into(), "1; id".into())]).unwrap_err().contains("'1; id'"));
        unsafe { std::env::remove_var("X86SIM_LIMITS_CONFIG") };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
