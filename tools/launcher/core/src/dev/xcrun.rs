//! xcrun on Linux: SDK paths and versions from the Darwin SDK bundle, Xcode's tools mapped to the toolchain's (clang
//! with an Apple target, LLVM's binutils, the SDK's ld64.lld), `simctl list` from x86Sim's devices, `xcresulttool`
//! Apple's own (x86sim xcresulttool). What it answers depends on whose PATH dir it is found in, as the fork's xcruns
//! did:
//!
//! - `xcrun` (x86Sim's bin dir, the flutter and rust shim dirs): users, CI, Swift Build script phases, Flutter,
//!   xcbuild, CocoaPods and cargo. simctl lists the devices (fastlane scan picks its destination there), boot /
//!   shutdown answer done; --find / tools go to the flutter shims, then llvm-NAME, then NAME.
//! - `xcrun@carthage`: Carthage. xcodebuild is the stand-in, swift / dwarfdump / rm the system's, `simctl list` one
//!   simulator per simulator SDK (Carthage wants a UUID per platform); everything else as xcrun@dotnet.
//! - `xcrun@dotnet`: the .NET iOS SDK's MSBuild tasks. actool / ibtool (xml1 answers made from their text), clang with
//!   a -target from -arch and -m<os>-version-min, codesign, derq (DER entitlements), `simctl list runtimes`; anything
//!   else is refused (exit 72).
use super::tools;
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde::Serialize;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn strings(argv: Vec<OsString>) -> Vec<String> {
    argv.into_iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn log_call(var: &str, what: &str, args: &[String]) {
    if let Some(f) = env(var) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(f, "{what} {}", args.join(" "));
        }
    }
}

/// exec a program (status 127 when it can't be run, as the shell's exec)
fn exec(prog: impl AsRef<std::ffi::OsStr>, args: &[impl AsRef<std::ffi::OsStr>]) -> Result<i32> {
    let p = prog.as_ref().to_os_string();
    let e = Command::new(&p).args(args).exec();
    eprintln!("xcrun: {}: {e}", p.to_string_lossy());
    Ok(127)
}

/// `command -v NAME`: a path that is an executable file, or NAME found on PATH
pub fn command_v(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let ok = |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return ok(Path::new(name)).then(|| PathBuf::from(name));
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(name)).find(|p| ok(p))
}

/// SDK name -> its platform dir name (macosx and anything unknown: MacOSX for dotnet, iPhoneOS for the general xcrun)
fn platform_of(sdk: &str) -> Option<&'static str> {
    const P: [(&str, &str); 9] = [
        ("iphonesimulator", "iPhoneSimulator"),
        ("iphoneos", "iPhoneOS"),
        ("appletvsimulator", "AppleTVSimulator"),
        ("appletvos", "AppleTVOS"),
        ("watchsimulator", "WatchSimulator"),
        ("watchos", "WatchOS"),
        ("xrsimulator", "XRSimulator"),
        ("xros", "XROS"),
        ("macosx", "MacOSX"),
    ];
    P.iter().find(|(k, _)| sdk.starts_with(k)).map(|(_, v)| *v)
}

fn sdk_path(bundle: &Path, plat: &str) -> PathBuf {
    bundle.join(format!("Developer/Platforms/{plat}.platform/Developer/SDKs/{plat}.sdk"))
}

/// the Apple target clang needs for an SDK (`<arch>-apple-<os>[-simulator]`)
fn darwin_os(sdk: &str) -> &'static str {
    const O: [(&str, &str); 8] = [
        ("iphonesimulator", "ios-simulator"),
        ("iphoneos", "ios"),
        ("appletvsimulator", "tvos-simulator"),
        ("appletvos", "tvos"),
        ("watchsimulator", "watchos-simulator"),
        ("watchos", "watchos"),
        ("xrsimulator", "xros-simulator"),
        ("xros", "xros"),
    ];
    O.iter().find(|(k, _)| sdk.starts_with(k)).map_or("macos", |(_, v)| *v)
}

// ------------------------------------------------------------------------------------------------ the general xcrun

