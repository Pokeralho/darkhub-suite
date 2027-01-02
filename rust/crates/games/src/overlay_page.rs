//! The page of the overlay: how it looks and where it goes, when it shows, and the games it measured. The editor of the
//! user's own layouts is in `overlay_editor.rs`.
use crate::float::{self, Sky};
use crate::fsx::{self, Res};
use crate::hud::{self, PREVIEW, Phase};
use crate::layout::{self, CORNERS, Layout, Now, PRESETS, READY, SAMPLE};
use crate::overlay::{self, Config, ENGINE, Engine, Look, Meter, Order, Past, View};
use crate::overlay_editor::Editor;
use crate::power::{self, Calibration, Point, RATINGS, Unit};
use crate::psu::{self, Catalog};
use crate::say::{Say, fill, settle};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Background, Cx, motion, nav, sys};
use eframe::egui::{self, Color32, DragValue, Event, Key, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Look,
    When,
    Sessions,
}

pub struct Page {
    engine: Arc<Engine>,
    tab: Tab,
    sky: Sky,
    editor: Option<Editor>,
    /// Layouts with changes that nobody saved, left when a link led to another part of the page.
    drafts: Vec<Editor>,
    /// Asked by a link: the editor opens when the settings are here.
    edit: bool,
    /// The ready-made layouts without the blocks that the user took out, for the cards.
    cards: (Option<Vec<String>>, Vec<Layout>),
    /// A layout pasted by somebody.
    code: Option<String>,
    delete: bool,
    screens: Vec<sys::Screen>,
    look: Job<(Vec<sys::Screen>, Vec<(u32, String)>)>,
    programs: Vec<(u32, String)>,
    /// When the page was last drawn.
    seen: f64,
    /// The shortcut that is being pressed.
    hearing: Option<usize>,
    /// The game whose page sent the user here: its program and its name.
    focus: Option<(String, String)>,
    open: Option<i64>,
    forget: bool,
    folder: Ask<PathBuf>,
    bill: Bill,
    say: Say,
}
impl Default for Page {
    fn default() -> Self {
        Self::new(ENGINE.clone())
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        overlay::follow();
        self.engine.start(ctx);
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let e = self.engine.clone();
        Some(Box::new(move || e.quit()))
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.hear(None);
    }
    fn open_tab(&mut self, id: &str) {
        self.hear(None);
        // the way back from a game: the page is as it was left, also in the middle of an edit
        if id.is_empty() || id == "editor" && self.editor.is_some() {
            return;
        }
        if let (Some(e), Some(c)) = (self.editor.take(), self.engine.config()) && e.unsaved(&c) {
            self.drafts.push(e);
        }
        self.focus = None;
        (self.edit, self.bill.open) = (id == "editor", id == "power");
        self.tab = match id {
            "when" => Tab::When,
            "sessions" | "power" => Tab::Sessions,
            _ => Tab::Look,
        };
        if let Some(p) = id.strip_prefix("game:").map(Path::new) {
            let text = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            (self.tab, self.focus) = (Tab::When, Some((text(p.file_name()), text(p.file_stem()))).filter(|f| !f.0.is_empty()));
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let v = self.engine.view();
        match (&v.now.frames, v.phase) {
            (Some(f), Phase::Live) => Some((format!("{:.0} FPS", f.fps), P.ok)),
            _ => self.engine.on().then(|| (t.tx("Ligado", "On").into(), P.ok)),
        }
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let v = self.engine.view();
        let line = if v.phase == Phase::Off { t.tx("FPS e temperaturas por cima do jogo, sozinho, quando ele abre.", "FPS and temperatures over the game, by itself, when it opens.").into() } else { state(t, &v, "") };
        Some(Background { on: self.engine.on(), line })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        self.engine.change(|c| c.settings.on = on);
    }
    fn choose(&mut self, on: bool, _: &I18n, _: &egui::Context) -> bool {
        // the worker is still reading: until then `change` does nothing, and `background` says off
        let Some(c) = self.engine.config() else { return false };
        if c.settings.on != on {
            self.engine.change(|c| c.settings.on = on);
            self.engine.keep();
        }
        true
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.engine.watch(t);
        let (v, Some(was)) = (self.engine.view(), self.engine.config()) else {
            self.engine.need(ui.ctx());
            ui::page(ui, nav::name(t, "overlay"), "", |_| {});
            ui::waiting(ui, t, None, 2, 190.0);
            return;
        };
        let time = ui.input(|i| i.time);
        if time - std::mem::replace(&mut self.seen, time) > 1.0 {
            // nobody was looking: the engine does not wait for new keys any more either
            self.hear(None);
            if !self.look.running() {
                self.look.start(ui.ctx(), || (sys::screens(), overlay::programs()));
            }
        }
        if let Some(Ok(l)) = self.look.poll() {
            (self.screens, self.programs) = l;
        }
        let mut c = (*was).clone();
        let live = (v.phase == Phase::Live && v.now.frames.is_some()).then(|| v.now.clone());
        if std::mem::take(&mut self.edit) {
            self.editor = Some(Editor::open(t, &mut c));
        }
        match &mut self.editor {
            Some(e) => {
                if e.show(ui, t, &mut c, live) {
                    self.editor = None;
                }
            }
            None => self.main(ui, cx, &mut c, &v, live),
        }
        if c != *was {
            self.engine.set(c);
        }
    }
}

/// What the overlay is doing. `keys`: the shortcut that shows it.
pub fn state(t: &I18n, v: &View, keys: &str) -> String {
    let game = v.who.as_ref().map_or("", |w| w.name.as_str());
    let say = |pt, en| fill(t.tx(pt, en), &[("g", game), ("k", keys), ("n", &format!("{:.0}", v.left.ceil()))]);
    match v.phase {
        Phase::Off => say("Desligado. Ligue e entre no jogo: ele aparece sozinho.", "Off. Turn it on and start the game: it shows by itself."),
        Phase::Armed => say("Ligado. Aparece sozinho quando um jogo abrir.", "On. It shows by itself when a game opens."),
        Phase::Preview => say("Prévia na tela por mais {n} s.", "Preview on the screen for {n} s more."),
        Phase::Waiting => say("{g} abriu. O overlay entra no primeiro quadro.", "{g} opened. The overlay comes in with the first frame."),
        Phase::Measuring => say("Medindo {g}…", "Measuring {g}…"),
        Phase::Live => say("Na tela, em {g}.", "On the screen, in {g}."),
        Phase::Hidden if keys.is_empty() => say("Escondido em {g}.", "Hidden in {g}."),
        Phase::Hidden => say("Escondido em {g}. {k} mostra de novo.", "Hidden in {g}. {k} shows it again."),
        Phase::Away => say("{g} está em segundo plano. O overlay volta com ele.", "{g} is in the background. The overlay comes back with it."),
        Phase::Silent => say("{g} não mostra quadros para medir.", "{g} shows no frames to measure."),
    }
}
/// Names of the ready-made layouts and of the classics.
pub fn title(t: &I18n, id: &str) -> String {
    READY.iter().find(|r| r.0 == id).map_or_else(|| t.t(&format!("ovle.preset.{id}")).to_string(), |r| t.tx(r.1, r.2).into())
}

// ------------------------------------------------------------------- controls
/// The monitor with the eight places of the overlay. True when another one was chosen.
pub fn places(ui: &mut Ui, t: &I18n, v: &mut String, wide: f32) -> bool {
    let size = vec2(wide, (wide * 0.54).round());
    let (all, _) = ui.allocate_exact_size(size + vec2(0.0, 11.0), Sense::hover());
    let (r, p, id) = (Rect::from_min_size(all.min, size), ui.painter(), ui.scope_id().with("places"));
    // its foot
    let foot = pos2(r.center().x, r.bottom());
    p.rect_filled(Rect::from_center_size(foot + vec2(0.0, 4.0), vec2(wide * 0.10, 8.0)), 0, P.line);
    p.rect_filled(Rect::from_center_size(foot + vec2(0.0, 9.5), vec2(wide * 0.30, 3.0)), 1.5, P.line_strong);
    p.rect(r, 8.0, P.bg, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    let screen = r.shrink(5.0);
    float::scene(p, screen, Sky::Night);
    let slot = vec2(wide * 0.25, size.y * 0.19).round();
    let spot = |c: &str| Rect::from_min_size(float::place(screen.shrink(6.0), slot, c, Vec2::ZERO), slot);
    let mut new = None;
    for c in CORNERS {
        let (at, on) = (spot(c), v == c);
        let name = t.t(&format!("ovl.pos.{c}")).to_string();
        let resp = ui.interact(at.expand(5.0), id.with(c), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, &name));
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
        let p = ui.painter();
        p.rect(at, 4.0, Color32::from_white_alpha((14.0 + 30.0 * hot) as u8), Stroke::new(1.0, Color32::from_white_alpha((36.0 + 80.0 * hot) as u8)), StrokeKind::Inside);
        if resp.has_focus() {
            p.rect_stroke(at.expand(2.0), 6.0, Stroke::new(1.5, P.corona), StrokeKind::Outside);
        }
        if resp.on_hover_text(name).clicked() && !on {
            new = Some(c);
        }
    }
    if CORNERS.contains(&v.as_str()) {
        // the overlay slides to its new place
        let to = spot(v).min - r.min;
        let at = r.min + vec2(motion::to(ui.ctx(), id.with("x"), to.x, motion::BASE), motion::to(ui.ctx(), id.with("y"), to.y, motion::BASE));
        let at = Rect::from_min_size(at, slot);
        let p = ui.painter();
        p.rect_filled(at, 4.0, P.corona);
        let fps = SAMPLE.frames.as_ref().map_or(0.0, |f| f.fps);
        let g = ui::text_in(ui, &format!("{fps:.0}"), theme::semibold((slot.y * 0.62).min(13.0)), P.ink, slot.x, 1);
        p.galley(at.center() - g.size() / 2.0, g, P.ink);
    }
    if let Some(c) = new {
        *v = c.into();
    }
    new.is_some()
}
/// A number to drag or to type. Where people write a comma it has one, and both signs are understood.
pub fn digits<'a, N: egui::emath::Numeric>(t: &I18n, v: &'a mut N, most: usize) -> DragValue<'a> {
    let comma = t.lang == Lang::Pt;
    DragValue::new(v).max_decimals(most).custom_formatter(move |v, d| {
        let s = egui::emath::format_with_decimals_in_range(v, d);
        if comma { s.replace('.', ",") } else { s }
    }).custom_parser(typed)
}
fn typed(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse().ok()
}
/// A share of something: its name, how much, and the line to drag. The number can be typed too.
pub fn level(ui: &mut Ui, name: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>) -> Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        // the number ends where the line ends, whatever its width
        (ui.spacing_mut().interact_size, ui.spacing_mut().button_padding) = (vec2(0.0, 18.0), vec2(0.0, 1.0));
        ui.horizontal(|ui| {
            let l = ui.label(RichText::new(name).size(12.5).color(if ui.is_enabled() { P.soft } else { P.muted }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let none = Color32::TRANSPARENT;
                let w = &mut ui.visuals_mut().widgets;
                (w.inactive.weak_bg_fill, w.inactive.bg_stroke) = (none, Stroke::NONE);
                ui.add(DragValue::new(v).range(r.clone()).speed(0.005).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).custom_parser(percent)).labelled_by(l.id);
            });
        });
        ui.spacing_mut().slider_width = ui.available_width();
        let s = ui.add(egui::Slider::new(v, r).step_by(0.01).show_value(false));
        s.widget_info(|| WidgetInfo::labeled(Role::Slider, true, name));
        s
    }).inner
}
fn percent(s: &str) -> Option<f64> {
    typed(s.trim().trim_end_matches('%')).map(|v| v / 100.0)
}
/// Distance from the corner, for who wants it exact.
pub fn offsets(ui: &mut Ui, t: &I18n, x: &mut f32, y: &mut f32) {
    ui.horizontal(|ui| {
        let mut both = [("X", "ovl.offsetX", x), ("Y", "ovl.offsetY", y)];
        if ui.layout().prefer_right_to_left() {
            both.reverse();
        }
        for (name, key, v) in both {
            let r = ui.add(DragValue::new(v).range(-4000.0..=4000.0).max_decimals(0).prefix(format!("{name}  ")));
            r.widget_info(|| WidgetInfo::labeled(Role::SpinButton, true, t.t(key)));
            r.on_hover_text(t.t(key));
        }
    });
}

