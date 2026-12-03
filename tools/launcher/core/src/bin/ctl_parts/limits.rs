//! x86sim-ctl limits: not ported yet; runs cli/libexec/limits.py.
pub fn main(args: Vec<String>) -> i32 {
    crate::fallback("limits", args)
}
