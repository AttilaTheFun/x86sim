//! x86sim-ctl placeapp / mkplacement: the placement table by hand (core placement.rs; installs do it themselves).
//!   placeapp [--prune] [--jc JC] DIR [APP...]   slots for installed apps in DIR/placement.txt; --prune: drop the rows
//!                                               of files on no phone (APP: an extra data dir). Exit 3: nothing pruned
//!   mkplacement OUT [LIST]                      the shipped table from what phones map (PLACEMENT_RUNTIME: only that
//!                                               RuntimeRoot's files) and LIST's keys
use std::path::{Path, PathBuf};
use x86sim_core::placement::{self, Job};

pub fn placeapp(mut a: Vec<String>) -> i32 {
    let prune = a.iter().position(|x| x == "--prune").map(|i| a.remove(i)).is_some();
    let jc = a.iter().position(|x| x == "--jc").filter(|i| i + 1 < a.len()).map(|i| PathBuf::from(a.drain(i..i + 2).last().unwrap()));
    let Some(dir) = a.first().map(PathBuf::from) else {
        eprintln!("usage: x86sim-ctl placeapp [--prune] [--jc JC] DIR [APP...]");
        return 2;
    };
    let rest: Vec<PathBuf> = a[1..].iter().map(PathBuf::from).collect();
    let job = if prune { Job::Prune(rest.first().map(PathBuf::as_path)) } else { Job::Install(&rest) };
    match placement::place_apps(&dir, jc.as_deref().unwrap_or(&dir), job, &mut |l| println!("{l}")) {
        Ok(false) if prune => 3,
        Ok(_) => 0,
        Err(e) => {
            eprintln!("placeapp: {e}");
            1
        }
    }
}

pub fn mkplacement(a: Vec<String>) -> i32 {
    let Some(out) = a.first() else {
        eprintln!("usage: x86sim-ctl mkplacement OUT [LIST]");
        return 2;
    };
    let runtime = std::env::var_os("PLACEMENT_RUNTIME").map(PathBuf::from);
    match placement::build(Path::new(out), a.get(1).map(Path::new), runtime.as_deref()) {
        Ok((n, used, warn)) => {
            warn.iter().for_each(|w| eprintln!("{w}"));
            println!("mkplacement: {n} files, {} MB of {} MB", used >> 20, (placement::HI - placement::LO) >> 20);
            0
        }
        Err(e) => {
            eprintln!("mkplacement: {e}");
            1
        }
    }
}
