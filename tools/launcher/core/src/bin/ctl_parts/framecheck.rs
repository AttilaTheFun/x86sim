//! x86sim-ctl framecheck: coarse checks of the device's newest frame (core framecheck.rs), for boot waits and smoke
//! tests; `x86sim wait home|app` runs `wait`. Exit 0 when the check passes, 1 when not (or no frame).
//!     framecheck [RING] stats                    seq, dark/bright fractions, mean saturation, sampled luma grid (JSON)
//!     framecheck [RING] home                     the home screen (not the boot logo; tvOS: its grey shelf)
//!     framecheck [RING] app [ref.json]           a light-mode app page, different from ref.json's frame (from `stats`)
//!     framecheck [RING] wait home|app <secs> [ref.json]   poll every 2 s until it passes; `wait home` also waits
//!                                                for the device's input (simhid.sock answers `ping`)
//! RING: a path ending in .ring; else $SIMFB_RING_LINUX's ring, or a fresh framebuffer.bgra dump of the device
//! ($X86SIM_DEVICE, which cli/x86sim sets; its platform decides the home check).
use std::path::PathBuf;
use x86sim_core::framecheck::Source;
use x86sim_core::{devctl, pyjson};

const USAGE: &str = "usage: x86sim-ctl framecheck [RING] stats | home | app [ref.json] | wait home|app <secs> [ref.json]";

fn load_ref(p: &str) -> Result<pyjson::Py, String> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("framecheck: {p}: {e}"))?;
    pyjson::loads(&t).map_err(|e| format!("framecheck: {p}: {e}"))
}

pub fn main(args: Vec<String>) -> i32 {
    match run(args) {
        Ok(c) => c,
        Err(m) => {
            eprintln!("{m}");
            1
        }
    }
}

fn run(mut a: Vec<String>) -> Result<i32, String> {
    let mut src = Source { ring: None, device: devctl::config_device() };
    if a.first().is_some_and(|x| x.ends_with(".ring")) {
        src.ring = Some(PathBuf::from(a.remove(0)));
    }
    if a.is_empty() || a[0] == "stats" {
        let st = src.stats();
        println!("{}", st.as_ref().map(|s| s.json()).unwrap_or_else(|| "no frame".into()));
        return Ok(if st.is_some() { 0 } else { 1 });
    }
    if a[0] == "-h" || a[0] == "--help" {
        println!("{USAGE}");
        return Ok(0);
    }
    if a[0] == "wait" {
        if a.len() < 3 {
            return Err(USAGE.into());
        }
        let secs = pyjson::float_parse(&a[2]).ok_or_else(|| format!("framecheck: wait: not a number of seconds: {}", a[2]))?;
        let reference = a.get(3).map(|p| load_ref(p)).transpose()?;
        let (ok, info) = src.wait(&a[1], secs, reference.as_ref());
        println!("{info}");
        return Ok(if ok { 0 } else { 1 });
    }
    let reference = a.get(1).map(|p| load_ref(p)).transpose()?;
    let (ok, info) = src.check(&a[0], reference.as_ref());
    println!("{info}");
    Ok(if ok { 0 } else { 1 })
}
