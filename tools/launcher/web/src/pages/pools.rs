//! The pools (x86sim pool, core pool.rs): devices kept booted for agents. A block per pool: its values and actions (add
//! a device, give each a watch, start, stop), a row per member (state, holder, time left, its watch), Release while taken.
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
    let pools = use_poll::<Vec<Value>>(|| Some("/api/hub/pools".into()), 3000);
    let Some(list) = pools.get().filter(|l| !l.is_empty()) else { return rsx! {} };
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
                let info = format!("{} · {n} devices · {} free · {} each", s["model"].as_str().unwrap_or(""), s["free"].as_u64().unwrap_or(0), fmt::mem(s["cost_mb"].as_f64().unwrap_or(0.0)));
                let (a, b, c, d) = (name.clone(), name.clone(), name.clone(), name.clone());
                rsx! {
                    Section { key: "{name}", title: format!("Pool {name}"),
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
    }
}