/// The Darwin SDK bundle as the flutter shims find it ($DARWIN_SDK_BUNDLE, else SwiftPM's in ~/.config, ~/.swiftpm)
fn general_bundle() -> PathBuf {
    if let Some(b) = env("DARWIN_SDK_BUNDLE") {
        return b.into();
    }
    let b = super::xdg("XDG_CONFIG_HOME", ".config").join("swiftpm/swift-sdks/darwin.artifactbundle");
    if b.is_dir() {
        b
    } else {
        super::home().join(".swiftpm/swift-sdks/darwin.artifactbundle")
    }
}

/// A tool of the flutter shim dir (R7-e's: strip, install_name_tool, lipo, ...), as a path on disk
fn flutter_shim(name: &str) -> Option<PathBuf> {
    // R7-e: the fork's flutter/shims until its shims are `x86sim tool`s in Place::Shims("flutter")
    if let Some(p) = tools::shim_path("flutter", name) {
        return Some(p);
    }
    let p = super::fork_dir().join("flutter/shims").join(name);
    command_v(&p.to_string_lossy())
}

/// The clang the flutter shims link with (the toolchain's, with the SDK's ld64.lld)
fn flutter_clang() -> PathBuf {
    flutter_shim("clang-darwin.d/clang").unwrap_or_else(|| super::fork_dir().join("flutter/shims/clang-darwin.d/clang"))
}

pub fn run(argv: Vec<OsString>) -> Result<i32> {
    let argv = strings(argv);
    match argv.first().map(String::as_str) {
        Some("simctl") => simctl(&argv[1..]),
        // Apple's own xcresulttool, from the user's Xcode.xip, run in a booted device
        Some("xcresulttool") => exec(crate::aot::bin(), &[&["xcresulttool".to_string()], &argv[1..]].concat()),
        _ => general(argv),
    }
}

