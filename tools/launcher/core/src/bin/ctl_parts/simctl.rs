//! x86sim-ctl simctl: simctl's developer commands for a device (was a Python script; the logic is
//! x86sim_core::simctl, this is its command line: the same arguments, output and exit statuses).
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use x86sim_core::simctl::{self as sc, Dev, Fail, Res};

const USAGE: &str = r#"x86Sim: simctl's developer commands for the Linux simulator (x86sim launch/terminate/get_app_container/listapps/
push/location/addmedia/log/io/appinfo/install_app_data/icloud_sync). Requests go to host/openurl (the com.x86sim.openurl job inside the device, which does
what CoreSimulatorBridge does in a Mac's device) as one line "req <id> <json>" in <data>/tmp/x86sim-openurl; the
answer is the log line "result <id> <json>" in <data>/var/log/x86sim-openurl.log.

  launch [--console|--console-pty] [--stdout=P] [--stderr=P] [-w|--wait-for-debugger] [--terminate-running-process]
         [--oslog] [--env K=V]... <bundle id> [args...]
         as `simctl launch`; SIMCTL_CHILD_<NAME>=value in our environment becomes NAME=value in the app's.
         --console streams the app's stdout/stderr here until Ctrl-C (or --console-secs N) or the app exits;
         --console-pty does it through a pseudo-terminal (the app's stdout/stderr are a tty, as with simctl).
         --oslog: the app's os_log messages go to <data>/var/log/oslog.<executable>.<pid>.log (x86sim log stream)
  terminate <bundle id>
  get_app_container <bundle id> [app|data|groups|<group id>]
  listapps [--json]
  push <bundle id> <payload.json|->     (or a payload with "Simulator Target Bundle" and no bundle id)
  location set <lat>,<lon> | clear | list | run <scenario> | start|run [--speed=] [--distance=|--interval=] <lat>,<lon>...
  addmedia <file>...                    (images and videos into the Photos library)
  privacy grant|revoke|reset <service> [<bundle id>]   (location, location-always, TCC services: photos, motion, ...)
  log stream [--app <bundle id>] [--process NAME] [--match TEXT]
  io screenshot [out.png] | io recordVideo [--codec h264|hevc] [--secs N] [--fps N] <out.mp4>
  spawn [--env K=V]... [--timeout S] <program> [args...]   a simulator binary run in the device, output and status
  appinfo <bundle id>                   the app's information, as simctl appinfo prints it
  install_app_data <path.xcappdata>     the app's data container replaced by the package's AppData
  icloud_sync                           Apple's answer for a device without an iCloud account
  install <path.app|.ipa|.xcarchive|.zip|.tar.gz|.tar|http(s) URL>   (a device build is made a simulator app first)
  uninstall <bundle id>
"#;

const CMDS: &[&str] = &["install", "uninstall", "spawn", "launch", "terminate", "get_app_container", "listapps", "push", "pidof", "location", "privacy", "addmedia", "log", "io", "appinfo", "install_app_data", "icloud_sync"];

/// The internal commands, for the Python not ported yet (xctest.py, simdevice.py, lldbattach.py, the IDE agent driver):
/// JSON in, JSON out, on the configured device. Errors as the commands': the message on stderr, its exit status.
///   _request <cmd> [<json object>] [--timeout S]   one host/openurl request; its answer (ok or not) as JSON
///   _app <bundle id>                               the installed app's record (Path, CFBundleExecutable, ...) as JSON
///   _pidof <bundle id> [wait S]                    the running app's Darwin pid; nothing and exit 1 when none
///   _nsdesc                                        the JSON on stdin as Foundation's description (monitor's lines)
fn internal(dev: &Dev, cmd: &str, a: &[String]) -> Res<i32> {
    match cmd {
        "_request" => {
            let (Some(c), rest) = (a.first(), a.get(1..).unwrap_or_default()) else { return die("usage: x86sim-ctl simctl _request <cmd> [<json>] [--timeout S]", 2) };
            let mut kw = Value::Object(Map::new());
            let mut timeout = 60u64;
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--timeout" {
                    timeout = rest.get(i + 1).and_then(|t| t.parse::<f64>().ok()).map(|t| t.ceil().max(1.0) as u64).ok_or_else(|| Fail { msg: "x86sim-ctl simctl _request: --timeout needs seconds".into(), code: 2 })?;
                    i += 2;
                } else {
                    kw = serde_json::from_str(&rest[i]).map_err(|e| Fail { msg: format!("x86sim-ctl simctl _request: {e}"), code: 2 })?;
                    i += 1;
                }
            }
            out(&sc::request(dev, c, kw, timeout)?.to_string());
            Ok(0)
        }
        "_app" => {
            let [bid] = a else { return die("usage: x86sim-ctl simctl _app <bundle id>", 2) };
            out(&sc::app_info(dev, bid)?.to_string());
            Ok(0)
        }
        "_pidof" => {
            let wait = match a {
                [_] => 0.0,
                [_, w] => w.parse::<f64>().map_err(|_| Fail { msg: format!("x86sim-ctl simctl _pidof: not seconds: {w}"), code: 2 })?,
                _ => return die("usage: x86sim-ctl simctl _pidof <bundle id> [wait S]", 2),
            };
            match sc::pidof(dev, &a[0], wait)? {
                Some(p) => {
                    out(&p.to_string());
                    Ok(0)
                }
                None => Ok(1),
            }
        }
        _ => {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Fail { msg: format!("x86sim-ctl simctl _nsdesc: {e}"), code: 1 })?;
            let v: Value = serde_json::from_str(&s).map_err(|e| Fail { msg: format!("x86sim-ctl simctl _nsdesc: {e}"), code: 2 })?;
            out(&sc::nsdesc(&v));
            Ok(0)
        }
    }
}

