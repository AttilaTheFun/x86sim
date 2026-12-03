//! x86sim-ctl mksimdevice DEVICE [JOB...]: makes or refreshes DEVICE for launchd_sim (core mksimdevice.rs; boot-a64.sh
//! runs it at every boot). JOB: a runtime job's label, or label=program[|arg|...|mach:<service>|env:K=V|load].
//! Prints "DEVICE UDID".
pub fn main(a: Vec<String>) -> i32 {
    let Some((dev, jobs)) = a.split_first() else {
        eprintln!("usage: x86sim-ctl mksimdevice DEVICE [JOB...]");
        return 2;
    };
    match x86sim_core::mksimdevice::make(std::path::Path::new(dev), jobs, &x86sim_core::mksimdevice::Env::process()) {
        Ok(udid) => {
            println!("{} {udid}", x86sim_core::devlife::realpath(std::path::Path::new(dev)).display());
            0
        }
        Err(e) => {
            eprintln!("mksimdevice: {e:#}");
            1
        }
    }
}