fn general(argv: Vec<String>) -> Result<i32> {
    log_call("XCRUN_SHIM_LOG", "xcrun", &argv);
    let bundle = general_bundle();
    let path_of = |sdk: &str| sdk_path(&bundle, platform_of(sdk).filter(|p| *p != "MacOSX" || sdk.starts_with("macosx")).unwrap_or("iPhoneOS"));
    // inside a build (Xcode sets SDKROOT to the SDK's path or name) xcrun follows it
    let mut sdk = match env("SDKROOT") {
        Some(r) if r.starts_with('/') => {
            let b = Path::new(&r).file_name().map(|f| f.to_string_lossy().trim_end_matches(".sdk").to_lowercase()).unwrap_or_default();
            b.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').to_string()
        }
        Some(r) => r,
        None => "iphoneos".into(),
    };
    let mut args = vec![];
    let mut it = argv.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--sdk" | "-sdk" => sdk = it.next().unwrap_or_default(),
            "--version" => {
                println!("xcrun version 71.");
                return Ok(0);
            }
            "--show-sdk-path" => {
                println!("{}", path_of(&sdk).display());
                return Ok(0);
            }
            "--show-sdk-version" | "--show-sdk-platform-version" => {
                let f = path_of(&sdk).join("SDKSettings.json");
                let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).with_context(|| f.display().to_string())?)?;
                println!("{}", v["Version"].as_str().unwrap_or_default());
                return Ok(0);
            }
            "--find" | "-f" => {
                let n = it.next().unwrap_or_default();
                if matches!(n.as_str(), "clang" | "clang++" | "cc") {
                    println!("{}", flutter_clang().display());
                    return Ok(0);
                }
                let found = flutter_shim(&n).or_else(|| command_v(&format!("llvm-{n}"))).or_else(|| command_v(&n));
                return Ok(match found {
                    Some(p) => {
                        println!("{}", p.display());
                        0
                    }
                    None => 1,
                });
            }
            _ => args.push(a),
        }
    }
    let Some((tool, rest)) = args.split_first() else { return Ok(0) };
    match tool.as_str() {
        "clang" | "clang++" | "cc" => {
            // Apple's clang targets the SDK xcrun picked; the Linux one targets Linux. Without -target / -isysroot in the
            // arguments (`xcrun --sdk macosx clang -dynamiclib ...` in CocoaPods hooks), the SDK's own
            let mut extra = vec![];
            if !rest.iter().any(|a| matches!(a.as_str(), "-target" | "--target") || a.starts_with("--target=") || a.starts_with("-target=")) {
                let arch = rest.iter().zip(rest.iter().skip(1)).filter(|(a, _)| *a == "-arch").map(|(_, v)| v.as_str()).last().unwrap_or("arm64");
                extra.extend(["-target".to_string(), format!("{arch}-apple-{}", darwin_os(&sdk))]);
            }
            if !rest.iter().any(|a| a == "-isysroot") {
                extra.extend(["-isysroot".to_string(), path_of(&sdk).display().to_string()]);
            }
            exec(flutter_clang(), &[extra, rest.to_vec()].concat())
        }
        "codesign" => Ok(0),
        t => match flutter_shim(t) {
            Some(p) => exec(p, rest),
            None => match command_v(&format!("llvm-{}", t.replace('_', "-"))) {
                Some(p) => exec(p, rest),
                None => exec(t, rest),
            },
        },
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SimDevice {
    name: String,
    udid: String,
    state: &'static str,
    is_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_type_identifier: Option<String>,
}

#[derive(Serialize)]
struct SimRuntime {
    name: String,
    version: String,
    #[serde(rename = "isAvailable")]
    is_available: bool,
    identifier: String,
}

#[derive(Serialize, Default)]
struct SimList {
    #[serde(skip_serializing_if = "Option::is_none")]
    devices: Option<IndexMap<String, Vec<SimDevice>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtimes: Option<Vec<SimRuntime>>,
}

fn runtime_id(os: &str, ver: &str) -> String {
    format!("com.apple.CoreSimulator.SimRuntime.{os}-{}", ver.replace('.', "-"))
}

/// `xcrun simctl list [devices|runtimes] [-j]`: x86Sim's devices as simulators (all "Booted": xcodebuild test boots
/// what it needs), each named as the device; boot / shutdown / bootstatus answer done
fn simctl(args: &[String]) -> Result<i32> {
    let j = args.iter().any(|a| a == "-j" || a == "--json");
    let args: Vec<&str> = args.iter().map(String::as_str).filter(|a| !matches!(*a, "-j" | "--json")).collect();
    if args.first() != Some(&"list") {
        if matches!(args.first(), Some(&("boot" | "shutdown" | "bootstatus"))) {
            return Ok(0);
        }
        eprintln!("xcrun simctl {}: not on Linux (use x86sim for the phones)", args.join(" "));
        return Ok(1);
    }
    let what = args.get(1).copied().unwrap_or("");
    // (name, folder, model, os, version): `x86sim device list`'s rows with a one-word name
    let ps: Vec<[String; 5]> = crate::devices::list()
        .into_iter()
        .filter(|[_, _, screen, _, ver, name]| !name.is_empty() && !name.contains(char::is_whitespace) && ver != "?" && screen.split_once('x').is_some_and(|(w, h)| !w.is_empty() && !h.is_empty()))
        .map(|[d, model, _, plat, ver, name]| [name, d, model, plat, ver])
        .collect();
    let mut runtimes: Vec<(String, String)> = ps.iter().map(|p| (p[3].clone(), p[4].clone())).collect();
    runtimes.sort();
    runtimes.dedup();
    if j {
        let mut out = SimList::default();
        if matches!(what, "" | "devices") {
            out.devices = Some(
                runtimes
                    .iter()
                    .map(|(o, v)| {
                        let devs = ps
                            .iter()
                            .filter(|p| (&p[3], &p[4]) == (o, v))
                            .map(|p| SimDevice { name: p[0].clone(), udid: p[1].clone(), state: "Booted", is_available: true, device_type_identifier: Some(p[2].clone()) })
                            .collect();
                        (runtime_id(o, v), devs)
                    })
                    .collect(),
            );
        }
        if matches!(what, "" | "runtimes") {
            out.runtimes = Some(runtimes.iter().map(|(o, v)| SimRuntime { name: format!("{o} {v}"), version: v.clone(), is_available: true, identifier: runtime_id(o, v) }).collect());
        }
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(0);
    }
    if matches!(what, "" | "devices") {
        println!("== Devices ==");
        for (o, v) in &runtimes {
            println!("-- {o} {v} --");
            for p in ps.iter().filter(|p| (&p[3], &p[4]) == (o, v)) {
                println!("    {} ({}) (Booted)", p[0], p[1]);
            }
        }
    }
    if matches!(what, "" | "runtimes") {
        println!("== Runtimes ==");
        for (o, v) in &runtimes {
            println!("{o} {v} - {}", runtime_id(o, v));
        }
    }
    Ok(0)
}

// ------------------------------------------------------------------------------------------------ Carthage's

pub fn run_carthage(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    log_call("XCRUN_LOG", "xcrun", &args);
    // skip -sdk / -r / -v style options to find the tool
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-sdk" | "--sdk" => i += 2,
            "-r" | "--run" | "-l" | "--log" | "-n" | "--no-cache" | "-v" | "--verbose" => i += 1,
            "-f" | "--find" if args.get(i + 1).map(String::as_str) == Some("xcodebuild") => {
                println!("{}", tools::shim_path_in(&tools::dirs(tools::Place::Bin)[0], "xcodebuild")?.display());
                return Ok(0);
            }
            _ => break,
        }
    }
    let tool = args.get(i).map(String::as_str).unwrap_or("");
    let rest = args.get(i + 1..).unwrap_or_default();
    match tool {
        "xcodebuild" => super::xcodebuild::run(rest.iter().map(OsString::from).collect()),
        "swift" | "swiftc" => exec(tool, rest),
        "dwarfdump" => exec("llvm-dwarfdump", rest),
        "rm" => exec("rm", rest),
        "simctl" => {
            if rest.first().map(String::as_str) != Some("list") {
                eprintln!("xcrun (linux): simctl {}: use x86sim", rest.join(" "));
                return Ok(72);
            }
            // one available simulator per simulator SDK (x86Sim runs the build on any of its phones of that platform)
            let names = [("iphonesimulator", "iOS", "iPhone"), ("appletvsimulator", "tvOS", "Apple TV"), ("watchsimulator", "watchOS", "Apple Watch"), ("xrsimulator", "xrOS", "Apple Vision Pro")];
            let mut devices = IndexMap::new();
            for s in super::xcodebuild::sdks() {
                if let Some((_, os, dev)) = names.iter().find(|n| n.0 == s.platform) {
                    let key = runtime_id(os, &s.sdk_version);
                    let udid = crate::mksimdevice::uuid5_url(format!("x86sim:{key}").as_bytes());
                    devices.insert(key, vec![SimDevice { name: format!("x86Sim {dev}"), udid, is_available: true, state: "Shutdown", device_type_identifier: None }]);
                }
            }
            println!("{}", serde_json::to_string_pretty(&SimList { devices: Some(devices), runtimes: None })?);
            Ok(0)
        }
        _ => dotnet(args),
    }
}

