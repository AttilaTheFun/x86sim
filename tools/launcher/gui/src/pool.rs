//! The hub's Pool section (x86sim_core::pool: phones kept booted for agents; `x86sim pool up N` makes them) and app
//! installs by drag and drop: an .app, .ipa or .xcarchive dropped on the window installs on the open phone (or the only
//! running one), device builds converted first (x86sim_core::devapp).
use crate::theme::*;
use crate::{App, View};
use eframe::egui;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use x86sim_core::{apps, instance, pool};

/// Pool statuses, refreshed by a thread every few seconds while the Devices page shows (reading them touches files and
/// samples the phones: never on the UI thread)
static POOLS: Mutex<(Option<Instant>, Vec<pool::PoolStatus>, bool)> = Mutex::new((None, Vec::new(), false));
/// Messages from background work (installs, releases) for the toast
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn note(s: String) {
    NOTES.lock().unwrap().push(s);
}

impl App {
    /// Each frame: dropped files install on a phone; finished background work shows as a toast
    pub fn pool_frame(&mut self, ctx: &egui::Context) {
        if let Some(m) = NOTES.lock().unwrap().pop() {
            self.say(m);
        }
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        let target = match &self.view {
            View::Phone(id) => Some(id.clone()),
            _ => {
                let on: Vec<&String> = self.status.values().filter(|s| s.phase == instance::Phase::Running).map(|s| &s.id).collect();
                (on.len() == 1).then(|| on[0].clone())
            }
        };
        if hovering {
            let text = match target.as_ref().and_then(|id| self.inst(id)) {
                Some(i) => format!("Drop an .app, .ipa or .xcarchive to install it on {}", i.name),
                None => "Open a running device to install an app on it".into(),
            };
            egui::Area::new(egui::Id::unique("drop-hint")).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).order(egui::Order::Foreground).show(ctx, |ui| {
                card(ui, |ui| {
                    ui.label(strong(text));
                });
            });
        }
        for p in dropped {
            if !x86sim_core::devapp::accepts(&p) {
                self.say(format!("{} is not an .app, .ipa or .xcarchive", p.display()));
                continue;
            }
            let Some(inst) = target.as_ref().and_then(|id| self.inst(id)).cloned() else {
                self.say("Open a running device first, then drop the app on it");
                continue;
            };
            if self.phase(&inst.id) != instance::Phase::Running {
                self.say(format!("Start {} first", inst.name));
                continue;
            }
            self.say(format!("Installing {} on {}…", p.file_name().unwrap_or_default().to_string_lossy(), inst.name));
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let m = match apps::install(&inst, &p) {
                    Ok(r) => format!(
                        "Installed {}{} on {}",
                        if r.bundle_id.is_empty() { p.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { r.bundle_id },
                        r.converted.as_ref().map(|c| format!(" (a device build: {} converted for the simulator)", c.kind)).unwrap_or_default(),
                        inst.name
                    ),
                    Err(e) => format!("Couldn't install on {}: {e:#}", inst.name),
                };
                note(m);
                ctx.request_repaint();
            });
        }
    }

    /// The Devices page's Pool section, a block per pool (shown when one exists): its name, values and actions in one
    /// row (add a device, add watches, start, stop), then a row per member: its screen, name and model, state, holder
    /// and time left, its paired watch beside it, Release while taken
    pub fn pool_section(&mut self, ui: &mut egui::Ui) {
        let (stale, list) = {
            let mut g = POOLS.lock().unwrap();
            let stale = !g.2 && g.0.is_none_or(|t| t.elapsed() > Duration::from_secs(5));
            if stale {
                g.2 = true;
            }
            (stale, g.1.clone())
        };
        if stale {
            refresh(ui.ctx().clone());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(5));
        if list.is_empty() {
            return;
        }
        let thumbs = self.hub.thumbnails;
        for s in &list {
            ui.add_space(S5);
            let busy = BUSY.lock().unwrap().contains(&s.pool);
            let mut act = None;
            pool_header(ui, s, busy, &mut act);
            list_card(ui, |ui| {
                if s.members.is_empty() {
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(muted("No devices"));
                    });
                }
                for (i, m) in s.members.iter().enumerate() {
                    if i > 0 {
                        hline(ui);
                    }
                    if let Some(a) = self.pool_member(ui, s, m, thumbs) {
                        act = Some(a);
                    }
                }
            });
            if let Some(a) = act {
                run(ui.ctx().clone(), s.pool.clone(), a);
            }
        }
    }

    /// A member's row; returns what its buttons asked for
    fn pool_member(&mut self, ui: &mut egui::Ui, s: &pool::PoolStatus, m: &pool::MemberStatus, thumbs: bool) -> Option<Act> {
        let mut act = None;
        let row_h = 56.0;
        egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_min_height(row_h);
                ui.spacing_mut().item_spacing.x = S3;
                // the phone: its screen, name (opens it) and model
                let live = thumbs && m.phase == "running";
                if let Some(v) = self.viewer(&m.id) {
                    if v.peek(ui, row_h, live).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Open {}", m.phone)).clicked() {
                        self.view = View::Phone(m.id.clone());
                    }
                }
                let model = self.inst(&m.id).map(|i| i.model.clone()).unwrap_or_else(|| s.model.clone());
                if name_block(ui, &m.phone, &model, 180.0).clicked() {
                    self.view = View::Phone(m.id.clone());
                }
                let (label, col) = member_look(m);
                badge(ui, label, col).on_hover_text(if m.note.is_empty() { m.phase.clone() } else { format!("{} · {}", m.phase, m.note) });
                // who holds it and for how long
                if let (Some(h), Some(e)) = (&m.holder, m.expires_in_s) {
                    let e = e.max(0);
                    ui.label(egui::RichText::new(format!("{h} · {}:{:02}", e / 60, e % 60)).size(T_SMALL).color(pal().ink_2))
                        .on_hover_text(format!("Held by {h}{} · {}:{:02} left · reset on release: {}", m.holder_pid.map(|p| format!(" (pid {p})")).unwrap_or_default(), e / 60, e % 60, m.reset.clone().unwrap_or_default()));
                }
                // its paired watch, taken and given back with it
                if let Some(w) = &m.watch {
                    ui.add_space(S2);
                    let wlive = thumbs && w.phase == "running";
                    if let Some(v) = self.viewer(&w.id) {
                        if v.peek(ui, 34.0, wlive).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Open {}", w.phone)).clicked() {
                            self.view = View::Phone(w.id.clone());
                        }
                    }
                    let (wl, wc) = watch_look(w);
                    let wm = self.inst(&w.id).map(|i| i.model.clone()).unwrap_or_else(|| s.watch_model.clone());
                    if name_block(ui, &w.phone, &wm, 180.0).clicked() {
                        self.view = View::Phone(w.id.clone());
                    }
                    badge(ui, wl, wc).on_hover_text("Paired watch: taken and given back with its iPhone");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if m.state == "leased" && ui.add(Btn::secondary("Release").small()).on_hover_text("Give it back now; it is reset as its holder asked").clicked() {
                        act = Some(Act::Release(m.id.clone()));
                    }
                });
            });
        });
        act
    }
}

