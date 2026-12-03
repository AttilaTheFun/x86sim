//! x86sim-ctl applesim problem [PLATFORM]: why Apple's simulator parts (SimulatorHID, CoreSimulatorBridge from the
//! user's Xcode.xip) are missing for PLATFORM (ios, tvos, watchos, xros; default every one): printed, exit 1; nothing
//! and exit 0 when they are there (boot-a64.sh: no input without them)
pub fn main(a: Vec<String>) -> i32 {
    match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["problem", rest @ ..] if rest.len() <= 1 => match x86sim_core::applesim::problem(rest.first().copied()) {
            Some(p) => {
                println!("{p}");
                1
            }
            None => 0,
        },
        _ => {
            eprintln!("usage: x86sim-ctl applesim problem [ios|tvos|watchos|xros]");
            2
        }
    }
}
