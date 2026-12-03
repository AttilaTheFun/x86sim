//! x86sim-ctl simdevice: simctl's device-level commands (core simdevice.rs, diagnose.rs) for cli/x86sim:
//!   getenv <name>  /  upgrade <runtime>         on the configured device ($X86SIM_DEVICE: cli/x86sim picks it)
//!   logverbose [<device>] enable|disable  /  monitor  /  diagnose [options]  /  darwinup [-fnsv] <platform> <cmd> ...
//!   _gather <device dir> <out dir> <seconds>     (internal, xcresult.py: Apple's diagnose files of one device,
//!                                                 progress lines on stdout)
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use x86sim_core::diagnose;
use x86sim_core::simctl::{Fail, Res};
use x86sim_core::simdevice as sd;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_int(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn usage<T>(msg: &str) -> Res<T> {
    Err(Fail { msg: msg.into(), code: 2 })
}

fn device() -> PathBuf {
    x86sim_core::simctl::Dev::configured().dir
}

fn run(cmd: &str, a: &[String]) -> Res<()> {
    match cmd {
        "getenv" => {
            let [name] = a else { return usage("Print an environment variable from a running device.\nUsage: x86sim getenv <device> <variable name>") };
            match sd::getenv(&device(), name) {
                Some(v) => println!("{v}"),
                // Apple's: on stderr, exit 0
                None => eprintln!("'{name}' not found"),
            }
        }
        "upgrade" => {
            let [rt] = a else { return usage("Upgrade a device to a newer runtime.\nUsage: x86sim upgrade <device> <runtime id>") };
            sd::upgrade(&device(), rt)?;
        }
        "logverbose" => {
            let (dev, on) = match a {
                [x] | [_, x] if x == "enable" || x == "disable" => (a.first().filter(|_| a.len() == 2), x == "enable"),
                _ => return usage(sd::LOGVERBOSE_USAGE),
            };
            for d in sd::logverbose_targets(dev.map(String::as_str))? {
                sd::logverbose(&d, on, &mut |w| eprintln!("{w}"))?;
            }
            println!("Successfully {} verbose logging", if on { "enabled" } else { "disabled" });
        }
        "monitor" => {
            if !a.is_empty() {
                return usage("List notifications as they arrive.\nUsage: x86sim monitor");
            }
            unsafe { libc::signal(libc::SIGINT, on_int as *const () as libc::sighandler_t) };
            sd::monitor(Duration::from_secs(1), &mut |v| println!("{}", x86sim_core::simctl::nsdesc(&v)), &|| STOP.load(Ordering::Relaxed));
        }
        "diagnose" => {
            let Some(o) = diagnose::Opts::parse(a) else { return usage(diagnose::USAGE) };
            println!("{}", diagnose::NOTICE);
            if unsafe { libc::isatty(0) } == 1 {
                println!("Press ENTER to continue");
                let mut l = String::new();
                if std::io::stdin().read_line(&mut l).map_or(true, |n| n == 0) {
                    return Err(Fail { msg: String::new(), code: 1 });
                }
            }
            let p = diagnose::run(&o, &mut |l| println!("{l}"))?;
            if o.archive {
                println!("Successfully wrote simctl diagnose archive to '{}'", p.display());
            } else {
                println!("Successfully wrote files to '{}'", p.display());
            }
        }
        "darwinup" => println!("{}", sd::darwinup(a)?),
        "_gather" => {
            let [dev, out, secs] = a else { return usage("usage: x86sim-ctl simdevice _gather <device dir> <out dir> <seconds>") };
            let deadline = Instant::now() + Duration::from_secs_f64(secs.parse().unwrap_or(120.0));
            let d = x86sim_core::instance::load(Path::new(dev));
            diagnose::gather(Path::new(out), &[d], &sd::Scan::now(), &mut |l| println!("{l}"), Some(deadline), true);
        }
        _ => return usage("usage: x86sim-ctl simdevice getenv|upgrade|logverbose|monitor|diagnose|darwinup ..."),
    }
    Ok(())
}

pub fn main(args: Vec<String>) -> i32 {
    let (cmd, a) = args.split_first().map_or(("", &[][..]), |(c, a)| (c.as_str(), a));
    match run(cmd, a) {
        Ok(()) => 0,
        Err(f) => {
            if !f.msg.is_empty() {
                eprintln!("{}", f.msg);
            }
            f.code
        }
    }
}