pub fn main(args: Vec<String>) -> i32 {
    if let Some(cmd) = args.first().filter(|c| matches!(c.as_str(), "_request" | "_app" | "_pidof" | "_nsdesc")) {
        return match internal(&Dev::configured(), cmd, &args[1..]) {
            Ok(code) => code,
            Err(f) => {
                let _ = std::io::stdout().flush();
                eprintln!("{}", f.msg);
                f.code
            }
        };
    }
    let Some(cmd) = args.first().filter(|c| CMDS.contains(&c.as_str())).cloned() else {
        eprintln!("{USAGE}");
        return 2;
    };
    let a: Vec<String> = args[1..].to_vec();
    let dev = Dev::configured();
    let r = match cmd.as_str() {
        "install" | "uninstall" => cmd_install(&dev, &cmd, a),
        "spawn" => cmd_spawn(&dev, a),
        "launch" => cmd_launch(&dev, a),
        "terminate" => cmd_terminate(&dev, a),
        "get_app_container" => cmd_container(&dev, a),
        "listapps" => cmd_listapps(&dev, a),
        "push" => cmd_push(&dev, a),
        "pidof" => cmd_pidof(&dev, a),
        "location" => cmd_location(&dev, a),
        "privacy" => cmd_privacy(&dev, a),
        "addmedia" => cmd_addmedia(&dev, a),
        "log" => cmd_log(&dev, a),
        "io" => cmd_io(&dev, a),
        "appinfo" => cmd_appinfo(&dev, a),
        "install_app_data" => cmd_install_app_data(&dev, a),
        _ => cmd_icloud_sync(&dev, a),
    };
    match r {
        Ok(code) => code,
        Err(f) => {
            let _ = std::io::stdout().flush();
            eprintln!("{}", f.msg);
            f.code
        }
    }
}

fn die<T>(msg: impl Into<String>, code: i32) -> Res<T> {
    sc::fail(msg, code)
}

/// A line on stdout, flushed; a reader that went away (`| head`) ends us quietly
fn out(s: &str) {
    let mut o = std::io::stdout().lock();
    if writeln!(o, "{s}").and_then(|_| o.flush()).is_err() {
        std::process::exit(1);
    }
}

fn out_bytes(b: &[u8]) {
    let mut o = std::io::stdout().lock();
    if o.write_all(b).and_then(|_| o.flush()).is_err() {
        std::process::exit(1);
    }
}