/// What `stage` drew.
pub struct Staged {
    pub blocks: Vec<(String, Rect)>,
    /// Where it was dropped: the corner and the distance from it.
    pub dropped: Option<(&'static str, Vec2)>,
}
/// A layout at its place on a screen in miniature: in its real size when it fits, and always whole. It can be dragged
/// with `drag`. `id` keeps its size between frames.
#[allow(clippy::too_many_arguments)]
pub fn stage(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, t: &I18n, r: Rect, l: &Layout, n: &Now, (scale, opacity): (f32, f32), drag: bool) -> Staged {
    let id = ui.scope_id().with(("stage", id, &l.id));
    // its real size, with what it had to be measured again for: letters are not exactly half as wide at half the size
    #[derive(Clone, Copy)]
    struct Known {
        size: Vec2,
        scale: f32,
        k: f32,
        drawn: Vec2,
    }
    let mut known = ui.data(|d| d.get_temp::<Known>(id)).filter(|m| m.scale == scale).unwrap_or_else(|| {
        let mut child = ui.new_child(UiBuilder::new().id_salt((id, "size")).max_rect(Rect::from_min_size(r.min, Vec2::splat(4000.0))).invisible());
        Known { size: layout::draw(&mut child, l, t, n, scale, opacity, None).rect.size(), scale, k: 0.0, drawn: Vec2::ZERO }
    });
    let size = known.size;
    let k = (r.width() / (size.x + 32.0)).min(r.height() / (size.y + 32.0)).min(1.0);
    let area = [0, 0, (r.width() / k) as i32, (r.height() / k) as i32];
    let at = hud::spot(area, 1.0, size, &l.anchor, vec2(l.offset_x, l.offset_y));
    let mut at = vec2(at[0] as f32, at[1] as f32) * k;
    let mut dropped = None;
    if drag {
        let resp = ui.interact(Rect::from_min_size(r.min + at, size * k), id.with("drag"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
        resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, t.tx("Prévia do overlay, arraste para mudar de lugar", "Overlay preview, drag to move it")));
        let moved = ui.data(|d| d.get_temp::<Vec2>(resp.id)).unwrap_or_default() + resp.drag_delta();
        at += moved;
        ui.data_mut(|d| d.insert_temp(resp.id, if resp.dragged() { moved } else { Vec2::ZERO }));
        if resp.drag_stopped() && moved != Vec2::ZERO {
            let to = at / k;
            dropped = Some(hud::dropped(area, 1.0, size, &l.theme.shape, [to.x as i32, to.y as i32]));
        }
    }
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(Rect::from_min_size(r.min + at, Vec2::splat(4000.0))));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    let d = layout::draw(&mut child, l, t, n, scale * k, opacity, None);
    if known.k == k && (d.rect.size() - known.drawn).abs().max_elem() > 1.0 {
        // something in it changed
        ui.data_mut(|m| m.remove::<Known>(id));
        ui.ctx().request_discard("the layout has another size");
    } else {
        (known.k, known.drawn) = (k, d.rect.size());
        ui.data_mut(|m| m.insert_temp(id, known));
    }
    Staged { blocks: d.blocks, dropped }
}
/// The body of a monitor. Gives its screen.
pub fn monitor(ui: &Ui, r: Rect, sky: Sky) -> Rect {
    ui.painter().rect(r, 12.0, P.bg, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    let screen = r.shrink(8.0);
    float::scene(ui.painter(), screen, sky);
    screen
}
/// What is behind the overlay, and whether its numbers are real.
/// `anchor`: where the layout is. This goes to the other side.
pub fn skies(ui: &mut Ui, t: &I18n, screen: Rect, sky: &mut Sky, live: bool, anchor: &str) {
    let word = if live { t.tx("Ao vivo", "Live") } else { t.tx("Exemplo", "Sample") };
    let g = ui::text_in(ui, word, theme::medium(11.5), if live { P.ok } else { P.soft }, 120.0, 1);
    let size = vec2(118.0 + g.size().x + 10.0, 26.0);
    let left = if anchor.ends_with('r') { screen.left() + 10.0 } else { screen.right() - 10.0 - size.x };
    let r = Rect::from_min_size(pos2(left, screen.bottom() - 36.0), size);
    ui.painter().rect_filled(r, 8.0, Color32::from_black_alpha(185));
    for (i, (s, name)) in [(Sky::Dusk, t.tx("Entardecer", "Dusk")), (Sky::Day, t.tx("Dia", "Day")), (Sky::Night, t.tx("Noite", "Night"))].into_iter().enumerate() {
        let at = Rect::from_min_size(r.min + vec2(5.0 + i as f32 * 36.0, 4.0), vec2(32.0, 18.0));
        let resp = ui.interact(at.expand(2.0), ui.scope_id().with(("sky", i)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, *sky == s, name));
        float::scene(ui.painter(), at, s);
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
        let edge = if *sky == s { P.corona } else { Color32::from_white_alpha((50.0 + 110.0 * hot) as u8) };
        ui.painter().rect_stroke(at, 0, Stroke::new(if *sky == s { 1.5 + hot } else { 1.0 }, edge), StrokeKind::Outside);
        if resp.on_hover_text(name).clicked() {
            *sky = s;
        }
    }
    ui.painter().galley(pos2(r.right() - 10.0 - g.size().x, r.center().y - g.size().y / 2.0), g, P.soft);
}
/// A layout to choose, as it looks on a screen.
pub fn card(ui: &mut Ui, t: &I18n, l: &Layout, name: &str, on: bool, sky: Sky, tall: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let hot = ui::surface(ui, r, &resp, P.corona, on);
    let foot = if tall > 100.0 { 32.0 } else { 24.0 };
    let screen = Rect::from_min_max(r.min + vec2(9.0, 9.0), r.max - vec2(9.0, foot));
    float::scene(ui.painter(), screen, sky);
    stage(ui, (name, &l.id), t, screen.shrink(1.0), l, &SAMPLE, (1.0, 1.0), false);
    let c = if on { P.strong } else { P.text.lerp_to_gamma(P.strong, hot) };
    let g = ui::text_in(ui, name, if on { theme::semibold(12.5) } else { theme::medium(12.5) }, c, r.width() - 46.0, 1);
    let y = r.bottom() - foot / 2.0;
    ui.painter().galley(pos2(r.left() + 11.0, y - g.size().y / 2.0), g, c);
    let v = motion::on(ui.ctx(), resp.id.with("on"), on, motion::BASE);
    if v > 0.0 {
        let at = pos2(r.right() - 18.0, y);
        ui.painter().circle_filled(at, 8.0 * v, P.corona);
        ui::icon_at(ui, "Check", at, 10.0 * v, P.ink);
    }
    resp
}

// ----------------------------------------------------------------------- page
impl Page {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine, tab: Tab::Look, sky: Sky::Dusk, editor: None, drafts: vec![], edit: false, cards: (None, vec![]), code: None, delete: false, screens: vec![], look: Job::default(), programs: vec![], seen: f64::MIN, hearing: None, focus: None, open: None, forget: false, folder: Ask::default(), bill: Bill::default(), say: Say::default() }
    }
    fn main(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, v: &View, live: Option<Arc<Now>>) {
        let (t, e) = (cx.t, self.engine.clone());
        // keys that Windows did not give are not promised
        let keys = if v.keys[0].is_some() { "" } else { c.settings.hotkey.as_str() };
        ui::page(ui, nav::name(t, "overlay"), &state(t, v, keys), |ui| {
            if !c.settings.on {
                if ui::go(ui, "Power", t.tx("Ligar overlay", "Turn on overlay"), true).clicked() {
                    c.settings.on = true;
                    e.send(Order::Preview(PREVIEW));
                }
            } else if ui::act(ui, "Power", t.tx("Desligar", "Turn off"), true).clicked() {
                c.settings.on = false;
            }
            match v.phase {
                Phase::Preview => {
                    if ui::act(ui, "X", t.tx("Fechar a prévia", "Close the preview"), true).clicked() {
                        e.send(Order::Preview(0.0));
                    }
                }
                Phase::Live | Phase::Measuring | Phase::Silent => {
                    if ui::act(ui, "EyeOff", t.tx("Esconder", "Hide"), true).clicked() {
                        e.send(Order::Hide(true));
                    }
                }
                Phase::Hidden => {
                    if ui::act(ui, "Eye", t.tx("Mostrar", "Show"), true).clicked() {
                        e.send(Order::Hide(false));
                    }
                }
                _ => {
                    if ui::act(ui, "Eye", t.tx("Testar na tela", "Try it on the screen"), true).clicked() {
                        e.send(Order::Preview(20.0));
                    }
                }
            }
        });
        self.trouble(ui, t, v, c);
        self.say.show(ui);
        if let Some(e) = self.drafts.last() {
            if ui::act(ui, "Edit3", &fill(t.tx("Continuar editando {n}", "Continue editing {n}"), &[("n", e.name())]), true).clicked() {
                self.editor = self.drafts.pop();
            }
            ui.add_space(4.0);
        }
        let before = self.tab;
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Look, "Palette", t.tx("Aparência", "Look")), (Tab::When, "Timer", t.tx("Quando aparece", "When it shows")), (Tab::Sessions, "History", t.tx("Sessões", "Sessions"))]);
        if before != self.tab {
            self.hear(None);
            self.focus = None;
        }
        match self.tab {
            Tab::Look => self.look(ui, cx, c, live),
            Tab::When => self.when(ui, t, c, v),
            Tab::Sessions => self.sessions(ui, cx, c, v),
        }
    }
    /// What keeps the overlay from working, and what to do about it.
    fn trouble(&mut self, ui: &mut Ui, t: &I18n, v: &View, c: &Config) {
        match &v.meter {
            Meter::Fetching(p) => {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(t.tx("Baixando o medidor de quadros, da Intel. Só desta vez.", "Downloading Intel's frame meter. Only this once."));
                    ui::bar(ui, *p, P.corona, 160.0);
                });
                ui.add_space(6.0);
            }
            Meter::Failed(f) => {
                ui::notice(ui, P.bad, &format!("{} {}", f.text(t), t.tx("Sem ele, o overlay mostra só temperaturas e uso.", "Without it the overlay shows only temperatures and usage.")));
                if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    self.engine.send(Order::Retry);
                }
                ui.add_space(6.0);
            }
            _ => {}
        }
        if let Some(g) = v.exclusive.as_ref().filter(|_| c.settings.on || v.who.is_some()) {
            ui::notice(ui, P.warn, &fill(t.tx("{g} usa tela cheia exclusiva: nenhuma janela aparece por cima dele. No jogo, escolha tela cheia sem bordas.", "{g} uses exclusive full screen: no window can be over it. In the game, choose borderless full screen."), &[("g", g)]));
        }
        for (k, keys) in v.keys.iter().zip([&c.settings.hotkey, &c.settings.panel_key]) {
            if let Some(k) = k {
                ui::notice(ui, P.warn, &format!("{keys}: {}", t.t(k)));
            }
        }
        if self.tab != Tab::When && v.keys.iter().any(Option::is_some) && ui::act(ui, "Keyboard", t.tx("Trocar o atalho", "Change the shortcut"), true).clicked() {
            self.tab = Tab::When;
        }
        if let Some(f) = &v.log {
            ui::notice(ui, P.warn, &f.text(t));
        }
    }

    // ------------------------------------------------------------------- look
    fn look(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, live: Option<Arc<Now>>) {
        const SIDE: f32 = 246.0;
        const TALL: f32 = 376.0;
        let t = cx.t;
        let (l, scale, opacity) = c.current();
        let wide = ui.available_width();
        let beside = wide > 560.0;
        let (all, _) = ui.allocate_exact_size(vec2(wide, if beside { TALL } else { TALL + 12.0 + TALL }), Sense::hover());
        let body = Rect::from_min_size(all.min, vec2(if beside { wide - SIDE - 12.0 } else { wide }, TALL));
        let side = Rect::from_min_size(if beside { all.right_top() - vec2(SIDE, 0.0) } else { body.left_bottom() + vec2(0.0, 12.0) }, vec2(SIDE.min(wide), TALL));
        let screen = monitor(ui, body, self.sky);
        let n: &Now = live.as_deref().unwrap_or(&SAMPLE);
        let s = stage(ui, "main", t, screen, &l, n, (scale, opacity), true);
        if let Some((corner, to)) = s.dropped {
            let look = Look { corner: corner.into(), x: to.x, y: to.y, ..c.look() };
            c.set_look(&look);
        }
        skies(ui, t, screen, &mut self.sky, live.is_some(), &c.look().corner);
        ui.painter().add(ui::plate(side, P.card, P.line));
        self.place(&mut ui.new_child(UiBuilder::new().id_salt("place").max_rect(side.shrink2(vec2(16.0, 14.0)))), t, c, &l);
        ui.add_space(2.0);
        self.blocks(ui, cx, c, &l);
        ui.add_space(6.0);
        self.choose(ui, t, c);
    }
    /// Where it goes and how strong it is.
    fn place(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, l: &Layout) {
        ui.spacing_mut().item_spacing.y = 10.0;
        let mut look = c.look();
        let was = look.clone();
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| offsets(ui, t, &mut look.x, &mut look.y));
            ui.label(RichText::new(t.tx("Lugar na tela", "Place")).font(theme::semibold(13.0)).color(P.strong));
        });
        let mut corner = look.corner.clone();
        if places(ui, t, &mut corner, ui.available_width()) {
            c.set_corner(&corner);
            return;
        }
        let own = c.own().is_some();
        level(ui, t.t("ovl.scale"), &mut look.size, if own { 0.4..=4.0 } else { 0.6..=2.5 });
        level(ui, t.t("ovl.opacity"), &mut look.opacity, if own { 0.1..=1.0 } else { 0.2..=1.0 });
        let boxed = own || layout::ready(&l.id).theme.background_opacity > 0.0;
        ui.add_enabled_ui(boxed, |ui| level(ui, t.t("ovl.background"), &mut look.back, 0.0..=1.0)).response.on_disabled_hover_text(t.tx("Este modelo não tem fundo.", "This layout has no background."));
        if look != was {
            c.set_look(&look);
        }
        let m = &mut c.settings.monitor;
        let name = |n: usize, s: &sys::Screen| format!("{}: {} · {}×{}", n + 1, s.name, s.at[2] - s.at[0], s.at[3] - s.at[1]);
        let game = t.tx("Na tela do jogo", "On the game's screen");
        let main = t.tx("Na tela principal", "On the main screen");
        let mut away = false;
        let now = match m.as_str() {
            "game" => game.to_string(),
            "primary" => main.to_string(),
            k => match overlay::chosen(k, &self.screens).and_then(|c| self.screens.iter().position(|s| s.id == c.id)) {
                Some(i) => name(i, &self.screens[i]),
                None if self.screens.is_empty() => k.split('@').next().unwrap_or(k).to_string(),
                None => {
                    away = true;
                    fill(t.tx("Desconectado: {n}", "Disconnected: {n}"), &[("n", k.split('@').next().unwrap_or(k))])
                }
            },
        };
        let r = ui::combo("screen").width(ui.available_width()).truncate().selected_text(&now).show_ui(ui, |ui| {
            ui::choice(ui, m, "game".into(), game);
            ui::choice(ui, m, "primary".into(), main);
            for (i, s) in self.screens.iter().enumerate() {
                ui::choice(ui, m, s.key.clone(), name(i, s));
            }
        }).response;
        r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{}: {now}", t.t("ovl.monitor"))));
        if away {
            r.on_hover_text(t.tx("Até ele voltar, o overlay fica na tela do jogo.", "Until it is back, the overlay goes on the game's screen."));
        }
    }
    /// What the layout in use shows, and what can be done with it.
    fn blocks(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, l: &Layout) {
        let t = cx.t;
        let own = c.own().is_some();
        let mut edit = false;
        let gone = missing(t, l, &cx.sensors.snapshot());
        let silent = |ui: &mut Ui| {
            if !gone.is_empty() && ui.available_width() > 120.0 {
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(format!("{} {}", t.tx("Este PC não informa:", "This PC does not report:"), gone.join(", "))).size(12.0).color(P.muted)).truncate());
            }
        };
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| {
                if own {
                    if ui::icon_button(ui, "Trash2", t.t("ovle.delete")).clicked() {
                        self.delete = true;
                    }
                    if ui::icon_button(ui, "Upload", t.tx("Copiar o código, para outra pessoa usar", "Copy the code, for somebody else to use")).clicked() {
                        ui.ctx().copy_text(l.code());
                        self.say.ok(t.t("ovle.exported"));
                    }
                    if ui.add_enabled_ui(c.layouts.len() < MOST, |ui| ui::icon_button(ui, "Copy", t.t("ovle.duplicate"))).inner.clicked() {
                        add(c, Layout { id: layout::new_id("layout"), name: format!("{} ({})", l.name.chars().take(30).collect::<String>(), t.t("ovle.copy")), ..l.clone() });
                    }
                }
                let text = if own { t.tx("Editar", "Edit") } else { t.tx("Editar uma cópia", "Edit a copy") };
                edit = ui::act(ui, "Edit3", text, own || c.layouts.len() < MOST).clicked();
            });
            if own || !READY.iter().any(|r| r.0 == l.id) {
                let name = if own { l.name.clone() } else { title(t, &l.id) };
                ui.label(RichText::new(name).font(theme::semibold(14.0)).color(P.strong));
                return silent(ui);
            }
            ui.label(RichText::new(t.tx("O que ele mostra", "What it shows")).size(12.5).color(P.soft));
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.x = 5.0;
            for w in layout::ready(&l.id).widgets.iter().filter(|w| !matches!(w.kind.as_str(), "separator" | "spacer")) {
                let on = !c.settings.hidden.contains(&w.id);
                if ui::pick(ui, on, part(t, &w.id)).clicked() {
                    c.settings.hidden.retain(|h| *h != w.id);
                    if on {
                        c.settings.hidden.push(w.id.clone());
                    }
                }
            }
            silent(ui);
        });
        if edit {
            self.editor = Some(Editor::open(t, c));
        }
        if self.delete && let Some(yes) = ui::confirm(ui.ctx(), t, "ovl-delete", t.t("ovle.confirmDelete"), &l.name, t.t("ovle.delete")) {
            self.delete = false;
            if yes {
                c.layouts.retain(|x| x.id != l.id);
                (c.settings.layout, c.active) = (READY[0].0.into(), String::new());
            }
        }
    }
    /// All of them, to choose one.
    fn choose(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        if self.cards.0.as_ref() != Some(&c.settings.hidden) {
            let all = READY.iter().map(|r| r.0).chain(PRESETS);
            self.cards = (Some(c.settings.hidden.clone()), all.map(|id| layout::ready(id).without(&c.settings.hidden)).collect());
        }
        const CARD: f32 = 142.0;
        let (new, old) = self.cards.1.split_at(READY.len());
        let mut start = None;
        let (mut chosen, own, sky) = (None, c.own().map(|l| l.id.clone()), self.sky);
        // the one that crosses the whole screen gets two places: it can be read, and the lines are full
        let cells: Vec<_> = (0..=new.len() + c.layouts.len()).map(|i| (1 + usize::from(READY.get(i).is_some_and(|r| r.0 == "dh-bar")), CARD)).collect();
        ui::spans(ui, 236.0, 4, &cells, |ui, i| {
            if let Some(l) = new.get(i) {
                if card(ui, t, l, &title(t, &l.id), c.settings.layout == l.id, sky, CARD).clicked() {
                    chosen = Some((l.id.clone(), String::new()));
                }
            } else if let Some(l) = c.layouts.get(i - new.len()) {
                if card(ui, t, l, &l.name, own.as_ref() == Some(&l.id), sky, CARD).clicked() {
                    chosen = Some(("custom".into(), l.id.clone()));
                }
            } else {
                start = create(ui, t, c.layouts.len() < MOST, CARD);
            }
        });
        let used = old.iter().any(|l| l.id == c.settings.layout);
        ui::fold(t.tx("Modelos clássicos", "Classic layouts")).default_open(used).show(ui, |ui| {
            ui::grid(ui, 236.0, old.len(), |ui, i| {
                let l = &old[i];
                if card(ui, t, l, &title(t, &l.id), c.settings.layout == l.id, sky, CARD).clicked() {
                    chosen = Some((l.id.clone(), String::new()));
                }
            });
        });
        if let Some((layout, id)) = chosen {
            (c.settings.layout, c.active) = (layout, id);
        }
        match start {
            Some(Start::From(id)) => {
                (c.settings.layout, c.active) = (id, String::new());
                self.editor = Some(Editor::open(t, c));
            }
            Some(Start::Copy) => self.editor = Some(Editor::open(t, c)),
            Some(Start::Paste) => self.code = Some(String::new()),
            None => {}
        }
        self.paste(ui, t, c);
    }
    /// The code of somebody else's layout.
    fn paste(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let Some(code) = &mut self.code else { return };
        let mut done = false;
        let m = ui::modal(ui.ctx(), egui::Id::unique("ovl-paste")).show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            ui::section(ui, t.tx("Usar o layout de alguém", "Use somebody's layout"));
            ui::help(ui, t.t("ovle.importHint"));
            let r = ui.add(egui::TextEdit::multiline(code).desired_rows(4).desired_width(f32::INFINITY).hint_text("dhovl1:"));
            r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, t.tx("Código do layout", "Layout code")));
            let good = Layout::from_code(code);
            if good.is_none() && !code.trim().is_empty() {
                ui.colored_label(P.warn, t.t("ovle.badCode"));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui::go(ui, "Download", t.t("ovle.import"), good.is_some()).clicked() && let Some(l) = good {
                    add(c, l);
                    done = true;
                }
                done |= ui::button(ui, t.t("ovle.cancel"), true).clicked();
            });
        });
        if done || m.should_close() {
            self.code = None;
        }
    }

    // ------------------------------------------------------------------- when
    fn when(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, v: &View) {
        let past = self.engine.past();
        if let Some((exe, name)) = &self.focus {
            // by the name people know, when it was open once
            let known = v.who.as_ref().map(|w| (&w.exe, &w.name)).into_iter().chain(past.iter().map(|p| (&p.exe, &p.name))).find(|k| k.0.eq_ignore_ascii_case(exe));
            let name = known.map_or(name, |k| k.1);
            ui::card(ui, |ui| {
                let mut on = c.settings.shows(exe);
                let line = if on { t.tx("O overlay aparece neste jogo.", "The overlay shows in this game.") } else { t.tx("O overlay não aparece neste jogo.", "The overlay does not show in this game.") };
                ui::setting(ui, "Gamepad2", name, line, |ui| {
                    if ui::switch(ui, &mut on, name).clicked() {
                        c.settings.show_in(exe, on);
                    }
                });
            });
        }
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let s = &mut c.settings;
            let name = t.tx("Aparecer sozinho quando um jogo abre", "Show by itself when a game opens");
            ui::setting(ui, "Gamepad2", name, t.tx("Os jogos da biblioteca e os das pastas das lojas.", "Games of the library and of the store folders."), |ui| ui::switch(ui, &mut s.on, name));
            let any = t.tx("Qualquer jogo", "Any game");
            let name = t.tx("Quais jogos", "Which games");
            ui::setting(ui, "Crosshair", name, t.tx("Se o seu não é reconhecido, abra o jogo e escolha o programa dele aqui.", "If yours is not recognized, open the game and choose its program here."), |ui| {
                let now = if s.game.is_empty() { any } else { &s.game }.to_string();
                let r = ui::combo("game").width(210.0).truncate().selected_text(&now).show_ui(ui, |ui| {
                    ui::choice(ui, &mut s.game, String::new(), any);
                    for (_, exe) in &self.programs {
                        ui::choice(ui, &mut s.game, exe.clone(), exe);
                    }
                }).response;
                r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{name}: {now}")));
            });
            ui::setting(ui, "Ban", t.tx("Nunca mostrar em", "Never show in"), t.tx("Programas que você não quer medir.", "Programs you do not want to measure."), |ui| {
                let mut all: Vec<&str> = past.iter().map(|p| p.exe.as_str()).chain(self.programs.iter().map(|p| p.1.as_str())).filter(|e| !s.never.iter().any(|n| n.eq_ignore_ascii_case(e))).collect();
                all.sort_unstable();
                all.dedup();
                let mut add = None;
                let (rest, hot) = (P.card, P.raised);
                let w = &mut ui.visuals_mut().widgets;
                (w.inactive.weak_bg_fill, w.hovered.weak_bg_fill) = (rest, hot);
                ui.menu_button(t.tx("Adicionar", "Add"), |ui| {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for e in all {
                            if ui.button(e).clicked() {
                                add = Some(e.to_string());
                            }
                        }
                    });
                });
                s.never.extend(add);
            });
            if !s.never.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(42.0);
                    let mut gone = None;
                    for (i, e) in s.never.iter().enumerate() {
                        if chip(ui, e, &fill(t.tx("Voltar a mostrar em {g}", "Show in {g} again"), &[("g", e)])) {
                            gone = Some(i);
                        }
                    }
                    gone.map(|i| s.never.remove(i));
                });
            }
        });
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            ui::section(ui, t.tx("Atalhos", "Shortcuts"));
            let mut keys = [c.settings.hotkey.clone(), c.settings.panel_key.clone()];
            let [show, panel] = &mut keys;
            ui::setting(ui, "Eye", t.tx("Mostrar e esconder", "Show and hide"), t.tx("Sem jogo aberto, mostra a prévia. Com outro programa na frente, mede esse programa.", "With no game open it shows the preview. With another program in front, it measures that one."), |ui| self.shortcut(ui, t, 0, show, panel));
            ui::setting(ui, "Tune", t.tx("Painel sobre o jogo", "Panel over the game"), t.tx("Lugar, tamanho e modelo com o mouse, sem sair do jogo.", "Place, size and layout with the mouse, without leaving the game."), |ui| self.shortcut(ui, t, 1, panel, show));
            (c.settings.hotkey, c.settings.panel_key) = (std::mem::take(show), std::mem::take(panel));
            let name = t.tx("Mostrar os atalhos quando o jogo abre", "Show the shortcuts when the game opens");
            ui::setting(ui, "Info", name, "", |ui| ui::switch(ui, &mut c.settings.hint, name));
        });
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let cost = (v.cost > 0).then(|| fill(t.tx("Desenhar custa {n} ms do processador a cada vez. ", "Drawing takes {n} ms of the processor each time. "), &[("n", &t.num(f64::from(v.cost) / 1000.0, 1))])).unwrap_or_default();
            ui::setting(ui, "Timer", t.tx("Atualizar os números a cada", "Update the numbers every"), &(cost + t.tx("O gráfico fica fluido em qualquer opção.", "The graph stays smooth with any of them.")), |ui| {
                for (ms, name) in [(1000, "1 s"), (500, "0,5 s"), (250, "0,25 s")] {
                    ui::choice(ui, &mut c.settings.interval_ms, ms, if t.lang == Lang::En { name.replace(',', ".") } else { name.into() });
                }
            });
            ui::setting(ui, "Gauge", t.tx("Medidor de quadros", "Frame meter"), t.tx("PresentMon, da Intel. Ele lê o que o Windows informa: nada entra no jogo.", "Intel's PresentMon. It reads what Windows reports: nothing enters the game."), |ui| {
                let (word, c) = match &v.meter {
                    Meter::Ready(_) => (t.tx("Pronto", "Ready").into(), P.ok),
                    Meter::Fetching(p) => (format!("{:.0}%", p * 100.0), P.soft),
                    Meter::Failed(_) => (t.tx("Com erro", "Failed").into(), P.bad),
                    Meter::Unknown => (t.tx("Conferido no primeiro uso", "Checked on first use").into(), P.soft),
                };
                ui.label(RichText::new(word).font(theme::medium(12.5)).color(c));
            });
        });
        ui::fold(t.tx("Se ele não aparecer por cima do jogo", "If it does not show over the game")).show(ui, |ui| {
            ui::help(ui, t.t("ovl.fullscreen"));
        });
    }
    fn hear(&mut self, which: Option<usize>) {
        if self.hearing != which {
            self.hearing = which;
            // what was said about the keys before
            self.say.clear();
            // Windows gives the keys of a shortcut in use to nobody else
            self.engine.send(Order::Listen(which.is_some()));
        }
    }
    /// A shortcut, chosen by pressing it. `other`: the one it cannot be.
    fn shortcut(&mut self, ui: &mut Ui, t: &I18n, which: usize, keys: &mut String, other: &str) {
        if self.hearing != Some(which) {
            // what shows the overlay cannot be without one: then nothing would bring it back
            if which > 0 && !keys.is_empty() && ui::icon_button(ui, "X", t.tx("Não usar este atalho", "Do not use this shortcut")).clicked() {
                keys.clear();
            }
            let change = t.tx("Clique e aperte outras teclas", "Click and press other keys");
            let clicked = if keys.is_empty() {
                ui::act(ui, "Keyboard", t.tx("Escolher teclas", "Choose keys"), true).clicked()
            } else {
                let slot = ui.painter().add(egui::Shape::Noop);
                let r = ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui::keys(ui, keys);
                    ui.add_space(6.0);
                }).response.rect.expand2(vec2(0.0, 5.0));
                let resp = ui.interact(r, ui.scope_id().with(("keys", which)), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{keys}. {change}")));
                let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
                ui.painter().set(slot, egui::epaint::RectShape::new(r, 9, P.raised.gamma_multiply(hot), Stroke::new(1.0, P.line_strong.gamma_multiply(hot)), StrokeKind::Inside));
                resp.on_hover_text(change).clicked()
            };
            if clicked {
                self.hear(Some(which));
            }
            return;
        }
        let (m, pressed, away) = ui.input(|i| {
            let k = i.events.iter().find_map(|e| if let Event::Key { key, pressed: true, repeat: false, .. } = e { Some(*key) } else { None });
            (i.modifiers, k, i.pointer.any_pressed() || !i.focused)
        });
        // the engine gives the shortcuts in use back when the page stops being drawn
        ui.ctx().request_repaint_after(Duration::from_millis(400));
        let held: Vec<&str> = [(m.ctrl, "Ctrl"), (m.shift, "Shift"), (m.alt, "Alt")].into_iter().filter(|x| x.0).map(|x| x.1).collect();
        let r = ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.add_space(12.0);
            ui.label(RichText::new(t.tx("Aperte as teclas", "Press the keys")).font(theme::medium(12.5)).color(P.corona));
            if !held.is_empty() {
                ui::keys(ui, &held.join("+"));
            }
            ui.add_space(12.0);
        }).response.rect;
        ui.painter().rect_stroke(r, 9.0, Stroke::new(1.2, P.corona), StrokeKind::Inside);
        match pressed {
            Some(Key::Escape) => self.hear(None),
            Some(k) => match combination(&held, k) {
                Some(new) if overlay::same_keys(&new, other) => self.say.warn(t.tx("O outro atalho já usa essas teclas.", "The other shortcut already uses these keys.")),
                Some(new) => {
                    *keys = new;
                    self.hear(None);
                }
                None => self.say.warn(t.tx("Use Ctrl ou Alt com uma letra ou um número, ou uma tecla de F1 a F24.", "Use Ctrl or Alt with a letter or a number, or a key from F1 to F24.")),
            },
            None if away => self.hear(None),
            None => {}
        }
    }

    // --------------------------------------------------------------- sessions
    fn sessions(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, v: &View) {
        let t = cx.t;
        if let (Some(w), Some(f)) = (&v.who, &v.now.frames) {
            ui::card(ui, |ui| {
                ui::section(ui, &fill(t.tx("Agora, em {g}", "Now, in {g}"), &[("g", &w.name)]));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 30.0;
                    let ms = |v: f64| format!("{} ms", t.num(v, 1));
                    for (name, x) in [("FPS", t.num(f.fps, 0)), ("1% low", t.num(f.low1, 0)), ("0.1% low", t.num(f.low01, 0)), (t.t("ovl.m.frametime"), ms(f.ms)), (t.tx("Latência", "Latency"), f.latency.map_or("--".into(), ms))] {
                        ui::stat(ui, name, &x, P.strong);
                    }
                });
                let mode = f.mode.to_lowercase();
                if mode.contains("composed") && !mode.contains("independent") {
                    ui::notice(ui, P.warn, t.t("ovl.composed"));
                } else {
                    ui::help(ui, &format!("{}: {}", t.t("ovl.mode"), f.mode));
                }
            });
        }
        let past = self.engine.past();
        if past.is_empty() {
            let on = c.settings.on;
            let text = if on { t.tx("O overlay está ligado. Quando o próximo jogo fechar, o resumo dele fica aqui: FPS, quedas e engasgos.", "The overlay is on. When the next game closes, its summary stays here: FPS, drops and stutters.") } else { t.tx("Com o overlay ligado, cada jogo que fecha deixa um resumo aqui: FPS, quedas e engasgos.", "With the overlay on, each game that closes leaves a summary here: FPS, drops and stutters.") };
            ui::card(ui, |ui| ui::empty(ui, "History", t.tx("Nenhuma sessão ainda", "No sessions yet"), text, |ui| {
                if !on && ui::act(ui, "Power", t.tx("Ligar overlay", "Turn on overlay"), true).clicked() {
                    c.settings.on = true;
                }
            }));
        }
        let mut gone = None;
        for (i, p) in past.iter().enumerate() {
            let open = self.open == Some(p.at);
            let r = ui::row(ui, ("session", p.at), &p.name, open, 58.0, |ui| {
                ui::at_right(ui, |ui| {
                    if ui::icon_button(ui, "Trash2", t.tx("Apagar esta sessão", "Delete this session")).clicked() {
                        gone = Some(p.at);
                    }
                    ui.add_space(6.0);
                    number(ui, "1% low", &t.num(p.low1, 0), 62.0);
                    number(ui, t.tx("média", "average"), &t.num(p.fps, 0), 62.0);
                    let wide = (ui.available_width() - 260.0).clamp(0.0, 300.0);
                    let (r, _) = ui.allocate_exact_size(vec2(wide, 30.0), Sense::hover());
                    if wide > 60.0 && ui.is_rect_visible(r) {
                        dh_core::chart::spark(ui, r, &p.line, p.line.iter().copied().fold(1.0, f32::max) * 1.1, P.corona);
                    }
                });
                ui::lines(ui, &p.name, &format!("{} · {}", fsx::when(t, p.at), long(p.seconds)));
            });
            if r.clicked() {
                self.open = (!open).then_some(p.at);
            }
            if open {
                details(ui, t, p, past.get(i + 1..).unwrap_or(&[]));
            }
        }
        if let Some(at) = gone {
            self.engine.forget(Some(at));
        }
        ui.add_space(4.0);
        if past.len() > 1 && ui::act(ui, "Trash2", t.tx("Apagar todas", "Delete all"), true).clicked() {
            self.forget = true;
        }
        if self.forget && let Some(yes) = ui::confirm(ui.ctx(), t, "ovl-forget", t.tx("Apagar todas as sessões?", "Delete all the sessions?"), t.tx("Só o resumo guardado aqui é apagado. Os arquivos CSV ficam onde estão.", "Only the summaries kept here are deleted. The CSV files stay where they are."), t.tx("Apagar todas", "Delete all")) {
            self.forget = false;
            if yes {
                self.engine.forget(None);
            }
        }
        if let Some(d) = self.folder.poll() {
            c.settings.log_folder = d.display().to_string();
        }
        ui::card(ui, |ui| {
            let s = &mut c.settings.log_folder;
            let line = if s.is_empty() { t.tx("Uma linha por segundo, para abrir numa planilha.", "One line per second, to open in a spreadsheet.").to_string() } else { s.clone() };
            ui::setting(ui, "FileText", t.t("ovl.log"), &line, |ui| {
                if !s.is_empty() && ui::button(ui, t.t("ovl.logDisable"), true).clicked() {
                    s.clear();
                }
                if ui::act(ui, "FolderOpen", t.t("ovl.chooseFolder"), !self.folder.running()).clicked() {
                    self.folder.open(ui.ctx(), |d| d.pick_folder());
                }
            });
        });
        let (now, asked) = (ui.input(|i| i.time), std::mem::take(&mut self.bill.open));
        let r = ui::fold(t.tx("Consumo e custo de energia", "Power draw and cost")).open(asked.then_some(true)).show(ui, |ui| self.bill.show(ui, cx, c, &mut self.say));
        if asked {
            self.bill.until = now + 0.6;
        }
        // a link that leads here shows it at the top: it opens little by little, and only then there is enough under it
        if now < self.bill.until {
            r.header_response.scroll_to_me(Some(egui::Align::Min));
            ui.ctx().request_repaint();
        }
    }
}
/// How many layouts of its own a person can have.
const MOST: usize = 50;
fn add(c: &mut Config, l: Layout) {
    (c.settings.layout, c.active) = ("custom".into(), l.id.clone());
    c.layouts.push(l);
}
enum Start {
    /// The layout in use.
    Copy,
    From(String),
    Paste,
}
/// The last card: a layout of one's own.
fn create(ui: &mut Ui, t: &I18n, room: bool, tall: f32) -> Option<Start> {
    let name = t.tx("Criar o meu", "Make my own");
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), if room { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, room, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), room && (resp.hovered() || resp.has_focus()), motion::BASE);
    let p = ui.painter();
    p.rect_filled(r, 10.0, P.card.gamma_multiply(0.4 + 0.6 * hot));
    let edge = r.shrink(1.0);
    let line = [edge.left_top(), edge.right_top(), edge.right_bottom(), edge.left_bottom(), edge.left_top()];
    p.extend(egui::Shape::dashed_line(&line, Stroke::new(1.0, P.line_strong.lerp_to_gamma(P.corona, hot)), 5.0, 5.0));
    let at = Rect::from_center_size(r.center() - vec2(0.0, 13.0), Vec2::splat(44.0));
    ui::glyph_at(ui, "Plus", if room { P.corona } else { P.muted }, at, hot);
    let g = ui::text_in(ui, name, theme::medium(12.5), P.text, r.width(), 1);
    ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, at.bottom() + 8.0), g, P.text);
    let resp = if room { resp } else { resp.on_hover_text(t.tx("O máximo são 50 layouts. Exclua um antes.", "50 layouts at most. Delete one first.")) };
    let mut start = None;
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(210.0);
        if ui.button(t.tx("A partir do modelo em uso", "From the layout in use")).clicked() {
            start = Some(Start::Copy);
        }
        for id in PRESETS {
            if ui.button(title(t, id)).clicked() {
                start = Some(Start::From(id.into()));
            }
        }
        ui.separator();
        if ui.button(t.tx("Colar o código de alguém…", "Paste somebody's code…")).clicked() {
            start = Some(Start::Paste);
        }
    });
    start
}
/// Names of the blocks of the ready-made layouts.
fn part(t: &I18n, id: &str) -> String {
    match id {
        "fps" => "FPS",
        "ms" => t.tx("Tempo de quadro", "Frame time"),
        "low" => "1% low",
        "graph" => t.tx("Gráfico", "Graph"),
        "gpu" => "GPU",
        "cpu" => "CPU",
        "ram" => "RAM",
        "dials" => t.tx("Mostradores", "Dials"),
        "session" => t.tx("Sessão", "Session"),
        "clock" => t.tx("Hora", "Time"),
        id => id,
    }.into()
}
/// What the layout shows and the sensors of this PC do not give.
fn missing(t: &I18n, l: &Layout, s: &dh_core::sensors::Snapshot) -> Vec<String> {
    // before the first reading everything is missing
    if !s.ready {
        return vec![];
    }
    let n = Now { snap: Arc::new(s.clone()), ..Default::default() };
    let mut all = vec![];
    for w in l.widgets.iter().filter(|w| !w.hidden) {
        for id in w.items.iter().map(|i| &i.metric).chain([&w.metric]).chain(&w.keys) {
            let Some(m) = layout::metric(id).filter(|m| matches!(m.group, "gpu" | "cpu" | "ram") && !matches!(id.as_str(), "ram.rate" | "gpu.encoder" | "gpu.decoder")) else { continue };
            let name = layout::name(t, m);
            if layout::read(id, &n).is_none() && !all.contains(&name) {
                all.push(name);
            }
        }
    }
    all
}
/// "Ctrl+Shift+F9", if Windows takes it as a shortcut.
fn combination(held: &[&str], k: Key) -> Option<String> {
    let s = held.iter().copied().chain([k.name()]).collect::<Vec<_>>().join("+");
    float::parse_hotkey(&s).is_some().then_some(s)
}
/// A word with a way to take it out. True: take it out.
fn chip(ui: &mut Ui, text: &str, name: &str) -> bool {
    let g = ui::text_in(ui, text, theme::medium(12.0), P.text, 240.0, 1);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 38.0, 26.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
    ui.painter().rect(r, 8.0, P.raised, Stroke::new(1.0, P.line_strong.lerp_to_gamma(P.soft, hot)), StrokeKind::Inside);
    ui.painter().galley(pos2(r.left() + 11.0, r.center().y - g.size().y / 2.0), g, P.text);
    ui::icon_at(ui, "X", pos2(r.right() - 14.0, r.center().y), 11.0, P.muted.lerp_to_gamma(P.strong, hot));
    resp.on_hover_text(name).clicked()
}
/// A number with its name under it, in a column.
fn number(ui: &mut Ui, name: &str, v: &str, wide: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(wide, 40.0), Sense::hover());
    let (a, b) = (ui::text_in(ui, v, theme::semibold(17.0), P.strong, wide, 1), ui::text_in(ui, name, egui::FontId::proportional(11.0), P.muted, wide, 1));
    ui.painter().galley(pos2(r.right() - a.size().x, r.top() + 1.0), a, P.strong);
    ui.painter().galley(pos2(r.right() - b.size().x, r.top() + 23.0), b, P.muted);
}
/// "1 h 12 min".
fn long(secs: f64) -> String {
    let s = secs as u64;
    match (s / 3600, s / 60 % 60) {
        (0, 0) => format!("{s} s"),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}
/// The rest of a session, against the last one of the same game.
fn details(ui: &mut Ui, t: &I18n, p: &Past, older: &[Past]) {
    ui::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 30.0;
            for (name, x) in [(t.t("ovl.avg"), t.num(p.fps, 0)), ("1% low", t.num(p.low1, 0)), ("0.1% low", t.num(p.low01, 0)), (t.t("ovl.worst"), format!("{} ms", t.num(p.worst, 1))), (t.t("ovl.l.stutters"), p.stutters.to_string()), (t.t("ovl.duration"), long(p.seconds))] {
                ui::stat(ui, name, &x, P.strong);
            }
        });
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
        dh_core::chart::spark(ui, r, &p.line, p.line.iter().copied().fold(1.0, f32::max) * 1.1, P.corona);
        if let Some(o) = older.iter().find(|o| o.exe == p.exe && o.fps > 0.0) {
            let d = (p.fps / o.fps - 1.0) * 100.0;
            let word = if d.abs() < 1.0 { t.tx("Igual à vez anterior.", "The same as the time before.").to_string() } else { fill(if d > 0.0 { t.tx("{n}% mais FPS que na vez anterior.", "{n}% more FPS than the time before.") } else { t.tx("{n}% menos FPS que na vez anterior.", "{n}% less FPS than the time before.") }, &[("n", &t.num(d.abs(), 0))]) };
            ui::help(ui, &word);
        }
    });
}

