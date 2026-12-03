//! x86sim-ctl devctl CMD ARGS: simctl's device settings / erase / clone / app logs on the configured device
//! ($X86SIM_DEVICE: cli/x86sim picks it), core devctl.rs. Ctrl-C ends pbsync and a followed log with status 0.
use std::sync::atomic::{AtomicBool, Ordering};
use x86sim_core::devctl;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_int(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn main(args: Vec<String>) -> i32 {
    // (internal, for the Python not ported yet, simdevice.py's upgrade: the pids of anything booting, running or
    // stopping the device, core devlife.rs; -1 its launchd_sim)
    if args.len() == 1 && args[0] == "boot_processes" {
        let p: Vec<String> = devctl::boot_processes(&devctl::config_device()).iter().map(i64::to_string).collect();
        println!("{}", p.join(" "));
        return 0;
    }
    let Some(cmd) = args.first().filter(|c| devctl::COMMANDS.contains(&c.as_str())) else {
        eprintln!("{}", devctl::USAGE);
        return 2;
    };
    if matches!(cmd.as_str(), "pbsync" | "applog") {
        unsafe { libc::signal(libc::SIGINT, on_int as *const () as libc::sighandler_t) };
    }
    let (mut out, mut err, mut stdin) = (std::io::stdout(), std::io::stderr(), std::io::stdin());
    let stop = || STOP.load(Ordering::Relaxed);
    let mut io = devctl::Io { out: &mut out, err: &mut err, stdin: &mut stdin, stop: &stop };
    devctl::run(&devctl::config_device(), cmd, &args[1..], &mut io)
}
