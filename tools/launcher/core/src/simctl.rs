//! simctl's developer commands for an x86Sim device (`x86sim-ctl simctl`, `x86sim launch|terminate|get_app_container|
//! listapps|push|location|privacy|addmedia|log|io|pidof|spawn|appinfo|install_app_data|icloud_sync`), and the library
//! the MCP server, apps.rs, appstate.rs and record.rs call for them. It was cli/libexec/simctl.py; the arguments,
//! output, exit statuses and files written are the same.
//!
//! Requests go to host/openurl (the com.x86sim.openurl job inside the device, which does what CoreSimulatorBridge does
//! in a Mac's device) as one line "req <id> <json>" in <data>/tmp/x86sim-openurl; the answer is the log line
//! "result <id> <json>" in <data>/var/log/x86sim-openurl.log.
//!
//! Errors are `Fail`: the message simctl.py printed on stderr and its exit status (simctl's own for the commands that
//! answer as Apple's simctl does: "An error was encountered processing the command (domain=..., code=...)").
use crate::instance::Instance;
use crate::rwi::Pl;
use serde_json::{json, Map, Value};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Linux's / as seen inside Darling (cli/lib/config.sh X86SIM_DVIEW)
pub const DVIEW: &str = "/Volumes/SystemRoot";

// ---------------------------------------------------------------------------------------------------------------------
// Errors

/// A command's failure: what it prints on stderr, and its exit status
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub msg: String,
    pub code: i32,
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for Fail {}

pub type Res<T> = Result<T, Fail>;

pub fn fail<T>(msg: impl Into<String>, code: i32) -> Res<T> {
    Err(Fail { msg: msg.into(), code })
}

/// An error as simctl prints it (stderr) and its exit status: "An error was encountered processing the command
/// (domain=D, code=C):", the message lines, then "Underlying error (domain=, code=):" and its lines tab-indented.
/// simctl exits with the code, a CoreSimulator SimError's (40x) less 256 (405 -> 149).
pub fn sim_error(domain: &str, code: i64, lines: &[&str], underlying: Option<(&str, i64, &[&str])>) -> Fail {
    let mut out = vec![format!("An error was encountered processing the command (domain={domain}, code={code}):")];
    out.extend(lines.iter().map(|l| l.to_string()));
    if let Some((d, c, ls)) = underlying {
        out.push(format!("Underlying error (domain={d}, code={c}):"));
        out.extend(ls.iter().map(|l| format!("\t{l}")));
    }
    Fail { msg: out.join("\n"), code: (if code > 255 { code - 256 } else { code }) as i32 }
}

// ---------------------------------------------------------------------------------------------------------------------
// The device

/// A device's folder (var/device-a64[-<name>]): its data/, sim.env
#[derive(Debug, Clone)]
pub struct Dev {
    pub dir: PathBuf,
}

impl Dev {
    pub fn new(dir: impl Into<PathBuf>) -> Dev {
        Dev { dir: dir.into() }
    }

    pub fn of(inst: &Instance) -> Dev {
        Dev { dir: inst.dir.clone() }
    }

    /// The configured device, as cli/lib/config.sh chooses it: $X86SIM_DEVICE (cli/x86sim sets it to the <device>
    /// named), else the config files' (x86sim.env, limits.env), else <root>/var/device-a64
    pub fn configured() -> Dev {
        if let Some(d) = std::env::var_os("X86SIM_DEVICE").filter(|d| !d.is_empty()) {
            return Dev::new(d);
        }
        let root = crate::aot::repo_root();
        let out = std::process::Command::new("sh")
            .args(["-c", ". \"$1\" >/dev/null 2>&1; printf %s \"$X86SIM_DEVICE\"", "sh"])
            .arg(root.join("cli/lib/config.sh"))
            .env("X86SIM_ROOT", &root)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        match out {
            Ok(o) if o.status.success() && !o.stdout.is_empty() => Dev::new(String::from_utf8_lossy(&o.stdout).into_owned()),
            _ => Dev::new(root.join("var/device-a64")),
        }
    }

    pub fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    pub fn log(&self) -> PathBuf {
        self.data().join("var/log/x86sim-openurl.log")
    }

    /// A value of the device's sim.env (KEY=value lines), None without the file or the key
    pub fn sim_env(&self, key: &str) -> Option<String> {
        let t = std::fs::read(self.dir.join("sim.env")).ok()?;
        let t = String::from_utf8_lossy(&t);
        let pre = format!("{key}=");
        t.lines().filter_map(|l| l.strip_prefix(&pre)).next().map(String::from)
    }

    /// Its launchd_sim is alive (devctl.py running(), as the launcher's Monitor finds it)
    pub fn running(&self) -> bool {
        let real = std::fs::canonicalize(&self.dir).unwrap_or_else(|_| self.dir.clone());
        let m1 = format!("{DVIEW}{}/data/var/run/launchd_bootstrap.plist", real.display());
        let m2 = format!("{DVIEW}{}/data/var/run/launchd_bootstrap.plist", self.dir.display());
        proc_pids().into_iter().any(|p| {
            read_lossy(&format!("/proc/{p}/comm")).trim() == "launchd_sim" && {
                let cl = read_lossy(&format!("/proc/{p}/cmdline"));
                cl.contains(&m1) || cl.contains(&m2)
            }
        })
    }
}

fn read_lossy(p: &str) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

fn proc_pids() -> Vec<u32> {
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()
}

/// The last NSpid of a /proc/<pid>/status: the pid inside the innermost pid namespace (Darling's)
fn nspid(status: &str) -> Option<u32> {
    status.lines().find_map(|l| l.strip_prefix("NSpid:")).and_then(|v| v.split_whitespace().last()).and_then(|v| v.parse().ok())
}

/// Lowercase hex from /dev/urandom, `n` digits (uuid4().hex[:n])
pub fn rand_hex(n: usize) -> String {
    let mut b = vec![0u8; n.div_ceil(2)];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    let mut s: String = b.iter().map(|x| format!("{x:02x}")).collect();
    s.truncate(n);
    s
}

/// A path inside Darling (/Volumes/SystemRoot/<linux path>) as the Linux path
pub fn dview_to_linux(p: &str) -> String {
    crate::appstate::linux_path(p)
}

/// The x86sim-ctl binary: next to the running one (the launcher's binaries are built together), else the checkout's
pub fn ctl_bin() -> PathBuf {
    if let Some(p) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("x86sim-ctl"))).filter(|p| p.is_file()) {
        return p;
    }
    crate::aot::repo_root().join("tools/launcher/target/release/x86sim-ctl")
}

// ---------------------------------------------------------------------------------------------------------------------
// host/openurl requests

/// One request to host/openurl in the device whose data dir is `data`: `req` (with its "cmd") as a line
/// "req <id> <json>" in <data>/tmp/x86sim-openurl, the answer the line "result <id> <json>" in its log. None: no
/// answer within `timeout`.
pub fn helper(data: &Path, req: &Value, timeout: Duration) -> std::io::Result<Option<Value>> {
    let q = data.join("tmp/x86sim-openurl");
    let log = data.join("var/log/x86sim-openurl.log");
    let rid = rand_hex(12);
    let start = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    // the helper takes the file whole and removes it; wait while an earlier request is still queued. Two commands at
    // once (pidof while another x86sim command runs) both saw no file and the second rename replaced the first request
    // (lost: "no answer in 60 s"): a staging file of our own, and the wait + rename under a lock between our clients
    let mut qs = q.clone().into_os_string();
    qs.push(format!(".new.{}.{rid}", std::process::id()));
    let staging = PathBuf::from(qs);
    std::fs::write(&staging, format!("req {rid} {req}\n"))?;
    let mut ls = q.clone().into_os_string();
    ls.push(".lock");
    let lock = std::fs::OpenOptions::new().create(true).append(true).open(PathBuf::from(ls))?;
    use std::os::fd::AsRawFd;
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
    for _ in 0..100 {
        if !q.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let r = std::fs::rename(&staging, &q);
    drop(lock);
    r?;
    let key = format!("result {rid} ");
    let end = Instant::now() + timeout;
    // most answers come within tens of ms: poll fast first, then back off to 0.2 s
    let mut d = 0.01f64;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_secs_f64(d));
        d = (d * 1.5).min(0.2);
        let Ok(mut f) = std::fs::File::open(&log) else { continue };
        let _ = f.seek(SeekFrom::Start(start));
        let mut b = vec![];
        let _ = f.read_to_end(&mut b);
        let s = String::from_utf8_lossy(&b);
        if let Some(l) = s.split_inclusive('\n').find(|l| l.starts_with(&key)) {
            // a line read while the helper was still writing it does not parse: read it again
            if let Ok(v) = serde_json::from_str::<Value>(&l[key.len()..]) {
                return Ok(Some(v));
            }
        }
    }
    Ok(None)
}