// ---- Ctrl-C / SIGTERM: the follows and the recorder end as they did on KeyboardInterrupt / their signal handler ----

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn catch(sigs: &[libc::c_int]) {
    for &s in sigs {
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as *const () as usize;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(s, &sa, std::ptr::null_mut());
        }
    }
}

fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// The next argument (a missing one: the error Python's IndexError gave, exit 1)
fn next_arg(a: &mut Vec<String>, what: &str) -> Res<String> {
    if a.is_empty() {
        return die(format!("x86sim: {what} needs a value"), 1);
    }
    Ok(a.remove(0))
}

use sc::float_arg;

fn cmd_pidof(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.len() != 1 {
        return die("usage: x86sim pidof <bundle id>", 2);
    }
    match sc::pidof(dev, &a[0], 0.0)? {
        Some(p) => out(&p.to_string()),
        None => return die(format!("x86sim pidof: {} is not running", a[0]), 1),
    }
    Ok(0)
}

fn cmd_launch(dev: &Dev, mut a: Vec<String>) -> Res<i32> {
    let mut l = sc::Launch::default();
    // --console / --console-pty: the last one given
    let (mut console, mut pty, mut oslog, mut secs) = (false, false, false, None);
    while a.first().is_some_and(|x| x.starts_with('-')) {
        let x = a.remove(0);
        match x.as_str() {
            "--console" => (console, pty) = (true, false),
            "--console-pty" => (console, pty) = (false, true),
            _ if x.starts_with("--console-secs") => {
                let v = match x.split_once('=') {
                    Some((_, v)) => v.to_string(),
                    None => next_arg(&mut a, "--console-secs")?,
                };
                secs = Some(float_arg(&v, "--console-secs")?);
            }
            _ if x.starts_with("--stdout=") => l.stdout = Some(x["--stdout=".len()..].to_string()),
            _ if x.starts_with("--stderr=") => l.stderr = Some(x["--stderr=".len()..].to_string()),
            "-w" | "--wait-for-debugger" => l.wait_for_debugger = true,
            "--terminate-running-process" => l.terminate = true,
            "--oslog" => oslog = true,
            "--env" => {
                let kv = next_arg(&mut a, "--env")?;
                let Some((k, v)) = kv.split_once('=') else { return die(format!("x86sim launch: --env {kv}: not K=V"), 1) };
                l.env.insert(k.into(), json!(v));
            }
            "--" => break,
            _ => return die(format!("x86sim launch: unknown option {x}"), 2),
        }
    }
    if a.is_empty() {
        return die(USAGE, 2);
    }
    l.bundle = a[0].clone();
    l.args = a[1..].to_vec();
    sc::simctl_child_env(&mut l.env);
    if oslog {
        for (k, v) in sc::oslog_env(dev) {
            l.env.insert(k, json!(v));
        }
    }
    let (mut master, mut slave) = (-1, -1);
    let mut outs: Vec<(PathBuf, bool)> = vec![];
    if pty {
        // as simctl --console-pty: the app's stdout and stderr are a pseudo-terminal (isatty, line-buffered stdio). A
        // Linux pty's slave, opened by path through the container's view of the Linux root.
        let (m, s) = openpty().map_err(|e| Fail { msg: format!("x86sim launch: openpty: {e}"), code: 1 })?;
        (master, slave) = (m, s);
        let name = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(s, &mut t);
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(s, libc::TCSAFLUSH, &t);
            let p = libc::ttyname(s);
            if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
        };
        let p = format!("{}{name}", sc::DVIEW);
        l.stdout = Some(p.clone());
        l.stderr = Some(p);
    } else if console {
        // simctl --console hands the app a pty / pipe; FrontBoard here takes file paths (as the Bridge's
        // __StandardOutPath), so the app writes files in the device's tmp and we follow them
        let d = dev.data().join("tmp/x86sim-console");
        let _ = std::fs::create_dir_all(&d);
        for s in ["stdout", "stderr"] {
            let p = d.join(format!("{}.{s}", l.bundle));
            if let Err(e) = std::fs::File::create(&p) {
                return die(format!("x86sim launch: {}: {e}", p.display()), 1);
            }
            let rel = format!("tmp/x86sim-console/{}.{s}", l.bundle);
            if s == "stdout" {
                l.stdout = Some(rel);
            } else {
                l.stderr = Some(rel);
            }
            outs.push((p, s == "stdout"));
        }
    }
    let pid = sc::launch(dev, &l)?;
    out(&format!("{}: {pid}", l.bundle));
    if l.wait_for_debugger {
        eprintln!("x86sim: {} waits for a debugger (pid {pid}); see README: Debugging", l.bundle);
    }
    // --console-secs 0: no limit
    let until = secs.filter(|s| *s != 0.0).map(|s| Instant::now() + Duration::from_secs_f64(s.max(0.0)));
    let gone = move || !sc::app_running(pid);
    let stop: Option<&dyn Fn() -> bool> = if pid > 0 { Some(&gone) } else { None };
    if pty {
        catch(&[libc::SIGINT]);
        // the app holds its own slave now
        unsafe { libc::close(slave) };
        relay_pty(master, until, stop);
    } else if console {
        catch(&[libc::SIGINT]);
        follow(&outs, until, stop);
    }
    Ok(0)
}

