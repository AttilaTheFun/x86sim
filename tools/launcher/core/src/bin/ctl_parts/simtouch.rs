//! x86sim-ctl simtouch VERB ARGS: touches, keys, buttons and text to a device through host/indigohid's socket (core
//! hid.rs), in device pixels as `x86sim tap X Y` / `swipe` / `text` give them, plus openurl / app (host/openurl's
//! queue), memwarn and dismiss (permission prompts answered from the screen's text). The socket: $SIMHID_SOCKET, else
//! the configured device's data/simhid.sock; the screen size: the frame ring's ($SIMFB_RING_LINUX), else
//! $SIMULATOR_MAINSCREEN_WIDTH/HEIGHT, else the iPhone 17's 1206x2622.
use std::path::{Path, PathBuf};
use std::time::Duration;
use x86sim_core::{devctl, features, hid::Hid, openurl, prompts, ring};

const USAGE: &str = include_str!("simtouch-usage.txt");

fn device_size() -> (f64, f64) {
    if let Some((w, h)) = ring::Ring::new(&ring::default_path()).size() {
        if w > 0 && h > 0 {
            return (w as f64, h as f64);
        }
    }
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
    let (w, h) = (env("SIMULATOR_MAINSCREEN_WIDTH"), env("SIMULATOR_MAINSCREEN_HEIGHT"));
    if w > 0 && h > 0 {
        return (w as f64, h as f64);
    }
    (1206.0, 2622.0)
}

fn socket() -> PathBuf {
    std::env::var_os("SIMHID_SOCKET").filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| devctl::config_device().join("data/simhid.sock"))
}

/// A device-pixel coordinate normalized as simhid takes it, rounded to the 5 decimals the line carries (so hid.rs's
/// f32 writes exactly what the f64 value rounds to)
fn norm(v: f64, size: f64) -> f32 {
    format!("{:.5}", v / size).parse().unwrap_or(0.0)
}

struct Bad(String);

fn num(a: &[String], i: usize) -> Result<f64, Bad> {
    let s = a.get(i).ok_or_else(|| Bad(format!("{}: missing argument {i}", a[0])))?;
    s.trim().parse::<f64>().map_err(|_| Bad(format!("{}: {s:?} is not a number", a[0])))
}

fn opt_num(a: &[String], i: usize, default: f64) -> Result<f64, Bad> {
    if a.len() > i { num(a, i) } else { Ok(default) }
}

pub fn main(args: Vec<String>) -> i32 {
    let a = if args.is_empty() { vec!["help".to_string()] } else { args };
    match run(&a) {
        Ok(code) => code,
        Err(Bad(m)) => {
            eprintln!("simtouch: {m}");
            1
        }
    }
}

