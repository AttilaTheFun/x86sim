//! Coarse checks of a device's newest frame, for boot waits and smoke tests (`x86sim wait home`, `x86sim-ctl
//! framecheck`, the launcher's sim status). Samples a 118x256 grid of the frame (crate::ring):
//! - stats: seq, the dark / bright fractions (luma < 30 / > 200, luma = the mean of R, G, B), mean saturation (max - min)
//!   and every 7th sample's luma (`grid`, for a later `app` check against it);
//! - home: not the boot logo (~98% dark) and either colourful wallpaper (mean saturation > 25) or enough bright pixels
//!   for the black-wallpaper software-render case (icons / dock, bright > 5%); on a tvOS device the dim grey shelf of
//!   the TV home, told from the black boot screen by its share of dark pixels alone (< 90%);
//! - app: a light-mode app page (> 60% bright) and, with a reference `stats`, different from it (mean abs diff > 20);
//! - [`input_state`]: the device's input (simhid.sock answers `ping` with SimulatorHID registered,
//!   docs/protocols/SIMHID.md): `wait home` also waits for it, a home screen with dead input is no use.
use crate::pyjson::{self, Py};
use crate::ring::{self, Frame};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const GW: usize = 118;
const GH: usize = 256;

/// The frame `stats` reads: the given ring's newest, else (no ring given) the default ring's or a fresh
/// framebuffer.bgra dump of the device
pub fn frame(ring_path: Option<&Path>, device: &Path) -> Option<Frame> {
    match ring_path {
        Some(r) => ring::Ring::new(r).latest(),
        None => ring::latest_frame(&ring::default_path(), &device.join("data/framebuffer.bgra")),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub seq: u64,
    pub dark: f64,
    pub bright: f64,
    pub sat: f64,
    pub grid: Vec<i64>,
}

impl Stats {
    /// `stats`'s JSON line (Python's json.dumps of {seq, dark, bright, sat, grid})
    pub fn json(&self) -> String {
        pyjson::dumps(
            &pyjson::dict([
                ("seq", Py::Int(self.seq as i64)),
                ("dark", Py::Float(self.dark)),
                ("bright", Py::Float(self.bright)),
                ("sat", Py::Float(self.sat)),
                ("grid", Py::List(self.grid.iter().map(|g| Py::Int(*g)).collect())),
            ]),
            None,
        )
    }
}

/// The sampled grid's statistics; None for a frame too small for its stride / rows
pub fn stats(f: &Frame) -> Option<Stats> {
    let (w, h, stride) = (f.w as usize, f.h as usize, f.stride as usize);
    let (mut dark, mut bright, mut sat, mut grid) = (0usize, 0usize, 0u64, Vec::new());
    let mut k = 0usize;
    for j in 0..GH {
        let row = ((2 * j + 1) * h / (2 * GH)) * stride;
        for i in 0..GW {
            let o = row + ((2 * i + 1) * w / (2 * GW)) * 4;
            let p = f.bgra.get(o..o + 3)?;
            let (b, g, r) = (p[0] as u32, p[1] as u32, p[2] as u32);
            let sum = r + g + b;
            // (r + g + b) / 3 < 30 and > 200, in integers: sum < 90, sum > 600
            dark += (sum < 90) as usize;
            bright += (sum > 600) as usize;
            sat += (r.max(g).max(b) - r.min(g).min(b)) as u64;
            if k % 7 == 0 {
                // round((r+g+b)/3): a third is never a tie
                grid.push(((sum as f64) / 3.0).round() as i64);
            }
            k += 1;
        }
    }
    let n = (GW * GH) as f64;
    Some(Stats { seq: f.seq, dark: dark as f64 / n, bright: bright as f64 / n, sat: sat as f64 / n, grid })
}

/// Is the device on a tvOS runtime (its `runtime` file)?
pub fn is_tvos(device: &Path) -> bool {
    std::fs::read_to_string(device.join("runtime")).is_ok_and(|r| r.starts_with("tvos"))
}

/// A check's verdict and the line it prints: the stats without the grid, floats rounded to 3 places (`diff` added
/// for an app check against a reference)
pub fn check(st: Option<Stats>, kind: &str, reference: Option<&Py>, tvos: bool) -> (bool, String) {
    let Some(st) = st else { return (false, "no frame".into()) };
    let mut diff = None;
    let ok = if kind == "home" {
        if tvos {
            st.dark < 0.9
        } else {
            st.dark < 0.95 && (st.sat > 25.0 || st.bright > 0.05)
        }
    } else {
        let mut ok = st.bright > 0.6;
        if ok {
            if let Some(r) = reference {
                let g2: Vec<f64> = match r.get("grid") {
                    Some(Py::List(l)) => l.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect(),
                    _ => vec![],
                };
                // (zip: as far as the shorter grid goes)
                let sum: f64 = st.grid.iter().zip(&g2).map(|(a, b)| (*a as f64 - b).abs()).sum();
                let d = sum / st.grid.len().max(1) as f64;
                diff = Some(d);
                ok = d > 20.0;
            }
        }
        ok
    };
    let r3 = |v: f64| Py::Float(pyjson::round(v, 3));
    let mut d = pyjson::dict([("seq", Py::Int(st.seq as i64)), ("dark", r3(st.dark)), ("bright", r3(st.bright)), ("sat", r3(st.sat))]);
    if let Some(x) = diff {
        d.set("diff", r3(x));
    }
    (ok, pyjson::dumps(&d, None))
}

/// The text of an OS error as strerror gives it ("Connection refused"), without Rust's " (os error N)"
fn strerror(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(n) => unsafe { std::ffi::CStr::from_ptr(libc::strerror(n)) }.to_string_lossy().into_owned(),
        None => e.to_string(),
    }
}

