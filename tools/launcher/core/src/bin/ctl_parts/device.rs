//! x86sim-ctl device: arm64 devices of the phone models (core devices.rs; `x86sim device`)
use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use x86sim_core::{devices, sim};

#[derive(Parser)]
enum Cmd {
    /// The models (cli/lib/devicetypes-a64.json)
    Models,
    /// var/device-a64* with model, screen and OS
    List,
    /// The runtimes in runtimes/
    Runtimes,
    /// A new var/device-a64-<name>; prints its dir (the base phone's copy report goes to stderr)
    Create {
        #[arg(long)]
        model: String,
        /// the runtime: version, build or runtimes/ dir
        #[arg(long, alias = "os")]
        ios: Option<String>,
        name: Option<String>,
    },
    /// Exit 1 with the reason when DEVICE's runtime refuses its model
    Check { device: PathBuf },
    /// DEVICE's data copied from BASE (default var/device-a64): its paths rewritten to DEVICE's; exit 1 when files
    /// still have BASE's
    Repath {
        device: PathBuf,
        base: Option<PathBuf>,
        /// even when DEVICE looks booted
        #[arg(long)]
        force: bool,
    },
}

pub fn main(a: Vec<String>) -> Result<i32> {
    let a = if a.is_empty() { vec!["list".into()] } else { a };
    match super::parse("x86sim device", a) {
        Cmd::Models => {
            for m in devices::models()? {
                let scale = m.scale.parse::<f64>().unwrap_or(0.0);
                let plat = if m.platform == "ios" { String::new() } else { format!("  {}", sim::platform_name(&m.platform)) };
                println!("{:34} {:12} {}x{} @{scale}x{plat}", m.name, m.model, m.w, m.h);
            }
        }
        Cmd::List => {
            for [d, model, screen, plat, ver, name] in devices::list() {
                println!("{d:24} {model:24} {screen}  {plat:7} {ver:5} {name}");
            }
        }
        Cmd::Runtimes => {
            for p in sim::PLATFORMS {
                for r in devices::runtimes(p) {
                    println!("{:8} {:6} {:10} {}", sim::platform_name(p), r.version, r.build, r.dir);
                }
            }
        }
        Cmd::Create { model, ios, name } => {
            let dev = devices::create(&model, ios.as_deref(), name.as_deref(), &mut std::io::stderr()).map_err(|e| e.context("device create"))?;
            println!("{}", dev.display());
        }
        Cmd::Check { device } => {
            if let Some(why) = sim::device_unavailable(&device) {
                anyhow::bail!("{} is unavailable: {why}", device.file_name().unwrap_or_default().to_string_lossy());
            }
        }
        Cmd::Repath { device, base, force } => {
            let base = base.unwrap_or_else(|| x86sim_core::aot::repo_root().join("var/device-a64"));
            let still = x86sim_core::repath::repath(&device, &base, force, &mut std::io::stdout())?;
            return Ok(i32::from(!still.is_empty()));
        }
    }
    Ok(0)
}
