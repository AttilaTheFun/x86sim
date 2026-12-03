//! A device's test environment in one command (x86sim env; MCP sim_env): appearance, Dynamic Type, accessibility
//! switches, languages / locale, time zone, status bar, location, privacy grants and the keychain, each set by the
//! x86sim command that already sets it, in an order that works. `x86sim-ctl simenv` is the CLI (the old
//! cli/libexec/simenv.py is a shim that runs it); the MCP server calls [`plan`] and [`apply`] directly.
//!
//! Each step is the x86sim command's own library call, in this process: ui, locale, timezone, keychain and status_bar
//! are crate::devctl's, location and privacy crate::simctl's, so those stay the one place that sets each thing. The
//! text a step reports and whether it worked are what `x86sim --phone DEVICE <command>` printed and exited with (the
//! former simenv.py ran it as a process). --restart is crate::sim's stop and start, as `x86sim stop` / `x86sim start
//! --wait 120`.
use crate::devlife;
use crate::pyjson::{self, dict, Py};
use std::path::Path;

/// The help text of `x86sim env`
pub const DOC: &str = r#"
x86Sim: a device's test environment in one command (x86sim env; MCP sim_env).

    x86sim env [PHONE] [--file ENV.json|ENV.toml] [settings...] [--restart] [--dry-run] [--json]
    x86sim env [PHONE] show [--json]

Settings (flags, or the same keys in the file; flags win over the file):
  --appearance light|dark          --content-size SIZE (large, extra-large, accessibility-medium, ...)
  --increase-contrast on|off       --reduce-motion on|off       --reduce-transparency on|off
  --language fr-CA,en              --locale fr_CA               --timezone Europe/Paris|host
  --status-bar KEY=VALUE[,...]     (time, dataNetwork, wifiMode, wifiBars, cellularMode, cellularBars, operatorName,
                                    batteryState, batteryLevel; repeatable)  --status-bar clear
  --location LAT,LON | clear | "scenario:City Run"
  --grant SERVICE=BUNDLEID   --revoke SERVICE=BUNDLEID   --reset-privacy SERVICE[=BUNDLEID]   (repeatable)
  --keychain-reset

The file is JSON or TOML with the keys appearance, content_size, increase_contrast, reduce_motion,
reduce_transparency, languages (list), locale, timezone, status_bar (table, or "clear"), location ([lat, lon],
"clear" or {"scenario": NAME}), privacy (list of {"action", "service", "bundle_id"}), keychain_reset (bool).

Each setting runs the x86sim command that already sets it (ui, locale, timezone, status_bar, location, privacy,
keychain), in an order that works: settings that are read at boot first, then the ones a running device takes.
On a device that is off, ui / locale / timezone / keychain are written for its next boot; status bar, location and
privacy need it running (reported as failed, exit 1). timezone applies at the next boot and languages / locale at
each app's next start: --restart restarts a running device at the end when one of those changed.
The clock cannot be set (neither can Apple's simctl): status_bar's time only changes the time the bar shows.
Exit: 0 every setting applied; 1 one failed (the others still ran); 2 a bad argument or file.
"#;

pub const UI_KEYS: [&str; 5] = ["appearance", "content_size", "increase_contrast", "reduce_motion", "reduce_transparency"];
pub const BAR_KEYS: [&str; 9] = ["time", "dataNetwork", "wifiMode", "wifiBars", "cellularMode", "cellularBars", "operatorName", "batteryState", "batteryLevel"];
pub const KEYS: [&str; 13] = [
    "appearance",
    "content_size",
    "increase_contrast",
    "reduce_motion",
    "reduce_transparency",
    "languages",
    "locale",
    "timezone",
    "status_bar",
    "location",
    "privacy",
    "keychain_reset",
    "clock",
];
/// `--restart` waits up to this long for room under the host limits (`x86sim start --wait 120`)
const RESTART_WAIT_S: u64 = 120;

/// A bad argument, file or setting: "x86sim env: <msg>", exit 2
#[derive(Debug, Clone)]
pub struct Bad(pub String);

impl std::fmt::Display for Bad {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "x86sim env: {}", self.0)
    }
}

