//! Screen of the overlay: turning it on, how it looks, the power supply behind the estimates. The editor is in
//! `overlay_editor.rs`.
use crate::float::Hotkey;
use crate::fsx::{self, Res};
use crate::optiscaler_page::pick;
use crate::overlay::{self, Config, Engine, LAYOUTS, SIMPLE};
use crate::overlay_editor::Editor;
use crate::power::{self, Calibration, Point, RATINGS, Unit};
use crate::psu::{self, Catalog};
use crate::say::{Say, fill, settle};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::{Cx, sys};
use eframe::egui::{self, DragValue, Slider, Ui};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Show,
    Editor,
    Power,
}
/// What a plug-in meter shows: watts, or volts, amps and power factor.
#[derive(Default)]
struct Meter {
    parts: bool,
    w: f64,
    v: f64,
    a: f64,
    pf: f64,
}
impl Meter {
    fn watts(&self) -> Result<f64, &'static str> {
        if !self.parts {
            return if (5.0..=3000.0).contains(&self.w) { Ok(self.w) } else { Err("bad_watts") };
        }
        if !(90.0..=260.0).contains(&self.v) {
            Err("bad_volts")
        } else if !(self.a > 0.0 && self.a <= 20.0) {
            Err("bad_amps")
        } else if !(0.3..=1.0).contains(&self.pf) {
            Err("bad_pf")
        } else {
            Ok(self.v * self.a * self.pf)
        }
    }
}

#[derive(Default)]
pub struct Page {
    engine: Arc<Engine>,
    config: Option<Config>,
    /// Last configuration on disk.
    saved: Option<Config>,
    load: Job<(Config, Vec<overlay::Monitor>)>,
    monitors: Vec<overlay::Monitor>,
    /// None: this copy of DarkHub keeps no shortcut (a picture or a test).
    key: Option<Result<Hotkey, &'static str>>,
    keys: String,
    live: bool,
    tab: Tab,
    editor: Editor,
    processes: Vec<(u32, String)>,
    listed: bool,
    list: Job<Vec<(u32, String)>>,
    folder: Job<Option<PathBuf>>,
    query: String,
    catalog: Job<Res<Catalog>>,
    units: Option<Arc<Catalog>>,
    idle: Option<(f64, f64)>,
    loaded: Option<(f64, f64)>,
    meters: [Meter; 2],
    fit: Option<Result<power::Fit, &'static str>>,
    /// Asking before the calibration is removed.
    uncal: bool,
    say: Say,
}
impl Drop for Page {
    fn drop(&mut self) {
        self.engine.finish();
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        self.live = true;
        overlay::follow();
        overlay::attach(ctx, &self.engine);
        let t = I18n::new(dh_core::settings::load::<dh_core::settings::Settings>("settings").lang());
        self.engine.get().t = Some(Arc::new(t));
        self.accept(Config::load());
        self.bind(ctx);
    }
    fn open_tab(&mut self, id: &str) {
        self.tab = match id {
            "editor" => Tab::Editor,
            "power" => Tab::Power,
            _ => Tab::Show,
        };
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("nav.overlay"), t.t("ovl.subtitle"));
        if (self.config.is_none() || self.monitors.is_empty()) && !self.load.running() {
            self.load.start(ui.ctx(), || (Config::load(), overlay::monitors()));
        }
        if let Some(Ok((c, m))) = self.load.poll() {
            if self.config.is_none() {
                self.accept(c);
            }
            self.monitors = m;
        }
        let Some(mut c) = self.config.clone() else {
            dh_core::ui::spinner(ui);
            return;
        };
        if self.engine.get().t.as_ref().is_none_or(|x| x.lang != t.lang) {
            self.engine.get().t = Some(Arc::new(I18n::new(t.lang)));
        }
        ui::tabs(ui, &mut self.tab, &[(Tab::Show, "Overlay"), (Tab::Editor, t.tx("Editor de layout", "Layout editor")), (Tab::Power, t.tx("Fonte e custo", "Power and cost"))]);
        self.say.show(ui);
        match self.tab {
            Tab::Show => self.main(ui, cx, &mut c),
            Tab::Editor => {
                let live = self.engine.open.load(Relaxed).then(|| self.engine.get().now.clone());
                self.editor.show(ui, t, &mut c, live);
            }
            Tab::Power => self.power(ui, cx, &mut c),
        }
        self.accept(c);
        // not on every step of a slider
        if self.config != self.saved && !cfg!(test) && !ui.input(|i| i.pointer.any_down()) {
            if let Err(e) = self.config.as_ref().expect("set above").save() {
                self.say.bad(t, &e.into());
            }
            self.saved = self.config.clone();
        }
    }
}

