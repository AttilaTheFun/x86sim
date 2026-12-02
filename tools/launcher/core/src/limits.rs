//! Host resource limits (cli/libexec/limits.py, docs/LIMITS.md): how many devices run at once, the free memory and
//! load a boot needs, all devices' memory together, and each device's caps. limits.py is the one implementation (its
//! host-wide lock and claims are shared with boot-a64.sh, which every boot goes through); this calls it.
//! - `gate`: before the launcher / web hub / MCP / pool / CLI spawn boot-a64.sh, so a boot at a limit fails at once
//!   with the reason (or waits for room), instead of in the boot log. The claim it makes is taken over by that
//!   boot-a64.sh's own gate.
//! - the host-wide settings file, ~/.config/x86sim/limits.env (the web hub's Settings writes it; x86sim.env and the
//!   environment override it).
use crate::aot::repo_root;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// limits.py's exit status at a limit
pub const EXIT_LIMIT: i32 = 3;
/// how long the launcher's claim holds a slot for the boot-a64.sh it spawns, until that one's own gate takes it over
const CLAIM_TTL_S: u64 = 120;

/// Host-wide settings (limits.env): name, default, what it is (tooltips, MCP)
pub const GLOBAL: [(&str, &str, &str); 10] = [
    ("X86SIM_MAX_DEVICES", "0", "Devices running at once, from every entry point (0 = no limit)"),
    ("X86SIM_COUNT_WATCHES", "1", "A running Apple Watch counts toward the device limit (1) or not (0)"),
    ("X86SIM_MIN_FREE_MEM", "3G", "Free memory (MemAvailable) a boot needs, e.g. 5G (0 = off)"),
    ("X86SIM_MAX_LOAD", "2x", "1-minute load a boot must be under: 2x = twice the CPUs, or a number (0 = off)"),
    ("X86SIM_TOTAL_MEM_MAX", "", "Memory for all devices together (x86sim.slice MemoryMax), e.g. 24G (empty = none)"),
    ("X86SIM_MEM_MAX", "12G", "Default memory cap of each device (MemoryMax)"),
    ("X86SIM_CPU_QUOTA", "", "Default CPU cap of each device (CPUQuota), e.g. 400% = four cores (empty = none)"),
    ("X86SIM_CPU_WEIGHT", "40", "Default CPU weight of each device (desktop apps: 100)"),
    ("X86SIM_IO_MAX", "40M", "Default disk read/write cap of each device, bytes/s (0 = no scope at all)"),
    ("X86SIM_DEVICE_SWAP", "auto", "May devices swap: auto (only when every active swap is zram), on, off"),
];

fn script() -> PathBuf {
    repo_root().join("cli/libexec/limits.py")
}

fn run(args: &[&str]) -> Result<std::process::Output> {
    Command::new("python3").arg("-I").arg(script()).args(args).current_dir(repo_root()).stdin(std::process::Stdio::null()).output().context("running limits.py")
}

fn off() -> bool {
    std::env::var("X86SIM_LIMITS").is_ok_and(|v| v == "0")
}

/// Claims a slot for `device` to boot (owned by this process for CLAIM_TTL_S), waiting up to `wait_s` for room.
/// Err at a limit: "device limit: <reasons>".
pub fn gate(device: &Path, wait_s: u64) -> Result<()> {
    if off() {
        return Ok(());
    }
    let pid = std::process::id().to_string();
    let (ttl, wait) = ((CLAIM_TTL_S + wait_s).to_string(), wait_s.to_string());
    let d = device.to_string_lossy();
    let out = run(&["gate", &d, "--owner", &pid, "--ttl", &ttl, "--wait", &wait, "--json"])?;
    verdict(&out)
}

/// Would `device` (None: any device) be let through now? Claims nothing. Err with the reasons when not.
pub fn check(device: Option<&Path>) -> Result<()> {
    if off() {
        return Ok(());
    }
    let d = device.map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let mut a = vec!["check", "--json"];
    if !d.is_empty() {
        a.insert(1, &d);
    }
    verdict(&run(&a)?)
}

fn verdict(out: &std::process::Output) -> Result<()> {
    let v: Value = serde_json::from_slice(&out.stdout).with_context(|| format!("limits.py: {}", String::from_utf8_lossy(&out.stderr).trim()))?;
    if v["ok"].as_bool() == Some(true) {
        return Ok(());
    }
    let why: Vec<String> = v["reasons"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(String::from)).collect();
    anyhow::bail!("host limit reached: {}", why.join("; "))
}

