//! The hub's building blocks, styled with Tailwind's default palette (style.css). DioxusLabs' headless components
//! (dioxus-primitives) where they run no JavaScript strings through eval and set no inline style, both of which the
//! page's CSP refuses: a toggle group for segmented choices, a collapsible for the device page's folds. Native elements
//! for the rest: a switch button, <dialog> for modals (focus trap and Esc by the browser), <select>, <input
//! type=range>, the popover attribute for menus, CSS tooltips (data-tip). Labels, values, badges and buttons only:
//! explanations go into tooltips.
use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use wasm_bindgen::JsCast;

// ---- icons ----

#[component]
pub fn Icon(name: &'static str, #[props(default)] class: String) -> Element {
    let inner = crate::icons::ICONS.iter().find(|(n, _)| *n == name).map(|(_, s)| *s).unwrap_or("");
    rsx! {
        svg {
            class: "lucide shrink-0 {class}",
            xmlns: "http://www.w3.org/2000/svg",
            width: "24",
            height: "24",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "2",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            dangerous_inner_html: inner,
        }
    }
}

// ---- toasts ----

#[derive(Clone, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub text: String,
    pub kind: &'static str,
}

pub static TOASTS: GlobalSignal<Vec<Toast>> = Signal::global(Vec::new);

/// A short message at the bottom of the page ("", "error", "success", "warning")
pub fn toast_kind(text: impl Into<String>, kind: &'static str) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    TOASTS.write().push(Toast { id, text: text.into(), kind });
    let ms = if kind == "error" { 8000 } else { 3500 };
    dioxus::dioxus_core::spawn_forever(async move {
        gloo_timers::future::TimeoutFuture::new(ms).await;
        TOASTS.write().retain(|t| t.id != id);
    });
}
pub fn toast(text: impl Into<String>) {
    toast_kind(text, "")
}
pub fn toast_err(text: impl std::fmt::Display) {
    toast_kind(text.to_string(), "error")
}

#[component]
pub fn Toasts() -> Element {
    rsx! {
        div { class: "pointer-events-none fixed inset-x-0 bottom-4 z-[80] flex flex-col items-center gap-2 px-4", role: "status",
            for t in TOASTS.read().iter().cloned() {
                div { key: "{t.id}", class: "toast {t.kind}", "{t.text}" }
            }
        }
    }
}

pub fn copy(text: String) {
    spawn(async move {
        if crate::api::copy_text(&text).await { toast("Copied") } else { toast_err("Couldn't copy") }
    });
}

// ---- small pieces ----

// ---- tooltips ----

/// The tooltip showing now: its text, the box of the element it explains, the side it prefers
#[derive(Clone, PartialEq)]
pub struct TipReq {
    pub n: u64,
    pub text: String,
    pub side: &'static str,
    pub at: (f64, f64, f64, f64),
}

pub static TIP: GlobalSignal<Option<TipReq>> = Signal::global(|| None);

/// A tooltip on its children: on hover (after a moment) or keyboard focus, gone on leave, blur or a press. TipLayer
/// draws it.
#[component]
pub fn Tip(#[props(into)] text: String, #[props(default)] side: &'static str, #[props(default)] class: String, children: Element) -> Element {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let mut me = use_signal(|| None::<std::rc::Rc<MountedData>>);
    // which of this Tip's showings is current (a leave cancels a pending show)
    let mut mine = use_signal(|| 0u64);
    // focus that came from a press (a click focuses a button too): no tooltip for it
    let mut pressed = use_signal(|| false);
    // gone with its element (or a re-render without text): its tooltip too
    use_drop(move || {
        if TIP.peek().as_ref().is_some_and(|t| t.n == *mine.peek()) {
            *TIP.write() = None;
        }
    });
    if text.is_empty() {
        return rsx! { span { class: "{class}", {children} } };
    }
    let mut open = move |text: String, delay: u32| {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        mine.set(n);
        spawn(async move {
            if delay > 0 {
                gloo_timers::future::TimeoutFuture::new(delay).await;
            }
            let Some(m) = me.peek().clone() else { return };
            let Ok(r) = m.get_client_rect().await else { return };
            if *mine.peek() == n {
                *TIP.write() = Some(TipReq { n, text, side, at: (r.origin.x, r.origin.y, r.size.width, r.size.height) });
            }
        });
    };
    let mut close = move || {
        let n = *mine.peek();
        mine.set(0);
        if TIP.peek().as_ref().is_some_and(|t| t.n == n) {
            *TIP.write() = None;
        }
    };
    let (t1, t2) = (text.clone(), text.clone());
    rsx! {
        span { class: "{class}", "data-tip": "{text}",
            onmounted: move |e| me.set(Some(e.data())),
            onmouseenter: move |_| open(t1.clone(), 350),
            onmouseleave: move |_| close(),
            onfocusin: move |_| if !pressed() { open(t2.clone(), 0) },
            onfocusout: move |_| { pressed.set(false); close() },
            onmousedown: move |_| { pressed.set(true); close() },
            {children}
        }
    }
}

