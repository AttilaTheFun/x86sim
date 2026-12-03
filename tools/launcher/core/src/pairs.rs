//! Watch / iPhone pairs (simctl pair), for the launcher, x86sim serve, the MCP server, the pool and `x86sim-ctl pairs`
//! (the CLI's `x86sim pair` / `unpair` / `pair_activate` / `pair_set` / `list pairs`, boot-a64.sh's `boot-env`).
//!
//! - The pairs are var/device_pairs.json (Apple's device_set.plist DevicePairs): `{"pairs": {UUID: {"companion": phone
//!   UDID, "gizmo": watch UDID, "active": bool, "together": bool}}}`. This module is the one writer ([`pair_devices`],
//!   [`unpair`], [`activate`], [`set_together`]), so the CLI, MCP, launcher and web page make the same checks; the file
//!   keeps the layout and key order cli/libexec/pairs.py wrote (that script is now a shim that runs x86sim-ctl pairs).
//! - A device pairs at boot (boot-a64.sh, host/pairsimhost): boot-a64.sh evaluates [`boot_env`]'s shell assignments and
//!   writes the pairing it runs with to `<device>/pair-boot` ("<peer UDID> <active>"). A running device whose file
//!   differs from what boot_env would give now has a pending change (`pending`). `apply` restarts such devices, so a
//!   pair / unpair / pair_activate takes effect without a manual reboot. An unpair leaves `<device>/pair-cleanup` in
//!   both devices: their next boot removes the stale NanoRegistry pairing.
//! - Together (a pair's `together`, default on): starting either device of the phone's active pair also starts the
//!   other, and stopping one stops the other (instance::start / instance::stop).
use crate::aot::repo_root;
use crate::instance::{self, Instance};
use crate::pyjson::{self, Py};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Pair {
    /// the pair's UUID
    pub id: String,
    /// the iPhone's UDID (Apple's "companion")
    pub phone: String,
    /// the watch's UDID (Apple's "gizmo")
    pub watch: String,
    /// the phone's active pair (one per phone)
    pub active: bool,
    /// start and stop the two devices together
    pub together: bool,
}

impl Pair {
    /// the other device of the pair, if `udid` is one of its two
    pub fn peer_of(&self, udid: &str) -> Option<&str> {
        if self.phone == udid {
            Some(&self.watch)
        } else if self.watch == udid {
            Some(&self.phone)
        } else {
            None
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct Raw {
    companion: String,
    gizmo: String,
    #[serde(default)]
    active: bool,
    #[serde(default = "yes")]
    together: bool,
}

#[derive(Deserialize, Default)]
struct Store {
    #[serde(default)]
    pairs: BTreeMap<String, Raw>,
}

pub fn store_path() -> PathBuf {
    repo_root().join("var/device_pairs.json")
}

/// The pairs in a store file's text, sorted by UUID (as boot_env walks them)
pub fn parse(text: &str) -> Vec<Pair> {
    let st: Store = serde_json::from_str(text).unwrap_or_default();
    st.pairs.into_iter().map(|(id, r)| Pair { id, phone: r.companion, watch: r.gizmo, active: r.active, together: r.together }).collect()
}

/// Every pair. Re-read only when the file changes (the launcher asks every frame).
pub fn list() -> Vec<Pair> {
    static CACHE: Mutex<Option<(Option<std::time::SystemTime>, u64, Vec<Pair>)>> = Mutex::new(None);
    let p = store_path();
    let meta = std::fs::metadata(&p).ok();
    let key = (meta.as_ref().and_then(|m| m.modified().ok()), meta.as_ref().map(|m| m.len()).unwrap_or(0));
    let mut c = CACHE.lock().unwrap();
    if let Some((t, n, v)) = c.as_ref() {
        if (*t, *n) == key {
            return v.clone();
        }
    }
    let v = parse(&std::fs::read_to_string(&p).unwrap_or_default());
    *c = Some((key.0, key.1, v.clone()));
    v
}

/// The pair a device boots with (as [`boot_env`]): a phone's active pair (else its first), a watch's one pair
pub fn boot_pair<'a>(pairs: &'a [Pair], udid: &str) -> Option<&'a Pair> {
    let mut best: Option<&Pair> = None;
    for p in pairs.iter().filter(|p| p.peer_of(udid).is_some()) {
        if best.is_none_or(|b| p.active && !b.active) {
            best = Some(p);
        }
    }
    best
}

/// The device's partner in its phone's active pair: what is shown, started and stopped with it
pub fn active_pair<'a>(pairs: &'a [Pair], udid: &str) -> Option<&'a Pair> {
    if udid.is_empty() {
        return None;
    }
    boot_pair(pairs, udid).filter(|p| p.active)
}

