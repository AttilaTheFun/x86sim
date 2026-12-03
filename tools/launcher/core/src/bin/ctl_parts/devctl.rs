//! x86sim-ctl devctl: not ported yet; runs cli/libexec/devctl.py.
pub fn main(args: Vec<String>) -> i32 {
    crate::fallback("devctl", args)
}
