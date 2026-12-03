//! x86sim-ctl fbring: the state of simfb's frame ring (cli/libexec/fbring.py's command; the reader is core ring.rs).
//! fbring.py stays the Python reader for the tools not ported yet (fb2png, framecheck, fpsmeter, simview).
use x86sim_core::ring;

pub fn main(_args: Vec<String>) -> i32 {
    let path = ring::default_path();
    match ring::Ring::new(&path).latest() {
        None => println!("no ring at {}", path.display()),
        Some(f) => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            println!("ring {}: frame {} {}x{} stride {}, {:.3} s old", path.display(), f.seq, f.w, f.h, f.stride, now - f.t_ns as f64 / 1e9);
        }
    }
    0
}
