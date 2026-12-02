//! x86sim-ax: the agent commands of the CLI (cli/x86sim snapshot / tap / type / ...): read a phone's screen as text
//! and act on its elements. Same core as the MCP server's tools (x86sim_core::ax).
use anyhow::{anyhow, bail, Result};
use std::time::Duration;
use x86sim_core::ax::{self, After, SnapOpts};
use x86sim_core::instance;
// ---- network capture (x86sim net): its own option parsing ----
#[path = "ax_parts/net.rs"]
mod ax_net;
// ---- the GPU a device renders on (x86sim gpu) ----
#[path = "ax_parts/gpu.rs"]
mod ax_gpu;
// ---- the Files app's On My iPhone (x86sim documents) ----
#[path = "ax_parts/documents.rs"]
mod ax_documents;
// ---- screen compare against a baseline PNG (x86sim compare) ----
#[path = "ax_parts/compare.rs"]
mod ax_compare;
// ---- a device's translator settings (x86sim translator) ----
#[path = "ax_parts/translator.rs"]
mod ax_translator;
// ---- capture bundles and the frame keeper (x86sim capture) ----
#[path = "ax_parts/capture.rs"]
mod ax_capture;

const USAGE: &str = "usage: x86sim-ax [--phone NAME] <command> [args]
  snapshot [--json] [--all] [--diff] [--ocr]
                                       the screen as text: one element per line with a ref (@e3), role, label, value,
                                       id and its center point; --diff: only what changed since the last snapshot;
                                       --all: also elements scrolled out of view; --json: everything (frames, states);
                                       --ocr: also text read from the whole screen's pixels that no element says (large
                                       Metal / game / canvas views with no elements are always read: [ocr] lines)
  find TARGET                          the elements a target matches, best first
  tap TARGET                           TARGET: @e3 | id:IDENTIFIER | \"label text\" | ROLE:text | X Y (points)
                                       ROLE: icon, button, link, switch, field, cell, text, control ... (icon:Siri)
  long-press TARGET [--ms N]           (default 800 ms)
  type TEXT [--into TARGET] [--clear] [--submit] [--keys]
                                       into the focused field (as the software keyboard: any text); --submit and a newline in TEXT
                                       press the Return key; --keys: key presses; --into: tap TARGET first and wait (up to 2 s) until it
                                       has the focus (an error when the text would land elsewhere)
  fill TARGET=TEXT... [--submit] [--submit-tap TARGET] [--append]
                                       a form in one call: each field (its label, placeholder, the label beside it,
                                       @ref, id:) tapped, focused, emptied (not with --append) and typed; then Return
                                       (--submit) or a tap (--submit-tap)
  drag FROM TO [--hold MS] [--ms MS]   press FROM (a target or \"X,Y\"), hold (default 600 ms: lift), move to TO, drop
  set-value TARGET VALUE               a slider (number, 50%), switch (on|off), stepper, segmented control (title),
                                       wheel picker (\"Apple\" | \"10, 30\"), date picker (2026-05-01T14:30 | 14:30), any
                                       adjustable; no VALUE: what the control is and the values it takes
  key COMBO                            return | tab | escape | delete | up ... | cmd+a | shift+tab
  scroll up|down|left|right [AMOUNT] [--at TARGET]
                                       precise scroll (no fling), AMOUNT in screens (default 0.5)
  swipe up|down|left|right|home|notifications|controlcenter|back | swipe X1 Y1 X2 Y2 [MS]
  scroll-to TARGET [--dir down] [--max 10]
  wait-for TARGET [--gone] [--timeout S] [conditions]   (default 20 s; conditions as expect's)
  expect TARGET [--gone] [--label L] [--value V] [--contains T] [--enabled|--disabled] [--selected|--unselected]
         [--focused|--unfocused] [--count N] [--timeout S]
                                       PASS (exit 0) or FAIL (exit 1, with what was found instead or the nearest
                                       by text); --timeout waits on new frames for it to become true
  press BUTTON [MS]                    home lock side volup voldown siri action ...
  keyboard software on|off|toggle | hardware connect|disconnect|toggle | status
                                       Apple's I/O > Keyboard: Toggle Software Keyboard (Cmd-K), Connect Hardware
                                       Keyboard (Shift-Cmd-K; kept across boots)
  open URL | launch BUNDLEID [ARGS] | terminate BUNDLEID [--kill]   (--kill: SIGKILL its process, as a crash)
  record start OUT.mp4 [--max S] | record stop | record status
                                       screen recording in the background (default at most 300 s); stop finishes the
                                       file and prints its path, length and size
  app-state [BUNDLEID]                 installed, running, pid(s), foreground / background / suspended, memory, CPU,
                                       uptime, last exit; no BUNDLEID: every running app; a launchd label (no app):
                                       that system process
{PS}
  screenshot [OUT.png] [--scale N] [--marks [actionable]] [--target TARGET] [--ocr]
                                       N: divisor (default: the device scale, a picture in points); --marks: every
                                       element outlined with its @ref beside it (actionable: only controls, links,
                                       fields and [ocr] text), the refs listed on stdout; --target: only that element
                                       (@e3, id:..., text), cropped with a margin; --ocr: marks also on the whole
                                       screen's text read from pixels
  inspect [TARGET | X Y] [--json]      Accessibility Inspector: every property of an element (label, value, hint,
                                       traits, actions, custom actions, rotors, language, class, view, controller,
                                       hierarchy, font / color); no target: the screen + views VoiceOver cannot reach
  audit [--dynamic-type] [--all] [--rules a,b] [--json]
                                       accessibility audit of the app in front (labels, 44 pt targets, contrast,
                                       Dynamic Type, duplicates, hidden controls, traits); --dynamic-type: re-check at
                                       the largest text size (the phone's setting is put back)
  action NAME [TARGET] [--dir up|down|left|right|next|previous] [--name CUSTOM]
                                       an accessibility action: activate increment decrement scroll escape magic_tap
                                       custom
  compare BASELINE.png [--image P] [--tolerance N] [--threshold 0.1%|N] [--mask X,Y,W,H] [--mask-element T]
          [--diff D.png] [--record-missing] [--json]
                                       the screen against a baseline PNG (compare --help); exit 1 when it differs
{NET}
{GPU}
{TRANSLATOR}
{DOCUMENTS}
{CAPTURE}
Actions print what they did and the screen after it (--after diff: only changes, --after none: nothing; --json).
The phone: --phone NAME (name, folder or path), else $X86SIM_DEVICE, else the only running phone.";

fn pick(phone: Option<&str>) -> Result<instance::Instance> {
    if let Some(k) = phone {
        return instance::find(k).ok_or_else(|| anyhow!("no device {k:?} (devices: {})", instance::list().iter().map(|i| i.name.clone()).collect::<Vec<_>>().join(", ")));
    }
    if let Ok(d) = std::env::var("X86SIM_DEVICE") {
        if !d.is_empty() && std::path::Path::new(&d).join("sim.env").exists() {
            return Ok(instance::load(std::path::Path::new(&d)));
        }
    }
    let running: Vec<_> = instance::summaries_unprobed(0).into_iter().filter(|s| s.state != "off").collect();
    if running.len() == 1 {
        return instance::find(&running[0].id).ok_or_else(|| anyhow!("device vanished"));
    }
    bail!("say which device (--phone NAME)")
}

fn main() {
    if let Err(e) = run() {
        eprintln!("x86sim: {e:#}");
        // an error on a phone whose SpringBoard is stuck: say so, and how to restart it
        let a: Vec<String> = std::env::args().collect();
        let phone = a.iter().position(|x| x == "--phone" || x == "-p").and_then(|i| a.get(i + 1)).map(String::as_str);
        if let Some(h) = x86sim_core::liveness::unresponsive_hint(phone, &format!("{e:#}")) {
            eprintln!("x86sim: {h}");
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // net: options of its own (x86sim net ...)
    let first = if matches!(args.first().map(String::as_str), Some("--phone" | "-p")) { 2 } else { 0 };
    if args.get(first).map(String::as_str) == Some("compare") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        return ax_compare::run(|| pick(phone.as_deref()), rest);
    }
    if args.get(first).map(String::as_str) == Some("net") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        return ax_net::run(&pick(phone.as_deref())?, rest);
    }
    if args.get(first).map(String::as_str) == Some("documents") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        return ax_documents::run(&pick(phone.as_deref())?, rest);
    }
    if args.get(first).map(String::as_str) == Some("capture") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        return ax_capture::run(|| pick(phone.as_deref()), rest);
    }
    if args.get(first).map(String::as_str) == Some("translator") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        return ax_translator::run(&pick(phone.as_deref())?, rest);
    }
    // the boot watchdog (cli/libexec/arm64/bootwatch.sh): a device dir, no phone lookup
    if args.first().map(String::as_str) == Some("bootwatch") {
        std::process::exit(x86sim_core::bootwatch::cli(&args[1..])?);
    }
    if args.get(first).map(String::as_str) == Some("ps") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        return x86sim_core::procs::cli(&pick(phone.as_deref())?, rest);
    }
    if args.get(first).map(String::as_str) == Some("gpu") {
        let phone = (first == 2).then(|| args[1].clone());
        let rest = args.split_off(first + 1);
        // a list needs no device: the one picked, if any
        let inst = match pick(phone.as_deref()) {
            Ok(i) => Some(i),
            Err(e) if phone.is_some() || rest.first().is_some_and(|c| c == "set") => return Err(e),
            Err(_) => None,
        };
        return ax_gpu::run(inst, rest);
    }
    let mut flag = |name: &str| -> bool {
        if let Some(i) = args.iter().position(|a| a == name) {
            args.remove(i);
            true
        } else {
            false
        }
    };
    let json = flag("--json");
    let all = flag("--all");
    let diff = flag("--diff");
    let gone = flag("--gone");
    let clear = flag("--clear");
    let submit = flag("--submit");
    let keys = flag("--keys");
    let append = flag("--append");
    let stop = flag("--stop");
    let privileged = flag("--privileged");
    let kill = flag("--kill");
    let tri = |on: bool, off: bool| if on { Some(true) } else if off { Some(false) } else { None };
    let (en, dis) = (flag("--enabled"), flag("--disabled"));
    let (sel, unsel) = (flag("--selected"), flag("--unselected"));
    let (foc, unfoc) = (flag("--focused"), flag("--unfocused"));
    let (enabled, selected, focused) = (tri(en, dis), tri(sel, unsel), tri(foc, unfoc));
    let dynamic_type = flag("--dynamic-type");
    let ocr = flag("--ocr");
    let mut opt = |name: &str| -> Option<String> {
        let i = args.iter().position(|a| a == name)?;
        if i + 1 >= args.len() {
            return None;
        }
        let v = args.remove(i + 1);
        args.remove(i);
        Some(v)
    };
    let phone = opt("--phone").or_else(|| opt("-p"));
    let after_s = opt("--after");
    let ms = opt("--ms");
    let at = opt("--at");
    let dir = opt("--dir");
    let max = opt("--max");
    let timeout = opt("--timeout");
    let scale = opt("--scale");
    let rules = opt("--rules");
    let aname = opt("--name");
    let target_opt = opt("--target");
    let into = opt("--into");
    let submit_tap = opt("--submit-tap");
    let hold = opt("--hold");
    let (xlabel, xvalue, xcontains, xcount) = (opt("--label"), opt("--value"), opt("--contains"), opt("--count"));
    // --marks [actionable]: the value is optional (after every opt(): the closure borrows args)
    let marks = match args.iter().position(|a| a == "--marks") {
        Some(i) => {
            args.remove(i);
            if args.get(i).map(String::as_str) == Some("actionable") {
                args.remove(i);
                Some(x86sim_core::marks::Marks::Actionable)
            } else {
                Some(x86sim_core::marks::Marks::All)
            }
        }
        None => None,
    };
    if args.is_empty() || args[0] == "help" || args[0] == "--help" || args[0] == "-h" {
        println!("{}", USAGE.replace("{NET}", ax_net::USAGE).replace("{GPU}", ax_gpu::USAGE).replace("{TRANSLATOR}", ax_translator::USAGE).replace("{DOCUMENTS}", ax_documents::USAGE).replace("{CAPTURE}", ax_capture::USAGE).replace("{PS}", x86sim_core::procs::USAGE));
        return Ok(());
    }
    // device-delete NAME [--stop] [--privileged] (cli/x86sim device delete): the device named, never a default one
    if args[0] == "device-delete" {
        let name = args.get(1).cloned().or(phone.clone()).ok_or_else(|| anyhow!("device delete NAME [--stop] [--privileged]"))?;
        let inst = instance::find(&name).ok_or_else(|| anyhow!("no device {name:?} (x86sim device list)"))?;
        let d = x86sim_core::devdelete::delete(&inst, stop, privileged)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&d)?);
        } else {
            print!("{}", d.text());
        }
        if !d.left.is_empty() {
            std::process::exit(3);
        }
        return Ok(());
    }
    let inst = pick(phone.as_deref())?;
    let after = After::parse(after_s.as_deref());
    let cmd = args.remove(0);
    let rest = args.join(" ");
    let need = |what: &str| -> Result<()> {
        if rest.is_empty() {
            bail!("{cmd}: {what} required\n{USAGE}");
        }
        Ok(())
    };
    let print = |o: ax::Outcome| {
        if json {
            println!("{}", serde_json::to_string_pretty(&o).unwrap_or_default());
        } else {
            print!("{}", o.text());
        }
    };
    match cmd.as_str() {
        "snapshot" | "snap" | "ss" => {
            let prev = ax::last(&inst);
            let s = ax::snapshot(&inst, SnapOpts { all, ocr, ..Default::default() })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
            } else if diff {
                match prev {
                    Some(p) => print!("{}", s.diff(&p)),
                    None => print!("{}", s.text()),
                }
            } else {
                print!("{}", s.text());
            }
            if !json {
                eprintln!("({} elements, {} ms)", s.elements.len(), s.ms);
            }
        }
        "inspect" => {
            let s = x86sim_core::axinspect::inspect(&inst, all)?;
            let n: Vec<f64> = args.iter().filter_map(|a| a.parse().ok()).collect();
            let el = if n.len() == 2 && args.len() == 2 {
                Some(x86sim_core::axinspect::element_at(&s, n[0], n[1]).ok_or_else(|| anyhow!("no element at {} {}", n[0], n[1]))?)
            } else if !rest.is_empty() {
                Some(ax::find(&s, &rest)?)
            } else {
                None
            };
            match (el, json) {
                (Some(e), true) => println!("{}", serde_json::to_string_pretty(&x86sim_core::axinspect::element_json(e))?),
                (Some(e), false) => print!("{}", x86sim_core::axinspect::describe(e)),
                (None, true) => println!("{}", serde_json::to_string_pretty(&s)?),
                (None, false) => {
                    print!("{}", s.text());
                    for h in &s.hidden {
                        println!("not reachable by VoiceOver: {} {} {} {}", h["app"].as_str().unwrap_or(""), h["class"].as_str().unwrap_or(""), h["frame"], h["why"].as_str().unwrap_or(""));
                    }
                }
            }
        }
        "audit" => {
            let o = x86sim_core::axaudit::AuditOpts { dynamic_type, all, rules: rules.map(|r| r.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default() };
            let r = x86sim_core::axaudit::audit(&inst, &o)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                print!("{}", r.text());
            }
        }
        "action" => {
            let name = args.first().cloned().ok_or_else(|| anyhow!("action: {}", x86sim_core::axinspect::ACTIONS.join(" | ")))?;
            let target = args[1..].join(" ");
            let arg = dir.as_deref().or(aname.as_deref());
            print(x86sim_core::axinspect::action(&inst, (!target.is_empty()).then_some(target.as_str()), &name, arg, after)?)
        }
        "find" => {
            need("a target")?;
            let s = ax::snapshot(&inst, SnapOpts { all, ..Default::default() })?;
            let hits = ax::find_all(&s, &ax::parse_target(&rest));
            if hits.is_empty() {
                bail!("nothing matches {rest:?}");
            }
            for e in hits {
                if json {
                    println!("{}", serde_json::to_string(e)?);
                } else {
                    println!("{}  [{} {}]", e.line(s.screen), e.layer, e.app);
                }
            }
        }
        "tap" => {
            need("a target")?;
            print(ax::tap(&inst, &rest, 80, after)?)
        }
        "long-press" | "longpress" => {
            need("a target")?;
            print(ax::tap(&inst, &rest, ms.and_then(|m| m.parse().ok()).unwrap_or(800), after)?)
        }
        "type" => print(x86sim_core::axact::type_into(&inst, into.as_deref(), &rest, clear, submit, keys, after)?),
        "fill" => {
            let fields: Vec<x86sim_core::axact::FillField> = args
                .iter()
                .map(|a| {
                    let (t, v) = a.split_once('=').ok_or_else(|| anyhow!("fill: TARGET=TEXT, not {a:?}"))?;
                    Ok(x86sim_core::axact::FillField { target: t.to_string(), text: v.to_string(), clear: Some(!append) })
                })
                .collect::<Result<_>>()?;
            let sub = match (submit, submit_tap) {
                (_, Some(t)) => x86sim_core::axact::Submit::Tap(t),
                (true, None) => x86sim_core::axact::Submit::Return,
                _ => x86sim_core::axact::Submit::None,
            };
            print(x86sim_core::axact::fill(&inst, &fields, &sub, after)?)
        }
        "drag" => {
            anyhow::ensure!(args.len() == 2, "drag FROM TO (each a target or \"X,Y\"; quote labels with spaces)");
            print(x86sim_core::axact::drag(&inst, &args[0], &args[1], hold.and_then(|h| h.parse().ok()).unwrap_or(600), ms.and_then(|m| m.parse().ok()).unwrap_or(600), after)?)
        }
        "set-value" | "setvalue" => {
            let t = args.first().cloned().ok_or_else(|| anyhow!("set-value TARGET VALUE"))?;
            if args.len() < 2 {
                let (e, s) = ax::resolve(&inst, &t)?;
                println!("{}\n{}", e.line(s.screen), serde_json::to_string_pretty(&x86sim_core::axact::control_info(&inst, &e)?)?);
            } else {
                print(x86sim_core::axact::set_value(&inst, &t, &serde_json::Value::String(args[1..].join(" ")), after)?)
            }
        }
        "key" => {
            need("a key")?;
            print(ax::key(&inst, &rest, after)?)
        }
        "scroll" => {
            let d = args.first().cloned().unwrap_or_else(|| "down".into());
            let amount = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0.5);
            print(ax::scroll(&inst, &d, amount, at.as_deref(), after)?)
        }
        "swipe" => {
            let n: Vec<f64> = args.iter().filter_map(|a| a.parse().ok()).collect();
            if n.len() >= 4 {
                print(ax::swipe(&inst, (n[0], n[1]), (n[2], n[3]), n.get(4).map(|m| *m as u64).unwrap_or(250), after)?)
            } else {
                print(ax::swipe_dir(&inst, args.first().map(|s| s.as_str()).unwrap_or("up"), after)?)
            }
        }
        "scroll-to" | "scrollto" => {
            need("a target")?;
            print(ax::scroll_to(&inst, &rest, dir.as_deref().unwrap_or("down"), max.and_then(|m| m.parse().ok()).unwrap_or(10), after)?)
        }
        "expect" | "wait-for" | "waitfor" if cmd == "expect" || xlabel.is_some() || xvalue.is_some() || xcontains.is_some() || xcount.is_some() || enabled.is_some() || selected.is_some() || focused.is_some() => {
            need("a target")?;
            let x = x86sim_core::axact::Expect {
                exists: gone.then_some(false),
                label: xlabel,
                value: xvalue,
                contains: xcontains,
                enabled,
                selected,
                focused,
                count: xcount.and_then(|c| c.parse().ok()),
            };
            let dflt = if cmd == "expect" { 0.0 } else { 20.0 };
            let t = Duration::from_secs_f64(timeout.and_then(|t| t.parse().ok()).unwrap_or(dflt));
            print(x86sim_core::axact::expect(&inst, &rest, &x, t)?)
        }
        "wait-for" | "waitfor" => {
            need("a target")?;
            let t = Duration::from_secs_f64(timeout.and_then(|t| t.parse().ok()).unwrap_or(20.0));
            print(ax::wait_for(&inst, &rest, gone, t)?)
        }
        "press" => {
            let b = args.first().cloned().ok_or_else(|| anyhow!("press: a button (home lock side ...)"))?;
            print(ax::press(&inst, &b, args.get(1).and_then(|m| m.parse().ok()).unwrap_or(100), after)?)
        }
        "keyboard" | "kb" => {
            let w = args.first().cloned().unwrap_or_else(|| "status".into());
            let h = args.get(1).cloned().unwrap_or_else(|| "toggle".into());
            print(ax::keyboard(&inst, &w, &h, after)?)
        }
        "open" => {
            need("a URL")?;
            print(ax::open_url(&inst, &rest, after)?)
        }
        "launch" => {
            let b = args.first().cloned().ok_or_else(|| anyhow!("launch: a bundle id"))?;
            print(ax::launch(&inst, &b, &args[1..], after)?)
        }
        "terminate" if kill => {
            need("a bundle id")?;
            let before = ax::last(&inst);
            let pids = x86sim_core::appstate::kill_app(&inst, &rest)?;
            print(ax::outcome(&inst, format!("killed {rest} (SIGKILL, pid {pids:?})"), before, after))
        }
        "terminate" => {
            need("a bundle id")?;
            print(ax::terminate(&inst, &rest, after)?)
        }
        "record" => {
            let v = match args.first().map(|s| s.as_str()) {
                Some("start") => x86sim_core::record::start(&inst, std::path::Path::new(args.get(1).map(|s| s.as_str()).unwrap_or("")), max.and_then(|m| m.parse().ok()).unwrap_or(300.0), "h264")?,
                Some("stop") => x86sim_core::record::stop(&inst)?,
                Some("status") | None => x86sim_core::record::status(&inst)?,
                Some(o) => bail!("record start OUT.mp4 [--max S] | stop | status, not {o}"),
            };
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        "app-state" | "appstate" => {
            let v = x86sim_core::appstate::app_state(&inst, args.first().map(|s| s.as_str()))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if v.is_empty() {
                println!("no app running");
            } else {
                for x in &v {
                    println!("{}", x.text());
                }
            }
        }
        "screenshot" | "shot" => {
            let div = scale.and_then(|s| s.parse().ok()).unwrap_or(inst.scale.round().max(1.0) as u32);
            let mut listing = String::new();
            let (png, w, h) = match (&target_opt, marks) {
                (Some(t), _) => {
                    let (p, w, h, e) = x86sim_core::marks::element_shot(&inst, t, div)?;
                    listing = format!("{}\n", e.line((w as f64, h as f64)));
                    (p, w, h)
                }
                (None, Some(m)) => {
                    let (p, w, h, n, snap) = x86sim_core::marks::marked(&inst, m, div, ocr)?;
                    listing = format!("{n} marks\n{}", snap.text());
                    (p, w, h)
                }
                (None, None) => ax::screenshot(&inst, div)?,
            };
            let out = args.first().cloned().unwrap_or_else(|| format!("x86sim-{}.png", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)));
            std::fs::write(&out, png)?;
            println!("{out} ({w}x{h})");
            print!("{listing}");
        }
        o => bail!("unknown command {o}\n{USAGE}"),
    }
    Ok(())
}