/// Sends one request to the device's host/openurl and returns its answer (a JSON object)
pub fn request(dev: &Dev, cmd: &str, kw: Value, timeout: u64) -> Res<Value> {
    let mut m = match kw {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    m.insert("cmd".into(), json!(cmd));
    match helper(&dev.data(), &Value::Object(m), Duration::from_secs(timeout)) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => fail(format!("x86sim {cmd}: no answer in {timeout} s (is the device booted? see {})", dev.log().display()), 1),
        Err(e) => fail(format!("x86sim {cmd}: {e}"), 1),
    }
}

/// An answer that is not ok: "x86sim <what>: <its error>"
pub fn check(r: Value, what: &str) -> Res<Value> {
    if !truthy(&r["ok"]) {
        let e = r.get("error").map(py_str).unwrap_or_else(|| py_repr(&r));
        return fail(format!("x86sim {what}: {e}"), 1);
    }
    Ok(r)
}

/// An answer of Apple's CoreSimulatorBridge (host/openurl bridge.m): its error as simctl prints it ("Simulator device
/// failed to <verb> <bid>.", the failure reason, the Bridge's error underneath) with simctl's exit status
pub fn check_bridge(r: Value, verb: &str, bid: Option<&str>) -> Res<Value> {
    let e = if truthy(&r["ok"]) { None } else { r.get("nserror").filter(|e| truthy(e)).cloned() };
    let Some(e) = e else { return check(r, verb) };
    let dom = e.get("error_domain").map(py_str).unwrap_or_else(|| "?".into());
    let code = match e.get("error_code") {
        None => 1,
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(1),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(1),
        Some(Value::Bool(b)) => *b as i64,
        Some(_) => 1,
    };
    let desc = e.get("description").map(py_str).unwrap_or_default();
    let reason = e["userInfo"]["NSLocalizedFailureReason"].as_str().filter(|s| !s.is_empty());
    let more: Vec<&str> = reason.into_iter().collect();
    let first = match bid {
        Some(b) => format!("Simulator device failed to {verb} {b}."),
        None => "Simulator device failed to complete the requested operation.".into(),
    };
    let mut lines = vec![first.as_str()];
    lines.extend(&more);
    let mut under = vec![desc.as_str()];
    under.extend(&more);
    Err(sim_error(&dom, code, &lines, Some((&dom, code, &under))))
}

/// Python truthiness of a JSON value
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// str() of a JSON value as Python shows it
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        _ => py_repr(v),
    }
}

/// repr() of a JSON value as Python shows it (dicts in their order, 'single' quoted strings)
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(f)) => py_float(f),
            _ => n.to_string(),
        },
        Value::String(s) => py_repr_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}: {}", py_repr_str(k), py_repr(v))).collect::<Vec<_>>().join(", ")),
    }
}

/// repr() of a str: single quotes unless it has a ' and no "
pub fn py_repr_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut o = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            '\r' => o += "\\r",
            '\t' => o += "\\t",
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o += &format!("\\x{:02x}", c as u32),
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

/// repr() of a float: the shortest round trip, ".0" on whole numbers, exponent from 1e16 / below 1e-4
pub fn py_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    let a = f.abs();
    if a == 0.0 || (1e-4..1e16).contains(&a) {
        let s = format!("{f}");
        return if s.contains('.') { s } else { format!("{s}.0") };
    }
    let s = format!("{f:e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let (sign, digits) = match e.strip_prefix('-') {
        Some(d) => ('-', d),
        None => ('+', e),
    };
    format!("{m}e{sign}{digits:0>2}")
}

/// json.dumps(v, indent=2, sort_keys=True) as Python writes it (non-ASCII as \uXXXX)
pub fn py_json(v: &Value, indent: usize) -> String {
    fn esc(s: &str) -> String {
        let mut o = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => o += "\\\"",
                '\\' => o += "\\\\",
                '\n' => o += "\\n",
                '\r' => o += "\\r",
                '\t' => o += "\\t",
                '\u{8}' => o += "\\b",
                '\u{c}' => o += "\\f",
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                    let mut b = [0u16; 2];
                    for u in c.encode_utf16(&mut b) {
                        o += &format!("\\u{u:04x}");
                    }
                }
                c => o.push(c),
            }
        }
        o.push('"');
        o
    }
    fn go(v: &Value, level: usize, ind: usize, out: &mut String) {
        let pad = |l: usize| " ".repeat(l * ind);
        match v {
            Value::Object(m) if !m.is_empty() => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                out.push_str("{\n");
                for (i, k) in keys.iter().enumerate() {
                    out.push_str(&pad(level + 1));
                    out.push_str(&esc(k));
                    out.push_str(": ");
                    go(&m[*k], level + 1, ind, out);
                    out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(level));
                out.push('}');
            }
            Value::Array(a) if !a.is_empty() => {
                out.push_str("[\n");
                for (i, x) in a.iter().enumerate() {
                    out.push_str(&pad(level + 1));
                    go(x, level + 1, ind, out);
                    out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(level));
                out.push(']');
            }
            Value::Object(_) => out.push_str("{}"),
            Value::Array(_) => out.push_str("[]"),
            Value::String(s) => out.push_str(&esc(s)),
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => match n.as_f64().filter(|_| n.is_f64()) {
                Some(f) if f.is_nan() => out.push_str("NaN"),
                Some(f) if f.is_infinite() => out.push_str(if f > 0.0 { "Infinity" } else { "-Infinity" }),
                Some(f) => out.push_str(&py_float(f)),
                None => out.push_str(&n.to_string()),
            },
        }
    }
    let mut out = String::new();
    go(v, 0, indent, &mut out);
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// Apps

/// The installed app's record (Path, CFBundleExecutable, DataContainer, GroupContainers ...)
pub fn app_info(dev: &Dev, bid: &str) -> Res<Value> {
    let r = check(request(dev, "container", json!({"bundle": bid}), 60)?, "get_app_container")?;
    match r.get("app") {
        Some(a) => Ok(a.clone()),
        None => fail(format!("x86sim get_app_container: no app in the answer: {}", py_repr(&r)), 1),
    }
}

/// Environment for an app whose os_log goes to <data>/var/log/oslog.<executable>.<pid>.log: libsimshim's built-in
/// os_log formatter (host/simshim/diag/oslogdiag.m) turns on for X86SIM_OSLOG, without logd or diagnosticd
pub fn oslog_env(dev: &Dev) -> Vec<(String, String)> {
    vec![("X86SIM_OSLOG".into(), "all".into()), ("X86SIM_OSLOG_DIR".into(), format!("{DVIEW}{}", dev.data().join("var/log").display()))]
}

/// simctl: SIMCTL_CHILD_NAME=value in our environment -> NAME=value for the app / program, unless given already
pub fn simctl_child_env(env: &mut Map<String, Value>) {
    for (k, v) in std::env::vars_os() {
        let (Some(k), Some(v)) = (k.to_str(), v.to_str()) else { continue };
        if let Some(n) = k.strip_prefix("SIMCTL_CHILD_") {
            env.entry(n.to_string()).or_insert_with(|| json!(v));
        }
    }
}

/// Is a process with this pid inside Darling's pid namespace alive (any /proc entry whose NSpid ends with it)
pub fn app_running(pid: i64) -> bool {
    proc_pids().into_iter().any(|d| nspid(&read_lossy(&format!("/proc/{d}/status"))).is_some_and(|p| p as i64 == pid))
}

/// Darwin pid (the pid inside Darling's pid namespace) of the running app, from /proc (executable path), or None.
/// The app's process has other command lines on its way up, all one pid: launchd_sim's fork, then per exec an empty
/// one, "xpcproxy_sim UIKitApplication:<bid>[..]", "mldr!..arm64host <app path>" and last the app's own. The
/// xpcproxy_sim and arm64host stages count too, and a scan that finds nothing is repeated twice (0.25 s apart: an exec
/// in progress). `wait`: keep looking that long.
pub fn pidof(dev: &Dev, bid: &str, wait: f64) -> Res<Option<u32>> {
    let app = app_info(dev, bid)?;
    let exe = format!("/{}", app["CFBundleExecutable"].as_str().unwrap_or(""));
    let path = dview_to_linux(app["Path"].as_str().unwrap_or(""));
    let label = format!(":{bid}[");
    let is_app = |argv: &[String]| {
        if argv[0].ends_with(&exe) && argv[0].contains(&path) {
            return true;
        }
        if argv.len() < 2 {
            return false;
        }
        if argv[0].ends_with("/arm64host") && argv[1].ends_with(&exe) && argv[1].contains(&path) {
            return true;
        }
        argv.iter().take(2).any(|a| a.ends_with("xpcproxy_sim")) && argv.iter().skip(1).take(2).any(|a| a.contains(&label))
    };
    let end = Instant::now() + Duration::from_secs_f64(wait.max(0.0));
    let mut tries = 0;
    loop {
        for d in proc_pids() {
            let Ok(mut f) = std::fs::File::open(format!("/proc/{d}/cmdline")) else { continue };
            let mut b = vec![];
            if (&mut f).take(8192).read_to_end(&mut b).is_err() {
                continue;
            }
            let argv: Vec<String> = b.splitn(4, |c| *c == 0).take(3).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
            if is_app(&argv) {
                if let Ok(st) = std::fs::read_to_string(format!("/proc/{d}/status")) {
                    if let Some(p) = nspid(&st) {
                        return Ok(Some(p));
                    }
                }
            }
        }
        tries += 1;
        if tries >= 3 && Instant::now() >= end {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(if tries < 3 { 250 } else { 500 }));
    }
}

