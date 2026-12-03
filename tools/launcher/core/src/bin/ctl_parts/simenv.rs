//! x86sim-ctl simenv: not ported yet; runs cli/libexec/simenv.py.
pub fn main(args: Vec<String>) -> i32 {
    crate::fallback("simenv", args)
}