/// What a tooltip must not cover: the device screens
fn screens() -> Vec<(f64, f64, f64, f64)> {
    let Some(list) = crate::api::window().document().and_then(|d| d.query_selector_all("canvas.screen, canvas.pairscreen, canvas.duo3d").ok()) else { return vec![] };
    (0..list.length())
        .filter_map(|i| list.item(i).and_then(|n| n.dyn_into::<web_sys::Element>().ok()))
        .map(|e| e.get_bounding_client_rect())
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
        .map(|r| (r.left(), r.top(), r.width(), r.height()))
        .collect()
}

/// Where a tooltip of size `(w, h)` goes for an element at `t` in a `vw` × `vh` window: on its preferred side, else
/// another one, inside the window, never over a `screen`, over the element itself only when nothing else is free.
pub fn place(t: (f64, f64, f64, f64), (w, h): (f64, f64), (vw, vh): (f64, f64), side: &str, screens: &[(f64, f64, f64, f64)]) -> Option<(f64, f64)> {
    const GAP: f64 = 6.0;
    const EDGE: f64 = 8.0;
    let hits = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
    let cx = |x: f64| x.max(EDGE).min((vw - EDGE - w).max(EDGE));
    let cy = |y: f64| y.max(EDGE).min((vh - EDGE - h).max(EDGE));
    let (tx, ty, tw, th) = t;
    let at = |s: &str| -> Option<(f64, f64, f64, f64)> {
        let (x, y, fits) = match s {
            "top" => (tx + tw / 2.0 - w / 2.0, ty - GAP - h, ty - GAP - h >= EDGE),
            "bottom" => (tx + tw / 2.0 - w / 2.0, ty + th + GAP, ty + th + GAP + h <= vh - EDGE),
            "left" => (tx - GAP - w, ty + th / 2.0 - h / 2.0, tx - GAP - w >= EDGE),
            _ => (tx + tw + GAP, ty + th / 2.0 - h / 2.0, tx + tw + GAP + w <= vw - EDGE),
        };
        fits.then(|| (cx(x), cy(y), w, h))
    };
    let order: &[&str] = match side {
        "left" => &["left", "right", "top", "bottom"],
        "right" => &["right", "left", "top", "bottom"],
        "bottom" => &["bottom", "top", "right", "left"],
        _ => &["top", "bottom", "right", "left"],
    };
    let free = |r: &(f64, f64, f64, f64)| !screens.iter().any(|s| hits(*r, *s));
    order
        .iter()
        .filter_map(|s| at(s))
        .find(|r| free(r) && !hits(*r, t))
        .or_else(|| order.iter().filter_map(|s| at(s)).find(free))
        .map(|r| (r.0, r.1))
}

/// The one tooltip box (Tip asks for it): measured where it can't be seen, then placed
#[component]
pub fn TipLayer() -> Element {
    let req = TIP.read().clone();
    let Some(req) = req else { return rsx! {} };
    rsx! { TipBox { key: "{req.n}", req } }
}

#[component]
fn TipBox(req: TipReq) -> Element {
    let mut pos = use_signal(|| None::<(f64, f64)>);
    let w = crate::api::window();
    let vw = w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1024.0);
    let vh = w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(768.0);
    let (left, top, vis) = match pos() { Some((x, y)) => (format!("{x}px"), format!("{y}px"), "visible"), None => ("0px".into(), "0px".into(), "hidden") };
    let side = req.side;
    let at = req.at;
    rsx! {
        div { id: "x86sim-tip", class: "tip", role: "tooltip",
            left, top, visibility: vis, max_width: "{(vw - 16.0).min(320.0)}px",
            onmounted: move |e| {
                spawn(async move {
                    let Ok(r) = e.data().get_client_rect().await else { return };
                    match place(at, (r.size.width, r.size.height), (vw, vh), side, &screens()) {
                        Some(p) => pos.set(Some(p)),
                        // nowhere free of a screen: no tooltip
                        None => *TIP.write() = None,
                    }
                });
            },
            "{req.text}"
        }
    }
}