/// simctl launch's request
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub bundle: String,
    pub args: Vec<String>,
    pub env: Map<String, Value>,
    /// the app's stdout / stderr: a path in the device's data dir, or a device path
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub wait_for_debugger: bool,
    pub terminate: bool,
}

/// Opens an app (simctl launch) and answers its pid. A launch answered without a process looks for one a little
/// longer; none: an error.
pub fn launch(dev: &Dev, l: &Launch) -> Res<i64> {
    let mut kw = json!({"args": l.args, "env": l.env, "bundle": l.bundle});
    if let Some(s) = &l.stdout {
        kw["stdout"] = json!(s);
    }
    if let Some(s) = &l.stderr {
        kw["stderr"] = json!(s);
    }
    if l.wait_for_debugger {
        kw["waitForDebugger"] = json!(true);
    }
    if l.terminate {
        kw["terminate"] = json!(true);
    }
    let r = check_bridge(request(dev, "launch", kw, 50)?, "launch", Some(&l.bundle))?;
    let pid_of = |v: &Value| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64));
    let mut pid = pid_of(&r["pid"]);
    if truthy(&r["waiting"]) {
        pid = Some(pidof(dev, &l.bundle, 20.0)?.map(|p| p as i64).unwrap_or(-1));
    }
    if pid.is_none_or(|p| p <= 0) {
        // FrontBoard answered without a process: look for one a little longer, else this launch failed
        let p = pidof(dev, &l.bundle, 5.0)?.map(|p| p as i64).unwrap_or(-1);
        if p <= 0 {
            let b = &l.bundle;
            return fail(format!("x86sim launch: {b}: no process started (pid -1); see x86sim app-state {b} / x86sim logs {b}"), 1);
        }
        pid = Some(p);
    }
    Ok(pid.unwrap_or(-1))
}

/// Stops a running app (simctl terminate)
pub fn terminate(dev: &Dev, bid: &str) -> Res<()> {
    check_bridge(request(dev, "terminate", json!({"bundle": bid}), 60)?, "terminate", Some(bid)).map(|_| ())
}

/// get_app_container's lines: app, data, groups (id <tab> path each) or one group's
pub fn container(dev: &Dev, bid: &str, kind: &str) -> Res<Vec<String>> {
    let info = app_info(dev, bid)?;
    let s = |v: &Value| dview_to_linux(&py_str(v));
    Ok(match kind {
        "app" => vec![s(&info["Path"])],
        "data" => match info.get("DataContainer") {
            Some(d) => vec![s(d)],
            None => return fail(format!("x86sim get_app_container: {bid} has no data container"), 1),
        },
        "groups" => {
            let mut g: Vec<(&String, &Value)> = info["GroupContainers"].as_object().map(|m| m.iter().collect()).unwrap_or_default();
            g.sort_by(|a, b| a.0.cmp(b.0));
            g.into_iter().map(|(k, p)| format!("{k}\t{}", s(p))).collect()
        }
        g => match info["GroupContainers"].get(g).filter(|p| truthy(p)) {
            Some(p) => vec![s(p)],
            None => return fail(format!("x86sim get_app_container: no group container {g} for {bid}"), 1),
        },
    })
}

/// Installed apps (simctl listapps): bundle id -> its record
pub fn listapps(dev: &Dev) -> Res<Map<String, Value>> {
    let r = check(request(dev, "listapps", json!({}), 60)?, "listapps")?;
    match r.get("apps") {
        Some(Value::Object(m)) => Ok(m.clone()),
        _ => fail(format!("x86sim listapps: no apps in the answer: {}", py_repr(&r)), 1),
    }
}

/// listapps's table: bundle id, type, display name, by bundle id
pub fn listapps_text(apps: &Map<String, Value>) -> String {
    let mut keys: Vec<&String> = apps.keys().collect();
    keys.sort();
    let mut out = String::new();
    for b in keys {
        let i = &apps[b];
        let f = |k: &str| i.get(k).map(py_str).unwrap_or_default();
        out += &format!("{} {} {}\n", pad(b, 50), pad(&f("ApplicationType"), 8), f("CFBundleDisplayName"));
    }
    out
}

/// "%-Ns": padded with spaces to N characters
fn pad(s: &str, n: usize) -> String {
    format!("{s}{}", " ".repeat(n.saturating_sub(s.chars().count())))
}

/// A simulated remote notification (simctl push): the bundle id, else the payload's "Simulator Target Bundle"; the
/// payload must have an "aps" dictionary. Answers "Notification sent to '<bid>'".
pub fn push(dev: &Dev, bid: Option<&str>, payload: &Value) -> Res<String> {
    let bid = match bid.filter(|b| !b.is_empty()) {
        Some(b) => b.to_string(),
        None => match payload.get("Simulator Target Bundle").filter(|v| truthy(v)) {
            Some(v) => py_str(v),
            None => return fail("x86sim push: no bundle id (argument or \"Simulator Target Bundle\" in the payload)", 2),
        },
    };
    if !payload["aps"].is_object() {
        return fail("x86sim push: the payload has no \"aps\" dictionary", 2);
    }
    check_bridge(request(dev, "push", json!({"bundle": bid, "payload": payload}), 60)?, "push", None)?;
    Ok(format!("Notification sent to '{bid}'"))
}

/// simctl location
#[derive(Debug, Clone, PartialEq)]
pub enum Location {
    Clear,
    Set(f64, f64),
    /// a built-in scenario by its listed (localized) name
    Scenario(String),
    /// waypoints, interpolated by locationd: speed (m/s), distance (m) or interval (s)
    Route { points: Vec<[f64; 2]>, opts: Vec<(String, f64)> },
}

pub const LOCATION_USAGE: &str = "usage: x86sim location set <lat>,<lon> | clear | list | run <scenario> |\n       location start|run [--speed=<m/s>] [--distance=<m>|--interval=<s>] <lat>,<lon> <lat>,<lon>... ('-': stdin)";

