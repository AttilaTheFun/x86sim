//! x86sim-ctl limits: host resource limits for booting devices (core limits.rs, docs/LIMITS.md); the arguments,
//! output and exit status of the old cli/libexec/limits.py (argparse's usage and errors included).
//!
//!   gate DEVICE [--owner PID] [--ttl S] [--wait S] [--json]
//!       may DEVICE boot now? Under a host-wide lock: count the running devices and the boots already let through
//!       (claims), check memory and load, and claim a slot for DEVICE (owned by PID, default the parent process; --ttl:
//!       the claim also ends S seconds after it was made). Exit 0: go; 3: a limit is reached (the reason on stderr, or
//!       in the JSON); with --wait, try again every 2 s for up to S seconds first.
//!   check [DEVICE] [--json]   as gate, but claims nothing
//!   status [--json]           the limits and what is in use
//!   set KEY=VALUE...          host-wide settings in ~/.config/x86sim/limits.env (VALUE empty: remove it)
//!   device DEVICE [FIELD=VALUE...] [--json]
//!                             a device's own caps (launcher.json: mem_max cpu_quota cpu_weight io_max io_iops;
//!                             empty: the host-wide default)
//!   device-env DEVICE         `export K=V` lines for the per-device limits in DEVICE's launcher.json that the
//!                             environment does not set (boot-a64.sh evaluates them before reading the config)
//!   release DEVICE [--owner PID]
//!                             drop DEVICE's claim (a boot that gave up before its container started)
use x86sim_core::limits::{self as lim, EXIT_LIMIT};
use x86sim_core::pyjson::{self, dict, Py};

const SUBS: [&str; 7] = ["gate", "check", "release", "status", "device-env", "set", "device"];
const TOP_USAGE: &str = "usage: limits.py [-h] {gate,check,release,status,device-env,set,device} ...";
const TOP_HELP: &str = "usage: limits.py [-h] {gate,check,release,status,device-env,set,device} ...

positional arguments:
  {gate,check,release,status,device-env,set,device}

options:
  -h, --help            show this help message and exit
";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Flag,
    Int,
    Float,
}

#[derive(Clone, Copy, PartialEq)]
enum Nargs {
    One,
    Optional,
    Plus,
    Star,
}

struct Sub {
    usage: &'static str,
    help: &'static str,
    opts: &'static [(&'static str, Kind)],
    pos: &'static [(&'static str, Nargs)],
}

fn sub(name: &str) -> Sub {
    match name {
        "gate" => Sub {
            usage: "usage: limits.py gate [-h] [--owner OWNER] [--ttl TTL] [--wait WAIT] [--json]\n                      device",
            help: "\npositional arguments:\n  device\n\noptions:\n  -h, --help     show this help message and exit\n  --owner OWNER\n  --ttl TTL\n  --wait WAIT\n  --json\n",
            opts: &[("--owner", Kind::Int), ("--ttl", Kind::Float), ("--wait", Kind::Float), ("--json", Kind::Flag)],
            pos: &[("device", Nargs::One)],
        },
        "check" => Sub {
            usage: "usage: limits.py check [-h] [--json] [device]",
            help: "\npositional arguments:\n  device\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n",
            opts: &[("--json", Kind::Flag)],
            pos: &[("device", Nargs::Optional)],
        },
        "release" => Sub {
            usage: "usage: limits.py release [-h] [--owner OWNER] device",
            help: "\npositional arguments:\n  device\n\noptions:\n  -h, --help     show this help message and exit\n  --owner OWNER\n",
            opts: &[("--owner", Kind::Int)],
            pos: &[("device", Nargs::One)],
        },
        "status" => Sub { usage: "usage: limits.py status [-h] [--json]", help: "\noptions:\n  -h, --help  show this help message and exit\n  --json\n", opts: &[("--json", Kind::Flag)], pos: &[] },
        "device-env" => Sub {
            usage: "usage: limits.py device-env [-h] device",
            help: "\npositional arguments:\n  device\n\noptions:\n  -h, --help  show this help message and exit\n",
            opts: &[],
            pos: &[("device", Nargs::One)],
        },
        "set" => Sub {
            usage: "usage: limits.py set [-h] KEY=VALUE [KEY=VALUE ...]",
            help: "\npositional arguments:\n  KEY=VALUE\n\noptions:\n  -h, --help  show this help message and exit\n",
            opts: &[],
            pos: &[("KEY=VALUE", Nargs::Plus)],
        },
        _ => Sub {
            usage: "usage: limits.py device [-h] [--json] device [FIELD=VALUE ...]",
            help: "\npositional arguments:\n  device\n  FIELD=VALUE\n\noptions:\n  -h, --help   show this help message and exit\n  --json\n",
            opts: &[("--json", Kind::Flag)],
            pos: &[("device", Nargs::One), ("FIELD=VALUE", Nargs::Star)],
        },
    }
}