fn bad<T>(msg: impl Into<String>) -> Result<T, Bad> {
    Err(Bad(msg.into()))
}

use crate::pyjson::float_parse as pyfloat;

fn onoff(v: &Py, key: &str) -> Result<&'static str, Bad> {
    match v.py_str().trim().to_lowercase().as_str() {
        "1" | "on" | "true" | "yes" | "enabled" => Ok("enabled"),
        "0" | "off" | "false" | "no" | "disabled" => Ok("disabled"),
        _ => bad(format!("{key}: on or off, not {}", v.repr())),
    }
}

fn toml_py(v: toml::Value) -> Py {
    match v {
        toml::Value::String(s) => Py::Str(s),
        toml::Value::Integer(i) => Py::Int(i),
        toml::Value::Float(f) => Py::Float(f),
        toml::Value::Boolean(b) => Py::Bool(b),
        toml::Value::Datetime(d) => Py::Str(d.to_string()),
        toml::Value::Array(a) => Py::List(a.into_iter().map(toml_py).collect()),
        toml::Value::Table(t) => Py::Dict(t.into_iter().map(|(k, v)| (k, toml_py(v))).collect()),
    }
}

/// A TOML parse error on one line, as Python's tomllib puts it: "<what> (at line L, column C)"
fn toml_error(text: &str, e: &toml::de::Error) -> String {
    let msg = e.message().trim().to_string();
    match e.span() {
        Some(sp) => {
            let before = &text[..sp.start.min(text.len())];
            let line = before.matches('\n').count() + 1;
            let col = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0) + 1;
            format!("{msg} (at line {line}, column {col})")
        }
        None => msg,
    }
}

/// The settings in a JSON or TOML (.toml) file
pub fn load_file(path: &str) -> Result<Py, Bad> {
    let raw = match std::fs::read(path) {
        Ok(r) => r,
        Err(e) => {
            let m = e.to_string();
            let m = m.split(" (os error").next().unwrap_or(&m).to_string();
            return bad(format!("{path}: {m}"));
        }
    };
    let toml_file = path.ends_with(".toml");
    let spec = if toml_file {
        std::str::from_utf8(&raw).map_err(|e| e.to_string()).and_then(|t| t.parse::<toml::Table>().map_err(|e| toml_error(t, &e))).map(|t| toml_py(toml::Value::Table(t)))
    } else {
        serde_json::from_slice::<Py>(&raw).map_err(|e| e.to_string())
    };
    match spec {
        Ok(s) if s.is_dict() => Ok(s),
        Ok(_) => bad(format!("{path}: a table / object of settings")),
        Err(e) => bad(format!("{path}: not valid {}: {e}", if toml_file { "TOML" } else { "JSON" })),
    }
}

/// What `x86sim env` does besides the settings
#[derive(Debug, Clone, Default)]
pub struct Opts {
    pub restart: bool,
    pub dry_run: bool,
    pub json: bool,
    pub show: bool,
}

fn kv_pairs(s: &str) -> Result<Vec<(String, Py)>, Bad> {
    let mut out: Vec<(String, Py)> = vec![];
    for part in s.split(',') {
        if part.trim().is_empty() {
            continue;
        }
        let Some((k, v)) = part.split_once('=') else { return bad(format!("--status-bar {part}: KEY=VALUE")) };
        let (k, v) = (k.trim().to_string(), Py::str(v.trim()));
        match out.iter_mut().find(|x| x.0 == k) {
            Some(e) => e.1 = v,
            None => out.push((k, v)),
        }
    }
    Ok(out)
}

fn priv_item(action: &str, s: &str) -> Py {
    let (svc, bid) = s.split_once('=').unwrap_or((s, ""));
    let bid = bid.trim();
    dict([("action", Py::str(action)), ("service", Py::str(svc.trim())), ("bundle_id", if bid.is_empty() { Py::Null } else { Py::str(bid) })])
}

