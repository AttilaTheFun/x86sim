//! x86sim-ctl simtouch: not ported yet; runs cli/libexec/simtouch.py.
pub fn main(args: Vec<String>) -> i32 {
    crate::fallback("simtouch", args)
}