/// "<peer> <active>" as boot-a64.sh writes it to <device>/pair-boot for the pairing it would boot with now
pub fn expected_boot(pairs: &[Pair], udid: &str) -> String {
    match boot_pair(pairs, udid) {
        Some(p) => format!("{} {}", p.peer_of(udid).unwrap_or(""), p.active as u8),
        None => " 0".into(),
    }
}

/// The pairing a device's last boot ran with (" 0": none, also a device booted before pair-boot was written)
pub fn booted_with(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("pair-boot")).map(|s| s.trim_end_matches('\n').to_string()).unwrap_or_else(|_| " 0".into())
}

/// A pair / unpair / pair_activate since this running device booted: it applies at a restart
pub fn pending(pairs: &[Pair], inst: &Instance, running: bool) -> bool {
    running && matches!(inst.platform.as_str(), "ios" | "watchos") && !inst.udid.is_empty() && booted_with(&inst.dir) != expected_boot(pairs, &inst.udid)
}

/// Where a paired device's pairsimhost listens: short, as a Unix socket path must be (104 bytes inside Darling,
/// /Volumes/SystemRoot prefixed). /run/user/<uid> first, whatever the booting process's XDG_RUNTIME_DIR: both devices
/// of a pair must name the same directory
pub fn sock_dir() -> PathBuf {
    // SAFETY: plain libc call
    let run = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
    if run.is_dir() {
        return run.join("x86sim-pair");
    }
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/tmp".into())).join("x86sim-pair")
}

/// The device's pairsimhost answers (it is booted with a pairing)
pub fn listening(udid: &str) -> bool {
    std::os::unix::net::UnixStream::connect(sock_dir().join(format!("{udid}.sock"))).is_ok()
}

/// Both devices' pairsimhosts answer (simctl's "connected")
pub fn connected(p: &Pair) -> bool {
    listening(&p.watch) && listening(&p.phone)
}

/// A pair by its UUID (any case) or the first 8+ characters of it
pub fn find(key: &str) -> Option<Pair> {
    let k = key.trim().to_uppercase();
    let all = list();
    all.iter().find(|p| p.id.to_uppercase() == k).or_else(|| if k.len() >= 8 { all.iter().find(|p| p.id.to_uppercase().starts_with(&k)) } else { None }).cloned()
}

/// A pair named by its UUID (or 8+ leading characters), or by a device of it: a watch's pair, a phone's active one (else
/// its first)
pub fn resolve(key: &str) -> Result<Pair> {
    if let Some(p) = find(key) {
        return Ok(p);
    }
    let inst = instance::find(key).with_context(|| format!("no pair or device {key:?} (sim_pairs)"))?;
    boot_pair(&list(), &inst.udid).cloned().with_context(|| format!("{} is in no pair", inst.name))
}

/// Pairs a watch with an iPhone (it becomes the phone's active pair): the new pair's UUID
pub fn pair(watch: &Instance, phone: &Instance) -> Result<String> {
    pair_devices(&watch.udid, &phone.udid)
}

/// A device as the pair commands name them: var/device-a64* with a sim.env
#[derive(Debug, Clone)]
pub struct Dev {
    pub dir: PathBuf,
    /// device-a64-NAME
    pub folder: String,
    pub name: String,
    pub udid: String,
    /// ios, watchos, tvos or xros (from the runtime in its sim.env)
    pub platform: &'static str,
    /// SIMULATOR_MODEL_IDENTIFIER (iPhone18,1, Watch7,1, ...)
    pub model: String,
}

fn var_dir() -> PathBuf {
    repo_root().join("var")
}

