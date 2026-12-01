//! Devices: search, device type (with counts) and sort over every device, then the groups: each pool (pools.rs),
//! Standalone (running, in no pool) and Offline (off, in no pool), one row per device with its state, values and
//! actions (Start / Stop, Open, and the owner's menu: restart, own window, rename, clone, erase, remove). An .app /
//! .ipa / .xcarchive dropped on a running device's row installs it. A link viewer (no pools) sees Running and Offline.
use crate::api::{self, Phone};
use crate::fmt;
use crate::pages::dialogs;
use crate::pages::pools::Group;
use crate::ui::*;
use crate::{go, hub};
use dioxus::prelude::*;
use serde_json::json;

const KINDS: [(&str, &str); 6] = [("all", "All"), ("iphone", "iPhone"), ("ipad", "iPad"), ("tv", "TV"), ("watch", "Watch"), ("vision", "Vision")];
const SORTS: [(&str, &str); 7] = [("name", "Name"), ("kind", "Device type"), ("newest", "Newest first"), ("oldest", "Oldest first"), ("memory", "Memory"), ("cpu", "CPU"), ("uptime", "Recently started")];

fn kind_rank(k: &str) -> usize {
    ["iphone", "ipad", "tv", "watch", "vision"].iter().position(|x| *x == k).unwrap_or(9)
}

fn by_name(a: &Phone, b: &Phone) -> std::cmp::Ordering {
    a.name.to_lowercase().cmp(&b.name.to_lowercase())
}