fn shot(n: Option<f64>, t: &I18n, d: usize, unit: &str) -> String {
    n.map_or("--".into(), |v| format!("{}{unit}", t.num(v, d)))
}

impl Page {
    fn accept(&mut self, c: Config) {
        if self.config.as_ref() == Some(&c) {
            return;
        }
        if self.config.is_none() {
            self.saved = Some(c.clone());
            self.keys = c.settings.hotkey.clone();
        }
        self.engine.get().config = c.clone();
        self.config = Some(c);
    }
    fn bind(&mut self, ctx: &egui::Context) {
        if !self.live {
            return;
        }
        self.key = None; // the old one is released first
        let Some(k) = self.config.as_ref().map(|c| c.settings.hotkey.clone()).filter(|k| !k.is_empty()) else { return };
        let (e, c) = (self.engine.clone(), ctx.clone());
        self.key = Some(Hotkey::new(&k, move || e.toggle(&c)));
    }
    fn main(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config) {
        let t = cx.t;
        let open = self.engine.open.load(Relaxed);
        let (target, fixed, error, capturing, last, now) = {
            let s = self.engine.get();
            (s.target.clone(), s.fixed.clone(), s.error.clone(), s.capturing, s.last.clone(), s.now.clone())
        };
        ui::card(ui, |ui| {
            if self.live && !std::mem::replace(&mut self.listed, true) {
                self.list.start(ui.ctx(), overlay::windows_of_programs);
            }
            if let Ok(Some(l)) = self.list.poll().transpose() {
                self.processes = l;
            }
            ui.horizontal(|ui| {
                let l = ui.label(t.t("ovl.target"));
                let text = fixed.as_ref().map_or(t.t("ovl.foreground").to_string(), |f| f.1.clone());
                let mut chosen = fixed.clone();
                dh_core::ui::combo("target").width(320.0).selected_text(text).show_ui(ui, |ui| {
                    dh_core::ui::choice(ui, &mut chosen, None, t.t("ovl.foreground"));
                    for p in &self.processes {
                        dh_core::ui::choice(ui, &mut chosen, Some(p.clone()), format!("{} ({})", p.1, p.0));
                    }
                }).response.labelled_by(l.id);
                if chosen != fixed {
                    self.engine.get().fixed = chosen;
                }
                if ui::button(ui, t.t("ovl.reload"), !self.list.running()).clicked() {
                    self.list.start(ui.ctx(), overlay::windows_of_programs);
                }
            });
            ui.horizontal(|ui| {
                let clicked = if open { ui::button(ui, t.t("ovl.hide"), true).clicked() } else { ui::primary(ui, t.t("ovl.show"), self.live).clicked() };
                if clicked {
                    self.engine.toggle(ui.ctx());
                }
                if open {
                    match (&target, capturing) {
                        (Some(g), true) => ui.colored_label(P.ok, format!("{}: {}", t.t("ovl.capturing"), g.1)),
                        (Some(g), false) => ui.label(&g.1),
                        _ => ui.label(t.t("ovl.waiting")),
                    };
                }
            });
            match &self.key {
                Some(Err(k)) => ui::notice(ui, P.warn, &format!("{}: {}", c.settings.hotkey, t.t(k))),
                Some(Ok(_)) => {
                    ui::help(ui, &fill(t.t("ovl.hotkeyHint"), &[("k", &c.settings.hotkey)]));
                }
                None => {}
            }
            if let Some(e) = &error {
                ui::notice(ui, P.warn, &e.text(t));
            }
            if !sys::elevated() {
                ui::admin_gate(ui, t, "overlay");
                ui::help(ui, t.tx("Sem administrador o Windows não informa os quadros do jogo: o overlay abre só com os sensores.", "Without administrator Windows does not report the game's frames: the overlay opens with sensors only."));
            }
            ui::help(ui, t.t("ovl.firstUse"));
            if let Some(f) = now.frames.as_ref().filter(|_| open) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 30.0;
                    ui::stat(ui, "FPS", &t.num(f.fps, 0), P.strong);
                    ui::stat(ui, "1% low", &t.num(f.low1, 0), P.strong);
                    ui::stat(ui, "0.1% low", &t.num(f.low01, 0), P.strong);
                    ui::stat(ui, t.t("ovl.m.frametime"), &format!("{} ms", t.num(f.ms, 1)), P.strong);
                    ui::stat(ui, t.t("ovl.m.latency"), &shot(f.latency, t, 1, " ms"), P.strong);
                });
                ui::facts(ui, "mode", &[(t.t("ovl.mode").into(), f.mode.clone())]);
                if f.mode.to_lowercase().contains("composed") && !f.mode.to_lowercase().contains("independent") {
                    ui::notice(ui, P.warn, t.t("ovl.composed"));
                }
            }
        });
        if let Some(l) = &last {
            ui::card(ui, |ui| {
                ui::section(ui, &fill(t.t("ovl.lastSession"), &[("g", &l.name)]));
                let s = &l.session;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 30.0;
                    let secs = s.seconds() as u64;
                    ui::stat(ui, t.t("ovl.duration"), &format!("{}:{:02}", secs / 60, secs % 60), P.strong);
                    ui::stat(ui, t.t("ovl.avg"), &shot(s.fps(), t, 0, ""), P.strong);
                    ui::stat(ui, "1% low", &shot(s.low(1.0), t, 0, ""), P.strong);
                    ui::stat(ui, "0.1% low", &shot(s.low(0.1), t, 0, ""), P.strong);
                    ui::stat(ui, t.t("ovl.worst"), &format!("{} ms", t.num(s.worst, 1)), P.strong);
                    ui::stat(ui, t.t("ovl.l.stutters"), &s.stutters.to_string(), P.strong);
                });
            });
        }
        self.look(ui, t, c);
        ui::help(ui, t.t("ovl.fullscreen"));
    }
    fn look(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        ui::card(ui, |ui| {
            ui::section(ui, t.t("ovl.look"));
            ui.horizontal(|ui| {
                for l in LAYOUTS {
                    dh_core::ui::choice(ui, &mut c.settings.layout, l.into(), t.t(&format!("ovl.layout.{l}")));
                }
            });
            let l = c.settings.layout.clone();
            if l == "custom" {
                ui::help(ui, t.tx("O seu layout, montado no editor. Posição, tamanho e fundo também são escolhidos lá.", "Your layout, made in the editor. Position, size and background are also chosen there."));
                let names: Vec<(String, String)> = c.layouts.iter().map(|l| (l.id.clone(), l.name.clone())).collect();
                pick(ui, t.t("ovle.layouts"), &mut c.active, &names.iter().map(|n| (n.0.as_str(), n.1.as_str())).collect::<Vec<_>>());
                if ui::button(ui, t.t("ovl.openEditor"), true).clicked() {
                    self.tab = Tab::Editor;
                }
            } else {
                ui::help(ui, t.t(&format!("ovl.layout.{l}Help")));
                if l == "compact" {
                    ui.horizontal_wrapped(|ui| {
                        for (m, _) in SIMPLE {
                            let on = c.settings.metrics.iter().any(|x| x == m);
                            let key = format!("ovl.m.{m}");
                            if dh_core::ui::pick(ui, on, match m { "fps" => "FPS", "vram" => "VRAM", _ => t.t(&key) }).clicked() {
                                c.settings.metrics.retain(|x| x != m);
                                if !on {
                                    c.settings.metrics.push(m.into());
                                }
                            }
                        }
                    });
                } else {
                    ui::help(ui, t.t("ovl.layout.sensors").replace('—', "--").as_str());
                }
                let s = &mut c.settings;
                corner(ui, t, &mut s.position, &mut s.offset_x, &mut s.offset_y);
                egui::Grid::new("look").num_columns(2).spacing([20.0, 6.0]).show(ui, |ui| {
                    for (v, k, lo) in [(&mut s.scale, "ovl.scale", 0.6..=2.5), (&mut s.opacity, "ovl.opacity", 0.2..=1.0), (&mut s.background, "ovl.background", 0.0..=1.0)] {
                        let l = ui.label(t.t(k));
                        ui.add(percent(v, lo)).labelled_by(l.id);
                        ui.end_row();
                    }
                });
            }
            let s = &mut c.settings;
            let names: Vec<(String, String)> = ["game", "primary", "cursor"].map(|k| (k.to_string(), t.t(&format!("ovl.monitor.{k}")).to_string())).into_iter()
                .chain(self.monitors.iter().map(|m| (m.id.clone(), format!("{} · {}x{}{}", m.id.trim_start_matches(r"\\.\"), m.area[2] - m.area[0], m.area[3] - m.area[1], if m.primary { format!(" ({})", t.t("ovl.monitor.main")) } else { String::new() })))).collect();
            pick(ui, t.t("ovl.monitor"), &mut s.monitor, &names.iter().map(|n| (n.0.as_str(), n.1.as_str())).collect::<Vec<_>>());
            ui.horizontal(|ui| {
                ui.label(t.t("ovl.interval"));
                for ms in [250, 500, 1000] {
                    dh_core::ui::choice(ui, &mut s.interval_ms, ms, format!("{ms} ms"));
                }
            });
            ui.horizontal(|ui| {
                let l = ui.label(t.t("ovl.hotkey"));
                ui.add(egui::TextEdit::singleline(&mut self.keys).desired_width(140.0)).labelled_by(l.id);
                let valid = self.keys.trim().is_empty() || crate::float::parse_hotkey(&self.keys).is_some();
                if ui::button(ui, t.tx("Usar", "Use"), valid && self.keys.trim() != s.hotkey).clicked() {
                    s.hotkey = self.keys.trim().into();
                    self.config.as_mut().expect("shown only when loaded").settings.hotkey = s.hotkey.clone();
                    self.saved = None; // written below
                    self.bind(ui.ctx());
                }
                if !valid {
                    ui.colored_label(P.warn, t.t("ovl.hotkeyInvalid"));
                }
            });
            if let Ok(Some(Some(d))) = self.folder.poll().transpose() {
                s.log_folder = d.display().to_string();
            }
            ui.horizontal(|ui| {
                ui.label(t.t("ovl.log"));
                ui.label(if s.log_folder.is_empty() { t.t("ovl.logOff") } else { &s.log_folder });
                if ui::button(ui, t.t("ovl.chooseFolder"), !self.folder.running()).clicked() {
                    self.folder.start(ui.ctx(), || rfd::FileDialog::new().pick_folder());
                }
                if !s.log_folder.is_empty() && ui::button(ui, t.t("ovl.logDisable"), true).clicked() {
                    s.log_folder.clear();
                }
            });
        });
    }

    // ------------------------------------------------------- power and cost
    fn power(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config) {
        let t = cx.t;
        let snap = cx.sensors.snapshot();
        let gpu = snap.main_gpu().cloned().unwrap_or_default();
        let (gw, cw) = (gpu.power.map(f64::from), snap.cpu_power.map(f64::from));
        let p = power::power(&c.power, (&gpu.name, &snap.cpu_name), gw, cw, None, 0, &Default::default());
        ui::card(ui, |ui| {
            ui::section(ui, t.t("pwr.title"));
            ui::help(ui, t.t("pwr.help"));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 30.0;
                ui::stat(ui, "GPU", &shot(p.gpu, t, 0, " W"), P.strong);
                ui::stat(ui, "CPU", &shot(p.cpu, t, 0, " W"), P.strong);
                ui::stat(ui, &format!("{}*", t.t("pwr.dc")), &shot(p.dc, t, 0, " W"), P.strong);
                ui::stat(ui, &format!("{}*", t.t(if p.calibrated { "pwr.acCal" } else { "pwr.ac" })), &shot(p.ac, t, 0, " W"), P.corona);
                ui::stat(ui, &format!("{}*", t.t("pwr.psuLoad")), &shot(p.load, t, 0, " %"), P.strong);
                ui::stat(ui, &format!("{}*", t.t("pwr.psuEff")), &shot(p.efficiency, t, 1, " %"), P.strong);
            });
            let missing: Vec<&str> = [(p.gpu, "GPU"), (p.cpu, "CPU")].into_iter().filter(|x| x.0.is_none()).map(|x| x.1).collect();
            if !missing.is_empty() {
                ui::notice(ui, P.warn, &format!("{} {}. {}", t.t("pwr.partial"), missing.join(", "), t.t("ovl.layout.sensors").replace('—', "--")));
            }
            egui::Grid::new("cost").num_columns(5).spacing([26.0, 6.0]).striped(true).show(ui, |ui| {
                for k in ["scenario", "hour", "dayCol", "month", "year"] {
                    ui.weak(t.t(&format!("pwr.{k}")));
                }
                ui.end_row();
                for (name, v) in [("GPU", p.cost_gpu), ("CPU+GPU", p.cost_both), (t.t("pwr.withExtra"), p.cost_all), (t.t("pwr.wall"), p.cost_wall)] {
                    ui.label(format!("{name}*"));
                    for x in [v.map(|c| c.hour), v.map(|c| c.day), v.map(|c| c.month()), v.map(|c| c.year())] {
                        ui.monospace(x.map_or("--".into(), |x| format!("R$ {}", t.num(x, 2))));
                    }
                    ui.end_row();
                }
            });
        });
        let s = &mut c.power;
        let before = s.clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("pwr.settings"));
            egui::Grid::new("supply").num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                let mut row = |k: &str, v: &mut f64, r, unit: &str, d: usize| {
                    let l = ui.label(t.t(k));
                    ui.add(DragValue::new(v).range(r).suffix(unit).max_decimals(d)).labelled_by(l.id);
                    ui.end_row();
                };
                row("pwr.psuWatts", &mut s.psu_watts, 100.0..=3000.0, " W", 0);
                row("pwr.extraWatts", &mut s.extra_watts, 0.0..=1000.0, " W", 0);
                row("pwr.tariff", &mut s.tariff, 0.0..=100.0, " R$/kWh", 4);
                row("pwr.hoursPerDay", &mut s.hours_per_day, 0.25..=24.0, " h", 2);
            });
            ui.horizontal(|ui| {
                ui.label(t.t("pwr.psuRating"));
                for (r, _) in RATINGS {
                    dh_core::ui::choice(ui, &mut s.psu_rating, r.into(), format!("{}{}", r[..1].to_uppercase(), &r[1..]));
                }
                dh_core::ui::choice(ui, &mut s.psu_rating, "custom".into(), t.t("pwr.custom"));
            });
            ui.horizontal(|ui| {
                ui.label(t.t("pwr.curve"));
                let own = s.psu_rating == "custom";
                let mut curve = s.curve();
                for (v, at) in curve.iter_mut().zip([10, 20, 50, 100]) {
                    ui.add_enabled(own, DragValue::new(v).range(50.0..=99.9).max_decimals(2).suffix(" %").prefix(format!("{at}%: ")));
                }
                if own {
                    s.psu_custom = curve;
                }
            });
            if let Some(m) = &s.psu_model {
                ui.label(format!("{}: {} {}{}", t.t("pwr.cat.selected"), m.brand, m.model, if m.approx10 { " *" } else { "" }));
            }
            ui::help(ui, t.t("pwr.settingsHelp"));
        });
        // changing what a catalogue unit had set means it is no longer that unit
        if s.psu_model.is_some() && (s.psu_watts, &s.psu_rating, s.psu_custom) != (before.psu_watts, &before.psu_rating, before.psu_custom) {
            s.psu_model = None;
        }
        dh_core::ui::fold(t.t("pwr.cat.title")).show(ui, |ui| self.units(ui, t, c));
        dh_core::ui::fold(t.t("pwr.cal.title")).show(ui, |ui| self.calibrate(ui, cx, c, &gpu.name, &snap.cpu_name));
    }
    fn units(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        ui::help(ui, t.t("pwr.cat.help"));
        if let Some(r) = self.catalog.poll() {
            match settle(r) {
                Ok(l) => self.units = Some(Arc::new(l)),
                Err(e) => self.say.bad(t, &e),
            }
        }
        let s = &mut c.power;
        ui.horizontal(|ui| {
            ui.label(t.t("pwr.cat.mains"));
            for v in ["115", "230"] {
                dh_core::ui::choice(ui, &mut s.mains_voltage, Some(v.into()), t.t(&format!("pwr.cat.mains{v}")));
            }
        });
        let Some(mains) = s.mains_voltage.clone() else {
            ui::help(ui, t.t("pwr.cat.mainsWhy"));
            return;
        };
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("pwr.cat.placeholder")).desired_width(280.0).char_limit(80));
            let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // with the list here, typing is searching
            if self.units.is_none() && (ui::button(ui, t.t("pwr.cat.search"), !self.catalog.running()).clicked() || go) && !self.catalog.running() {
                self.catalog.start(ui.ctx(), psu::catalog);
            }
            if self.catalog.running() {
                dh_core::ui::spinner(ui);
                ui.label(t.t("pwr.cat.loading"));
            }
        });
        let Some(l) = self.units.clone() else { return };
        // the list has 15 thousand entries: searched when the text changes, not in every frame
        let key = ui.scope_id().with("psu-search");
        let ask = (self.query.clone(), mains.clone(), l.at);
        type Hits = Arc<Vec<(psu::Entry, bool)>>;
        let hits = ui.data(|d| d.get_temp::<((String, String, i64), Hits)>(key)).filter(|x| x.0 == ask).map(|x| x.1).unwrap_or_else(|| {
            let r: Hits = Arc::new(psu::search(&l.items, &ask.0, &mains));
            ui.data_mut(|d| d.insert_temp(key, (ask, r.clone())));
            r
        });
        if hits.is_empty() && self.query.trim().len() > 1 {
            ui.label(t.t("pwr.cat.empty"));
        }
        for (e, other) in hits.iter().take(40) {
            ui.push_id(&e.id, |ui| ui.horizontal(|ui| {
                let on = s.psu_model.as_ref().is_some_and(|m| m.id == e.id);
                if ui::button(ui, t.t(if on { "pwr.cat.inUse" } else { "pwr.cat.use" }), !on).clicked() {
                    (s.psu_watts, s.psu_rating, s.psu_custom) = (e.watts.into(), "custom".into(), e.curve);
                    s.psu_model = Some(Unit { id: e.id.clone(), brand: e.brand.clone(), model: e.model.clone(), voltage: e.voltage.clone(), approx10: e.approx10 });
                }
                let volts = |v: &str| if v == "115" { "115 V" } else { "230 V" };
                ui.label(format!("{} {} · {} W · {} · {}{}", e.brand, e.model, e.watts, e.rating, e.curve.map(|x| t.num(x, 1)).join(" / "), if e.approx10 { "*" } else { "" }));
                if *other {
                    ui.colored_label(P.warn, fill(t.t("pwr.cat.onlyVolt"), &[("v", volts(&e.voltage))]));
                }
            }));
        }
        if hits.len() > 40 {
            ui::help(ui, &fill(t.t("pwr.cat.more"), &[("a", "40"), ("b", &hits.len().to_string())]));
        }
        ui::help(ui, &fill(t.t(if l.old { "pwr.cat.stale" } else { "pwr.cat.source" }), &[("n", &l.items.len().to_string()), ("d", &fsx::when(t, l.at))]));
    }
    fn calibrate(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, gpu: &str, cpu: &str) {
        let t = cx.t;
        ui::help(ui, t.t("pwr.cal.help"));
        if let Some(k) = &c.power.power_cal {
            let d = fsx::when(t, k.at);
            let applied = c.power.calibration(gpu, cpu).is_some();
            if applied {
                ui.label(fill(t.t("pwr.cal.appliedLine"), &[("d", &d), ("x", &t.num(k.extra_w, 0)), ("k", &t.num(k.eff_scale, 3))]));
            } else {
                ui::notice(ui, P.warn, &fill(t.t("pwr.cal.mismatch"), &[("d", &d)]));
            }
            if ui::danger(ui, t.t("pwr.cal.remove"), true).clicked() {
                self.uncal = true;
            }
        }
        if self.uncal {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "uncal", t.tx("Remover a calibração?", "Remove the calibration?"), t.tx("As estimativas voltam a usar só a curva da fonte. Para ter a calibração de novo é preciso medir na tomada outra vez.", "Estimates go back to using only the power supply curve. To have the calibration again you need to measure at the outlet once more."), t.t("pwr.cal.remove")) {
                self.uncal = false;
                if yes {
                    c.power.power_cal = None;
                }
            }
        }
        let w = overlay::watts();
        let Some(now) = w.last().map(|x| x.1) else {
            ui::notice(ui, P.warn, &format!("{} {}", t.t("pwr.cal.blocked"), t.t("ovl.layout.sensors").replace('—', "--")));
            return;
        };
        let steady = power::steady(&w);
        ui.horizontal(|ui| {
            ui.label(format!("{}: {} W", t.t("pwr.cal.measured"), t.num(now, 0)));
            match steady {
                Ok(_) => ui.colored_label(P.ok, t.t("pwr.cal.stable")),
                Err(s) => ui.colored_label(P.warn, format!("{} ({} %)", t.t("pwr.cal.varying"), t.num(s * 100.0, 0))),
            };
        });
        for i in 0..2 {
            ui.push_id(i, |ui| {
                ui::section(ui, t.t(if i == 0 { "pwr.cal.step1" } else { "pwr.cal.step2" }));
                if i == 0 {
                    ui::help(ui, &fill(t.t("pwr.cal.idleHelp"), &[("p", "5"), ("s", "10")]));
                } else {
                    ui::help(ui, t.tx("Ponha a GPU em carga com o teste de estresse (ou um jogo) e volte aqui. Quando o consumo estabilizar, leia o medidor e capture o ponto.", "Load the GPU with the stress test (or a game) and come back here. When the draw settles, read the meter and capture the point."));
                    if ui::button(ui, t.tx("Abrir o teste de estresse", "Open the stress test"), true).clicked() {
                        *cx.go = Some("gpubench");
                    }
                }
                let slot = if i == 0 { &mut self.idle } else { &mut self.loaded };
                if ui::button(ui, t.t("pwr.cal.capture"), steady.is_ok()).clicked() {
                    *slot = steady.ok();
                    self.fit = None;
                }
                if let Some((m, _)) = *slot {
                    ui.label(format!("{} {} W. {}", t.t("pwr.cal.capturedAt"), t.num(m, 0), t.t("pwr.cal.typeReading")));
                    let k = &mut self.meters[i];
                    ui.horizontal(|ui| {
                        dh_core::ui::choice(ui, &mut k.parts, false, t.t("pwr.cal.modeW"));
                        dh_core::ui::choice(ui, &mut k.parts, true, t.t("pwr.cal.modeVapf"));
                    });
                    ui.horizontal(|ui| {
                        let mut f = |v: &mut f64, key: &str, unit: &str| {
                            let l = ui.label(t.t(key));
                            if ui.add(DragValue::new(v).range(0.0..=3000.0).max_decimals(2).suffix(unit)).labelled_by(l.id).changed() {
                                self.fit = None;
                            }
                        };
                        if k.parts {
                            f(&mut k.v, "pwr.cal.volts", " V");
                            f(&mut k.a, "pwr.cal.amps", " A");
                            f(&mut k.pf, "pwr.cal.pf", "");
                        } else {
                            f(&mut k.w, "pwr.cal.watts", " W");
                        }
                    });
                }
            });
        }
        if let (Some(a), Some(b)) = (self.idle, self.loaded) {
            if ui::button(ui, t.tx("Calcular", "Calculate"), true).clicked() {
                let point = |m: (f64, f64), k: &Meter| k.watts().map(|w| -> Point { (m.0, m.1, w) });
                self.fit = Some(point(a, &self.meters[0]).and_then(|a| Ok([a, point(b, &self.meters[1])?])).and_then(|p| power::calibrate(p, &c.power)));
            }
        }
        match &self.fit {
            Some(Err(e)) => ui::notice(ui, P.bad, t.t(&format!("pwr.cal.err.{e}"))),
            Some(Ok(f)) => {
                ui::facts(ui, "fit", &[(t.t("pwr.cal.hidden").into(), format!("{} W", t.num(f.extra, 0))), (t.t("pwr.cal.effIdle").into(), format!("{} %", t.num(f.at[0], 1))), (t.t("pwr.cal.effLoad").into(), format!("{} %", t.num(f.at[1], 1))), (t.t("pwr.cal.scale").into(), t.num(f.scale, 3))]);
                ui::help(ui, t.t("pwr.cal.limits"));
                if ui::primary(ui, t.t("pwr.cal.save"), true).clicked() {
                    c.power.power_cal = c.power.hardware(gpu, cpu).map(|hw_id| Calibration { at: fsx::now_ms(), hw_id, extra_w: f.extra, eff_scale: f.scale });
                    if c.power.power_cal.is_none() {
                        self.fit = Some(Err("no_hw_id"));
                    } else {
                        (self.fit, self.idle, self.loaded) = (None, None, None);
                        self.say.ok(t.tx("Calibração salva. As estimativas já usam ela.", "Calibration saved. Estimates already use it."));
                    }
                }
            }
            None => {}
        }
    }
}

