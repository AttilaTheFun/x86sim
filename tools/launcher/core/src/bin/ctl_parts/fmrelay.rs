//! x86sim-ctl fmrelay SOCKET USER@MAC: the FoundationModels relay to a Mac (core services/fmrelay.rs; boot-a64.sh
//! starts it with X86SIM_FM_RELAY). Relays until SIGTERM.
use std::path::PathBuf;
use x86sim_core::services::fmrelay;

pub fn main(a: Vec<String>) -> i32 {
    let [sock, mac] = a.as_slice() else {
        eprintln!("{}", fmrelay::USAGE);
        return 1;
    };
    let src = x86sim_core::aot::repo_root().join("host/mmhost");
    match fmrelay::run(PathBuf::from(sock), mac.clone(), src) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("fmrelay: {e}");
            1
        }
    }
}
