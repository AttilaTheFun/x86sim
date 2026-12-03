//! x86sim-ctl prefetch: the boot's page-cache warmup (core services/prefetch.rs; boot-a64.sh, boot-inner.sh)
use x86sim_core::services::prefetch;

const USAGE: &str = "usage: x86sim-ctl prefetch record HOTFILE FILE... | record-seq HOTFILE SECS STEP FILE... | read HOTFILE... | apply HOTFILE...";

pub fn main(a: Vec<String>) -> i32 {
    let r = match (a.first().map(String::as_str), a.len()) {
        (Some("record"), 2..) => prefetch::record(&a[1], &a[2..]),
        (Some("record-seq"), 5..) => match (a[2].parse(), a[3].parse()) {
            (Ok(secs), Ok(step)) => prefetch::record_seq(&a[1], secs, step, &a[4..]),
            _ => Err(std::io::Error::other("SECS and STEP must be numbers")),
        },
        (Some("read"), 2..) => {
            a[1..].iter().filter_map(|h| prefetch::read_ordered(h)).for_each(|n| println!("prefetch: read {} MB", n >> 20));
            Ok(())
        }
        (Some("apply"), 2..) => {
            a[1..].iter().filter_map(|h| prefetch::apply(h)).for_each(|n| println!("prefetch: requested {} MB", n >> 20));
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return 1;
        }
    };
    if let Err(e) = r {
        eprintln!("x86sim-ctl prefetch: {e}");
        return 1;
    }
    0
}