pub fn percent<'a>(v: &'a mut f32, r: std::ops::RangeInclusive<f32>) -> Slider<'a> {
    Slider::new(v, r).step_by(0.01).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).custom_parser(|s| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0))
}
/// Corner of the screen, as the screen, and the distance from it.
pub fn corner(ui: &mut Ui, t: &I18n, v: &mut String, x: &mut f32, y: &mut f32) {
    ui.horizontal(|ui| {
        ui.label(t.t("ovl.position"));
        egui::Grid::new("corner").spacing([3.0, 3.0]).show(ui, |ui| {
            for row in [["tl", "tc", "tr"], ["ml", "", "mr"], ["bl", "bc", "br"]] {
                for k in row {
                    if k.is_empty() {
                        ui.label("");
                        continue;
                    }
                    let name = t.t(&format!("ovl.pos.{k}")).to_string();
                    let r = ui.add(egui::Button::new("").fill(if v == k { P.corona } else { P.card }).min_size(egui::vec2(30.0, 20.0)));
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, v == k, &name));
                    if r.on_hover_text(&name).clicked() {
                        *v = k.into();
                    }
                }
                ui.end_row();
            }
        });
        for (v, k) in [(x, "ovl.offsetX"), (y, "ovl.offsetY")] {
            let l = ui.label(t.t(k));
            ui.add(DragValue::new(v).range(-4000.0..=4000.0).max_decimals(0)).labelled_by(l.id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::Page as _;
    #[test]
    fn meter_readings() {
        let m = Meter { parts: true, v: 127.0, a: 2.0, pf: 0.9, ..Default::default() };
        assert!((m.watts().unwrap() - 228.6).abs() < 1e-9);
        assert_eq!(Meter { a: 0.0, ..m }.watts(), Err("bad_amps"));
        assert_eq!(Meter::default().watts(), Err("bad_watts"));
    }
    /// The three tabs draw with the same configuration, and nothing on them changes it by itself.
    #[test]
    fn tabs_draw_without_touching_the_settings() {
        for tab in ["", "editor", "power"] {
            let c = Config::from_electron(std::path::Path::new("none"));
            let mut p = Page::default();
            (p.config, p.saved) = (Some(c.clone()), Some(c.clone()));
            p.monitors = vec![overlay::Monitor { id: r"\\.\DISPLAY1".into(), primary: true, area: [0, 0, 1920, 1080] }];
            p.open_tab(tab);
            let mut h = crate::testing::harness(p);
            h.run_steps(3);
            assert!(h.state().config == Some(c), "{tab}");
        }
    }
}
