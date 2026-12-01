//! One device: its screen (js/engine.js, constructed here with the elements this renders) with the tool column beside
//! it (the hardware buttons by platform, the device's actions, then the page's own tools), the paired device beside it
//! (js/pairview.js), the Accessibility Inspector's layer over the screen, and the side panel of folds (panels.rs).
mod panels;

use crate::api::{self, Phone};
use crate::fmt;
use crate::hub;
use crate::ui::*;
use dioxus::prelude::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

/// The open screen's engine (engine.js), for the panels
#[derive(Clone)]
pub struct Engine(pub JsValue);

impl PartialEq for Engine {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0
    }
}

impl Engine {
    fn get(&self, k: &str) -> JsValue {
        js_sys::Reflect::get(&self.0, &k.into()).unwrap_or(JsValue::UNDEFINED)
    }
    fn call(&self, m: &str, args: &[JsValue]) -> JsValue {
        let f: Option<js_sys::Function> = self.get(m).dyn_into().ok();
        let a = js_sys::Array::new();
        for x in args {
            a.push(x);
        }
        f.and_then(|f| f.apply(&self.0, &a).ok()).unwrap_or(JsValue::UNDEFINED)
    }
    pub fn send(&self, v: Value) {
        if let Ok(o) = js_sys::JSON::parse(&v.to_string()) {
            self.call("send", &[o]);
        }
    }
    pub fn num(&self, k: &str) -> f64 {
        self.get(k).as_f64().unwrap_or(0.0)
    }
    pub fn flag(&self, k: &str) -> bool {
        self.get(k).is_truthy()
    }
    pub fn text(&self, k: &str) -> String {
        self.get(k).as_string().unwrap_or_default()
    }
    pub fn act(&self, m: &str) {
        self.call(m, &[]);
    }
    pub fn act1(&self, m: &str, a: JsValue) {
        self.call(m, &[a]);
    }
}

/// What the device's page shares with its panels
#[derive(Clone, Copy)]
pub struct View {
    pub id: Signal<String>,
    pub engine: Signal<Option<Engine>>,
    pub hello: Signal<Value>,
    pub state: Signal<Value>,
    pub stats: Signal<String>,
    pub sound: Signal<bool>,
    pub mic: Signal<bool>,
    pub rec: Signal<bool>,
    /// the Accessibility Inspector's layer over the screen (panels.rs AxPanel fills it)
    pub ax: Signal<panels::AxLayer>,
    pub ax_pick: Signal<Option<(f64, f64, bool)>>,
}

fn el(id: &str) -> Option<web_sys::HtmlElement> {
    api::window().document()?.get_element_by_id(id)?.dyn_into().ok()
}

