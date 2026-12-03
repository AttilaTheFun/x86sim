//! Apple's own simulator parts the phones run (SimulatorHID, CoreSimulatorBridge, ...): taken from the user's
//! Xcode.xip by `tools/applesim/extract-applesim.py` into `$XDG_DATA_HOME/x86sim/applesim` (X86SIM_APPLESIM
//! overrides), never committed or shipped. boot-a64.sh checks them with `x86sim-ctl applesim problem PLATFORM`.
use anyhow::Result;
use std::path::{Path, PathBuf};

/// tools/applesim/extract-applesim.py's FORMAT: an older tree counts as missing
const FORMAT: u64 = 1;
/// x86Sim's platform names and CoreSimulator's Platforms/<name>
const PLATFORMS: [(&str, &str); 4] = [("ios", "iphoneos"), ("tvos", "appletvos"), ("watchos", "watchos"), ("xros", "xros")];
const REQUIRED: [&str; 2] = ["Library/Frameworks/SimulatorHID.framework/SimulatorHID", "usr/libexec/CoreSimulatorBridge"];
pub const FIX: &str = "x86sim dev setup sdk --xip <Xcode.xip> (or x86sim account download-xcode)";

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("X86SIM_APPLESIM") {
        return PathBuf::from(d);
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share"));
    data.join("x86sim/applesim")
}

/// A platform's dir of them ("ios": .../Platforms/iphoneos)
pub fn platform_dir(platform: &str) -> PathBuf {
    let name = PLATFORMS.iter().find(|p| p.0 == platform).map_or(platform, |p| p.1);
    dir().join("Platforms").join(name)
}

/// Apple's SimulatorHID.framework for the platform (backboardd's SIMULATOR_HID_SYSTEM_MANAGER), when it is there
pub fn simulator_hid(platform: &str) -> Option<PathBuf> {
    let p = platform_dir(platform).join("Library/Frameworks/SimulatorHID.framework");
    p.join("SimulatorHID").is_file().then_some(p)
}

/// None when the parts are there, else why not and the fix. `platform` ("ios", ...): what a phone of it needs for input
/// (SimulatorHID; the boot leaves the Bridge out on its own when missing); None: every part of every platform.
pub fn problem(platform: Option<&str>) -> Option<String> {
    let d = dir();
    let stamp: Option<serde_json::Value> = std::fs::read(d.join("stamp.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let Some(stamp) = stamp else {
        return Some(format!("Apple's simulator parts (SimulatorHID, CoreSimulatorBridge) are not set up: {FIX}"));
    };
    if stamp.get("format").and_then(|v| v.as_u64()) != Some(FORMAT) {
        return Some(format!("Apple's simulator parts in {} are from an older x86Sim: {FIX}", d.display()));
    }
    let required = if platform.is_some() { &REQUIRED[..1] } else { &REQUIRED[..] };
    for (p, _) in PLATFORMS.iter().filter(|p| platform.is_none_or(|x| x == p.0)) {
        for r in required {
            if !platform_dir(p).join(r).exists() {
                return Some(format!("{} is missing for {p} in {}: {FIX}", r.rsplit('/').next().unwrap_or(r), d.display()));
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

/// Runs the extractor on an Xcode.xip (or Xcode.app / XcodeSystemResources.pkg) into `dir()`; members: other files
/// of the .xip (a path as in Xcode.app, where to write it) taken in the same read of the archive
pub fn extract(xip: &Path, members: &[(String, std::path::PathBuf)], say: &mut dyn FnMut(&str)) -> Result<()> {
    let script = crate::aot::repo_root().join("tools/applesim/extract-applesim.py");
    anyhow::ensure!(script.exists(), "{} is missing", script.display());
    let mut c = std::process::Command::new("python3");
    c.arg("-I").arg(&script).arg(xip).arg("--out").arg(dir());
    for (m, f) in members {
        c.arg("--member").arg(format!("{m}={}", f.display()));
    }
    let rc = crate::dev::stream(c, say)?;
    anyhow::ensure!(rc == 0, "extract-applesim.py failed (exit {rc})");
    Ok(())
}