fn sim_env(d: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(d.join("sim.env")).unwrap_or_default().lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Every arm64 device (sorted by folder)
pub fn devices() -> Vec<Dev> {
    let var = var_dir();
    let mut names: Vec<String> = std::fs::read_dir(&var).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let mut out = vec![];
    for n in names {
        let d = var.join(&n);
        if !n.starts_with("device-a64") || !d.join("sim.env").is_file() {
            continue;
        }
        let e = sim_env(&d);
        let name = std::fs::read_to_string(d.join("name")).map(|s| s.trim().to_string()).unwrap_or_else(|_| n.strip_prefix("device-a64-").unwrap_or(&n).to_string());
        let rt = e.get("DYLD_ROOT_PATH").map(String::as_str).unwrap_or("");
        let platform = if rt.contains("watchOS") {
            "watchos"
        } else if rt.contains("tvOS") {
            "tvos"
        } else if rt.contains("xrOS") {
            "xros"
        } else {
            "ios"
        };
        out.push(Dev { dir: d, folder: n, name, udid: e.get("SIMULATOR_UDID").cloned().unwrap_or_default(), platform, model: e.get("SIMULATOR_MODEL_IDENTIFIER").cloned().unwrap_or_default() });
    }
    out
}

/// `os.path.abspath`: absolute and lexically normalized, symlinks kept
fn abspath(p: &str) -> PathBuf {
    let p = Path::new(p);
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).join(p) };
    let mut out = PathBuf::from("/");
    for c in abs.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::Normal(x) => out.push(x),
            _ => {}
        }
    }
    out
}

/// A device by its UDID, name, folder (device-a64-NAME or NAME) or path
pub fn find_device(arg: &str) -> Result<Dev> {
    let a = arg.contains('/').then(|| abspath(arg));
    devices()
        .into_iter()
        .find(|d| arg == d.udid || arg == d.name || arg == d.folder || arg == d.folder.get("device-a64-".len()..).unwrap_or("") || a.as_deref() == Some(d.dir.as_path()))
        .with_context(|| format!("no device {arg} (x86sim device list)"))
}

/// The store ({"pairs": {}} when missing or unreadable), its key order kept
fn load_store() -> Py {
    let mut st = pyjson::load(&store_path()).filter(Py::is_dict).unwrap_or_else(Py::dict);
    if !st.get("pairs").is_some_and(Py::is_dict) {
        st.set("pairs", Py::dict());
    }
    st
}

fn save_store(st: &Py) -> Result<()> {
    std::fs::create_dir_all(var_dir())?;
    pyjson::dump_atomic(&store_path(), st, Some(1), ".new").with_context(|| format!("writing {}", store_path().display()))
}

fn pairs_mut(st: &mut Py) -> &mut Py {
    st.get_mut("pairs").expect("load_store makes it")
}

fn field<'a>(pr: &'a Py, k: &str) -> &'a str {
    pr.get(k).and_then(Py::as_str).unwrap_or("")
}

/// A random UUID, upper case (as Apple's pair UUIDs)
fn new_uuid() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Pairs the watch with the iPhone (each by UDID, name, folder or path); the pair becomes the phone's active one.
/// The new pair's UUID.
pub fn pair_devices(watch: &str, phone: &str) -> Result<String> {
    let (w, p) = (find_device(watch)?, find_device(phone)?);
    anyhow::ensure!(w.platform == "watchos", "{} is not an Apple Watch", w.name);
    anyhow::ensure!(p.platform == "ios" && p.model.starts_with("iPhone"), "{} is not an iPhone (a watch pairs with an iPhone)", p.name);
    let mut st = load_store();
    let prs = pairs_mut(&mut st);
    if let Some((id, _)) = prs.entries().iter().find(|(_, pr)| field(pr, "gizmo") == w.udid) {
        anyhow::bail!("{} is already paired (pair {id}); unpair it first", w.name);
    }
    if let Py::Dict(v) = prs {
        for (_, pr) in v.iter_mut().filter(|(_, pr)| field(pr, "companion") == p.udid) {
            pr.set("active", Py::Bool(false));
        }
    }
    let id = new_uuid();
    prs.set(&id, pyjson::dict([("companion", Py::str(&p.udid)), ("gizmo", Py::str(&w.udid)), ("active", Py::Bool(true)), ("together", Py::Bool(true))]));
    save_store(&st)?;
    Ok(id)
}

