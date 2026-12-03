//! x86sim-ctl: the device-driving commands that used to be Python scripts in cli/libexec, one multicall binary
//! (`x86sim-ctl <tool> <args>`, the same arguments, output and exit status the scripts had). cli/x86sim, boot-a64.sh,
//! the other binaries, the tests and the Python not ported yet call this. Every tool is Rust: none runs Python.
mod ctl_parts;

/// The tools (each was a cli/libexec/<tool>.py)
const TOOLS: [&str; 15] = ["simctl", "devctl", "simtouch", "fbring", "fb2png", "framecheck", "fpsmeter", "limits", "saved", "pairs", "simenv", "mksimdevice", "device", "applesim", "runtime"];

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    if a.is_empty() || matches!(a[0].as_str(), "-h" | "--help" | "help") {
        println!("usage: x86sim-ctl <tool> [args...]\ntools: {}", TOOLS.join(", "));
        return;
    }
    let tool = a.remove(0);
    let code = match tool.as_str() {
        "simctl" => ctl_parts::simctl::main(a),
        "devctl" => ctl_parts::devctl::main(a),
        "simtouch" => ctl_parts::simtouch::main(a),
        "fbring" => ctl_parts::fbring::main(a),
        "fb2png" => ctl_parts::fb2png::main(a),
        "framecheck" => ctl_parts::framecheck::main(a),
        "fpsmeter" => ctl_parts::fpsmeter::main(a),
        "limits" => ctl_parts::limits::main(a),
        "saved" => ctl_parts::saved::main(a),
        "pairs" => ctl_parts::pairs::main(a),
        "simenv" => ctl_parts::simenv::main(a),
        "mksimdevice" => ctl_parts::run(ctl_parts::mksimdevice::main(a)),
        "device" => ctl_parts::run(ctl_parts::device::main(a)),
        "applesim" => ctl_parts::run(ctl_parts::applesim::main(a)),
        "runtime" => ctl_parts::run(ctl_parts::runtime::main(a)),
        _ => {
            eprintln!("x86sim-ctl: unknown tool {tool:?}");
            2
        }
    };
    std::process::exit(code);
}
