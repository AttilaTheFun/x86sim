//! The tools of x86sim-ctl, one module each (see ctl.rs)
pub mod applesim;
pub mod device;
pub mod devctl;
pub mod fb2png;
pub mod fbring;
pub mod fpsmeter;
pub mod framecheck;
pub mod limits;
pub mod mksimdevice;
pub mod pairs;
pub mod runtime;
pub mod saved;
pub mod simctl;
pub mod simenv;
pub mod simtouch;

/// clap's parse of a tool's arguments, `prog` its name in usage text (a usage error exits 2, help 0)
pub fn parse<T: clap::Parser>(prog: &str, args: Vec<String>) -> T {
    T::parse_from(std::iter::once(prog.to_string()).chain(args))
}

/// A tool's result as its exit status (an error said on stderr; exit::Exit carries its own status)
pub fn run(r: anyhow::Result<i32>) -> i32 {
    r.unwrap_or_else(|e| {
        eprintln!("{e:#}");
        x86sim_core::exit::code(&e)
    })
}
