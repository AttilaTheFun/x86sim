//! x86sim-ctl: the device-driving commands that used to be Python scripts in cli/libexec, one multicall binary
//! (`x86sim-ctl <tool> <args>`, the same arguments, output and exit status as `cli/libexec/<tool>.py <args>`).
//! cli/x86sim, boot-a64.sh and the other binaries call this; each cli/libexec/<tool>.py is a shim that execs it, for
//! the Python tests and scripts that still run the script by path. Every tool is Rust: none runs Python.
mod ctl_parts;

/// The tools (each was cli/libexec/<tool>.py)
const TOOLS: [&str; 13] = [
    "simctl", "devctl", "simtouch", "fbring", "limits", "saved", "pairs", "simenv", "jetsam", "simaudio", "mdnsresponder", "fmrelay", "prefetch",
];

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
        "limits" => ctl_parts::limits::main(a),
        "saved" => ctl_parts::saved::main(a),
        "pairs" => ctl_parts::pairs::main(a),
        "simenv" => ctl_parts::simenv::main(a),
        // the services a boot starts (boot-a64.sh), each a long-running process
        "jetsam" => ctl_parts::jetsam::main(a),
        "simaudio" => ctl_parts::simaudio::main(a),
        "mdnsresponder" => ctl_parts::mdnsresponder::main(a),
        "fmrelay" => ctl_parts::fmrelay::main(a),
        "prefetch" => ctl_parts::prefetch::main(a),
        _ => {
            eprintln!("x86sim-ctl: unknown tool {tool:?}");
            2
        }
    };
    std::process::exit(code);
}
