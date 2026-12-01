//! Devices: every device as a card (its live screen, state, memory, CPU, GPU) or a row; search, device type, sort,
//! grid / list. The owner adds devices and has a menu per device (open, restart, own window, rename, clone, remove)
//! and a keyboard cursor (arrows or hjkl, Enter, s, r, F2, Delete). An .app / .ipa / .xcarchive dropped on a running
//! device installs it. The pools (x86sim pool) below, when there is one.
use crate::api::{self, Phone};
use crate::fmt;
use crate::pages::dialogs;
use crate::ui::*;
use crate::{go, hub};
use dioxus::prelude::*;
use serde_json::json;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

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
struct Pref {
    q: String,
    kind: String,
    sort: String,
    view: String,
}

fn load_pref() -> Pref {
    let d = Pref { q: String::new(), kind: "all".into(), sort: "name".into(), view: "grid".into() };
    api::window().local_storage().ok().flatten().and_then(|s| s.get_item("x86sim.dash").ok().flatten()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(d)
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
    let control = h.control();
    let owner = h.owner();
    let mut pref = use_signal(load_pref);
    let cursor = use_signal(|| None::<String>);
    let mut set = move |f: &dyn Fn(&mut Pref)| {
        let mut p = pref.write();
        f(&mut p);
        if let Some(s) = api::window().local_storage().ok().flatten() {
            let _ = s.set_item("x86sim.dash", &serde_json::to_string(&*p).unwrap_or_default());
        }
    };
    let phones = h.phones.read().clone();
    let settings = h.hub.read().as_ref().map(|s| s.hub.clone());
    let thumbs = settings.as_ref().is_none_or(|s| s.thumbnails);
    let card_w = settings.as_ref().map(|s| s.card_w).filter(|w| *w > 0.0).unwrap_or(250.0);
    let pr = pref();
    let count = |k: &str| if k == "all" { phones.len() } else { phones.iter().filter(|p| p.kind() == k).count() };
    let kind = if pr.kind != "all" && count(&pr.kind) == 0 { "all".to_string() } else { pr.kind.clone() };
    let q = pr.q.trim().to_lowercase();
    let shown: Vec<Phone> = phones.iter().filter(|p| (kind == "all" || p.kind() == kind) && (q.is_empty() || p.name.to_lowercase().contains(&q) || p.model.to_lowercase().contains(&q))).cloned().collect();
    let mut on: Vec<Phone> = shown.iter().filter(|p| p.state != "off").cloned().collect();
    on.sort_by(sorter(&pr.sort));
    let mut off: Vec<Phone> = shown.iter().filter(|p| p.state == "off").cloned().collect();
    off.sort_by(if ["kind", "newest", "oldest"].contains(&pr.sort.as_str()) { sorter(&pr.sort) } else { by_name });
    let order: Vec<Phone> = on.iter().chain(off.iter()).cloned().collect();
    let running: Vec<&Phone> = phones.iter().filter(|p| p.state == "running").collect();
    let sub = if phones.is_empty() { String::new() } else { format!("{} · {} running{}", phones.len(), running.len(), if running.is_empty() { String::new() } else { format!(" · {}", fmt::mem(running.iter().map(|p| p.memory_mb.unwrap_or(0.0)).sum())) }) };

    // the keyboard cursor
    let order_sig = use_signal(Vec::<Phone>::new);
    let mut o2 = order_sig;
    if *o2.peek() != order {
        o2.set(order.clone());
    }
    let view = pr.view.clone();
    let listener = use_hook(move || {
        if !control {
            return None;
        }
        let cb = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |e: web_sys::KeyboardEvent| {
            let mut cursor = cursor;
            if e.ctrl_key() || e.meta_key() || e.alt_key() {
                return;
            }
            if let Some(t) = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                if matches!(t.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT") || t.closest("dialog,[popover]").ok().flatten().is_some() {
                    return;
                }
            }
            if hub().route.peek().first().is_some() {
                return;
            }
            let order = order_sig.peek().clone();
            let i = cursor.peek().as_ref().and_then(|c| order.iter().position(|p| &p.id == c));
            let grid = api::window().document().and_then(|d| d.query_selector("[data-devgrid]").ok().flatten()).map(|g| g.client_width() as f64);
            let cols = match grid { Some(w) => ((w / (card_w + 16.0)).floor() as i64).max(1), None => 1 };
            let mut mv = |d: i64| {
                e.prevent_default();
                let n = (i.map(|i| i as i64 + d).unwrap_or(0)).clamp(0, order.len() as i64 - 1);
                if let Some(p) = order.get(n as usize) {
                    cursor.set(Some(p.id.clone()));
                }
            };
            let cur = i.and_then(|i| order.get(i).cloned());
            match e.key().as_str() {
                "ArrowRight" | "l" => mv(1),
                "ArrowLeft" | "h" => mv(-1),
                "ArrowDown" | "j" => mv(cols),
                "ArrowUp" | "k" => mv(-cols),
                "Escape" => cursor.set(None),
                "Enter" => if let Some(p) = cur { e.prevent_default(); go(&format!("#/phone/{}", api::enc(&p.id))); },
                "s" => if let Some(p) = cur { e.prevent_default(); dioxus::dioxus_core::spawn_forever(power(p.clone(), if p.state == "off" { "start" } else { "stop" })); },
                "r" => if let Some(p) = cur.filter(|p| p.state == "running") { e.prevent_default(); dioxus::dioxus_core::spawn_forever(power(p, "restart")); },
                "F2" => if let Some(p) = cur.filter(|_| owner) { e.prevent_default(); dialogs::open("rename", Some(p)); },
                "Delete" => if let Some(p) = cur.filter(|p| owner && p.state == "off" && !p.default) { e.prevent_default(); dialogs::open("remove", Some(p)); },
                _ => {}
            }
        });
        let _ = api::window().add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
        Some(std::rc::Rc::new(cb))
    });
    // the listener goes with the page (its signals do)
    use_drop(move || {
        if let Some(cb) = &listener {
            let _ = api::window().remove_event_listener_with_callback("keydown", cb.as_ref().as_ref().unchecked_ref());
        }
    });
    let _ = view;
    let has_pools = h.hub.read().as_ref().is_some_and(|s| s.pools);
    let kinds: Vec<(String, String, String)> = KINDS.iter().filter(|(k, _)| *k == "all" || count(k) > 0).map(|(k, t)| (k.to_string(), format!("{t} {}", count(k)), String::new())).collect();
    let grid_style = format!("repeat(auto-fill, minmax({card_w}px, 1fr))");
    rsx! {
        Page { wide: true,
            PageHeader { title: "Devices", sub,
                if h.control() { crate::pages::limits::LimitsBadge {} }
                if owner {
                    Tip { text: "Add an iPhone, iPad, Apple TV, Apple Watch or Vision Pro (n)", side: "bottom",
                        button { class: "btn", onclick: move |_| dialogs::open("add", None), Icon { name: "plus" } "Add device" }
                    }
                }
            }
            div { class: "mb-5 flex flex-wrap items-center gap-2",
                div { class: "relative w-full sm:w-64",
                    Icon { name: "search", class: "pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-zinc-500 dark:text-zinc-400" }
                    input { class: "input sm ps-8", placeholder: "Search name or model", "aria-label": "Search devices", value: "{pr.q}", oninput: move |e| set(&|p| p.q = e.value()) }
                }
                Seg { items: kinds, value: kind.clone(), label: "Device type", onchange: move |k: String| set(&|p| p.kind = k.clone()) }
                div { class: "grow" }
                Pick { items: SORTS.iter().map(|(v, l)| PickItem::new(*v, *l)).collect(), value: pr.sort.clone(), label: "Sort", onchange: move |s: String| set(&|p| p.sort = s.clone()) }
                Seg { items: vec![("grid".into(), "Grid".into(), "Cards".into()), ("list".into(), "List".into(), "Rows".into())], value: pr.view.clone(), label: "View", onchange: move |v: String| set(&|p| p.view = v.clone()) }
            }
            if shown.is_empty() { div { class: "py-16 text-center text-sm text-zinc-500 dark:text-zinc-400", if phones.is_empty() { "No devices" } else { "Nothing matches" } } }
            for (title, list) in [("Running", on), ("Off", off)] {
                if !list.is_empty() {
                    section { key: "{title}", class: "mb-6",
                        h2 { class: "mb-2 flex items-center gap-2 text-sm font-medium text-zinc-500 dark:text-zinc-400", "{title}" span { class: "text-xs", "{list.len()}" } }
                        if pr.view == "list" {
                            div { class: "card divide-y",
                                for p in list { ListRow { key: "{p.id}", p: p.clone(), thumbs, cursor: cursor() == Some(p.id.clone()) } }
                            }
                        } else {
                            div { "data-devgrid": "1", class: "grid gap-4", grid_template_columns: "{grid_style}",
                                for p in list { Card { key: "{p.id}", p: p.clone(), thumbs, cursor: cursor() == Some(p.id.clone()) } }
                            }
                        }
                    }
                }
            }
            if owner && has_pools { crate::pages::pools::Pools {} }
        }
    }
}

