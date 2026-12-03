//! x86sim-ctl <tool> ARGS: the device-driving commands that cli/x86sim, the boot, the tests and scripts run
mod ctl_parts;
use ctl_parts::*;
use std::io::Write;

const TOOLS: &str = "boot, debug, simctl, simdevice, devctl, simtouch, fbring, fb2png, framecheck, fpsmeter, limits, saved, pairs, simenv, jetsam, simaudio, mdnsresponder, fmrelay, prefetch, placeapp, mkplacement, mksimdevice, device, applesim, runtime, test, xcresult, xcrt, xip";

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let tool = if a.is_empty() { String::new() } else { a.remove(0) };
    x86sim_core::log::init(&tool);
    let r = match tool.as_str() {
        "boot" => boot::main(a),
        "debug" => debug::main(a),
        "simctl" => simctl::main(a),
        "simdevice" => simdevice::main(a),
        "devctl" => devctl::main(a),
        "simtouch" => simtouch::main(a),
        "fbring" => fbring::main(a),
        "fb2png" => fb2png::main(a),
        "framecheck" => framecheck::main(a),
        "fpsmeter" => fpsmeter::main(a),
        "limits" => limits::main(a),
        "saved" => saved::main(a),
        "pairs" => pairs::main(a),
        "simenv" => simenv::main(a),
        "jetsam" => jetsam::main(a),
        "simaudio" => simaudio::main(a),
        "mdnsresponder" => mdnsresponder::main(a),
        "fmrelay" => fmrelay::main(a),
        "prefetch" => prefetch::main(a),
        "placeapp" => placement::placeapp(a),
        "mkplacement" => placement::mkplacement(a),
        "mksimdevice" => mksimdevice::main(a),
        "device" => device::main(a),
        "applesim" => applesim::main(a),
        "runtime" => runtime::main(a),
        "test" => test::main(a),
        "xcresult" => xcresult::main(a),
        "xcrt" => xcrt::main(a),
        "xip" => xip::main(a),
        "-h" | "--help" | "help" => {
            println!("usage: x86sim-ctl <tool> [args...]\ntools: {TOOLS}");
            Ok(0)
        }
        t => Err(x86sim_core::exit::fail(2, format!("usage: x86sim-ctl <tool> [args...] (unknown tool {t:?}; tools: {TOOLS})"))),
    };
    let code = x86sim_core::exit::report(r);
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}
