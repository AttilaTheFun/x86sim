//! x86sim-ctl fbring: not ported yet; runs cli/libexec/fbring.py.
pub fn main(args: Vec<String>) -> i32 {
    crate::fallback("fbring", args)
}
