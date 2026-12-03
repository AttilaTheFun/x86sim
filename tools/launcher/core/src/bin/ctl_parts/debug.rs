//! x86sim-ctl debug: `x86sim debug`'s command line (x86sim_core::debug)
use serde_json::json;
use std::os::unix::process::CommandExt;
use x86sim_core::debug::{self, Lldb, Request};
use x86sim_core::pyjson::{self, Py};
use x86sim_core::simctl::{Dev, Fail, Res};

const USAGE: &str = "usage: x86sim debug [PHONE] BUNDLEID|PID [--launch | --wait] [--symbols FILE] [--batch] [-o CMD]... [-- LLDB ARGS]
       x86sim debug [PHONE] --start BUNDLEID|PID [--launch | --wait] [--symbols FILE] [-o CMD]...   (JSON)
       x86sim debug [PHONE] --cmd 'COMMAND' [--timeout S]                                         (JSON)
       x86sim debug [PHONE] --stop                                                                (JSON)
  --launch   relaunch the app stopped before dyld runs, then attach (breakpoints in main, initializers, +load)
  --wait     attach as soon as the app runs (you start it)
  --symbols  a .dSYM (or its DWARF file) or an unstripped executable
  --batch    run the -o commands and exit; else an interactive lldb
  --start / --cmd / --stop: the background lldb session of the MCP server's debug tools
lldb: the Swift toolchain's when there is one (set up on first use, or x86sim dev setup lldb), else /usr/bin/lldb.
X86SIM_LLDB=/path/to/lldb uses that one; X86SIM_SWIFT_LLDB=0 skips the Swift lldb.";

enum Mode {
    Lldb,
    Start,
    Cmd(String),
    Stop,
}

fn usage(msg: &str) -> Fail {
    Fail { msg: format!("{msg}{USAGE}"), code: 2 }
}

fn run(mut a: Vec<String>) -> Res<i32> {
    if a.first().map(String::as_str) == Some("--serve-session") {
        let cfg = serde_json::from_str(a.get(1).map_or("", String::as_str)).map_err(|e| usage(&format!("--serve-session: {e}\n")))?;
        return debug::serve(&cfg).map(|_| 0);
    }
    let (mut mode, mut target, mut launch, mut wait, mut symbols, mut batch) = (Mode::Lldb, None, false, false, None, false);
    let (mut ocmds, mut extra, mut timeout) = (vec![], vec![], 30.0);
    let mut it = a.drain(..);
    let need = |v: Option<String>, o: &str| v.ok_or_else(|| usage(&format!("{o} needs a value\n")));
    while let Some(x) = it.next() {
        match x.as_str() {
            "--launch" => launch = true,
            "--wait" => wait = true,
            "--batch" => batch = true,
            "--symbols" => symbols = Some(need(it.next(), "--symbols")?),
            "-o" => ocmds.push(need(it.next(), "-o")?),
            "--start" => (mode, target) = (Mode::Start, Some(need(it.next(), "--start")?)),
            "--cmd" => mode = Mode::Cmd(need(it.next(), "--cmd")?),
            "--timeout" => timeout = need(it.next(), "--timeout")?.parse().map_err(|_| usage("--timeout needs seconds\n"))?,
            "--stop" => mode = Mode::Stop,
            "--" => {
                extra = it.by_ref().collect();
            }
            o if o.starts_with('-') => return Err(usage(&format!("unknown option {o}\n"))),
            _ => target = Some(x),
        }
    }
    let dev = Dev::configured();
    let target = match mode {
        Mode::Cmd(c) => return debug::ask(&dev, &json!({"cmd": c, "timeout": timeout}), timeout).map(|l| out(&l)),
        Mode::Stop => return debug::ask(&dev, &json!({"cmd": "__stop__"}), 10.0).map(|l| out(&l)),
        _ => target.ok_or_else(|| usage(""))?,
    };
    let ll = Lldb::choose()?;
    let req = Request { target: &target, launch, wait, symbols: symbols.as_deref() };
    let at = debug::prepare(&dev, &req, &ll)?;
    if matches!(mode, Mode::Start) {
        println!("{}", pyjson::dumps(&debug::start(&dev, &at, &ll, &ocmds)?, None));
        return Ok(0);
    }
    let mut c = ll.command(&ll.lldb);
    if batch {
        c.arg("-b");
    }
    for cmd in at.setup.iter().chain(&ocmds) {
        c.args(["-o", cmd]);
    }
    let e = c.args(extra).exec();
    Err(Fail { msg: format!("x86sim debug: {}: {e}", ll.lldb.display()), code: 1 })
}

/// The session's answer (exit 0: it answered)
fn out(line: &str) -> i32 {
    println!("{line}");
    0
}

pub fn main(a: Vec<String>) -> i32 {
    let session = a.iter().any(|x| matches!(x.as_str(), "--start" | "--cmd" | "--stop"));
    match run(a) {
        Ok(c) => c,
        // the session modes answer JSON, failures too
        Err(f) if session && f.code != 2 => {
            println!("{}", pyjson::dumps(&pyjson::dict([("ok", Py::Bool(false)), ("error", Py::str(f.msg.trim_start_matches("x86sim debug: ")))]), None));
            1
        }
        Err(f) => {
            eprintln!("{}", f.msg);
            f.code
        }
    }
}
