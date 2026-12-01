//! x86Sim hub: the page x86sim-serve serves, x86Sim's only GUI (Dioxus, compiled to WebAssembly). A sidebar of pages
//! (Devices, Versions, Pre-translate, Settings, Setup, Develop) for the server's owner, a device's page for everyone a
//! link lets in. Keys: 1–6 the pages, n a new device, ? the list of keys. The device screen itself is engine.js.
// rsx! props need `prop: (if … { rsx!{…} } else { rsx!{} })` to parse; rustc calls the parentheses unnecessary
#![allow(unused_parens)]

mod api;
mod fmt;
mod icons;
mod pages;
mod phone;
mod poll;
mod ui;

use api::{HubState, Me, Phone};
use dioxus::prelude::*;
use ui::*;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

fn main() {
    dioxus::launch(App);
}

/// What every page shares
#[derive(Clone, Copy)]
pub struct Hub {
    pub me: Signal<Me>,
    pub phones: Signal<Vec<Phone>>,
    pub hub: Signal<Option<HubState>>,
    pub route: Signal<Vec<String>>,
    /// a device dialog to show (pages/dialogs.rs)
    pub dialog: Signal<Option<pages::dialogs::DialogReq>>,
    /// the Share dialog: Some(device or None)
    pub share: Signal<Option<Option<String>>>,
    pub help: Signal<bool>,
    /// bumped to read the device list again now
    pub kick: Signal<u64>,
}

thread_local!(static HUB: std::cell::Cell<Option<Hub>> = const { std::cell::Cell::new(None) });

/// The page's shared state; works in components and in event handlers or tasks alike (set once by the shell)
pub fn hub() -> Hub {
    HUB.with(|h| h.get()).expect("the shell sets the hub")
}

impl Hub {
    pub fn control(&self) -> bool {
        self.me.read().role == "control"
    }
    pub fn owner(&self) -> bool {
        self.me.read().owner
    }
    pub fn reload(&self) {
        let mut k = self.kick;
        *k.write() += 1;
    }
    pub fn phone(&self, id: &str) -> Option<Phone> {
        self.phones.read().iter().find(|p| p.id == id || p.name == id).cloned()
    }
}

pub fn go(hash: &str) {
    let _ = api::window().location().set_hash(hash);
}

fn parse_route() -> Vec<String> {
    let h = api::window().location().hash().unwrap_or_default();
    let h = h.trim_start_matches('#').trim_start_matches('/');
    if h.is_empty() {
        vec![]
    } else {
        h.split('/').map(|s| String::from(js_sys::decode_uri_component(s).unwrap_or_else(|_| s.into()))).collect()
    }
}

#[component]
fn App() -> Element {
    let me = use_resource(|| async { api::get::<Me>("/api/me").await });
    rsx! {
        Toasts {}
        match &*me.read() {
            None => rsx! {},
            Some(Err(e)) => {
                let (t, s) = if e.status == 401 { ("This link needs a valid token", "Expired or revoked".to_string()) } else { ("Can't reach the server", e.message.clone()) };
                rsx! { div { class: "grid h-full place-items-center p-8 text-center", div { h2 { class: "text-base font-semibold", "{t}" } p { class: "mt-1 text-sm text-zinc-500 dark:text-zinc-400", "{s}" } } } }
            }
            Some(Ok(m)) => rsx! { Shell { me: m.clone() } },
        }
    }
}