/// argparse's error: usage, "<prog>: error: <msg>", exit 2
fn ap_error(usage: &str, prog: &str, msg: &str) -> i32 {
    eprintln!("{usage}\n{prog}: error: {msg}");
    2
}

#[derive(Default)]
struct Args {
    flags: Vec<String>,
    ints: Vec<(String, i64)>,
    floats: Vec<(String, f64)>,
    pos: Vec<(String, Vec<String>)>,
}

impl Args {
    fn flag(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f == k)
    }
    fn int(&self, k: &str) -> Option<i64> {
        self.ints.iter().rev().find(|x| x.0 == k).map(|x| x.1)
    }
    fn float(&self, k: &str) -> Option<f64> {
        self.floats.iter().rev().find(|x| x.0 == k).map(|x| x.1)
    }
    fn one(&self, k: &str) -> String {
        self.pos.iter().find(|x| x.0 == k).and_then(|x| x.1.first().cloned()).unwrap_or_default()
    }
    fn many(&self, k: &str) -> Vec<String> {
        self.pos.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default()
    }
}

/// Python's float() / int() of an argument
fn py_float(s: &str) -> Option<f64> {
    let t = s.trim();
    match t.to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        "nan" => Some(f64::NAN),
        _ if t.contains(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E') => None,
        _ => t.parse().ok(),
    }
}

fn negative_number(a: &str) -> bool {
    a.starts_with('-') && a[1..].parse::<f64>().is_ok() && !a[1..].starts_with(|c: char| c.is_alphabetic())
}

