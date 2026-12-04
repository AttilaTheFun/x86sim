//! x86sim dev: build apps on Linux and run them on x86Sim's phones. The logic is x86sim_core::dev, shared with the MCP
//! server and the hub.
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use x86sim_core::dev::{self, setup};

const USAGE: &str = "usage: x86sim dev <command> [args]

Toolchain (Swift, xtool, the iOS SDK; nothing needs root)
  status [--json]      every piece: Swift, xtool, SDK, device tools, and a running setup job
  setup [STEP] [--mode full|no-xcode] [--xip Xcode.xip] [--bg]
                       STEP: all (default: Swift if missing, then the installer), swift (swift.org's toolchain into
                       ~/.local/share/x86sim-dev), toolchain (xtool, rcodesign, ipsw, pymobiledevice3; the SDK too with
                       --xip; --mode no-xcode: the sysroot from a connected iPhone, or Apple's iOS update with
                       --ipsw[=BUILD] [--device MODEL]), sdk --xip PATH, repair (after a Swift swap), verify (build a
                       new app end to end),
                       lldb (the Swift toolchain's lldb for x86sim debug: a private libpython, about 75 MB; also
                       done on the first x86sim debug), xcode [VERSION] [--dir D] [--delete-xip] (download Xcode.xip
                       with the Apple Account sign-in, then the SDK from it: x86sim account download-xcode),
                       cocoapods (a pinned user-local Ruby and CocoaPods for React
                       Native / Expo apps and Flutter plugins with a Podfile, about 70 MB), swiftbuild (Apple's Swift
                       Build for Xcode projects and xcodebuild, about 220 MB), carthage (Carthage built here from
                       source, for apps with a Cartfile), xcodegen (XcodeGen, for a project.yml), tuist (Tuist's
                       ProjectDescription for Linux, for a Tuist Project.swift; needs xcodegen), rust (the iOS targets
                       for rustup), dotnet (.NET for iOS: its own SDK, the iOS workload, about 1.5 GB), flutter
                       (Flutter's iOS gen_snapshot built for Linux from the Dart SDK, about 7 GB: Flutter apps).
                       The mode (full or no-xcode) is remembered for later runs.
                       --bg runs it in the background (the launcher's Develop page and MCP dev_status show it)
  job [--follow|--cancel]
                       the background setup job: its step and log
  auth                 xtool auth: Apple ID sign-in (interactive), for installs on a real iPhone
  env                  shell exports for using xtool / swift directly (eval \"$(x86sim dev env)\")

Projects (DIR defaults to the current directory)
  new NAME [PARENT]    a new SwiftUI app (xtool new), for every platform x86Sim runs
  projects [--json]    recent projects
  build [DIR] [--phone P | --platform ios|tvos|watchos|xros] [--release]
                       simulator build (xtool, laid out as Xcode does; for a React Native / Expo app: npm install, expo
                       prebuild, pod install and the CocoaPods workspace, built on Linux; for an .xcodeproj /
                       .xcworkspace: Swift Build, scheme $XCODE_SCHEME or the project's name); the .app's path is the
                       last line
  run [DIR] [--phone P] [--start] [--release] [--no-build] [-- APP ARGS]
                       build for the phone's platform, install and launch it (--start: boot the phone if off)
  test [DIR] [--phone P] [--start] [--secs N] [--shot OUT.png]
                       run, wait N s (default 10), check it still runs, take a screenshot; exit 1 if it died
  test --xctest [DIR] [--phone P] [-- x86sim test OPTIONS]
                       the package's XCTest / Swift Testing tests: swift build --build-tests for the phone's
                       simulator, run in the phone by `x86sim test --spm` (per-test results, junit.xml; exit 1 if one
                       failed). App-hosted and UI test bundles come from Xcode: see docs/TESTING.md

Real devices and publishing (run in DIR)
  device [DIR] [--lldb|--attach [--sudo]] [--network] [-u UDID]
                       build, icon, sign, install and launch on a USB iPhone (xtool); --lldb / --attach: LLDB on
                       it (Swift p/po; LLDB_CMDS, LLDB_LOAD_LEVEL, LLDB_PYTHONHOME, LLDB_PLAIN); a React Native /
                       Expo app: a Release device build installed with xtool; a Flutter app: x86sim dev flutter build
                       --install (ARGS: KEY=VALUE dart defines)
  device [DIR] --rsd HOST PORT PKG | --over-tailnet HOST PKG [--console [SECS]] [--symbolicate [DIR]]
                       a signed .app / .ipa through an RSD address or over the tailnet (iOS 27, sudo): install,
                       launch, stream its console, pull its crash reports symbolicated
  device tailnet-pair | tailnet HOST [--hold S] | symbolicate REPORT.ips [--binary MACHO]... | lldb-shadow
                       pair once over USB for the tailnet; a held tunnel (prints RSD HOST PORT); a crash report
                       symbolicated; the Swift-expression lldb
  ship [DIR] [--upload] [--xcarchive [PATH]] | --device [TEAMID] | --simulator
                       an App Store .ipa: built, signed (the local TEST identity unless ASC_KEY_ID is set), validated
                       offline, --upload to TestFlight; --device / --simulator: the app laid out for an install
                       (a Flutter app: x86sim dev flutter ship)
  ship validate IPA | upload IPA | publish IPA|APP NOTES.json | xcarchive APP [-o OUT] | provision-dev --bundle-id ID...
       | sign-dev APP OUT.ipa | fill-team-prefix --team T|--profile P|--from-xtool-auth BUNDLE... | stamp | stamp-sdk
       | frameworks | identity | given-identity | test-identity | appintents
                       one step on its own (x86sim dev ship --help)
  flutter build [--install] [DIR] [KEY=VALUE ...] | flutter ship [--upload] [DIR]
                       a Flutter app for a real iPhone: build/ios-linux/Runner.ipa (unsigned) and dSYMs, --install
                       with xtool; ship: signed for the App Store (as x86sim dev ship), validated, --upload (env:
                       x86sim dev flutter build --help; x86sim dev setup flutter first)
  ship-mac [DIR] [--notarize] | ship-mac [DIR] provision [ENTITLEMENTS] [--force]
                       the SwiftPM package's macOS .app (extensions, nibs, icon) signed with Developer ID (else ad
                       hoc) and zipped, --notarize: notarized and stapled; provision: its Developer ID profiles
  nosdk CMD [ARGS]     the no-Xcode mode's builds for a real iPhone (setup --mode no-xcode; docs/NO-XCODE.md): cc,
                       rncc, swiftc, swiftui-build, flutter-build [--debug] APP, ship [--upload] APP, rn-build, rn-js,
                       chk-undef, dumpgen, fixplist, setmin (`x86sim dev nosdk help`); the same as cc.sh, swiftc.sh,
                       flutter-build.sh, ... under ~/.local/share/omarchy-apple-dev/sdk-free
  convert APP.xcodeproj [--target T] [--out DIR] [--configuration NAME] [--bundle-id ID]
                       an Xcode project as an xtool package (Package.swift, xtool.yml, Info.plist, Sources/ links;
                       default DIR: <project dir>/omarchy-xtool)
  xtool ARGS           xtool itself, with the toolchain's PATH
  pod [DIR] ARGS       CocoaPods (x86sim dev setup cocoapods) in DIR, e.g. x86sim dev pod ios install
  metro [DIR] [--stop] Metro for a React Native / Expo app (run starts it for Debug builds; it serves edits by
                       Fast Refresh until stopped)
  reload               reload the JavaScript of the apps connected to Metro (r in Metro's terminal)
  path                 the dev toolchain's own files (tools/dev)";

fn take_opt(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    if i + 1 >= args.len() {
        return None;
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Some(v)
}

fn take_flag(args: &mut Vec<String>, name: &str) -> bool {
    match args.iter().position(|a| a == name) {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    }
}

/// The first argument when it is a directory (the project), else the current directory
fn take_dir(args: &mut Vec<String>) -> PathBuf {
    if args.first().is_some_and(|a| !a.starts_with('-') && Path::new(a).is_dir()) {
        PathBuf::from(args.remove(0))
    } else {
        PathBuf::from(".")
    }
}

fn print(l: &str) {
    println!("{l}");
}

fn state_mark(s: &str) -> &'static str {
    match s {
        "ok" => "ok     ",
        "warn" => "check  ",
        "stale" => "update ",
        _ => "missing",
    }
}

fn exec(mut c: std::process::Command) -> ExitCode {
    match c.status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("x86sim dev: {e}");
            ExitCode::from(1)
        }
    }
}

pub fn main(mut args: Vec<String>) -> ExitCode {
    if args.is_empty() || matches!(args[0].as_str(), "help" | "-h" | "--help") {
        println!("{USAGE}");
        return if args.is_empty() { ExitCode::from(2) } else { ExitCode::SUCCESS };
    }
    let cmd = args.remove(0);
    if cmd == "nosdk" {
        // its own command line (clang's and swiftc's arguments pass through whole)
        return ExitCode::from(x86sim_core::exit::report(dev::nosdk::run(args.into_iter().map(Into::into).collect())).clamp(0, 255) as u8);
    }
    match run(&cmd, args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("x86sim dev {cmd}: {e:#}");
            ExitCode::from(1)
        }
    }
}

fn run(cmd: &str, mut args: Vec<String>) -> anyhow::Result<ExitCode> {
    // app arguments after `--`
    let app_args: Vec<String> = match args.iter().position(|a| a == "--") {
        Some(i) => {
            let rest = args.split_off(i);
            rest[1..].to_vec()
        }
        None => vec![],
    };
    Ok(match cmd {
        "status" => {
            let st = dev::status();
            if take_flag(&mut args, "--json") {
                x86sim_core::json::print(&st)?;
            } else {
                for p in &st.pieces {
                    println!("{} {:<18} {}", state_mark(p.state), p.title, p.detail);
                    if !p.fix.is_empty() {
                        println!("        -> {}", p.fix);
                    }
                }
                println!("mode: {}", if st.mode.is_empty() { "(not chosen yet: full)" } else { &st.mode });
                println!("simulator builds: {}   real devices: {}", if st.ready_sim { "ready" } else { "not ready" }, if st.ready_device { "ready" } else { "not ready" });
                if let Some(j) = &st.job {
                    println!("setup job {}: {} {}", j.kind, if j.running { "running".to_string() } else { format!("finished, exit {}", j.rc.unwrap_or(-1)) }, j.step);
                }
            }
            ExitCode::SUCCESS
        }
        "setup" => {
            let bg = take_flag(&mut args, "--bg");
            let kind = if args.first().is_some_and(|a| !a.starts_with('-')) { args.remove(0) } else { "all".into() };
            if bg {
                let j = dev::start_job(&kind, &args)?;
                println!("setup {} started (pid {}); follow it: x86sim dev job --follow   log: {}", j.kind, j.pid, j.log.display());
                return Ok(ExitCode::SUCCESS);
            }
            let mode = take_opt(&mut args, "--mode");
            // the no-Xcode sysroot's source: Apple's iOS update (latest or a build) for a device model
            if let Some(d) = take_opt(&mut args, "--device") {
                std::env::set_var("SDKFREE_DEVICE", d);
            }
            if let Some(i) = args.iter().position(|a| a == "--ipsw" || a.starts_with("--ipsw=")) {
                let a = args.remove(i);
                std::env::set_var("SDKFREE_IPSW", a.strip_prefix("--ipsw=").unwrap_or("auto"));
            }
            let xip = take_opt(&mut args, "--xip").map(PathBuf::from).or_else(|| std::env::var_os("XCODE_XIP").map(PathBuf::from));
            if let Some(x) = &xip {
                let mut s = dev::load_settings();
                s.xip = x.to_string_lossy().into_owned();
                let _ = dev::save_settings(&s);
            }
            let mut say = print;
            let rc = match kind.as_str() {
                "swift" => {
                    dev::install_swift(&mut say)?;
                    0
                }
                "toolchain" | "sdk" | "all" => {
                    if kind == "sdk" {
                        anyhow::ensure!(xip.is_some() || mode.as_deref() == Some("no-xcode"), "setup sdk needs --xip /path/to/Xcode.xip (or --mode no-xcode)");
                    }
                    if dev::swift().is_none() {
                        println!("== swift (none on PATH: swift.org's {} into {})", dev::SWIFT_VERSION, dev::dev_home().display());
                        dev::install_swift(&mut say)?;
                    }
                    let rc = dev::run_installer(mode.as_deref(), xip.as_deref(), false, &mut say)?;
                    let st = dev::status();
                    if kind == "all" && st.ready_sim {
                        dev::verify(&mut say)?;
                        println!("== verified: a new app builds for the simulator");
                        // the Swift lldb for x86sim debug: optional (x86sim debug falls back to /usr/bin/lldb)
                        if dev::setup_lldb(&mut say).unwrap_or(1) != 0 {
                            println!("the Swift lldb is not set up (x86sim dev setup lldb shows why): x86sim debug uses /usr/bin/lldb");
                        }
                    }
                    if rc != 0 && st.pieces.iter().any(|p| p.id == "sdk" && p.state != "ok") && st.pieces.iter().any(|p| p.id == "xtool" && p.state != "missing") {
                        println!("toolchain ready except the iOS SDK: x86sim dev setup sdk --xip /path/to/Xcode.xip");
                    }
                    rc
                }
                "repair" => dev::run_installer(mode.as_deref(), xip.as_deref(), true, &mut say)?,
                // Download Xcode with the Apple Account sign-in (x86sim account download-xcode; the launcher's Develop page)
                "xcode" => {
                    let o = x86sim_core::account::GetXcode {
                        dir: take_opt(&mut args, "--dir").map(PathBuf::from),
                        setup_sdk: !take_flag(&mut args, "--no-setup"),
                        devicetypes: !take_flag(&mut args, "--no-devicetypes"),
                        update_devicetypes: take_flag(&mut args, "--update-devicetypes"),
                        delete_xip: take_flag(&mut args, "--delete-xip"),
                        version: args.first().filter(|a| !a.starts_with('-')).cloned(),
                    };
                    x86sim_core::account::get_xcode(&o, &mut say)?;
                    0
                }
                "lldb" => dev::setup_lldb(&mut say)?,
                "cocoapods" => setup::pods::install(&mut say)?,
                "swiftbuild" => setup::swiftbuild::install(&mut say)?,
                "rust" => setup::rust::install(&mut say)?,
                "dotnet" => setup::dotnet::install(&mut say)?,
                "flutter" => setup::flutter::install(&mut say)?,
                k if setup::gen::is_tool(k) => setup::gen::install(k, &mut say)?,
                "verify" => {
                    let app = dev::verify(&mut say)?;
                    println!("== verified: {}", app.display());
                    0
                }
                k => anyhow::bail!("unknown step {k}: {}", setup::job::STEPS.join(", ")),
            };
            ExitCode::from(rc.clamp(0, 255) as u8)
        }
        "job" => {
            if take_flag(&mut args, "--cancel") {
                dev::cancel_job()?;
                println!("cancelled");
                return Ok(ExitCode::SUCCESS);
            }
            let follow = take_flag(&mut args, "--follow") || take_flag(&mut args, "-f");
            let Some(j) = dev::job() else {
                println!("no setup job yet");
                return Ok(ExitCode::SUCCESS);
            };
            if follow {
                let mut c = std::process::Command::new("tail");
                c.args(["-n", "+1", "-F", "--pid"]).arg(j.pid.to_string()).arg(&j.log);
                exec(c);
            } else {
                print!("{}", dev::tail_bytes(&j.log, 4000));
            }
            let j = dev::job().unwrap_or(j);
            println!("-- setup {}: {} ({})", j.kind, if j.running { "running".to_string() } else { format!("finished, exit {}", j.rc.unwrap_or(-1)) }, j.step);
            ExitCode::from(if j.running { 0 } else { j.rc.unwrap_or(1).clamp(0, 255) as u8 })
        }
        "new" => {
            anyhow::ensure!(!args.is_empty(), "new NAME [PARENT]");
            let name = args.remove(0);
            let parent = args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
            let d = dev::new_project(&name, &parent.canonicalize().unwrap_or(parent.clone()), &mut |l| println!("{l}"))?;
            dev::remember(&d, None);
            println!("{}", d.display());
            ExitCode::SUCCESS
        }
        "projects" => {
            let r = dev::recent();
            if take_flag(&mut args, "--json") {
                x86sim_core::json::print(&dev::Projects { projects: r, ..Default::default() })?;
            } else {
                for p in r {
                    println!("{:<20} {:<8} {:<32} {}", p.name, p.kind, p.bundle_id, p.dir.display());
                }
            }
            ExitCode::SUCCESS
        }
        "build" => {
            let phone = take_opt(&mut args, "--phone");
            let platform = take_opt(&mut args, "--platform");
            let release = take_flag(&mut args, "--release");
            let dir = take_dir(&mut args);
            let platform = match (platform, phone) {
                (Some(p), _) => p,
                (None, Some(ph)) => dev::pick_phone(Some(&ph))?.platform,
                (None, None) => "ios".into(),
            };
            let app = dev::build(&dir, &dev::BuildOpts { platform, release }, &mut |l| eprintln!("{l}"))?;
            println!("{}", app.display());
            ExitCode::SUCCESS
        }
        "test" if take_flag(&mut args, "--xctest") => {
            // XCTest bundles of a Swift package, run by x86sim test --spm (x86sim ctl test, core xctest/)
            let phone = take_opt(&mut args, "--phone");
            let dir = take_dir(&mut args);
            anyhow::ensure!(args.is_empty(), "unexpected arguments: {} (x86sim test options go after --)", args.join(" "));
            let inst = dev::pick_phone(phone.as_deref())?;
            let dir = dir.canonicalize().unwrap_or(dir);
            let mut c = dev::command(x86sim_core::aot::bin());
            c.env("X86SIM_DEVICE", &inst.dir).args(["ctl", "test"]).arg("--spm").arg(&dir).args(&app_args);
            exec(c)
        }
        "run" | "test" => {
            let phone = take_opt(&mut args, "--phone");
            let secs: u64 = take_opt(&mut args, "--secs").and_then(|s| s.parse().ok()).unwrap_or(10);
            let shot = take_opt(&mut args, "--shot").map(PathBuf::from);
            let o = dev::RunOpts { release: take_flag(&mut args, "--release"), start: take_flag(&mut args, "--start"), no_build: take_flag(&mut args, "--no-build"), args: app_args };
            let dir = take_dir(&mut args);
            anyhow::ensure!(args.is_empty(), "unexpected arguments: {} (app arguments go after --)", args.join(" "));
            let inst = dev::pick_phone(phone.as_deref())?;
            if cmd == "run" {
                let r = dev::run(&dir, &inst, &o, &mut |l| println!("{l}"))?;
                println!("== {} running on {} ({:.0} s)", r.bundle_id, r.phone, r.secs);
                ExitCode::SUCCESS
            } else {
                let t = dev::smoke_test(&dir, &inst, &o, secs, shot.as_deref(), &mut |l| println!("{l}"))?;
                println!(
                    "== {}: {}",
                    if t.passed { "PASS" } else { "FAIL" },
                    if t.passed { format!("{} still running after {secs} s", t.run.bundle_id) } else { format!("{} not running after {secs} s", t.run.bundle_id) }
                );
                ExitCode::from(if t.passed { 0 } else { 1 })
            }
        }
        "device" => {
            let dir = take_dir(&mut args);
            args.extend(app_args);
            ExitCode::from(x86sim_core::exit::report(dev::device::main(&dir, &args).map(|_| 0)).clamp(0, 255) as u8)
        }
        "ship" | "ship-mac" => {
            let dir = take_dir(&mut args);
            args.extend(app_args);
            // in this process, on the terminal
            let r = if cmd == "ship" { dev::ship::main(&dir, &args) } else { dev::shipmac::main(&dir, &args) };
            ExitCode::from(x86sim_core::exit::report(r).clamp(0, 255) as u8)
        }
        "flutter" => {
            args.extend(app_args);
            ExitCode::from(x86sim_core::exit::report(dev::flutter::main(&args)).clamp(0, 255) as u8)
        }
        "convert" => {
            args.extend(app_args);
            ExitCode::from(dev::convert::cli(&args).clamp(0, 255) as u8)
        }
        "auth" | "xtool" => {
            let mut c = dev::command(dev::which("xtool").unwrap_or_else(|| PathBuf::from("xtool")));
            if cmd == "auth" {
                c.arg("auth");
            }
            c.args(&args).args(&app_args);
            exec(c)
        }
        "pod" => {
            let dir = take_dir(&mut args);
            args.extend(app_args);
            exec(setup::pods::pod_command(&dir, &args)?)
        }
        "metro" => {
            let stop = take_flag(&mut args, "--stop");
            let dir = take_dir(&mut args);
            let p = dev::project(&dir)?;
            anyhow::ensure!(p.kind.is_js(), "{}: not a React Native / Expo app", p.dir.display());
            if stop {
                println!("{}", if dev::build::pods::stop_metro(&p.dir)? { "stopped" } else { "no Metro started by x86sim dev for this app" });
            } else {
                dev::build::pods::start_metro(&p.dir, p.kind.as_str(), &mut |l| println!("{l}"))?;
                println!("Metro: http://localhost:8081");
            }
            ExitCode::SUCCESS
        }
        "reload" => {
            dev::build::pods::reload()?;
            println!("reloaded");
            ExitCode::SUCCESS
        }
        "path" => {
            println!("{}", dev::assets().display());
            ExitCode::SUCCESS
        }
        "env" => {
            for (k, v) in dev::env() {
                println!("export {k}='{}'", v.replace('\'', "'\\''"));
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    })
}
