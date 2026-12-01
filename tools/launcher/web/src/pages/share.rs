//! Share (the server's owner): a new link (one device or all, watch only or watch and drive, how long), the tunnels
//! that make links reach other machines (Tailscale, Funnel, Cloudflare), and the links handed out. Every link carries a
//! token; the hub itself stays on this machine unless a tunnel is on.
use crate::api;
use crate::fmt;
use crate::hub;
use crate::poll::use_poll;
use crate::ui::*;
use dioxus::prelude::*;
use serde_json::{json, Value};

fn kind_label(k: &str) -> &str {
    match k { "local" => "This machine", "lan" => "Local network", "tailscale" => "Tailscale", "funnel" => "Funnel", "cloudflared" => "Cloudflare", o => o }
}

#[component]
pub fn ShareDialog(phone: Option<String>) -> Element {
    let h = hub();
    let mut share = h.share;
    let mut dev = use_signal(|| phone.clone().unwrap_or_default());
    let mut role = use_signal(|| "view".to_string());
    let mut ttl = use_signal(|| "3600".to_string());
    let mut made = use_signal(|| None::<Value>);
    let mut busy = use_signal(|| None::<String>);
    let urls = use_poll::<Value>(|| Some("/api/urls".into()), 3000);
    let links = use_poll::<Vec<Value>>(|| Some("/api/links".into()), 60_000);
    let phones = h.phones.read().clone();
    let name = { let phones = phones.clone(); move |id: Option<&str>| match id { Some(i) => phones.iter().find(|p| p.id == i).map(|p| p.name.clone()).unwrap_or(i.to_string()), None => "Every device".to_string() } };
    let make = move |_| { spawn(async move {
        match api::post("/api/links", json!({"phone": if dev().is_empty() { Value::Null } else { Value::String(dev()) }, "role": role(), "ttl_s": ttl().parse::<u64>().unwrap_or(3600)})).await {
            Ok(v) => made.set(Some(v)),
            Err(e) => toast_err(e),
        }
        links.reload();
    }); };
    let tunnel = move |kind: String, on: bool| { spawn(async move {
        busy.set(Some(kind.clone()));
        if let Err(e) = api::post("/api/tunnel", json!({"kind": kind, "on": on})).await { toast_err(e) }
        busy.set(None);
        urls.reload();
    }); };
    let u = urls.get();
    let a = u.as_ref().map(|u| u["available"].clone()).unwrap_or(Value::Null);
    let rows: Vec<(&str, &str, &str, bool, String)> = if a.is_null() { vec![] } else { vec![
        ("tailscale", "Tailscale", "your tailnet only", a["tailscale_ready"] == true, if a["tailscale"] == true { a["tailscale_detail"].as_str().unwrap_or("").to_string() } else { "Not installed".into() }),
        ("funnel", "Funnel", "public", a["tailscale_ready"] == true, "Through Tailscale".into()),
        ("cloudflared", "Cloudflare", "public", a["cloudflared"] == true, if a["cloudflared"] == true { "trycloudflare.com".into() } else { "Not installed".into() }),
    ] };
    let mut items = vec![PickItem::new("", "Every device")];
    items.extend(phones.iter().map(|p| PickItem::new(p.id.clone(), match &p.pair { Some(pr) => format!("{} + {}", p.name, pr.peer_name), None => p.name.clone() })));
    let m = made();
    let best_url = m.as_ref().and_then(|m| m["urls"].as_array().and_then(|u| u.iter().find(|x| x["kind"] != "local").or(u.first()).and_then(|x| x["url"].as_str().map(String::from)))).unwrap_or_default();
    let qr = api::with_token(&format!("/api/qr.svg?text={}", api::enc(&best_url)));
    let best = m.as_ref().and_then(|m| m["urls"].as_array().and_then(|u| u.iter().find(|x| x["kind"] != "local").or(u.first()).cloned()));
    rsx! {
        Modal { title: "Share", wide: true, onclose: move |_| share.set(None),
            div { class: "flex flex-col gap-5 pb-4",
                section { class: "flex flex-col gap-3",
                    h3 { class: "text-sm font-medium", "New link" }
                    div { class: "flex flex-wrap items-center gap-2",
                        Pick { items, value: dev(), label: "Device", class: "min-w-48", onchange: move |v| dev.set(v) }
                        Seg { items: seg_items(&[("view", "Watch only"), ("control", "Watch and drive")]), value: role(), label: "Access", onchange: move |v| role.set(v) }
                        Pick { items: [("900", "15 min"), ("3600", "1 hour"), ("28800", "8 hours"), ("86400", "1 day"), ("604800", "1 week")].iter().map(|(v, l)| PickItem::new(*v, *l)).collect(), value: ttl(), label: "Expires", class: "min-w-28", onchange: move |v| ttl.set(v) }
                        button { class: "btn", onclick: make, "Make link" }
                    }
                    if let (Some(m), Some(b)) = (m.clone(), best) {
                        div { class: "flex gap-3 rounded-lg border p-3",
                            Tip { text: format!("Scan to open {}", b["url"].as_str().unwrap_or("")),
                                img { class: "size-28 shrink-0 rounded bg-white p-1", alt: "QR code of the link", src: "{qr}" }
                            }
                            div { class: "flex min-w-0 flex-1 flex-col gap-2 text-xs",
                                span { b { if m["role"] == "control" { "Watch and drive" } else { "Watch only" } } " · {name(m[\"phone\"].as_str())} · until {fmt::when(m[\"expires\"].as_f64().unwrap_or(0.0))}" }
                                for x in m["urls"].as_array().cloned().unwrap_or_default() {
                                    {
                                        let url = x["url"].as_str().unwrap_or("").to_string();
                                        let u2 = url.clone();
                                        rsx! {
                                            div { key: "{url}", class: "flex items-center gap-2",
                                                span { class: "rounded border px-1.5 py-0.5 text-[11px] text-zinc-500 dark:text-zinc-400", "{kind_label(x[\"kind\"].as_str().unwrap_or(\"\"))}" }
                                                Tip { text: url.clone(), class: "min-w-0 flex-1 truncate", code { "{url}" } }
                                                button { class: "btn outline xs", onclick: move |_| copy(u2.clone()), "Copy" }
                                            }
                                        }
                                    }
                                }
                                if m["urls"].as_array().is_some_and(|u| u.iter().all(|x| x["kind"] == "local")) { Tip { text: "Turn on a tunnel under Remote access for others", span { class: "text-zinc-500 dark:text-zinc-400", "This machine only" } } }
                            }
                        }
                    }
                }
                section { class: "flex flex-col gap-2",
                    Tip { text: "Every link carries a token; anyone holding a drive link can use the devices", h3 { class: "self-start text-sm font-medium", "Remote access" } }
                    div { class: "divide-y rounded-lg border",
                        if u.is_none() { div { class: "p-3", Busy { text: "Looking…" } } }
                        for (kind, label, scope, ok, detail) in rows {
                            {
                                let t = u.as_ref().and_then(|u| u["tunnels"].as_array().and_then(|ts| ts.iter().find(|x| x["kind"] == kind).cloned()));
                                let tstate = t.as_ref().and_then(|t| t["state"].as_str().map(String::from)).unwrap_or_default();
                                let on = tstate == "up" || tstate == "starting";
                                let starting = busy().as_deref() == Some(kind) || tstate == "starting";
                                let sub = match tstate.as_str() { "up" => t.as_ref().and_then(|t| t["url"].as_str().map(String::from)).unwrap_or_default(), "failed" => format!("Failed: {}", t.as_ref().and_then(|t| t["error"].as_str()).unwrap_or("unknown error")), "" => detail.clone(), _ => "Starting…".into() };
                                let dot = match tstate.as_str() { "up" => "running", "failed" => "failed", _ if starting => "starting", _ => "off" };
                                let url = t.as_ref().and_then(|t| t["url"].as_str().map(String::from)).filter(|_| tstate == "up");
                                let k = kind.to_string();
                                let any_busy = busy().is_some();
                                rsx! {
                                    div { key: "{kind}", class: "flex items-center gap-3 px-3 py-2.5",
                                        Dot { state: dot }
                                        div { class: "min-w-0 flex-1",
                                            div { class: "text-sm", "{label} " span { class: "text-xs text-zinc-500 dark:text-zinc-400", "{scope}" } }
                                            div { class: if tstate == "failed" { "truncate text-xs text-red-700 dark:text-red-400" } else { "truncate text-xs text-zinc-500 dark:text-zinc-400" }, Tip { text: sub.clone(), class: "block truncate", "{sub}" } }
                                        }
                                        if let Some(u) = url { button { class: "btn ghost xs", onclick: move |_| copy(u.clone()), "Copy" } }
                                        Switch { checked: on, label: label.to_string(), disabled: (!ok && !on) || starting || any_busy, onchange: move |v| tunnel(k.clone(), v) }
                                    }
                                }
                            }
                        }
                    }
                }
                section { class: "flex flex-col gap-2",
                    h3 { class: "text-sm font-medium", "Links made" }
                    div { class: "divide-y rounded-lg border",
                        match links.get() {
                            None => rsx! { div { class: "p-3", Busy {} } },
                            Some(l) if l.is_empty() => rsx! { div { class: "p-3 text-sm text-zinc-500 dark:text-zinc-400", "No links yet" } },
                            Some(l) => rsx! {
                                for x in l {
                                    {
                                        let id = x["id"].as_str().unwrap_or("").to_string();
                                        let until = match x["expires"].as_f64() { Some(e) => format!("until {}", fmt::when(e)), None => "until the server stops".into() };
                                        rsx! {
                                            div { key: "{id}", class: "flex items-center gap-3 px-3 py-2.5 text-sm",
                                                Dot { state: if x["role"] == "control" { "running" } else { "off" } }
                                                div { class: "min-w-0 flex-1",
                                                    div { if x["role"] == "control" { "Watch and drive" } else { "Watch only" } }
                                                    div { class: "truncate text-xs text-zinc-500 dark:text-zinc-400", "{name(x[\"phone\"].as_str())} · {until}" }
                                                }
                                                button { class: "btn danger-outline xs", onclick: move |_| { let id = id.clone(); spawn(async move { if let Err(e) = api::post("/api/links/revoke", json!({"id": id})).await { toast_err(e) } links.reload(); }); }, "Revoke" }
                                            }
                                        }
                                    }
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}