/// The arguments after the device: (the settings, flags over the file's; the options). Err: a bad argument.
pub fn parse_args(argv: &[String]) -> Result<(Py, Opts), Bad> {
    let mut spec = Py::dict();
    let mut file_spec = Py::dict();
    let mut privacy: Vec<Py> = vec![];
    let mut o = Opts::default();
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        let mut val = || -> Result<String, Bad> {
            if i + 1 >= argv.len() {
                return bad(format!("{} needs a value", argv[i]));
            }
            i += 1;
            Ok(argv[i].clone())
        };
        match a {
            "show" => o.show = true,
            "--file" | "-f" => file_spec = load_file(&val()?)?,
            "--appearance" => spec.set("appearance", Py::str(val()?)),
            "--content-size" => spec.set("content_size", Py::str(val()?)),
            "--increase-contrast" | "--reduce-motion" | "--reduce-transparency" => {
                let k = a[2..].replace('-', "_");
                spec.set(&k, Py::str(val()?));
            }
            "--language" | "--languages" => {
                let v = val()?;
                spec.set("languages", Py::from(v.split(',').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>()));
            }
            "--locale" => spec.set("locale", Py::str(val()?)),
            "--timezone" | "--time-zone" => spec.set("timezone", Py::str(val()?)),
            "--status-bar" => {
                let v = val()?;
                if v == "clear" {
                    spec.set("status_bar", Py::str("clear"));
                } else {
                    let mut sb = spec.get("status_bar").filter(|s| s.is_dict()).cloned().unwrap_or_else(Py::dict);
                    for (k, x) in kv_pairs(&v)? {
                        sb.set(&k, x);
                    }
                    spec.set("status_bar", sb);
                }
            }
            "--location" => {
                let v = val()?;
                if v == "clear" {
                    spec.set("location", Py::str("clear"));
                } else if let Some(sc) = v.strip_prefix("scenario:") {
                    spec.set("location", dict([("scenario", Py::str(sc))]));
                } else {
                    let nums: Option<Vec<Py>> = v.split(',').map(|x| pyfloat(x).map(Py::Float)).collect();
                    match nums {
                        Some(n) => spec.set("location", Py::List(n)),
                        None => return bad(format!("--location {v}: LAT,LON, clear or scenario:NAME")),
                    }
                }
            }
            "--grant" | "--revoke" | "--reset-privacy" => {
                let action = if a == "--reset-privacy" { "reset" } else { &a[2..] };
                privacy.push(priv_item(action, &val()?));
                // the key's place in the flags' order (as a Python dict's setdefault)
                if !spec.contains("privacy") {
                    spec.set("privacy", Py::List(vec![]));
                }
            }
            "--keychain-reset" => spec.set("keychain_reset", Py::Bool(true)),
            "--clock" => spec.set("clock", Py::str(val()?)),
            "--restart" => o.restart = true,
            "--dry-run" => o.dry_run = true,
            "--json" => o.json = true,
            _ => return bad(format!("unknown argument {a} (x86sim env --help)")),
        }
        i += 1;
    }
    // privacy entries add up; the rest: flags win
    let mut priv_all: Vec<Py> = match file_spec.get("privacy") {
        Some(p) if p.truthy() => match p {
            Py::List(v) => v.clone(),
            Py::Str(s) => s.chars().map(|c| Py::str(c.to_string())).collect(),
            Py::Dict(d) => d.iter().map(|(k, _)| Py::str(k)).collect(),
            _ => vec![],
        },
        _ => vec![],
    };
    priv_all.extend(privacy);
    spec.remove("privacy");
    let mut merged = file_spec;
    for (k, v) in spec.entries().to_vec() {
        merged.set(&k, v);
    }
    if !priv_all.is_empty() {
        merged.set("privacy", Py::List(priv_all));
    }
    Ok((merged, o))
}