/// What a pool's buttons asked for
enum Act {
    /// make it this many phones big and boot those that are off (`watch`: give each a paired watch)
    Up(usize, bool),
    Down,
    Release(String),
}

/// Pools being changed (their buttons wait)
static BUSY: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn refresh(ctx: egui::Context) {
    std::thread::spawn(move || {
        let v: Vec<pool::PoolStatus> = pool::pools().iter().filter_map(|p| pool::status(p).ok()).collect();
        *POOLS.lock().unwrap() = (Some(Instant::now()), v, false);
        ctx.request_repaint();
    });
}

/// Runs a pool action in the background; its last line (or the error) is the toast
fn run(ctx: egui::Context, p: String, a: Act) {
    BUSY.lock().unwrap().push(p.clone());
    ctx.request_repaint();
    std::thread::spawn(move || {
        let mut last = String::new();
        let mut log = |l: &str| last = l.to_string();
        let r = match a {
            Act::Up(n, watch) => pool::up(&p, n, &pool::UpOpts { watch: watch.then(String::new), ..Default::default() }, &mut log).map(|up| format!("Pool {p}: {} running{}", up.len(), if last.starts_with("stopping at") { format!(" · {last}") } else { String::new() })),
            Act::Down => pool::down(&p, false, false, &mut log).map(|_| format!("Pool {p} stopped")),
            Act::Release(id) => pool::release(&p, &id, None).map(|m| format!("Released {id} (reset: {m})")),
        };
        note(r.unwrap_or_else(|e| format!("Pool {p}: {e:#}")));
        BUSY.lock().unwrap().retain(|x| *x != p);
        POOLS.lock().unwrap().0 = None;
        ctx.request_repaint();
    });
}

