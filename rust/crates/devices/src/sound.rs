//! Where the sound comes out and goes in: the devices, how loud each program is, and one shortcut to close the microphone.
use crate::audio::{self, Device, Engine, Format, Kind, Order, Program, State, Tone};
use crate::hotkey::{self, Hotkey, No};
use dh_core::i18n::I18n;
use dh_core::icon::Icons;
use dh_core::theme::{self, P};
use dh_core::{Background, Cx, activity, motion, settings, sys, ui};
use eframe::egui::{self, Align2, Color32, Event, FontId, Key, Pos2, Rect, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Prefs {
    /// Off until the person asks: a shortcut is taken from every other program.
    shortcut: bool,
    keys: String,
}
impl Default for Prefs {
    fn default() -> Self {
        Self { shortcut: false, keys: "Ctrl+Alt+M".into() }
    }
}
const PREFS: &str = "sound.json";
/// A test of the microphone ends by itself.
const TEST: Duration = Duration::from_secs(20);

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    #[default]
    Devices,
    Mixer,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    prefs: Prefs,
    engine: Option<Arc<Engine>>,
    hotkey: Option<Hotkey>,
    /// Why there is no shortcut although it is on.
    no: Option<No>,
    hearing: bool,
    bad_keys: bool,
    tone: Tone,
    tone_failed: Arc<Mutex<Option<String>>>,
    /// What was asked and not yet done: the handle stays under the finger.
    asked: HashMap<String, (u64, f32)>,
    /// A device that was chosen: the order, and what goes to the history when Windows did it.
    swap: Option<(u64, String)>,
    /// The microphone being tested and how loud it was, moment by moment.
    test: Option<(String, Instant)>,
    heard: VecDeque<(f64, f32)>,
    most: f32,
    icons: Icons,
}

fn icon(d: &Device) -> &'static str {
    match d.kind {
        Kind::Headphones | Kind::Headset => "Headphones",
        Kind::Screen => "Monitor",
        Kind::Digital | Kind::Line => "Plug",
        _ if d.input => "Mic",
        _ => "Volume",
    }
}
fn format(t: &I18n, f: Option<Format>) -> String {
    let Some(f) = f else { return "--".into() };
    let khz = t.num(f64::from(f.hz) / 1000.0, if f.hz % 1000 == 0 { 0 } else { 1 });
    let who = match f.channels {
        1 => t.tx("mono", "mono").to_string(),
        2 => t.tx("estéreo", "stereo").to_string(),
        6 if f.mask & 8 != 0 => "5.1".into(),
        8 if f.mask & 8 != 0 => "7.1".into(),
        n => format!("{n} {}", t.tx("canais", "channels")),
    };
    format!("{khz} kHz, {} bits, {who}", f.bits)
}

/// A line that crosses what is closed.
fn slash(ui: &Ui, c: Pos2, size: f32) {
    let d = Vec2::splat(size * 0.52);
    ui.painter().line_segment([c - d, c + d], Stroke::new(4.5, P.card));
    ui.painter().line_segment([c - d, c + d], Stroke::new(2.0, P.bad));
}
fn mute_button(ui: &mut Ui, icon: &'static str, mute: bool, name: &str) -> bool {
    let r = ui::icon_button(ui, icon, name);
    if mute {
        slash(ui, r.rect.center(), 17.0);
    }
    r.clicked()
}
/// How loud, with what is playing inside. Some: the new value.
fn fader(ui: &mut Ui, name: &str, value: f32, level: f32, mute: bool, width: f32) -> Option<f32> {
    let (r, resp) = ui.allocate_exact_size(vec2(width.max(60.0), 26.0), Sense::click_and_drag());
    let tint = ui::here(ui.ctx()).tint;
    resp.widget_info(|| WidgetInfo::slider(true, f64::from((value * 100.0).round()), name));
    let track = Rect::from_center_size(r.center(), vec2(r.width() - 16.0, 8.0));
    let mut new = None;
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        new = Some((p.x - track.left()) / track.width());
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let step = ui.input(|i| i32::from(i.key_pressed(Key::ArrowRight)) - i32::from(i.key_pressed(Key::ArrowLeft)));
        if step != 0 {
            new = Some(value + step as f32 * 0.02);
        }
    }
    let new = new.map(|v| (v.clamp(0.0, 1.0) * 100.0).round() / 100.0).filter(|n| (n - value).abs() > 0.004);
    let v = new.unwrap_or(value);
    let p = ui.painter();
    let to = |f: f32| track.with_max_x(track.left() + track.width() * f.clamp(0.0, 1.0));
    p.rect_filled(track, 4.0, P.line_strong);
    p.rect_filled(to(v), 4.0, if mute { P.faint.gamma_multiply(0.5) } else { tint.gamma_multiply(0.42) });
    if !mute && level > 0.001 {
        p.rect_filled(to(v * loud(level)), 4.0, tint);
    }
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.dragged() || resp.has_focus(), motion::FAST);
    let c = pos2(track.left() + track.width() * v, track.center().y);
    p.circle(c, 7.0 + 1.5 * hot, if mute { P.muted } else { P.strong }, Stroke::new(3.0, P.card));
    if resp.has_focus() {
        p.circle_stroke(c, 11.0, Stroke::new(1.5, P.corona));
    }
    new
}
/// The ear hears each doubling as one step: 60 dB fill the line.
fn loud(peak: f32) -> f32 {
    if peak <= 0.001 { 0.0 } else { (1.0 + peak.log10() / 3.0).clamp(0.0, 1.0) }
}
fn percent(ui: &mut Ui, v: Option<f32>) {
    let s = v.map_or("--".into(), |v| format!("{:.0}%", v * 100.0));
    ui.add_sized([40.0, 18.0], egui::Label::new(RichText::new(s).font(theme::mono(13.0)).color(P.text)));
}