/// argparse over one subcommand's arguments: Ok(args) or Err(exit status, after printing help or the error)
fn parse(name: &str, argv: &[String]) -> Result<Args, i32> {
    let s = sub(name);
    let prog = format!("limits.py {name}");
    let mut out = Args::default();
    let mut pos: Vec<String> = vec![];
    let mut unknown: Vec<String> = vec![];
    let mut i = 0;
    let mut only_pos = false;
    while i < argv.len() {
        let a = &argv[i];
        if only_pos || !a.starts_with('-') || a == "-" || negative_number(a) {
            pos.push(a.clone());
            i += 1;
            continue;
        }
        if a == "--" {
            only_pos = true;
            i += 1;
            continue;
        }
        if a == "-h" {
            print!("{}\n{}", s.usage, s.help);
            return Err(0);
        }
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let names: Vec<&str> = s.opts.iter().map(|o| o.0).chain(["--help"]).collect();
        let hit: Vec<&str> = if names.contains(&key.as_str()) { vec![key.as_str()] } else if key.starts_with("--") && key.len() > 2 { names.iter().copied().filter(|n| n.starts_with(key.as_str())).collect() } else { vec![] };
        match hit.as_slice() {
            ["--help"] => {
                print!("{}\n{}", s.usage, s.help);
                return Err(0);
            }
            [o] => {
                let kind = s.opts.iter().find(|x| x.0 == *o).map(|x| x.1).unwrap_or(Kind::Flag);
                let dest = o.trim_start_matches('-').to_string();
                if kind == Kind::Flag {
                    if inline.is_some() {
                        return Err(ap_error(s.usage, &prog, &format!("argument {o}: ignored explicit argument {}", pyjson::str_repr(inline.as_deref().unwrap_or("")))));
                    }
                    out.flags.push(dest);
                    i += 1;
                    continue;
                }
                let v = match inline {
                    Some(v) => v,
                    None => match argv.get(i + 1) {
                        Some(v) if !v.starts_with('-') || negative_number(v) => {
                            i += 1;
                            v.clone()
                        }
                        _ => return Err(ap_error(s.usage, &prog, &format!("argument {o}: expected one argument"))),
                    },
                };
                match kind {
                    Kind::Int => match v.trim().parse::<i64>() {
                        Ok(n) => out.ints.push((dest, n)),
                        Err(_) => return Err(ap_error(s.usage, &prog, &format!("argument {o}: invalid int value: {}", pyjson::str_repr(&v)))),
                    },
                    _ => match py_float(&v) {
                        Some(f) => out.floats.push((dest, f)),
                        None => return Err(ap_error(s.usage, &prog, &format!("argument {o}: invalid float value: {}", pyjson::str_repr(&v)))),
                    },
                }
                i += 1;
            }
            [] => {
                unknown.push(a.clone());
                i += 1;
            }
            many => {
                let m: Vec<String> = many.iter().map(|x| x.to_string()).collect();
                return Err(ap_error(s.usage, &prog, &format!("ambiguous option: {key} could match {}", m.join(", "))));
            }
        }
    }
    // the positionals, in order
    let mut it = pos.into_iter().peekable();
    let mut missing = vec![];
    let rest_needed = |k: usize| s.pos[k + 1..].iter().filter(|p| matches!(p.1, Nargs::One | Nargs::Plus)).count();
    let mut left: Vec<String> = it.by_ref().collect();
    for (k, (pn, n)) in s.pos.iter().enumerate() {
        let take = match n {
            Nargs::One => 1.min(left.len()),
            Nargs::Optional => 1.min(left.len().saturating_sub(rest_needed(k))),
            Nargs::Plus | Nargs::Star => left.len().saturating_sub(rest_needed(k)),
        };
        let got: Vec<String> = left.drain(..take).collect();
        if got.is_empty() && matches!(n, Nargs::One | Nargs::Plus) {
            missing.push(pn.to_string());
        }
        out.pos.push((pn.to_string(), got));
    }
    if !missing.is_empty() {
        return Err(ap_error(s.usage, &prog, &format!("the following arguments are required: {}", missing.join(", "))));
    }
    unknown.extend(left);
    if !unknown.is_empty() {
        return Err(ap_error(TOP_USAGE, "limits.py", &format!("unrecognized arguments: {}", unknown.join(" "))));
    }
    Ok(out)
}

fn kv_pairs(pairs: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut ch: Vec<(String, String)> = vec![];
    for kv in pairs {
        let Some((k, v)) = kv.split_once('=') else { return Err(format!("x86sim limits: {kv}: KEY=VALUE expected")) };
        let (k, v) = (k.trim().to_string(), v.trim().to_string());
        // a key given twice: the last value, in the first one's place (a Python dict)
        match ch.iter_mut().find(|x| x.0 == k) {
            Some(e) => e.1 = v,
            None => ch.push((k, v)),
        }
    }
    Ok(ch)
}

fn fail(msg: String) -> i32 {
    eprintln!("{msg}");
    1
}

