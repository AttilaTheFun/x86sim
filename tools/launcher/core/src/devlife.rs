//! A device's life, for the tools that act on a whole device folder (erase, clone, saved, simenv, simctl): is it
//! running, is anything booting or stopping it, the lifecycle lock, and what a copy of a device needs.
use std::os::unix::io::AsRawFd;
use std::path::{Component, Path, PathBuf};

/// The path with symlinks resolved as far as it exists, the rest kept (normalized)
pub fn realpath(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).join(p) };
    // lexically normalized (".", "..", doubled slashes), as realpath does for the part that does not exist
    let mut norm = PathBuf::from("/");
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                norm.pop();
            }
            Component::Normal(x) => norm.push(x),
            _ => {}
        }
    }
    if let Ok(r) = std::fs::canonicalize(&abs) {
        return r;
    }
    // the longest existing ancestor, resolved, and the rest as written
    let mut rest = vec![];
    let mut cur = norm.clone();
    loop {
        if let Ok(r) = std::fs::canonicalize(&cur) {
            let mut out = r;
            for x in rest.iter().rev() {
                out.push(x);
            }
            return out;
        }
        match (cur.file_name().map(|f| f.to_os_string()), cur.parent().map(Path::to_path_buf)) {
            (Some(f), Some(par)) => {
                rest.push(f);
                cur = par;
            }
            _ => return norm,
        }
    }
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The device's launchd_sim is alive (as the launcher's Monitor finds it)
pub fn running(dev: &Path) -> bool {
    let real = realpath(dev);
    let marks: Vec<String> = [real.as_path(), dev].iter().map(|d| format!("/Volumes/SystemRoot{}/data/var/run/launchd_bootstrap.plist", d.display())).collect();
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    for e in rd.flatten() {
        let n = e.file_name();
        let Some(pid) = n.to_str().filter(|s| s.bytes().all(|b| b.is_ascii_digit())) else { continue };
        if read(format!("/proc/{pid}/comm")).map(|c| c.trim().to_string()).as_deref() != Some("launchd_sim") {
            continue;
        }
        let Some(cl) = read(format!("/proc/{pid}/cmdline")) else { continue };
        if marks.iter().any(|m| cl.contains(m.as_str())) {
            return true;
        }
    }
    false
}

fn ppid_of(pid: i64) -> Option<i64> {
    let s = read(format!("/proc/{pid}/stat"))?;
    s.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// Pids of anything booting, running or stopping the device (devctl boot_processes): a process whose environment
/// names it in A64_DEVICE (relative: against its cwd), a boot-a64.sh with no A64_DEVICE for the default device, or
/// -1 for its launchd_sim. This process and its ancestors never count.
pub fn boot_processes(dev: &Path, root: &Path) -> Vec<i64> {
    let real = realpath(dev);
    let default = realpath(&root.join("var/device-a64"));
    let mut mine = std::collections::HashSet::new();
    let mut q = std::process::id() as i64;
    while q > 1 && mine.insert(q) {
        match ppid_of(q) {
            Some(p) => q = p,
            None => break,
        }
    }
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i64>().ok()) else { continue };
            if mine.contains(&pid) {
                continue;
            }
            let (Ok(env), Ok(cmd)) = (std::fs::read(format!("/proc/{pid}/environ")), std::fs::read(format!("/proc/{pid}/cmdline"))) else { continue };
            let val = env.split(|b| *b == 0).find_map(|e| e.strip_prefix(b"A64_DEVICE=")).map(|v| String::from_utf8_lossy(v).into_owned());
            match val {
                Some(mut v) => {
                    if !v.starts_with('/') {
                        match std::fs::read_link(format!("/proc/{pid}/cwd")) {
                            Ok(cwd) => v = cwd.join(v).display().to_string(),
                            Err(_) => continue,
                        }
                    }
                    if realpath(Path::new(&v)) == real {
                        out.push(pid);
                    }
                }
                None => {
                    if cmd.windows(11).any(|w| w == b"boot-a64.sh") && real == default {
                        out.push(pid);
                    }
                }
            }
        }
    }
    if running(dev) {
        out.push(-1);
    }
    out
}

/// The exclusive flock on <device>/.lifecycle.lock that erase / clone / save hold while they work: boot-a64.sh refuses
/// to start a device whose lock is held. Let go when dropped.
pub struct Lifecycle {
    _f: std::fs::File,
}

impl Lifecycle {
    /// Takes the lock for `what` (erase, clone, save); Err when another holds it or the device is running, starting or
    /// stopping
    pub fn take(dev: &Path, root: &Path, what: &str) -> anyhow::Result<Lifecycle> {
        let f = std::fs::OpenOptions::new().append(true).create(true).open(dev.join(".lifecycle.lock")).map_err(|e| anyhow::anyhow!("x86sim {what}: {e}"))?;
        // SAFETY: a valid open descriptor
        anyhow::ensure!(unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0, "x86sim {what}: the device is being erased or cloned already");
        anyhow::ensure!(boot_processes(dev, root).is_empty(), "x86sim {what}: stop the device first: it is running, starting or stopping (as simctl: Unable to {what} in current state: Booted)");
        Ok(Lifecycle { _f: f })
    }
}