impl Page {
    fn engine(&mut self, ctx: &egui::Context) -> Arc<Engine> {
        self.engine.get_or_insert_with(|| Engine::start(ctx)).clone()
    }
    /// What the shortcut should be, from what was chosen.
    fn arm(&mut self, ctx: &egui::Context) {
        self.hotkey = None; // the old one first, or the same keys would be taken
        self.no = None;
        if !self.prefs.shortcut {
            return;
        }
        let e = self.engine(ctx);
        self.hook(e);
    }
    fn hook(&mut self, e: Arc<Engine>) {
        match Hotkey::new(&self.prefs.keys, move || _ = e.send(Order::Silence { sign: Some(settings::lang()) })) {
            Ok(h) => self.hotkey = Some(h),
            Err(no) => self.no = Some(no),
        }
    }
    fn change(&mut self, ctx: &egui::Context, f: impl FnOnce(&mut Prefs)) {
        let was = self.prefs.clone();
        f(&mut self.prefs);
        if was != self.prefs {
            settings::save_later(PREFS, &self.prefs);
            self.arm(ctx);
        }
    }
    /// The value to show, and what to do with a new one.
    fn level(&mut self, ui: &mut Ui, e: &Engine, s: &State, key: &str, name: &str, now: (f32, f32, bool), width: f32, order: impl FnOnce(f32) -> Order) {
        let shown = self.asked.get(key).filter(|a| a.0 > s.done).map_or(now.0, |a| a.1);
        if let Some(v) = fader(ui, name, shown, now.1, now.2, width) {
            self.asked.insert(key.into(), (e.send(order(v)), v));
        }
        percent(ui, Some(shown));
    }

