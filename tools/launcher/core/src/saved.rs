//! Saved device states (x86sim saved; MCP sim_saved; pool up --from; x86sim test --from-saved): a device folder kept
//! while the device is off, with its apps, data and settings, in var/saved/<slug>/device (a reflink copy: no space
//! until one of them changes, on btrfs / XFS), and var/saved/<slug>/saved.json (name, from, from_path, model, runtime,
//! home_reached, created). `x86sim-ctl saved` is the CLI; the old cli/libexec/saved.py is a shim that runs it.
//!
//! A restore makes a new device of it the way clone does: the copy, its name, its stores' absolute paths rewritten to
//! its own (cli/libexec/arm64/device-repath.py) and its sim.env / UDID made anew (cli/libexec/mksimdevice.py, as
//! devctl.py regenerate). Those two are still Python and run as programs here.
use crate::aot::repo_root;
use crate::devlife::{self, realpath, Lifecycle};
use crate::pyjson::{self, dict, Py};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A refusal or failure: the whole stderr line and the exit status the CLI gives it
#[derive(Debug, Clone)]
pub struct Fail {
    pub text: String,
    pub code: i32,
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Fail {}

pub type R<T> = Result<T, Fail>;

/// "x86sim saved: <msg>", exit `code`
pub fn die<T>(msg: impl std::fmt::Display, code: i32) -> R<T> {
    Err(Fail { text: format!("x86sim saved: {msg}"), code })
}

fn root() -> PathBuf {
    repo_root()
}

/// cli/x86sim
pub fn x86sim() -> PathBuf {
    root().join("cli/x86sim")
}

fn var() -> PathBuf {
    realpath(&root().join("var"))
}

/// var/saved
pub fn saved_dir() -> PathBuf {
    var().join("saved")
}

/// A saved state's (or device's) folder name from its name: lower case letters and digits, "-" between, 24 at most
pub fn slug(name: &str) -> R<String> {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(24).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        return die("give it a name (letters or digits)", 2);
    }
    Ok(s)
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// A device's folder by name, folder name or path (pickdevice.sh's rules), or None
pub fn device_dir(key: &str) -> Option<PathBuf> {
    if key.contains('/') {
        let p = realpath(Path::new(key));
        return p.join("runtime").is_file().then_some(p);
    }
    let var = var();
    let mut names: Vec<String> = std::fs::read_dir(&var).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for d in names {
        let p = var.join(&d);
        if !d.starts_with("device-a64") || !p.join("runtime").is_file() {
            continue;
        }
        let name = read(&p.join("name"));
        if key == d || key == d.get("device-a64-".len()..).unwrap_or("") || key.to_lowercase() == name.to_lowercase() {
            return Some(p);
        }
    }
    None
}

/// `du -sm --apparent-size`: MB, None when du fails
pub fn size_mb(path: &Path) -> Option<i64> {
    let o = devlife::output_within(Command::new("du").arg("-sm").arg("--apparent-size").arg(path), Duration::from_secs(120))?;
    String::from_utf8_lossy(&o.stdout).split_whitespace().next()?.parse().ok()
}

/// What must not travel with a copy: logs, run state, sockets, locks (as clone)
fn clean_copy(d: &Path) {
    for x in ["data/var/log", "data/var/run", "data/tmp"] {
        let _ = std::fs::remove_dir_all(d.join(x));
        let _ = std::fs::create_dir_all(d.join(x));
    }
    for x in ["data/simhid.sock", "data/framebuffer.bgra", "launcher.json.lock", ".lifecycle.lock"] {
        let _ = std::fs::remove_file(d.join(x));
    }
}

/// src's contents into a new folder dst (reflinks where the file system has them)
fn copy(src: &Path, dst: &Path) -> R<()> {
    if let Some(p) = dst.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    match std::fs::create_dir(dst) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return die(format!("{} exists", dst.display()), 1),
        Err(e) => return die(format!("{}: {e}", dst.display()), 1),
    }
    let mut from = src.as_os_str().to_owned();
    from.push("/.");
    let ok = Command::new("cp").arg("-a").arg("--reflink=auto").arg(&from).arg(dst).stdin(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        let _ = std::fs::remove_dir_all(dst);
        return die(format!("copying {} failed", src.display()), 1);
    }
    clean_copy(dst);
    Ok(())
}

