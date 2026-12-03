//! x86sim-ctl saved: saved device states (core saved.rs); the arguments, output and exit status of the
//! Python tool it replaced. `saved test` runs `x86sim test` (cli/libexec/xctest.py, still Python) on a fresh device made
//! from the state.
use std::process::{Child, Command};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};
use x86sim_core::pyjson;
use x86sim_core::saved::{self, Fail, R};

const DOC: &str = "x86Sim: saved device states (x86sim saved; MCP sim_saved; pool up --from; x86sim test --from-saved).

    saved save PHONE NAME [--replace]    keep PHONE's state (off) under NAME: var/saved/<name>/ (a reflink copy: no
                                         space until one of them changes, on btrfs / XFS)
    saved list [--sizes] [--json]        the saved states: model, OS, from which device, when (--sizes, --json: size)
    saved delete NAME
    saved restore NAME NEWPHONE [--replace]
                                         a new device NEWPHONE made from it (its own paths and UDID, as clone);
                                         --replace: NEWPHONE exists and is off: it is deleted first (back to the state)
    saved test NAME [x86sim test args...]
                                         x86sim test on a fresh device made from NAME: made, booted, the tests run,
                                         then stopped and deleted (kept with --keep-device); exit = the tests' exit

A saved state is a device folder taken while the device is off, with its apps, data and settings (the same copy that
x86sim clone makes, kept apart from the devices). One saved after the device reached its home screen boots its copies
without the first boot's work. Disk: on a file system without reflinks every save and restore is a full copy (the
size `saved list` shows).";

fn fail(f: Fail) -> i32 {
    eprintln!("{}", f.text);
    f.code
}

fn split_replace(a: &[String]) -> (bool, Vec<String>) {
    (a.iter().any(|x| x == "--replace"), a.iter().filter(|x| *x != "--replace").cloned().collect())
}

fn cmd_save(a: &[String]) -> R<()> {
    let (replace, a) = split_replace(a);
    if a.len() != 2 {
        return saved::die("usage: x86sim saved save PHONE NAME [--replace]", 2);
    }
    println!("{}", saved::save(&a[0], &a[1], replace)?);
    Ok(())
}

fn cmd_list(a: &[String]) -> R<()> {
    let json = a.iter().any(|x| x == "--json");
    let es = saved::entries(json || a.iter().any(|x| x == "--sizes"));
    if json {
        println!("{}", pyjson::dumps(&pyjson::Py::List(es), Some(2)));
    } else {
        print!("{}", saved::list_text(&es));
    }
    Ok(())
}

fn cmd_delete(a: &[String]) -> R<()> {
    if a.len() != 1 {
        return saved::die("usage: x86sim saved delete NAME", 2);
    }
    println!("{}", saved::delete(&a[0])?);
    Ok(())
}

fn cmd_restore(a: &[String]) -> R<()> {
    let (replace, a) = split_replace(a);
    if a.len() != 2 {
        return saved::die("usage: x86sim saved restore NAME NEWPHONE [--replace]", 2);
    }
    let (dst, log) = saved::restore(&a[0], &a[1], replace)?;
    println!("{}", dst.display());
    eprintln!("{log}");
    Ok(())
}

/// The signal that interrupted `saved test` (SIGINT, SIGTERM), 0 while none did
static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNAL.store(sig, Ordering::SeqCst);
}

enum Wait {
    Exited(i32),
    TimedOut,
    Interrupted,
}

