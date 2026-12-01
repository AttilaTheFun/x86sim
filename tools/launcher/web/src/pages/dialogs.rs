//! The dialogs that change the device list (owner only; share/hub/mod.rs): add, rename, remove, clone, erase. One host
//! shows whichever `Hub::dialog` asks for, so a card's menu, a key or the device page can open them.
use crate::api::{self, Phone};
use crate::ui::*;
use crate::{go, hub};
use dioxus::prelude::*;
use serde_json::{json, Value};

#[derive(Clone, PartialEq)]
pub struct DialogReq {
    pub kind: &'static str,
    pub phone: Option<Phone>,
}

pub fn open(kind: &'static str, phone: Option<Phone>) {
    let mut d = hub().dialog;
    d.set(Some(DialogReq { kind, phone }));
}

#[component]
pub fn DeviceDialogHost() -> Element {
    let h = hub();
    let req = h.dialog.read().clone();
    let Some(r) = req else { return rsx! {} };
    let mut d = h.dialog;
    let close = EventHandler::new(move |_: ()| d.set(None));
    match (r.kind, r.phone) {
        ("add", _) => rsx! { AddDevice { onclose: close } },
        ("rename", Some(p)) => rsx! { Rename { phone: p, onclose: close } },
        ("remove", Some(p)) => rsx! { Remove { phone: p, onclose: close } },
        ("clone", Some(p)) => rsx! { CloneDevice { phone: p, onclose: close } },
        ("erase", Some(p)) => rsx! { Erase { phone: p, onclose: close } },
        _ => rsx! {},
    }
}