/// A saved state's saved.json (None: no such state, or unreadable)
pub fn meta(s: &str) -> Option<Py> {
    pyjson::load(&saved_dir().join(s).join("saved.json")).filter(Py::is_dict)
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn lifecycle_fail(e: String) -> Fail {
    // devctl.py's message as it is (its own "x86sim save: ..." text), exit 1
    Fail { text: e, code: 1 }
}

/// Keeps the state of the device `phone` (off) under `name`: the line `x86sim saved save` prints
pub fn save(phone: &str, name: &str, replace: bool) -> R<String> {
    let Some(src) = device_dir(phone) else { return die(format!("no device {phone} (x86sim device list)"), 2) };
    let s = slug(name)?;
    if devlife::running(&src) {
        return die(format!("{phone} is running: stop it first (x86sim stop {phone}); a saved state is taken from a device that is off"), 1);
    }
    let dst = saved_dir().join(&s);
    if dst.exists() {
        if !replace {
            return die(format!("{name} is saved already (--replace to save over it)"), 1);
        }
        std::fs::remove_dir_all(&dst).or_else(|e| die(format!("{}: {e}", dst.display()), 1))?;
    }
    // a device just stopped can have processes still going away (x86sim stop answers first): wait for them
    let end = Instant::now() + Duration::from_secs(60);
    while !devlife::boot_processes(&src, &root()).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_secs(1));
    }
    let t0 = Instant::now();
    {
        let _l = Lifecycle::take(&src, &root(), "save").map_err(lifecycle_fail)?;
        copy(&src, &dst.join("device"))?;
    }
    let from = Some(read(&src.join("name"))).filter(|n| !n.is_empty()).unwrap_or_else(|| src.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
    let home = src.join(".home-reached").exists();
    let m = dict([
        ("name", Py::str(name)),
        ("from", Py::str(&from)),
        ("from_path", Py::str(src.display().to_string())),
        ("model", Py::str(read(&src.join("model")))),
        ("runtime", Py::str(read(&src.join("runtime")))),
        ("home_reached", Py::Bool(home)),
        ("created", Py::Int(now() as i64)),
    ]);
    std::fs::write(dst.join("saved.json"), pyjson::dumps(&m, Some(2))).or_else(|e| die(format!("{}: {e}", dst.display()), 1))?;
    Ok(format!(
        "saved {from} as {name} ({}, {:.1} s){}",
        dst.display(),
        t0.elapsed().as_secs_f64(),
        if home { "" } else { "; it never reached its home screen: its copies boot as new" }
    ))
}

/// The saved states (their saved.json, plus id and path; size_mb too with `sizes`), by folder name
pub fn entries(sizes: bool) -> Vec<Py> {
    let dir = saved_dir();
    let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let mut out = vec![];
    for s in names {
        let Some(mut m) = meta(&s) else { continue };
        let path = dir.join(&s);
        m.set("id", Py::str(&s));
        m.set("path", Py::str(path.display().to_string()));
        if sizes {
            m.set("size_mb", size_mb(&path.join("device")).map(Py::Int).unwrap_or(Py::Null));
        }
        out.push(m);
    }
    out
}