/// The store's key of a pair UUID (any case)
fn pair_key(st: &Py, id: &str) -> Result<String> {
    let u = id.to_uppercase();
    st.get("pairs").map(Py::keys).unwrap_or_default().into_iter().find(|k| k.to_uppercase() == u).map(String::from).with_context(|| format!("no pair {id} (x86sim list pairs)"))
}

/// Removes a pair; both devices drop the NanoRegistry pairing at their next boot (pair-cleanup)
pub fn unpair(id: &str) -> Result<()> {
    let mut st = load_store();
    let k = pair_key(&st, id)?;
    let pr = pairs_mut(&mut st).remove(&k).unwrap_or(Py::Null);
    save_store(&st)?;
    let devs = devices();
    for u in [field(&pr, "companion"), field(&pr, "gizmo")] {
        // the last device with that UDID, as pairs.py's dict of them
        if let Some(d) = devs.iter().rev().find(|d| d.udid == u) {
            let _ = std::fs::File::create(d.dir.join("pair-cleanup"));
        }
    }
    Ok(())
}

/// Makes a pair its phone's active one (the phone's other pairs inactive)
pub fn activate(id: &str) -> Result<()> {
    let mut st = load_store();
    let k = pair_key(&st, id)?;
    let phone = st.get("pairs").and_then(|p| p.get(&k)).map(|pr| field(pr, "companion").to_string()).unwrap_or_default();
    if let Py::Dict(v) = pairs_mut(&mut st) {
        for (o, pr) in v.iter_mut().filter(|(_, pr)| field(pr, "companion") == phone) {
            pr.set("active", Py::Bool(*o == k));
        }
    }
    save_store(&st)
}

/// Start and stop the pair's two devices together, or not
pub fn set_together(id: &str, on: bool) -> Result<()> {
    let mut st = load_store();
    let k = pair_key(&st, id)?;
    if let Some(pr) = pairs_mut(&mut st).get_mut(&k) {
        pr.set("together", Py::Bool(on));
    }
    save_store(&st)
}

/// `x86sim pair_set <pair> <args>`: Err(None) when the arguments are not `--together on|off`
pub fn set_from_args(id: &str, args: &[String]) -> Result<(), Option<anyhow::Error>> {
    let st = load_store();
    pair_key(&st, id).map_err(Some)?;
    match args {
        [f, v] if f == "--together" && (v == "on" || v == "off") => set_together(id, v == "on").map_err(Some),
        _ => Err(None),
    }
}

/// The pairs as `x86sim list pairs --json` prints them (sorted by UUID): pair, active, connected, together, watch and
/// phone (udid, name, folder)
pub fn pairs_info() -> Py {
    let devs = devices();
    let by_udid = |u: &str| devs.iter().rev().find(|d| d.udid == u);
    let st = load_store();
    let mut prs: Vec<(String, Py)> = st.get("pairs").map(|p| p.entries().to_vec()).unwrap_or_default();
    prs.sort_by(|a, b| a.0.cmp(&b.0));
    let side = |u: &str| {
        let d = by_udid(u);
        pyjson::dict([("udid", Py::str(u)), ("name", Py::str(d.map(|d| d.name.as_str()).unwrap_or("(deleted)"))), ("folder", d.map(|d| Py::str(&d.folder)).unwrap_or(Py::Null))])
    };
    Py::List(
        prs.iter()
            .map(|(id, pr)| {
                let (g, c) = (field(pr, "gizmo"), field(pr, "companion"));
                let conn = by_udid(g).is_some() && by_udid(c).is_some() && listening(g) && listening(c);
                pyjson::dict([
                    ("pair", Py::str(id)),
                    ("active", pr.get("active").cloned().unwrap_or(Py::Null)),
                    ("connected", Py::Bool(conn)),
                    ("together", pr.get("together").cloned().unwrap_or(Py::Bool(true))),
                    ("watch", side(g)),
                    ("phone", side(c)),
                ])
            })
            .collect(),
    )
}