fn sorter(s: &str) -> fn(&Phone, &Phone) -> std::cmp::Ordering {
    match s {
        "kind" => |a, b| kind_rank(a.kind()).cmp(&kind_rank(b.kind())).then(by_name(a, b)),
        "newest" => |a, b| b.created.cmp(&a.created).then(by_name(a, b)),
        "oldest" => |a, b| a.created.cmp(&b.created).then(by_name(a, b)),
        "memory" => |a, b| b.memory_mb.unwrap_or(0.0).total_cmp(&a.memory_mb.unwrap_or(0.0)).then(by_name(a, b)),
        "cpu" => |a, b| b.cpu_pct.unwrap_or(0.0).total_cmp(&a.cpu_pct.unwrap_or(0.0)).then(by_name(a, b)),
        "uptime" => |a, b| a.uptime_s.unwrap_or(f64::MAX).total_cmp(&b.uptime_s.unwrap_or(f64::MAX)).then(by_name(a, b)),
        _ => by_name,
    }
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Pref {
    q: String,
    kind: String,
    sort: String,
}

impl Default for Pref {
    fn default() -> Pref {
        Pref { q: String::new(), kind: "all".into(), sort: "name".into() }
    }
}

fn load_pref() -> Pref {
    api::window().local_storage().ok().flatten().and_then(|s| s.get_item("x86sim.dash").ok().flatten()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub async fn power(p: Phone, what: &'static str) {
    match api::post(&api::phone_path(&p.id, what), json!({})).await {
        Ok(_) => toast(format!("{} {}", match what { "start" => "Starting", "stop" => "Stopping", _ => "Restarting" }, p.name)),
        Err(e) => toast_err(e),
    }
    hub().reload();
}

#[component]
pub fn Devices() -> Element {
    let h = hub();
    let owner = h.owner();
    let mut pref = use_signal(load_pref);
    let mut set = move |f: &dyn Fn(&mut Pref)| {
        let mut p = pref.write();
        f(&mut p);
        if let Some(s) = api::window().local_storage().ok().flatten() {
            let _ = s.set_item("x86sim.dash", &serde_json::to_string(&*p).unwrap_or_default());
        }
    };
    let pools = crate::pages::pools::use_pools();
    let pool_list = if owner { pools.get().unwrap_or_default() } else { vec![] };
    let pooled = crate::pages::pools::pooled(&pool_list);
    let phones = h.phones.read().clone();
    let pr = pref();
    // search first: the type counts are of what it leaves, across every group
    let q = pr.q.trim().to_lowercase();
    let found: Vec<Phone> = phones.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.model.to_lowercase().contains(&q)).cloned().collect();
    let count = |k: &str| if k == "all" { found.len() } else { found.iter().filter(|p| p.kind() == k).count() };
    let kind = if pr.kind != "all" && count(&pr.kind) == 0 { "all".to_string() } else { pr.kind.clone() };
    let mut shown: Vec<Phone> = found.iter().filter(|p| kind == "all" || p.kind() == kind).cloned().collect();
    shown.sort_by(sorter(&pr.sort));
    let filtering = !q.is_empty() || kind != "all";
    let visible: std::collections::HashSet<String> = shown.iter().map(|p| p.id.clone()).collect();
    let order: Vec<String> = shown.iter().map(|p| p.id.clone()).collect();
    let pool_rows = pool_list.iter().filter(|s| s["members"].as_array().into_iter().flatten().any(|m| [m["id"].as_str(), m["watch"]["id"].as_str()].into_iter().flatten().any(|id| visible.contains(id)))).count();
    let shown_pools = if filtering { pool_rows } else { pool_list.len() };
    let on: Vec<Phone> = shown.iter().filter(|p| p.state != "off" && !pooled.contains(&p.id)).cloned().collect();
    let off: Vec<Phone> = shown.iter().filter(|p| p.state == "off" && !pooled.contains(&p.id)).cloned().collect();
    let running: Vec<&Phone> = phones.iter().filter(|p| p.state == "running").collect();
    let sub = if phones.is_empty() { String::new() } else { format!("{} · {} running{}", phones.len(), running.len(), if running.is_empty() { String::new() } else { format!(" · {}", fmt::mem(running.iter().map(|p| p.memory_mb.unwrap_or(0.0)).sum())) }) };
    let kinds: Vec<(String, String, String)> = KINDS.iter().filter(|(k, _)| *k == "all" || count(k) > 0).map(|(k, t)| (k.to_string(), format!("{t} {}", count(k)), String::new())).collect();
    let nothing = !phones.is_empty() && on.is_empty() && off.is_empty() && shown_pools == 0;
    rsx! {
        Page { wide: true,
            PageHeader { title: "Devices", sub,
                if h.control() { crate::pages::limits::LimitsBadge {} }
                if owner {
                    Tip { text: "Add an iPhone, iPad, Apple TV, Apple Watch or Vision Pro", side: "bottom",
                        button { class: "btn", onclick: move |_| dialogs::open("add", None), Icon { name: "plus" } "Add device" }
                    }
                }
            }
            if !phones.is_empty() || !pool_list.is_empty() {
                div { class: "mb-5 flex flex-wrap items-center gap-2",
                    div { class: "relative w-full sm:w-64",
                        Icon { name: "search", class: "pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-zinc-500 dark:text-zinc-400" }
                        input { class: "input sm ps-8", r#type: "search", placeholder: "Search name or model", "aria-label": "Search devices", value: "{pr.q}", oninput: move |e| set(&|p| p.q = e.value()) }
                    }
                    Seg { items: kinds, value: kind.clone(), label: "Device type", onchange: move |k: String| set(&|p| p.kind = k.clone()) }
                    div { class: "grow" }
                    Pick { items: SORTS.iter().map(|(v, l)| PickItem::new(*v, *l)).collect(), value: pr.sort.clone(), label: "Sort", onchange: move |s: String| set(&|p| p.sort = s.clone()) }
                }
            }
            if phones.is_empty() { Empty { text: "No devices" } }
            if nothing {
                div { class: "flex flex-col items-center gap-2 py-16 text-sm text-zinc-500 dark:text-zinc-400", "data-empty": "1",
                    Icon { name: "search", class: "size-6" }
                    "No matches"
                }
            }
            div { "data-groups": "1",
                if owner {
                    crate::pages::pools::PoolGroups { list: pool_list.clone(), visible: visible.clone(), filtering, order: order.clone(), acted: move |_| pools.reload() }
                }
                if !on.is_empty() {
                    Group { title: if owner { "Standalone" } else { "Running" },
                        actions: rsx! { span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{on.len()}" } },
                        for p in on { DeviceRow { key: "{p.id}", p: p.clone() } }
                    }
                }
                if !off.is_empty() {
                    Group { title: "Offline",
                        actions: rsx! { span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{off.len()}" } },
                        for p in off { DeviceRow { key: "{p.id}", p: p.clone() } }
                    }
                }
            }
        }
    }
}

/// A device in no pool: state, name, model · OS, values (memory, CPU, GPU) while it runs, badges, and its actions.
/// An app file dropped on it installs it (owner).
#[component]
fn DeviceRow(p: Phone) -> Element {
    let h = hub();
    let owner = h.owner();
    let mut over = use_signal(|| false);
    let id = p.id.clone();
    let running = p.state == "running";
    let mem = p.memory_mb.unwrap_or(0.0);
    let ring = if over() { "ring-2 ring-inset ring-blue-600 dark:ring-blue-500" } else { "" };
    let pd = p.clone();
    rsx! {
        div { class: "flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm {ring}", "data-device": "{p.id}",
            ondragover: move |e| if owner { e.prevent_default(); over.set(true) },
            ondragleave: move |_| over.set(false),
            ondrop: move |e| if owner { e.prevent_default(); over.set(false); drop_install(pd.clone(), e) },
            Dot { state: p.state.clone() }
            Tip { text: p.name.clone(), class: "min-w-0 flex-1 truncate", a { class: "font-medium", href: "#/phone/{api::enc(&id)}", "{p.name}" } }
            Badges { p: p.clone() }
            span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{p.model} · {p.os}" }
            if mem > 0.0 { span { class: "text-xs text-zinc-500 dark:text-zinc-400 tabular-nums", "{fmt::mem(mem)}" } }
            if running { span { class: "text-xs text-zinc-500 dark:text-zinc-400 tabular-nums", "{p.cpu_pct.unwrap_or(0.0).round()}% CPU" } }
            if running { if let Some(g) = p.gpu.clone() { Tip { text: g.name.clone(), class: "text-xs text-zinc-500 dark:text-zinc-400", "{g.short}" } } }
            DeviceState { state: p.state.clone() }
            Actions { p: p.clone() }
        }
    }
}

#[component]
fn Badges(p: Phone) -> Element {
    let fetch = p.fetch.clone().map(|f| match (f.phase.as_str(), f.pct) {
        ("downloading", Some(x)) => format!("Downloading · {}%", x.round()),
        ("decrypting", _) => "Decrypting…".into(),
        ("unpacking", _) => "Unpacking…".into(),
        _ => "Downloading…".into(),
    });
    rsx! {
        if let Some(pr) = &p.pair {
            Badge { tone: "outline", tip: format!("Paired with {}{}", pr.peer_name, if p.pair_pending { " · restart pending" } else { "" }), "⇄ {pr.peer_name}" }
        } else if !p.pairs.is_empty() {
            Badge { tone: "outline", tip: "Paired, not active", "⇄ Inactive" }
        }
        if p.needs_restart { Badge { tone: "warning", tip: "Settings changed: restart to apply", "Restart to apply" } }
        if let Some(f) = fetch { Badge { tone: "info", "{f}" } } else if !p.installed { Badge { tone: "warning", tip: "Its version is not on this computer", "Not installed" } }
    }
}

#[component]
fn Actions(p: Phone) -> Element {
    let h = hub();
    let control = h.control();
    let menu = format!("m-{}", p.id);
    let (p1, p2, p3, p4, p5, p6, p7, p8) = (p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p.clone());
    let off = p.state == "off";
    rsx! {
        div { class: "flex items-center gap-1", onclick: move |e| e.stop_propagation(),
            if p.live() {
                Tip { text: "Open its screen", a { class: "btn outline xs", href: "#/phone/{api::enc(&p.id)}", "Open" } }
            }
            if control && off && p.installed {
                Tip { text: "Start this device", button { class: "btn outline xs", onclick: move |_| { spawn(power(p1.clone(), "start")); }, Icon { name: "play" } "Start" } }
            }
            if control && p.live() {
                Tip { text: "Shut this device down; its apps and data are kept", button { class: "btn outline xs", disabled: p.state == "stopping", onclick: move |_| { spawn(power(p2.clone(), "stop")); }, Icon { name: "square" } "Stop" } }
            }
            if h.owner() {
                button { class: "btn ghost icon-xs", "aria-label": "More", popovertarget: "{menu}",
                    onclick: { let m = menu.clone(); move |e: MouseEvent| { let c = e.client_coordinates(); place_menu(&m, c.x, c.y); } },
                    Icon { name: "ellipsis" }
                }
                div { id: "{menu}", class: "menu", popover: "auto",
                    button { onclick: { let m = menu.clone(); move |_| { hide_menu(&m); go(&format!("#/phone/{}", api::enc(&p3.id))); } }, "Open" }
                    if p.state == "running" { button { onclick: { let m = menu.clone(); move |_| { hide_menu(&m); spawn(power(p4.clone(), "restart")); } }, "Restart" } }
                    button { onclick: { let m = menu.clone(); let id = p.id.clone(); move |_| { hide_menu(&m); let _ = api::window().open_with_url_and_target_and_features(&format!("#/phone/{}", api::enc(&id)), &format!("x86sim-{id}"), "popup,width=520,height=980"); } }, "Open in own window" }
                    hr {}
                    button { onclick: { let m = menu.clone(); move |_| { hide_menu(&m); dialogs::open("rename", Some(p5.clone())); } }, "Rename…" }
                    button { disabled: !off, onclick: { let m = menu.clone(); move |_| { hide_menu(&m); dialogs::open("clone", Some(p6.clone())); } }, "Clone…" }
                    button { disabled: !off, onclick: { let m = menu.clone(); move |_| { hide_menu(&m); dialogs::open("erase", Some(p8.clone())); } }, "Erase…" }
                    button { class: "danger", disabled: !off || p.default, onclick: { let m = menu.clone(); move |_| { hide_menu(&m); dialogs::open("remove", Some(p7.clone())); } }, "Remove…" }
                }
            }
        }
    }
}

/// Dropping an app file on a running device installs it (owner only)
fn drop_install(p: Phone, e: DragEvent) {
    // the browser's File behind the drop
    let Some(wf) = e.as_web_event_file(0) else { return };
    let name = wf.name();
    if p.state != "running" {
        return toast_kind(format!("Start {} first", p.name), "warning");
    }
    let lower = name.to_lowercase();
    if ![".ipa", ".zip", ".app", ".xcarchive"].iter().any(|x| lower.ends_with(x)) {
        return toast_kind(format!("{name} is not an .app, .ipa or .xcarchive"), "warning");
    }
    toast(format!("Installing {name} on {}…", p.name));
    spawn(async move {
        match api::upload(&api::phone_path(&p.id, "install"), wf, |_| {}).await {
            Ok(r) => toast_kind(r["message"].as_str().unwrap_or("Installed").to_string(), "success"),
            Err(e) => toast_err(e),
        }
    });
}

trait DragFile {
    fn as_web_event_file(&self, i: u32) -> Option<web_sys::File>;
}
impl DragFile for DragEvent {
    fn as_web_event_file(&self, i: u32) -> Option<web_sys::File> {
        use dioxus::web::WebEventExt;
        let de: web_sys::DragEvent = self.as_web_event();
        de.data_transfer()?.files()?.get(i)
    }
}