/// One x86sim command of the plan: the setting, its arguments, when it applies (live: now on a running device, else at
/// the next boot; app: each app's next start; boot: the next boot; running: needs a running device)
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub name: String,
    pub args: Vec<String>,
    pub when: &'static str,
}

fn step(name: impl Into<String>, args: Vec<String>, when: &'static str) -> Step {
    Step { name: name.into(), args, when }
}

fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// The commands that set `spec`, in the order they run
pub fn plan(spec: &Py) -> Result<Vec<Step>, Bad> {
    let bad_keys: Vec<&str> = spec.keys().into_iter().filter(|k| !KEYS.contains(k)).collect();
    if !bad_keys.is_empty() {
        return bad(format!("unknown setting(s) {}; known: {}", bad_keys.join(", "), KEYS.join(", ")));
    }
    if spec.contains("clock") {
        return bad("clock: the device's clock cannot be set (Apple's simctl has no override for it either); status_bar time changes only the time the status bar shows");
    }
    let mut steps = vec![];
    for k in UI_KEYS {
        if let Some(v) = spec.get(k) {
            let v = if k == "appearance" || k == "content_size" { v.py_str() } else { onoff(v, k)?.to_string() };
            steps.push(step(format!("ui.{k}"), vec!["ui".into(), k.into(), v], "live"));
        }
    }
    if spec.contains("languages") || spec.contains("locale") {
        let mut a = vec!["locale".to_string()];
        if let Some(langs) = spec.get("languages").filter(|l| l.truthy()) {
            let l: Vec<String> = match langs {
                Py::Str(s) => s.split(',').filter(|x| !x.is_empty()).map(String::from).collect(),
                Py::List(v) => v.iter().map(Py::py_str).collect(),
                Py::Dict(d) => d.iter().map(|(k, _)| k.clone()).collect(),
                o => vec![o.py_str()],
            };
            a.extend(["--language".to_string(), l.join(",")]);
        }
        if let Some(loc) = spec.get("locale").filter(|l| l.truthy()) {
            a.extend(["--locale".to_string(), loc.py_str()]);
        }
        steps.push(step("locale", a, "app"));
    }
    if let Some(tz) = spec.get("timezone") {
        steps.push(step("timezone", vec!["timezone".into(), tz.py_str()], "boot"));
    }
    if spec.get("keychain_reset").is_some_and(Py::truthy) {
        steps.push(step("keychain_reset", strs(&["keychain", "reset"]), "live"));
    }
    match spec.get("status_bar") {
        None | Some(Py::Null) => {}
        Some(Py::Str(s)) if s == "clear" => steps.push(step("status_bar", strs(&["status_bar", "clear"]), "running")),
        Some(sb @ Py::Dict(d)) if !d.is_empty() => {
            let unknown: Vec<&str> = sb.keys().into_iter().filter(|k| !BAR_KEYS.contains(k)).collect();
            if !unknown.is_empty() {
                return bad(format!("status_bar: unknown field(s) {}; known: {}", unknown.join(", "), BAR_KEYS.join(", ")));
            }
            let mut a = strs(&["status_bar", "override"]);
            a.extend(d.iter().map(|(k, v)| format!("--{k}={}", v.py_str())));
            steps.push(step("status_bar", a, "running"));
        }
        Some(_) => return bad("status_bar: a table of fields or \"clear\""),
    }
    let loc_usage = "location: [lat, lon], \"clear\" or {\"scenario\": NAME}";
    match spec.get("location") {
        None | Some(Py::Null) => {}
        Some(Py::Str(s)) if s == "clear" => steps.push(step("location", strs(&["location", "clear"]), "running")),
        Some(d @ Py::Dict(_)) if d.get("scenario").is_some_and(Py::truthy) => {
            steps.push(step("location", vec!["location".into(), "run".into(), d.get("scenario").map(Py::py_str).unwrap_or_default()], "running"))
        }
        Some(Py::List(v)) if v.len() == 2 => {
            let f = |p: &Py| match p {
                Py::Str(s) => pyfloat(s),
                o => o.as_f64(),
            };
            let (Some(lat), Some(lon)) = (f(&v[0]), f(&v[1])) else { return bad(loc_usage) };
            if !((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)) {
                return bad(format!("location {},{}: out of range", pyjson::float_repr(lat), pyjson::float_repr(lon)));
            }
            steps.push(step("location", vec!["location".into(), "set".into(), format!("{},{}", pyjson::float_repr(lat), pyjson::float_repr(lon))], "running"));
        }
        Some(_) => return bad(loc_usage),
    }
    let privs: Vec<Py> = match spec.get("privacy") {
        Some(Py::List(v)) => v.clone(),
        Some(Py::Str(s)) if !s.is_empty() => s.chars().map(|c| Py::str(c.to_string())).collect(),
        Some(Py::Dict(d)) => d.iter().map(|(k, _)| Py::str(k)).collect(),
        _ => vec![],
    };
    for p in privs {
        let p = match p {
            Py::Str(s) => {
                let parts: Vec<&str> = s.split_whitespace().collect();
                dict([
                    ("action", Py::str(parts.first().copied().unwrap_or(""))),
                    ("service", Py::str(parts.get(1).copied().unwrap_or(""))),
                    ("bundle_id", parts.get(2).map(|b| Py::str(*b)).unwrap_or(Py::Null)),
                ])
            }
            p => p,
        };
        let usage = || bad(format!("privacy {}: action grant|revoke|reset, service, and bundle_id (optional for reset)", p.repr()));
        if !p.is_dict() {
            return usage();
        }
        let act = p.get("action").map(Py::py_str).unwrap_or_default();
        let svc = p.get("service").cloned().unwrap_or(Py::str(""));
        let bid = p.get("bundle_id").cloned().unwrap_or(Py::Null);
        if !matches!(act.as_str(), "grant" | "revoke" | "reset") || !svc.truthy() || (act != "reset" && !bid.truthy()) {
            return usage();
        }
        if bid.truthy() && bid.py_str().starts_with('-') {
            return bad(format!("privacy: bundle id {}", bid.repr()));
        }
        let mut a = vec!["privacy".to_string(), act.clone(), svc.py_str()];
        if bid.truthy() {
            a.push(bid.py_str());
        }
        steps.push(step(format!("privacy.{act}.{}", svc.py_str()), a, "running"));
    }
    if steps.is_empty() {
        return bad("nothing to set (x86sim env --help)");
    }
    Ok(steps)
}