/// The built-in scenarios' names (localized, as simctl location list shows them) and their ids
pub fn location_scenarios(dev: &Dev) -> Res<Vec<(String, String)>> {
    let r = check(request(dev, "location", json!({"list": true}), 60)?, "location")?;
    Ok(r["scenarios"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|d| {
                    let name = d["name"].as_str().map(String::from).or_else(|| d.get("name").map(py_str)).unwrap_or_else(|| "None".into());
                    let shown = d.get("localizedName").filter(|v| truthy(v)).map(py_str).unwrap_or_else(|| name.clone());
                    (shown, name)
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Sets / clears / moves the simulated location
pub fn location(dev: &Dev, l: &Location) -> Res<()> {
    let kw = match l {
        Location::Clear => json!({"clear": true}),
        Location::Set(lat, lon) => json!({"lat": lat, "lon": lon}),
        Location::Scenario(n) => match location_scenarios(dev)?.into_iter().find(|s| &s.0 == n) {
            Some((_, id)) => json!({"scenario": id}),
            None => return fail(format!("Could not find scenario '{n}'"), 1),
        },
        Location::Route { points, opts } => {
            let mut kw = json!({"points": points});
            for (k, v) in opts {
                kw[k] = json!(v);
            }
            kw
        }
    };
    check(request(dev, "location", kw, 60)?, "location").map(|_| ())
}

/// A "<lat>,<lon>" pair (float() each, spaces around them allowed)
pub fn latlon(s: &str) -> Res<[f64; 2]> {
    let p: Vec<&str> = s.trim().split(',').collect();
    let f = |x: &str| py_float_parse(x);
    match (p.len(), p.first().and_then(|x| f(x)), p.get(1).and_then(|x| f(x))) {
        (2, Some(a), Some(b)) => Ok([a, b]),
        _ => fail(format!("x86sim location: not a <lat>,<lon> pair: {}", py_repr_str(s)), 2),
    }
}

/// float() of a string: spaces around it, "_" between digits, inf / nan in any case
pub fn py_float_parse(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t.starts_with('_') || t.ends_with('_') || t.contains("__") {
        return None;
    }
    let t = t.replace('_', "");
    let l = t.to_ascii_lowercase();
    match l.trim_start_matches(['+', '-']) {
        "inf" | "infinity" | "nan" => return l.replace("infinity", "inf").parse().ok(),
        _ => {}
    }
    if l.contains("inf") || l.contains("nan") {
        return None;
    }
    t.parse().ok()
}

/// simctl privacy's services
pub const PRIVACY_SERVICES: &[&str] =
    &["all", "location", "location-always", "calendar", "contacts", "contacts-limited", "photos", "photos-add", "media-library", "microphone", "motion", "reminders", "siri", "camera", "homekit"];

/// grant / revoke / reset a service for an app (reset: every app without a bundle id)
pub fn privacy(dev: &Dev, action: &str, service: &str, bid: Option<&str>) -> Res<()> {
    let mut q = json!({"action": action, "service": service});
    if let Some(b) = bid {
        q["bundle"] = json!(b);
    }
    check(request(dev, "privacy", q, 60)?, "privacy").map(|_| ())
}

/// Images and videos into the Photos library: copied into the device's tmp, added there. Answers how many.
pub fn addmedia(dev: &Dev, files: &[String]) -> Res<i64> {
    let d = dev.data().join("tmp/x86sim-media");
    let _ = std::fs::create_dir_all(&d);
    let mut rel = vec![];
    for p in files {
        if !Path::new(p).is_file() {
            return fail(format!("x86sim addmedia: {p}: no such file"), 1);
        }
        let base = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let n = format!("{}-{base}", rand_hex(6));
        if let Err(e) = std::fs::copy(p, d.join(&n)) {
            return fail(format!("x86sim addmedia: {p}: {e}"), 1);
        }
        rel.push(format!("tmp/x86sim-media/{n}"));
    }
    let r = check(request(dev, "addmedia", json!({"paths": rel}), 120)?, "addmedia")?;
    Ok(r["added"].as_f64().map(|f| f as i64).unwrap_or(0))
}

/// (Re)launches an app with its os_log to a file (log stream --app): the launch's answer
pub fn relaunch_with_oslog(dev: &Dev, bid: &str) -> Res<Value> {
    let env: Map<String, Value> = oslog_env(dev).into_iter().map(|(k, v)| (k, json!(v))).collect();
    check(request(dev, "launch", json!({"bundle": bid, "env": env, "terminate": true}), 50)?, "launch")
}

/// str.splitlines(): lines split at \n, \r, \r\n, \v, \f, \x1c-\x1e, \x85, \u2028, \u2029
pub fn py_splitlines(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&s[start..i]);
            let mut next = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(j, '\n')) = it.peek() {
                    it.next();
                    next = j + 1;
                }
            }
            start = next;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Follows the os_log files the diag shim writes (data/var/log/oslog.<prog>.<pid>.log: --oslog launches, boots with
/// data/oslog.filter): the ones written from now on (and from 2 s before), `proc`'s only when given; each line as
/// "<prog>.<pid>  <line>" to `out`, lines without `matching` left out. Until `stop()`.
pub fn log_stream(dev: &Dev, proc_: Option<&str>, matching: Option<&str>, out: &mut dyn FnMut(&str), stop: &dyn Fn() -> bool) {
    let d = dev.data().join("var/log");
    let t0 = std::time::SystemTime::now() - Duration::from_secs(2);
    let mut pos: std::collections::HashMap<PathBuf, u64> = Default::default();
    let want = proc_.map(|p| format!("oslog.{p}."));
    while !stop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.starts_with("oslog.") || want.as_ref().is_some_and(|w| !n.starts_with(w.as_str())) {
                continue;
            }
            let p = e.path();
            if !pos.contains_key(&p) {
                let Ok(m) = std::fs::metadata(&p) else { continue };
                let fresh = m.modified().is_ok_and(|t| t >= t0);
                pos.insert(p.clone(), if fresh { 0 } else { m.len() });
            }
            let Ok(mut f) = std::fs::File::open(&p) else { continue };
            let at = pos[&p];
            let _ = f.seek(SeekFrom::Start(at));
            let mut b = vec![];
            let _ = f.read_to_end(&mut b);
            if b.is_empty() {
                continue;
            }
            pos.insert(p.clone(), at + b.len() as u64);
            // the name less "oslog." and ".log"
            let tag: String = {
                let c: Vec<char> = n.chars().collect();
                c[6..c.len().saturating_sub(4).max(6)].iter().collect()
            };
            let text = String::from_utf8_lossy(&b);
            for l in py_splitlines(&text) {
                if matching.is_some_and(|m| !l.contains(m)) {
                    continue;
                }
                out(&format!("{tag}  {l}"));
            }
        }
        crate::simctl::sleep_unless(Duration::from_millis(300), stop);
    }
}

/// Sleeps `d`, waking early when `stop()` turns true (checked every 50 ms)
pub fn sleep_unless(d: Duration, stop: &dyn Fn() -> bool) {
    let end = Instant::now() + d;
    while !stop() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The screen: io screenshot / recordVideo

/// The frame ring of this device: $SIMFB_RING_LINUX when set (cli/x86sim sets the named device's), else its sim.env
/// SIMFB_RING (a Linux path under /Volumes/SystemRoot), else the main device's
pub fn device_ring(dev: &Dev) -> PathBuf {
    if let Some(r) = std::env::var_os("SIMFB_RING_LINUX").filter(|r| !r.is_empty()) {
        return PathBuf::from(r);
    }
    if let Some(p) = dev.sim_env("SIMFB_RING") {
        let p = p.trim();
        return PathBuf::from(p.strip_prefix(DVIEW).filter(|r| r.starts_with('/')).unwrap_or(p));
    }
    PathBuf::from("/dev/shm/x86sim-a64-simfb.ring")
}

/// The newest frame as an RGB PNG at `out` (simctl io screenshot)
pub fn screenshot(ring: &Path, out: &Path) -> Res<()> {
    let Some(f) = crate::ring::Ring::new(ring).latest() else {
        return fail(format!("x86sim io screenshot: no frames in {} (is the device booted?)", ring.display()), 1);
    };
    if (f.stride as usize) < f.w as usize * 4 {
        return fail(format!("fb2png: stride {} < width*4 {}", f.stride, f.w * 4), 1);
    }
    let png = f.png(0).map_err(|e| Fail { msg: format!("x86sim io screenshot: {e}"), code: 1 })?;
    std::fs::write(out, png).map_err(|e| Fail { msg: format!("x86sim io screenshot: {}: {e}", out.display()), code: 1 })
}

/// io recordVideo's settings
#[derive(Debug, Clone)]
pub struct Record {
    pub codec: String,
    pub secs: Option<f64>,
    pub fps: u32,
}

impl Default for Record {
    fn default() -> Record {
        Record { codec: "h264".into(), secs: None, fps: 60 }
    }
}

/// An MP4 from the frame ring (simctl io recordVideo): constant frame rate, the newest frame repeated while nothing
/// changes; until `stop()` or `secs`. ffmpeg runs in a session of its own and finishes the file (its moov atom) after
/// its input closes, whatever ends the recording. `say`: the progress lines ("x86sim: recording ...", "x86sim: wrote
/// <out> (<n> frames, <s> s)"). Answers the frames written.
pub fn record(ring: &Path, out: &Path, o: &Record, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Res<u64> {
    let (sw, hw) = match o.codec.as_str() {
        "h264" => ("libx264", "h264_nvenc"),
        "hevc" => ("libx265", "hevc_nvenc"),
        c => return fail(format!("x86sim io recordVideo: codec {c:?}: h264 or hevc"), 1),
    };
    let mut r = crate::ring::Ring::new(ring);
    let Some(f) = r.latest() else { return fail("x86sim io recordVideo: no frames (is the device booted?)", 1) };
    let (w, h, stride) = (f.w, f.h, f.stride);
    let encoders = std::process::Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
    let encoders = match encoders {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(e) => return fail(format!("x86sim io recordVideo: ffmpeg: {e}"), 1),
    };
    let enc = if encoders.contains(hw) { hw } else { sw };
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", &format!("{}x{h}", stride / 4), "-r", &o.fps.to_string()])
        .args(["-i", "-", "-vf", &format!("crop={}:{}:0:0", w - w % 2, h - h % 2), "-c:v", enc, "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(out)
        .stdin(std::process::Stdio::piped())
        // (it writes nothing there; an MCP server's stdout is its protocol)
        .stdout(std::process::Stdio::null());
    use std::os::unix::process::CommandExt;
    // its own session: a signal to our process group (a tool stopping the recording) must not end ffmpeg before it
    // wrote the moov atom
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut ff = cmd.spawn().map_err(|e| Fail { msg: format!("x86sim io recordVideo: ffmpeg: {e}"), code: 1 })?;
    say(&format!("x86sim: recording {} (Ctrl-C to stop)", out.display()));
    let mut stdin = ff.stdin.take();
    let (mut frame, mut seq, mut n) = (f.bgra, f.seq, 0u64);
    let period = Duration::from_secs_f64(1.0 / o.fps.max(1) as f64);
    let t0 = Instant::now();
    let mut next = t0;
    while !stop() && o.secs.is_none_or(|s| t0.elapsed().as_secs_f64() < s) {
        let s = r.seq();
        if s != 0 && s != seq {
            if let Some(g) = r.latest() {
                if g.stride == stride && g.h == h {
                    frame = g.bgra;
                    seq = g.seq;
                }
            }
        }
        if stdin.as_mut().is_none_or(|i| i.write_all(&frame).is_err()) {
            break;
        }
        n += 1;
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    drop(stdin);
    let _ = ff.wait();
    say(&format!("x86sim: wrote {} ({n} frames, {:.1} s)", out.display(), n as f64 / o.fps.max(1) as f64));
    Ok(n)
}

// ---------------------------------------------------------------------------------------------------------------------
// spawn: a program run in the device

/// simctl spawn's program in the simulator: a path in its root (the runtime, sim.env's SIMULATOR_ROOT, a Darling
/// /Volumes/SystemRoot path), or a name looked up in its PATH; the device path, None when there is none
pub fn runtime_program(root: &str, prog: &str) -> Option<String> {
    let host = root.strip_prefix(DVIEW).filter(|r| r.starts_with('/'))?;
    let cands: Vec<String> = if prog.starts_with('/') { vec![prog.to_string()] } else { ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].iter().map(|d| format!("{d}/{prog}")).collect() };
    cands.into_iter().find(|c| !format!("{c}/").contains("/../") && Path::new(&format!("{host}{c}")).is_file()).map(|c| format!("{root}{c}"))
}

/// Runs a program in the device (host/openurl posix_spawns it; path: in the device, or relative to its data dir), its
/// stdout + stderr passed to `out` as they come. Its wait status; None when it outlived `timeout` (a line on `err`).
pub fn run_in_device(dev: &Dev, path: &str, args: &[String], env: &Map<String, Value>, timeout: f64, out: &mut dyn FnMut(&[u8]), err: &mut dyn FnMut(&str)) -> Res<Option<i32>> {
    let o = format!("tmp/x86sim-spawn-{}.out", rand_hex(8));
    let r = check(request(dev, "spawn", json!({"path": path, "args": args, "env": env, "stdout": o}), 60)?, "spawn")?;
    let data = dev.data();
    let (outf, exitf) = (data.join(&o), data.join(format!("{o}.exit")));
    let mut pos = 0u64;
    let end = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
    let mut st = None;
    loop {
        let done = exitf.exists();
        if let Ok(mut f) = std::fs::File::open(&outf) {
            let _ = f.seek(SeekFrom::Start(pos));
            let mut b = vec![];
            let _ = f.read_to_end(&mut b);
            pos += b.len() as u64;
            if !b.is_empty() {
                out(&b);
            }
        }
        if done {
            st = Some(std::fs::read_to_string(&exitf).ok().and_then(|t| { let t = t.trim(); if t.is_empty() { Some(0) } else { t.parse().ok() } }).unwrap_or(0));
            break;
        }
        if Instant::now() > end {
            err(&format!("x86sim spawn: still running after {} s (pid {})", timeout as i64, r.get("pid").map(py_str).unwrap_or_else(|| "None".into())));
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_file(&outf);
    let _ = std::fs::remove_file(&exitf);
    Ok(st)
}

/// The exit status a wait status gives (a signal: 128 + it); 1 for a program still running
pub fn spawn_exit(st: Option<i32>) -> i32 {
    match st {
        None => 1,
        Some(s) if s & 0x7f == 0 => (s >> 8) & 0xff,
        Some(s) => 128 + (s & 0x7f),
    }
}

/// simctl spawn: a program file here is copied into the device's tmp and run; otherwise `prog` is the runtime's (a
/// path in its root, or a name in its PATH, e.g. `spawn log stream`). Its wait status (run_in_device).
pub fn spawn(dev: &Dev, prog: &str, args: &[String], env: &Map<String, Value>, timeout: f64, out: &mut dyn FnMut(&[u8]), err: &mut dyn FnMut(&str)) -> Res<Option<i32>> {
    if !Path::new(prog).is_file() {
        let root = match std::fs::read(dev.dir.join("sim.env")) {
            Ok(t) => String::from_utf8_lossy(&t).lines().filter_map(|l| l.strip_prefix("SIMULATOR_ROOT=")).last().unwrap_or("").to_string(),
            Err(e) => return fail(format!("x86sim spawn: {}: {e}", dev.dir.join("sim.env").display()), 1),
        };
        let Some(path) = runtime_program(&root, prog) else { return fail(format!("x86sim spawn: no {prog} here or in the simulator"), 2) };
        return run_in_device(dev, &path, args, env, timeout, out, err);
    }
    let base = Path::new(prog).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rel = format!("tmp/x86sim-spawn-{}-{base}", rand_hex(8));
    let local = dev.data().join(&rel);
    if let Err(e) = std::fs::copy(prog, &local) {
        return fail(format!("x86sim spawn: {prog}: {e}"), 1);
    }
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o755));
    let r = run_in_device(dev, &rel, args, env, timeout, out, err);
    let _ = std::fs::remove_file(&local);
    r
}

// ---------------------------------------------------------------------------------------------------------------------
// appinfo, install_app_data, icloud_sync: simctl's answers

/// simctl's answer for a command that needs the device booted, when it is not: SimError 405, exit 149
pub fn need_booted(dev: &Dev) -> Res<()> {
    if Dev::new(std::fs::canonicalize(&dev.dir).unwrap_or_else(|_| dev.dir.clone())).running() {
        return Ok(());
    }
    Err(sim_error("com.apple.CoreSimulator.SimError", 405, &["Unable to lookup in current state: Shutdown"], None))
}

/// A value as Foundation's -[NSDictionary description] prints it (what simctl appinfo / listapps / monitor print):
/// old-style plist, keys sorted, 4 spaces per level, a nested container's brace on its key's line after 4 spaces, an
/// array's elements one per line; strings quoted unless only letters and digits (\" \\ \n \t and \Uxxxx escaped).
pub fn nsdesc(v: &Value) -> String {
    nsdesc_at(v, 0)
}

fn nsdesc_at(v: &Value, level: usize) -> String {
    let ind = "    ".repeat(level);
    let inner = "    ".repeat(level + 1);
    // a container inside another starts after one more indent (Foundation's layout)
    let nested = |x: &Value| format!("{}{}", if x.is_object() || x.is_array() { inner.as_str() } else { "" }, nsdesc_at(x, level + 1));
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let body: String = keys.iter().map(|k| format!("{inner}{} = {};\n", nsdesc_str(k), nested(&m[*k]))).collect();
            format!("{{\n{body}{ind}}}")
        }
        Value::Array(a) => {
            let items = a.iter().map(|e| format!("{inner}{}", nested(e))).collect::<Vec<_>>().join(",\n");
            format!("(\n{}{ind})", if items.is_empty() { items } else { items + "\n" })
        }
        Value::Bool(b) => if *b { "1" } else { "0" }.into(),
        Value::Number(_) => py_repr(v),
        Value::Null => nsdesc_str("None"),
        Value::String(s) => nsdesc_str(s),
    }
}

fn nsdesc_str(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return s.to_string();
    }
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            '\t' => o += "\\t",
            c if c.is_ascii() => o.push(c),
            c => o += &format!("\\U{:04x}", c as u32),
        }
    }
    o.push('"');
    o
}

