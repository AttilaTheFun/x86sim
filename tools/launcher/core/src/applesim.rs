//! Apple's own simulator parts the phones run (SimulatorHID, CoreSimulatorBridge, ...): taken from the user's
//! Xcode.xip by `tools/applesim/extract-applesim.py` into `$XDG_DATA_HOME/x86sim/applesim` (X86SIM_APPLESIM
//! overrides), never committed or shipped. cli/lib/applesim.py is the boot's side of the same checks.
use anyhow::Result;
use std::path::{Path, PathBuf};

/// tools/applesim/extract-applesim.py's FORMAT: an older tree counts as missing
const FORMAT: u64 = 1;
const PLATFORMS: [&str; 4] = ["iphoneos", "appletvos", "watchos", "xros"];
const REQUIRED: [&str; 2] = ["Library/Frameworks/SimulatorHID.framework/SimulatorHID", "usr/libexec/CoreSimulatorBridge"];
pub const FIX: &str = "x86sim dev setup sdk --xip <Xcode.xip> (or x86sim account download-xcode)";

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("X86SIM_APPLESIM") {
        return PathBuf::from(d);
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share"));
    data.join("x86sim/applesim")
}

/// None when every platform's parts are there, else why not
pub fn problem() -> Option<String> {
    let d = dir();
    let stamp: Option<serde_json::Value> = std::fs::read(d.join("stamp.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let Some(stamp) = stamp else {
        return Some(format!("not set up ({} has none)", d.display()));
    };
    if stamp.get("format").and_then(|v| v.as_u64()) != Some(FORMAT) {
        return Some(format!("{} is from an older x86Sim", d.display()));
    }
    for p in PLATFORMS {
        for r in REQUIRED {
            if !d.join("Platforms").join(p).join(r).exists() {
                return Some(format!("{} is missing Platforms/{p}/{r}", d.display()));
            }
        }
    }
    None
}

/// CoreSimulator's version the parts came from, when they are there
pub fn version() -> Option<String> {
    let b = std::fs::read(dir().join("stamp.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
    v.get("coresimulator").and_then(|s| s.as_str()).map(String::from)
}

/// Runs the extractor on an Xcode.xip (or Xcode.app / XcodeSystemResources.pkg) into `dir()`
pub fn extract(xip: &Path, say: &mut dyn FnMut(&str)) -> Result<()> {
    let script = crate::aot::repo_root().join("tools/applesim/extract-applesim.py");
    anyhow::ensure!(script.exists(), "{} is missing", script.display());
    let mut c = std::process::Command::new("python3");
    c.arg("-I").arg(&script).arg(xip).arg("--out").arg(dir());
    let rc = crate::dev::stream(c, say)?;
    anyhow::ensure!(rc == 0, "extract-applesim.py failed (exit {rc})");
    Ok(())
}
