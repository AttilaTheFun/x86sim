//! x86sim-ctl mdnsresponder SOCKET: the host mDNSResponder of a phone (core services/mdns.rs; boot-a64.sh starts it,
//! X86SIM_MDNS=0 off). Serves until killed; X86SIM_MDNS_LOG=1 logs every request.
use std::path::Path;
use x86sim_core::services::mdns;

pub fn main(a: Vec<String>) -> i32 {
    let [sock] = a.as_slice() else {
        eprintln!("usage: x86sim-ctl mdnsresponder SOCKET");
        return 2;
    };
    match mdns::run(Path::new(sock)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("x86sim-ctl mdnsresponder: {sock}: {e}");
            1
        }
    }
}