/// The device's input: "ready", "no SimulatorHID" (socket up, Apple's SimulatorHID not registered), "down: why",
/// "none" (no input socket and no input job log: X86SIM_HID=0 or Apple's SimulatorHID not installed)
pub fn input_state(data: &Path, timeout: Duration) -> String {
    let sock = data.join("simhid.sock");
    let log = data.join("var/log/x86sim-indigohid.log");
    if std::fs::symlink_metadata(&sock).is_err() {
        let hid_off = std::env::var("X86SIM_HID").is_ok_and(|v| v == "0");
        return if !log.exists() || hid_off { "none".into() } else { "down: no input socket".into() };
    }
    let real = std::fs::canonicalize(&sock).unwrap_or(sock);
    let reply = match std::os::unix::net::UnixStream::connect(&real) {
        Err(e) => return format!("down: {}", strerror(&e)),
        Ok(mut s) => {
            let _ = s.set_read_timeout(Some(timeout));
            let _ = s.set_write_timeout(Some(timeout));
            if let Err(e) = s.write_all(b"ping\n") {
                return format!("down: {}", strerror(&e));
            }
            let mut b = [0u8; 64];
            match s.read(&mut b) {
                Ok(n) => String::from_utf8_lossy(&b[..n]).trim().to_string(),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => String::new(),
                Err(e) => return format!("down: {}", strerror(&e)),
            }
        }
    };
    if reply == "pong hid=1" {
        return "ready".into();
    }
    if reply == "pong hid=0" {
        return "no SimulatorHID".into();
    }
    // an input job from before `ping`: its log says whether SimulatorHID registered after its last start; no log at
    // all: a phone booted before the input job (simhid inside backboardd), which answers nothing
    if !log.exists() {
        return "ready".into();
    }
    if let Ok(b) = std::fs::read(&log) {
        let text = String::from_utf8_lossy(&b);
        let tail = &text[text.rfind("indigohid: ").unwrap_or(0)..];
        let reg = [tail.rfind("SimulatorHID registered"), tail.rfind("SimulatorHID's port from the last run")].into_iter().flatten().max();
        // and its port did not go away after (sends fail, "message dropped": backboardd died and none came back)
        if let Some(r) = reg {
            if !tail[r..].contains("message dropped") {
                return "ready".into();
            }
        }
    }
    "down: no answer".into()
}

fn now_s() -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