/// A pool's title row: its name, its values (details in the tooltip), its actions at the right
fn pool_header(ui: &mut egui::Ui, s: &pool::PoolStatus, busy: bool, act: &mut Option<Act>) {
    let n = s.members.len();
    // the values keep clear of the actions (their width as last drawn), truncated in a narrow window
    let aw_id = egui::Id::unique(("pool-actions", &s.pool));
    let aw: f32 = ui.data(|d| d.get_temp(aw_id)).unwrap_or(0.0);
    ui.horizontal(|ui| {
        ui.set_min_height(H_MD);
        ui.spacing_mut().item_spacing.x = S2;
        ui.label(title(format!("Pool {}", s.pool)));
        let vw = (ui.available_width() - aw - S4).max(0.0);
        let mut vals = vec![];
        if !s.model.is_empty() {
            vals.push(crate::theme::short_model(&s.model).to_string());
        }
        if n > 0 {
            vals.push(format!("{} of {n} free", s.free));
        }
        if s.cost_mb > 0.0 && n > 0 {
            vals.push(format!("~{} each", fmt_mb(s.cost_mb)));
        }
        ui.scope(|ui| {
            ui.set_max_width(vw);
            ui.add(egui::Label::new(muted(vals.join(" · "))).truncate())
        })
        .inner
        .on_hover_text(format!(
            "{}{} · room for {} more · KSM {} · clones by {}",
            if s.model.is_empty() { "No model yet".to_string() } else { s.model.clone() },
            if s.watch_model.is_empty() { String::new() } else { format!(" + {}", s.watch_model) },
            s.room_for,
            if s.ksm.running { format!("on, {} shared", fmt_mb(s.ksm.saved_mb)) } else { "off".into() },
            if s.reflink { "reflink" } else { "full copy" }
        ));
        let w = ui
            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = S2;
                pool_actions(ui, s, busy, act);
                ui.min_rect().width()
            })
            .inner;
        if (w - aw).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(aw_id, w));
            ui.ctx().request_repaint();
        }
    });
    ui.add_space(S2);
}

/// A pool's buttons, right to left: Stop, Start, Watches, Add (a spinner while one runs)
fn pool_actions(ui: &mut egui::Ui, s: &pool::PoolStatus, busy: bool, act: &mut Option<Act>) {
    let n = s.members.len();
    let leased = s.members.iter().filter(|m| m.state != "free").count();
    let off = s.members.iter().filter(|m| m.phase == "off").count();
    let on = n - off;
    if busy {
        crate::theme::busy(ui, "");
        return;
    }
    let stop = ui.add_enabled(on > 0 && leased == 0, Btn::secondary("Stop").icon(icon::STOP).small());
    let stop = if leased > 0 { stop.on_disabled_hover_text("Taken: release it first") } else { stop.on_hover_text("Stop its devices") };
    if stop.clicked() {
        *act = Some(Act::Down);
    }
    if off > 0 && ui.add(Btn::secondary("Start").icon(icon::PLAY).small()).on_hover_text("Boot its stopped devices, one at a time, while memory allows").clicked() {
        *act = Some(Act::Up(n, false));
    }
    if n > 0 && s.watch_model.is_empty() && ui.add(Btn::secondary("Watches").icon(icon::WATCH).small()).on_hover_text("Give each device a paired watch").clicked() {
        *act = Some(Act::Up(n, true));
    }
    let add = ui.add_enabled(s.room_for > 0, Btn::secondary("Add").icon(icon::PLUS).small());
    let add = add.on_disabled_hover_text("No memory for another device");
    if add.on_hover_text(format!("Make it {} devices{}", n + 1, if s.watch_model.is_empty() { "" } else { " (with a paired watch)" })).clicked() {
        *act = Some(Act::Up(n + 1, false));
    }
}

/// A name (clickable) over its model
fn name_block(ui: &mut egui::Ui, name: &str, model: &str, max_w: f32) -> egui::Response {
    // one width on every row, so the badges after it line up
    ui.vertical(|ui| {
        ui.set_width(max_w);
        ui.spacing_mut().item_spacing.y = 2.0;
        let g = galley_trunc(ui, name, font_sb(T_BODY), pal().ink, max_w);
        let (r, resp) = ui.allocate_exact_size(g.size(), egui::Sense::click());
        ui.painter().galley(r.min, g, if resp.hovered() { pal().hilite } else { pal().ink });
        let g = galley_trunc(ui, model, font(T_SMALL), pal().ink_3, max_w);
        let (r, _) = ui.allocate_exact_size(g.size(), egui::Sense::hover());
        ui.painter().galley(r.min, g, pal().ink_3);
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

/// A member's state for its badge: taken, resetting, ready, booting, hung, stopping, off, missing
fn member_look(m: &pool::MemberStatus) -> (&'static str, egui::Color32) {
    let p = pal();
    match (m.state.as_str(), m.phase.as_str()) {
        (_, "missing") => ("Missing", p.crit),
        _ if m.hung => ("Hung", p.crit),
        ("leased", _) => ("Taken", p.accent),
        ("resetting", _) => ("Resetting", p.warn),
        (_, "off") => ("Off", p.ink_3),
        (_, "stopping") => ("Stopping", p.orange),
        _ if m.ready => ("Ready", p.good),
        _ => ("Booting", p.warn),
    }
}

fn watch_look(w: &pool::WatchStatus) -> (&'static str, egui::Color32) {
    let p = pal();
    match w.phase.as_str() {
        "missing" => ("Missing", p.crit),
        "off" => ("Off", p.ink_3),
        "stopping" => ("Stopping", p.orange),
        _ if w.ready => ("Ready", p.good),
        _ => ("Booting", p.warn),
    }
}
