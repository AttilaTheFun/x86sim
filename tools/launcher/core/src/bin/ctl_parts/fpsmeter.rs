//! x86sim-ctl fpsmeter [SECS] [LABEL]: how often simfb publishes frames (delivered fps), polling every 2 ms for SECS
//! (default 10): frames seen and published, the peak 1 s window, frame-gap percentiles and, from the ring's
//! statistics, simfb's submits / superseded / watchdog copies and GPU wait / copy times (`x86sim fps`).
//! Source: $SIMFB_RING_LINUX's ring if it has frames, else the device's framebuffer.bgra header seq.
use std::io::Read;
use std::time::{Duration, Instant};
use x86sim_core::{devctl, pyjson, ring};

pub fn main(a: Vec<String>) -> i32 {
    let secs = match a.first() {
        None => 10.0,
        Some(s) => match pyjson::float_parse(s) {
            Some(v) => v,
            None => {
                eprintln!("fpsmeter: not a number of seconds: {s}");
                return 1;
            }
        },
    };
    let label = a.get(1).cloned().unwrap_or_default();
    let mut r = ring::Ring::new(&ring::default_path());
    let use_ring = r.seq() > 0;
    let dump = devctl::config_device().join("data/framebuffer.bgra");
    let cur = |r: &mut ring::Ring| -> Option<u64> {
        if use_ring {
            return Some(r.seq());
        }
        let mut b = [0u8; 16];
        std::fs::File::open(&dump).ok()?.read_exact(&mut b).ok()?;
        Some(u32::from_le_bytes(b[12..16].try_into().unwrap()) as u64)
    };
    let st0 = if use_ring { r.stats() } else { None };
    let mut times: Vec<(Instant, u64)> = vec![];
    let mut last = cur(&mut r);
    let t_end = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    while Instant::now() < t_end {
        let s = cur(&mut r);
        if s.is_some() && s != last {
            let s = s.unwrap();
            let n = match last {
                Some(l) if s > l => s - l,
                _ => 1,
            };
            times.push((Instant::now(), n));
            last = Some(s);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    if times.is_empty() {
        println!("{label}: no frames");
        return 0;
    }
    let t0 = times[0].0;
    let frames: u64 = times.iter().map(|t| t.1).sum();
    let mut gaps: Vec<f64> = times.windows(2).map(|w| (w[1].0 - w[0].0).as_secs_f64()).collect();
    gaps.sort_by(|a, b| a.total_cmp(b));
    let mut best = 0;
    for (i, (t, _)) in times.iter().enumerate() {
        let n: u64 = times[i..].iter().filter(|(tt, _)| *tt < *t + Duration::from_secs(1)).map(|x| x.1).sum();
        best = best.max(n);
    }
    let src = if use_ring { "ring" } else { "file" };
    let st1 = if use_ring { r.stats() } else { None };
    let mut extra = String::new();
    if let (Some(a), Some(b)) = (st0, st1) {
        if a[9] == b[9] {
            let d: Vec<u64> = (0..10).map(|i| b[i].wrapping_sub(a[i])).collect();
            let copied = d[3].max(1) as f64;
            extra = format!(
                "\n    simfb: {} submits ({:.1}/s), {} superseded, {} watchdog, {} copied; GPU wait avg {:.1} ms (max ever {:.1}); copy avg {:.1} ms",
                d[0],
                d[0] as f64 / secs,
                d[1],
                d[2],
                d[3],
                d[5] as f64 / copied / 1e6,
                b[6] as f64 / 1e6,
                d[7] as f64 / copied / 1e6
            );
        }
    }
    let g = |i: usize| gaps.get(i).map(|v| 1000.0 * v).unwrap_or(0.0);
    let n = gaps.len();
    println!(
        "{label} [{src}]: {} frames seen ({frames} published) in {:.1} s; peak 1 s window {best} fps; gaps ms p50 {:.1} p90 {:.1} max {:.1}{extra}",
        times.len(),
        (times[times.len() - 1].0 - t0).as_secs_f64(),
        if n > 0 { g(n / 2) } else { 0.0 },
        if n > 0 { g((n as f64 * 0.9) as usize) } else { 0.0 },
        if n > 0 { g(n - 1) } else { 0.0 },
    );
    0
}
