//! Pools, at the top of the Devices page: one group per pool (x86sim pool, core pool.rs: devices kept booted for
//! agents) with its values and actions (add a device, give each a watch, start, stop) and a row per member (state,
//! holder, time left, its watch; Release while taken), then the running devices in no pool (Standalone), each with its
//! state, memory, CPU, GPU, open and stop. Nothing when there is no pool and nothing runs.
use crate::api;
use crate::fmt;
use crate::hub;
use crate::poll::use_poll;
use crate::ui::*;
use dioxus::prelude::*;
use serde_json::{json, Value};

fn look(m: &Value) -> (&'static str, &'static str) {
    let phase = m["phase"].as_str().unwrap_or("");
    if m["hung"] == true {
        ("Hung", "error")
    } else if m["state"] == "leased" {
        ("Taken", "info")
    } else if m["state"] == "resetting" {
        ("Resetting", "warning")
    } else if phase.eq_ignore_ascii_case("off") {
        ("Off", "secondary")
    } else if m["ready"] != true {
        ("Booting", "warning")
    } else {
        ("Ready", "success")
    }
}

#[component]
pub fn Pools() -> Element {
    let h = hub();
    let has_pools = h.hub.read().as_ref().is_some_and(|s| s.pools);
    // the hub's state says whether there are pools (read on each poll: a pool made later shows)
    let pools = use_poll::<Vec<Value>>(move || hub().hub.peek().as_ref().is_some_and(|s| s.pools).then(|| "/api/hub/pools".to_string()), 3000);
    let list = if has_pools { pools.get().unwrap_or_default() } else { vec![] };
    let pooled: std::collections::HashSet<String> = list.iter().flat_map(|s| s["members"].as_array().cloned().unwrap_or_default()).flat_map(|m| [m["id"].as_str().map(String::from), m["watch"]["id"].as_str().map(String::from)]).flatten().collect();
    let mut loose: Vec<api::Phone> = h.phones.read().iter().filter(|p| p.state != "off" && !pooled.contains(&p.id)).cloned().collect();
    loose.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    if list.is_empty() && loose.is_empty() {
        return rsx! {};
    }
    let act = move |p: String, what: &'static str, body: Value| {
        spawn(async move {
            if let Err(e) = api::post(&format!("/api/hub/pools/{}/{what}", api::enc(&p)), body).await {
                toast_err(e);
            }
            pools.reload();
            hub().reload();
        });
    };
    rsx! {
        section { class: "mb-6", "data-pools": "1",
        h2 { class: "mb-2 text-sm font-medium text-zinc-500 dark:text-zinc-400", "Pools" }
        for s in list {
            {
                let name = s["pool"].as_str().unwrap_or("").to_string();
                let members = s["members"].as_array().cloned().unwrap_or_default();
                let n = members.len();
                let on = members.iter().filter(|m| !m["phase"].as_str().unwrap_or("").eq_ignore_ascii_case("off")).count();
                let leased = members.iter().filter(|m| m["state"] == "leased").count();
                let busy = s["busy"] == true;
                let room = s["room_for"].as_u64().unwrap_or(0);
                let watch = !s["watch_model"].as_str().unwrap_or("").is_empty();
                let info = [s["model"].as_str().unwrap_or("").to_string(), format!("{n} devices"), format!("{} free", s["free"].as_u64().unwrap_or(0)), format!("{} each", fmt::mem(s["cost_mb"].as_f64().unwrap_or(0.0)))].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                let (a, b, c, d) = (name.clone(), name.clone(), name.clone(), name.clone());
                rsx! {
                    Group { key: "{name}", title: name.clone(),
                        actions: rsx! {
                            div { class: "flex flex-wrap items-center gap-2",
                                span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{info}" }
                                if busy { Busy {} }
                                Tip { text: if room > 0 { format!("Make it {} devices", n + 1) } else { "No memory for another device".into() },
                                    button { class: "btn outline xs", disabled: busy || room == 0, onclick: move |_| act(a.clone(), "up", json!({"n": n + 1, "watch": watch})), Icon { name: "plus" } "Add" }
                                }
                                if n > 0 && !watch {
                                    Tip { text: "Give each device a paired watch", button { class: "btn outline xs", disabled: busy, onclick: move |_| act(b.clone(), "up", json!({"n": n, "watch": true})), Icon { name: "watch" } "Watches" } }
                                }
                                if n > on {
                                    Tip { text: "Boot its stopped devices, one at a time, while memory allows", button { class: "btn outline xs", disabled: busy, onclick: move |_| act(c.clone(), "up", json!({"n": n, "watch": watch})), Icon { name: "play" } "Start" } }
                                }
                                Tip { text: if leased > 0 { "Taken: release it first" } else { "Stop its devices" },
                                    button { class: "btn outline xs", disabled: busy || on == 0 || leased > 0, onclick: move |_| act(d.clone(), "down", json!({})), Icon { name: "square" } "Stop" }
                                }
                            }
                        },
                        if members.is_empty() { div { class: "px-4 py-3 text-sm text-zinc-500 dark:text-zinc-400", "No devices" } }
                        for m in members {
                            {
                                let (l, tone) = look(&m);
                                let id = m["id"].as_str().unwrap_or("").to_string();
                                let phase = m["phase"].as_str().unwrap_or("").to_string();
                                let st = if phase.eq_ignore_ascii_case("off") { "off" } else if m["ready"] == true { "running" } else { "starting" };
                                let left = m["expires_in_s"].as_i64().map(|s| format!("{}:{:02} left", s / 60, s.max(0) % 60)).unwrap_or_default();
                                let holder = m["holder"].as_str().map(String::from);
                                let mem = m["memory_mb"].as_f64().unwrap_or(0.0);
                                let p = name.clone();
                                let id2 = id.clone();
                                rsx! {
                                    div { key: "{id}", class: "flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm",
                                        Dot { state: st }
                                        a { class: "min-w-0 flex-1 truncate font-medium", href: "#/phone/{api::enc(&id)}", "{m[\"phone\"].as_str().unwrap_or(\"\")}" }
                                        if let Some(w) = m["watch"]["phone"].as_str() { span { class: "text-xs text-zinc-500 dark:text-zinc-400", "⌚ {w}" } }
                                        if mem > 0.0 { span { class: "text-xs text-zinc-500 dark:text-zinc-400 tabular-nums", "{fmt::mem(mem)}" } }
                                        if let Some(h) = holder { Tip { text: format!("Reset on release: {}", m["reset"].as_str().unwrap_or("none")), span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{h} · {left}" } } }
                                        Badge { tone, tip: m["note"].as_str().unwrap_or("").to_string(), "{l}" }
                                        if m["state"] == "leased" {
                                            Tip { text: "Give it back now; it is reset as its holder asked", button { class: "btn outline xs", disabled: busy, onclick: move |_| act(p.clone(), "release", json!({"id": id2})), "Release" } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
            if !loose.is_empty() {
            Group { title: "Standalone",
                actions: rsx! { span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{loose.len()}" } },
                for p in loose { LooseRow { key: "{p.id}", p: p.clone() } }
            }
        }
        }
    }
}

/// A titled group of rows inside Pools
#[component]
fn Group(#[props(into)] title: String, actions: Option<Element>, children: Element) -> Element {
    rsx! {
        div { class: "mb-4", "data-pool-group": "{title}",
            div { class: "mb-1.5 flex min-h-8 flex-wrap items-center gap-2",
                h3 { class: "text-sm font-medium", "{title}" }
                div { class: "grow" }
                {actions}
            }
            div { class: "card divide-y", {children} }
        }
    }
}

/// A running device in no pool: its state, memory, open and stop
#[component]
fn LooseRow(p: api::Phone) -> Element {
    let control = hub().control();
    let id = p.id.clone();
    let mem = p.memory_mb.unwrap_or(0.0);
    let pp = p.clone();
    rsx! {
        div { class: "flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm",
            Dot { state: p.state.clone() }
            a { class: "min-w-0 flex-1 truncate font-medium", href: "#/phone/{api::enc(&id)}", "{p.name}" }
            span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{p.model}" }
            if mem > 0.0 { span { class: "text-xs text-zinc-500 dark:text-zinc-400 tabular-nums", "{fmt::mem(mem)}" } }
            if p.state == "running" { span { class: "text-xs text-zinc-500 dark:text-zinc-400 tabular-nums", "{p.cpu_pct.unwrap_or(0.0).round()}% CPU" } }
            if let Some(g) = p.gpu.clone() { Tip { text: g.name.clone(), class: "text-xs text-zinc-500 dark:text-zinc-400", "{g.short}" } }
            DeviceState { state: p.state.clone() }
            Tip { text: "Open its screen", a { class: "btn outline xs", href: "#/phone/{api::enc(&id)}", "Open" } }
            if control {
                Tip { text: "Stop this device", button { class: "btn outline xs", disabled: p.state == "stopping", onclick: move |_| { let p = pp.clone(); spawn(async move { crate::pages::devices::power(p, "stop").await; }); }, Icon { name: "square" } "Stop" } }
            }
        }
    }
}