#[component]
pub fn Dot(#[props(into)] state: String, #[props(default)] class: String) -> Element {
    let c = match state.as_str() {
        "running" => "bg-green-600 dark:bg-green-500",
        "starting" | "stopping" => "bg-amber-500 animate-pulse",
        "failed" => "bg-red-600 dark:bg-red-500",
        _ => "bg-zinc-500/40 dark:bg-zinc-400/40",
    };
    rsx! { span { class: "inline-block size-2 shrink-0 rounded-full {c} {class}" } }
}

#[component]
pub fn DeviceState(#[props(into)] state: String) -> Element {
    let l = crate::fmt::state_label(&state);
    rsx! { span { class: "inline-flex items-center gap-1.5 text-xs text-zinc-500 dark:text-zinc-400", Dot { state: state.clone() } "{l}" } }
}

#[component]
pub fn Badge(#[props(into)] tone: String, #[props(default, into)] tip: String, children: Element) -> Element {
    rsx! { Tip { text: tip, span { class: "badge {tone}", {children} } } }
}

#[component]
pub fn Busy(#[props(default, into)] text: String) -> Element {
    rsx! {
        span { class: "inline-flex items-center gap-2 text-sm text-zinc-500 dark:text-zinc-400",
            Icon { name: "refresh-cw", class: "size-4 animate-spin" }
            "{text}"
        }
    }
}

/// A progress bar: a fraction 0–1, or indeterminate
#[component]
pub fn Bar(value: Option<f64>, #[props(default)] class: String) -> Element {
    match value {
        Some(v) => {
            let w = format!("{:.1}%", (v.clamp(0.0, 1.0) * 100.0));
            rsx! { div { class: "h-1.5 w-full overflow-hidden rounded-full bg-zinc-200 dark:bg-zinc-700 {class}", role: "progressbar", div { class: "h-full rounded-full bg-zinc-900 dark:bg-zinc-50 transition-[width]", width: "{w}" } } }
        }
        None => rsx! { div { class: "h-1.5 w-full overflow-hidden rounded-full bg-zinc-200 dark:bg-zinc-700 {class}", role: "progressbar", div { class: "h-full w-1/3 animate-pulse rounded-full bg-zinc-900 dark:bg-zinc-50" } } },
    }
}

#[component]
pub fn KV(#[props(into)] k: String, #[props(into)] v: String, #[props(default, into)] tip: String, #[props(default)] mono: bool, #[props(default)] class: String) -> Element {
    let m = if mono { "font-mono select-all" } else { "" };
    rsx! {
        div { class: "flex items-baseline gap-3 text-xs",
            span { class: "w-24 shrink-0 text-zinc-500 dark:text-zinc-400", "{k}" }
            Tip { text: tip, class: "min-w-0 flex-1 truncate {m} {class}", "{v}" }
        }
    }
}

#[component]
pub fn ErrorLine(#[props(into)] text: String, action: Option<Element>) -> Element {
    rsx! { div { class: "flex flex-wrap items-center gap-2 text-xs text-red-700 dark:text-red-400", span { class: "min-w-0 flex-1 break-words", "{text}" } {action} } }
}

#[component]
pub fn Empty(#[props(into)] text: String) -> Element {
    rsx! { div { class: "px-4 py-8 text-center text-sm text-zinc-500 dark:text-zinc-400", "{text}" } }
}

// ---- layout ----

#[component]
pub fn Page(#[props(default)] wide: bool, children: Element) -> Element {
    let w = if wide { "max-w-7xl" } else { "max-w-4xl" };
    rsx! { div { class: "mx-auto w-full {w} px-4 py-6 sm:px-6", {children} } }
}

#[component]
pub fn PageHeader(#[props(into)] title: String, #[props(default, into)] sub: String, children: Element) -> Element {
    rsx! {
        div { class: "mb-5 flex flex-wrap items-center gap-3",
            h1 { class: "text-xl font-semibold tracking-tight", "{title}" }
            if !sub.is_empty() { span { class: "text-sm text-zinc-500 dark:text-zinc-400", "{sub}" } }
            div { class: "grow" }
            div { class: "flex flex-wrap items-center gap-2", {children} }
        }
    }
}

