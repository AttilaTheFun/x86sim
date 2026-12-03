//! x86sim-ctl device: arm64 devices of the phone models (core devices.rs; `x86sim device`)
//!   models                                  the models (cli/lib/devicetypes-a64.json)
//!   list                                    var/device-a64* with model, screen and OS
//!   runtimes                                the runtimes in runtimes/
//!   create --model MODEL [--ios|--os V] [NAME]
//!                                           a new var/device-a64-<name>; prints its dir (the base phone's copy report
//!                                           goes to stderr)
//!   check DEVICE                            exit 1 with the reason when DEVICE's runtime refuses its model
//!   repath DEVICE [BASE] [--force]          DEVICE's data copied from BASE (default var/device-a64): its paths
//!                                           rewritten to DEVICE's; exit 1 when files still have BASE's
use std::path::Path;
use x86sim_core::{devices, sim};

const USAGE: &str = "usage: x86sim device models | list | runtimes | create --model MODEL [--ios VERSION] [NAME] | check DEVICE | repath DEVICE [BASE] [--force]";

fn fail(e: impl std::fmt::Display) -> i32 {
    eprintln!("x86sim device: {e}");
    1
}

pub fn main(a: Vec<String>) -> i32 {
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["models"] => match devices::models() {
            Ok(ms) => {
                for m in ms {
                    let scale = m.scale.parse::<f64>().unwrap_or(0.0);
                    let plat = if m.platform == "ios" { String::new() } else { format!("  {}", sim::platform_name(&m.platform)) };
                    println!("{:34} {:12} {}x{} @{scale}x{plat}", m.name, m.model, m.w, m.h);
                }
                0
            }
            Err(e) => fail(e),
        },
        [] | ["list"] => {
            for [d, model, screen, plat, ver, name] in devices::list() {
                println!("{d:24} {model:24} {screen}  {plat:7} {ver:5} {name}");
            }
            0
        }
        ["runtimes"] => {
            for p in sim::PLATFORMS {
                for r in devices::runtimes(p) {
                    println!("{:8} {:6} {:10} {}", sim::platform_name(p), r.version, r.build, r.dir);
                }
            }
            0
        }
        ["create", rest @ ..] => {
            let (mut model, mut os, mut name) = (None, None, None);
            let mut it = rest.iter();
            while let Some(x) = it.next() {
                match *x {
                    "--model" => model = it.next().copied(),
                    "--ios" | "--os" => os = it.next().copied(),
                    _ => match x.split_once('=') {
                        Some(("--model", v)) => model = Some(v),
                        Some(("--ios" | "--os", v)) => os = Some(v),
                        _ => name = Some(*x),
                    },
                }
            }
            let Some(model) = model else { return fail("create: --model MODEL is required (x86sim device models)") };
            match devices::create(model, os, name, &mut std::io::stderr()) {
                Ok(dev) => {
                    println!("{}", dev.display());
                    0
                }
                Err(e) => fail(format!("create: {e:#}")),
            }
        }
        ["check", dev] => match sim::device_unavailable(Path::new(dev)) {
            Some(why) => {
                eprintln!("{} is unavailable: {why}", Path::new(dev).file_name().unwrap_or_default().to_string_lossy());
                1
            }
            None => 0,
        },
        ["repath", rest @ ..] => {
            let force = rest.contains(&"--force");
            let args: Vec<&&str> = rest.iter().filter(|x| **x != "--force").collect();
            let Some(dev) = args.first() else { return fail(USAGE) };
            let base = args.get(1).map(|b| Path::new(**b).to_path_buf()).unwrap_or_else(|| x86sim_core::aot::repo_root().join("var/device-a64"));
            match x86sim_core::repath::repath(Path::new(dev), &base, force, &mut std::io::stdout()) {
                Ok(bad) => i32::from(!bad.is_empty()),
                Err(e) => fail(format!("repath: {e:#}")),
            }
        }
        _ => {
            eprintln!("{USAGE}");
            1
        }
    }
}
