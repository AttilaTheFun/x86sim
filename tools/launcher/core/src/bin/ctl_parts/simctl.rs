//! x86sim-ctl simctl: not ported yet; runs cli/libexec/simctl.py.
pub fn main(args: Vec<String>) -> i32 {
    crate::fallback("simctl", args)
}