fn json_of(v: &JsValue) -> Value {
    js_sys::JSON::stringify(v).ok().and_then(|s| s.as_string()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// The header's device part: back to all devices, name, model and OS, state; Start / Restart / Stop
#[component]
pub fn PhoneHeader(id: String) -> Element {
    let h = hub();
    let p = h.phone(&id);
    let name = p.as_ref().map(|p| p.name.clone()).unwrap_or(id.clone());
    let sub = p.as_ref().map(|p| format!("{} · {}", p.model, p.os)).unwrap_or_default();
    let st = p.as_ref().map(|p| p.state.clone()).unwrap_or_default();
    let control = h.control();
    let pp = p.clone();
    let power = move |what: &'static str| {
        let Some(p) = pp.clone() else { return };
        spawn(async move { crate::pages::devices::power(p, what).await });
    };
    let pair_apply = { let id = id.clone(); move |_| { let id = id.clone(); spawn(async move {
        match api::post(&api::phone_path(&id, "pair_apply"), json!({})).await {
            Ok(r) => toast(match r["restarting"].as_array().filter(|a| !a.is_empty()) { Some(a) => format!("Restarting {}…", a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")), None => "Done".into() }),
            Err(e) => toast_err(e),
        }
        hub().reload();
    }); } };
    let needs = p.as_ref().is_some_and(|p| p.needs_restart);
    let pending = p.as_ref().is_some_and(|p| p.pair_pending) && h.me.read().phone.is_none();
    rsx! {
        div { class: "flex min-w-0 flex-1 items-center gap-2",
            Tip { text: "All devices", side: "bottom", a { href: "#/", class: "flex items-center text-sm text-zinc-500 dark:text-zinc-400 hover:text-zinc-950 dark:hover:text-zinc-50", Icon { name: "chevron-left", class: "size-4" } span { class: "hidden sm:inline", "Devices" } } }
            span { class: "text-zinc-500 dark:text-zinc-400", "/" }
            span { class: "truncate text-sm font-semibold", "{name}" }
            span { class: "hidden truncate text-xs text-zinc-500 dark:text-zinc-400 md:inline", "{sub}" }
            if !st.is_empty() { DeviceState { state: st.clone() } }
            if needs { Badge { tone: "warning", tip: "Feature or start settings changed since this device started", "Restart to apply" } }
        }
        if control {
            {
            let (pw1, pw2, pw3) = (power.clone(), power.clone(), power.clone());
            rsx! {
            div { class: "flex items-center gap-2",
                if st == "off" && p.as_ref().is_some_and(|p| p.installed) { button { class: "btn sm", onclick: move |_| pw1("start"), "Start" } }
                if st == "running" && pending { Tip { text: "Pairing changed since this device started", side: "bottom", button { class: "btn sm", onclick: pair_apply, "Restart to apply" } } }
                else if st == "running" { Tip { text: if needs { "Feature or start settings changed since this device started" } else { "Stop and start again" }, side: "bottom", button { class: if needs { "btn sm" } else { "btn outline sm" }, onclick: move |_| pw2("restart"), if needs { "Restart to apply" } else { "Restart" } } } }
                if st == "running" || st == "starting" { button { class: "btn outline sm", onclick: move |_| pw3("stop"), "Stop" } }
            }
            }
            }
        }
    }
}

#[component]
pub fn PhoneView(id: String) -> Element {
    let h = hub();
    let control = h.control();
    let owner = h.owner();
    let phone = h.phone(&id);
    let pid = phone.as_ref().map(|p| p.id.clone()).unwrap_or(id.clone());
    let view = use_context_provider(|| View {
        id: Signal::new(pid.clone()),
        engine: Signal::new(None),
        hello: Signal::new(Value::Null),
        state: Signal::new(Value::Null),
        stats: Signal::new(String::new()),
        sound: Signal::new(false),
        mic: Signal::new(false),
        rec: Signal::new(false),
        ax: Signal::new(panels::AxLayer::default()),
        ax_pick: Signal::new(None),
    });
    let View { mut engine, hello, state, stats, sound, mic, rec, .. } = view;
    let pair_slot: Rc<RefCell<JsValue>> = use_hook(|| Rc::new(RefCell::new(JsValue::NULL)));
    let mut pointer = use_signal(|| false);
    let mut paste = use_signal(|| false);
    // the engine, once the elements are there; closed with the page
    let ps = pair_slot.clone();
    let id_for = pid.clone();
    use_effect(move || {
        if engine.peek().is_some() {
            return;
        }
        let (Some(canvas), Some(wrap), Some(dots), Some(overlay), Some(stage)) = (el("dv-screen"), el("dv-wrap"), el("dv-dots"), el("dv-overlay"), el("dv-stage")) else { return };
        let o = js_sys::Object::new();
        let set = |k: &str, v: &JsValue| { let _ = js_sys::Reflect::set(&o, &k.into(), v); };
        set("id", &id_for.clone().into());
        set("control", &control.into());
        set("canvas", &canvas);
        set("wrap", &wrap);
        set("dots", &dots);
        set("overlay", &overlay);
        set("stage", &stage);
        let cb = |f: Box<dyn Fn(JsValue)>| { let c = Closure::<dyn Fn(JsValue)>::new(f); let v = c.as_ref().clone(); c.forget(); v };
        set("toolsWidth", &{ let c = Closure::<dyn Fn() -> f64>::new(|| el("dv-tools").map(|t| t.offset_width() as f64).unwrap_or(0.0)); let v = c.as_ref().clone(); c.forget(); v });
        let ps2 = ps.clone();
        set("pair", &{ let c = Closure::<dyn Fn() -> JsValue>::new(move || ps2.borrow().clone()); let v = c.as_ref().clone(); c.forget(); v });
        set("onHello", &cb(Box::new(move |v| { let j = json_of(&v); if let Some(n) = j["name"].as_str() { api::window().document().map(|d| d.set_title(&format!("{n} · x86Sim"))); } let mut hh = hello; hh.set(j); })));
        set("onState", &cb(Box::new(move |v| { let mut s = state; s.set(json_of(&v)) })));
        set("onStats", &cb(Box::new(move |v| { let mut s = stats; s.set(v.as_string().unwrap_or_default()) })));
        set("onAudio", &{ let c = Closure::<dyn Fn(bool, bool)>::new(move |s, m| { let (mut a, mut b) = (sound, mic); a.set(s); b.set(m); }); let v = c.as_ref().clone(); c.forget(); v });
        set("onRec", &cb(Box::new(move |v| { let mut r = rec; r.set(v.is_truthy()) })));
        set("toast", &cb(Box::new(move |v| toast(v.as_string().unwrap_or_default()))));
        let Ok(ctor) = js_sys::Reflect::get(&api::window(), &"X86simEngine".into()).and_then(|c| c.dyn_into::<js_sys::Function>()) else { return toast_err("engine.js is missing") };
        let args = js_sys::Array::of1(&o);
        match js_sys::Reflect::construct(&ctor, &args) {
            Ok(e) => engine.set(Some(Engine(e))),
            Err(_) => toast_err("Couldn't start the screen"),
        }
    });
    use_drop(move || {
        if let Some(e) = engine.peek().clone() {
            e.act("close");
        }
        api::window().document().map(|d| d.set_title("x86Sim"));
    });
    // the device list's facts for the engine's sizing (screen, corner, the pair's points)
    let ph = phone.clone();
    use_effect(move || {
        if let (Some(e), Some(p)) = (engine.read().clone(), ph.clone()) {
            if let Ok(o) = js_sys::JSON::parse(&serde_json::to_string(&p).unwrap_or_default()) {
                e.act1("setPhone", o);
            }
        }
    });
    let hl = hello();
    let platform = hl["platform"].as_str().map(String::from).or(phone.as_ref().map(|p| p.platform.clone())).unwrap_or_default();
    let peer = phone.as_ref().and_then(|p| p.pair.as_ref()).and_then(|pr| pr.peer.clone()).and_then(|id| h.phone(&id));
    let send = move |v: Value| if let Some(e) = engine.peek().clone() { e.send(v) };
    let hold = move |n: &'static str, icon: &'static str, title: &'static str| rsx! { Tool { icon, title, down: move |_| send(json!({"t": "button", "n": n, "d": true})), up: Some(EventHandler::new(move |_| send(json!({"t": "button", "n": n, "d": false})))) } };
    let mut tools: Vec<Element> = vec![];
    if control && !platform.is_empty() {
        match platform.as_str() {
            "tvos" => tools.extend([hold("tv", "tv", "TV / home (F1)"), hold("volup", "volume-2", "Volume up"), hold("voldown", "volume-1", "Volume down"), hold("mute", "bell-off", "Mute"), hold("siri", "mic", "Siri"), hold("menu", "arrow-left", "Back (Esc)"), hold("playpause", "play", "Play / Pause")]),
            "watchos" | "xros" => {
                tools.push(hold("home", "circle-dot", "Digital Crown: press"));
                tools.push(rsx! { Tool { icon: "chevron-up", title: "Digital Crown: turn up", down: move |_| send(json!({"t": "crown", "d": -120})) } });
                tools.push(rsx! { Tool { icon: "chevron-down", title: "Digital Crown: turn down", down: move |_| send(json!({"t": "crown", "d": 120})) } });
                tools.push(hold("side", "lock", if platform == "xros" { "Top button" } else { "Side button" }));
            }
            _ => {
                tools.extend([hold("home", "house", "Home (F1)"), hold("lock", "lock", "Lock: the side button (F2)"), hold("volup", "volume-2", "Volume up (F3)"), hold("voldown", "volume-1", "Volume down (F4)"), hold("siri", "mic", "Siri"), hold("action", "zap", "Action button")]);
                tools.push(rsx! { Tool { icon: "layout-grid", title: "App Switcher", down: move |_| send(json!({"t": "sys", "a": "app_switcher"})) } });
            }
        }
        tools.push(rsx! { div { class: "my-1 h-px w-6 bg-zinc-200 dark:bg-zinc-800" } });
        if platform == "ios" {
            tools.push(rsx! { Tool { icon: "rotate-ccw", title: "Rotate left", down: move |_| send(json!({"t": "rotate", "dir": "left"})) } });
            tools.push(rsx! { Tool { icon: "rotate-cw", title: "Rotate right", down: move |_| send(json!({"t": "rotate", "dir": "right"})) } });
            tools.push(rsx! { Tool { icon: "vibrate", title: "Shake", down: move |_| send(json!({"t": "shake"})) } });
            if hl["ipad"] == true || phone.as_ref().is_some_and(|p| p.ipad) {
                tools.push(rsx! { Tool { icon: "mouse-pointer-2", title: "Pointer capture: the mouse drives the iPad's pointer", on: pointer(), down: move |_| { let v = !pointer(); pointer.set(v); if let Some(e) = engine.peek().clone() { e.act1("setPointer", v.into()) } } } });
            }
        }
        if platform == "watchos" {
            tools.push(rsx! { Tool { icon: "hand", title: "Double tap (hand gesture)", down: move |_| send(json!({"t": "sys", "a": "double_tap"})) } });
            tools.push(rsx! { Tool { icon: "waves-horizontal", title: "Wrist flick (hand gesture)", down: move |_| send(json!({"t": "sys", "a": "wrist_flick"})) } });
        }
        tools.push(rsx! { Tool { icon: "keyboard", title: "Type text into the device (Ctrl+V pastes)", down: move |_| paste.set(true) } });
    }
    tools.push(rsx! { div { class: "my-1 h-px w-6 bg-zinc-200 dark:bg-zinc-800" } });
    if owner {
        let i2 = pid.clone();
        tools.push(rsx! { Tool { icon: "share-2", title: "Share this device", down: move |_| { let mut s = hub().share; s.set(Some(Some(i2.clone()))); } } });
    }
    let snd_icon: &'static str = if sound() { "volume" } else { "volume-x" };
    let rec_icon: &'static str = if rec() { "square" } else { "circle" };
    tools.push(rsx! { Tool { icon: snd_icon, on: sound(), title: "The device's sound in this browser", down: move |_| if let Some(e) = engine.peek().clone() { if e.flag("soundOn") { e.act("soundStop") } else { e.act("soundStart") } } } });
    tools.push(rsx! { Tool { icon: rec_icon, on: rec(), title: "Record the screen to a video file", down: move |_| if let Some(e) = engine.peek().clone() { e.act("toggleRec") } } });
    let shot = api::with_token(&api::phone_path(&pid, "screenshot.png"));
    let marks = api::with_token(&format!("{}?marks=all", api::phone_path(&pid, "screenshot.png")));
    tools.push(rsx! { Tip { text: "Screenshot (PNG)", side: "left", a { class: "btn ghost icon-sm text-zinc-500 dark:text-zinc-400", href: "{shot}", download: "", "aria-label": "Screenshot (PNG)", Icon { name: "camera" } } } });
    tools.push(rsx! { Tip { text: "Screenshot with every element's @ref", side: "left", a { class: "btn ghost icon-sm text-zinc-500 dark:text-zinc-400", href: "{marks}", download: "", "aria-label": "Screenshot with marks", Icon { name: "scan-text" } } } });
    let screen_cls = if control { "screen" } else { "screen readonly" };
    let tabindex = if control { "0" } else { "-1" };
    let ax = view.ax.read().clone();
    let mut pick = view.ax_pick;
    let ax_hidden = !ax.live && ax.boxes.is_empty();
    rsx! {
        div { class: "flex h-full flex-col lg:flex-row",
            div { id: "dv-stage", class: "relative flex h-[72dvh] min-h-0 min-w-0 shrink-0 items-center justify-center gap-3.5 bg-zinc-100 dark:bg-zinc-900 p-2 lg:h-auto lg:flex-1",
                if let Some(p) = peer.clone().filter(|p| p.platform == "watchos") { PairBox { key: "{p.id}", partner: p, control, slot: pair_slot.clone(), first: true } }
                div { id: "dv-wrap", class: "screenwrap",
                    canvas { id: "dv-screen", class: screen_cls, tabindex, width: "390", height: "844" }
                    div { id: "dv-dots", class: "dots" }
                    div { id: "dv-overlay", class: "overlay", "Connecting…" }
                    div { class: if ax.live { "axlayer live" } else { "axlayer" }, hidden: ax_hidden,
                        onpointermove: move |e| { let (x, y) = layer_pt(&e); pick.set(Some((x, y, false))); },
                        onpointerleave: move |_| pick.set(None),
                        onpointerdown: move |e| { e.prevent_default(); e.stop_propagation(); let (x, y) = layer_pt(&e); pick.set(Some((x, y, true))); },
                        onwheel: move |e| e.stop_propagation(),
                        for (i, b) in ax.boxes.iter().cloned().enumerate() {
                            div { key: "{i}", class: "axbox {b.cls}", left: "{b.x}%", top: "{b.y}%", width: "{b.w}%", height: "{b.h}%",
                                if !b.label.is_empty() { span { "{b.label}" } }
                            }
                        }
                    }
                }
                if let Some(p) = peer.clone().filter(|p| p.platform != "watchos") { PairBox { key: "{p.id}", partner: p, control, slot: pair_slot.clone(), first: false } }
                div { id: "dv-tools", class: "hidden flex-col items-center gap-0.5 self-center rounded-xl border bg-white/80 dark:bg-zinc-950/80 p-1 backdrop-blur sm:flex", for t in tools.iter().cloned() { {t} } }
                Tip { text: "Panels", class: "absolute right-2 bottom-2 lg:hidden",
                    button { class: "btn outline icon-sm", "aria-label": "Panels", onclick: move |_| { if let Some(s) = el("dv-side") { s.scroll_into_view(); } }, Icon { name: "panel-right" } }
                }
            }
            div { class: "flex shrink-0 gap-0.5 overflow-x-auto border-b px-2 py-1 sm:hidden", for t in tools.iter().cloned() { {t} } }
            aside { id: "dv-side", class: "w-full shrink-0 overflow-y-auto border-l bg-white dark:bg-zinc-950 lg:w-[22rem] xl:w-96",
                panels::SidePanels { phone: phone.clone() }
            }
            if paste() { PasteDialog { onclose: move |s: Option<String>| { paste.set(false); if let (Some(s), Some(e)) = (s, engine.peek().clone()) { e.act1("typeText", s.into()); if let Some(c) = el("dv-screen") { let _ = c.focus(); } } } } }
        }
    }
}

/// Where on the device's screen (its points) the pointer is over the inspector's layer
fn layer_pt(e: &PointerEvent) -> (f64, f64) {
    use dioxus::web::WebEventExt;
    let ev: web_sys::Event = e.as_web_event().into();
    let r = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).map(|t| t.get_bounding_client_rect());
    let c = e.client_coordinates();
    match r {
        Some(r) if r.width() > 0.0 && r.height() > 0.0 => ((c.x - r.left()) / r.width(), (c.y - r.top()) / r.height()),
        _ => (0.0, 0.0),
    }
}

/// An icon button of the tool column; `up` makes it a held button (down on press, up on release)
#[component]
fn Tool(icon: &'static str, title: &'static str, down: EventHandler<()>, up: Option<EventHandler<()>>, #[props(default)] on: bool) -> Element {
    let cls = if on { "btn ghost icon-sm on" } else { "btn ghost icon-sm text-zinc-500 dark:text-zinc-400 hover:text-zinc-950 dark:hover:text-zinc-50" };
    rsx! {
        Tip { text: title, side: "left",
            if let Some(up) = up {
                button { class: cls, r#type: "button", "aria-label": title,
                    onpointerdown: move |e| { e.prevent_default(); down.call(()) },
                    onpointerup: move |_| up.call(()),
                    onpointercancel: move |_| up.call(()),
                    onpointerleave: move |e| if e.held_buttons().contains(dioxus::html::input_data::MouseButton::Primary) { up.call(()) },
                    Icon { name: icon }
                }
            } else {
                button { class: cls, r#type: "button", "aria-label": title, "aria-pressed": "{on}", onclick: move |_| down.call(()), Icon { name: icon } }
            }
        }
    }
}

#[component]
fn PasteDialog(onclose: EventHandler<Option<String>>) -> Element {
    let mut t = use_signal(String::new);
    rsx! {
        Modal { title: "Type into the device", onclose: move |_| onclose.call(None),
            footer: rsx! {
                button { class: "btn ghost", onclick: move |_| onclose.call(None), "Cancel" }
                button { class: "btn", disabled: t().is_empty(), onclick: move |_| onclose.call(Some(t())), "Type it" }
            },
            Tip { text: "US keyboard characters", class: "block",
                textarea { class: "input", rows: "5", autofocus: true, placeholder: "Text to type", value: "{t}", oninput: move |e| t.set(e.value()) }
            }
        }
    }
}

/// The paired device's small screen beside the big one (pairview.js), with its buttons
#[component]
fn PairBox(partner: Phone, control: bool, slot: Rc<RefCell<JsValue>>, first: bool) -> Element {
    let watch = partner.platform == "watchos";
    let pid = partner.id.clone();
    let sock = Rc::new(RefCell::new(JsValue::NULL));
    let s2 = slot.clone();
    let p2 = partner.clone();
    let mounted = use_signal(|| false);
    let mut m2 = mounted;
    use_effect(move || {
        if *m2.peek() {
            return;
        }
        let ids = |k: &str| format!("pv-{k}-{}", p2.id);
        let (Some(root), Some(canvas), Some(overlay)) = (el(&ids("el")), el(&ids("canvas")), el(&ids("overlay"))) else { return };
        let o = js_sys::Object::new();
        let set = |k: &str, v: &JsValue| { let _ = js_sys::Reflect::set(&o, &k.into(), v); };
        set("el", &root);
        set("canvas", &canvas);
        set("overlay", &overlay);
        if let Some(t) = el(&ids("tools")) { set("tools", &t); }
        set("control", &control.into());
        if let Ok(pj) = js_sys::JSON::parse(&serde_json::to_string(&p2).unwrap_or_default()) { set("partner", &pj); }
        let c = Closure::<dyn Fn()>::new(|| { if let Some(e) = window_engine() { let _ = js_sys::Reflect::get(&e, &"fit".into()).ok().and_then(|f| f.dyn_into::<js_sys::Function>().ok()).map(|f| f.call0(&e)); } });
        set("onResize", c.as_ref());
        c.forget();
        if let Ok(ctor) = js_sys::Reflect::get(&api::window(), &"X86simPairView".into()).and_then(|c| c.dyn_into::<js_sys::Function>()) {
            if let Ok(pv) = js_sys::Reflect::construct(&ctor, &js_sys::Array::of1(&o)) {
                *s2.borrow_mut() = pv;
                m2.set(true);
            }
        }
    });
    let s3 = slot.clone();
    use_drop(move || {
        let pv = s3.replace(JsValue::NULL);
        if let Ok(f) = js_sys::Reflect::get(&pv, &"close".into()).and_then(|f| f.dyn_into::<js_sys::Function>()) {
            let _ = f.call0(&pv);
        }
        if let Some(e) = window_engine() {
            let _ = js_sys::Reflect::get(&e, &"fit".into()).ok().and_then(|f| f.dyn_into::<js_sys::Function>().ok()).map(|f| f.call0(&e));
        }
    });
    let _ = sock;
    let send = move |v: Value| {
        let pv = slot.borrow().clone();
        if let (Ok(f), Ok(o)) = (js_sys::Reflect::get(&pv, &"send".into()).and_then(|f| f.dyn_into::<js_sys::Function>()), js_sys::JSON::parse(&v.to_string())) {
            let _ = f.call1(&pv, &o);
        }
    };
    let s1 = send.clone();
    let s4 = send.clone();
    let order = if first { "-1" } else { "1" };
    let hold = move |n: &'static str, icon: &'static str, title: &'static str| {
        let (a, b) = (send.clone(), send.clone());
        rsx! { Tip { key: "{n}", text: title, button { class: "btn ghost icon-xs text-zinc-500 dark:text-zinc-400", "aria-label": title,
            onpointerdown: move |e| { e.prevent_default(); a(json!({"t": "button", "n": n, "d": true})) },
            onpointerup: move |_| b(json!({"t": "button", "n": n, "d": false })),
            Icon { name: icon } } } }
    };
    rsx! {
        div { id: "pv-el-{pid}", class: "flex shrink-0 flex-col gap-1.5", order: "{order}",
            div { class: "flex items-center gap-2 text-xs",
                Tip { text: format!("Open {} · {}", partner.name, partner.model), a { href: "#/phone/{api::enc(&partner.id)}", class: "truncate font-medium hover:underline", "{partner.name}" } }
                DeviceState { state: partner.state.clone() }
            }
            div { class: "flex items-center gap-1.5",
                div { class: "relative", line_height: "0",
                    canvas { id: "pv-canvas-{pid}", class: "pairscreen", width: "198", height: "242", tabindex: if control { "0" } else { "-1" } }
                    div { id: "pv-overlay-{pid}", class: "pointer-events-none absolute inset-0 grid place-items-center rounded-[var(--sr,24px)] bg-black/55 text-xs text-white", "Connecting…" }
                }
                if control {
                    div { id: "pv-tools-{pid}", class: "flex flex-col gap-0.5",
                        if watch {
                            {hold("home", "circle-dot", "Digital Crown: press")}
                            Tip { text: "Digital Crown: turn up", button { class: "btn ghost icon-xs text-zinc-500 dark:text-zinc-400", onclick: move |_| s1(json!({"t": "crown", "d": -120})), Icon { name: "chevron-up" } } }
                            Tip { text: "Digital Crown: turn down", button { class: "btn ghost icon-xs text-zinc-500 dark:text-zinc-400", onclick: move |_| s4(json!({"t": "crown", "d": 120})), Icon { name: "chevron-down" } } }
                            {hold("side", "lock", "Side button")}
                        } else {
                            {hold("home", "house", "Home")}
                            {hold("lock", "lock", "Side button")}
                        }
                    }
                }
            }
        }
    }
}

fn window_engine() -> Option<JsValue> {
    js_sys::Reflect::get(&api::window(), &"__x86simEngine".into()).ok().filter(|v| !v.is_undefined() && !v.is_null())
}

#[allow(unused_imports)]
use fmt as _fmt;
