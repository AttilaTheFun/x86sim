//! Watch / iPhone pairs in the launcher (core pairs.rs): the partner's live screen beside a paired device, the pair
//! badge on device cards, and the Pair actions of a device's menu (pair with a watch or a new one, unpair, make active,
//! start and stop together, restart to apply). Changes run core pairs.rs (cli/libexec/pairs.py) in the background;
//! booted devices whose pairing changed then restart (pairs::apply).
use crate::theme::*;
use crate::{viewer, App, View};
use eframe::egui;
use x86sim_core::instance::{Instance, Phase};
use x86sim_core::pairs;

/// What a menu row asked for
enum Do {
    Pair { watch: Option<Instance>, phone: Instance },
    Unpair(String),
    Activate(String),
    Together(String, bool),
    Apply,
}

impl App {
    /// The device shown with this one (its phone's active pair) and that pair
    pub fn partner(&self, inst: &Instance) -> Option<(pairs::Pair, Instance)> {
        let ps = pairs::list();
        pairs::partner_in(&ps, &self.insts, inst).map(|(p, i)| (p, i.clone()))
    }

    /// A finished pairing action's message (set from its thread)
    pub fn pair_note(&mut self) {
        let m = self.pair_msg.lock().unwrap().take();
        if let Some(m) = m {
            self.say(m);
            self.refresh_instances();
        }
    }

    /// A small icon on a device card: paired (with whom, in the tooltip), warn-coloured when a restart is pending
    pub fn pair_badge(&self, ui: &mut egui::Ui, inst: &Instance) {
        let ps = pairs::list();
        let mine: Vec<&pairs::Pair> = ps.iter().filter(|p| p.peer_of(&inst.udid).is_some()).collect();
        if mine.is_empty() || inst.udid.is_empty() {
            return;
        }
        let on = self.phase(&inst.id) != Phase::Off;
        let pend = pairs::pending(&ps, inst, on);
        let peer = pairs::partner_in(&ps, &self.insts, inst).map(|(_, i)| i.name.clone());
        let ic = if inst.platform == "watchos" { icon::DEVICE_MOBILE } else { icon::WATCH };
        let col = if pend { pal().warn } else if peer.is_some() { pal().ink_2 } else { pal().ink_3 };
        let mut tip = match &peer {
            Some(n) => format!("Paired with {n}"),
            None => "Paired, not active".into(),
        };
        if mine.len() > 1 {
            tip += &format!(" · {} pairs", mine.len());
        }
        if pend {
            tip += " · restart pending";
        }
        ui.label(egui::RichText::new(ic).family(icons()).size(13.0).color(col)).on_hover_text(tip);
    }