fn run(a: &[String]) -> Result<i32, Bad> {
    let sock = socket();
    let data = sock.parent().unwrap_or(Path::new(".")).to_path_buf();
    let (w, h) = device_size();
    let verb = a[0].as_str();
    match verb {
        "dismiss" => {
            let rounds = if a.len() > 1 { num(a, 1)? as i64 } else { 3 };
            let dump = devctl::config_device().join("data/framebuffer.bgra");
            for _ in 0..rounds {
                let Some(b) = prompts::find_allow_button(&ring::default_path(), &dump, &x86sim_core::aot::scratch()) else { return Ok(0) };
                println!("simtouch: prompt: tapping {} at {},{}", devctl::py_repr_str(&b.text), b.x as i64, b.y as i64);
                let mut hd = Hid::new(&sock);
                connect(&mut hd, &sock)?;
                hd.tap(norm(b.x, w), norm(b.y, h));
                drop(hd);
                std::thread::sleep(Duration::from_secs(2));
            }
            return Ok(0);
        }
        "openurl" | "app" => {
            let rest = a[1..].join(" ");
            let line = if verb == "app" { format!("app {rest}") } else { rest };
            openurl::enqueue(&data, &line).map_err(|e| Bad(format!("{verb}: {e}")))?;
            return Ok(0);
        }
        "memwarn" => {
            // as Apple's SimDevice simulateMemoryWarning: the simulator's libdispatch watches $SIMULATOR_MEMORY_WARNINGS
            // (NOTE_ATTRIB) and reports memory pressure to every process
            let f = data.join("var/run/memory_warning_simulation");
            let now = std::time::SystemTime::now();
            std::fs::OpenOptions::new()
                .write(true)
                .open(&f)
                .and_then(|fh| fh.set_times(std::fs::FileTimes::new().set_accessed(now).set_modified(now)))
                .map_err(|e| Bad(format!("memwarn: {}: {e}", f.display())))?;
            return Ok(0);
        }
        _ => {}
    }
    let known = [
        "tap", "swipe", "edgeswipe", "pinch", "pan2", "home", "lock", "button", "shake", "rotate", "biometric", "gamepad", "pointer", "gesture", "appswitcher", "standby", "trackpad", "orientation", "crown", "key", "text", "raw",
    ];
    if !known.contains(&verb) {
        eprintln!("{USAGE}");
        return Ok(1);
    }
    let text = a[1..].join(" ");
    if verb == "text" {
        if let Some(c) = text.chars().find(|c| *c != '\u{8}' && x86sim_core::keymap::us_stroke(*c).is_none()) {
            return Err(Bad(format!("unsupported character {} (U+{:04X}): HID text only supports US ASCII", devctl::py_repr_str(&c.to_string()), c as u32)));
        }
    }
    let mut hd = Hid::new(&sock);
    connect(&mut hd, &sock)?;
    match verb {
        "tap" => {
            let (x, y) = (num(a, 1)?, num(a, 2)?);
            hd.tap(norm(x, w), norm(y, h));
        }
        "swipe" | "edgeswipe" => {
            let (edge, a) = if verb == "edgeswipe" { (Some(a.get(1).cloned().unwrap_or_default()), &a[1..]) } else { (None, a) };
            let (x1, y1, x2, y2) = (num(a, 1)?, num(a, 2)?, num(a, 3)?, num(a, 4)?);
            let ms = opt_num(a, 5, 300.0)?;
            let hold = opt_num(a, 6, 0.0)?;
            let edge: Option<String> = match edge {
                Some(e) => Some(e),
                None => x86sim_core::hid::edge_at(norm(x1, w), norm(y1, h), w as u32, h as u32).map(String::from),
            };
            // "none" is a name simhid takes too (no edge), as the former script sent it
            hd.swipe_path(ms, hold, edge.as_deref(), |f| (norm(x1 + (x2 - x1) * f, w), norm(y1 + (y2 - y1) * f, h)));
        }
        "pinch" | "pan2" => {
            let ms = opt_num(a, 5, 500.0)?;
            let n = ((ms / 16.0) as i64).max(2) as u64;
            let v = [num(a, 1)?, num(a, 2)?, num(a, 3)?, num(a, 4)?];
            let pinch = verb == "pinch";
            hd.touch2_path(ms, n, |t| {
                let (x1, y1, x2, y2) = if pinch {
                    let r = v[2] + (v[3] - v[2]) * t;
                    (v[0] - r, v[1], v[0] + r, v[1])
                } else {
                    let (x, y) = (v[0] + (v[2] - v[0]) * t, v[1] + (v[3] - v[1]) * t);
                    (x - 100.0, y, x + 100.0, y)
                };
                (norm(x1, w), norm(y1, h), norm(x2, w), norm(y2, h))
            });
        }
        "home" | "lock" => hd.press_for(verb, 100),
        "button" => {
            let name = a.get(1).ok_or_else(|| Bad("button: which one".into()))?;
            let hold = opt_num(a, 2, 100.0)?;
            hd.button(name, true);
            std::thread::sleep(Duration::from_secs_f64((hold / 1000.0).max(0.0)));
            hd.button(name, false);
        }
        "shake" | "rotate" | "biometric" | "gamepad" | "pointer" | "gesture" | "appswitcher" | "standby" | "trackpad" => {
            hd.send(&a.join(" "));
            if a.get(1).map(String::as_str) == Some("show") && verb == "standby" {
                // StandBy's backdrop (the blurred widgets) comes from PosterBoard's posterboardservices endpoint, which
                // only exists while PosterBoard runs; the "wallpaper" feature (off by default) is what runs it
                let dev = data.parent().unwrap_or(Path::new("."));
                if !features::load(dev).enabled("wallpaper") {
                    eprintln!("simtouch: StandBy shows on a black backdrop: turn on the \"wallpaper\" feature (PosterBoard) and restart for the blurred widgets of Apple's simulator");
                }
            }
        }
        "orientation" => {
            let f = data.join("orientation");
            let stamp = || std::fs::metadata(&f).and_then(|m| m.modified()).ok();
            let before = stamp();
            hd.send(&a.join(" "));
            // simhid writes the orientation it ends up in
            for _ in 0..40 {
                std::thread::sleep(Duration::from_millis(50));
                if stamp().is_some() && stamp() != before {
                    break;
                }
            }
            match std::fs::read_to_string(&f) {
                Ok(o) => println!("{}", o.trim()),
                Err(_) => {
                    eprintln!("simtouch: no orientation reported (this device has none, or an older simhid)");
                    return Ok(1);
                }
            }
        }
        "crown" => {
            let delta = num(a, 1)?;
            let steps = if a.len() > 2 { num(a, 2)? as u32 } else { 8 };
            hd.crown_steps(delta, steps);
        }
        "key" => {
            // a usage (page 7: 0x28 = return) or a name
            let k = a.get(1).ok_or_else(|| Bad("key: which one".into()))?;
            let u = x86sim_core::ax::key_named(k).ok_or_else(|| Bad(format!("key: {k:?} is no key name or usage")))?;
            hd.key(true, u);
            hd.key(false, u);
        }
        "text" => {
            let _ = hd.type_keys(&text);
        }
        "raw" => {
            for l in &a[1..] {
                hd.send(l);
            }
        }
        _ => unreachable!(),
    }
    std::thread::sleep(Duration::from_millis(50));
    Ok(0)
}

fn connect(hd: &mut Hid, sock: &Path) -> Result<(), Bad> {
    hd.connect().map_err(|e| Bad(format!("cannot connect to {}: {e} (is the device running?)", sock.display())))
}
