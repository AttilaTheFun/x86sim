//! x86sim-ctl fbring: simfb's frame ring ($SIMFB_RING_LINUX; layout and reader: core ring.rs), for people and for the
//! measuring tools in tests/ (perf.py, simrecord.py, kblat.py), which read frames through this, not the ring itself.
//!     fbring                     the ring's state: "ring <path>: frame <seq> <w>x<h> stride <s>, <age> s old"
//!     fbring size                "<w> <h>" of the ring's screen (exit 1: no ring)
//!     fbring follow [SECS]       one line "<seq> <time_ns> <age_us>" per published frame (every slot holding one at
//!                                the start first), flushed as they come, until SECS (default: until stopped or the
//!                                reader goes away). time_ns: CLOCK_REALTIME at publish; age_us: submit -> publish.
//!     fbring capture OUT SECS [SCALE] [--crop X0,Y0,X1,Y1]
//!                                every published frame (and the one on screen at the start) to OUT for SECS (SIGINT /
//!                                SIGTERM end it early): per frame u64 time_ns, u32 w, u32 h, then w*h*3 bytes RGB, the
//!                                frame cropped (device pixels) then every SCALE-th pixel of every SCALE-th row
//!                                (default 2). Prints {"frames": N, "out": OUT}.
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use x86sim_core::{pyjson, ring};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// SIGINT / SIGTERM end a follow or a capture as its time would; so does its parent's end (a test tool that exits
/// without stopping it: PR_SET_PDEATHSIG)
fn catch_stop() {
    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) };
    for s in [libc::SIGINT, libc::SIGTERM] {
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as *const () as usize;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(s, &sa, std::ptr::null_mut());
        }
    }
}

fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}

const USAGE: &str = "usage: x86sim-ctl fbring [size | follow [SECS] | capture OUT SECS [SCALE] [--crop X0,Y0,X1,Y1]]";

pub fn main(a: Vec<String>) -> i32 {
    let path = ring::default_path();
    match a.first().map(String::as_str) {
        None => {
            match ring::Ring::new(&path).latest() {
                None => println!("no ring at {}", path.display()),
                Some(f) => {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
                    println!("ring {}: frame {} {}x{} stride {}, {:.3} s old", path.display(), f.seq, f.w, f.h, f.stride, now - f.t_ns as f64 / 1e9);
                }
            }
            0
        }
        Some("size") => match ring::Ring::new(&path).size() {
            Some((w, h)) if w > 0 && h > 0 => {
                println!("{w} {h}");
                0
            }
            _ => 1,
        },
        Some("follow") => {
            let secs = match a.get(1).map(|s| pyjson::float_parse(s)) {
                None => None,
                Some(Some(v)) => Some(v),
                Some(None) => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            };
            catch_stop();
            follow(&path, secs)
        }
        Some("capture") => {
            let (Some(out), Some(secs)) = (a.get(1), a.get(2).and_then(|s| pyjson::float_parse(s))) else {
                eprintln!("{USAGE}");
                return 2;
            };
            let mut scale = 2usize;
            let mut crop = None;
            let mut i = 3;
            while i < a.len() {
                if a[i] == "--crop" {
                    let v: Vec<usize> = a.get(i + 1).map(|c| c.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
                    if v.len() != 4 {
                        eprintln!("{USAGE}");
                        return 2;
                    }
                    crop = Some((v[0], v[1], v[2], v[3]));
                    i += 2;
                } else {
                    match a[i].parse::<usize>() {
                        Ok(s) if s >= 1 => scale = s,
                        _ => {
                            eprintln!("{USAGE}");
                            return 2;
                        }
                    }
                    i += 1;
                }
            }
            catch_stop();
            capture(&path, out, secs, scale, crop)
        }
        Some(_) => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn follow(path: &std::path::Path, secs: Option<f64>) -> i32 {
    let mut r = ring::Ring::new(path);
    let end = secs.map(|s| Instant::now() + Duration::from_secs_f64(s.max(0.0)));
    let mut seen = std::collections::BTreeSet::new();
    let mut out = std::io::stdout().lock();
    let mut last = 0;
    loop {
        let mut lines = String::new();
        for (seq, t, age) in r.slots() {
            if seen.insert(seq) {
                lines += &format!("{seq} {t} {age}\n");
            }
        }
        // (the slots hold the last few frames: older seqs are never seen again)
        while seen.len() > 4096 {
            seen.pop_first();
        }
        if !lines.is_empty() && out.write_all(lines.as_bytes()).and_then(|_| out.flush()).is_err() {
            return 0;
        }
        let left = end.map(|e| e.saturating_duration_since(Instant::now()));
        if stopped() || left.is_some_and(|l| l.is_zero()) {
            return 0;
        }
        last = r.wait(last, left.unwrap_or(Duration::MAX).min(Duration::from_millis(200)));
    }
}

fn capture(path: &std::path::Path, out: &str, secs: f64, scale: usize, crop: Option<(usize, usize, usize, usize)>) -> i32 {
    let mut r = ring::Ring::new(path);
    let mut f = match std::fs::File::create(out) {
        Ok(f) => std::io::BufWriter::new(f),
        Err(e) => {
            eprintln!("fbring capture: {out}: {e}");
            return 1;
        }
    };
    let end = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    let mut last = r.seq();
    let mut n = 0u64;
    // the current frame first, as the "before" picture
    let mut fr = r.latest();
    while Instant::now() < end && !stopped() {
        if let Some(fm) = fr.take() {
            let (w, h, stride) = (fm.w as usize, fm.h as usize, fm.stride as usize);
            let (x0, y0, x1, y1) = crop.unwrap_or((0, 0, w, h));
            let (x1, y1) = (x1.min(w), y1.min(h));
            let (x0, y0) = (x0.min(x1), y0.min(y1));
            let (ow, oh) = ((x1 - x0).div_ceil(scale), (y1 - y0).div_ceil(scale));
            let mut px = Vec::with_capacity(16 + ow * oh * 3);
            px.extend_from_slice(&fm.t_ns.to_le_bytes());
            px.extend_from_slice(&(ow as u32).to_le_bytes());
            px.extend_from_slice(&(oh as u32).to_le_bytes());
            for y in (y0..y1).step_by(scale) {
                for x in (x0..x1).step_by(scale) {
                    let o = y * stride + x * 4;
                    px.extend_from_slice(&[fm.bgra[o + 2], fm.bgra[o + 1], fm.bgra[o]]);
                }
            }
            if let Err(e) = f.write_all(&px) {
                eprintln!("fbring capture: {out}: {e}");
                return 1;
            }
            n += 1;
            last = fm.seq;
        }
        let left = end.saturating_duration_since(Instant::now());
        let cur = r.wait(last, left.clamp(Duration::from_millis(10), Duration::from_millis(500)));
        fr = if cur != last { r.latest() } else { None };
    }
    if let Err(e) = f.flush() {
        eprintln!("fbring capture: {out}: {e}");
        return 1;
    }
    println!("{}", pyjson::dumps(&pyjson::dict([("frames", pyjson::Py::Int(n as i64)), ("out", pyjson::Py::str(out))]), None));
    0
}
