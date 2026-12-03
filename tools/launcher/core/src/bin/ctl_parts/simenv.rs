//! x86sim-ctl simenv: a device's test environment in one command (core simenv.rs); the arguments, output and exit
//! status of the old cli/libexec/simenv.py. The device is $X86SIM_DEVICE (cli/x86sim env picks it).
use std::path::PathBuf;
use x86sim_core::pyjson;
use x86sim_core::simenv::{self, Bad};

fn bad(e: Bad) -> i32 {
    eprintln!("{e}");
    2
}

pub fn main(argv: Vec<String>) -> i32 {
    if argv.iter().any(|a| matches!(a.as_str(), "-h" | "--help" | "help")) {
        println!("{}", simenv::DOC.trim());
        return 0;
    }
    let dev = std::env::var("X86SIM_DEVICE").unwrap_or_default();
    if dev.is_empty() || !std::path::Path::new(&dev).is_dir() {
        return bad(Bad("no device (x86sim env PHONE ...)".into()));
    }
    let dev = PathBuf::from(dev);
    let (spec, o) = match simenv::parse_args(&argv) {
        Ok(v) => v,
        Err(e) => return bad(e),
    };
    if o.show {
        let s = simenv::show(&dev);
        println!("{}", if o.json { pyjson::dumps(&s, Some(2)) } else { simenv::show_text(&s) });
        return 0;
    }
    let steps = match simenv::plan(&spec) {
        Ok(s) => s,
        Err(e) => return bad(e),
    };
    if o.dry_run {
        let res = simenv::dry_run(&dev, &steps);
        println!("{}", if o.json { pyjson::dumps(&res, Some(2)) } else { simenv::dry_run_text(&res) });
        return 0;
    }
    let summary = simenv::apply(&dev, &steps, o.restart);
    if o.json {
        println!("{}", pyjson::dumps(&summary, Some(2)));
    } else {
        print!("{}", simenv::apply_text(&summary));
    }
    if summary.get("ok").is_some_and(pyjson::Py::truthy) { 0 } else { 1 }
}