    /// One side: what is in use, its test and the others to choose.
    fn side(&mut self, ui: &mut Ui, t: &I18n, e: &Engine, s: &State, input: bool) {
        let all: Vec<_> = s.devices.iter().filter(|d| d.input == input).collect();
        ui::section(ui, if input { t.tx("Entrada", "Input") } else { t.tx("Saída", "Output") });
        let Some(d) = all.iter().find(|d| d.main).or(all.first()).copied() else {
            ui::card(ui, |ui| ui::empty(ui, if input { "Mic" } else { "Volume" }, if input { t.tx("Nenhum microfone", "No microphone") } else { t.tx("Nenhuma saída de som", "No sound output") }, t.tx("Ligue um aparelho: ele aparece aqui sozinho.", "Connect a device: it appears here by itself."), |_| ()));
            return;
        };
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            let tint = ui::here(ui.ctx()).tint;
            ui.horizontal(|ui| {
                ui::glyph(ui, icon(d), tint, 46.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(&d.name).font(theme::semibold(16.0)).color(P.strong)).truncate());
                    ui.add(egui::Label::new(RichText::new(format!("{}  {}", d.card, format(t, d.format))).size(12.0).color(P.soft)).truncate());
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let word = match (input, d.mute) {
                    (false, false) => t.tx("Tirar o som", "Mute"),
                    (false, true) => t.tx("Devolver o som", "Unmute"),
                    (true, false) => t.tx("Silenciar o microfone", "Mute the microphone"),
                    (true, true) => t.tx("Reativar o microfone", "Unmute the microphone"),
                };
                if mute_button(ui, if input { "Mic" } else { "Volume" }, d.mute, word) {
                    e.send(Order::Mute(d.id.clone(), !d.mute));
                }
                let w = ui.available_width() - 50.0;
                match d.volume {
                    Some(v) => self.level(ui, e, s, &d.id, if input { t.tx("Volume do microfone", "Microphone volume") } else { t.tx("Volume geral", "Main volume") }, (v, d.level, d.mute), w, |v| Order::Volume(d.id.clone(), v)),
                    None => _ = ui::help(ui, t.tx("Este aparelho não deixa mudar o volume.", "This device does not let its volume be changed.")),
                }
            });
            ui.add_space(2.0);
            if input { self.mic(ui, t, e, d) } else { self.room(ui, t, d) }
        });
        // the one of calls, when it is another
        if let Some(c) = all.iter().find(|c| c.calls && c.id != d.id) {
            ui.horizontal(|ui| {
                ui::icon(ui, "Users", 14.0, P.soft);
                if ui::small(ui, t.tx("Usar o principal", "Use the main one")).clicked() {
                    e.send(Order::Prefer { id: d.id.clone(), calls: true });
                }
                ui.add(egui::Label::new(RichText::new(format!("{} {}, {}", t.tx("Nas chamadas:", "In calls:"), c.name, c.card)).size(12.5).color(P.text)).truncate());
            });
        }
        for o in all.iter().filter(|o| o.id != d.id) {
            self.other(ui, t, e, o, d.calls || !o.calls);
        }
    }
    /// Another device: a click makes it the one in use.
    fn other(&mut self, ui: &mut Ui, t: &I18n, e: &Engine, d: &Device, calls: bool) {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
        let say = t.tx("Usar este", "Use this one");
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{say}: {}, {}", d.name, d.card)));
        let tint = ui::here(ui.ctx()).tint;
        let hot = ui::surface(ui, r, &resp, tint, false);
        ui::icon_at(ui, icon(d), pos2(r.left() + 25.0, r.center().y), 19.0, tint);
        let mut pressed = false;
        ui.scope_builder(UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 6.0))).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            if calls && ui::icon_button(ui, "Users", t.tx("Usar só nas chamadas", "Use only in calls")).clicked() {
                e.send(Order::Prefer { id: d.id.clone(), calls: true });
                pressed = true;
            }
            if hot > 0.02 {
                ui.label(RichText::new(say).size(12.5).color(P.strong.gamma_multiply(hot)));
            }
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.spacing_mut().interact_size.y = 0.0; // two lines, not two controls
                ui.add_space(2.0);
                for (s, f, c) in [(&d.name, theme::medium(13.5), P.strong), (&d.card, FontId::proportional(12.0), ui::quiet(hot))] {
                    ui.horizontal(|ui| {
                        ui.add_space(38.0);
                        ui.add(egui::Label::new(RichText::new(s).font(f).color(c)).truncate().selectable(false));
                    });
                }
            });
        });
        if resp.clicked() && !pressed {
            let n = e.send(Order::Prefer { id: d.id.clone(), calls: false });
            e.send(Order::Prefer { id: d.id.clone(), calls: true });
            self.swap = Some((n, d.id.clone()));
        }
    }

    /// The speakers around who listens: a click plays that one.
    fn room(&mut self, ui: &mut Ui, t: &I18n, d: &Device) {
        const TALL: f32 = 150.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        let tint = ui::here(ui.ctx()).tint;
        let head = matches!(d.kind, Kind::Headphones | Kind::Headset) && d.format.is_none_or(|f| f.channels <= 2);
        ui.painter().rect_filled(r, 12.0, P.bg);
        let c = r.center() + vec2(0.0, if head { 8.0 } else { 4.0 });
        let playing = self.tone.now().filter(|p| p.0 == d.id).map(|p| p.1);
        let time = ui.input(|i| i.time);
        let p = ui.painter();
        // who listens, seen from above; the headphones, from the front
        if head {
            let band: Vec<_> = (0..=24).map(|n| c + vec2(0.0, 4.0) + 56.0 * Vec2::angled(std::f32::consts::PI * (1.0 + n as f32 / 24.0))).collect();
            p.add(Shape::line(band, Stroke::new(8.0, P.line_strong)));
            p.circle(c + vec2(0.0, 4.0), 36.0, P.card, Stroke::new(1.2, P.line_strong));
        } else {
            for k in 1..4 {
                p.circle_stroke(c, 16.0 + k as f32 * 9.0, Stroke::new(1.0, P.line));
            }
            p.add(Shape::ellipse_filled(c, vec2(25.0, 10.0), P.raised));
            p.circle(c, 11.0, P.card, Stroke::new(1.2, P.line_strong));
        }
        let l = d.format.map(|f| audio::places(&f)).unwrap_or_default();
        let two = l.len() == 2;
        for (i, (bit, angle)) in l.iter().enumerate() {
            let at = match angle {
                Some(a) if head => c + vec2(if *a < 0.0 { -57.0 } else { 57.0 }, 10.0),
                // two of them are drawn wide apart, to be easy to reach
                Some(a) => {
                    let a = (if two { a * 2.1 } else { *a }).to_radians();
                    c + vec2(a.sin() * (r.width() * 0.36).min(150.0), -a.cos() * if a.cos() > 0.0 { 52.0 } else { 36.0 })
                }
                None => c + vec2(-(r.width() * 0.09).min(37.5), -48.0), // between the left one and the middle one
            };
            let name = channel(t, *bit);
            let size = if head { vec2(30.0, 50.0) } else { vec2(30.0, 30.0) };
            let q = Rect::from_center_size(at, size);
            let resp = ui.interact(q.expand(6.0), ui.scope_id().with(("speaker", i)), Sense::click()).on_hover_text(name);
            let on = playing == Some(i as u16);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{}: {name}", t.tx("Tocar um som", "Play a sound"))));
            let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            let p = ui.painter();
            if on {
                for w in 0..3 {
                    let f = ((time * 1.3 + f64::from(w) / 3.0) % 1.0) as f32;
                    p.circle_stroke(at, 18.0 + 26.0 * f, Stroke::new(2.0, P.corona.gamma_multiply(1.0 - f)));
                }
            }
            let line = if on { P.corona } else { P.line_strong.lerp_to_gamma(tint, 0.4 + 0.6 * hot) };
            p.rect(q, if head { 10.0 } else { 7.0 }, P.raised.lerp_to_gamma(tint, 0.12 + 0.2 * hot), Stroke::new(1.5, line), StrokeKind::Inside);
            if head {
                p.text(q.center(), Align2::CENTER_CENTER, if i == 0 { t.tx("E", "L") } else { t.tx("D", "R") }, theme::semibold(13.0), if on { P.corona } else { P.strong });
            } else {
                p.circle(at + vec2(0.0, 3.5), 7.5, P.bg, Stroke::new(1.5, if on { P.corona } else { tint }));
                p.circle_filled(at - vec2(0.0, 9.0), 2.2, if on { P.corona } else { tint });
            }
            if resp.clicked() {
                *self.tone_failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                if on { self.tone.stop() } else { self.tone.play(ui.ctx(), &d.id, i as u16, self.tone_failed.clone()) }
            }
        }
        if playing.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        ui.painter().text(pos2(r.center().x, r.bottom() - 8.0), Align2::CENTER_BOTTOM, t.tx("Clique em um lado para ouvir", "Click a side to hear it"), FontId::proportional(12.0), P.muted);
        if d.mute {
            ui.painter().text(r.left_top() + vec2(12.0, 9.0), Align2::LEFT_TOP, t.tx("Sem som", "Muted"), theme::medium(12.0), P.warn);
        }
    }

    /// How loud the microphone hears, while it is asked to.
    fn mic(&mut self, ui: &mut Ui, t: &I18n, e: &Engine, d: &Device) {
        const TALL: f32 = 150.0;
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        ui.painter().rect_filled(r, 12.0, P.bg);
        let tint = ui::here(ui.ctx()).tint;
        let time = ui.input(|i| i.time);
        if self.test.as_ref().is_some_and(|x| x.1 < Instant::now() || x.0 != d.id) {
            self.test = None;
            e.send(Order::Listen(None));
        }
        let on = self.test.is_some();
        if on {
            self.most = self.most.max(d.level);
            if self.heard.back().is_none_or(|h| time - h.0 >= 0.05) {
                self.heard.push_back((time, d.level));
            }
            while self.heard.len() > 400 {
                self.heard.pop_front();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        // the last ones from the right, each moment one bar
        let wave = Rect::from_min_max(r.min + vec2(14.0, 16.0), r.max - vec2(14.0, 50.0));
        let n = (wave.width() / 5.0) as usize;
        for i in 0..n {
            let v = self.heard.len().checked_sub(i + 1).map_or(0.0, |k| loud(self.heard[k].1));
            let x = wave.right() - 2.5 - i as f32 * 5.0;
            let h = (wave.height() * v).max(3.0);
            let color = if v > 0.985 { P.bad } else if on && v > 0.0 { P.corona.lerp_to_gamma(tint, i as f32 / n as f32) } else if v > 0.0 { tint.gamma_multiply(0.6) } else { P.line_strong };
            ui.painter().rect_filled(Rect::from_center_size(pos2(x, wave.center().y), vec2(3.0, h)), 1.5, color);
        }
        let verdict = hearing(self.most, d.mute);
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, t.tx("Volume que o microfone ouve", "How loud the microphone hears")));
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 44.0), r.max - vec2(12.0, 6.0))).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            if on {
                if ui::stop(ui, t.tx("Parar", "Stop")).clicked() {
                    self.test = None;
                    e.send(Order::Listen(None));
                }
            } else if ui::act(ui, "Mic", t.tx("Testar o microfone", "Test the microphone"), true).on_hover_text(t.tx("Abre o microfone por 20 segundos só para medir o volume. Nada é gravado.", "Opens the microphone for 20 seconds only to measure how loud it is. Nothing is recorded.")).clicked() {
                self.test = Some((d.id.clone(), Instant::now() + TEST));
                (self.heard, self.most) = (VecDeque::new(), 0.0);
                e.send(Order::Listen(Some((d.id.clone(), Instant::now() + TEST))));
            }
            ui::at_right(ui, |ui| match (on || self.most > 0.0, verdict) {
                (true, Hears::Closed) => _ = ui::badge(ui, t.tx("Microfone mudo", "Microphone muted"), P.warn),
                (true, Hears::Nothing) => _ = ui::badge(ui, t.tx("Fale algo", "Say something"), P.soft),
                (true, Hears::Low) => _ = ui::badge(ui, t.tx("Baixo", "Quiet"), P.warn),
                (true, Hears::Good) => _ = ui::badge(ui, t.tx("Bom volume", "Good volume"), P.ok),
                (true, Hears::Clips) => _ = ui::badge(ui, t.tx("Estourando: abaixe", "Clipping: turn it down"), P.bad),
                (false, _) if !d.users.is_empty() => {
                    ui.add(egui::Label::new(RichText::new(format!("{} {}", t.tx("Em uso:", "In use:"), d.users.join(", "))).size(12.0).color(P.text)).truncate());
                }
                _ => {}
            });
        });
    }

    fn program(&mut self, ui: &mut Ui, t: &I18n, e: &Engine, s: &State, p: &Program) {
        motion::staged(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
            ui.painter().add(ui::plate(r, P.card, P.line));
            let tint = ui::here(ui.ctx()).tint;
            let name = if p.key.is_empty() { t.tx("Sons do Windows", "Windows sounds") } else { &p.name };
            let pic = Rect::from_center_size(pos2(r.left() + 31.0, r.center().y), Vec2::splat(32.0));
            match self.icons.get(&p.exe) {
                Some(i) => _ = ui.painter().image(i, pic, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE),
                None => ui::icon_at(ui, if p.key.is_empty() { "Bell" } else { "AppWindow" }, pic.center(), 22.0, tint),
            }
            let inner = Rect::from_min_max(pos2(r.left() + 58.0, r.top() + 9.0), r.max - vec2(10.0, 7.0));
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(name).font(theme::medium(13.5)).color(P.strong)).truncate());
                });
                ui.horizontal(|ui| {
                    if mute_button(ui, "Volume", p.mute, &format!("{}: {name}", if p.mute { t.tx("Devolver o som", "Unmute") } else { t.tx("Tirar o som", "Mute") })) {
                        e.send(Order::ProgramMute(p.key.clone(), !p.mute));
                    }
                    let w = ui.available_width() - 50.0;
                    self.level(ui, e, s, &format!("app:{}", p.key), &format!("{}: {name}", t.tx("Volume", "Volume")), (p.volume, p.level, p.mute), w, |v| Order::ProgramVolume(p.key.clone(), v));
                });
            });
        });
    }

    /// The whole and, under it, each program.
    fn mixer(&mut self, ui: &mut Ui, t: &I18n, e: &Engine, s: &State) {
        if let Some((d, v)) = s.devices.iter().find(|d| !d.input && d.main).and_then(|d| Some((d, d.volume?))) {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::glyph(ui, icon(d), ui::here(ui.ctx()).tint, 46.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(RichText::new(format!("{}, {}", d.name, d.card)).font(theme::semibold(14.5)).color(P.strong)).truncate());
                        ui.horizontal(|ui| {
                            if mute_button(ui, "Volume", d.mute, if d.mute { t.tx("Devolver o som", "Unmute") } else { t.tx("Tirar o som", "Mute") }) {
                                e.send(Order::Mute(d.id.clone(), !d.mute));
                            }
                            let w = ui.available_width() - 50.0;
                            self.level(ui, e, s, &d.id, t.tx("Volume geral", "Main volume"), (v, d.level, d.mute), w, |v| Order::Volume(d.id.clone(), v));
                        });
                    });
                });
            });
        }
        if s.programs.is_empty() {
            ui::card(ui, |ui| ui::empty(ui, "Music", t.tx("Nenhum programa com som", "No program with sound"), t.tx("Cada um aparece aqui quando começa a tocar.", "Each one appears here when it starts to play."), |_| ()));
        }
        ui::grid(ui, 300.0, s.programs.len(), |ui, i| self.program(ui, t, e, s, &s.programs[i]));
        self.icons.keep(ui.ctx());
    }

    /// The history tells what Windows did, not what was asked.
    fn swapped(&mut self, t: &I18n, s: &State) -> bool {
        let Some((_, id)) = self.swap.take_if(|x| s.done >= x.0) else { return false };
        let Some(d) = s.devices.iter().find(|d| d.id == id && d.main) else { return false };
        activity::add("sound", if d.input { t.tx("Microfone trocado", "Microphone changed") } else { t.tx("Saída de som trocada", "Sound output changed") }, &format!("{}, {}", d.name, d.card));
        true
    }

    fn shortcut(&mut self, ui: &mut Ui, t: &I18n) {
        if !self.hearing {
            if ui::act(ui, "Keyboard", &self.prefs.keys, true).on_hover_text(t.tx("Clique e aperte outras teclas", "Click and press other keys")).clicked() {
                self.hearing = true;
                self.bad_keys = false;
                self.hotkey = None; // Windows gives the keys of a shortcut in use to nobody else
            }
            return;
        }
        ui.label(RichText::new(if self.bad_keys { t.tx("Use Ctrl ou Alt com uma letra, ou F1 a F24", "Use Ctrl or Alt with a letter, or F1 to F24") } else { t.tx("Aperte as teclas (Esc cancela)", "Press the keys (Esc cancels)") }).font(theme::medium(12.5)).color(P.corona));
        let (m, k, away) = ui.input_mut(|i| {
            let k = i.events.iter().find_map(|e| if let Event::Key { key, pressed: true, repeat: false, .. } = e { Some(*key) } else { None });
            i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
            (i.modifiers, k, i.pointer.any_pressed() || !i.focused)
        });
        let new = match k {
            Some(Key::Escape) => None,
            Some(k) => match hotkey::written(m, k) {
                Some(s) => Some(s),
                None => return self.bad_keys = true,
            },
            None if away => None,
            None => return,
        };
        self.hearing = false;
        if let Some(s) = new {
            self.prefs.keys = s;
            settings::save_later(PREFS, &self.prefs);
        }
        self.arm(ui.ctx());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hears {
    Closed,
    Nothing,
    Low,
    Good,
    Clips,
}
/// From the loudest moment of a test.
fn hearing(most: f32, mute: bool) -> Hears {
    match most {
        _ if mute => Hears::Closed,
        m if m < 0.01 => Hears::Nothing,
        m if m < 0.1 => Hears::Low,
        m if m < 0.98 => Hears::Good,
        _ => Hears::Clips,
    }
}
fn channel<'a>(t: &I18n, bit: u32) -> &'a str {
    match bit {
        0x1 => t.tx("Esquerda", "Left"),
        0x2 => t.tx("Direita", "Right"),
        0x4 => t.tx("Centro", "Center"),
        0x8 => t.tx("Graves", "Subwoofer"),
        0x10 => t.tx("Trás, à esquerda", "Back left"),
        0x20 => t.tx("Trás, à direita", "Back right"),
        0x100 => t.tx("Trás", "Back"),
        0x200 => t.tx("Lado esquerdo", "Side left"),
        0x400 => t.tx("Lado direito", "Side right"),
        0x40 => t.tx("Frente, à esquerda do centro", "Front, left of center"),
        _ => t.tx("Frente, à direita do centro", "Front, right of center"),
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        self.prefs = settings::load(PREFS);
        self.arm(ctx);
        if self.engine.is_none() && audio::owes() {
            self.engine(ctx); // a microphone is still muted by us
        }
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.tone.stop();
        self.test = None;
        if let Some(e) = &self.engine {
            e.seen(false);
        }
        // left while the keys were being chosen: the ones of before go on
        if std::mem::take(&mut self.hearing) && self.prefs.shortcut && let Some(e) = self.engine.clone() {
            self.hook(e);
        }
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.hotkey = None;
        let s = self.engine.as_ref()?.state();
        (!s.muted_by_us.is_empty()).then(|| Box::new(move || audio::give_back(&s.muted_by_us, &s.away)) as _)
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = self.engine.as_ref()?.state();
        (!s.muted_by_us.is_empty()).then(|| (t.tx("Microfone mudo", "Microphone muted").into(), P.warn))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let what = t.tx("Silencia e reativa o microfone em qualquer programa", "Mutes and unmutes the microphone in any program");
        Some(Background { on: self.prefs.shortcut, line: format!("{what}: {}", self.prefs.keys) })
    }
    fn set_background(&mut self, on: bool, ctx: &egui::Context) {
        self.change(ctx, |p| p.shortcut = on);
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = if tab.starts_with("mixer") { Tab::Mixer } else { Tab::Devices };
        #[cfg(debug_assertions)]
        if tab.ends_with("demo") {
            self.engine = Some(Engine::deaf(demo()));
            self.heard = (0..300).map(|n| (f64::from(n), 0.35 * (n as f32 * 0.21).sin().abs() * (n as f32 * 0.043).cos().abs())).collect();
            self.most = 0.35;
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let e = self.engine(ui.ctx());
        if e.seen(true) {
            self.test = None; // the window was away, and the microphone was closed
        }
        // in silence nothing else draws, and the engine rests when nobody does
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let s = e.state();
        ui::head(ui, t, |ui| {
            if ui::act(ui, "ExternalLink", t.tx("Som do Windows", "Windows sound"), true).clicked() {
                sys::open_settings("ms-settings:sound");
            }
        });
        self.swapped(t, &s);
        let bad = s.failed.clone().map(|f| f.1).or_else(|| self.tone_failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone());
        if let Some(b) = &bad {
            ui::notice(ui, P.bad, &format!("{} {b}", t.tx("O Windows não fez a mudança:", "Windows did not make the change:")));
            if self.test.is_some() && ui::small(ui, t.tx("Permissões do microfone", "Microphone permissions")).clicked() {
                sys::open_settings("ms-settings:privacy-microphone");
            }
        }
        if !s.ready {
            if bad.is_none() {
                ui::waiting(ui, t, None, 2, 240.0);
            }
            return;
        }
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Devices, "Headphones", t.tx("Aparelhos", "Devices")), (Tab::Mixer, "Sliders", t.tx("Programas", "Programs"))]);
        if self.tab == Tab::Mixer {
            return self.mixer(ui, t, &e, &s);
        }
        if ui.available_width() > 720.0 {
            ui.columns(2, |c| {
                self.side(&mut c[0], t, &e, &s, false);
                self.side(&mut c[1], t, &e, &s, true);
            });
        } else {
            self.side(ui, t, &e, &s, false);
            self.side(ui, t, &e, &s, true);
        }
        ui.add_space(6.0);
        ui::card(ui, |ui| {
            let mut on = self.prefs.shortcut;
            ui::setting(ui, "Mic", t.tx("Microfone mudo", "Mute the microphone"), t.tx("Um atalho silencia todos os microfones, em qualquer programa ou jogo, e depois reativa.", "One shortcut mutes every microphone, in any program or game, and brings them back."), |ui| {
                ui::switch(ui, &mut on, t.tx("Microfone mudo por atalho", "Mute the microphone by shortcut"));
                self.shortcut(ui, t);
                let muted = s.devices.iter().filter(|d| d.input).find(|d| d.main || d.calls).is_some_and(|d| d.mute);
                if s.devices.iter().any(|d| d.input) && ui::act(ui, "Mic", if muted { t.tx("Reativar", "Unmute") } else { t.tx("Silenciar", "Mute") }, true).clicked() {
                    e.send(Order::Silence { sign: None });
                }
            });
            self.change(ui.ctx(), |p| p.shortcut = on);
            match self.no {
                Some(No::Taken) => ui::notice(ui, P.warn, t.tx("Outro programa já usa esse atalho. Escolha outras teclas.", "Another program already uses this shortcut. Choose other keys.")),
                Some(No::Invalid) => ui::notice(ui, P.warn, t.tx("Esse atalho não serve. Escolha outras teclas.", "This shortcut does not work. Choose other keys.")),
                None => {}
            }
        });
    }
}