/// A titled group of rows in one card
#[component]
pub fn Section(#[props(default, into)] title: String, actions: Option<Element>, children: Element) -> Element {
    rsx! {
        section { class: "mb-6",
            if !title.is_empty() || actions.is_some() {
                div { class: "mb-2 flex min-h-8 flex-wrap items-center gap-2",
                    if !title.is_empty() { h2 { class: "text-sm font-medium text-zinc-500 dark:text-zinc-400", "{title}" } }
                    div { class: "grow" }
                    {actions}
                }
            }
            div { class: "card divide-y", {children} }
        }
    }
}

/// A list row: an icon tile, a title and a detail line, trailing controls; `below` under them
#[component]
pub fn Row(
    #[props(default)] icon: &'static str,
    #[props(into)] title: String,
    #[props(default, into)] detail: String,
    #[props(default, into)] tip: String,
    trailing: Option<Element>,
    below: Option<Element>,
) -> Element {
    rsx! {
        div { class: "px-4 py-3",
            div { class: "flex items-center gap-3",
                if !icon.is_empty() {
                    div { class: "grid size-8 shrink-0 place-items-center rounded-lg border bg-zinc-100 dark:bg-zinc-800 text-zinc-500 dark:text-zinc-400", Icon { name: icon, class: "size-4" } }
                }
                Tip { text: tip, class: "min-w-0 flex-1",
                    div { class: "truncate text-sm font-medium", "{title}" }
                    if !detail.is_empty() { div { class: "truncate text-xs text-zinc-500 dark:text-zinc-400", "{detail}" } }
                }
                if let Some(t) = trailing { div { class: "flex shrink-0 flex-wrap items-center justify-end gap-2", {t} } }
            }
            if let Some(b) = below { div { class: if icon.is_empty() { "mt-2" } else { "mt-2 sm:ps-11" }, {b} } }
        }
    }
}

/// A label and its control on one line (settings forms)
#[component]
pub fn FormRow(#[props(into)] label: String, #[props(default, into)] tip: String, children: Element) -> Element {
    rsx! {
        div { class: "flex min-h-12 flex-wrap items-center gap-x-4 gap-y-2 px-4 py-2.5",
            Tip { text: tip, class: "min-w-40 flex-1 text-sm", "{label}" }
            div { class: "flex flex-wrap items-center justify-end gap-2", {children} }
        }
    }
}

// ---- controls ----

/// A choice of a few values as one segmented row (DioxusLabs' toggle group, one pressed): (value, label, tooltip)
#[component]
pub fn Seg(items: Vec<(String, String, String)>, #[props(into)] value: String, onchange: EventHandler<String>, #[props(default)] disabled: bool, #[props(default, into)] label: String) -> Element {
    use dioxus_primitives::toggle_group::{ToggleGroup, ToggleItem};
    let cur = items.iter().position(|(v, _, _)| *v == value);
    let pressed: Option<std::collections::HashSet<usize>> = Some(cur.into_iter().collect());
    let values: Vec<String> = items.iter().map(|(v, _, _)| v.clone()).collect();
    let cls = if disabled { "seg opacity-60" } else { "seg" };
    rsx! {
        ToggleGroup { class: cls, "aria-label": "{label}", horizontal: true, disabled, pressed,
            on_pressed_change: move |set: std::collections::HashSet<usize>| {
                // one stays pressed: a click on the pressed one changes nothing
                if let Some(i) = set.into_iter().find(|i| Some(*i) != cur) {
                    if let Some(v) = values.get(i) { onchange.call(v.clone()) }
                }
            },
            for (i, (v, l, tip)) in items.into_iter().enumerate() {
                Tip { key: "{v}", text: tip,
                    ToggleItem { index: i, disabled, "{l}" }
                }
            }
        }
    }
}

/// Items for Seg from (value, label) pairs
pub fn seg_items(v: &[(&str, &str)]) -> Vec<(String, String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string(), String::new())).collect()
}

#[derive(Clone, PartialEq, Default)]
pub struct PickItem {
    pub value: String,
    pub label: String,
    pub disabled: bool,
    pub group: String,
    pub title: String,
}

impl PickItem {
    pub fn new(v: impl Into<String>, l: impl Into<String>) -> PickItem {
        PickItem { value: v.into(), label: l.into(), ..Default::default() }
    }
}