pub fn main(argv: Vec<String>) -> i32 {
    let Some(first) = argv.first() else {
        return ap_error(TOP_USAGE, "limits.py", "the following arguments are required: cmd");
    };
    if first == "-h" || (first.starts_with("--") && first.len() > 2 && "--help".starts_with(first.as_str())) {
        print!("{TOP_HELP}");
        return 0;
    }
    if first.starts_with('-') {
        return ap_error(TOP_USAGE, "limits.py", "the following arguments are required: cmd");
    }
    if !SUBS.contains(&first.as_str()) {
        let choices: Vec<String> = SUBS.iter().map(|s| pyjson::str_repr(s)).collect();
        return ap_error(TOP_USAGE, "limits.py", &format!("argument cmd: invalid choice: {} (choose from {})", pyjson::str_repr(first), choices.join(", ")));
    }
    let cmd = first.clone();
    let a = match parse(&cmd, &argv[1..]) {
        Ok(a) => a,
        Err(code) => return code,
    };
    let json = a.flag("json");
    match cmd.as_str() {
        "set" => match kv_pairs(&a.many("KEY=VALUE")).and_then(|ch| lim::set_config(&ch)) {
            Ok(p) => {
                println!("x86sim limits: {}", p.display());
                0
            }
            Err(e) => fail(e),
        },
        "device" => {
            let ch = match kv_pairs(&a.many("FIELD=VALUE")) {
                Ok(c) => c,
                Err(e) => return fail(e),
            };
            let d = lim::device_of(&a.one("device"));
            let out = match lim::device_settings(&d, &ch) {
                Ok(o) => o,
                Err(e) => return fail(e),
            };
            if json {
                let base = d.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                println!("{}", pyjson::dumps(&dict([("device", Py::str(base)), ("limits", Py::Dict(out))]), None));
            } else {
                for (k, v) in &out {
                    println!("{k:<10} {}", if v.truthy() { v.py_str() } else { "(host default)".into() });
                }
                if !ch.is_empty() {
                    println!("applies at the device's next start");
                }
            }
            0
        }
        "gate" | "check" => {
            let dev = a.one("device");
            let dev = if dev.is_empty() { String::new() } else { lim::device_of(&dev).display().to_string() };
            let say = |m: &str| eprintln!("{m}");
            let r = if cmd == "gate" {
                // SAFETY: plain libc call
                let owner = a.int("owner").unwrap_or_else(|| unsafe { libc::getppid() } as i64);
                lim::gate_wait(&dev, owner, a.float("ttl").unwrap_or(0.0), a.float("wait").unwrap_or(0.0), true, if json { None } else { Some(&say) })
            } else {
                lim::gate_wait(&dev, 0, 0.0, 0.0, false, None)
            };
            let (ok, why) = match r {
                Ok(v) => v,
                Err(e) => return fail(format!("x86sim limits: {e:#}")),
            };
            if json {
                println!("{}", pyjson::dumps(&dict([("ok", Py::Bool(ok)), ("reasons", Py::from(why))]), None));
            } else if !ok {
                let base = std::path::Path::new(&dev).file_name().map(|f| f.to_string_lossy().into_owned()).filter(|b| !b.is_empty()).unwrap_or_else(|| "a device".into());
                eprintln!("x86sim: not booting {base}: {}", why.join("; "));
            }
            if ok { 0 } else { EXIT_LIMIT }
        }
        "release" => match lim::release(&lim::device_of(&a.one("device")).display().to_string(), a.int("owner")) {
            Ok(()) => 0,
            Err(e) => fail(format!("x86sim limits: {e:#}")),
        },
        "device-env" => {
            for l in lim::device_env(&lim::device_of(&a.one("device"))) {
                println!("{l}");
            }
            0
        }
        _ => match lim::status_py() {
            Ok(st) if json => {
                println!("{}", pyjson::dumps(&st, Some(1)));
                0
            }
            Ok(st) => {
                print!("{}", lim::status_text(&st));
                0
            }
            Err(e) => fail(format!("x86sim limits: {e:#}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn argparse_like() {
        let a = parse("gate", &v(&["a", "--owner", "12", "--ttl=30", "--js"])).ok().unwrap();
        assert_eq!((a.one("device"), a.int("owner"), a.float("ttl"), a.flag("json")), ("a".into(), Some(12), Some(30.0), true));
        assert_eq!(parse("gate", &v(&["--owner", "x", "a"])).err(), Some(2));
        assert_eq!(parse("gate", &v(&[])).err(), Some(2));
        assert_eq!(parse("check", &v(&["a", "b"])).err(), Some(2));
        let a = parse("check", &v(&["--json"])).ok().unwrap();
        assert_eq!(a.one("device"), "");
        let a = parse("device", &v(&["a", "mem_max=1G", "--json", "io_max=2M"])).ok().unwrap();
        assert_eq!(a.many("FIELD=VALUE"), ["mem_max=1G", "io_max=2M"]);
        assert_eq!(parse("set", &v(&[])).err(), Some(2));
    }

    #[test]
    fn pairs_in_order() {
        assert_eq!(kv_pairs(&v(&["B=1", "A= 2 ", "B=3"])).unwrap(), vec![("B".to_string(), "3".to_string()), ("A".to_string(), "2".to_string())]);
        assert!(kv_pairs(&v(&["X"])).unwrap_err().contains("KEY=VALUE expected"));
    }
}