    /// The Pair rows of a device's menu (the card's context menu, the page's ⋯ menu)
    pub fn pair_menu_items(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        if !pairs::can_pair(inst) || inst.udid.is_empty() {
            return;
        }
        let ps = pairs::list();
        let mine: Vec<pairs::Pair> = ps.iter().filter(|p| p.peer_of(&inst.udid).is_some()).cloned().collect();
        let watch = inst.platform == "watchos";
        let name_of = |u: &str| self.insts.iter().find(|i| i.udid == u).map(|i| i.name.clone()).unwrap_or_else(|| "(deleted)".into());
        let mut act = None;
        ui.add_space(2.0);
        ui.separator();
        ui.add_space(2.0);
        // a watch is in one pair at most; a phone takes more (one active)
        if !(watch && !mine.is_empty()) {
            let choices: Vec<Instance> = if watch { pairs::phones(&self.insts).into_iter().cloned().collect() } else { pairs::free_watches(&ps, &self.insts).into_iter().cloned().collect() };
            let ic = egui::RichText::new(if watch { icon::DEVICE_MOBILE } else { icon::WATCH }).family(icons()).size(13.0).color(pal().ink_2);
            let btn = egui::Button::new((ic, egui::RichText::new(if watch { "Pair with iPhone" } else { "Pair with watch" }).size(T_BODY).color(pal().ink))).right_text(egui::containers::menu::SubMenuButton::arrow_atom(None)).frame_when_inactive(false).min_size(egui::vec2(ui.available_width(), 26.0));
            egui::containers::menu::SubMenuButton::from_button(btn).ui(ui, |ui| {
                ui.set_width(220.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                if !watch && menu_row(ui, icon::PLUS, "New watch", "", true, false).on_hover_text("A watch made for this iPhone: its watchOS version, the newest model").clicked() {
                    act = Some(Do::Pair { watch: None, phone: inst.clone() });
                    ui.close();
                }
                for c in &choices {
                    let r = menu_row(ui, if watch { icon::DEVICE_MOBILE } else { icon::WATCH }, &c.name, "", true, false).on_hover_text(format!("{} · {}", c.model, c.ios));
                    if r.clicked() {
                        act = Some(if watch { Do::Pair { watch: Some(inst.clone()), phone: c.clone() } } else { Do::Pair { watch: Some(c.clone()), phone: inst.clone() } });
                        ui.close();
                    }
                }
                if watch && choices.is_empty() {
                    menu_row(ui, icon::DEVICE_MOBILE, "No iPhone", "", false, false);
                }
            });
        }
        for p in &mine {
            let peer = name_of(p.peer_of(&inst.udid).unwrap_or(""));
            if !p.active && menu_row(ui, icon::CHECK, &format!("Make active · {peer}"), "", true, false).on_hover_text("The iPhone's active pair: the watch it talks to").clicked() {
                act = Some(Do::Activate(p.id.clone()));
                ui.close();
            }
            let tog = menu_row(ui, if p.together { icon::CHECK_SQUARE } else { icon::SQUARE }, &format!("Together · {peer}"), "", true, false).on_hover_text("Start and stop both devices together");
            if tog.clicked() {
                act = Some(Do::Together(p.id.clone(), !p.together));
                ui.close();
            }
            if menu_row(ui, icon::LINK_BREAK, &format!("Unpair {peer}"), "", true, true).clicked() {
                act = Some(Do::Unpair(p.id.clone()));
                ui.close();
            }
        }
        if pairs::pending(&ps, inst, self.phase(&inst.id) != Phase::Off) && menu_row(ui, icon::ARROW_CLOCKWISE, "Restart to apply pairing", "", true, false).clicked() {
            act = Some(Do::Apply);
            ui.close();
        }
        if let Some(a) = act {
            self.pair_do(inst, a);
        }
    }

    /// Runs a pairing action in the background, then restarts the booted devices it changed
    fn pair_do(&mut self, inst: &Instance, a: Do) {
        let msg = self.pair_msg.clone();
        let ctx = self.ctx.clone();
        let inst = inst.clone();
        self.say(match &a {
            Do::Pair { watch: None, .. } => "Making a watch…".to_string(),
            Do::Pair { .. } => "Pairing…".into(),
            Do::Unpair(_) => "Unpairing…".into(),
            Do::Activate(_) => "Making the pair active…".into(),
            Do::Together(_, on) => if *on { "Together on" } else { "Together off" }.into(),
            Do::Apply => "Restarting for the pairing…".into(),
        });
        std::thread::spawn(move || {
            let r = (|| -> anyhow::Result<String> {
                let mut touched: Vec<String> = vec![inst.udid.clone()];
                let what = match a {
                    Do::Pair { watch, phone } => {
                        let (w, _) = match watch {
                            Some(w) => {
                                let id = pairs::pair(&w, &phone)?;
                                (w, id)
                            }
                            None => pairs::create_watch_for(&phone, None)?,
                        };
                        touched = vec![w.udid.clone(), phone.udid.clone()];
                        format!("Paired {} with {}", w.name, phone.name)
                    }
                    Do::Unpair(id) => {
                        let p = pairs::find(&id).ok_or_else(|| anyhow::anyhow!("no pair {id}"))?;
                        pairs::unpair(&id)?;
                        touched = vec![p.watch, p.phone];
                        "Unpaired".into()
                    }
                    Do::Activate(id) => {
                        let p = pairs::find(&id).ok_or_else(|| anyhow::anyhow!("no pair {id}"))?;
                        pairs::activate(&id)?;
                        touched = vec![p.watch.clone(), p.phone.clone()];
                        touched.extend(pairs::list().into_iter().filter(|o| o.phone == p.phone).map(|o| o.watch));
                        "Pair active".into()
                    }
                    Do::Together(id, on) => {
                        pairs::set_together(&id, on)?;
                        return Ok(if on { "Together on".into() } else { "Together off".into() });
                    }
                    Do::Apply => {
                        if let Ok(p) = pairs::resolve(&inst.id) {
                            touched.extend([p.watch, p.phone]);
                        }
                        String::new()
                    }
                };
                let t: Vec<&str> = touched.iter().map(String::as_str).collect();
                let restarted = pairs::apply(&t)?;
                Ok(match (what.is_empty(), restarted.is_empty()) {
                    (_, false) => format!("{}{}Restarting {}", what, if what.is_empty() { "" } else { " · " }, restarted.join(", ")),
                    (true, true) => "Nothing to restart".into(),
                    (false, true) => what,
                })
            })();
            *msg.lock().unwrap() = Some(match r {
                Ok(m) => m,
                Err(e) => format!("Pairing: {e:#}"),
            });
            ctx.request_repaint();
        });
    }

    /// The partner beside the device, as on the web page (pairview.js): its name (opens it) and state above, its live
    /// screen in a plain bezel with its own tool column at the right (a watch's crown and side button, an iPhone's Home
    /// and side button). `size`: the whole block, partner_extra() included. Full input: touches, keys, the wheel as the
    /// crown, the tools.
    pub fn partner_screen(&mut self, ui: &mut egui::Ui, partner: &Instance, size: egui::Vec2) {
        let pid = partner.id.clone();
        let phase = self.phase(&pid);
        let live = matches!(phase, Phase::Running | Phase::Starting);
        let watch = partner.platform == "watchos";
        let (ex, ey) = partner_extra();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.allocate_ui_with_layout(egui::vec2(size.x, HEAD_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let g = galley_trunc(ui, &partner.name, font_sb(T_BODY), pal().ink, (size.x - 64.0).max(24.0));
                let (r, resp) = ui.allocate_exact_size(g.size(), egui::Sense::click());
                ui.painter().galley(r.min, g, if resp.hovered() { pal().hilite } else { pal().ink });
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Open {} · {} · {}", partner.name, partner.model, partner.ios)).clicked() {
                    self.view = View::Phone(pid.clone());
                }
                let (label, col) = phase_look(phase, partner.runtime_present);
                badge(ui, label, col);
            });
            ui.add_space(S2);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let placeholder = match phase {
                    Phase::Running => "Waiting…",
                    Phase::Off => "Off",
                    _ => "",
                };
                let screen = size - egui::vec2(ex - 20.0, ey - 20.0);
                let r = self.viewer(&pid).map(|v| v.show(ui, screen, live, placeholder, true, viewer::FULL));
                ui.add_space(S1);
                // the tools centred on the screen beside them
                let top = r.map(|r| r.center().y).unwrap_or(ui.cursor().center().y);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let n = if watch { 4.0 } else { 2.0 };
                    ui.add_space((top - ui.cursor().top() - (n * H_MD + (n - 1.0) * 2.0) / 2.0).max(0.0));
                    if watch {
                        self.watch_tools(ui, &pid, live);
                    } else {
                        self.phone_pair_tools(ui, &pid, live);
                    }
                });
            });
        });
    }

    /// An iPhone's buttons beside its watch: Home and the side button
    fn phone_pair_tools(&mut self, ui: &mut egui::Ui, id: &str, live: bool) {
        let tool = |ui: &mut egui::Ui, ic: &'static str, tip: &str| ui.add_enabled(live, Btn::tool(ic)).on_hover_text(tip).on_disabled_hover_text("Not running").clicked();
        let home = tool(ui, icon::HOUSE, "Home");
        let lock = tool(ui, icon::LOCK, "Side button");
        if let Some(v) = self.viewer(id) {
            if home {
                v.press("home");
            }
            if lock {
                v.press("lock");
            }
        }
    }
}

/// The partner's name row (its height, then a gap)
const HEAD_H: f32 = 22.0;

/// The room a partner takes beyond its screen: width (its bezels, the gap, its tool column), height (its bezels, its
/// name row and the gap below it)
pub fn partner_extra() -> (f32, f32) {
    (20.0 + S1 + H_MD, 20.0 + HEAD_H + S2)
}