// ------------------------------------------------------------------------------------------------ .NET's

pub fn run_dotnet(argv: Vec<OsString>) -> Result<i32> {
    let args = strings(argv);
    log_call("XCRUN_LOG", "xcrun", &args);
    dotnet(args)
}

fn dotnet(args: Vec<String>) -> Result<i32> {
    let b = env("DARWIN_BUNDLE").map(PathBuf::from).unwrap_or_else(|| super::xdg("XDG_CONFIG_HOME", ".config").join("swiftpm/swift-sdks/darwin.artifactbundle"));
    let plat = |sdk: &str| platform_of(sdk).unwrap_or("MacOSX");
    let sdk_version = |p: &str| -> Result<String> {
        let f = b.join(format!("Developer/Platforms/{p}.platform/Developer/SDKs/{p}.sdk/SDKSettings.plist"));
        let d: plist::Dictionary = plist::from_file(&f).with_context(|| f.display().to_string())?;
        Ok(d.get("Version").and_then(|v| v.as_string()).unwrap_or_default().to_string())
    };
    let mut sdk = "iphoneos".to_string();
    let mut it = args.into_iter().peekable();
    while let Some(a) = it.peek().cloned() {
        match a.as_str() {
            "-sdk" | "--sdk" => {
                it.next();
                sdk = it.next().unwrap_or_default();
            }
            "-r" | "--run" | "-l" | "--log" | "-n" | "--no-cache" | "-v" | "--verbose" => {
                it.next();
            }
            "-f" | "--find" => {
                it.next();
                return Ok(match command_v(&it.next().unwrap_or_default()) {
                    Some(p) => {
                        println!("{}", p.display());
                        0
                    }
                    None => 1,
                });
            }
            "--show-sdk-path" => {
                println!("{}", sdk_path(&b, plat(&sdk)).display());
                return Ok(0);
            }
            "--show-sdk-platform-path" => {
                println!("{}", b.join(format!("Developer/Platforms/{}.platform", plat(&sdk))).display());
                return Ok(0);
            }
            "--show-sdk-version" => {
                println!("{}", sdk_version(plat(&sdk))?);
                return Ok(0);
            }
            _ => break,
        }
    }
    let args: Vec<String> = it.collect();
    let Some((tool, rest)) = args.split_first() else {
        eprintln!("usage: xcrun [-sdk SDK] tool [args]");
        return Ok(64);
    };
    let dev = b.join("Developer/Platforms/iPhoneOS.platform/Developer/usr/bin");
    let toolset = b.join("toolset/bin");
    match tool.as_str() {
        "actool" | "ibtool" => {
            // Xcode's ibtool takes the SDK's path; ours knows the platform from --target-device
            let mut a = rest.to_vec();
            if tool == "ibtool" {
                let mut v = vec![];
                let mut i = a.into_iter();
                while let Some(x) = i.next() {
                    if x == "--sdk" {
                        i.next();
                    } else {
                        v.push(x);
                    }
                }
                a = v;
            }
            let prog = dev.join(tool);
            if !a.iter().any(|x| x == "xml1") {
                return exec(&prog, &a);
            }
            // the xml1 plist Xcode's prints with --output-format xml1, made from the text answer
            let out = Command::new(&prog).args(&a).stderr(std::process::Stdio::inherit()).output().with_context(|| prog.display().to_string())?;
            use std::io::Write;
            std::io::stdout().write_all(&tool_xml1(&String::from_utf8_lossy(&out.stdout)))?;
            Ok(out.status.code().unwrap_or(1))
        }
        "clang" | "clang++" | "cc" | "c++" => {
            // clang on Linux needs an Apple -target: made from -arch and the -m<os>-version-min flag the tasks pass
            let (mut arch, mut target, mut has_target, mut out) = (None, None::<(&str, String, &str)>, false, vec![]);
            let mut i = rest.iter();
            while let Some(x) = i.next() {
                let v = || x.split_once('=').map(|p| p.1.to_string()).unwrap_or_default();
                match x.split('=').next().unwrap_or("") {
                    "-arch" => {
                        arch = i.next().cloned();
                        continue;
                    }
                    "-miphonesimulator-version-min" | "-mios-simulator-version-min" => target = Some(("ios", v(), "-simulator")),
                    "-miphoneos-version-min" | "-mios-version-min" => target = Some(("ios", v(), "")),
                    "-mappletvsimulator-version-min" | "-mtvos-simulator-version-min" => target = Some(("tvos", v(), "-simulator")),
                    "-mappletvos-version-min" | "-mtvos-version-min" => target = Some(("tvos", v(), "")),
                    "-mmacosx-version-min" | "-mmacos-version-min" => target = Some(("macos", v(), "")),
                    k => {
                        has_target |= k == "-target" || x.starts_with("--target=");
                        out.push(x.clone());
                        continue;
                    }
                }
            }
            if let (false, Some((os, ver, env))) = (has_target, target) {
                out.splice(0..0, ["-target".to_string(), format!("{}-apple-{os}{ver}{env}", arch.as_deref().unwrap_or("arm64"))]);
            }
            let cc = if matches!(tool.as_str(), "clang++" | "c++") { "clang++" } else { "clang" };
            let ld = format!("--ld-path={}", toolset.join("ld64.lld").display());
            exec(cc, &[vec!["-fuse-ld=lld".into(), ld, "-Wno-unused-command-line-argument".into()], out].concat())
        }
        "install_name_tool" | "lipo" | "strip" | "otool" | "nm" | "objdump" | "size" => exec(format!("llvm-{}", tool.replace('_', "-")), rest),
        "libtool" => exec("llvm-libtool-darwin", rest),
        "dsymutil" => exec(toolset.join("dsymutil"), rest),
        "ld" => exec(toolset.join("ld64.lld"), rest),
        // R7-b: dotnet/bin/codesign until it is an `x86sim tool` in Place::Shims("dotnet")
        "codesign" => exec(tools::shim_path("dotnet", "codesign").unwrap_or_else(|| super::fork_dir().join("dotnet/bin/codesign")), rest),
        "mdimport" => Ok(0),
        "derq" => derq(rest),
        "simctl" => {
            // `simctl list runtimes -j --json-output=F`: the tasks look for a simulator runtime of the SDK's version
            if rest.first().map(String::as_str) != Some("list") {
                eprintln!("xcrun (linux): simctl {}: use x86sim (install, launch)", rest.join(" "));
                return Ok(72);
            }
            let v = sdk_version("iPhoneSimulator")?;
            let json = format!(
                r#"{{"runtimes":[{{"identifier":"com.apple.CoreSimulator.SimRuntime.iOS-{}","version":"{v}","platform":"iOS","name":"iOS {v}","isAvailable":true,"supportedArchitectures":["arm64"]}}]}}"#,
                v.replace('.', "-")
            );
            match rest.iter().find_map(|a| a.strip_prefix("--json-output=")) {
                Some(f) => std::fs::write(f, json + "\n")?,
                None => println!("{json}"),
            }
            Ok(0)
        }
        "momc" | "xcstringstool" => exec(dev.join(tool), rest),
        t => {
            eprintln!("xcrun (linux): no {t}");
            Ok(72)
        }
    }
}

