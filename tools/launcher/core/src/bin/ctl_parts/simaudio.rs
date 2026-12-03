//! x86sim-ctl simaudio SOCKET: the phone's audio devices on Linux (core services/simaudio.rs; boot-a64.sh starts it on
//! every boot). Serves until killed.
use std::path::Path;
use x86sim_core::services::simaudio;

pub fn main(a: Vec<String>) -> i32 {
    let [sock] = a.as_slice() else {
        eprintln!("usage: x86sim-ctl simaudio SOCKET");
        return 2;
    };
    match simaudio::run(Path::new(sock)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("x86sim-ctl simaudio: {sock}: {e}");
            1
        }
    }
}