/// The limits and what is in use (limits.py status --json)
pub fn status() -> Result<Value> {
    let out = run(&["status", "--json"])?;
    anyhow::ensure!(out.status.success(), "limits.py status: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(serde_json::from_slice(&out.stdout)?)
}

/// (free memory a boot needs in MB, devices that may still start: None = no device limit) from `status`
pub fn headroom(st: &Value) -> (f64, Option<usize>) {
    let l = &st["limits"];
    let floor = l["min_free_mb"].as_f64().unwrap_or(0.0);
    let max = l["max_devices"].as_u64().unwrap_or(0) as usize;
    let used = st["usage"]["devices"].as_u64().unwrap_or(0) as usize;
    (floor, (max > 0).then(|| max.saturating_sub(used)))
}

/// ~/.config/x86sim/limits.env (X86SIM_LIMITS_CONFIG overrides, as cli/lib/config.sh)
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("X86SIM_LIMITS_CONFIG").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("x86sim/limits.env")
}

/// A value that is safe in a sourced sh file and in systemd properties
pub fn valid_value(v: &str) -> bool {
    v.len() <= 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || "%.-_".contains(c))
}

/// The settings in limits.env (only the GLOBAL names; others are kept as they are on save)
pub fn load_config() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(config_path()).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| GLOBAL.iter().any(|g| g.0 == *k))
        .map(|(k, v)| (k.to_string(), v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()))
        .collect()
}

/// Sets (Some) or removes (None / "") settings in limits.env; other lines stay
pub fn save_config(changes: &BTreeMap<String, Option<String>>) -> Result<()> {
    for (k, v) in changes {
        anyhow::ensure!(GLOBAL.iter().any(|g| g.0 == k), "{k} is not a limits setting");
        if let Some(v) = v {
            anyhow::ensure!(valid_value(v), "{k}: {v:?} is not a size, number or percentage");
        }
    }
    let p = config_path();
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let mut lines: Vec<String> = old.lines().filter(|l| !l.trim().split_once('=').is_some_and(|(k, _)| changes.contains_key(k))).map(String::from).collect();
    if lines.is_empty() {
        lines.push("# x86Sim host-wide resource limits (docs/LIMITS.md); x86sim.env and the environment override them".into());
    }
    for (k, v) in changes {
        if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
            lines.push(format!("{k}={v}"));
        }
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension("env.tmp");
    std::fs::write(&tmp, lines.join("\n") + "\n")?;
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert!(valid_value("5G") && valid_value("400%") && valid_value("2x") && valid_value("1.5x") && valid_value(""));
        assert!(!valid_value("5G; rm -rf /") && !valid_value("$(id)") && !valid_value("a b"));
    }

    #[test]
    fn config_roundtrip() {
        let dir = PathBuf::from(std::env::var("HOME").unwrap()).join("scratch").join(format!("x86sim-limits-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("limits.env");
        std::fs::write(&p, "# mine\nX86SIM_MAX_DEVICES=2\nOTHER=1\n").unwrap();
        // SAFETY: this test alone sets this variable
        unsafe { std::env::set_var("X86SIM_LIMITS_CONFIG", &p) };
        assert_eq!(load_config().get("X86SIM_MAX_DEVICES").map(String::as_str), Some("2"));
        let mut c = BTreeMap::new();
        c.insert("X86SIM_MAX_DEVICES".to_string(), Some("3".to_string()));
        c.insert("X86SIM_MIN_FREE_MEM".to_string(), Some("5G".to_string()));
        save_config(&c).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("# mine") && text.contains("OTHER=1") && text.contains("X86SIM_MAX_DEVICES=3") && !text.contains("X86SIM_MAX_DEVICES=2"));
        c.clear();
        c.insert("X86SIM_MIN_FREE_MEM".to_string(), None);
        save_config(&c).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("MIN_FREE"));
        c.insert("X86SIM_MAX_LOAD".to_string(), Some("1; id".to_string()));
        assert!(save_config(&c).is_err());
        c.clear();
        c.insert("PATH".to_string(), Some("x".to_string()));
        assert!(save_config(&c).is_err());
        unsafe { std::env::remove_var("X86SIM_LIMITS_CONFIG") };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
