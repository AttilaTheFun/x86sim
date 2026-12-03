//! x86sim-mcp: simctl-parity tools (deleting an OS version, ui / status bar / pasteboard / keychain / language / time
//! zone / fidelity, erase / clone, app logs, video recording). Kept apart from mcp.rs's own tools so the two merge
//! easily; mcp.rs adds `tools()` to its list and asks `call()` first.
//! Phone settings run cli/x86sim (cli/libexec/devctl.py, simdevice.py) with the phone's dir; simctl's commands (screenshot,
//! recordVideo, appinfo, install_app_data) call x86sim_core::simctl directly.
use serde_json::{json, Value};
use std::process::Command;
use x86sim_core::{aot::repo_root, instance, pairs, rtdelete};

pub fn tools(phone: &Value) -> Vec<Value> {
    vec![
        json!({"name": "runtime_delete", "description": "Delete an installed OS version (see sim_devices runtimes; name it by build, e.g. \"24K150\"). Without confirm=true it only reports what would go: sizes of the version's files (all=false) and of everything (all=true: also its pre-translated code jc-<build>, its files in shared caches, its download log; data other versions use is kept), the devices on it, and what blocks it. A running device on it blocks the delete unless stop_running=true (it is stopped first). Devices on a deleted version show \"Files missing\" until it is downloaded again. A build deleted earlier with all=false can be named again to remove its leftover pre-translated code.",
               "inputSchema": {"type": "object", "properties": {"build": {"type": "string"}, "all": {"type": "boolean"}, "confirm": {"type": "boolean"}, "stop_running": {"type": "boolean"}}, "required": ["build"]}}),
        json!({"name": "sim_ui", "description": "As simctl ui: appearance (light|dark), content_size (Dynamic Type: extra-small, small, medium, large, extra-large, extra-extra-large, extra-extra-extra-large, accessibility-medium .. accessibility-extra-extra-extra-large, increment, decrement), increase_contrast / reduce_transparency / reduce_motion (enabled|disabled). Without value: reads it; without setting: every setting. A running device changes at once; one that is off at its next boot.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "setting": {"type": "string", "enum": ["appearance", "content_size", "increase_contrast", "reduce_transparency", "reduce_motion"]}, "value": {"type": "string"}}}}),
        json!({"name": "sim_status_bar", "description": "As simctl status_bar (clean screenshots) on a running device: override (only the fields given change; overrides add up), clear, or list. time is shown as given (\"9:41\") or an ISO 8601 date.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "action": {"type": "string", "enum": ["override", "clear", "list"]},
                   "time": {"type": "string"}, "dataNetwork": {"type": "string", "enum": ["hide", "wifi", "3g", "4g", "lte", "lte-a", "lte+", "5g", "5g+", "5g-uwb", "5g-uc"]},
                   "wifiMode": {"type": "string", "enum": ["searching", "failed", "active"]}, "wifiBars": {"type": "integer", "minimum": 0, "maximum": 3},
                   "cellularMode": {"type": "string", "enum": ["notSupported", "searching", "failed", "active"]}, "cellularBars": {"type": "integer", "minimum": 0, "maximum": 4},
                   "operatorName": {"type": "string"}, "batteryState": {"type": "string", "enum": ["charging", "charged", "discharging"]}, "batteryLevel": {"type": "integer", "minimum": 0, "maximum": 100}}, "required": ["action"]}}),
        json!({"name": "sim_pasteboard", "description": "The running device's pasteboard (simctl pbcopy / pbpaste): get, set (text), from_host (the host clipboard onto the device), to_host (the device's onto the host clipboard).",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "action": {"type": "string", "enum": ["get", "set", "from_host", "to_host"]}, "text": {"type": "string"}}, "required": ["action"]}}),
        json!({"name": "sim_erase", "description": "Erase a device that is off back to a new one (simctl erase): apps, data and settings go; model, name, version and features stay. Its next start is a first boot.",
               "inputSchema": {"type": "object", "properties": {"phone": phone}, "required": ["phone"]}}),
        json!({"name": "sim_clone", "description": "Copy a device that is off as a new device with the given name (simctl clone): same model, version, apps and data (reflinked: no space until it changes).",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "name": {"type": "string"}}, "required": ["phone", "name"]}}),
        json!({"name": "app_logs", "description": "An app's logs in one answer: the crash report of its last run that crashed (the translator's guest backtrace, symbolicated against the dyld cache and the app) and the tail of its os_log file (recorded when it was launched with os_log on: relaunch=true restarts it that way and returns what it logs in the next `secs` seconds).",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "bundle_id": {"type": "string"}, "lines": {"type": "integer"}, "relaunch": {"type": "boolean"}, "secs": {"type": "number"}}, "required": ["bundle_id"]}}),
        json!({"name": "sim_keychain_reset", "description": "Delete every keychain item (simctl keychain reset).", "inputSchema": {"type": "object", "properties": {"phone": phone}}}),
        json!({"name": "sim_locale", "description": "The device's language order and region (Settings > Language & Region): languages e.g. [\"fr-CA\", \"en\"], locale e.g. \"fr_CA\". Without either: reads them. Apps take it at their next start.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "languages": {"type": "array", "items": {"type": "string"}}, "locale": {"type": "string"}}}}),
        json!({"name": "sim_timezone", "description": "The device's time zone (an Olson name such as Europe/Paris, or \"host\" for the computer's); applies at its next boot. Without zone: reads it.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "zone": {"type": "string"}}}}),
        json!({"name": "sim_fidelity", "description": "Speed vs looks per device: fast = a 3x iPhone drawn at 2x (same layout, 4/9 of the pixels) plus Reduce Transparency and Reduce Motion; high = native scale and every effect. Effects change at once on a running device, the scale at its next boot (sim_restart). Without preset: reads it.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "preset": {"type": "string", "enum": ["fast", "high"]}}}}),
        json!({"name": "sim_record_video", "description": "Record the running device's screen to an MP4 (simctl io recordVideo). action=start begins recording into path and returns at once (it ends by itself after max_secs, default 300); action=stop finishes the file and answers its path, length (secs) and size; action=status says whether it is recording and for how long. Without action: records for secs seconds (default 5, max 300) and answers when done.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "action": {"type": "string", "enum": ["start", "stop", "status"]}, "path": {"type": "string"}, "secs": {"type": "number"}, "max_secs": {"type": "number"}, "codec": {"type": "string", "enum": ["h264", "hevc"]}}}}),
        json!({"name": "sim_pair", "description": "Pair an Apple Watch device with an iPhone device (simctl pair): answers the pair's UUID; it becomes the iPhone's active pair. Without watch: a new watch is made for the iPhone (its iOS version's watchOS, the newest model) and paired. Booted devices restart to pair (apply=false: they pair at their next boot). With both booted, WatchConnectivity / IDS work between them (WCSession paired, the watch app installed). A watch is in one pair at most. together (default true): starting or stopping either device of the phone's active pair starts / stops the other.",
               "inputSchema": {"type": "object", "properties": {"watch": {"type": "string"}, "phone": {"type": "string"}, "together": {"type": "boolean"}, "apply": {"type": "boolean"}}, "required": ["phone"]}}),
        json!({"name": "sim_unpair", "description": "Remove a pair (simctl unpair): pair = its UUID, or a device of it. Its booted devices restart to drop the pairing (apply=false: at their next boot).",
               "inputSchema": {"type": "object", "properties": {"pair": {"type": "string"}, "apply": {"type": "boolean"}}, "required": ["pair"]}}),
        json!({"name": "sim_pair_activate", "description": "Make a pair its iPhone's active one (simctl pair_activate; pair = its UUID or its watch); the iPhone's other pairs become inactive. Booted devices restart for it (apply=false: at their next boot).",
               "inputSchema": {"type": "object", "properties": {"pair": {"type": "string"}, "apply": {"type": "boolean"}}, "required": ["pair"]}}),
        json!({"name": "sim_pair_set", "description": "A pair's settings: together (start / stop its watch and iPhone together; default true).",
               "inputSchema": {"type": "object", "properties": {"pair": {"type": "string"}, "together": {"type": "boolean"}}, "required": ["pair", "together"]}}),
        json!({"name": "sim_pairs", "description": "The watch/iPhone pairs (simctl list pairs): each pair's UUID, active, together, connected (both booted and linked), its watch and iPhone, and restart_pending (booted devices whose pairing changed since they started).",
               "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "sim_screenshot", "description": "The running device's newest frame as a PNG (simctl io screenshot); returns the path.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "path": {"type": "string"}}, "required": ["path"]}}),
        json!({"name": "sim_appinfo", "description": "An installed app's information as simctl appinfo prints it (running device): ApplicationType, Bundle / BundleContainer / DataContainer / GroupContainers (file URLs), Path, CFBundle names and versions, IsAppClip / IsDeveloperApp / IsFirstParty / IsHidden / IsRemovable, SBAppTags.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "bundle_id": {"type": "string"}}, "required": ["bundle_id"]}}),
        json!({"name": "sim_getenv", "description": "A variable of the device's launchd_sim environment (simctl getenv: SIMULATOR_UDID, HOME, TMPDIR, SIMULATOR_RUNTIME_VERSION, ...), booted or not; found=false when it has none.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "name": {"type": "string"}}, "required": ["name"]}}),
        json!({"name": "sim_install_app_data", "description": "Replace an app's data container with an .xcappdata package's AppData (simctl install_app_data; running device). The app is the one its AppDataInfo.plist names (CFBundleIdentifier) and must be installed; it is terminated first when it runs.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "path": {"type": "string"}}, "required": ["path"]}}),
        json!({"name": "sim_logverbose", "description": "Verbose logging on or off on a running device, as simctl logverbose writes it (the companion daemons' and DTServiceHub's logging preferences); takes effect at its next boot (sim_restart).",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "enabled": {"type": "boolean"}}, "required": ["enabled"]}}),
        json!({"name": "sim_upgrade", "description": "Move a device that is off to a newer OS version of its platform (simctl upgrade), its apps and data kept: runtime is simctl's id (com.apple.CoreSimulator.SimRuntime.iOS-27-2), a build (24B8117) or a runtimes/ folder (sim_devices lists them). An older version, another platform or a model the version refuses is an error.",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "runtime": {"type": "string"}}, "required": ["phone", "runtime"]}}),
        json!({"name": "sim_diagnose", "description": "Collect diagnostics for a bug report (simctl diagnose): x86Sim's host logs and versions, and per device its settings, logs, crash reports, translator crash logs, processes and apps. Default: the booted devices (all when none is booted); phone: only that one; all_logs: every device; data_containers: also the devices' data (may hold private data). Answers the archive's path (archive=false: the folder's).",
               "inputSchema": {"type": "object", "properties": {"phone": phone, "all_logs": {"type": "boolean"}, "data_containers": {"type": "boolean"}, "archive": {"type": "boolean"}, "output": {"type": "string"}, "timeout": {"type": "number"}}}}),
    ]
}

/// cli/x86sim CMD DEV ARGS, bounded: a command that hangs (a follow that never ends) can't hold the MCP server forever
fn x86sim(dev: &std::path::Path, cmd: &str, args: &[String]) -> anyhow::Result<String> {
    let child = Command::new(repo_root().join("cli/x86sim"))
        .arg(cmd)
        .arg(dev)
        .args(args)
        .current_dir(repo_root())
        // the named device's frame ring (cli/x86sim picks it from `dev`), not one this server inherited from a shell
        // that sourced cli/lib/config.sh (io screenshot / recordVideo read the configured device's then)
        .env_remove("SIMFB_RING_LINUX")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let out = wait_bounded(child, std::time::Duration::from_secs(420)).map_err(|e| anyhow::anyhow!("x86sim {cmd}: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    anyhow::ensure!(out.status.success(), "{}", if err.is_empty() { text } else { err });
    Ok(text)
}

/// Waits for a child, reading its output; past `limit` it is killed (by its own pid) and an error returned
pub fn wait_bounded(mut c: std::process::Child, limit: std::time::Duration) -> anyhow::Result<std::process::Output> {
    use std::io::Read;
    let (mut so, mut se) = (c.stdout.take(), c.stderr.take());
    let t1 = std::thread::spawn(move || {
        let mut b = vec![];
        if let Some(s) = so.as_mut() {
            let _ = s.read_to_end(&mut b);
        }
        b
    });
    let t2 = std::thread::spawn(move || {
        let mut b = vec![];
        if let Some(s) = se.as_mut() {
            let _ = s.read_to_end(&mut b);
        }
        b
    });
    let end = std::time::Instant::now() + limit;
    let status = loop {
        if let Some(st) = c.try_wait()? {
            break st;
        }
        if std::time::Instant::now() >= end {
            let _ = c.kill();
            let _ = c.wait();
            anyhow::bail!("timed out after {} s", limit.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    // a grandchild that kept the pipes open must not hang us here either: the readers are left to finish on their own
    let join = |t: std::thread::JoinHandle<Vec<u8>>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !t.is_finished() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if t.is_finished() {
            t.join().unwrap_or_default()
        } else {
            vec![]
        }
    };
    Ok(std::process::Output { status, stdout: join(t1), stderr: join(t2) })
}

fn x86sim_nodev(cmd: &str, args: &[String]) -> anyhow::Result<String> {
    let out = Command::new(repo_root().join("cli/x86sim")).arg(cmd).args(args).current_dir(repo_root()).stdin(std::process::Stdio::null()).output()?;
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    anyhow::ensure!(out.status.success(), "{}", if err.is_empty() { text } else { err });
    Ok(text)
}

/// A value that becomes a positional argument of cli/x86sim: one starting with '-' would be read as an option
fn positional(what: &str, v: String) -> anyhow::Result<String> {
    anyhow::ensure!(!v.starts_with('-'), "{what} {v:?}: can't start with '-'");
    Ok(v)
}

/// A bundle id as `x86sim logs` takes it (letters, digits, '.', '-', '_'; at least one '.'): never a path
pub fn valid_bundle_id(b: &str) -> bool {
    !b.is_empty() && !b.starts_with(['-', '.']) && b.contains('.') && !b.contains("..") && b.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn s(a: &Value, k: &str) -> Option<String> {
    a[k].as_str().map(String::from).or_else(|| a[k].as_i64().map(|n| n.to_string()))
}

/// Some(result) for the tools of this module, None for others.
pub fn call(name: &str, a: &Value, phone: &dyn Fn() -> anyhow::Result<instance::Instance>) -> Option<anyhow::Result<Value>> {
    let r = match name {
        "runtime_delete" => (|| {
            let r = rtdelete::find(a["build"].as_str().unwrap_or(""))?;
            let mut plan = rtdelete::plan(&r);
            let all = a["all"].as_bool().unwrap_or(false);
            if !a["confirm"].as_bool().unwrap_or(false) {
                return Ok(json!({"plan": plan, "would_free_bytes": plan.runtime_bytes + if all { plan.caches_bytes } else { 0 }, "note": "nothing deleted: call again with confirm=true"}));
            }
            if a["stop_running"].as_bool().unwrap_or(false) && !plan.running_devices().is_empty() {
                rtdelete::stop_devices(&plan, 120)?;
                plan = rtdelete::plan(&r);
            }
            let freed = rtdelete::delete(&plan, all)?;
            Ok(json!({"deleted": plan.dir, "label": plan.label, "all": all, "freed_bytes": freed, "phones_on_it": plan.devices}))
        })(),
        "sim_pair" => (|| {
            let p = instance::find(&s(a, "phone").unwrap_or_default()).ok_or_else(|| anyhow::anyhow!("phone: no such device (phones_list)"))?;
            let (w, id, made) = match s(a, "watch").filter(|w| !w.is_empty()) {
                Some(w) => {
                    let w = instance::find(&w).ok_or_else(|| anyhow::anyhow!("watch: no such device (phones_list)"))?;
                    let id = pairs::pair(&w, &p)?;
                    (w, id, false)
                }
                None => {
                    let (w, id) = pairs::create_watch_for(&p, None)?;
                    (w, id, true)
                }
            };
            if a["together"].as_bool() == Some(false) {
                pairs::set_together(&id, false)?;
            }
            let restarted = if a["apply"].as_bool() != Some(false) { pairs::apply(&[&w.udid, &p.udid])? } else { vec![] };
            Ok(json!({"pair": id, "watch": w.name, "phone": p.name, "watch_created": made, "restarted": restarted}))
        })(),
        "sim_unpair" | "sim_pair_activate" => (|| {
            let pr = pairs::resolve(&s(a, "pair").unwrap_or_default())?;
            if name == "sim_unpair" {
                pairs::unpair(&pr.id)?;
            } else {
                pairs::activate(&pr.id)?;
            }
            // pair_activate changes the phone's other pairs too: their watches
            let mut who: Vec<String> = vec![pr.watch.clone(), pr.phone.clone()];
            who.extend(pairs::list().into_iter().filter(|o| o.phone == pr.phone).map(|o| o.watch));
            let who: Vec<&str> = who.iter().map(String::as_str).collect();
            let restarted = if a["apply"].as_bool() != Some(false) { pairs::apply(&who)? } else { vec![] };
            Ok(json!({"pair": pr.id, "done": if name == "sim_unpair" { "unpair" } else { "pair_activate" }, "restarted": restarted}))
        })(),
        "sim_pair_set" => (|| {
            let pr = pairs::resolve(&s(a, "pair").unwrap_or_default())?;
            let on = a["together"].as_bool().ok_or_else(|| anyhow::anyhow!("together: boolean required"))?;
            pairs::set_together(&pr.id, on)?;
            Ok(json!({"pair": pr.id, "together": on}))
        })(),
        "sim_pairs" => Ok(json!({"pairs": pairs::info()})),
        "sim_diagnose" => (|| {
            let mut v = vec!["-b".to_string()];
            if a["phone"].as_str().or(a["device"].as_str()).is_some_and(|s| !s.is_empty()) {
                v.push(format!("--udid={}", phone()?.dir.display()));
            }
            if a["all_logs"].as_bool().unwrap_or(false) {
                v.push("--all-logs".into());
            }
            if a["data_containers"].as_bool().unwrap_or(false) {
                v.push("--data-containers".into());
            }
            if !a["archive"].as_bool().unwrap_or(true) {
                v.push("--no-archive".into());
            }
            if let Some(o) = s(a, "output") {
                v.push(format!("--output={o}"));
            }
            if let Some(t) = a["timeout"].as_f64() {
                v.push(format!("--timeout={t}"));
            }
            let t = x86sim_nodev("diagnose", &v)?;
            // the last line names what it wrote: "Successfully wrote ... to '<path>'"
            let path = t.lines().rev().find_map(|l| l.strip_prefix("Successfully wrote").and_then(|r| r.split('\'').nth(1))).map(String::from);
            Ok(json!({"path": path, "log": t}))
        })(),
        "sim_upgrade" if a["phone"].as_str().or(a["device"].as_str()).is_none_or(|s| s.is_empty()) => Err(anyhow::anyhow!("sim_upgrade needs phone: name the device it acts on (phones_list)")),
        // destructive: only on a phone the caller named, never the "only running device" / configured default
        "sim_erase" | "sim_clone" | "sim_keychain_reset" if a["phone"].as_str().or(a["device"].as_str()).is_none_or(|s| s.is_empty()) => {
            Err(anyhow::anyhow!("{name} needs phone: name the device it acts on (phones_list)"))
        }
        _ => {
            let inst = match phone() {
                Ok(i) => i,
                Err(e) if is_ours(name) => return Some(Err(e)),
                Err(_) => return None,
            };
            let d = inst.dir.clone();
            let opt = |k: &str| s(a, k);
            let seq0 = x86sim_core::ax::frame_seq(&inst);
            let res = match name {
                "sim_ui" => {
                    let mut v = vec![];
                    v.extend(opt("setting"));
                    v.extend(opt("value"));
                    x86sim(&d, "ui", &v).map(|t| json!({"phone": inst.name, "ui": t}))
                }
                "sim_status_bar" => {
                    let mut v = vec![opt("action").unwrap_or_default()];
                    for k in ["time", "dataNetwork", "wifiMode", "wifiBars", "cellularMode", "cellularBars", "operatorName", "batteryState", "batteryLevel"] {
                        if let Some(x) = opt(k) {
                            // one argument (--k=v): a value starting with '-' stays a value
                            v.push(format!("--{k}={x}"));
                        }
                    }
                    x86sim(&d, "status_bar", &v).map(|t| json!({"phone": inst.name, "overrides": t}))
                }
                "sim_pasteboard" => match a["action"].as_str().unwrap_or("") {
                    "get" => x86sim(&d, "pbpaste", &[]).map(|t| json!({"phone": inst.name, "text": t})),
                    "to_host" => x86sim(&d, "pbpaste", &["--host".into()]).map(|t| json!({"phone": inst.name, "text": t, "host": true})),
                    "from_host" => x86sim(&d, "pbcopy", &["--host".into()]).map(|_| json!({"phone": inst.name, "from_host": true})),
                    "set" => x86sim(&d, "pbcopy", &["--".into(), opt("text").unwrap_or_default()]).map(|_| json!({"phone": inst.name, "set": true})),
                    o => Err(anyhow::anyhow!("action {o:?}: get, set, from_host or to_host")),
                },
                "sim_erase" => x86sim(&d, "erase", &[]).map(|t| json!({"phone": inst.name, "erased": t})),
                "sim_clone" => positional("name", opt("name").unwrap_or_default()).and_then(|n| x86sim(&d, "clone", &["--".into(), n])).map(|t| json!({"phone": inst.name, "clone": t, "name": opt("name")})),
                "app_logs" => {
                    let bid = opt("bundle_id").unwrap_or_default();
                    if !valid_bundle_id(&bid) {
                        return Some(Err(anyhow::anyhow!("bundle_id {bid:?} is not a bundle id (com.example.App)")));
                    }
                    // --app: always the app's log (never a job log of the same name, which `logs` would follow forever)
                    let mut v = vec!["--app".into(), bid, "--lines".into(), a["lines"].as_u64().unwrap_or(60).min(5000).to_string()];
                    if a["relaunch"].as_bool().unwrap_or(false) {
                        // devctl follows after a relaunch: let it run for `secs`, then stop it (SIGINT ends the follow)
                        v.push("--relaunch".into());
                        let secs = a["secs"].as_f64().unwrap_or(8.0).clamp(1.0, 120.0);
                        let child = Command::new(repo_root().join("cli/x86sim"))
                            .arg("logs")
                            .arg(&d)
                            .args(&v)
                            .current_dir(repo_root())
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::piped())
                            .stderr(std::process::Stdio::piped())
                            .spawn();
                        return Some(child.map_err(anyhow::Error::from).and_then(|c| {
                            let pid = c.id() as i32;
                            let killer = std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_secs_f64(secs));
                                unsafe {
                                    libc::kill(pid, libc::SIGINT);
                                }
                            });
                            // SIGINT ends the follow; if it doesn't, the bound kills it
                            let o = wait_bounded(c, std::time::Duration::from_secs_f64(secs + 60.0));
                            let _ = killer.join();
                            let o = o?;
                            Ok(json!({"phone": inst.name, "log": String::from_utf8_lossy(&o.stdout), "stderr": String::from_utf8_lossy(&o.stderr)}))
                        }));
                    }
                    x86sim(&d, "logs", &v).map(|t| json!({"phone": inst.name, "log": t}))
                }
                "sim_keychain_reset" => x86sim(&d, "keychain", &["reset".into()]).map(|_| json!({"phone": inst.name, "keychain": "reset"})),
                "sim_locale" => {
                    let mut v = vec![];
                    if let Some(l) = a["languages"].as_array() {
                        v.push("--language".into());
                        v.push(l.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(","));
                    }
                    if let Some(l) = opt("locale") {
                        v.push("--locale".into());
                        v.push(l);
                    }
                    x86sim(&d, "locale", &v).map(|t| json!({"phone": inst.name, "locale": t}))
                }
                "sim_timezone" => opt("zone").map(|z| positional("zone", z)).transpose().and_then(|z| x86sim(&d, "timezone", &z.into_iter().collect::<Vec<_>>())).map(|t| json!({"phone": inst.name, "timezone": t})),
                "sim_fidelity" => opt("preset").map(|z| positional("preset", z)).transpose().and_then(|z| x86sim(&d, "fidelity", &z.into_iter().collect::<Vec<_>>())).map(|t| json!({"phone": inst.name, "fidelity": t})),
                // start / stop / status: a recording in the background (x86sim_core::record)
                "sim_record_video" if a["action"].is_string() => match a["action"].as_str().unwrap_or("") {
                    "start" => x86sim_core::record::start(&inst, std::path::Path::new(&opt("path").unwrap_or_default()), a["max_secs"].as_f64().unwrap_or(300.0), &opt("codec").unwrap_or_else(|| "h264".into())),
                    "stop" => x86sim_core::record::stop(&inst),
                    "status" => x86sim_core::record::status(&inst),
                    o => Err(anyhow::anyhow!("action {o:?}: start, stop or status")),
                },
                "sim_record_video" => {
                    let path = opt("path").unwrap_or_default();
                    let secs = a["secs"].as_f64().unwrap_or(5.0).clamp(0.5, 300.0);
                    if let Err(e) = positional("path", path.clone()) {
                        return Some(Err(e));
                    }
                    let o = x86sim_core::simctl::Record { codec: opt("codec").unwrap_or_else(|| "h264".into()), secs: Some(secs), fps: 60 };
                    x86sim_core::simctl::record(&x86sim_core::ax::screen_ring(&inst), std::path::Path::new(&path), &o, &x86sim_core::cancel::requested, &mut |_| {}).map_err(anyhow::Error::from).and_then(|_| {
                        let len = std::fs::metadata(&path)?.len();
                        Ok(json!({"phone": inst.name, "path": path, "bytes": len, "secs": secs}))
                    })
                }
                "sim_appinfo" => {
                    let bid = opt("bundle_id").unwrap_or_default();
                    if !valid_bundle_id(&bid) {
                        return Some(Err(anyhow::anyhow!("bundle_id {bid:?} is not a bundle id (com.example.App)")));
                    }
                    x86sim_core::simctl::appinfo(&x86sim_core::simctl::Dev::of(&inst), &bid).map_err(anyhow::Error::from).map(|t| json!({"phone": inst.name, "appinfo": t}))
                }
                "sim_getenv" => positional("name", opt("name").unwrap_or_default()).and_then(|n| {
                    // simctl's answer for a name it lacks is on stderr with exit 0: empty output here
                    x86sim(&d, "getenv", std::slice::from_ref(&n)).map(|t| json!({"phone": inst.name, "name": n, "found": !t.is_empty(), "value": t}))
                }),
                "sim_install_app_data" => positional("path", opt("path").unwrap_or_default())
                    .and_then(|p| x86sim_core::simctl::install_app_data(&x86sim_core::simctl::Dev::of(&inst), &p).map_err(anyhow::Error::from).map(|_| json!({"phone": inst.name, "installed": p}))),
                "sim_logverbose" => {
                    let on = a["enabled"].as_bool().unwrap_or(false);
                    x86sim(&d, "logverbose", &[if on { "enable" } else { "disable" }.into()]).map(|t| json!({"phone": inst.name, "enabled": on, "note": t, "applies": "at the next boot"}))
                }
                "sim_upgrade" => positional("runtime", opt("runtime").unwrap_or_default()).and_then(|r| x86sim(&d, "upgrade", std::slice::from_ref(&r)).map(|_| json!({"phone": inst.name, "runtime": r}))),
                "sim_screenshot" => {
                    let path = opt("path").unwrap_or_default();
                    if let Err(e) = positional("path", path.clone()) {
                        return Some(Err(e));
                    }
                    x86sim_core::simctl::screenshot(&x86sim_core::ax::screen_ring(&inst), std::path::Path::new(&path)).map_err(anyhow::Error::from).map(|_| json!({"phone": inst.name, "path": path}))
                }
                _ => return None,
            };
            // what changes the screen answers once it shows: a screenshot taken right after has the new look
            if res.is_ok() && matches!(name, "sim_ui" | "sim_status_bar" | "sim_locale" | "sim_timezone") {
                use std::time::Duration;
                x86sim_core::ax::settle_since(&inst, seq0, Duration::from_secs(3), Duration::from_millis(350), Duration::from_secs(6));
            }
            res
        }
    };
    Some(r)
}

fn is_ours(name: &str) -> bool {
    matches!(
        name,
        "sim_ui" | "sim_status_bar" | "sim_pasteboard" | "sim_erase" | "sim_clone" | "app_logs" | "sim_keychain_reset" | "sim_locale" | "sim_timezone" | "sim_fidelity" | "sim_record_video" | "sim_screenshot" | "sim_appinfo" | "sim_getenv" | "sim_install_app_data" | "sim_logverbose" | "sim_upgrade"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_never_become_options() {
        assert!(positional("name", "--host".into()).is_err());
        assert!(positional("name", "My Device".into()).is_ok());
        assert!(valid_bundle_id("com.example.App"));
        assert!(valid_bundle_id("com.apple.mobilesafari"));
        assert!(!valid_bundle_id("--follow"));
        assert!(!valid_bundle_id("../../etc/passwd"));
        assert!(!valid_bundle_id("a/b.c"));
        assert!(!valid_bundle_id("syslog"));
    }

    #[test]
    fn a_hanging_command_is_bounded() {
        let c = Command::new("sleep").arg("30").stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let t = std::time::Instant::now();
        assert!(wait_bounded(c, std::time::Duration::from_millis(300)).is_err());
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
        let c = Command::new("echo").arg("hi").stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        assert_eq!(wait_bounded(c, std::time::Duration::from_secs(5)).unwrap().stdout, b"hi\n");
    }
}