/// actool / ibtool's text answer ("/* com.apple.actool.compilation-results */" then one file a line, or
/// "/* com.apple.ibtool.errors */" ...) as the xml1 plist Xcode's prints with --output-format xml1
fn tool_xml1(text: &str) -> Vec<u8> {
    let mut out = plist::Dictionary::new();
    let mut key: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if let Some(k) = line.strip_prefix("/* ").and_then(|l| l.strip_suffix(" */")).filter(|k| k.starts_with("com.apple.") && !k.contains(' ')) {
            let empty = if k.ends_with("compilation-results") { plist::Value::Dictionary(Default::default()) } else { plist::Value::Array(vec![]) };
            if !out.contains_key(k) {
                out.insert(k.into(), empty);
            }
            key = Some(k.into());
            continue;
        }
        let (Some(k), false) = (&key, line.is_empty()) else { continue };
        match out.get_mut(k) {
            Some(plist::Value::Dictionary(d)) => {
                if !d.contains_key("output-files") {
                    d.insert("output-files".into(), plist::Value::Array(vec![]));
                }
                if let Some(plist::Value::Array(a)) = d.get_mut("output-files") {
                    a.push(line.into());
                }
            }
            Some(plist::Value::Array(a)) => a.push(plist::Value::Dictionary([("description".to_string(), plist::Value::from(line))].into_iter().collect())),
            _ => {}
        }
    }
    super::xcodebuild::plist_xml(&plist::Value::Dictionary(out))
}