/// Polls input_state every second until it is ready / none or `until` (unix seconds) passed
pub fn wait_input(data: &Path, until: f64) -> String {
    loop {
        let st = input_state(data, Duration::from_secs(2));
        if st == "ready" || st == "none" || now_s() > until {
            return st;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// What the checks read: an explicit ring, else the default ring / the device's dump; the device (tvOS, its input)
#[derive(Debug, Clone)]
pub struct Source {
    pub ring: Option<PathBuf>,
    pub device: PathBuf,
}

impl Source {
    pub fn stats(&self) -> Option<Stats> {
        frame(self.ring.as_deref(), &self.device).as_ref().and_then(stats)
    }

    pub fn check(&self, kind: &str, reference: Option<&Py>) -> (bool, String) {
        check(self.stats(), kind, reference, is_tvos(&self.device))
    }

    /// `wait home|app <secs>`: polls every 2 s until the check passes, the device's input too for `home` (for the rest
    /// of the time, at least 30 s: it comes up with backboardd, before home). The verdict and the line to print.
    pub fn wait(&self, kind: &str, secs: f64, reference: Option<&Py>) -> (bool, String) {
        let end = now_s() + secs;
        loop {
            let (ok, info) = self.check(kind, reference);
            if ok && kind == "home" {
                let inp = wait_input(&self.device.join("data"), end.max(now_s() + 30.0));
                if inp != "ready" && inp != "none" {
                    return (false, format!("{info}; input {inp}"));
                }
            }
            if ok || now_s() > end {
                return (ok, info);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

/// The home check on a ring (the launcher's sim status), the device's platform from $X86SIM_DEVICE as the command
pub fn home(ring_path: &Path) -> bool {
    let dev = crate::devctl::config_device();
    check(frame(Some(ring_path), &dev).as_ref().and_then(stats), "home", None, is_tvos(&dev)).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Frame {
        let stride = w * 4 + 8;
        let mut bgra = vec![0u8; (stride * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = f(x, y);
                let o = (y * stride + x * 4) as usize;
                bgra[o..o + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        Frame { w, h, stride, seq: 9, t_ns: 0, bgra }
    }

    #[test]
    fn checks() {
        let black = stats(&solid(300, 600, |_, _| [0, 0, 0])).unwrap();
        assert_eq!((black.dark, black.bright, black.sat), (1.0, 0.0, 0.0));
        assert_eq!(check(Some(black.clone()), "home", None, false), (false, r#"{"seq": 9, "dark": 1.0, "bright": 0.0, "sat": 0.0}"#.into()));
        // a white top tenth on black: home on iOS (bright > 5%) and on tvOS (< 90% dark)
        let mixed = stats(&solid(300, 600, |_, y| if y < 60 { [250, 250, 250] } else { [5, 5, 5] })).unwrap();
        assert!(check(Some(mixed.clone()), "home", None, false).0);
        assert!(check(Some(mixed), "home", None, true).0);
        let white = stats(&solid(300, 600, |_, _| [240, 240, 240])).unwrap();
        assert!(check(Some(white.clone()), "app", None, false).0);
        let r = pyjson::loads(&black.json()).unwrap();
        let (ok, line) = check(Some(white.clone()), "app", Some(&r), false);
        assert!(ok);
        assert_eq!(line, r#"{"seq": 9, "dark": 0.0, "bright": 1.0, "sat": 0.0, "diff": 240.0}"#);
        // the same page: no change
        let same = pyjson::loads(&white.json()).unwrap();
        assert!(!check(Some(white), "app", Some(&same), false).0);
        assert_eq!(check(None, "home", None, false), (false, "no frame".into()));
    }

    #[test]
    fn input_none_without_socket_or_log() {
        let d = std::env::temp_dir().join(format!("x86sim-fc-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(input_state(&d, Duration::from_millis(100)), "none");
        std::fs::create_dir_all(d.join("var/log")).unwrap();
        std::fs::write(d.join("var/log/x86sim-indigohid.log"), "x").unwrap();
        assert_eq!(input_state(&d, Duration::from_millis(100)), "down: no input socket");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
