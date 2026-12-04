//! Building a project for a simulator, by kind (project.rs detects it): xtool apps (xtool.rs; a Kotlin Multiplatform
//! app's shared framework first: kmp.rs), Rust (rust.rs) and .NET for iOS (dotnet.rs) in-process; Flutter's device
//! builds (flutter.rs). The Xcode-built kinds (Xcode projects, their generators, the shells and engines, React Native /
//! Expo) still run the fork's build-project until their port lands (`fork`).
pub mod dotnet;
pub mod flutter;
pub mod kmp;
pub mod rust;
pub mod xtool;

use super::project::{Kind, Project};
use super::{fork_dir, stream};
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::process::Command;

pub type Say<'a> = &'a mut dyn FnMut(&str);

/// Runs a step with its output passed to `say`; a failure ends the build ("WHAT failed (exit N)")
pub fn step(c: Command, what: &str, say: Say) -> Result<()> {
    let rc = stream(c, say)?;
    anyhow::ensure!(rc == 0, "{what} failed (exit {rc})");
    Ok(())
}

/// DIRS first on the command's PATH (dev::env()'s PATH after them)
pub fn path_first(c: &mut Command, dirs: &[PathBuf]) {
    let cur = c.get_envs().find(|(k, _)| *k == "PATH").and_then(|(_, v)| v.map(|v| v.to_os_string())).or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    let mut v: Vec<PathBuf> = dirs.to_vec();
    v.extend(std::env::split_paths(&cur));
    c.env("PATH", std::env::join_paths(v).unwrap_or(cur));
}

/// The simulator target triple of a platform
pub fn triple(platform: &str) -> String {
    match platform {
        "tvos" | "watchos" | "xros" => format!("arm64-apple-{platform}-simulator"),
        _ => "arm64-apple-ios-simulator".into(),
    }
}

/// Builds P for PLATFORM (a simulator; DEVICE: an unsigned device build, for the kinds that make one); the .app
pub fn build(p: &Project, platform: &str, device: bool, release: bool, say: Say) -> Result<PathBuf> {
    let d = &p.dir;
    match p.kind {
        Kind::Flutter if device => return flutter::build(d, &[], false, say),
        Kind::Flutter => bail!("{}: Flutter apps build for real iPhones only (x86sim dev flutter build, device, ship); simulator builds need an xtool project", d.display()),
        Kind::Swiftpm => bail!("{}: a SwiftPM package without xtool.yml (add one: `version: 1` and `bundleID: com.you.App`)", d.display()),
        k if k.is_xcode() || k.is_shell() || k.is_js() || k == Kind::Bazel => return fork(p, platform, device, release, say),
        Kind::Dotnet | Kind::Rust if platform != "ios" => {
            bail!("{}: {} apps build for iOS phones only; this phone runs {platform}", d.display(), if p.kind == Kind::Rust { "Rust" } else { ".NET for iOS" })
        }
        Kind::Xtool if device => bail!("{}: device builds of xtool apps: x86sim dev device / ship", d.display()),
        _ => {}
    }
    let t = triple(platform);
    say(&format!("== build {} for {t} ({})", p.name, if release { "release" } else { "debug" }));
    match p.kind {
        Kind::Rust => rust::build(d, device, release, say),
        Kind::Dotnet => dotnet::build(d, device, release, say),
        _ if kmp::gradle_root(d).is_some() => kmp::build(d, &t, release, say),
        _ => xtool::build(d, &t, release, say),
    }
}

/// The fork's build-project for the kinds R7-f ports (Xcode projects and generators, shells, React Native / Expo):
/// its output passed through, the .app of its last `app: ` line, else its `error: ` line
fn fork(p: &Project, platform: &str, device: bool, release: bool, say: Say) -> Result<PathBuf> {
    let mut c = super::command("python3");
    c.arg("-I").arg(fork_dir().join("tools/build-project")).arg(&p.dir).args(["--kind", p.kind.as_str(), "--platform", platform]);
    c.arg(if device { "--device" } else { "--simulator" }).env("OAD_SETUP_HINT", "x86sim dev setup {}").current_dir(&p.dir);
    if release {
        c.arg("--release");
    }
    let (mut app, mut err) = (None, None);
    let rc = stream(c, &mut |l: &str| {
        if let Some(a) = l.strip_prefix("app: ") {
            app = Some(PathBuf::from(a.trim()));
        } else if let Some(e) = l.strip_prefix("error: ") {
            err = Some(e.trim().to_string());
        }
        say(l);
    })?;
    if rc != 0 {
        bail!("{}", err.unwrap_or_else(|| format!("build failed (exit {rc})")));
    }
    app.context("the build named no .app")
}

/// dev_home()/shims/NAME with the wrappers of TOOLS and the xcrun of that dir (xcrun@dotnet for "dotnet", ...),
/// which callers find there on PATH
pub fn shim_dir(name: &'static str, tools: &[&str]) -> Result<PathBuf> {
    let dir = super::tools::dirs(super::tools::Place::Shims(name)).remove(0);
    for t in tools {
        super::tools::write_wrapper(&dir, t)?;
    }
    super::tools::shim_path(name, "xcrun").with_context(|| format!("no xcrun for the {name} shims"))?;
    Ok(dir)
}