/// Made-up devices, to look at the page without opening any.
#[cfg(any(test, debug_assertions))]
fn demo() -> State {
    let d = |id: &str, name: &str, card: &str, input, kind, main, calls| Device { id: id.into(), name: name.into(), card: card.into(), input, kind, main, calls, volume: Some(if input { 0.82 } else { 0.46 }), format: Some(Format { hz: 48000, bits: 24, channels: if kind == Kind::Speakers { 6 } else { 2 }, mask: if kind == Kind::Speakers { 0x3F } else { 3 } }), level: if main && !input { 0.2 } else { 0.0 }, ..Default::default() };
    let mut devices = vec![d("a", "Fones de ouvido", "USB Audio Device", false, Kind::Headphones, true, false), d("b", "Alto-falantes", "Realtek(R) Audio", false, Kind::Speakers, false, false), d("c", "Monitor", "High Definition Audio", false, Kind::Screen, false, true), d("d", "Microfone", "USB Audio Device", true, Kind::Microphone, true, true), d("e", "Webcam", "HD Camera", true, Kind::Microphone, false, false)];
    devices[3].users = vec!["Discord".into()];
    let p = |key: &str, name: &str, volume, level, mute| Program { key: key.into(), exe: key.into(), name: name.into(), volume, level, mute, playing: level > 0.0 };
    State { ready: true, devices, programs: vec![p("game", "Game", 1.0, 0.4, false), p("music", "Music", 0.3, 0.1, false), p("chat", "Chat", 0.7, 0.0, true), p("", "", 0.5, 0.0, false)], ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::harness;
    use dh_core::Page as _;
    use egui_kittest::kittest::Queryable as _;

    #[test]
    fn words_of_the_page() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let f = |hz, channels, mask| format(&t, Some(Format { hz, bits: 16, channels, mask }));
        assert_eq!([f(44_100, 2, 3), f(192_000, 6, 0x3F), f(48_000, 4, 0)], ["44,1 kHz, 16 bits, estéreo", "192 kHz, 16 bits, 5.1", "48 kHz, 16 bits, 4 canais"]);
        assert_eq!([0.0, 0.05, 0.5, 1.0].map(|m| hearing(m, false)), [Hears::Nothing, Hears::Low, Hears::Good, Hears::Clips]);
        assert_eq!(hearing(0.5, true), Hears::Closed);
        assert!(loud(0.0) == 0.0 && loud(1.0) == 1.0 && (loud(0.1) - 0.667).abs() < 0.01);
    }
    #[test]
    fn everything_is_on_the_page_and_the_handle_stays() {
        let mut h = harness(Page { engine: Some(Engine::deaf(demo())), ..Default::default() });
        h.run_steps(3);
        for w in ["Usar este: Alto-falantes, Realtek(R) Audio", "Tocar um som: Esquerda", "Nas chamadas: Monitor, High Definition Audio", "Em uso: Discord"] {
            assert!(h.query_by_label(w).is_some(), "{w}");
        }
        // nothing answers: what was asked stays under the finger
        h.get_by_label("Volume geral").focus();
        h.run_steps(1);
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
        assert!((h.state().asked["a"].1 - 0.48).abs() < 0.001);
        h.get_by_label("Programas").click();
        h.run_steps(3);
        for w in ["Sons do Windows", "Devolver o som: Chat", "Volume: Game", "Volume geral"] {
            assert!(h.query_by_label(w).is_some(), "{w}");
        }
        assert!(!h.state().prefs.shortcut && h.state().hotkey.is_none(), "off until it is asked for");
    }
    /// Another device goes to the history only when Windows says that it is the one in use.
    #[test]
    fn a_refused_device_is_not_in_the_history() {
        let mut h = harness(Page { engine: Some(Engine::deaf(demo())), ..Default::default() });
        h.run_steps(3);
        h.get_by_label("Usar este: Alto-falantes, Realtek(R) Audio").click();
        h.run_steps(3);
        assert_eq!(h.state().swap, Some((2, "b".into())), "nothing answered yet");
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        assert!(!h.state_mut().swapped(&t, &State { done: 2, ..demo() }), "the one of before is still in use");
        assert_eq!(h.state().swap, None);
        let mut s = State { done: 2, ..demo() };
        s.devices[1].main = true;
        h.state_mut().swap = Some((1, "b".into()));
        assert!(h.state_mut().swapped(&t, &s));
    }
    /// The keys are only read: no shortcut is taken in this PC.
    #[test]
    fn the_shortcut_is_chosen_by_pressing_it() {
        let mut h = harness(Page { engine: Some(Engine::deaf(demo())), ..Default::default() });
        h.run_steps(3);
        let press = |h: &mut egui_kittest::Harness<Page>, m, k| {
            h.key_press_modifiers(m, k);
            h.run_steps(2);
        };
        h.get_by_label("Ctrl+Alt+M").click();
        h.run_steps(2);
        press(&mut h, egui::Modifiers::NONE, Key::M);
        assert!(h.state().hearing && h.state().bad_keys);
        press(&mut h, egui::Modifiers::NONE, Key::Escape);
        assert!(!h.state().hearing);
        assert_eq!(h.state().prefs.keys, "Ctrl+Alt+M");
        assert!(h.state().badge(&I18n::new(dh_core::i18n::Lang::Pt)).is_none());
    }
}