/// `x86sim list pairs`'s text
pub fn list_text(info: &Py) -> String {
    let mut s = String::from("== Device Pairs ==\n");
    if let Py::List(v) = info {
        for i in v {
            let g = |a: &str, b: &str| i.get(a).and_then(|x| x.get(b)).map(Py::py_str).unwrap_or_default();
            s += &format!(
                "{} ({}, {})\n",
                i.get("pair").map(Py::py_str).unwrap_or_default(),
                if i.get("active").is_some_and(Py::truthy) { "active" } else { "inactive" },
                if i.get("connected").is_some_and(Py::truthy) { "connected" } else { "disconnected" }
            );
            s += &format!("    Watch: {} ({})\n", g("watch", "name"), g("watch", "udid"));
            s += &format!("    Phone: {} ({})\n", g("phone", "name"), g("phone", "udid"));
        }
    }
    s
}

/// For boot-a64.sh: `PAIR_PEER=.. PAIR_ACTIVE=0|1 PAIR_ROLE=phone|watch| PAIR_SOCKDIR=..` for the device with this UDID
/// (a phone with several pairs: its active one, as Apple connects only the active pair's watch)
pub fn boot_env(udid: &str) -> String {
    let st = load_store();
    let mut prs: Vec<(String, Py)> = st.get("pairs").map(|p| p.entries().to_vec()).unwrap_or_default();
    prs.sort_by(|a, b| a.0.cmp(&b.0));
    let mut best: Option<&Py> = None;
    for (_, pr) in &prs {
        if udid == field(pr, "gizmo") || udid == field(pr, "companion") {
            let act = pr.get("active").is_some_and(Py::truthy);
            if best.is_none_or(|b| act && !b.get("active").is_some_and(Py::truthy)) {
                best = Some(pr);
            }
        }
    }
    let (mut peer, mut active, mut role) = (String::new(), 0, "");
    if let Some(pr) = best {
        role = if field(pr, "companion") == udid { "phone" } else { "watch" };
        peer = (if role == "phone" { field(pr, "gizmo") } else { field(pr, "companion") }).to_string();
        active = pr.get("active").is_some_and(Py::truthy) as u8;
    }
    format!("PAIR_PEER={peer} PAIR_ACTIVE={active} PAIR_ROLE={role} PAIR_SOCKDIR={}", sock_dir().display())
}

/// The devices whose pairing changed while they run, of those with these UDIDs (all devices when empty)
pub fn pending_devices(udids: &[&str]) -> Vec<Instance> {
    let pairs = list();
    let all = instance::list();
    let want: Vec<&Instance> = all.iter().filter(|i| udids.is_empty() || udids.contains(&i.udid.as_str())).collect();
    let owned: Vec<Instance> = want.iter().map(|i| (*i).clone()).collect();
    let sts = instance::Monitor::default().poll(&owned);
    owned
        .into_iter()
        .filter(|i| {
            let on = sts.iter().find(|s| s.id == i.id).is_some_and(|s| s.phase != instance::Phase::Off);
            pending(&pairs, i, on)
        })
        .collect()
}

/// Restarts the running devices (of those UDIDs) whose pairing changed since their boot, one after the other: the
/// change then applies (pairsimhost and the device's NanoRegistry / IDS pairing are set at boot). Their names.
pub fn apply(udids: &[&str]) -> Result<Vec<String>> {
    let mut done = vec![];
    for i in pending_devices(udids) {
        crate::sim::restart(&i.dir).with_context(|| format!("restarting {}", i.name))?;
        done.push(i.name);
    }
    Ok(done)
}

/// The device started and stopped with this one (its phone's active pair, set to go together), if any
pub fn together_partner(inst: &Instance) -> Option<Instance> {
    let pairs = list();
    let p = active_pair(&pairs, &inst.udid).filter(|p| p.together)?;
    let peer = p.peer_of(&inst.udid)?.to_string();
    instance::list().into_iter().find(|i| i.udid == peer && i.id != inst.id)
}


/// A watch (or iPhone) is one that can pair
pub fn can_pair(inst: &Instance) -> bool {
    inst.platform == "watchos" || (inst.platform == "ios" && inst.model_id.starts_with("iPhone"))
}


/// iPhones (any can take another pair), pool templates left out
pub fn phones(all: &[Instance]) -> Vec<&Instance> {
    all.iter().filter(|i| i.platform == "ios" && i.model_id.starts_with("iPhone") && !i.udid.is_empty() && !crate::pool::is_template(&i.id)).collect()
}

