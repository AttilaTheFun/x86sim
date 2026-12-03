//! The host-side services a phone's boot starts (boot-a64.sh, `x86sim-ctl <tool>`), each one long-running process
//! with threads and blocking sockets.
pub mod dns;
pub mod fmrelay;
pub mod jetsam;
pub mod mdns;
pub mod prefetch;
pub mod simaudio;

use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// seconds since the epoch
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// the local time now as HH:MM:SS, for log lines
pub fn hms() -> String {
    let secs = now() as libc::time_t;
    // SAFETY: a zeroed tm is a valid out-parameter for localtime_r
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// `p` with its links resolved; a path that does not exist as given
pub fn realpath(p: &str) -> String {
    std::fs::canonicalize(p).map_or_else(|_| p.to_string(), |r| r.to_string_lossy().into_owned())
}

/// the child's exit status if it ends within `d`
pub fn wait_timeout(c: &mut Child, d: Duration) -> Option<ExitStatus> {
    let t0 = Instant::now();
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return Some(s),
            Ok(None) if t0.elapsed() < d => std::thread::sleep(Duration::from_millis(10)),
            _ => return None,
        }
    }
}