/// A drop-down (native <select>); a run of items with one group gets a heading
#[component]
pub fn Pick(items: Vec<PickItem>, #[props(into)] value: String, onchange: EventHandler<String>, #[props(default)] disabled: bool, #[props(default, into)] label: String, #[props(default, into)] placeholder: String, #[props(default)] class: String) -> Element {
    let mut groups: Vec<(String, Vec<PickItem>)> = vec![];
    for i in items.iter().cloned() {
        match groups.last_mut() {
            Some((g, v)) if *g == i.group => v.push(i),
            _ => groups.push((i.group.clone(), vec![i])),
        }
    }
    let known = items.iter().any(|i| i.value == value);
    rsx! {
        select { class: "select {class}", disabled, "aria-label": "{label}",
            onchange: move |e| onchange.call(e.value()),
            if !known { option { value: "{value}", selected: true, disabled: true, if placeholder.is_empty() { "{value}" } else { "{placeholder}" } } }
            for (g, list) in groups {
                if g.is_empty() {
                    for i in list { option { key: "{i.value}", value: "{i.value}", selected: i.value == value, disabled: i.disabled, title: "{i.title}", "{i.label}" } }
                } else {
                    optgroup { label: "{g}",
                        for i in list { option { key: "{i.value}", value: "{i.value}", selected: i.value == value, disabled: i.disabled, title: "{i.title}", "{i.label}" } }
                    }
                }
            }
        }
    }
}

/// An on/off switch (a button with role switch: DioxusLabs' switch sets an inline style, which the CSP refuses)
#[component]
pub fn Switch(checked: bool, onchange: EventHandler<bool>, #[props(default)] disabled: bool, #[props(default, into)] label: String) -> Element {
    rsx! {
        button { class: "switch", r#type: "button", role: "switch", "aria-checked": "{checked}", "aria-label": "{label}", disabled,
            "data-state": if checked { "checked" } else { "unchecked" },
            onclick: move |_| onchange.call(!checked),
            span { class: "switch-thumb" }
        }
    }
}

/// A range slider; `onchange` when let go
#[component]
pub fn Range(min: f64, max: f64, #[props(default = 1.0)] step: f64, value: f64, oninput: Option<EventHandler<f64>>, onchange: EventHandler<f64>, #[props(default)] disabled: bool, #[props(default, into)] label: String, #[props(default)] class: String) -> Element {
    rsx! {
        input { class: "range {class}", r#type: "range", min: "{min}", max: "{max}", step: "{step}", value: "{value}", disabled, "aria-label": "{label}",
            oninput: move |e| if let (Some(f), Ok(v)) = (oninput, e.value().parse::<f64>()) { f.call(v) },
            onchange: move |e| if let Ok(v) = e.value().parse::<f64>() { onchange.call(v) },
        }
    }
}

// ---- folds ----

fn folds_get(id: &str) -> Option<bool> {
    let s = crate::api::window().local_storage().ok()??;
    let v: serde_json::Value = serde_json::from_str(&s.get_item("x86sim.folds").ok()??).ok()?;
    v[id].as_bool()
}
fn folds_set(id: &str, open: bool) {
    let Some(s) = crate::api::window().local_storage().ok().flatten() else { return };
    let mut v: serde_json::Value = s.get_item("x86sim.folds").ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::json!({}));
    v[id] = serde_json::Value::Bool(open);
    let _ = s.set_item("x86sim.folds", &v.to_string());
}

/// A fold of the device page's side panel (DioxusLabs' collapsible): open or closed as it was left (this browser); its
/// body is only there while it is open. Its summary shows beside the title while closed (`always`: open too).
#[component]
pub fn Fold(
    id: &'static str,
    #[props(into)] title: String,
    #[props(default, into)] summary: String,
    /// the summary's tooltip
    #[props(default, into)]
    summary_tip: String,
    /// the summary shows while open too (the log's line count)
    #[props(default)]
    always: bool,
    #[props(default)] default_open: bool,
    onopen: Option<EventHandler<bool>>,
    children: Element,
) -> Element {
    use dioxus_primitives::collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
    let mut open = use_signal(|| folds_get(id).unwrap_or(default_open));
    use_effect(move || {
        if let Some(f) = onopen {
            f.call(open());
        }
    });
    let chev = if open() { "rotate-90" } else { "" };
    rsx! {
        Collapsible { class: "fold border-b", "data-fold": id, open: Some(open()),
            on_open_change: move |v: bool| { open.set(v); folds_set(id, v); },
            CollapsibleTrigger { class: "flex w-full cursor-pointer items-center gap-2 px-4 py-2.5 text-left text-sm font-medium outline-none hover:bg-zinc-100 focus-visible:bg-zinc-100 dark:hover:bg-zinc-800/60 dark:focus-visible:bg-zinc-800",
                Icon { name: "chevron-right", class: "size-4 text-zinc-500 transition-transform dark:text-zinc-400 {chev}" }
                span { class: "shrink-0", "{title}" }
                span { class: "min-w-0 flex-1 text-right text-xs font-normal text-zinc-500 dark:text-zinc-400", "data-fold-sum": "1",
                    if always || !open() { Tip { text: summary_tip.clone(), class: "block truncate", "{summary}" } }
                }
            }
            if open() { CollapsibleContent { class: "flex flex-col gap-3 px-4 pt-1 pb-4", {children} } }
        }
    }
}

