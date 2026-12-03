//! x86sim-ctl limits: host resource limits for booting devices (core limits.rs, docs/LIMITS.md)
use anyhow::Result;
use clap::Parser;
use x86sim_core::limits::{self as lim, EXIT_LIMIT};

#[derive(Parser)]
enum Cmd {
    /// May DEVICE boot now? Claims a slot for it (owned by PID, default the parent). Exit 3 at a limit.
    Gate {
        device: String,
        #[arg(long)]
        owner: Option<i64>,
        /// the claim also ends S seconds after it was made
        #[arg(long, default_value_t = 0.0)]
        ttl: f64,
        /// try again every 2 s for up to S seconds first
        #[arg(long, default_value_t = 0.0)]
        wait: f64,
        #[arg(long)]
        json: bool,
    },
    /// As gate, but claims nothing
    Check {
        device: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Drops DEVICE's claim (a boot that gave up before its container started)
    Release {
        device: String,
        #[arg(long)]
        owner: Option<i64>,
    },
    /// The limits and what is in use
    Status {
        #[arg(long)]
        json: bool,
    },
    /// `export K=V` lines for DEVICE's own caps that the environment does not set (what a boot applies)
    DeviceEnv { device: String },
    /// Host-wide settings in ~/.config/x86sim/limits.env (an empty VALUE removes one)
    Set {
        #[arg(required = true, value_name = "KEY=VALUE")]
        pairs: Vec<String>,
    },
    /// A device's own caps: mem_max cpu_quota cpu_weight io_max io_iops (empty: the host-wide default)
    Device {
        device: String,
        #[arg(value_name = "FIELD=VALUE")]
        pairs: Vec<String>,
        #[arg(long)]
        json: bool,
    },
}

pub fn main(a: Vec<String>) -> Result<i32> {
    match super::parse("x86sim limits", a) {
        Cmd::Set { pairs } => println!("x86sim limits: {}", lim::set_config(&super::kv_pairs(&pairs)?)?.display()),
        Cmd::Device { device, pairs, json } => {
            let ch = super::kv_pairs(&pairs)?;
            let d = lim::device_of(&device);
            let out = lim::device_settings(&d, &ch)?;
            if json {
                let name = d.file_name().map(|f| f.to_string_lossy().into_owned());
                println!("{}", serde_json::json!({"device": name, "limits": out.into_iter().collect::<std::collections::BTreeMap<_, _>>()}));
            } else {
                for (k, v) in &out {
                    println!("{k:<10} {}", if v.is_empty() { "(host default)" } else { v });
                }
                if !ch.is_empty() {
                    println!("applies at the device's next start");
                }
            }
        }
        Cmd::Gate { device, owner, ttl, wait, json } => {
            let dev = lim::device_of(&device).display().to_string();
            // SAFETY: plain libc call
            let owner = owner.unwrap_or_else(|| unsafe { libc::getppid() } as i64);
            let say = |m: &str| eprintln!("{m}");
            return verdict(&dev, lim::gate_wait(&dev, owner, ttl, wait, true, if json { None } else { Some(&say) })?, json);
        }
        Cmd::Check { device, json } => {
            let dev = device.map(|d| lim::device_of(&d).display().to_string()).unwrap_or_default();
            return verdict(&dev, lim::try_gate(&dev, 0, 0.0, false)?, json);
        }
        Cmd::Release { device, owner } => lim::release(&lim::device_of(&device).display().to_string(), owner)?,
        Cmd::DeviceEnv { device } => lim::device_vars(&lim::device_of(&device)).iter().for_each(|(k, v)| println!("export {k}={v}")),
        Cmd::Status { json: true } => println!("{}", serde_json::to_string_pretty(&lim::status_now()?)?),
        Cmd::Status { json: false } => print!("{}", lim::status_now()?),
    }
    Ok(0)
}

fn verdict(dev: &str, why: Vec<String>, json: bool) -> Result<i32> {
    if json {
        println!("{}", serde_json::json!({"ok": why.is_empty(), "reasons": why}));
    } else if !why.is_empty() {
        let name = std::path::Path::new(dev).file_name().map_or("a device".into(), |f| f.to_string_lossy());
        eprintln!("x86sim: not booting {name}: {}", why.join("; "));
    }
    Ok(if why.is_empty() { 0 } else { EXIT_LIMIT })
}