/// derq for Linux: `derq query -f xml -i ENTITLEMENTS.plist -o OUT.der --raw`, the DER form of an entitlements plist
/// that Apple's derq writes (a simulator app embeds it in its executable's __ents_der section):
/// [APPLICATION 16] { INTEGER 1, dict }; dict = [CONTEXT 16] { SEQUENCE { UTF8String key, value } ... } by key;
/// array SEQUENCE; string UTF8String, bool BOOLEAN, integer INTEGER (byte-identical to Apple's derq, Xcode 27.2)
fn derq(args: &[String]) -> Result<i32> {
    if args.first().map(String::as_str) != Some("query") {
        anyhow::bail!("derq (linux): only `derq query -f xml -i IN -o OUT --raw`");
    }
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1));
    let (Some(i), Some(o)) = (opt("-i"), opt("-o")) else { anyhow::bail!("derq (linux): -i and -o are needed") };
    let ents: plist::Value = plist::from_file(i)?;
    std::fs::write(o, tlv(0x70, &[tlv(0x02, &[1]), der(&ents)?].concat()))?;
    Ok(0)
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let mut out = vec![tag];
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let b: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|&x| x == 0).collect();
        out.push(0x80 | b.len() as u8);
        out.extend(b);
    }
    out.extend(body);
    out
}