/// A directory as NSURL writes it: file:// + the percent-encoded path + "/"
pub fn file_url(path: &str) -> String {
    const SAFE: &[u8] = b"/-._~!$&'()*+,;=:@";
    let mut o = String::from("file://");
    for &b in path.trim_end_matches('/').as_bytes() {
        if b.is_ascii_alphanumeric() || SAFE.contains(&b) {
            o.push(b as char);
        } else {
            o += &format!("%{b:02X}");
        }
    }
    o.push('/');
    o
}

/// A property list file (XML or binary) as JSON, None when it is neither
pub fn plist_file(p: &Path) -> Option<Value> {
    plist_value(&std::fs::read(p).ok()?)
}

pub fn plist_value(b: &[u8]) -> Option<Value> {
    let pl = if b.starts_with(b"bplist00") { crate::rwi::bplist_decode(b).ok()? } else { xml_plist(b)? };
    Some(pl_json(&pl))
}

fn pl_json(p: &Pl) -> Value {
    match p {
        Pl::Null => Value::Null,
        Pl::Bool(b) => json!(b),
        Pl::Int(i) => json!(i),
        Pl::Real(f) => json!(f),
        Pl::Str(s) => json!(s),
        Pl::Data(d) => json!(String::from_utf8_lossy(d)),
        Pl::Array(a) => Value::Array(a.iter().map(pl_json).collect()),
        Pl::Dict(d) => Value::Object(d.iter().map(|(k, v)| (k.clone(), pl_json(v))).collect()),
    }
}