/// The watchOS runtime that goes with an iPhone's iOS (the same version, as Xcode's: iOS 27.2 with watchOS 27.2), else
/// the newest installed
pub fn watch_runtime_for(phone: &Instance) -> Result<PathBuf> {
    let ver = phone.ios.rsplit(' ').next().unwrap_or("").to_string();
    let rts: Vec<(String, PathBuf)> = crate::sim::runtimes().into_iter().filter(|r| r.0.starts_with("watchOS ")).collect();
    rts.iter()
        .find(|r| r.0.starts_with(&format!("watchOS {ver} ")) || r.0 == format!("watchOS {ver}"))
        .or(rts.last())
        .map(|r| r.1.clone())
        .context("no watchOS runtime is installed (x86sim runtime fetch watchos)")
}

/// The watch model for a new watch on a runtime: the newest model it takes, the larger case
pub fn watch_model_for(runtime_root: &Path) -> Result<String> {
    let models: Vec<(String, String)> = crate::sim::models().into_iter().filter(|m| crate::sim::model_platform(&m.1) == "watchos" && crate::sim::runtime_allows(runtime_root, &m.1)).collect();
    Ok(pick_watch_model(&models.iter().map(|m| m.0.as_str()).collect::<Vec<_>>()).context("the watchOS runtime takes no watch model")?.to_string())
}

/// Of watch model names newest first: the newest Series, its larger case ("Apple Watch Series 12 (46mm)" over its 42mm)
fn pick_watch_model<'a>(names: &[&'a str]) -> Option<&'a str> {
    let first = names.iter().find(|n| n.contains("Series")).or(names.first())?;
    let family = first.split(" (").next().unwrap_or(first);
    let mm = |n: &str| n.rsplit('(').next().and_then(|t| t.trim_end_matches(')').trim_end_matches("mm").parse::<u32>().ok()).unwrap_or(0);
    names.iter().filter(|n| n.split(" (").next() == Some(family)).max_by_key(|n| mm(n)).copied()
}

/// A name for a new watch of a phone: "<phone>-watch" (then -watch-2, ...), free among the devices
pub fn new_watch_name(phone: &Instance, all: &[Instance]) -> String {
    let base: String = phone.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    let base = format!("{}-watch", base.trim_matches('-'));
    let taken = |n: &str| all.iter().any(|i| i.name.eq_ignore_ascii_case(n) || i.id == format!("device-a64-{n}"));
    if !taken(&base) {
        return base;
    }
    (2..).map(|k| format!("{base}-{k}")).find(|n| !taken(n)).unwrap_or(base)
}

/// Makes a new watch to go with an iPhone (matching runtime, newest model) and pairs them: the watch and the pair UUID
pub fn create_watch_for(phone: &Instance, name: Option<&str>) -> Result<(Instance, String)> {
    anyhow::ensure!(phone.platform == "ios" && phone.model_id.starts_with("iPhone"), "{} is not an iPhone", phone.name);
    let rt = watch_runtime_for(phone)?;
    let model = watch_model_for(&rt)?;
    let all = instance::list();
    let name = name.map(str::to_string).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| new_watch_name(phone, &all));
    let dir = crate::sim::create_device(&model, &name, &rt)?;
    let w = instance::load(&dir);
    let id = pair(&w, phone)?;
    Ok((w, id))
}

/// One device of a pair, as tools show it
#[derive(Debug, Clone, Serialize)]
pub struct Side {
    pub udid: String,
    /// its folder (device-a64-NAME), None when the device is gone
    pub id: Option<String>,
    pub name: String,
}

/// A pair as `x86sim list pairs --json` and MCP sim_pairs show it, plus the devices a restart is pending on
#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub pair: String,
    pub active: bool,
    pub together: bool,
    pub connected: bool,
    pub watch: Side,
    pub phone: Side,
    /// running devices of the pair whose pairing changed since they booted (it applies at their restart)
    pub restart_pending: Vec<String>,
}

