//! x86sim ctl runtime: simulator runtimes from Apple, no Mac and no Apple ID (core runtimefetch.rs; `x86sim runtime`)
use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use x86sim_core::{aar, runtimefetch as rf};

#[derive(Parser)]
enum Cmd {
    /// 27.x runtimes in Apple's catalogue: [ios|tvos|watchos|xros|all] (default ios) [json]
    List { args: Vec<String> },
    /// The runtime's download URL
    Url { build: String },
    /// Download, decrypt and unpack into runtimes/<platform>-<version>-<build>-arm64/
    Fetch { build: String },
    /// Delete an installed version: its runtime files, or --all also its pre-translated code (sizes and the devices on
    /// it shown first; a running device blocks it, --stop stops those first)
    Delete {
        build: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        stop: bool,
        #[arg(long, short)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// gdmf.apple.com's answer to an asset query (build/metal-toolchain.py)
    Gdmf { body: String },
    /// An Apple Archive's entries, or (with OUTDIR) its files and directories unpacked
    Aa {
        archive: PathBuf,
        #[arg(value_parser = ["list", "extract"])]
        what: String,
        out: Option<PathBuf>,
    },
}

pub fn main(a: Vec<String>) -> Result<i32> {
    let a = if a.is_empty() { vec!["list".into()] } else { a };
    match super::parse("x86sim runtime", a) {
        Cmd::List { args } => list(&args)?,
        Cmd::Url { build } => println!("{}", rf::url(&rf::asset(&build)?.1)),
        Cmd::Fetch { build } => println!("{}", rf::fetch(&build)?.display()),
        Cmd::Delete { build, all, stop, yes, dry_run, json } => delete(&build.ok_or_else(|| anyhow::anyhow!("runtime delete: which version (a build, e.g. 24K150)"))?, all, stop, yes, dry_run, json)?,
        Cmd::Gdmf { body } => println!("{}", rf::gdmf(&serde_json::from_str(&body)?)?),
        Cmd::Aa { archive, what, out } => {
            let mut f = std::io::BufReader::new(std::fs::File::open(&archive)?);
            let out = if what == "extract" { Some(out.ok_or_else(|| x86sim_core::exit::fail(2, "aa ARCHIVE extract OUTDIR"))?) } else { None };
            let blobs = |e: &aar::Entry| e.blobs.iter().map(|(k, n)| format!(" {k}={n}")).collect::<String>();
            let mut seen = |e: &aar::Entry| if out.is_none() { println!("{} {}{}", e.typ as char, e.path, blobs(e)) };
            aar::walk(&mut f, out.as_deref(), &mut seen, &mut |p, n| println!("{} {n}", p.display()))?;
        }
    }
    Ok(0)
}

/// What deleting the version frees, then the delete (core rtdelete.rs, shared with the hub and MCP runtime_delete)
fn delete(key: &str, all: bool, stop: bool, yes: bool, dry: bool, json: bool) -> Result<()> {
    use x86sim_core::rtdelete;
    let r = rtdelete::find(key)?;
    let mut plan = rtdelete::plan(&r);
    if json && (dry || !yes) {
        println!("{}", serde_json::to_string_pretty(&plan)?);
        return Ok(());
    }
    eprint!("{}", rtdelete::describe(&plan));
    if dry {
        return Ok(());
    }
    if !yes {
        use std::io::IsTerminal;
        anyhow::ensure!(std::io::stdin().is_terminal(), "not deleted: add --yes (no terminal to ask on)");
        let freeing = plan.runtime_bytes + if all { plan.caches_bytes } else { 0 };
        eprint!("Delete {} ({}, {})? [y/N] ", plan.label, if all { "everything" } else { "the version only" }, rtdelete::gb(freeing));
        let mut l = String::new();
        std::io::stdin().read_line(&mut l)?;
        anyhow::ensure!(matches!(l.trim().to_lowercase().as_str(), "y" | "yes"), "not deleted");
    }
    // the answer may have taken a while: a phone started meanwhile must block the delete (as the hub re-plans)
    plan = rtdelete::plan(&r);
    if stop && !plan.running_devices().is_empty() {
        rtdelete::stop_devices(&plan, 120)?;
        plan = rtdelete::plan(&r);
    }
    let freed = rtdelete::delete(&plan, all)?;
    if json {
        println!("{}", serde_json::json!({"deleted": plan.dir, "all": all, "freed_bytes": freed}));
    } else {
        println!("deleted {} ({}): {} freed", plan.label, if all { "everything" } else { "the version only" }, rtdelete::gb(freed));
    }
    Ok(())
}

fn list(args: &[String]) -> Result<()> {
    let json = args.iter().any(|x| x == "json");
    let which = args.iter().find(|x| *x != "json").map_or("ios", String::as_str);
    let platforms: Vec<&str> = match which {
        "all" => rf::PLATFORMS.iter().map(|p| p.0).collect(),
        p if rf::PLATFORMS.iter().any(|x| x.0 == p) => vec![p],
        p => anyhow::bail!("platform {p}: one of ios, tvos, watchos, xros or all"),
    };
    let rows = rf::catalogue(&rf::index()?, &platforms);
    if json {
        let mut out = vec![];
        serde::Serialize::serialize(&rows, &mut serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b" ")))?;
        println!("{}", String::from_utf8_lossy(&out));
    } else {
        for r in rows {
            println!("{:12} {:42} {:4.1} GB{}", r.build, r.name, r.gb, if r.downloaded { "  (downloaded)" } else { "" });
        }
    }
    Ok(())
}
