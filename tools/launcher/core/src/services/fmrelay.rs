//! FoundationModels relay to a Mac with Apple Intelligence (`x86sim-ctl fmrelay SOCKET USER@MAC`, boot-a64.sh with
//! X86SIM_FM_RELAY). The simulator job com.x86sim.mmhost (host/mmhost) plays the Mac's com.apple.modelmanager.simulator
//! and hands each connection's serialized XPC (host/mmhost/xpcwire.h) to this socket; each one is pumped unchanged
//! through ssh to fmrelay-mac (host/mmhost/fmrelay-mac.c), built on the Mac at start into
//! ~/Library/Caches/x86sim-fmrelay/<hash>/ over one shared ssh master. Mac unreachable: connections are closed at once
//! (and for 30 s after), so mmhost cancels them as when the host service goes away. Nothing stays on the Mac.
//! X86SIM_FMRELAY_TRACE=1|2: fmrelay-mac logs each frame.
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const FILES: [&str; 2] = ["xpcwire.h", "fmrelay-mac.c"];
static STOP_FD: AtomicI32 = AtomicI32::new(-1);
const RETRY: Duration = Duration::from_secs(30);

pub const USAGE: &str = "usage: x86sim-ctl fmrelay <socket path> <user@mac>   (X86SIM_FMRELAY_TRACE=1|2: fmrelay-mac logs each frame to this log)";

macro_rules! log {
    ($($a:expr),* $(,)?) => {{
        let parts: Vec<String> = vec![$($a.to_string()),*];
        eprintln!("fmrelay: {}", parts.join(" "));
    }};
}

