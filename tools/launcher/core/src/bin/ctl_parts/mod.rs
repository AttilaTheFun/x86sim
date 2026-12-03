//! The tools of x86sim-ctl, one module each, and what they share
pub mod applesim;
pub mod boot;
pub mod debug;
pub mod device;
pub mod devctl;
pub mod fb2png;
pub mod fbring;
pub mod fmrelay;
pub mod fpsmeter;
pub mod framecheck;
pub mod jetsam;
pub mod limits;
pub mod mdnsresponder;
pub mod mksimdevice;
pub mod pairs;
pub mod placement;
pub mod prefetch;
pub mod runtime;
pub mod saved;
pub mod simaudio;
pub mod simctl;
pub mod simdevice;
pub mod simenv;
pub mod simtouch;
pub mod test;
pub mod xcresult;
pub mod xcrt;
pub mod xip;

use std::sync::atomic::{AtomicI32, Ordering};

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNAL.store(sig, Ordering::SeqCst);
}

/// These signals end a follow / recording / test run cleanly instead of killing us: [`stopped`] says when one came
pub fn catch(sigs: &[libc::c_int]) {
    for &s in sigs {
        // SAFETY: the handler only stores an atomic
        unsafe { libc::signal(s, on_signal as *const () as libc::sighandler_t) };
    }
}

/// The signal caught (see [`catch`]), 0 while none came
pub fn signal() -> i32 {
    SIGNAL.load(Ordering::SeqCst)
}

pub fn stopped() -> bool {
    signal() != 0
}

/// clap's parse of a tool's arguments, `prog` its name in usage text (a usage error exits 2, help 0)
pub fn parse<T: clap::Parser>(prog: &str, args: Vec<String>) -> T {
    T::parse_from(std::iter::once(prog.to_string()).chain(args))
}

/// KEY=VALUE arguments (spaces around each trimmed; a key given twice: the last value)
pub fn kv_pairs(a: &[String]) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
    a.iter().map(|kv| kv.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).ok_or_else(|| x86sim_core::exit::fail(2, format!("{kv}: KEY=VALUE expected")))).collect()
}