/// An XML property list (plistlib's subset: dict, array, string, key, integer, real, true, false, date, data)
pub fn xml_plist(b: &[u8]) -> Option<Pl> {
    let s = std::str::from_utf8(b).ok()?;
    let i = s.find("<plist")?;
    let mut p = XmlP { s, i: i + s[i..].find('>')? + 1 };
    let v = p.value()?;
    p.ws();
    p.s[p.i..].starts_with("</plist>").then_some(v)
}

struct XmlP<'a> {
    s: &'a str,
    i: usize,
}

impl XmlP<'_> {
    fn ws(&mut self) {
        loop {
            let r = &self.s[self.i..];
            let t = r.trim_start();
            self.i += r.len() - t.len();
            if t.starts_with("<!--") {
                match t.find("-->") {
                    Some(j) => self.i += j + 3,
                    None => return,
                }
            } else {
                return;
            }
        }
    }

    /// the next tag: (name, self-closing)
    fn tag(&mut self) -> Option<(String, bool)> {
        self.ws();
        let r = &self.s[self.i..];
        if !r.starts_with('<') {
            return None;
        }
        let j = r.find('>')?;
        let inner = &r[1..j];
        self.i += j + 1;
        let closed = inner.ends_with('/');
        let name = inner.trim_end_matches('/').split_whitespace().next()?.to_string();
        Some((name, closed))
    }

    fn text_until(&mut self, close: &str) -> Option<String> {
        let r = &self.s[self.i..];
        let j = r.find(close)?;
        let t = unescape(&r[..j]);
        self.i += j + close.len();
        Some(t)
    }

    fn value(&mut self) -> Option<Pl> {
        let (name, closed) = self.tag()?;
        let text = |p: &mut Self, n: &str| if closed { Some(String::new()) } else { p.text_until(&format!("</{n}>")) };
        Some(match name.as_str() {
            "dict" => {
                let mut d = vec![];
                if !closed {
                    loop {
                        self.ws();
                        if self.s[self.i..].starts_with("</dict>") {
                            self.i += 7;
                            break;
                        }
                        let (k, kc) = self.tag()?;
                        if k != "key" {
                            return None;
                        }
                        let key = if kc { String::new() } else { self.text_until("</key>")? };
                        d.push((key, self.value()?));
                    }
                }
                Pl::Dict(d)
            }
            "array" => {
                let mut a = vec![];
                if !closed {
                    loop {
                        self.ws();
                        if self.s[self.i..].starts_with("</array>") {
                            self.i += 8;
                            break;
                        }
                        a.push(self.value()?);
                    }
                }
                Pl::Array(a)
            }
            "string" | "date" => Pl::Str(text(self, &name)?),
            "integer" => {
                let t = text(self, "integer")?;
                let t = t.trim();
                Pl::Int(match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    Some(h) => i64::from_str_radix(h, 16).ok()?,
                    None => t.parse().ok()?,
                })
            }
            "real" => Pl::Real(text(self, "real")?.trim().parse().ok()?),
            "true" | "false" => {
                if !closed {
                    self.text_until(&format!("</{name}>"))?;
                }
                Pl::Bool(name == "true")
            }
            "data" => {
                use base64::Engine;
                let t: String = text(self, "data")?.chars().filter(|c| !c.is_whitespace()).collect();
                Pl::Data(base64::engine::general_purpose::STANDARD.decode(t).ok()?)
            }
            _ => return None,
        })
    }
}

fn unescape(t: &str) -> String {
    if !t.contains('&') {
        return t.to_string();
    }
    let mut o = String::new();
    let mut r = t;
    while let Some(i) = r.find('&') {
        o += &r[..i];
        r = &r[i..];
        let Some(j) = r.find(';') else { break };
        let ent = &r[1..j];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                o.push(c);
                r = &r[j + 1..];
            }
            None => {
                o.push('&');
                r = &r[1..];
            }
        }
    }
    o + r
}

/// CFBundleName / CFBundleDisplayName the app's English InfoPlist strings give (InfoPlist~<device>.strings first, as
/// the bundle loader picks them), else empty
pub fn bundle_strings(app: &Path, suffix: &str) -> Value {
    for lp in ["en.lproj", "English.lproj", "Base.lproj"] {
        for n in [format!("InfoPlist~{suffix}.strings"), "InfoPlist.strings".to_string()] {
            if let Some(v) = plist_file(&app.join(lp).join(n)) {
                return v;
            }
        }
    }
    json!({})
}

/// simctl appinfo's dictionary for an app, from host/openurl's LSApplicationProxy answer (ApplicationType, path,
/// containers, names, versions) and the bundle's files (CFBundleName, SBAppTags, App Clip). Paths are this computer's
/// (as get_app_container prints them); Apple's are the Mac's, valid in the device and on the host alike.
pub fn appinfo_dict(dev: &Dev, info: &Value) -> Value {
    let path = dview_to_linux(&info.get("Path").map(py_str).unwrap_or_default());
    let plist = plist_file(&Path::new(&path).join("Info.plist")).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let suffix = dev.sim_env("SIMULATOR_LEGACY_ASSET_SUFFIX").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "iphone".into());
    let loc = bundle_strings(Path::new(&path), &suffix);
    let kind = info.get("ApplicationType").map(py_str).unwrap_or_default();
    let bid = info.get("CFBundleIdentifier").map(py_str).unwrap_or_default();
    let tags = match plist.get("SBAppTags") {
        Some(Value::Array(a)) => a.clone(),
        _ => vec![],
    };
    // `a or b or c`: the first truthy one
    let name = [loc.get("CFBundleName"), plist.get("CFBundleName"), info.get("CFBundleExecutable")].into_iter().flatten().find(|v| truthy(v)).cloned().or_else(|| info.get("CFBundleExecutable").cloned());
    let groups: Map<String, Value> = info["GroupContainers"].as_object().map(|m| m.iter().map(|(g, p)| (g.clone(), json!(file_url(&dview_to_linux(&py_str(p)))))).collect()).unwrap_or_default();
    let user = kind == "User";
    let mut d = Map::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v.filter(|v| !v.is_null()) {
            d.insert(k.into(), v);
        }
    };
    put("ApplicationType", Some(json!(kind)));
    put("Bundle", Some(json!(file_url(&path))));
    put("CFBundleDisplayName", info.get("CFBundleDisplayName").cloned());
    put("CFBundleExecutable", info.get("CFBundleExecutable").cloned());
    put("CFBundleIdentifier", Some(json!(bid)));
    put("CFBundleName", name);
    put("CFBundleShortVersionString", info.get("CFBundleShortVersionString").cloned());
    put("CFBundleVersion", info.get("CFBundleVersion").cloned());
    put("GroupContainers", Some(Value::Object(groups)));
    // Apple's values: 1 for an app installed by a developer (simctl install / Xcode: every User app in a simulator)
    // and removable; first party: Apple's own
    put("IsAppClip", Some(json!(plist["NSAppClip"].is_object() as i64)));
    put("IsDeveloperApp", Some(json!(user as i64)));
    put("IsFirstParty", Some(json!(bid.starts_with("com.apple.") as i64)));
    put("IsHidden", Some(json!(tags.iter().any(|t| t == "hidden") as i64)));
    put("IsRemovable", Some(json!(user as i64)));
    put("Path", Some(json!(path)));
    put("SBAppTags", Some(Value::Array(tags)));
    if user {
        let parent = Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        put("BundleContainer", Some(json!(file_url(&parent))));
    }
    if let Some(dc) = info.get("DataContainer").filter(|v| truthy(v)) {
        put("DataContainer", Some(json!(file_url(&dview_to_linux(&py_str(dc))))));
    }
    Value::Object(d)
}

/// simctl appinfo <device> <bundle id>: the installed app's information, as Foundation prints a dictionary
pub fn appinfo(dev: &Dev, bid: &str) -> Res<String> {
    need_booted(dev)?;
    let r = request(dev, "container", json!({"bundle": bid}), 60)?;
    if !truthy(&r["ok"]) {
        let first = format!("Simulator device failed to lookup application properties for {bid}.");
        return Err(sim_error(
            "NSPOSIXErrorDomain",
            3,
            &[&first, "No application record found for that bundle identifier"],
            Some(("NSPOSIXErrorDomain", 3, &["Application not found", "No application record found for that bundle identifier"])),
        ));
    }
    Ok(nsdesc(&appinfo_dict(dev, &r["app"])))
}

/// what an app's data container holds besides its contents: kept by install_app_data (containermanagerd's record)
const CONTAINER_META: &str = ".com.apple.mobile_container_manager.metadata.plist";

