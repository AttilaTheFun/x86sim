//! host/openurl, the com.x86sim.openurl job in a device (what CoreSimulatorBridge does in a Mac's simulator): it takes
//! one line at a time from the queue file <data>/tmp/x86sim-openurl, a URL to open ("app <bundle id>": an app), or a
//! request "req <id> <json>" whose answer is the line "result <id> <json>" in <data>/var/log/x86sim-openurl.log.
//! Clients stage their line in a file of their own and rename it in under <queue>.lock once the queue is empty: the
//! helper takes the file whole and removes it (two clients at once otherwise lost a request).
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn queue(data: &Path) -> PathBuf {
    data.join("tmp/x86sim-openurl")
}

pub fn log(data: &Path) -> PathBuf {
    data.join("var/log/x86sim-openurl.log")
}

/// Puts `line` (no newline) in the device's queue: waits up to 10 s for an earlier one to be taken
fn put(data: &Path, staging_tag: &str, line: &str) -> std::io::Result<()> {
    let q = queue(data);
    let staging = PathBuf::from(format!("{}.new.{staging_tag}", q.display()));
    std::fs::write(&staging, format!("{line}\n"))?;
    let lock = std::fs::OpenOptions::new().create(true).append(true).open(format!("{}.lock", q.display()))?;
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
    for _ in 0..100 {
        if !q.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let r = std::fs::rename(&staging, &q);
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) };
    r
}

/// Opens a URL as `simctl openurl` does ("app <bundle id>": an app, also one the home screen doesn't show)
pub fn enqueue(data: &Path, line: &str) -> std::io::Result<()> {
    put(data, &std::process::id().to_string(), line)
}

/// One request (`cmd` plus the fields of `kw`, an object) and its answer; None when none came in `timeout`.
/// Most answers come within tens of ms: polled fast first, backing off to 0.2 s.
pub fn request(data: &Path, cmd: &str, kw: &Value, timeout: Duration) -> std::io::Result<Option<Value>> {
    let mut req = kw.as_object().cloned().unwrap_or_default();
    req.insert("cmd".into(), Value::String(cmd.into()));
    let rid = format!("{:012x}", rand_u64() & 0xffff_ffff_ffff);
    let log = log(data);
    let start = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    put(data, &format!("{}.{rid}", std::process::id()), &format!("req {rid} {}", Value::Object(req)))?;
    let key = format!("result {rid} ");
    let end = Instant::now() + timeout;
    let mut d = 0.01f64;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_secs_f64(d));
        d = (d * 1.5).min(0.2);
        let Ok(mut f) = std::fs::File::open(&log) else { continue };
        let _ = f.seek(SeekFrom::Start(start));
        let mut b = Vec::new();
        let _ = f.read_to_end(&mut b);
        let s = String::from_utf8_lossy(&b);
        if let Some(l) = s.lines().find(|l| l.starts_with(&key)) {
            // read while the helper was still writing the line: read it again
            if let Ok(v) = serde_json::from_str::<Value>(&l[key.len()..]) {
                return Ok(Some(v));
            }
        }
    }
    Ok(None)
}

fn rand_u64() -> u64 {
    let mut b = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    u64::from_le_bytes(b)
}

/// The environment of an app whose os_log goes to <data>/var/log/oslog.<executable>.<pid>.log: libsimshim's built-in
/// os_log formatter (host/simshim/diag/oslogdiag.m) turns on for X86SIM_OSLOG, without logd or diagnosticd
pub fn oslog_env(data: &Path) -> Value {
    let dview = std::env::var("X86SIM_DVIEW").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/Volumes/SystemRoot".into());
    serde_json::json!({"X86SIM_OSLOG": "all", "X86SIM_OSLOG_DIR": format!("{dview}{}", data.join("var/log").display())})
}

/// `x86sim log stream`: the os_log files of processes the diag shim formats (data/var/log/oslog.<prog>.<pid>.log),
/// those written from now on (2 s back), followed: each new line as "<prog>.<pid>  <line>". `process`: only that
/// program's; `matching`: only lines with that text. Until `stop()` says so (checked every 0.3 s).
pub fn follow_oslog(data: &Path, process: Option<&str>, matching: Option<&str>, out: &mut dyn std::io::Write, stop: &dyn Fn() -> bool) {
    let d = data.join("var/log");
    let t0 = std::time::SystemTime::now() - Duration::from_secs(2);
    let mut pos: std::collections::HashMap<PathBuf, u64> = Default::default();
    let pre = process.map(|p| format!("oslog.{p}."));
    while !stop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.starts_with("oslog.") || pre.as_ref().is_some_and(|p| !n.starts_with(p.as_str())) {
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
            let mut b = Vec::new();
            let _ = f.read_to_end(&mut b);
            if b.is_empty() {
                continue;
            }
            pos.insert(p.clone(), at + b.len() as u64);
            let tag = n.strip_prefix("oslog.").and_then(|t| t.strip_suffix(".log")).unwrap_or(&n);
            for l in String::from_utf8_lossy(&b).lines() {
                if matching.is_some_and(|m| !l.contains(m)) {
                    continue;
                }
                let _ = writeln!(out, "{tag}  {l}");
                let _ = out.flush();
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trip() {
        // a stand-in helper: takes the queued request, answers it in the log
        let t = std::env::temp_dir().join(format!("x86sim-openurl-{}", std::process::id()));
        std::fs::create_dir_all(t.join("tmp")).unwrap();
        std::fs::create_dir_all(t.join("var/log")).unwrap();
        std::fs::write(log(&t), "result old {}\n").unwrap();
        let data = t.clone();
        let helper = std::thread::spawn(move || {
            let q = queue(&data);
            for _ in 0..200 {
                if let Ok(l) = std::fs::read_to_string(&q) {
                    std::fs::remove_file(&q).unwrap();
                    let mut it = l.trim_end().splitn(3, ' ');
                    assert_eq!(it.next(), Some("req"));
                    let rid = it.next().unwrap().to_string();
                    let v: Value = serde_json::from_str(it.next().unwrap()).unwrap();
                    use std::io::Write;
                    let mut f = std::fs::OpenOptions::new().append(true).open(log(&data)).unwrap();
                    writeln!(f, "result {rid} {}", serde_json::json!({"ok": true, "echo": v})).unwrap();
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let r = request(&t, "ui", &serde_json::json!({"what": "appearance"}), Duration::from_secs(5)).unwrap().unwrap();
        helper.join().unwrap();
        assert_eq!(r["echo"], serde_json::json!({"cmd": "ui", "what": "appearance"}));
        // nobody answers: None in time
        assert!(request(&t, "ui", &serde_json::json!({}), Duration::from_millis(300)).unwrap().is_none());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