/// The configured device, as cli/lib/config.sh chooses it: $X86SIM_DEVICE (cli/x86sim sets it to the device named),
/// else the config files', else <root>/var/device-a64
pub fn configured_device() -> PathBuf {
    if let Some(d) = std::env::var_os("X86SIM_DEVICE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let root = crate::aot::repo_root();
    let out = std::process::Command::new("sh")
        .args(["-c", r#". "$1" >/dev/null 2>&1; printf %s "$X86SIM_DEVICE""#, "sh"])
        .arg(root.join("cli/lib/config.sh"))
        .env("X86SIM_ROOT", &root)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() && !o.stdout.is_empty() => PathBuf::from(String::from_utf8_lossy(&o.stdout).into_owned()),
        _ => root.join("var/device-a64"),
    }
}

/// A copied device's folder name from its name (device-a64-<slug>; clone, saved): lower case letters and digits, "-"
/// between, 24 at most. Empty when the name has no letter or digit.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(24).collect();
    s.trim_matches('-').to_string()
}

/// What must not travel with a copy of a device (clone, saved): logs, run state and tmp emptied; sockets, the frame
/// buffer and locks removed. Err: the folder that could not be made again.
pub fn clean_copy(d: &Path) -> Result<(), (PathBuf, std::io::Error)> {
    for x in ["data/var/log", "data/var/run", "data/tmp"] {
        let p = d.join(x);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).map_err(|e| (p, e))?;
    }
    for x in ["data/simhid.sock", "data/framebuffer.bgra", "launcher.json.lock", ".lifecycle.lock"] {
        let _ = std::fs::remove_file(d.join(x));
    }
    Ok(())
}

/// The device's runtimes/ folder name (its `runtime` file)
pub fn runtime_dir(dev: &Path) -> String {
    std::fs::read_to_string(dev.join("runtime")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "ios-27.2-24B8117-arm64".into())
}

/// sim.env, capabilities and LaunchDaemons made anew for a device (mksimdevice.py; erase, clone, saved restore). Its
/// stdout is dropped, its stderr passed on.
pub fn regenerate(dev: &Path, root: &Path) -> anyhow::Result<()> {
    use std::process::Stdio;
    let st = std::process::Command::new("python3")
        .arg(root.join("cli/libexec/mksimdevice.py"))
        .arg(dev)
        .env("X86SIM_ARCH", "arm64")
        .env("X86SIM_DEVICE", dev)
        .env("X86SIM_RUNTIME", root.join("runtimes").join(runtime_dir(dev)).join("RuntimeRoot"))
        .env("X86SIM_JOBLOG", "1")
        .env_remove("X86SIM_STATE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status();
    anyhow::ensure!(st.as_ref().is_ok_and(|s| s.success()), "mksimdevice.py {} failed ({})", dev.display(), st.map_or_else(|e| e.to_string(), |s| s.to_string()));
    Ok(())
}

/// device-repath.py: a copied device's stores (lsd's csstore, FrontBoard's db) rewritten from `from`'s absolute
/// paths to `dev`'s own (clone, saved restore)
pub fn repath_command(dev: &Path, from: &Path, root: &Path) -> std::process::Command {
    let mut c = std::process::Command::new("python3");
    c.arg(root.join("cli/libexec/arm64/device-repath.py")).arg(dev).arg(from);
    c
}

/// Runs `cmd` with stdin closed and its output captured, for up to `limit`. Err: it did not start; Ok(None): still
/// running at the limit, killed (by its pid).
pub fn run_within(cmd: &mut std::process::Command, limit: std::time::Duration) -> std::io::Result<Option<std::process::Output>> {
    use std::io::Read;
    use std::process::Stdio;
    let mut c = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            b
        })
    };
    let (o, e) = (pipe(c.stdout.take().map(|x| Box::new(x) as Box<dyn Read + Send>)), pipe(c.stderr.take().map(|x| Box::new(x) as Box<dyn Read + Send>)));
    let t0 = std::time::Instant::now();
    loop {
        if let Some(status) = c.try_wait()? {
            return Ok(Some(std::process::Output { status, stdout: o.join().unwrap_or_default(), stderr: e.join().unwrap_or_default() }));
        }
        if t0.elapsed() >= limit {
            let _ = c.kill();
            let _ = c.wait();
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// [`run_within`], None also when it did not start
pub fn output_within(cmd: &mut std::process::Command, limit: std::time::Duration) -> Option<std::process::Output> {
    run_within(cmd, limit).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn realpath_of_missing_paths() {
        assert_eq!(realpath(Path::new("/v/device-a64-phone")), PathBuf::from("/v/device-a64-phone"));
        assert_eq!(realpath(Path::new("/tmp/../tmp/./nope/x")), std::fs::canonicalize("/tmp").unwrap().join("nope/x"));
        assert_eq!(realpath(Path::new("/no-such-dir-x86sim/../tmp/x")), std::fs::canonicalize("/tmp").unwrap().join("x"));
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("My Phone 2"), "my-phone-2");
        assert_eq!(slug("  --\u{dc}n\u{ef}code!! "), "n-code");
        assert_eq!(slug("!!!"), "");
        assert_eq!(slug("a very long device name that goes on"), "a-very-long-device-name");
    }

    #[test]
    fn clean_copy_empties_run_state() {
        let d = std::env::temp_dir().join(format!("x86sim-devlife-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("data/var/log")).unwrap();
        std::fs::write(d.join("data/var/log/a.log"), "x").unwrap();
        std::fs::write(d.join(".lifecycle.lock"), "").unwrap();
        std::fs::write(d.join("name"), "keep\n").unwrap();
        clean_copy(&d).unwrap();
        assert!(d.join("data/var/log").is_dir() && !d.join("data/var/log/a.log").exists());
        assert!(d.join("data/var/run").is_dir() && d.join("data/tmp").is_dir());
        assert!(!d.join(".lifecycle.lock").exists() && d.join("name").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
