//! ship: flutter-build's release Runner.app for the App Store: the build keys stamped, signed with an Apple
//! Distribution identity and an App Store profile (or the local TEST identity without ASC_KEY_ID), packed, validated
//! offline, uploaded to TestFlight with --upload. The App Store Connect record must exist once for the bundle id
//! (docs/NO-XCODE.md). Account: ASC_KEY_ID, ASC_ISSUER_ID, ASC_KEY_PATH; BUILD_NUMBER (default UTC yyyymmddHHMM);
//! ASC_ENTITLEMENTS_PATH (capability entitlements); XCODE_VERSION / XCODE_BUILD.
use super::{home, run_cmd, tmp};
use crate::exit::Exit;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::process::Command;

/// The App Store steps of `x86sim dev ship` (asc.py stamp / identity / test-identity / validate / upload). Integration:
/// the ship delegate's dev::ship::{stamp, sign, validate, asc} in process.
fn asc(args: &[&std::ffi::OsStr]) -> Result<()> {
    let h = super::super::home();
    let darwin = std::env::var_os("DARWIN_SDK").filter(|v| !v.is_empty()).unwrap_or_else(|| home().into());
    let env = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
    run_cmd(
        Command::new(h.join("pymobile3-venv/bin/python"))
            .arg(super::super::fork_dir().join("tools/asc.py"))
            .args(args)
            .env("PATH", path()?)
            .env("DARWIN_SDK", darwin)
            .env("XCODE_VERSION", env("XCODE_VERSION", "27.0"))
            .env("XCODE_BUILD", env("XCODE_BUILD", "27A266a")),
    )
}

/// ~/.local/bin (rcodesign, ipsw) first on PATH
fn path() -> Result<std::ffi::OsString> {
    let p = std::env::var_os("PATH").unwrap_or_default();
    Ok(std::env::join_paths(std::iter::once(super::super::home().join(".local/bin")).chain(std::env::split_paths(&p)))?)
}

fn set(k: &str) -> bool {
    std::env::var_os(k).is_some_and(|v| !v.is_empty())
}

pub fn ship(app: &Path, upload: bool) -> Result<i32> {
    let app = std::fs::canonicalize(app).unwrap_or_else(|_| app.to_path_buf());
    let out = app.join("build/ios-sdkfree/release");
    let bundle = out.join("Runner.app");
    ensure!(bundle.is_dir(), Exit(1, format!("no {}: run x86sim dev nosdk flutter-build first", bundle.display())));
    if !set("ASC_KEY_ID") {
        eprintln!("warning: no ASC_KEY_ID: signing with the TEST identity (Apple rejects it)");
    }

    println!("== 1. App Store Info.plist keys and Mach-O sdk");
    let build = std::env::var("BUILD_NUMBER").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        crate::xctest::strftime(t as f64, "%Y%m%d%H%M", true)
    });
    asc(&["stamp".as_ref(), bundle.as_os_str(), build.as_ref()])?;

    println!("== 2. Distribution identity and signature");
    if !set("ASC_ENTITLEMENTS_PATH") {
        eprintln!("warning: ASC_ENTITLEMENTS_PATH is not set: signing WITHOUT the Sign in with Apple, push (aps-environment) and Associated Domains entitlements — the capability entitlements come only from that file, never from the provisioning profile");
    }
    let sign = out.join("ship-signing");
    asc(&[if set("ASC_KEY_ID") { "identity" } else { "test-identity" }.as_ref(), bundle.as_os_str(), sign.as_os_str()])?;
    let ent = sign.join("entitlements.plist");
    let d: plist::Dictionary = plist::from_file(&ent).with_context(|| ent.display().to_string())?;
    let team = d.get("com.apple.developer.team-identifier").and_then(|v| v.as_string()).context("no com.apple.developer.team-identifier in the entitlements")?;
    ensure!(team.len() == 10 && team.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()), Exit(1, format!("team id '{team}' is not a bare 10-character team id")));
    // inside out: the frameworks first, so the app seals signed nested code
    let rc = |extra: &[&std::ffi::OsStr], what: &Path| -> Result<()> {
        run_cmd(
            Command::new("rcodesign")
                .env("PATH", path()?)
                .arg("sign")
                .arg("--pem-file")
                .arg(sign.join("key.pem"))
                .arg("--certificate-der-file")
                .arg(sign.join("cert.der"))
                .args(["--team-name", team])
                .args(extra)
                .arg(what),
        )
    };
    let mut fws: Vec<_> = std::fs::read_dir(bundle.join("Frameworks")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "framework")).collect();
    fws.sort();
    for f in fws {
        rc(&[], &f)?;
    }
    rc(&["--entitlements-xml-file".as_ref(), ent.as_os_str()], &bundle)?;

    println!("== 3. Package");
    let ipa = out.join("Runner-store.ipa");
    let stage = tmp("x86sim-nosdk-ship")?;
    std::fs::create_dir(stage.0.join("Payload"))?;
    run_cmd(Command::new("cp").arg("-a").arg(&bundle).arg(stage.0.join("Payload/")))?;
    let _ = std::fs::remove_file(&ipa);
    run_cmd(Command::new("zip").arg("-qry").arg(&ipa).arg("Payload").current_dir(&stage.0))?;
    println!("wrote {}", ipa.display());

    println!("== 4. Offline App Store validation");
    asc(&["validate".as_ref(), ipa.as_os_str()])?;
    if upload {
        if !set("ASC_KEY_ID") {
            bail!(Exit(1, "--upload needs ASC_KEY_ID, ASC_ISSUER_ID, ASC_KEY_PATH".into()));
        }
        println!("== 5. Upload");
        asc(&["upload".as_ref(), ipa.as_os_str()])?;
    }
    Ok(0)
}
