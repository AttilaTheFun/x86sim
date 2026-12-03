//! x86sim-ctl: the device-driving commands that used to be Python scripts in cli/libexec, one multicall binary
//! (`x86sim-ctl <tool> <args>`, the same arguments, output and exit status as `cli/libexec/<tool>.py <args>`).
//! cli/x86sim, boot-a64.sh and the other binaries call this; each cli/libexec/<tool>.py that is ported is a shim
//! that execs it, for the Python tests that still run the script by path.
//!
//! A tool not ported yet runs its Python script (`fallback`), so callers can switch to x86sim-ctl first.
mod ctl_parts;

use std::os::unix::process::CommandExt;
use std::process::Command;
use x86sim_core::aot::repo_root;

/// tool name, its script under cli/libexec, ported (false: runs the script)
const TOOLS: [(&str, &str); 8] = [
    ("simctl", "simctl.py"),
    ("devctl", "devctl.py"),
    ("simtouch", "simtouch.py"),
    ("fbring", "fbring.py"),
    ("limits", "limits.py"),
    ("saved", "saved.py"),
    ("pairs", "pairs.py"),
    ("simenv", "simenv.py"),
];

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    if a.is_empty() || matches!(a[0].as_str(), "-h" | "--help" | "help") {
        println!("usage: x86sim-ctl <tool> [args...]\ntools: {}", TOOLS.map(|t| t.0).join(", "));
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
        _ => {
            eprintln!("x86sim-ctl: unknown tool {tool:?}");
            2
        }
    };
    std::process::exit(code);
}

/// Run cli/libexec/<script> with these arguments in place of this process (a tool not ported yet)
pub fn fallback(tool: &str, args: Vec<String>) -> i32 {
    let script = TOOLS.iter().find(|t| t.0 == tool).map(|t| t.1).unwrap_or(tool);
    let e = Command::new("python3").arg(repo_root().join("cli/libexec").join(script)).args(args).exec();
    eprintln!("x86sim-ctl {tool}: python3: {e}");
    127
}