/// simctl install_app_data <device> <path.xcappdata>: the app's data container replaced by the package's AppData/ (the
/// app named by AppDataInfo.plist's CFBundleIdentifier, terminated first when it runs). Apple's checks and messages;
/// on Apple's iOS 27.2 simulator the replacement itself fails (containermanagerd refuses CoreSimulatorBridge the
/// lookup: "Container manager error code: 55"), here it is done.
pub fn install_app_data(dev: &Dev, pkg: &str) -> Res<()> {
    need_booted(dev)?;
    let pkg = std::path::absolute(pkg).unwrap_or_else(|_| PathBuf::from(pkg));
    let (infop, appdata) = (pkg.join("AppDataInfo.plist"), pkg.join("AppData"));
    let io = |e: std::io::Error| Fail { msg: format!("x86sim install_app_data: {e}"), code: 1 };
    if !(infop.is_file() && appdata.is_dir()) {
        let why = format!(
            "The data package was not valid. (AppDataInfo.plist exists = {}, AppData exists = {}, AppData is directory = {})",
            infop.exists() as i32,
            appdata.exists() as i32,
            appdata.is_dir() as i32
        );
        return Err(sim_error(
            "NSPOSIXErrorDomain",
            22,
            &["Simulator device failed to install application data container.", &why, "Provide a path to a valid app data package."],
            Some(("NSPOSIXErrorDomain", 22, &["Failed to install the requested app data package", &why])),
        ));
    }
    let bid = plist_file(&infop).and_then(|p| p["CFBundleIdentifier"].as_str().map(String::from)).filter(|b| !b.is_empty());
    let r = match &bid {
        Some(b) => request(dev, "container", json!({"bundle": b}), 60)?,
        None => json!({}),
    };
    if !truthy(&r["ok"]) {
        let why = "The app data package corresponds to an app that isn't currently installed.";
        return Err(sim_error(
            "NSPOSIXErrorDomain",
            22,
            &["Simulator device failed to install application data container.", why, "Provide install the app first, then try again."],
            Some(("NSPOSIXErrorDomain", 22, &["Failed to install the requested application data container", why])),
        ));
    }
    let bid = bid.unwrap_or_default();
    let Some(dc) = r["app"].get("DataContainer").filter(|v| truthy(v)).map(py_str) else {
        return Err(sim_error("com.apple.containermanager", 55, &["Simulator device failed to install application data container.", "Could not get the existing data container location for the app."], None));
    };
    let dc = PathBuf::from(dview_to_linux(&dc));
    if pidof(dev, &bid, 0.0)?.is_some() {
        let _ = request(dev, "terminate", json!({"bundle": bid}), 60);
        let end = Instant::now() + Duration::from_secs(10);
        while pidof(dev, &bid, 0.0)?.is_some() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    for e in std::fs::read_dir(&dc).map_err(io)? {
        let e = e.map_err(io)?;
        if e.file_name() == CONTAINER_META {
            continue;
        }
        let p = e.path();
        let ft = e.file_type().map_err(io)?;
        if ft.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }.map_err(io)?;
    }
    for e in std::fs::read_dir(&appdata).map_err(io)? {
        let e = e.map_err(io)?;
        copy_tree(&e.path(), &dc.join(e.file_name())).map_err(io)?;
    }
    // the layout containermanagerd gives every app container, where the package leaves a folder out
    for sub in ["Documents", "Library", "Library/Caches", "Library/Preferences", "SystemData", "tmp"] {
        std::fs::create_dir_all(dc.join(sub)).map_err(io)?;
    }
    // cfprefsd keeps the preferences it read; the app's next start must read the package's: cfprefsd (launchd starts
    // it again on the next request) drops them when it exits
    if std::fs::read_dir(dc.join("Library/Preferences")).map_err(io)?.next().is_some() {
        restart_cfprefsd(dev);
    }
    Ok(())
}

/// A file, symlink (as a link) or directory copied with its mode and times (shutil.copytree(symlinks=True) / copy2)
fn copy_tree(s: &Path, t: &Path) -> std::io::Result<()> {
    let m = std::fs::symlink_metadata(s)?;
    if m.file_type().is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(s)?, t);
    }
    if m.is_dir() {
        std::fs::create_dir(t)?;
        for e in std::fs::read_dir(s)? {
            let e = e?;
            copy_tree(&e.path(), &t.join(e.file_name()))?;
        }
    } else {
        std::fs::copy(s, t)?;
    }
    std::fs::set_permissions(t, m.permissions())?;
    let times = std::fs::FileTimes::new().set_accessed(m.accessed()?).set_modified(m.modified()?);
    std::fs::File::open(t)?.set_times(times)
}

/// Ends the device's cfprefsd processes (TERM, by pid; launchd starts them on demand, clients reconnect)
fn restart_cfprefsd(dev: &Dev) {
    let me = std::fs::canonicalize(&dev.dir).unwrap_or_else(|_| dev.dir.clone());
    let mark = format!("{DVIEW}{}/data", me.display());
    for p in proc_pids() {
        let comm = read_lossy(&format!("/proc/{p}/comm"));
        if !matches!(comm.trim(), "cfprefsd" | "mldr") {
            continue;
        }
        let Ok(cl) = std::fs::read(format!("/proc/{p}/cmdline")) else { continue };
        if !cl.split(|c| *c == 0).next().is_some_and(|a| a.ends_with(b"/cfprefsd")) {
            continue;
        }
        let Ok(env) = std::fs::read(format!("/proc/{p}/environ")) else { continue };
        if env.windows(mark.len()).any(|w| w == mark.as_bytes()) {
            unsafe {
                libc::kill(p as i32, libc::SIGTERM);
            }
        }
    }
}

