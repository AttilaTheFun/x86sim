//! x86sim-ctl runtime: simulator runtimes from Apple, no Mac and no Apple ID (core runtimefetch.rs; `x86sim runtime`)
//!   list [ios|tvos|watchos|xros|all] [json]   27.x runtimes in Apple's catalogue (default ios); json: one object per
//!                                             runtime (version, build, name, gb, platform, beta, alt_of, downloaded)
//!   url BUILD                                 the runtime's download URL
//!   fetch BUILD                               download, decrypt and unpack into runtimes/<platform>-<ver>-<build>-arm64/
//!   gdmf JSON                                 gdmf.apple.com's answer to an asset query (build/metal-toolchain.py)
//!   aa ARCHIVE list | extract OUTDIR          an Apple Archive's entries, or its files and directories unpacked
use x86sim_core::{aar, runtimefetch as rf};

const USAGE: &str = "usage: x86sim runtime list [ios|tvos|watchos|xros|all] [json] | url BUILD | fetch BUILD | delete ...";

fn fail(e: impl std::fmt::Display) -> i32 {
    eprintln!("x86sim runtime: {e}");
    1
}

pub fn main(a: Vec<String>) -> i32 {
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] => list(&[]),
        ["list", rest @ ..] => list(rest),
        ["url", build] => match rf::asset(build) {
            Ok((_, a, _)) => {
                println!("{}", rf::url(&a));
                0
            }
            Err(e) => fail(format!("{e:#}")),
        },
        ["fetch", build] => match rf::fetch(build) {
            Ok(dst) => {
                println!("{}", dst.display());
                0
            }
            Err(e) => fail(format!("{e:#}")),
        },
        ["gdmf", body] => match serde_json::from_str(body).map_err(anyhow::Error::from).and_then(|b| rf::gdmf(&b)) {
            Ok(v) => {
                println!("{v}");
                0
            }
            Err(e) => fail(format!("{e:#}")),
        },
        ["aa", archive, "list"] => {
            let r = std::fs::File::open(archive).map_err(anyhow::Error::from).and_then(|f| {
                let blobs = |e: &aar::Entry| e.blobs.iter().map(|(k, n)| format!(" {k}={n}")).collect::<String>();
                aar::walk(&mut std::io::BufReader::new(f), None, &mut |e| println!("{} {}{}", e.typ as char, e.path, blobs(e)), &mut |_, _| {})
            });
            r.map_or_else(|e| fail(format!("{archive}: {e:#}")), |_| 0)
        }
        ["aa", archive, "extract", out] => {
            let r = std::fs::File::open(archive).map_err(anyhow::Error::from).and_then(|f| {
                aar::walk(&mut std::io::BufReader::new(f), Some(std::path::Path::new(out)), &mut |_| {}, &mut |p, n| println!("{} {n}", p.display()))
            });
            r.map_or_else(|e| fail(format!("{archive}: {e:#}")), |_| 0)
        }
        _ => {
            eprintln!("{USAGE}");
            1
        }
    }
}

fn list(rest: &[&str]) -> i32 {
    let json = rest.contains(&"json");
    let which: Vec<&str> = rest.iter().copied().filter(|x| *x != "json").collect();
    let which = which.first().copied().unwrap_or("ios");
    let platforms: Vec<&str> = match which {
        "all" => rf::PLATFORMS.iter().map(|p| p.0).collect(),
        p if rf::PLATFORMS.iter().any(|x| x.0 == p) => vec![p],
        p => return fail(format!("platform {p}: one of ios, tvos, watchos, xros or all")),
    };
    let rows = match rf::index() {
        Ok(idx) => rf::catalogue(&idx, &platforms),
        Err(e) => return fail(format!("{e:#}")),
    };
    if json {
        let mut out = vec![];
        let mut ser = serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b" "));
        if serde::Serialize::serialize(&rows, &mut ser).is_err() {
            return 1;
        }
        println!("{}", String::from_utf8_lossy(&out));
    } else {
        for r in rows {
            println!("{:12} {:42} {:4.1} GB{}", r.build, r.name, r.gb, if r.downloaded { "  (downloaded)" } else { "" });
        }
    }
    0
}