// --------------------------------------------------------------- power and cost
/// What a plug-in meter shows: watts, or volts, amps and power factor.
#[derive(Default)]
struct Plug {
    parts: bool,
    w: f64,
    v: f64,
    a: f64,
    pf: f64,
}
impl Plug {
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
/// The power supply behind the estimates, and what they cost.
#[derive(Default)]
struct Bill {
    /// Opened by a link, and until when the page goes to it.
    open: bool,
    until: f64,
    query: String,
    catalog: Job<Res<Catalog>>,
    units: Option<Arc<Catalog>>,
    idle: Option<(f64, f64)>,
    loaded: Option<(f64, f64)>,
    plugs: [Plug; 2],
    fit: Option<Result<power::Fit, &'static str>>,
    /// Asking before the calibration is removed.
    uncal: bool,
}
impl Bill {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, say: &mut Say) {
        let t = cx.t;
        let snap = cx.sensors.snapshot();
        let gpu = snap.main_gpu().cloned().unwrap_or_default();
        let (gw, cw) = (gpu.power.map(f64::from), snap.cpu_power.map(f64::from));
        let p = power::power(&c.power, (&gpu.name, &snap.cpu_name), gw, cw, None, 0, &Default::default());
        ui::help(ui, t.t("pwr.help"));
        let show = |v: Option<f64>, d: usize, unit: &str| v.map_or("--".into(), |v| format!("{}{unit}", t.num(v, d)));
        let share = |v: Option<f64>| v.map(|v| (v / 100.0) as f32);
        let tiles = [
            ("Gpu", P.violet, "GPU".to_string(), show(p.gpu, 0, " W"), None),
            ("Cpu", P.sky, "CPU".into(), show(p.cpu, 0, " W"), None),
            ("Zap", P.peach, format!("{}*", t.t("pwr.dc")), show(p.dc, 0, " W"), None),
            ("Zap", P.corona, format!("{}*", t.t(if p.calibrated { "pwr.acCal" } else { "pwr.ac" })), show(p.ac, 0, " W"), None),
            ("Gauge", P.teal, format!("{}*", t.t("pwr.psuLoad")), show(p.load, 0, "%"), share(p.load)),
            ("Gauge", P.lime, format!("{}*", t.t("pwr.psuEff")), show(p.efficiency, 1, "%"), share(p.efficiency)),
        ];
        ui::spans(ui, 150.0, 6, &[(1, 88.0); 6], |ui, i| {
            let (icon, tint, label, value, level) = &tiles[i];
            ui::metric(ui, ui::Metric { icon, tint: *tint, label, value, detail: "", level: *level, alarm: false, link: false });
        });
        let missing: Vec<&str> = [(p.gpu, "GPU"), (p.cpu, "CPU")].into_iter().filter(|x| x.0.is_none()).map(|x| x.1).collect();
        if !missing.is_empty() {
            ui::notice(ui, P.warn, &format!("{} {}. {}", t.t("pwr.partial"), missing.join(", "), t.t("ovl.layout.sensors")));
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.t("pwr.cost"));
            egui::Grid::new("cost").num_columns(5).spacing([34.0, 7.0]).show(ui, |ui| {
                for k in ["scenario", "hour", "dayCol", "month", "year"] {
                    ui.label(RichText::new(t.t(&format!("pwr.{k}"))).size(12.0).color(P.muted));
                }
                ui.end_row();
                for (name, v) in [("GPU", p.cost_gpu), ("CPU + GPU", p.cost_both), (t.tx("CPU + GPU + adicionais", "CPU + GPU + extras"), p.cost_all), (t.t("pwr.wall"), p.cost_wall)] {
                    ui.label(format!("{name}*"));
                    for x in [v.map(|c| c.hour), v.map(|c| c.day), v.map(|c| c.month()), v.map(|c| c.year())] {
                        ui.label(RichText::new(x.map_or("--".into(), |x| format!("R$ {}", t.num(x, 2)))).font(theme::medium(13.0)).color(P.text));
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
                    let (unit, money) = unit.strip_prefix("R$").map_or((unit, false), |u| (u, true));
                    ui.add(digits(t, v, d).range(r).prefix(if money { "R$ " } else { "" }).min_decimals(if money { 2 } else { 0 }).suffix(unit)).labelled_by(l.id);
                    ui.end_row();
                };
                row("pwr.psuWatts", &mut s.psu_watts, 100.0..=3000.0, " W", 0);
                row("pwr.extraWatts", &mut s.extra_watts, 0.0..=1000.0, " W", 0);
                row("pwr.tariff", &mut s.tariff, 0.0..=100.0, "R$/kWh", 4);
                row("pwr.hoursPerDay", &mut s.hours_per_day, 0.25..=24.0, " h", 2);
                ui.label(t.t("pwr.psuRating"));
                ui.horizontal_wrapped(|ui| {
                    for (r, _) in RATINGS {
                        ui::choice(ui, &mut s.psu_rating, r.into(), format!("{}{}", r[..1].to_uppercase(), &r[1..]));
                    }
                    ui::choice(ui, &mut s.psu_rating, "custom".into(), t.t("pwr.custom"));
                });
                ui.end_row();
                ui.label(t.t("pwr.curve"));
                ui.horizontal_wrapped(|ui| {
                    let own = s.psu_rating == "custom";
                    let mut curve = s.curve();
                    for (v, at) in curve.iter_mut().zip([10, 20, 50, 100]) {
                        ui.add_enabled(own, digits(t, v, 2).range(50.0..=99.9).suffix("%").prefix(format!("{at}%: ")));
                    }
                    if own {
                        s.psu_custom = curve;
                    }
                });
                ui.end_row();
                if let Some(m) = &s.psu_model {
                    ui.label(t.t("pwr.cat.selected"));
                    ui.label(format!("{} {}{}", m.brand, m.model, if m.approx10 { " *" } else { "" }));
                }
            });
            ui::help(ui, t.t("pwr.settingsHelp"));
        });
        // changing what a catalogue unit had set means it is no longer that unit
        if s.psu_model.is_some() && (s.psu_watts, &s.psu_rating, s.psu_custom) != (before.psu_watts, &before.psu_rating, before.psu_custom) {
            s.psu_model = None;
        }
        ui::fold(t.t("pwr.cat.title")).show(ui, |ui| self.units(ui, t, c, say));
        ui::fold(t.t("pwr.cal.title")).show(ui, |ui| self.calibrate(ui, cx, c, &gpu.name, &snap.cpu_name, say));
    }
    fn units(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, say: &mut Say) {
        ui::help(ui, t.t("pwr.cat.help"));
        if let Some(r) = self.catalog.poll() {
            match settle(r) {
                Ok(l) => self.units = Some(Arc::new(l)),
                Err(e) => say.bad(t, &e),
            }
        }
        let s = &mut c.power;
        ui.horizontal(|ui| {
            ui.label(t.t("pwr.cat.mains"));
            for v in ["115", "230"] {
                ui::choice(ui, &mut s.mains_voltage, Some(v.into()), t.t(&format!("pwr.cat.mains{v}")));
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
                ui::spinner(ui);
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
    fn calibrate(&mut self, ui: &mut Ui, cx: &mut Cx, c: &mut Config, gpu: &str, cpu: &str, say: &mut Say) {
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
            ui::notice(ui, P.warn, &format!("{} {}", t.t("pwr.cal.blocked"), t.t("ovl.layout.sensors")));
            return;
        };
        let steady = power::steady(&w);
        ui.horizontal(|ui| {
            ui.label(format!("{}: {} W", t.t("pwr.cal.measured"), t.num(now, 0)));
            match steady {
                Ok(_) => ui.colored_label(P.ok, t.t("pwr.cal.stable")),
                Err(s) => ui.colored_label(P.warn, format!("{} ({}%)", t.t("pwr.cal.varying"), t.num(s * 100.0, 0))),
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
                    let k = &mut self.plugs[i];
                    ui.horizontal(|ui| {
                        ui::choice(ui, &mut k.parts, false, t.t("pwr.cal.modeW"));
                        ui::choice(ui, &mut k.parts, true, t.t("pwr.cal.modeVapf"));
                    });
                    ui.horizontal(|ui| {
                        let mut f = |v: &mut f64, key: &str, unit: &str| {
                            let l = ui.label(t.t(key));
                            if ui.add(digits(t, v, 2).range(0.0..=3000.0).suffix(unit)).labelled_by(l.id).changed() {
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
                let point = |m: (f64, f64), k: &Plug| k.watts().map(|w| -> Point { (m.0, m.1, w) });
                self.fit = Some(point(a, &self.plugs[0]).and_then(|a| Ok([a, point(b, &self.plugs[1])?])).and_then(|p| power::calibrate(p, &c.power)));
            }
        }
        match &self.fit {
            Some(Err(e)) => ui::notice(ui, P.bad, t.t(&format!("pwr.cal.err.{e}"))),
            Some(Ok(f)) => {
                ui::facts(ui, "fit", &[(t.t("pwr.cal.hidden").into(), format!("{} W", t.num(f.extra, 0))), (t.t("pwr.cal.effIdle").into(), format!("{}%", t.num(f.at[0], 1))), (t.t("pwr.cal.effLoad").into(), format!("{}%", t.num(f.at[1], 1))), (t.t("pwr.cal.scale").into(), t.num(f.scale, 3))]);
                ui::help(ui, t.t("pwr.cal.limits"));
                if ui::primary(ui, t.t("pwr.cal.save"), true).clicked() {
                    c.power.power_cal = c.power.hardware(gpu, cpu).map(|hw_id| Calibration { at: fsx::now_ms(), hw_id, extra_w: f.extra, eff_scale: f.scale });
                    if c.power.power_cal.is_none() {
                        self.fit = Some(Err("no_hw_id"));
                    } else {
                        (self.fit, self.idle, self.loaded) = (None, None, None);
                        say.ok(t.tx("Calibração salva. As estimativas já usam ela.", "Calibration saved. Estimates already use it."));
                    }
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::Program;
    use crate::raster::shots;
    use dh_core::Page as _;
    #[test]
    fn meter_readings() {
        let m = Plug { parts: true, v: 127.0, a: 2.0, pf: 0.9, ..Default::default() };
        assert!((m.watts().unwrap() - 228.6).abs() < 1e-9);
        assert_eq!(Plug { a: 0.0, ..m }.watts(), Err("bad_amps"));
        assert_eq!(Plug::default().watts(), Err("bad_watts"));
    }
    #[test]
    fn shortcuts_by_their_keys() {
        assert_eq!(combination(&["Ctrl", "Shift"], Key::F9).as_deref(), Some("Ctrl+Shift+F9"));
        assert_eq!((combination(&[], Key::F13).as_deref(), combination(&["Alt"], Key::Num7).as_deref()), (Some("F13"), Some("Alt+7")));
        assert!(combination(&["Shift"], Key::A).is_none() && combination(&["Ctrl"], Key::Space).is_none() && combination(&[], Key::Q).is_none());
        assert_eq!([long(35.0), long(2520.0), long(4350.0)], ["35 s", "42 min", "1 h 12 min"]);
        assert_eq!((percent("85 %"), percent("0,5"), percent("x")), (Some(0.85), Some(0.005), None));
        assert_eq!((typed(" 0,95"), typed("0.95"), typed("1,2,3")), (Some(0.95), Some(0.95), None));
    }
    fn page(tab: &str) -> Page {
        let e = Arc::new(Engine::default());
        e.set(Config::default());
        let mut p = Page::new(e);
        p.open_tab(tab);
        p
    }
    /// Every tab draws with the same settings, and nothing on it changes them by itself.
    #[test]
    fn tabs_draw_without_touching_the_settings() {
        for tab in ["", "when", "sessions", "power", "game:C:/x/hl2.exe"] {
            let p = page(tab);
            let c = p.engine.config().unwrap();
            let mut h = crate::testing::harness(p);
            h.run_steps(4);
            assert!(*h.state().engine.config().unwrap() == *c, "{tab}");
        }
        // the editor makes a copy to edit, and that is all it does
        let mut h = crate::testing::harness(page("editor"));
        h.run_steps(4);
        assert!(h.state().editor.is_some() && h.state().engine.config().unwrap().layouts.is_empty());
    }
    /// The panel over the game and the links of other pages lead here: nothing that was being edited is lost.
    #[test]
    fn a_link_does_not_lose_an_edit() {
        use egui_kittest::kittest::Queryable as _;
        let mut h = crate::testing::harness(page("editor"));
        h.run_steps(4);
        // a copy that nobody touched is nothing to keep
        h.state_mut().open_tab("when");
        h.run_steps(2);
        assert!(h.state().editor.is_none() && h.state().drafts.is_empty());
        h.state_mut().open_tab("editor");
        h.run_steps(4);
        h.get_by_label("Nome").focus();
        h.run_steps(2);
        h.get_by_label("Nome").type_text("x");
        h.run_steps(2);
        let name = h.state().editor.as_ref().unwrap().name().to_string();
        assert!(name.contains('x'), "{name}");
        // back from the game: exactly where it was
        h.state_mut().open_tab("");
        h.run_steps(2);
        assert!(h.state().editor.is_some() && h.state().drafts.is_empty());
        h.state_mut().open_tab("sessions");
        h.run_steps(2);
        assert!(h.state().editor.is_none());
        h.get_by_label(&format!("Continuar editando {name}")).click();
        h.run_steps(2);
        assert!(h.state().editor.as_ref().is_some_and(|e| e.name() == name) && h.state().drafts.is_empty());
    }
    /// While the page hears new keys the shortcuts in use are given up, so it never goes on hearing by itself.
    #[test]
    fn hearing_a_shortcut_ends() {
        use egui_kittest::kittest::Queryable as _;
        let p = page("when");
        let (e, orders) = (p.engine.clone(), p.engine.listen());
        let mut h = crate::testing::harness(p);
        h.run_steps(4);
        let listens = move || orders.try_iter().filter_map(|o| if let Order::Listen(on) = o { Some(on) } else { None }).collect::<Vec<_>>();
        let start = |h: &mut egui_kittest::Harness<'_, Page>, keys: &str| {
            h.get_by_label(&format!("{keys}. Clique e aperte outras teclas")).click();
            h.run_steps(2);
            assert!(h.state().hearing.is_some());
        };
        start(&mut h, "Ctrl+Shift+F9");
        // the keys of the panel are not taken; others are
        h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::F10);
        h.run_steps(2);
        assert_eq!((h.state().hearing, e.config().unwrap().settings.hotkey.as_str()), (Some(0), "Ctrl+Shift+F9"));
        assert!(h.query_by_label("O outro atalho já usa essas teclas.").is_some());
        h.key_press_modifiers(egui::Modifiers::ALT, Key::K);
        h.run_steps(2);
        assert_eq!((h.state().hearing, e.config().unwrap().settings.hotkey.as_str(), listens()), (None, "Alt+K", vec![true, false]));
        assert!(h.query_by_label("O outro atalho já usa essas teclas.").is_none(), "it is over");
        // a click somewhere else, a link, another window
        start(&mut h, "Alt+K");
        h.get_by_label("Atalhos").click();
        h.run_steps(2);
        assert_eq!((h.state().hearing, listens()), (None, vec![true, false]));
        start(&mut h, "Alt+K");
        h.state_mut().open_tab("");
        h.run_steps(2);
        assert_eq!((h.state().hearing, listens()), (None, vec![true, false]));
        start(&mut h, "Alt+K");
        h.input_mut().focused = false;
        h.run_steps(2);
        assert_eq!((h.state().hearing, listens()), (None, vec![true, false]));
        assert_eq!(e.config().unwrap().settings.hotkey, "Alt+K");
    }
    /// Each state has the button that ends it, and the button says what it does.
    #[test]
    fn every_state_has_its_way_out() {
        use egui_kittest::kittest::Queryable as _;
        let who = Some(Program { pid: 7, exe: "hl2.exe".into(), name: "Half-Life 2".into() });
        for (phase, name, order) in [
            (Phase::Preview, "Fechar a prévia", "Preview(0)"),
            (Phase::Live, "Esconder", "Hide(true)"),
            (Phase::Measuring, "Esconder", "Hide(true)"),
            (Phase::Silent, "Esconder", "Hide(true)"),
            (Phase::Hidden, "Mostrar", "Hide(false)"),
            (Phase::Away, "Testar na tela", "Preview(20)"),
            (Phase::Waiting, "Testar na tela", "Preview(20)"),
            (Phase::Armed, "Testar na tela", "Preview(20)"),
            (Phase::Off, "Testar na tela", "Preview(20)"),
        ] {
            let p = page("");
            p.engine.pretend(View { phase, who: who.clone(), left: 9.0, ..Default::default() }, vec![]);
            let orders = p.engine.listen();
            let mut h = crate::testing::harness(p);
            h.run_steps(4);
            h.get_by_label(name).click();
            h.run_steps(2);
            let got: Vec<String> = orders.try_iter().filter_map(|o| match o {
                Order::Preview(s) => Some(format!("Preview({s})")),
                Order::Hide(y) => Some(format!("Hide({y})")),
                _ => None,
            }).collect();
            assert_eq!(got, [order], "{phase:?}");
        }
        // keys that Windows gave to another program are not promised
        let v = View { phase: Phase::Hidden, who, ..Default::default() };
        let t = I18n::new(Lang::Pt);
        assert_eq!((state(&t, &v, "Ctrl+Shift+F9"), state(&t, &v, "")), ("Escondido em Half-Life 2. Ctrl+Shift+F9 mostra de novo.".into(), "Escondido em Half-Life 2.".into()));
    }
    /// The monitor that was chosen is not there now: the page says so, and keeps the choice.
    #[test]
    fn a_monitor_that_was_unplugged() {
        use egui_kittest::kittest::Queryable as _;
        let key = "AOC TEST@-1920,0";
        let mut p = page("");
        p.engine.change(|c| c.settings.monitor = key.into());
        p.screens = vec![sys::Screen { id: 1, key: "DELL@0,0".into(), name: "DELL".into(), at: [0, 0, 1920, 1080], work: [0, 0, 1920, 1040], hz: 60, scale: 1.0, primary: true }];
        let engine = p.engine.clone();
        let mut h = crate::testing::harness(p);
        h.run_steps(3);
        assert!(h.query_by_label_contains("Desconectado: AOC TEST").is_some());
        assert_eq!(engine.config().unwrap().settings.monitor, key);
    }
    /// The page with a game, without one, and with what can go wrong, as pictures to look at.
    #[test]
    fn pictures() {
        if std::env::var_os("DH_RASTER").is_none() {
            return;
        }
        let who = Program { pid: 7, exe: "hl2.exe".into(), name: "Half-Life 2".into() };
        let sensors = dh_core::sensors::Sensors::start(|| {});
        for (tab, name) in [("", "look"), ("when", "when"), ("sessions", "sessions"), ("power", "power")] {
            shots::rooms(&format!("ovl-{name}"), "overlay", |_| {
                let p = page(tab);
                p.engine.change(|c| (c.settings.on, c.settings.monitor) = (true, "AOC 24G2 long name of a monitor@-1920,0".into()));
                p.engine.pretend(View { phase: Phase::Armed, ..Default::default() }, vec![]);
                p
            }, |p, ui, t| p.show(ui, &mut Cx { t, sensors: &sensors, go: &mut None }));
        }
        let live = || View { phase: Phase::Live, who: Some(who.clone()), now: SAMPLE.clone(), meter: Meter::Ready(PathBuf::new()), cost: 1050, ..Default::default() };
        let trouble = View { meter: Meter::Failed(fsx::fail("O PresentMon, da Intel, não foi baixado:", "Intel's PresentMon was not downloaded:").with("timeout")), exclusive: Some("Half-Life 2".into()), keys: [Some("ovl.hotkeyInUse"), None], ..live() };
        let states = [
            ("live", "", Lang::Pt, live()),
            ("live-sessions", "sessions", Lang::Pt, live()),
            ("live-when-en", "game:hl2.exe", Lang::En, live()),
            ("power", "power", Lang::Pt, live()),
            ("preview", "", Lang::Pt, View { phase: Phase::Preview, left: 6.0, ..Default::default() }),
            ("loading", "when", Lang::Pt, View { phase: Phase::Armed, meter: Meter::Fetching(0.42), ..Default::default() }),
            ("trouble", "", Lang::Pt, trouble),
        ];
        for (name, tab, lang, view) in states {
            let t = I18n::new(lang);
            let mut p = page(tab);
            p.engine.change(|c| c.settings.on = true);
            let past = [("Half-Life 2", "hl2.exe", 212.0), ("Celeste", "celeste.exe", 144.0), ("Half-Life 2", "hl2.exe", 188.0)].into_iter().enumerate().map(|(i, (game, exe, fps))| {
                let line = (0..60).map(|x| (fps + f64::from(x).sin() * 9.0 - if x == 31 { 60.0 } else { 0.0 }) as f32).collect();
                Past { name: game.into(), exe: exe.into(), at: 1_766_000_000_000 - i as i64 * 90_000_000, seconds: 2520.0 + i as f64 * 1800.0, fps, low1: fps * 0.7, low01: fps * 0.5, worst: 31.4, stutters: 6, line }
            });
            p.engine.pretend(view, past.collect());
            p.open = Some(1_766_000_000_000);
            let size = [1060, if tab == "power" { 1700 } else { 900 }];
            let px = shots::frame(size, 1.0, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0, P.panel);
                ui::set_here(ui.ctx(), ui::Here { id: "overlay", icon: "Overlay", tint: P.violet });
                ui.scope_builder(UiBuilder::new().max_rect(ui.max_rect().shrink(17.0)), |ui| p.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None }));
            });
            shots::save(&format!("page-{name}"), size, &px);
        }
    }
    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        assert!(dh_core::settings::testing());
        let (ctx, t) = (egui::Context::default(), I18n::new(dh_core::i18n::Lang::En));
        let mut p = Page::new(Arc::new(Engine::default()));
        assert!(!dh_core::Page::choose(&mut p, true, &t, &ctx) && p.engine.config().is_none());
        p.engine.set(Config::default()); // the worker read the file
        assert!(dh_core::Page::choose(&mut p, true, &t, &ctx) && p.background(&t).unwrap().on);
        dh_core::settings::flush();
        let file = dh_core::settings::data_dir().join("overlay.json");
        assert!(dh_core::settings::load::<Config>("overlay").settings.on && file.is_file());
        std::fs::remove_file(file).unwrap();
    }
}