/// The device's short name (device-a64-NAME -> NAME)
pub fn phone_name(dev: &Path) -> String {
    dev.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default().replace("device-a64-", "")
}

/// A step's output as the former subprocess gave it: its stdout and stderr, each trimmed, one line apart
fn joined(so: &str, se: &str) -> String {
    let (so, se) = (so.trim(), se.trim());
    format!("{so}{}{se}", if !so.is_empty() && !se.is_empty() { "\n" } else { "" }).trim().to_string()
}

/// `x86sim --phone DEV <args>`, run in this process: (it worked, its stdout and stderr together, trimmed). ui,
/// locale, timezone, keychain and status_bar are devctl's; location and privacy simctl's.
pub fn run_x86sim(dev: &Path, args: &[String]) -> (bool, String) {
    let Some((cmd, rest)) = args.split_first() else { return (false, "no command".into()) };
    match cmd.as_str() {
        "ui" | "locale" | "timezone" | "keychain" | "status_bar" => {
            let (mut o, mut e) = (Vec::new(), Vec::new());
            let code = crate::devctl::run(dev, cmd, rest, &mut crate::devctl::Io { out: &mut o, err: &mut e, stdin: &mut std::io::empty(), stop: &|| false });
            (code == 0, joined(&String::from_utf8_lossy(&o), &String::from_utf8_lossy(&e)))
        }
        "location" | "privacy" => {
            let d = crate::simctl::Dev::new(dev);
            let r = if cmd == "location" { crate::simctl::location_cmd(&d, rest, &mut std::io::empty()) } else { crate::simctl::privacy_cmd(&d, rest).map(|_| None) };
            match r {
                Ok(t) => (true, joined(t.as_deref().unwrap_or(""), "")),
                Err(f) => (false, joined("", &f.msg)),
            }
        }
        _ => (false, format!("x86sim env: no step runs x86sim {cmd}")),
    }
}