#[component]
fn AddDevice(onclose: EventHandler<()>) -> Element {
    let h = hub();
    let models = crate::poll::use_poll::<Vec<Value>>(|| Some("/api/hub/models".into()), 3000);
    let mut model = use_signal(String::new);
    let rt = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let list = models.get().unwrap_or_default();
    let m = list.iter().find(|x| x["name"] == model()).or(list.first()).cloned();
    // the newest installed version that takes the model (one made for it first: the iPhone Duo's own build)
    let fits: Vec<Value> = m.as_ref().map(|m| m["runtimes"].as_array().cloned().unwrap_or_default().into_iter().filter(|r| r["present"] == true && r["fits"] == true).collect()).unwrap_or_default();
    let pick = if fits.iter().any(|r| r["root"] == rt()) { rt() } else { fits.iter().find(|r| r["preferred"] == true).or(fits.last()).and_then(|r| r["root"].as_str()).unwrap_or("").to_string() };
    let can = m.is_some() && !pick.is_empty() && !busy();
    let pname = m.as_ref().and_then(|m| m["platform_name"].as_str()).unwrap_or("iOS").to_string();
    let order = ["ios", "tvos", "watchos", "xros"];
    let mut items: Vec<PickItem> = list.iter().map(|x| PickItem { value: x["name"].as_str().unwrap_or("").into(), label: x["name"].as_str().unwrap_or("").into(), group: x["platform_name"].as_str().unwrap_or("").into(), ..Default::default() }).collect();
    items.sort_by_key(|i| order.iter().position(|p| list.iter().find(|x| x["name"] == i.value.as_str()).is_some_and(|x| x["platform"] == *p)).unwrap_or(9));
    let (m_c, pick_c) = (m.clone(), pick.clone());
    let create = move |_| {
        let Some(m) = m_c.clone() else { return };
        let root = pick_c.clone();
        busy.set(true);
        spawn(async move {
            match api::post("/api/hub/devices", json!({"model": m["name"], "runtime": root, "name": name()})).await {
                Ok(r) => {
                    toast(format!("{} added", r["name"].as_str().unwrap_or("Device")));
                    h.reload();
                    onclose.call(());
                    go(crate::Route::phone(r["id"].as_str().unwrap_or("")));
                }
                Err(e) => {
                    toast_err(e);
                    busy.set(false);
                }
            }
        });
    };
    let mm = m.clone();
    rsx! {
        Modal { title: "Add a device", onclose, busy: busy(),
            footer: rsx! {
                if busy() { Busy { text: "Setting it up…" } }
                button { class: "btn ghost", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                Tip { text: if can { "First start takes a few minutes" } else { "Pick an installed version first" },
                    button { class: "btn", disabled: !can, onclick: create, "Add device" }
                }
            },
            if models.get().is_none() { Busy { text: "Reading…" } } else {
                div { class: "grid gap-4 pb-2",
                    label { class: "grid gap-1.5 text-sm font-medium", "Model"
                        Pick { items, value: mm.as_ref().and_then(|m| m["name"].as_str()).unwrap_or("").to_string(), onchange: move |v| model.set(v), label: "Model", class: "w-full" }
                    }
                    div { class: "grid gap-1.5 text-sm font-medium", "{pname} version"
                        {version_field(mm.clone(), pick.clone(), rt, models)}
                    }
                    label { class: "grid gap-1.5 text-sm font-medium", "Name"
                        input { class: "input", placeholder: "Optional", maxlength: "60", value: "{name}", oninput: move |e| name.set(e.value()),
                            onkeydown: move |e| if e.key() == Key::Enter { e.prevent_default() } }
                    }
                }
            }
        }
    }
}

fn version_field(m: Option<Value>, pick: String, mut rt: Signal<String>, models: crate::poll::Poll<Vec<Value>>) -> Element {
    let Some(m) = m else { return rsx! {} };
    let rts = m["runtimes"].as_array().cloned().unwrap_or_default();
    if rts.iter().any(|r| r["present"] == true && r["fits"] == true) {
        let items: Vec<PickItem> = rts.iter().map(|r| {
            let l = r["label"].as_str().unwrap_or("");
            PickItem { value: r["root"].as_str().unwrap_or("").into(), label: if r["present"] == true { l.into() } else { format!("{l} · not installed") }, disabled: !(r["present"] == true && r["fits"] == true), ..Default::default() }
        }).collect();
        return rsx! { Pick { items, value: pick, onchange: move |v| rt.set(v), label: "Version", class: "w-full" } };
    }
    let d = &m["download"];
    if d.is_null() {
        return rsx! { div { class: "flex items-center gap-3 font-normal", span { class: "text-zinc-500 dark:text-zinc-400", "Not installed" } button { class: "btn outline sm", onclick: move |_| { let mut h = hub().dialog; h.set(None); go(crate::Route::Versions {}); }, "Versions" } } };
    }
    let (build, label) = (d["build"].as_str().unwrap_or("").to_string(), d["label"].as_str().unwrap_or("").to_string());
    if let Some(f) = d["fetch"].as_object() {
        let phase = f.get("phase").and_then(|v| v.as_str()).unwrap_or("");
        let pct = f.get("pct").and_then(|v| v.as_f64());
        let line = match (phase, pct) { ("downloading", Some(p)) => format!("Downloading · {}%", p.round()), ("decrypting", _) => "Decrypting…".into(), ("unpacking", _) => "Unpacking…".into(), _ => "Downloading…".into() };
        return rsx! { div { class: "flex w-full flex-col gap-1 text-xs font-normal text-zinc-500 dark:text-zinc-400", span { "{label} · {line}" } Bar { value: pct.map(|p| p / 100.0) } } };
    }
    rsx! {
        div { class: "flex items-center gap-3 font-normal",
            span { class: "text-zinc-500 dark:text-zinc-400", "Not installed" }
            button { class: "btn outline sm", onclick: move |_| { let (b, l) = (build.clone(), label.clone()); spawn(async move { if let Err(e) = api::post("/api/hub/runtimes/fetch", json!({"build": b, "label": l})).await { toast_err(e) } models.reload(); }); },
                Icon { name: "download" } "Download {label}"
            }
        }
    }
}

#[component]
fn Rename(phone: Phone, onclose: EventHandler<()>) -> Element {
    let h = hub();
    let mut name = use_signal(|| phone.name.clone());
    let id = phone.id.clone();
    let cur = phone.name.clone();
    let ok = !name().trim().is_empty() && name().trim() != cur;
    let save = move || {
        let id = id.clone();
        spawn(async move {
            match api::post(&api::phone_path(&id, "rename"), json!({"name": name()})).await {
                Ok(_) => {
                    toast(format!("Renamed to {}", name().trim()));
                    h.reload();
                    onclose.call(());
                }
                Err(e) => toast_err(e),
            }
        });
    };
    let s2 = save.clone();
    rsx! {
        Modal { title: "Rename device", onclose,
            footer: rsx! {
                button { class: "btn ghost", onclick: move |_| onclose.call(()), "Cancel" }
                button { class: "btn", disabled: !ok, onclick: move |_| save(), "Rename" }
            },
            input { class: "input", autofocus: true, maxlength: "60", "aria-label": "Name", value: "{name}", oninput: move |e| name.set(e.value()),
                onkeydown: move |e| if e.key() == Key::Enter && ok { s2() } }
        }
    }
}

#[component]
fn Remove(phone: Phone, onclose: EventHandler<()>) -> Element {
    let h = hub();
    let id = phone.id.clone();
    let plan = use_resource({ let id = id.clone(); move || { let id = id.clone(); async move { api::get_json(&api::phone_path(&id, "remove")).await } } });
    let mut busy = use_signal(|| false);
    let p = plan.read().clone();
    let (detail, tip, block) = match &p {
        Some(Ok(v)) => {
            let b = v["bytes"].as_f64().unwrap_or(0.0);
            let paths: Vec<String> = v["paths"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str().map(String::from)).collect();
            let block = if v["default"] == true { "The main device stays" } else if v["running"] == true { "Stop it first" } else { "" };
            (format!("Apps, data and settings · {}", if b < 1e6 { "under 1 MB".into() } else { crate::fmt::gb(b) }), paths.join("\n"), block)
        }
        Some(Err(e)) => (e.message.clone(), String::new(), "x"),
        None => (String::new(), String::new(), "x"),
    };
    let go2 = move |_| {
        let id = id.clone();
        busy.set(true);
        spawn(async move {
            match api::post(&api::phone_path(&id, "remove"), json!({})).await {
                Ok(r) => {
                    toast(r["message"].as_str().unwrap_or("Removed").to_string());
                    h.reload();
                    onclose.call(());
                    if matches!(crate::current(), crate::Route::Phone { .. }) {
                        go(crate::Route::Devices {});
                    }
                }
                Err(e) => {
                    toast_err(e);
                    busy.set(false);
                }
            }
        });
    };
    rsx! {
        Modal { title: "Remove {phone.name}?", onclose, busy: busy(),
            footer: rsx! {
                button { class: "btn ghost", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                Tip { text: if block == "x" { "" } else { block },
                    button { class: "btn danger", disabled: !block.is_empty() || busy(), onclick: go2, "Remove" }
                }
            },
            div { class: "pb-2 text-sm text-zinc-500 dark:text-zinc-400",
                if p.is_none() { Busy { text: "Measuring…" } } else { Tip { text: tip, "{detail}" } }
            }
        }
    }
}

#[component]
fn CloneDevice(phone: Phone, onclose: EventHandler<()>) -> Element {
    let h = hub();
    let mut name = use_signal(|| format!("{} copy", phone.name));
    let mut busy = use_signal(|| false);
    let id = phone.id.clone();
    let save = move |_| {
        let id = id.clone();
        busy.set(true);
        spawn(async move {
            match api::post(&api::phone_path(&id, "clone"), json!({"name": name()})).await {
                Ok(r) => {
                    toast(r["message"].as_str().unwrap_or("Cloned").to_string());
                    h.reload();
                    onclose.call(());
                }
                Err(e) => {
                    toast_err(e);
                    busy.set(false);
                }
            }
        });
    };
    rsx! {
        Modal { title: "Clone {phone.name}", onclose, busy: busy(),
            footer: rsx! {
                if busy() { Busy { text: "Cloning…" } }
                button { class: "btn ghost", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                button { class: "btn", disabled: name().trim().is_empty() || busy(), onclick: save, "Clone" }
            },
            label { class: "grid gap-1.5 pb-2 text-sm font-medium", "Name of the copy"
                input { class: "input", autofocus: true, maxlength: "60", value: "{name}", oninput: move |e| name.set(e.value()) }
            }
        }
    }
}

#[component]
fn Erase(phone: Phone, onclose: EventHandler<()>) -> Element {
    let mut busy = use_signal(|| false);
    let id = phone.id.clone();
    let go2 = move |_| {
        let id = id.clone();
        busy.set(true);
        spawn(async move {
            match api::post(&api::phone_path(&id, "erase"), json!({})).await {
                Ok(r) => {
                    toast(r["message"].as_str().unwrap_or("Erased").to_string());
                    onclose.call(());
                }
                Err(e) => {
                    toast_err(e);
                    busy.set(false);
                }
            }
        });
    };
    rsx! {
        Modal { title: "Erase all content and settings of {phone.name}?", onclose, busy: busy(),
            footer: rsx! {
                if busy() { Busy { text: "Erasing…" } }
                button { class: "btn ghost", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                button { class: "btn danger", disabled: busy(), onclick: go2, "Erase" }
            },
        }
    }
}