fn openpty() -> std::io::Result<(i32, i32)> {
    let (mut m, mut s) = (-1, -1);
    if unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((m, s))
}

/// Copies what the app writes to the pty to our stdout until Ctrl-C, `until`, or stop() (the app exited)
fn relay_pty(master: i32, until: Option<Instant>, stop: Option<&dyn Fn() -> bool>) {
    let mut last: Option<Instant> = None;
    let mut buf = vec![0u8; 65536];
    while !stopped() && until.is_none_or(|u| Instant::now() < u) {
        let mut pfd = libc::pollfd { fd: master, events: libc::POLLIN, revents: 0 };
        let n = unsafe { libc::poll(&mut pfd, 1, 500) };
        if n > 0 {
            let r = unsafe { libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if r <= 0 {
                // EIO: no process has the slave open any more
                if r < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            out_bytes(&buf[..r as usize]);
        } else if n == 0 {
            if let Some(stop) = stop {
                if last.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                    last = Some(Instant::now());
                    if stop() {
                        break;
                    }
                }
            }
        }
    }
}

/// tail -F the files to our stdout (true) / stderr until Ctrl-C, `until`, or stop() (then 0.5 s more for the rest)
fn follow(paths: &[(PathBuf, bool)], mut until: Option<Instant>, mut stop: Option<&dyn Fn() -> bool>) {
    let mut pos = vec![0u64; paths.len()];
    while !stopped() {
        for (i, (p, to_out)) in paths.iter().enumerate() {
            let Ok(mut f) = std::fs::File::open(p) else { continue };
            use std::io::{Read, Seek, SeekFrom};
            let _ = f.seek(SeekFrom::Start(pos[i]));
            let mut b = vec![];
            let _ = f.read_to_end(&mut b);
            if !b.is_empty() {
                pos[i] += b.len() as u64;
                if *to_out {
                    out_bytes(&b);
                } else {
                    let mut e = std::io::stderr().lock();
                    let _ = e.write_all(&b);
                    let _ = e.flush();
                }
            }
        }
        if until.is_some_and(|u| Instant::now() > u) {
            return;
        }
        if let Some(s) = stop {
            if s() {
                std::thread::sleep(Duration::from_millis(300));
                stop = None;
                until = Some(Instant::now() + Duration::from_millis(500));
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn cmd_terminate(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.len() != 1 {
        return die("usage: x86sim terminate <bundle id>", 2);
    }
    sc::terminate(dev, &a[0])?;
    Ok(0)
}

fn cmd_container(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.is_empty() {
        return die("usage: x86sim get_app_container <bundle id> [app|data|groups|<group id>]", 2);
    }
    for l in sc::container(dev, &a[0], a.get(1).map(String::as_str).unwrap_or("app"))? {
        out(&l);
    }
    Ok(0)
}

fn cmd_listapps(dev: &Dev, a: Vec<String>) -> Res<i32> {
    let apps = sc::listapps(dev)?;
    if a.iter().any(|x| x == "--json") {
        out(&sc::py_json(&Value::Object(apps), 2));
    } else {
        out_bytes(sc::listapps_text(&apps).as_bytes());
    }
    Ok(0)
}

fn cmd_push(dev: &Dev, a: Vec<String>) -> Res<i32> {
    let (bid, src) = match a.len() {
        1 => (None, a[0].clone()),
        2 => (Some(a[0].clone()), a[1].clone()),
        _ => return die("usage: x86sim push [bundle id] <payload.json|->", 2),
    };
    let text = if src == "-" {
        let mut s = vec![];
        use std::io::Read;
        std::io::stdin().read_to_end(&mut s).map(|_| s)
    } else {
        std::fs::read(&src)
    }
    .map_err(|e| Fail { msg: format!("x86sim push: {src}: {e}"), code: 1 })?;
    let payload: Value = serde_json::from_slice(&text).map_err(|e| Fail { msg: format!("x86sim push: {src}: not JSON: {e}"), code: 1 })?;
    out(&sc::push(dev, bid.as_deref(), &payload)?);
    Ok(0)
}

fn cmd_location(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if let Some(t) = sc::location_cmd(dev, &a, &mut std::io::stdin())? {
        out(&t);
    }
    Ok(0)
}

fn cmd_privacy(dev: &Dev, a: Vec<String>) -> Res<i32> {
    sc::privacy_cmd(dev, &a)?;
    Ok(0)
}

fn cmd_addmedia(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.is_empty() {
        return die("usage: x86sim addmedia <image or video>...", 2);
    }
    let n = sc::addmedia(dev, &a)?;
    out(&format!("x86sim addmedia: added {n}"));
    Ok(0)
}

fn cmd_log(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.first().map(String::as_str) != Some("stream") {
        return die("usage: x86sim log stream [--app <bundle id>] [--process NAME] [--match TEXT]", 2);
    }
    let a = &a[1..];
    let val = |k: &str| -> Res<Option<String>> {
        match a.iter().position(|x| x == k) {
            None => Ok(None),
            Some(i) => match a.get(i + 1) {
                Some(v) => Ok(Some(v.clone())),
                None => die(format!("x86sim log: {k} needs a value"), 1),
            },
        }
    };
    let matching = val("--match")?;
    let mut proc_ = val("--process")?;
    if let Some(bid) = val("--app")? {
        if proc_.is_none() {
            proc_ = sc::app_info(dev, &bid)?.get("CFBundleExecutable").and_then(|v| v.as_str().map(String::from));
        }
        let r = sc::relaunch_with_oslog(dev, &bid)?;
        let pid = r.get("pid").map(sc::py_repr).unwrap_or_else(|| "None".into());
        eprintln!("x86sim: {bid} relaunched with os_log to a file (pid {pid})");
    }
    catch(&[libc::SIGINT]);
    sc::log_stream(dev, proc_.as_deref(), matching.as_deref(), &mut |l| out(l), &stopped);
    Ok(0)
}

fn cmd_io(dev: &Dev, a: Vec<String>) -> Res<i32> {
    match a.first().map(String::as_str) {
        Some("screenshot") => {
            let o = a.get(1).cloned().unwrap_or_else(|| "screenshot.png".into());
            sc::screenshot(&sc::device_ring(dev), Path::new(&o))?;
            out(&o);
            Ok(0)
        }
        Some("recordVideo") => record(dev, a[1..].to_vec()),
        _ => die("usage: x86sim io screenshot [out.png] | io recordVideo [--codec h264|hevc] [--secs N] [--fps N] <out.mp4>", 2),
    }
}

/// io recordVideo: until Ctrl-C (SIGINT) or SIGTERM (a tool stopping the recording) or --secs
fn record(dev: &Dev, mut a: Vec<String>) -> Res<i32> {
    let mut o = sc::Record::default();
    while a.first().is_some_and(|x| x.starts_with("--")) {
        let x = a.remove(0);
        let v = match x.split_once('=') {
            Some((_, v)) => v.to_string(),
            None => next_arg(&mut a, &x)?,
        };
        if x.starts_with("--codec") {
            o.codec = v;
        } else if x.starts_with("--secs") {
            o.secs = Some(float_arg(&v, "--secs")?);
        } else if x.starts_with("--fps") {
            o.fps = v.trim().parse().map_err(|_| Fail { msg: format!("x86sim: --fps: not a whole number: {}", sc::py_repr_str(&v)), code: 1 })?;
        }
    }
    if a.len() != 1 {
        return die("usage: x86sim io recordVideo [--codec h264|hevc] [--secs N] [--fps N] <out.mp4>", 2);
    }
    catch(&[libc::SIGINT, libc::SIGTERM]);
    sc::record(&sc::device_ring(dev), Path::new(&a[0]), &o, &stopped, &mut |l| eprintln!("{l}"))?;
    Ok(0)
}

fn cmd_spawn(dev: &Dev, mut a: Vec<String>) -> Res<i32> {
    let (mut env, mut timeout) = (Map::new(), 120.0);
    while a.first().is_some_and(|x| x.starts_with("--")) {
        match a[0].as_str() {
            "--env" => {
                let kv = a.get(1).cloned().map_or_else(|| die("x86sim spawn: --env needs K=V", 1), Ok)?;
                let (k, v) = kv.split_once('=').unwrap_or((&kv, ""));
                env.insert(k.to_string(), json!(v));
                a.drain(..2);
            }
            "--timeout" => {
                let v = a.get(1).cloned().map_or_else(|| die("x86sim spawn: --timeout needs seconds", 1), Ok)?;
                timeout = float_arg(&v, "--timeout")?;
                a.drain(..2);
            }
            o => return die(format!("x86sim spawn: unknown option {o}"), 2),
        }
    }
    if a.is_empty() {
        return die("usage: x86sim spawn [--env K=V]... [--timeout S] PROGRAM [args...]", 2);
    }
    sc::simctl_child_env(&mut env);
    let st = sc::spawn(dev, &a[0], &a[1..], &env, timeout, &mut |b| out_bytes(b), &mut |l| eprintln!("{l}"))?;
    Ok(sc::spawn_exit(st))
}

/// install / uninstall (core apps.rs); a device that is not booted: simctl's 405 (exit 149)
fn cmd_install(dev: &Dev, cmd: &str, a: Vec<String>) -> Res<i32> {
    let [arg] = &a[..] else { return die(format!("usage: x86sim {cmd} {}", if cmd == "install" { "<path.app|.ipa|.xcarchive|.zip|.tar.gz|.tar|http(s) URL>" } else { "<bundle id>" }), 2) };
    if cmd == "install" && !arg.starts_with("http://") && !arg.starts_with("https://") && !Path::new(arg).exists() {
        return die(format!("x86sim install: {arg}: no such file"), 2);
    }
    let r = if cmd == "install" {
        x86sim_core::apps::install_at(&dev.dir, arg.trim_end_matches('/')).map(|i| {
            for n in i.converted.iter().flat_map(|p| &p.notes) {
                eprintln!("devapp: {n}");
            }
            i.answer
        })
    } else {
        x86sim_core::apps::uninstall_at(&dev.dir, arg)
    };
    match r {
        Ok(t) => {
            out(&t);
            Ok(0)
        }
        Err(e) => Err(e.downcast::<Fail>().unwrap_or_else(|e| Fail { msg: format!("x86sim {cmd}: {e:#}"), code: 1 })),
    }
}

fn cmd_appinfo(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.len() != 1 {
        return die("Show information about an installed application.\nUsage: x86sim appinfo <device> <bundle identifier>", 2);
    }
    out(&sc::appinfo(dev, &a[0])?);
    Ok(0)
}

fn cmd_install_app_data(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if a.len() != 1 {
        return die("Install an xcappdata package to a device, replacing the current contents of the container.\nUsage: x86sim install_app_data <device> <path to xcappdata package>", 2);
    }
    sc::install_app_data(dev, &a[0])?;
    Ok(0)
}

fn cmd_icloud_sync(dev: &Dev, a: Vec<String>) -> Res<i32> {
    if !a.is_empty() {
        return die("Trigger iCloud sync on a device.\nUsage: x86sim icloud_sync <device>", 2);
    }
    sc::icloud_sync(dev)?;
    Ok(0)
}