/// Waits for `c` up to `limit` (None: no limit) or until a signal comes. As Python's subprocess.run: a child still
/// running at the limit or at an interrupt is killed, unless `keep_on_interrupt` (the tests' own run, which takes the
/// interrupt itself: SIGTERM is passed to it as SIGINT, as the former Python did).
fn wait(mut c: Child, limit: Option<Duration>, keep_on_interrupt: bool) -> Wait {
    let t0 = Instant::now();
    loop {
        if let Ok(Some(st)) = c.try_wait() {
            return Wait::Exited(st.code().unwrap_or(1));
        }
        let sig = SIGNAL.load(Ordering::SeqCst);
        if sig != 0 {
            if keep_on_interrupt {
                if sig == libc::SIGTERM {
                    // SAFETY: plain libc call on our own child's pid
                    unsafe { libc::kill(c.id() as i32, libc::SIGINT) };
                }
            } else {
                let _ = c.kill();
                let _ = c.wait();
            }
            return Wait::Interrupted;
        }
        if limit.is_some_and(|l| t0.elapsed() >= l) {
            let _ = c.kill();
            let _ = c.wait();
            return Wait::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// x86sim test on a fresh device made from a saved state; the device goes when the run ends
fn cmd_test(a: &[String]) -> R<i32> {
    if a.is_empty() || a[0].starts_with('-') {
        return saved::die("usage: x86sim saved test NAME [x86sim test args...]  (or x86sim test --from-saved NAME ...)", 2);
    }
    let name = &a[0];
    let keep = a[1..].iter().any(|x| x == "--keep-device");
    let rest: Vec<&String> = a[1..].iter().filter(|x| *x != "--keep-device").collect();
    let s = saved::slug(name)?;
    let new = format!("{}-run-{}", s.chars().take(14).collect::<String>(), std::process::id());
    let (dst, _) = saved::restore(name, &new, false)?;
    eprintln!("x86sim test: on {new}, made from saved {name}");
    // from here an interrupt (Ctrl-C, SIGTERM) still stops and deletes the device
    // SAFETY: installing a handler that only stores an atomic
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    let x = saved::x86sim();
    let run = || -> R<i32> {
        let step = |args: &[&std::ffi::OsStr], limit: u64, what: String| -> R<Option<i32>> {
            let c = Command::new(&x).args(args).spawn().or_else(|e| saved::die(format!("{}: {e}", x.display()), 1))?;
            match wait(c, Some(Duration::from_secs(limit)), false) {
                Wait::Exited(0) => Ok(None),
                Wait::Exited(_) => saved::die(what, 1),
                Wait::Interrupted => Ok(Some(130)),
                Wait::TimedOut => saved::die(format!("x86sim {} did not answer in {limit} s", args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")), 1),
            }
        };
        let d = dst.as_os_str();
        if let Some(c) = step(&["start".as_ref(), d, "--wait".as_ref(), "300".as_ref()], 600, format!("{new} did not start (host limits? x86sim limits check)"))? {
            return Ok(c);
        }
        // a home screen before the tests (as x86sim test expects of a booted device)
        if let Some(c) = step(&["--phone".as_ref(), d, "wait".as_ref(), "home".as_ref(), "300".as_ref()], 360, format!("{new} did not reach its home screen in 300 s"))? {
            return Ok(c);
        }
        let c = Command::new(&x).arg("test").arg(d).args(&rest).spawn().or_else(|e| saved::die(format!("{}: {e}", x.display()), 1))?;
        Ok(match wait(c, None, true) {
            Wait::Exited(code) => code,
            _ => 130,
        })
    };
    let r = run();
    if let Err(f) = &r {
        eprintln!("{}", f.text);
    }
    let _ = x86sim_core::devlife::output_within(Command::new(&x).arg("stop").arg(&dst), Duration::from_secs(180));
    if keep {
        eprintln!("x86sim test: kept {new} (x86sim device delete {new})");
    } else {
        let _ = x86sim_core::devlife::output_within(Command::new(&x).args(["device", "delete"]).arg(&dst).arg("--stop"), Duration::from_secs(300));
    }
    // a failure's message is out already
    r.or_else(|f| Ok(f.code))
}

pub fn main(a: Vec<String>) -> i32 {
    if a.is_empty() || matches!(a[0].as_str(), "-h" | "--help" | "help") {
        println!("{DOC}");
        return 0;
    }
    let rest = &a[1..];
    let r = match a[0].as_str() {
        "save" => cmd_save(rest).map(|_| 0),
        "list" | "ls" => cmd_list(rest).map(|_| 0),
        "delete" | "rm" => cmd_delete(rest).map(|_| 0),
        "restore" => cmd_restore(rest).map(|_| 0),
        "test" => cmd_test(rest),
        c => saved::die(format!("unknown command {c} (x86sim saved help)"), 2),
    };
    r.unwrap_or_else(fail)
}