/// A device's live screen as a small picture, renewed each poll while it runs (the next picture loads before it shows)
#[component]
fn Thumb(p: Phone, width: u32, thumbs: bool) -> Element {
    let mut src = use_signal(|| None::<String>);
    let mut n = use_signal(|| 0u64);
    let live = p.live();
    let id = p.id.clone();
    let state = p.state.clone();
    // a new picture whenever the device list was read again (every 2 s), loaded before it replaces the old one
    let phones = hub().phones;
    use_effect(move || {
        let _ = phones.read();
        if !(live && thumbs) {
            return;
        }
        let k = *n.peek() + 1;
        n.set(k);
        let url = api::with_token(&format!("{}?w={width}&n={k}", api::phone_path(&id, "thumb.jpg")));
        if let Ok(im) = web_sys::HtmlImageElement::new() {
            let u = url.clone();
            let cb = Closure::once_into_js(move || src.set(Some(u)));
            im.set_onload(Some(cb.unchecked_ref()));
            im.set_src(&url);
        }
    });
    let (sw, sh) = (p.screen.first().copied().unwrap_or(9.0), p.screen.get(1).copied().unwrap_or(19.5));
    let ar = if sw > 0.0 && sh > 0.0 { sw / sh } else { 9.0 / 19.5 };
    let side = if p.platform == "tvos" || p.platform == "xros" { sw.max(sh) } else { sw.min(sh) };
    let rr = p.corner.map(|c| c * side / sw).unwrap_or(0.1);
    let radius = format!("{:.2}% / {:.2}%", rr * 100.0, rr * 100.0 * ar);
    let label = if live { fmt::state_label(&state) } else if p.installed { "Off".into() } else { "No runtime".into() };
    rsx! {
        div { class: "relative grid h-full max-h-full place-items-center overflow-hidden bg-black text-xs text-zinc-400 shadow-[0_0_0_3px_var(--color-zinc-900)] dark:shadow-[0_0_0_3px_black]",
            aspect_ratio: "{ar}", border_radius: "{radius}",
            if live && thumbs && src().is_some() {
                img { src: "{src().unwrap_or_default()}", alt: "", class: "absolute inset-0 size-full object-cover", draggable: "false" }
            } else {
                span { "{label}" }
            }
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
    let (p1, p2, p3, p4, p5, p6, p7) = (p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p.clone());
    let off = p.state == "off";
    rsx! {
        div { class: "flex items-center gap-1", onclick: move |e| e.stop_propagation(),
            if control && off && p.installed {
                Tip { text: "Start this device (s)", button { class: "btn outline xs", onclick: move |_| { spawn(power(p1.clone(), "start")); }, "Start" } }
            }
            if control && p.live() {
                Tip { text: "Shut this device down. Its apps and data are kept. (s)", button { class: "btn outline xs", onclick: move |_| { spawn(power(p2.clone(), "stop")); }, "Stop" } }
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

#[component]
fn Card(p: Phone, thumbs: bool, cursor: bool) -> Element {
    let h = hub();
    let mut over = use_signal(|| false);
    let id = p.id.clone();
    let open = move |_| go(&format!("#/phone/{}", api::enc(&id)));
    let ring = if cursor { "ring-2 ring-zinc-400 dark:ring-zinc-500" } else if over() { "ring-2 ring-blue-600 dark:ring-blue-500" } else { "" };
    let stats = if p.state == "running" && p.memory_mb.unwrap_or(0.0) > 0.0 {
        format!("{} · {}% CPU{}", fmt::mem(p.memory_mb.unwrap_or(0.0)), p.cpu_pct.unwrap_or(0.0).round(), p.gpu.as_ref().map(|g| format!(" · {}", g.short)).unwrap_or_default())
    } else {
        String::new()
    };
    let gpu_tip = p.gpu.as_ref().map(|g| g.name.clone()).unwrap_or_default();
    let owner = h.owner();
    let pd = p.clone();
    rsx! {
        div { class: "group flex cursor-pointer flex-col overflow-hidden rounded-xl border bg-white dark:bg-zinc-900 transition-shadow hover:shadow-md {ring}",
            onclick: open,
            ondragover: move |e| if owner { e.prevent_default(); over.set(true) },
            ondragleave: move |_| over.set(false),
            ondrop: move |e| if owner { e.prevent_default(); over.set(false); drop_install(pd.clone(), e) },
            div { class: "flex h-64 items-center justify-center bg-zinc-100 dark:bg-zinc-900 p-4", Thumb { p: p.clone(), width: 320, thumbs } }
            div { class: "flex flex-col gap-1 border-t p-3",
                div { class: "flex min-h-7 items-center gap-2",
                    Dot { state: p.state.clone() }
                    a { href: "#/phone/{api::enc(&p.id)}", class: "min-w-0 flex-1 truncate text-sm font-semibold", title: "{p.name}", onclick: move |e| e.stop_propagation(), "{p.name}" }
                    Actions { p: p.clone() }
                }
                div { class: "truncate text-xs text-zinc-500 dark:text-zinc-400", title: "{p.model} · {p.os}", "{p.model} · {p.os}" }
                div { class: "flex flex-wrap items-center gap-1.5 text-xs text-zinc-500 dark:text-zinc-400 tabular-nums",
                    if !stats.is_empty() { Tip { text: gpu_tip, "{stats}" } }
                    Badges { p: p.clone() }
                }
            }
        }
    }
}

#[component]
fn ListRow(p: Phone, thumbs: bool, cursor: bool) -> Element {
    let h = hub();
    let mut over = use_signal(|| false);
    let id = p.id.clone();
    let bg = if cursor { "bg-zinc-100 dark:bg-zinc-800" } else if over() { "ring-2 ring-blue-600 dark:ring-blue-500" } else { "" };
    let up = if p.state == "running" { format!(" · {}", fmt::up(p.uptime_s)) } else { String::new() };
    let stats = if p.state == "running" && p.memory_mb.unwrap_or(0.0) > 0.0 { format!("{} · {}% CPU", fmt::mem(p.memory_mb.unwrap_or(0.0)), p.cpu_pct.unwrap_or(0.0).round()) } else { String::new() };
    let owner = h.owner();
    let pd = p.clone();
    rsx! {
        div { class: "flex cursor-pointer items-center gap-3 px-3 py-2 hover:bg-zinc-100/50 dark:hover:bg-zinc-800/50 {bg}",
            onclick: move |_| go(&format!("#/phone/{}", api::enc(&id))),
            ondragover: move |e| if owner { e.prevent_default(); over.set(true) },
            ondragleave: move |_| over.set(false),
            ondrop: move |e| if owner { e.prevent_default(); over.set(false); drop_install(pd.clone(), e) },
            div { class: "flex h-14 w-10 shrink-0 items-center justify-center", Thumb { p: p.clone(), width: 120, thumbs } }
            div { class: "min-w-0 flex-1",
                div { class: "flex items-center gap-2", Dot { state: p.state.clone() } span { class: "truncate text-sm font-medium", "{p.name}" } Badges { p: p.clone() } }
                div { class: "truncate text-xs text-zinc-500 dark:text-zinc-400", "{p.model} · {p.os}" }
            }
            span { class: "hidden w-28 text-xs text-zinc-500 dark:text-zinc-400 sm:inline", "{fmt::state_label(&p.state)}{up}" }
            span { class: "hidden w-40 text-xs text-zinc-500 dark:text-zinc-400 tabular-nums sm:inline", "{stats}" }
            Actions { p: p.clone() }
        }
    }
}