/// a word the remote shell reads back as the same text
pub fn sh_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c)) {
        return s.into();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// The build's tag: a hash of the Mac end's sources (a changed source builds it again)
pub fn tag_of(src: &Path) -> std::io::Result<String> {
    let mut h = Sha256::new();
    for f in FILES {
        h.update(f.as_bytes());
        h.update([0]);
        h.update(std::fs::read(src.join(f))?);
    }
    Ok(h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect())
}

struct State {
    master: Option<Child>,
    remote: Option<String>,
    /// when the Mac last could not be reached: connections fail at once for RETRY after
    failed: Option<Instant>,
}

pub struct Relay {
    sock: PathBuf,
    mac: String,
    src: PathBuf,
    ctl: PathBuf,
    tag: String,
    st: Mutex<State>,
    master_pid: AtomicI32,
}

fn mkdtemp(prefix: &str) -> std::io::Result<PathBuf> {
    let base = std::env::var_os("TMPDIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    let tmpl = std::ffi::CString::new(format!("{}/{prefix}XXXXXX", base.display())).map_err(std::io::Error::other)?;
    let mut b = tmpl.into_bytes_with_nul();
    // SAFETY: b is a NUL-terminated template mkdtemp rewrites in place
    let r = unsafe { libc::mkdtemp(b.as_mut_ptr() as *mut libc::c_char) };
    if r.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    b.pop();
    Ok(PathBuf::from(String::from_utf8_lossy(&b).into_owned()))
}

fn alive(c: &mut Child) -> bool {
    matches!(c.try_wait(), Ok(None))
}

impl Relay {
    pub fn new(sock: PathBuf, mac: String, src: PathBuf) -> std::io::Result<Relay> {
        let ctl = mkdtemp("x86sim-fmrelay.")?.join("ssh");
        let tag = tag_of(&src)?;
        Ok(Relay { sock, mac, src, ctl, tag, st: Mutex::new(State { master: None, remote: None, failed: None }), master_pid: AtomicI32::new(0) })
    }

    fn ssh(&self, args: &[&str]) -> Command {
        let mut c = Command::new("ssh");
        c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=15", "-o"]).arg(format!("ControlPath={}", self.ctl.display())).args(args).arg(&self.mac);
        c
    }

    /// the ssh master is up and fmrelay-mac built: the remote command, or None
    pub fn ready(&self) -> Option<String> {
        let mut st = self.st.lock().unwrap();
        if let (Some(r), Some(m)) = (st.remote.clone(), st.master.as_mut()) {
            if alive(m) {
                return Some(r);
            }
        }
        if st.failed.is_some_and(|f| f.elapsed() < RETRY) {
            return None;
        }
        st.remote = None;
        let r = self.connect(&mut st);
        if r.is_none() {
            st.failed = Some(Instant::now());
        }
        r
    }

    /// start the ssh master and build fmrelay-mac on the Mac (under the state lock)
    fn connect(&self, st: &mut State) -> Option<String> {
        if let Some(mut m) = st.master.take() {
            if alive(&mut m) {
                // SAFETY: kill(2) on our own child
                unsafe { libc::kill(m.id() as i32, libc::SIGTERM) };
            }
            std::thread::spawn(move || {
                let _ = m.wait();
            });
        }
        let master = self.ssh(&["-M", "-N", "-o", "ControlPersist=no"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn();
        let Ok(master) = master else {
            log!("cannot reach", self.mac);
            return None;
        };
        self.master_pid.store(master.id() as i32, Ordering::SeqCst);
        st.master = Some(master);
        let mut up = false;
        // up to 10 s for the master's socket
        for _ in 0..100 {
            if !alive(st.master.as_mut().unwrap()) {
                log!("cannot reach", self.mac);
                st.master = None;
                self.master_pid.store(0, Ordering::SeqCst);
                return None;
            }
            if self.ssh(&["-O", "check"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
                up = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !up {
            log!("no ssh master to", self.mac);
            return None;
        }
        let d = format!("Library/Caches/x86sim-fmrelay/{}", self.tag);
        let build = format!(
            "set -e; d=$HOME/{d}; [ -x $d/fmrelay-mac ] && exit 0; rm -rf $HOME/Library/Caches/x86sim-fmrelay; \
             mkdir -p $d; cd $d; tar xf -; clang -O1 -Wall -o fmrelay-mac.tmp fmrelay-mac.c >&2; mv fmrelay-mac.tmp fmrelay-mac"
        );
        let tar = Command::new("tar").args(["cf", "-", "-C"]).arg(&self.src).args(FILES).stdin(Stdio::null()).stderr(Stdio::null()).output();
        let tar = match tar {
            Ok(o) if o.status.success() => o.stdout,
            _ => {
                log!("building fmrelay-mac on", self.mac, "failed");
                return None;
            }
        };
        let ok = self.ssh(&[]).arg(&build).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().and_then(|mut c| {
            let mut si = c.stdin.take().unwrap();
            let w = std::thread::spawn(move || {
                let _ = si.write_all(&tar);
            });
            let s = c.wait();
            let _ = w.join();
            s
        });
        if !ok.is_ok_and(|s| s.success()) {
            log!("building fmrelay-mac on", self.mac, "failed");
            return None;
        }
        let tr = std::env::var("X86SIM_FMRELAY_TRACE").unwrap_or_default();
        let remote = format!("X86SIM_FMRELAY_TRACE={} exec $HOME/{d}/fmrelay-mac", sh_quote(&tr));
        st.remote = Some(remote.clone());
        log!("relaying to", self.mac, format!("(fmrelay-mac {})", self.tag));
        Some(remote)
    }

    fn serve(&self, c: UnixStream) {
        let Some(remote) = self.ready() else {
            // mmhost cancels the simulator's connection
            drop(c);
            return;
        };
        let p = self.ssh(&[]).arg(&remote).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn();
        let Ok(mut p) = p else {
            drop(c);
            return;
        };
        let pid = p.id();
        log!("connection -> ssh pid", pid);
        let mut si = p.stdin.take().unwrap();
        let mut so = p.stdout.take().unwrap();
        // simulator -> Mac
        let up = c.try_clone().map(|mut r| {
            std::thread::spawn(move || {
                let mut b = vec![0u8; 65536];
                loop {
                    match r.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if si.write_all(&b[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
                drop(si);
            })
        });
        // Mac -> simulator
        let mut b = vec![0u8; 65536];
        let mut w = &c;
        loop {
            match so.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if w.write_all(&b[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = c.shutdown(std::net::Shutdown::Both);
        drop(c);
        let _ = up.map(|t| t.join());
        let t0 = Instant::now();
        let mut st = None;
        while t0.elapsed() < Duration::from_secs(5) {
            if let Ok(Some(s)) = p.try_wait() {
                st = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if st.is_none() {
            let _ = p.kill();
            let _ = p.wait();
        }
        log!(format!("connection ended (ssh pid {pid}, {})", st.map_or("killed".into(), |s| s.to_string())));
    }

    /// SIGTERM / SIGINT / SIGHUP: the ssh master ends, the socket goes
    fn stop(&self) -> ! {
        let pid = self.master_pid.load(Ordering::SeqCst);
        // SAFETY: kill(pid, 0) only probes
        if pid > 0 && unsafe { libc::kill(pid, 0) } == 0 {
            let _ = self.ssh(&["-O", "exit"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        let _ = std::fs::remove_file(&self.sock);
        std::process::exit(0)
    }
}

/// `x86sim-ctl fmrelay SOCKET MAC`: relays until killed. `src`: host/mmhost (the Mac end's sources).
pub fn run(sock: PathBuf, mac: String, src: PathBuf) -> std::io::Result<()> {
    let relay = Arc::new(Relay::new(sock.clone(), mac.clone(), src)?);
    // the stop signals: a handler writes to a pipe, a thread reads it and stops (no signal mask: the children inherit it)
    let mut fds = [0i32; 2];
    // SAFETY: fds has room for the two ends; the handler only calls write(2), which is async-signal-safe
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == 0 {
        STOP_FD.store(fds[1], Ordering::SeqCst);
        extern "C" fn on_signal(_: libc::c_int) {
            let b = 1u8;
            unsafe { libc::write(STOP_FD.load(Ordering::SeqCst), &b as *const u8 as *const libc::c_void, 1) };
        }
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe { libc::signal(s, on_signal as *const () as libc::sighandler_t) };
        }
        let relay = relay.clone();
        std::thread::spawn(move || {
            let mut b = 0u8;
            unsafe { libc::read(fds[0], &mut b as *mut u8 as *mut libc::c_void, 1) };
            relay.stop();
        });
    }
    let _ = std::fs::remove_file(&sock);
    let l = UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o777))?;
    log!("listening on", sock.display(), "for", mac);
    // build and connect ahead of the first request (the model's first availability check)
    {
        let relay = relay.clone();
        std::thread::spawn(move || {
            relay.ready();
        });
    }
    for c in l.incoming() {
        let Ok(c) = c else { continue };
        let relay = relay.clone();
        std::thread::spawn(move || relay.serve(c));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote(""), "''");
        assert_eq!(sh_quote("2"), "2");
        assert_eq!(sh_quote("a b'c"), "'a b'\"'\"'c'");
    }
}