fn der(v: &plist::Value) -> Result<Vec<u8>> {
    use plist::Value as V;
    Ok(match v {
        V::Boolean(b) => tlv(0x01, &[if *b { 0xff } else { 0 }]),
        V::Integer(i) => {
            // two's complement, as short as it goes (Python's (bit_length + 8) // 8 bytes)
            let x = i.as_signed().unwrap_or(0);
            let bits = 64 - if x < 0 { (!x).leading_zeros() } else { x.leading_zeros() };
            let len = ((bits + 8) / 8).max(1) as usize;
            tlv(0x02, &x.to_be_bytes()[8 - len.min(8)..])
        }
        V::String(s) => tlv(0x0C, s.as_bytes()),
        V::Array(a) => tlv(0x30, &a.iter().map(der).collect::<Result<Vec<_>>>()?.concat()),
        V::Dictionary(d) => {
            let mut keys: Vec<&String> = d.keys().collect();
            keys.sort();
            let items: Vec<Vec<u8>> = keys.into_iter().map(|k| Ok(tlv(0x30, &[tlv(0x0C, k.as_bytes()), der(&d[k])?].concat()))).collect::<Result<_>>()?;
            tlv(0xB0, &items.concat())
        }
        other => anyhow::bail!("derq (linux): unsupported entitlement value {other:?}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_entitlements() {
        // Apple's derq for application-identifier + keychain-access-groups (Xcode 27.2), and Python's integer sizes
        let d: plist::Value = plist::Value::Dictionary(
            [("keychain-access-groups".to_string(), plist::Value::Array(vec!["T.com.x".into()])), ("application-identifier".to_string(), "T.com.x".into())].into_iter().collect(),
        );
        let b = tlv(0x70, &[tlv(0x02, &[1]), der(&d).unwrap()].concat());
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        // (the fork's derq.py on the same plist; byte-identical to Apple's derq there)
        assert_eq!(hex, "704d020101b04830210c166170706c69636174696f6e2d6964656e7469666965720c07542e636f6d2e7830230c166b6579636861696e2d6163636573732d67726f75707330090c07542e636f6d2e78");
        assert_eq!(der(&plist::Value::Integer(0.into())).unwrap(), [2, 1, 0]);
        assert_eq!(der(&plist::Value::Integer(128.into())).unwrap(), [2, 2, 0, 128]);
        assert_eq!(der(&plist::Value::Integer((-1).into())).unwrap(), [2, 1, 0xff]);
        assert_eq!(der(&plist::Value::Integer((-129).into())).unwrap(), [2, 2, 0xff, 0x7f]);
        assert_eq!(tlv(4, &[0; 200])[..3], [4, 0x81, 200]);
    }

    #[test]
    fn xml1_answers() {
        let x = String::from_utf8(tool_xml1("/* com.apple.actool.compilation-results */\n/a/Assets.car\n/a/p.plist\n\n/* com.apple.ibtool.errors */\nbad nib\n")).unwrap();
        assert!(x.contains("<key>com.apple.actool.compilation-results</key>\n\t<dict>\n\t\t<key>output-files</key>\n\t\t<array>\n\t\t\t<string>/a/Assets.car</string>"));
        assert!(x.contains("<key>com.apple.ibtool.errors</key>\n\t<array>\n\t\t<dict>\n\t\t\t<key>description</key>\n\t\t\t<string>bad nib</string>"));
    }
}