/// The settings now, as `x86sim env show` prints them (ui, locale, timezone, status_bar: text, or {"error": ...})
pub fn show(dev: &Path) -> Py {
    let mut out = Py::dict();
    for (name, args) in [("ui", vec!["ui"]), ("locale", vec!["locale"]), ("timezone", vec!["timezone"]), ("status_bar", vec!["status_bar", "list"])] {
        let (ok, t) = run_x86sim(dev, &strs(&args));
        out.set(name, if ok { Py::Str(t) } else { dict([("error", Py::Str(t))]) });
    }
    out
}

pub fn show_text(s: &Py) -> String {
    s.entries().iter().map(|(k, v)| format!("{k}:\n  {}", v.py_str().replace('\n', "\n  "))).collect::<Vec<_>>().join("\n")
}

/// `--dry-run`: the commands it would run
pub fn dry_run(dev: &Path, steps: &[Step]) -> Py {
    dict([
        ("phone", Py::str(phone_name(dev))),
        ("steps", Py::List(steps.iter().map(|s| dict([("setting", Py::str(&s.name)), ("command", Py::str(format!("x86sim {}", s.args.join(" ")))), ("applies", Py::str(s.when))])).collect())),
    ])
}

pub fn dry_run_text(res: &Py) -> String {
    let steps = match res.get("steps") {
        Some(Py::List(v)) => v.clone(),
        _ => vec![],
    };
    steps
        .iter()
        .map(|s| {
            let cmd = s.get("command").map(Py::py_str).unwrap_or_default();
            format!("{:<28} x86sim {}", s.get("setting").map(Py::py_str).unwrap_or_default(), cmd.get(7..).unwrap_or(""))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs the plan on the device (`restart`: a running device is restarted at the end when a time zone or language
/// changed): the summary, as `--json` prints it; ok=false when a step failed (the others still ran)
pub fn apply(dev: &Path, steps: &[Step], restart: bool) -> Py {
    let running = devlife::running(dev);
    let mut results = vec![];
    let (mut failed, mut needs_restart) = (0, false);
    for s in steps {
        let (ok, out) = if s.when == "running" && !running { (false, format!("needs a running device (x86sim start {})", phone_name(dev))) } else { run_x86sim(dev, &s.args) };
        let applies = match s.when {
            "live" if running => "now",
            "live" | "boot" => "next boot",
            "app" => "each app's next start",
            _ => "now",
        };
        let mut r = dict([("setting", Py::str(&s.name)), ("ok", Py::Bool(ok)), ("applies", Py::str(applies))]);
        if !out.is_empty() {
            r.set(if ok { "output" } else { "error" }, Py::Str(out));
        }
        results.push(r);
        failed += !ok as i64;
        if ok && running && (s.when == "boot" || s.when == "app") {
            needs_restart = true;
        }
    }
    let mut restarted = false;
    if restart && needs_restart {
        // as `x86sim stop` then `x86sim start --wait 120` (x86sim-aot sim): an error is the text x86sim-aot printed
        let aot = |e: anyhow::Error| format!("x86sim-aot: {e:#}");
        let r = crate::sim::stop(dev).map_err(aot).and_then(|_| crate::sim::start_wait(dev, RESTART_WAIT_S).map_err(aot));
        restarted = r.is_ok();
        if let Err(why) = r {
            failed += 1;
            results.push(dict([("setting", Py::str("restart")), ("ok", Py::Bool(false)), ("error", Py::Str(why))]));
        }
    }
    dict([
        ("phone", Py::str(phone_name(dev))),
        ("running", Py::Bool(running)),
        ("ok", Py::Bool(failed == 0)),
        ("failed", Py::Int(failed)),
        ("restarted", Py::Bool(restarted)),
        ("restart_needed", Py::Bool(needs_restart && !restarted)),
        ("steps", Py::List(results)),
    ])
}

pub fn apply_text(summary: &Py) -> String {
    let mut s = String::new();
    if let Some(Py::List(rs)) = summary.get("steps") {
        for r in rs {
            let ok = r.get("ok").is_some_and(Py::truthy);
            let err = r.get("error").map(Py::py_str).unwrap_or_default();
            let tail = if !ok && !err.is_empty() { format!("  {}", err.lines().last().unwrap_or("")) } else { String::new() };
            s += &format!("{:<4} {:<28} {}{tail}\n", if ok { "ok" } else { "FAIL" }, r.get("setting").map(Py::py_str).unwrap_or_default(), r.get("applies").map(Py::py_str).unwrap_or_default());
        }
    }
    if summary.get("restart_needed").is_some_and(Py::truthy) {
        s += "restart the device for the time zone / language to take effect everywhere (or pass --restart)\n";
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_to_plan() {
        let (spec, o) = parse_args(&v(&["--appearance", "dark", "--reduce-motion", "on", "--status-bar", "time=9:41,batteryLevel=100", "--status-bar", "wifiBars=3", "--grant", "photos=com.x", "--language", "fr-CA,en", "--location", "48.85,2", "--dry-run"])).unwrap();
        assert!(o.dry_run && !o.json);
        let st = plan(&spec).unwrap();
        let names: Vec<&str> = st.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["ui.appearance", "ui.reduce_motion", "locale", "status_bar", "location", "privacy.grant.photos"]);
        assert_eq!(st[1].args, ["ui", "reduce_motion", "enabled"]);
        assert_eq!(st[2].args, ["locale", "--language", "fr-CA,en"]);
        assert_eq!(st[3].args, ["status_bar", "override", "--time=9:41", "--batteryLevel=100", "--wifiBars=3"]);
        assert_eq!(st[4].args, ["location", "set", "48.85,2.0"]);
        assert_eq!(st[5].args, ["privacy", "grant", "photos", "com.x"]);
    }

    #[test]
    fn refusals() {
        let e = |a: &[&str]| parse_args(&v(a)).and_then(|(s, _)| plan(&s)).unwrap_err().0;
        assert_eq!(e(&["--reduce-motion", "maybe"]), "reduce_motion: on or off, not 'maybe'");
        assert!(e(&["--clock", "9:41"]).starts_with("clock: the device's clock cannot be set"));
        assert_eq!(e(&["--location", "91,0"]), "location 91.0,0.0: out of range");
        assert_eq!(e(&["--grant", "photos"]), "privacy {'action': 'grant', 'service': 'photos', 'bundle_id': None}: action grant|revoke|reset, service, and bundle_id (optional for reset)");
        assert_eq!(e(&["--status-bar", "frob=1"]), "status_bar: unknown field(s) frob; known: time, dataNetwork, wifiMode, wifiBars, cellularMode, cellularBars, operatorName, batteryState, batteryLevel");
        assert_eq!(e(&[]), "nothing to set (x86sim env --help)");
        assert_eq!(e(&["--locale"]), "--locale needs a value");
    }

    #[test]
    fn steps_in_process() {
        assert_eq!(joined("  out \n", "\n err "), "out\nerr");
        assert_eq!(joined("", " err "), "err");
        assert_eq!(run_x86sim(Path::new("/nonexistent"), &v(&["frob"])), (false, "x86sim env: no step runs x86sim frob".to_string()));
        // devctl's usage error, as `x86sim ui frob` printed it (exit 2)
        let (ok, t) = run_x86sim(Path::new("/nonexistent/device-a64-x"), &v(&["privacy", "grant", "nosuch", "com.x"]));
        assert!(!ok && t.starts_with("usage: x86sim privacy grant|revoke|reset"), "{t}");
    }
}