/// "YYYY-MM-DD HH:MM" in local time
fn local_time(t: i64) -> String {
    let secs = t as libc::time_t;
    // SAFETY: zeroed tm is valid; localtime_r writes it
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// `x86sim saved list`'s text
pub fn list_text(es: &[Py]) -> String {
    if es.is_empty() {
        return "no saved states (x86sim saved save PHONE NAME)\n".into();
    }
    let g = |e: &Py, k: &str| e.get(k).map(Py::py_str).unwrap_or_default();
    es.iter()
        .map(|e| {
            let created = e.get("created").and_then(Py::as_i64).unwrap_or(0);
            let size = match e.get("size_mb") {
                Some(Py::Null) | None => String::new(),
                Some(v) => format!("  {} MB", v.as_i64().unwrap_or(0)),
            };
            format!("{:<20} {:<24} {:<28} from {:<16} {}{}\n", g(e, "name"), g(e, "model"), g(e, "runtime"), g(e, "from"), local_time(created), size)
        })
        .collect()
}

/// A saved state by name: (its folder name, its saved.json)
pub fn find(name: &str) -> R<(String, Py)> {
    let s = slug(name)?;
    match meta(&s) {
        Some(m) => Ok((s, m)),
        None => die(format!("no saved state {name} (x86sim saved list)"), 2),
    }
}

/// Removes a saved state: the line `x86sim saved delete` prints
pub fn delete(name: &str) -> R<String> {
    let (s, m) = find(name)?;
    let p = saved_dir().join(s);
    std::fs::remove_dir_all(&p).or_else(|e| die(format!("{}: {e}", p.display()), 1))?;
    Ok(format!("deleted {}", m.get("name").map(Py::py_str).unwrap_or_default()))
}

/// sim.env, capabilities and LaunchDaemons made anew for a device (devctl.py regenerate: mksimdevice.py, as
/// device-a64.py create runs it)
fn regenerate(dev: &Path) -> R<()> {
    let rt = std::fs::read_to_string(dev.join("runtime")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "ios-27.2-24B8117-arm64".into());
    let ok = Command::new("python3")
        .arg(root().join("cli/libexec/mksimdevice.py"))
        .arg(dev)
        .env("X86SIM_ARCH", "arm64")
        .env("X86SIM_DEVICE", dev)
        .env("X86SIM_RUNTIME", root().join("runtimes").join(&rt).join("RuntimeRoot"))
        .env("X86SIM_JOBLOG", "1")
        .env_remove("X86SIM_STATE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok { Ok(()) } else { die(format!("mksimdevice.py {} failed", dev.display()), 1) }
}

/// A new device `new` made from the saved state `name` (its own paths and UDID, as clone); `replace`: an existing
/// device of that name (off) is deleted first. (its folder, "made NEW from NAME in S s")
pub fn restore(name: &str, new: &str, replace: bool) -> R<(PathBuf, String)> {
    let (s, m) = find(name)?;
    let ns = slug(new)?;
    let dst = var().join(format!("device-a64-{ns}"));
    if dst.exists() {
        if !replace {
            return die(format!("device {new} exists (--replace: delete it first and make it again)"), 1);
        }
        if devlife::running(&dst) {
            return die(format!("device {new} is running: stop it first"), 1);
        }
        let r = devlife::run_within(Command::new(x86sim()).arg("device").arg("delete").arg(&dst), Duration::from_secs(300));
        let gone = matches!(&r, Ok(Some(o)) if o.status.success()) && !dst.exists();
        if !gone {
            let why = match r {
                Ok(Some(o)) => {
                    let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    if e.is_empty() { String::from_utf8_lossy(&o.stdout).trim().to_string() } else { e }
                }
                Ok(None) => "no answer in 300 s".into(),
                Err(e) => e.to_string(),
            };
            return die(format!("deleting {new} failed: {why}"), 1);
        }
    }
    let t0 = Instant::now();
    copy(&saved_dir().join(&s).join("device"), &dst)?;
    std::fs::write(dst.join("name"), format!("{new}\n")).or_else(|e| die(format!("{}: {e}", dst.display()), 1))?;
    // the copy's stores hold the saved device's absolute paths: rewritten to its own (as clone)
    let from = m.get("from_path").map(Py::py_str).unwrap_or_default();
    let _ = Command::new("python3").arg(root().join("cli/libexec/arm64/device-repath.py")).arg(&dst).arg(&from).stdin(Stdio::null()).stdout(Stdio::null()).status();
    // sim.env with its own paths and UDID
    regenerate(&dst)?;
    let log = format!("made {new} from {} in {:.1} s", m.get("name").map(Py::py_str).unwrap_or_default(), t0.elapsed().as_secs_f64());
    Ok((dst, log))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_as_saved_py() {
        assert_eq!(slug("Home Screen").unwrap(), "home-screen");
        assert_eq!(slug("  --My__Phone 17!! ").unwrap(), "my-phone-17");
        assert_eq!(slug("abcdefghijklmnopqrstuvw-xyz").unwrap(), "abcdefghijklmnopqrstuvw");
        assert_eq!(slug("Café").unwrap(), "caf");
        assert_eq!(slug("!!").unwrap_err().code, 2);
    }

    #[test]
    fn list_lines() {
        let e = dict([("name", Py::str("home")), ("model", Py::str("iPhone 17 Pro")), ("runtime", Py::str("ios-27.2")), ("from", Py::str("a")), ("created", Py::Int(0)), ("size_mb", Py::Int(12))]);
        let t = list_text(&[e]);
        assert!(t.starts_with("home                 iPhone 17 Pro            ios-27.2                     from a                "), "{t:?}");
        assert!(t.ends_with("  12 MB\n"));
        assert_eq!(list_text(&[]), "no saved states (x86sim saved save PHONE NAME)\n");
    }
}