// ---- dialogs and menus ----

/// A modal <dialog>: opened when mounted, `onclose` when it closes (Esc, a click on the backdrop, or the parent
/// dropping it). `busy` keeps it open.
#[component]
pub fn Modal(#[props(into)] title: String, onclose: EventHandler<()>, #[props(default)] wide: bool, #[props(default)] busy: bool, children: Element, footer: Option<Element>) -> Element {
    let cls = if wide { "modal wide" } else { "modal" };
    rsx! {
        dialog { class: cls,
            onmounted: move |e| {
                let el = e.as_web_event();
                if let Ok(d) = el.dyn_into::<web_sys::HtmlDialogElement>() {
                    let _ = d.show_modal();
                }
            },
            // Esc: the parent drops the dialog (the browser doesn't close it on its own)
            oncancel: move |e| { e.prevent_default(); if !busy { onclose.call(()) } },
            onkeydown: move |e| if e.key() == Key::Escape { e.prevent_default(); e.stop_propagation(); if !busy { onclose.call(()) } },
            onclick: move |e| {
                // a click on the backdrop (the dialog element itself, outside its box) closes it
                if busy { return; }
                if let Some(d) = e.as_web_event().target().and_then(|t| t.dyn_into::<web_sys::HtmlDialogElement>().ok()) {
                    let r = d.get_bounding_client_rect();
                    let (x, y) = (e.client_coordinates().x, e.client_coordinates().y);
                    if x < r.left() || x > r.right() || y < r.top() || y > r.bottom() { onclose.call(()); }
                }
            },
            div { class: "flex items-center gap-2 px-5 pt-5 pb-2",
                h2 { class: "flex-1 text-base font-semibold", "{title}" }
                button { class: "btn ghost icon-sm", r#type: "button", "aria-label": "Close", disabled: busy,
                    onclick: move |_| onclose.call(()),
                    Icon { name: "x" }
                }
            }
            div { class: "px-5 py-2", {children} }
            if let Some(f) = footer { div { class: "flex flex-wrap items-center justify-end gap-2 px-5 pt-2 pb-5", {f} } }
        }
    }
}

/// Places a popover menu under its button (the popover API shows it on the button's click)
pub fn place_menu(menu_id: &str, x: f64, y: f64) {
    let Some(doc) = crate::api::window().document() else { return };
    let Some(m) = doc.get_element_by_id(menu_id) else { return };
    let m: web_sys::HtmlElement = m.unchecked_into();
    let vw = crate::api::window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1200.0);
    let s = m.style();
    let _ = s.set_property("position", "fixed");
    let _ = s.set_property("top", &format!("{}px", y + 4.0));
    let _ = s.set_property("left", &format!("{}px", (x - 180.0).clamp(8.0, vw - 200.0)));
}

/// Shows a popover menu at a point (a right click), kept inside the window
pub fn show_menu_at(menu_id: &str, x: f64, y: f64) {
    let Some(doc) = crate::api::window().document() else { return };
    let Some(m) = doc.get_element_by_id(menu_id) else { return };
    let m: web_sys::HtmlElement = m.unchecked_into();
    let _ = m.show_popover();
    let w = crate::api::window();
    let vw = w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1200.0);
    let vh = w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(800.0);
    let r = m.get_bounding_client_rect();
    let s = m.style();
    let _ = s.set_property("position", "fixed");
    let _ = s.set_property("left", &format!("{}px", x.min(vw - r.width() - 8.0).max(8.0)));
    let _ = s.set_property("top", &format!("{}px", y.min(vh - r.height() - 8.0).max(8.0)));
}

pub fn hide_menu(menu_id: &str) {
    if let Some(m) = crate::api::window().document().and_then(|d| d.get_element_by_id(menu_id)) {
        let _ = m.unchecked_into::<web_sys::HtmlElement>().hide_popover();
    }
}