/// simctl icloud_sync <device>: asks the device's bird (CloudDocs) to sync. x86Sim's devices, like a simulator nobody
/// signed into iCloud, have no iCloud account: the answer is Apple's for that, BRCloudDocsErrorDomain 153.
pub fn icloud_sync(dev: &Dev) -> Res<()> {
    need_booted(dev)?;
    Err(sim_error(
        "BRCloudDocsErrorDomain",
        153,
        &["Simulator device failed to trigger iCloud sync."],
        Some(("BRCloudDocsErrorDomain", 153, &["The operation couldn\u{2019}t be completed. (BRCloudDocsErrorDomain error 153.)"])),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("simctl-test-{tag}-{}-{}", std::process::id(), rand_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn nsdesc_websheet() {
        let d = json!({"ApplicationType": "System", "Bundle": "file:///r/iOS%2027.2.simruntime/RuntimeRoot/Applications/WebSheet.app/",
             "CFBundleDisplayName": "WebSheet", "CFBundleExecutable": "WebSheet", "CFBundleIdentifier": "com.apple.WebSheet",
             "CFBundleName": "WebSheet", "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1.0", "GroupContainers": {},
             "IsAppClip": 0, "IsDeveloperApp": 0, "IsFirstParty": 1, "IsHidden": 1, "IsRemovable": 0,
             "Path": "/r/iOS 27.2.simruntime/RuntimeRoot/Applications/WebSheet.app", "SBAppTags": ["hidden"]});
        let want = "{\n    ApplicationType = System;\n    Bundle = \"file:///r/iOS%2027.2.simruntime/RuntimeRoot/Applications/WebSheet.app/\";\n    CFBundleDisplayName = WebSheet;\n    CFBundleExecutable = WebSheet;\n    CFBundleIdentifier = \"com.apple.WebSheet\";\n    CFBundleName = WebSheet;\n    CFBundleShortVersionString = \"1.0\";\n    CFBundleVersion = \"1.0\";\n    GroupContainers =     {\n    };\n    IsAppClip = 0;\n    IsDeveloperApp = 0;\n    IsFirstParty = 1;\n    IsHidden = 1;\n    IsRemovable = 0;\n    Path = \"/r/iOS 27.2.simruntime/RuntimeRoot/Applications/WebSheet.app\";\n    SBAppTags =     (\n        hidden\n    );\n}";
        assert_eq!(nsdesc(&d), want);
        // Apple's monitor lines: quoted keys with '_', numbers bare; Foundation's array-of-dictionary indent
        assert_eq!(nsdesc(&json!({"new_state": 2, "notification": "device_state"})), "{\n    \"new_state\" = 2;\n    notification = \"device_state\";\n}");
        assert_eq!(nsdesc(&json!([{"a": 1}])), "(\n        {\n        a = 1;\n    }\n)");
        assert_eq!(nsdesc(&json!("café \"x\"")), "\"caf\\U00e9 \\\"x\\\"\"");
        assert_eq!(nsdesc(&json!([])), "(\n)");
        assert_eq!(nsdesc(&json!(true)), "1");
        assert_eq!(nsdesc(&json!(1.5)), "1.5");
        assert_eq!(file_url("/a/iOS 27.2.simruntime/X.app"), "file:///a/iOS%2027.2.simruntime/X.app/");
        assert_eq!(file_url("/g x/"), "file:///g%20x/");
        assert_eq!(file_url("/caf\u{e9}"), "file:///caf%C3%A9/");
    }

    #[test]
    fn python_formats() {
        assert_eq!(py_float(1.0), "1.0");
        assert_eq!(py_float(0.1), "0.1");
        assert_eq!(py_float(1e16), "1e+16");
        assert_eq!(py_float(1.5e-5), "1.5e-05");
        assert_eq!(py_float(-2.5), "-2.5");
        assert_eq!(py_repr(&json!({"ok": false, "x": "it's"})), "{'ok': False, 'x': \"it's\"}");
        assert_eq!(py_repr_str("abc"), "'abc'");
        assert_eq!(py_json(&json!({"b": {"y": [1, 2.0, "é"], "x": {}}, "a": []}), 2), "{\n  \"a\": [],\n  \"b\": {\n    \"x\": {},\n    \"y\": [\n      1,\n      2.0,\n      \"\\u00e9\"\n    ]\n  }\n}");
        assert_eq!(py_float_parse(" 1_000.5 "), Some(1000.5));
        assert_eq!(py_float_parse("abc"), None);
        assert_eq!(py_float_parse("-inf"), Some(f64::NEG_INFINITY));
        assert_eq!(latlon("37.33,-122.03").unwrap(), [37.33, -122.03]);
        assert_eq!(latlon("abc").unwrap_err(), Fail { msg: "x86sim location: not a <lat>,<lon> pair: 'abc'".into(), code: 2 });
        assert_eq!(latlon("1,2,3").unwrap_err().code, 2);
        assert_eq!(py_splitlines("a\nb\r\nc\rd\u{2028}e"), ["a", "b", "c", "d", "e"]);
        assert_eq!(py_splitlines("a\n"), ["a"]);
        let mut apps = Map::new();
        apps.insert("com.b".into(), json!({"ApplicationType": "User", "CFBundleDisplayName": "B"}));
        apps.insert("com.a".into(), json!({"ApplicationType": "System"}));
        assert_eq!(listapps_text(&apps), format!("com.a{} System   \ncom.b{} User     B\n", " ".repeat(45), " ".repeat(45)));
    }

    #[test]
    fn errors() {
        let f = sim_error("com.apple.CoreSimulator.SimError", 405, &["Unable to lookup in current state: Shutdown"], None);
        assert_eq!(f.code, 149);
        assert_eq!(f.msg, "An error was encountered processing the command (domain=com.apple.CoreSimulator.SimError, code=405):\nUnable to lookup in current state: Shutdown");
        let r = json!({"ok": false, "nserror": {"error_domain": "FBSOpenApplicationServiceErrorDomain", "error_code": 4, "description": "The request to open \"x\" failed.",
            "userInfo": {"NSLocalizedFailureReason": "why"}}});
        let f = check_bridge(r, "launch", Some("x")).unwrap_err();
        assert_eq!(f.code, 4);
        assert_eq!(f.msg, "An error was encountered processing the command (domain=FBSOpenApplicationServiceErrorDomain, code=4):\nSimulator device failed to launch x.\nwhy\nUnderlying error (domain=FBSOpenApplicationServiceErrorDomain, code=4):\n\tThe request to open \"x\" failed.\n\twhy");
        assert_eq!(check(json!({"ok": false, "error": "nope"}), "privacy").unwrap_err().msg, "x86sim privacy: nope");
        assert_eq!(check(json!({"ok": false}), "privacy").unwrap_err().msg, "x86sim privacy: {'ok': False}");
        assert_eq!(spawn_exit(Some(3 << 8)), 3);
        assert_eq!(spawn_exit(Some(6)), 134);
        assert_eq!(spawn_exit(None), 1);
    }

    // spawn's program in the simulator: a name in the runtime's PATH (`spawn log stream`), a path in the runtime's
    // root, nothing for a missing one, a ".." path or a root outside Darling's view
    #[test]
    fn spawn_runtime_program() {
        let r = tmp("spawnrt");
        for p in ["usr/bin/log", "bin/launchctl", "usr/libexec/testmanagerd"] {
            std::fs::create_dir_all(r.join(p).parent().unwrap()).unwrap();
            std::fs::write(r.join(p), "").unwrap();
        }
        let rs = r.to_string_lossy().into_owned();
        let root = format!("{DVIEW}{rs}");
        assert_eq!(runtime_program(&root, "log"), Some(format!("{root}/usr/bin/log")));
        assert_eq!(runtime_program(&root, "launchctl"), Some(format!("{root}/bin/launchctl")));
        assert_eq!(runtime_program(&root, "/usr/libexec/testmanagerd"), Some(format!("{root}/usr/libexec/testmanagerd")));
        assert_eq!(runtime_program(&root, "testmanagerd"), None);
        assert_eq!(runtime_program(&root, "nosuch"), None);
        assert_eq!(runtime_program(&root, "/usr/bin/../libexec/testmanagerd"), None);
        assert_eq!(runtime_program(&rs, "log"), None);
        assert_eq!(runtime_program("", "log"), None);
        std::fs::remove_dir_all(r).unwrap();
    }

    #[test]
    fn plists() {
        let x = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key>
	<string>com.example.demo &amp; co</string>
	<!-- a comment -->
	<key>SBAppTags</key>
	<array><string>hidden</string></array>
	<key>NSAppClip</key>
	<dict><key>NSAppClipRequestEphemeralUserNotification</key><false/></dict>
	<key>n</key><integer>-3</integer><key>r</key><real>1.5</real><key>e</key><string/><key>d</key><data>aGk=</data>
	<key>empty</key><dict/>
</dict>
</plist>"#;
        let v = plist_value(x).unwrap();
        assert_eq!(v["CFBundleIdentifier"], "com.example.demo & co");
        assert_eq!(v["SBAppTags"], json!(["hidden"]));
        assert!(v["NSAppClip"].is_object());
        assert_eq!((v["n"].clone(), v["r"].clone(), v["e"].clone(), v["d"].clone(), v["empty"].clone()), (json!(-3), json!(1.5), json!(""), json!("hi"), json!({})));
        assert!(plist_value(b"\"CFBundleName\" = \"x\";").is_none());
        // a binary one (rwi's encoder)
        let b = crate::rwi::bplist_encode(&Pl::Dict(vec![("CFBundleName".into(), Pl::Str("Demo Local".into()))]));
        assert_eq!(plist_value(&b).unwrap()["CFBundleName"], "Demo Local");
    }

    // appinfo_dict: Apple's keys from host/openurl's answer + the bundle's files (CFBundleName from en.lproj
    // InfoPlist~iphone.strings, SBAppTags hidden -> IsHidden, NSAppClip, a User app's BundleContainer, file URLs)
    #[test]
    fn appinfo_from_bundle() {
        let d = tmp("appinfo");
        std::fs::write(d.join("sim.env"), "SIMULATOR_LEGACY_ASSET_SUFFIX=iphone\n").unwrap();
        let app = d.join("data/Containers/Bundle/Application/AAAA/Demo.app");
        std::fs::create_dir_all(app.join("en.lproj")).unwrap();
        let info = Pl::Dict(vec![
            ("CFBundleIdentifier".into(), Pl::Str("com.example.demo".into())),
            ("CFBundleName".into(), Pl::Str("Plain".into())),
            ("SBAppTags".into(), Pl::Array(vec![Pl::Str("hidden".into())])),
            ("NSAppClip".into(), Pl::Dict(vec![("NSAppClipRequestEphemeralUserNotification".into(), Pl::Bool(false))])),
        ]);
        std::fs::write(app.join("Info.plist"), crate::rwi::bplist_encode(&info)).unwrap();
        std::fs::write(app.join("en.lproj/InfoPlist~iphone.strings"), "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleName</key><string>Demo Local</string></dict></plist>").unwrap();
        let dc = d.join("data/Containers/Data/Application/BBBB");
        let (a, c) = (app.to_string_lossy().into_owned(), dc.to_string_lossy().into_owned());
        let info = json!({"ApplicationType": "User", "CFBundleIdentifier": "com.example.demo", "CFBundleDisplayName": "Demo",
            "CFBundleExecutable": "Demo", "CFBundleVersion": "1", "Path": format!("{DVIEW}{a}"),
            "DataContainer": format!("{DVIEW}{c}"), "GroupContainers": {"group.example": "/Volumes/SystemRoot/g x"}});
        let r = appinfo_dict(&Dev::new(&d), &info);
        assert_eq!(r["CFBundleName"], "Demo Local");
        assert_eq!([&r["IsHidden"], &r["IsAppClip"], &r["IsDeveloperApp"], &r["IsFirstParty"], &r["IsRemovable"]], [&json!(1), &json!(1), &json!(1), &json!(0), &json!(1)]);
        assert_eq!(r["Path"], a);
        assert_eq!(r["Bundle"], format!("file://{a}/"));
        assert_eq!(r["BundleContainer"], format!("file://{}/", app.parent().unwrap().display()));
        assert_eq!(r["DataContainer"], format!("file://{c}/"));
        assert_eq!(r["GroupContainers"], json!({"group.example": "file:///g%20x/"}));
        assert!(r.get("CFBundleShortVersionString").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