#[component]
fn Shell(me: Me) -> Element {
    let m2 = me.clone();
    let hubctx = use_context_provider(move || Hub {
        me: Signal::new(m2.clone()),
        phones: Signal::new(vec![]),
        hub: Signal::new(None),
        route: Signal::new(parse_route()),
        dialog: Signal::new(None),
        share: Signal::new(None),
        help: Signal::new(false),
        kick: Signal::new(0),
    });
    HUB.with(|h| h.set(Some(hubctx)));
    let Hub { mut phones, hub: mut hubstate, route, help, kick, .. } = hubctx;
    let owner = me.owner;
    // the start: a ?phone= link, or a link for one device
    use_hook(|| {
        if let Some(p) = api::start_phone().or(me.phone.clone()) {
            if api::window().location().hash().unwrap_or_default().is_empty() {
                go(&format!("#/phone/{}", api::enc(&p)));
            }
        }
        let cb = Closure::<dyn Fn()>::new(move || { let mut r = route; r.set(parse_route()) });
        api::window().set_onhashchange(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    });
    // the device list every 2 s (at once when kicked); the hub's state (owner) with its messages
    use_future(move || async move {
        let mut last_kick = u64::MAX;
        let mut t = 0u32;
        loop {
            if last_kick != kick() || t >= 20 {
                last_kick = kick();
                t = 0;
                let hidden = api::window().document().map(|d| d.hidden()).unwrap_or(false);
                if !hidden {
                    match api::get::<Vec<Phone>>("/api/phones").await {
                        Ok(v) => {
                            if *phones.peek() != v {
                                phones.set(v);
                            }
                        }
                        Err(e) if e.status == 401 => {
                            let _ = api::window().location().reload();
                        }
                        Err(_) => {}
                    }
                }
            }
            t += 1;
            gloo_timers::future::TimeoutFuture::new(100).await;
        }
    });
    use_future(move || async move {
        if !owner {
            return;
        }
        let mut seen = 0u64;
        let mut first = true;
        loop {
            if let Ok(s) = api::get::<HubState>(&format!("/api/hub/state?after={seen}")).await {
                if !first {
                    for m in &s.messages {
                        toast(m.text.clone());
                    }
                }
                first = false;
                seen = s.n;
                // the first visit with nothing set up yet: the setup steps
                if hubstate.peek().is_none() && s.setup_needed && api::window().location().hash().unwrap_or_default().is_empty() {
                    go("#/setup");
                }
                if hubstate.peek().as_ref() != Some(&s) {
                    hubstate.set(Some(s));
                }
            }
            gloo_timers::future::TimeoutFuture::new(2000).await;
        }
    });
    // the look: Settings › Appearance (system, dark, light)
    use_effect(move || {
        let a = hubstate.read().as_ref().map(|h| h.hub.appearance.clone()).unwrap_or_else(|| "system".into());
        let w = api::window();
        let sys_dark = w.match_media("(prefers-color-scheme: dark)").ok().flatten().map(|m| m.matches()).unwrap_or(false);
        let dark = a == "dark" || (a != "light" && sys_dark);
        if let Some(e) = w.document().and_then(|d| d.document_element()) {
            let _ = e.class_list().toggle_with_force("dark", dark);
        }
    });
    // Settings › Open a device when it starts
    let mut prev = use_signal(std::collections::HashMap::<String, String>::new);
    use_effect(move || {
        let list = phones.read().clone();
        let open_on_start = hubstate.read().as_ref().is_some_and(|h| h.hub.open_on_start);
        if open_on_start && route.peek().first().is_none() {
            if let Some(p) = list.iter().find(|p| p.state == "starting" && prev.peek().get(&p.id).map(String::as_str) == Some("off")) {
                go(&format!("#/phone/{}", api::enc(&p.id)));
            }
        }
        prev.set(list.iter().map(|p| (p.id.clone(), p.state.clone())).collect());
    });
    // keys: 1–6 the pages, n a new device, ? the keys
    use_hook(move || {
        let cb = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |e: web_sys::KeyboardEvent| {
            if e.ctrl_key() || e.meta_key() || e.alt_key() || typing(&e) {
                return;
            }
            let k = e.key();
            if k == "?" {
                e.prevent_default();
                let mut hp = help;
                hp.set(true);
                return;
            }
            if !owner {
                return;
            }
            if let Some(n) = "123456".find(k.as_str()) {
                if k.len() == 1 {
                    e.prevent_default();
                    go(&format!("#/{}", PAGES[n].0));
                }
            } else if k == "n" {
                e.prevent_default();
                if route.peek().first().is_some() {
                    go("#/");
                }
                let mut d = hubctx.dialog;
                d.set(Some(pages::dialogs::DialogReq { kind: "add", phone: None }));
            }
        });
        let _ = api::window().add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
        cb.forget();
    });
    let mut nav = use_signal(|| false);
    let r = route.read().clone();
    let page = r.first().cloned().unwrap_or_default();
    let content = if page == "phone" && r.len() > 1 {
        let id = r[1].clone();
        rsx! { phone::PhoneView { key: "{id}", id: id.clone() } }
    } else if !owner {
        rsx! { pages::devices::Devices {} }
    } else {
        match page.as_str() {
            "versions" => rsx! { pages::versions::Versions {} },
            "aot" => rsx! { pages::aot::Pretranslate {} },
            "settings" => rsx! { pages::settings::Settings {} },
            "setup" => rsx! { pages::setup::Setup {} },
            "develop" => rsx! { pages::develop::Develop {} },
            _ => rsx! { pages::devices::Devices {} },
        }
    };
    let navcls = if nav() { "translate-x-0" } else { "-translate-x-full" };
    let share_open = hubctx.share.read().clone();
    rsx! {
        div { class: "flex h-full",
            if owner {
                aside { class: "fixed inset-y-0 left-0 z-40 flex w-52 shrink-0 flex-col border-r bg-zinc-50 dark:bg-zinc-900 text-zinc-700 dark:text-zinc-300 transition-transform md:static md:translate-x-0 {navcls}",
                    div { class: "flex h-12 items-center gap-2 px-4",
                        img { src: "icon.png", alt: "", class: "size-5 rounded" }
                        span { class: "font-semibold text-zinc-950 dark:text-zinc-50", "x86Sim" }
                        div { class: "grow" }
                        button { class: "btn ghost icon-sm md:hidden", "aria-label": "Close", onclick: move |_| nav.set(false), Icon { name: "x" } }
                    }
                    nav { class: "flex flex-col gap-0.5 px-2",
                        for (i, (k, label, icon)) in PAGES.iter().enumerate() {
                            {
                                let on = if k.is_empty() { page.is_empty() || page == "phone" } else { page == *k };
                                let badge = if k.is_empty() { let n = phones.read().len(); if n > 0 { n.to_string() } else { String::new() } } else if *k == "aot" && hubstate.read().as_ref().is_some_and(|h| h.aot.building) { "•".into() } else { String::new() };
                                let cls = if on { "bg-zinc-200/70 dark:bg-zinc-800 font-medium text-zinc-900 dark:text-zinc-50" } else { "hover:bg-zinc-200/60 dark:hover:bg-zinc-800/60 hover:text-zinc-900 dark:hover:text-zinc-50" };
                                rsx! {
                                    a { key: "{k}", href: "#/{k}", class: "flex h-8 items-center gap-2.5 rounded-md px-2.5 text-sm outline-none focus-visible:ring-2 focus-visible:ring-zinc-400 dark:focus-visible:ring-zinc-500 {cls}",
                                        onclick: move |_| nav.set(false),
                                        Icon { name: icon, class: "size-4" }
                                        span { class: "flex-1", "{label}" }
                                        if !badge.is_empty() { span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{badge}" } }
                                        span { class: "kbd hidden lg:inline-flex", "{i + 1}" }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "grow" }
                    SidebarFoot {}
                }
                if nav() { div { class: "fixed inset-0 z-30 bg-black/30 md:hidden", onclick: move |_| nav.set(false) } }
            }
            div { class: "flex min-w-0 flex-1 flex-col",
                header { class: "flex h-12 shrink-0 items-center gap-2 border-b px-3 sm:px-4",
                    if owner {
                        button { class: "btn ghost icon-sm md:hidden", "aria-label": "Pages", onclick: move |_| nav.set(true), Icon { name: "menu" } }
                    } else {
                        span { class: "font-semibold", "x86Sim" }
                    }
                    if page == "phone" && r.len() > 1 {
                        phone::PhoneHeader { id: r[1].clone() }
                    } else {
                        div { class: "flex-1" }
                    }
                    if !owner {
                        span { class: "rounded-md border px-2 py-0.5 text-xs text-zinc-500 dark:text-zinc-400", if me.role == "control" { "Watch and drive" } else { "Watch only" } }
                    } else {
                        Tip { text: "Links and remote access", side: "bottom",
                            button { class: "btn outline sm",
                                onclick: move |_| { let r = route.peek().clone(); let mut s = hubctx.share; s.set(Some(if r.first().map(String::as_str) == Some("phone") { r.get(1).cloned() } else { None })); },
                                Icon { name: "share-2" }
                                "Share"
                            }
                        }
                    }
                }
                main { class: "min-h-0 flex-1 overflow-y-auto", {content} }
            }
            if help() { HelpDialog { page: page.clone(), owner } }
            if owner {
                pages::dialogs::DeviceDialogHost {}
                if let Some(p) = share_open { pages::share::ShareDialog { phone: p } }
            }
        }
    }
}

const PAGES: [(&str, &str, &str); 6] = [("", "Devices", "layout-grid"), ("versions", "Versions", "download"), ("aot", "Pre-translate", "zap"), ("settings", "Settings", "settings-2"), ("setup", "Setup", "wrench"), ("develop", "Develop", "hammer")];

fn typing(e: &web_sys::KeyboardEvent) -> bool {
    let Some(t) = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return false };
    let tag = t.tag_name();
    matches!(tag.as_str(), "INPUT" | "TEXTAREA" | "SELECT" | "CANVAS") || t.closest("dialog,[popover]").ok().flatten().is_some() || t.get_attribute("contenteditable").is_some()
}

#[component]
fn SidebarFoot() -> Element {
    let h = hub();
    let Some(s) = h.hub.read().clone() else { return rsx! {} };
    let u = s.update.clone();
    let act = move |what: &'static str| {
        spawn(async move {
            match api::post(&format!("/api/hub/update/{what}"), serde_json::json!({})).await {
                Ok(_) => {
                    if what == "restart" {
                        toast("Restarting x86Sim…")
                    }
                }
                Err(e) => toast_err(e),
            }
        });
    };
    let tag = u.release.as_ref().map(|r| r.tag.clone()).unwrap_or_default();
    let pct = (u.progress.unwrap_or(0.0) * 100.0).round();
    let aot_line = if s.aot.building {
        let p = s.aot.progress.clone().unwrap_or_default();
        let (d, t) = (p["chunks_done"].as_f64().unwrap_or(0.0), p["chunks_total"].as_f64().unwrap_or(0.0));
        if t > 0.0 { format!("Pre-translating · {}%", (d / t * 100.0).round()) } else { "Pre-translating".into() }
    } else {
        String::new()
    };
    rsx! {
        div { class: "flex flex-col gap-2 border-t p-3 text-xs",
            if u.check && u.phase == "available" { button { class: "btn sm", onclick: move |_| act("download"), Icon { name: "download" } "Update to {tag}" } }
            if u.phase == "downloading" { div { class: "flex flex-col gap-1", span { "Downloading {tag} · {pct}%" } Bar { value: u.progress } } }
            if u.phase == "ready" {
                Tip { text: if s.running > 0 { "Running devices keep running" } else { "" },
                    button { class: "btn sm w-full", onclick: move |_| act("restart"), Icon { name: "refresh-cw" } "Restart for {tag}" }
                }
            }
            if !aot_line.is_empty() { span { class: "text-zinc-500 dark:text-zinc-400", "{aot_line}" } }
            span { class: "flex items-center gap-2 text-zinc-500 dark:text-zinc-400",
                Dot { state: if s.running > 0 { "running" } else { "off" } }
                if s.running > 0 { "{s.running} running · {fmt::mem(s.memory_mb)}" } else { "Nothing running" }
            }
            span { class: "flex items-center gap-1.5 text-zinc-500 dark:text-zinc-400", span { class: "kbd", "?" } "keys" }
        }
    }
}

#[component]
fn HelpDialog(page: String, owner: bool) -> Element {
    let mut help = hub().help;
    let mut rows: Vec<(&str, &str)> = vec![];
    if owner {
        rows.push(("1 – 6", "Devices, Versions, Pre-translate, Settings, Setup, Develop"));
        rows.push(("n", "add a device"));
    }
    rows.push(("?", "this list"));
    match page.as_str() {
        "" => rows.extend([("←↑↓→ / hjkl", "move between devices"), ("Enter", "open the device under the cursor"), ("s", "start / stop it"), ("r", "restart it"), ("F2", "rename it"), ("Delete", "remove it (when off)")]),
        "phone" => rows.extend([("Click the screen", "keys go to the device; click outside to get them back"), ("Alt + drag", "pinch / rotate"), ("Shift + drag", "two-finger pan"), ("Wheel", "scroll"), ("F1 – F4", "home, lock, volume"), ("Ctrl+V", "paste into the device")]),
        _ => {}
    }
    rsx! {
        Modal { title: "Keys", onclose: move |_| help.set(false),
            div { class: "grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 pb-4 text-sm",
                for (k, v) in rows { span { class: "kbd justify-self-start", "{k}" } span { class: "text-zinc-500 dark:text-zinc-400", "{v}" } }
            }
        }
    }
}