pub fn info() -> Vec<Info> {
    let pairs = list();
    let all = instance::list();
    let sts = instance::Monitor::default().poll(&all);
    let side = |u: &str| {
        let i = all.iter().find(|i| i.udid == u);
        Side { udid: u.into(), id: i.map(|i| i.id.clone()), name: i.map(|i| i.name.clone()).unwrap_or_else(|| "(deleted)".into()) }
    };
    let on = |i: &Instance| sts.iter().find(|s| s.id == i.id).is_some_and(|s| s.phase != instance::Phase::Off);
    pairs
        .iter()
        .map(|p| Info {
            pair: p.id.clone(),
            active: p.active,
            together: p.together,
            connected: connected(p),
            watch: side(&p.watch),
            phone: side(&p.phone),
            restart_pending: all.iter().filter(|i| (i.udid == p.watch || i.udid == p.phone) && pending(&pairs, i, on(i))).map(|i| i.name.clone()).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORE: &str = r#"{"pairs": {
        "B-PAIR": {"companion": "PHONE", "gizmo": "W2", "active": true},
        "A-PAIR": {"companion": "PHONE", "gizmo": "W1", "active": false, "together": false},
        "C-PAIR": {"companion": "P2", "gizmo": "W3", "active": false}}}"#;

    #[test]
    fn reads_pairs_py_store() {
        let p = parse(STORE);
        assert_eq!(p.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["A-PAIR", "B-PAIR", "C-PAIR"]);
        assert!(!p[0].together && p[1].together, "together defaults to on");
        assert_eq!(p[1].peer_of("PHONE"), Some("W2"));
        assert_eq!(p[1].peer_of("W2"), Some("PHONE"));
        assert_eq!(p[1].peer_of("W1"), None);
        assert!(parse("").is_empty() && parse("{}").is_empty());
    }

    #[test]
    fn boot_pairing_as_pairs_py() {
        let p = parse(STORE);
        // a phone with several pairs boots with its active one; a watch with its own (inactive or not)
        assert_eq!(boot_pair(&p, "PHONE").map(|p| p.id.as_str()), Some("B-PAIR"));
        assert_eq!(expected_boot(&p, "PHONE"), "W2 1");
        assert_eq!(expected_boot(&p, "W1"), "PHONE 0");
        assert_eq!(expected_boot(&p, "W3"), "P2 0");
        assert_eq!(expected_boot(&p, "NONE"), " 0");
        // shown / started together: the active pair only
        assert_eq!(active_pair(&p, "W1"), None);
        assert_eq!(active_pair(&p, "W2").map(|p| p.id.as_str()), Some("B-PAIR"));
        assert_eq!(active_pair(&p, "P2"), None);
        assert_eq!(active_pair(&p, ""), None);
    }

    #[test]
    fn pending_compares_the_boot_file() {
        let d = std::env::temp_dir().join(format!("x86sim-pairs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut inst = instance::load(&d);
        inst.platform = "ios".into();
        inst.udid = "PHONE".into();
        let p = parse(STORE);
        // no pair-boot: booted with no pairing
        assert!(pending(&p, &inst, true));
        std::fs::write(d.join("pair-boot"), "W2 1\n").unwrap();
        assert!(!pending(&p, &inst, true));
        assert!(!pending(&p, &inst, false), "an off device has nothing pending");
        std::fs::write(d.join("pair-boot"), "W1 0\n").unwrap();
        assert!(pending(&p, &inst, true));
        inst.udid = "LONE".into();
        std::fs::write(d.join("pair-boot"), " 0\n").unwrap();
        assert!(!pending(&p, &inst, true));
        inst.platform = "tvos".into();
        std::fs::write(d.join("pair-boot"), "X 1\n").unwrap();
        assert!(!pending(&p, &inst, true), "a TV never pairs");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn watch_model_is_the_newest_series_larger_case() {
        let l = ["Apple Watch Series 12 (42mm)", "Apple Watch Series 12 (46mm)", "Apple Watch Ultra 3 (49mm)", "Apple Watch Series 11 (46mm)"];
        assert_eq!(pick_watch_model(&l), Some("Apple Watch Series 12 (46mm)"));
        assert_eq!(pick_watch_model(&["Apple Watch Ultra 3 (49mm)"]), Some("Apple Watch Ultra 3 (49mm)"));
        assert_eq!(pick_watch_model(&[]), None);
    }

    #[test]
    fn watch_names() {
        let d = std::env::temp_dir();
        let mut a = instance::load(&d);
        a.name = "My Phone".into();
        let mut b = a.clone();
        b.name = "my-phone-watch".into();
        assert_eq!(new_watch_name(&a, &[]), "my-phone-watch");
        assert_eq!(new_watch_name(&a, &[b]), "my-phone-watch-2");
    }
}
