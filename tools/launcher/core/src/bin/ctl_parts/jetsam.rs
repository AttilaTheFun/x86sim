//! x86sim-ctl jetsam: the phone's jetsam stand-in (core services/jetsam.rs; boot-a64.sh starts it, X86SIM_JETSAM=0
//! off). Sweeps every 2 s until killed.
//!   jetsam [--once] [-v] [--status]
//!       --once: one sweep; -v: a count line a sweep; --status: what would be reclaimed and when (samples CPU for 12 s)
//!   jetsam --simulate SCENARIO.json   replay a recorded scenario (format: services::jetsam::Simulated; the tests)
//!   jetsam --front                    openurl's last answer for this device, parsed (JSON)
use std::path::Path;
use x86sim_core::services::jetsam;

pub fn main(a: Vec<String>) -> i32 {
    let r = if let Some(i) = a.iter().position(|x| x == "--simulate") {
        match a.get(i + 1) {
            Some(f) => jetsam::simulate(Path::new(f)),
            None => Err("usage: x86sim-ctl jetsam --simulate SCENARIO.json".into()),
        }
    } else if a.iter().any(|x| x == "--front") {
        jetsam::front_json().map(|j| println!("{j}"))
    } else {
        let has = |f: &str| a.iter().any(|x| x == f);
        jetsam::run(has("--once"), has("-v"), has("--status"))
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("x86sim-ctl jetsam: {e}");
            1
        }
    }
}
