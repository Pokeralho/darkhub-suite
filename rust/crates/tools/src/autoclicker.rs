mod art;
mod window;

use crate::bridge::lock;
use crate::clicker::{self, BadRec, Button, Capture, Engine, Ev, Hotkey, Io, MAX_POINTS, Mode, Point, Rate, Trace, Watch, Win};
use crate::overlay;
use dh_core::i18n::I18n;
use dh_core::sys::Screen;
use dh_core::theme::{self, P};
use dh_core::{Background, Cx, motion, nav, settings, ui};
use eframe::egui::{self, Align2, Color32, DragValue, FontId, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LAST: &str = "autoclicker-last.rec";
const BEFORE: &str = "autoclicker-previous.rec";
const BUTTONS: [(Button, &str); 4] = [(Button::Left, "autoclicker.btnLeft"), (Button::Right, "autoclicker.btnRight"), (Button::Middle, "autoclicker.btnMiddle"), (Button::Double, "autoclicker.btnDouble")];
/// How long the test lasts.
const TEST: Duration = Duration::from_secs(3);

/// The same shape as the Electron edition's file, so it can be read once.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    /// The hotkeys work, also with the window closed.
    on: bool,
    hotkey: String,
    #[serde(default)]
    hotkey_chosen: bool,
    defaults: Clicks,
    #[serde(rename = "macro")]
    rec: Macro,
    waypoints: Vec<Point>,
    waypoint_options: PointOptions,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Clicks {
    button: Button,
    interval_ms: u32,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Macro {
    speed: f64,
    loops: u32,
    continuous: bool,
    record_hotkey: String,
    play_hotkey: String,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct PointOptions {
    human_arc: bool,
}
impl Default for Clicks {
    fn default() -> Self {
        Self { button: Button::Left, interval_ms: 50 }
    }
}
/// F7 and F8 are of the clips.
impl Default for Macro {
    fn default() -> Self {
        Self { speed: 1.0, loops: 1, continuous: false, record_hotkey: "Ctrl+Shift+F3".into(), play_hotkey: "Ctrl+Shift+F4".into() }
    }
}
impl Default for PointOptions {
    fn default() -> Self {
        Self { human_arc: true }
    }
}
impl Default for Config {
    fn default() -> Self {
        Self { on: true, hotkey: "Ctrl+Shift+F6".into(), hotkey_chosen: true, defaults: Clicks::default(), rec: Macro::default(), waypoints: vec![], waypoint_options: PointOptions::default() }
    }
}
impl Config {
    fn fix(mut self) -> Self {
        self.defaults.interval_ms = self.defaults.interval_ms.clamp(1, 10_000);
        self.rec.speed = if self.rec.speed.is_finite() { self.rec.speed.clamp(0.1, 100.0) } else { 1.0 };
        self.rec.loops = self.rec.loops.clamp(1, 99_999);
        for h in [&mut self.hotkey, &mut self.rec.record_hotkey, &mut self.rec.play_hotkey] {
            if Hotkey::parse(h).is_some_and(Hotkey::stops) {
                h.clear();
            }
        }
        self.waypoints.truncate(MAX_POINTS);
        self.waypoints.iter_mut().for_each(Point::fix);
        self
    }
    fn key(&mut self, which: usize) -> &mut String {
        match which {
            0 => &mut self.hotkey,
            1 => &mut self.rec.record_hotkey,
            _ => &mut self.rec.play_hotkey,
        }
    }
    /// Turn on and off, record, play.
    fn hotkeys(&self) -> [Option<Hotkey>; 3] {
        self.keys().map(|s| Hotkey::parse(s))
    }
    fn keys(&self) -> [&String; 3] {
        [&self.hotkey, &self.rec.record_hotkey, &self.rec.play_hotkey]
    }
    fn rate(&self) -> Rate {
        Rate { speed: self.rec.speed, loops: (!self.rec.continuous).then_some(self.rec.loops) }
    }
}

/// Settings, the macro and the one before it.
type Kept = (Config, Vec<Ev>, Vec<Ev>);
/// Ours, or the first time a copy of what the Electron edition has. Fails when a file is there and cannot be read: taken for
/// empty, the next change would replace it. A damaged one of ours is kept aside as `.broken`.
fn read(dir: &Path, electron: &Path) -> std::io::Result<Kept> {
    let from = if dir.join("autoclicker.json").exists() { dir } else { electron };
    fn part<T: Default>(from: &Path, ours: bool, name: &str, get: impl Fn(&[u8]) -> Option<T>) -> std::io::Result<T> {
        let f = from.join(name);
        let Some(b) = settings::read(&f)? else { return Ok(T::default()) };
        Ok(get(&b).unwrap_or_else(|| {
            if ours {
                let _ = std::fs::rename(&f, f.with_added_extension("broken"));
            }
            T::default()
        }))
    }
    let ours = from == dir;
    let mut c: Config = part(from, ours, "autoclicker.json", |b| serde_json::from_slice(b).ok())?;
    if from == electron {
        if c.hotkey == "F6" && !c.hotkey_chosen {
            c.hotkey = Config::default().hotkey; // the default of old versions, which got in the way of games
        }
        // the switch it had among the background services
        let all = settings::read(&electron.join("config.json")).ok().flatten().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).unwrap_or_default();
        c.on = all["liveServices"]["autoClicker"] != false;
    }
    let rec = |b: &[u8]| clicker::decode(b).ok().map(|r| r.0);
    Ok((c.fix(), part(from, ours, LAST, rec)?, part(dir, true, BEFORE, rec)?))
}

struct Shared {
    dir: PathBuf,
    engine: Engine,
    cfg: Mutex<Config>,
    rec: Mutex<Arc<Vec<Ev>>>,
    /// The macro the last recording or opened file replaced.
    before: Mutex<Arc<Vec<Ev>>>,
    /// One writer at a time.
    disk: Mutex<()>,
    /// What is on the disk could not be read, so it is not replaced: why.
    unread: Mutex<Option<String>>,
    capture: Mutex<Option<(usize, Capture)>>,
    /// Which hotkey was learned (None: Esc).
    learned: Mutex<Option<(usize, Option<Hotkey>)>>,
    failed: Mutex<Option<String>>,
    ready: AtomicBool,
    /// The app is open for real: hotkeys work. Not in pictures and tests.
    live: AtomicBool,
    /// The page was opened, or a hotkey used, at least once: now or before (then there is a settings file).
    used: AtomicBool,
}
impl Shared {
    fn toggle(self: &Arc<Self>, what: usize) {
        if self.engine.full() {
            self.keep_recording();
        }
        let was = self.engine.mode().map(|m| m.0);
        let c = lock(&self.cfg).clone();
        match what {
            0 if was == Some(Mode::Click) => self.engine.stop(),
            1 if was == Some(Mode::Record) => self.keep_recording(),
            2 if matches!(was, Some(Mode::Play | Mode::Window)) => self.engine.stop(),
            _ => {
                if was == Some(Mode::Record) {
                    self.keep_recording();
                }
                match what {
                    0 => self.engine.click(c.defaults.button, c.defaults.interval_ms, None),
                    1 => self.engine.record(c.hotkeys().into_iter().flatten().collect()),
                    _ => {
                        let ev = lock(&self.rec).clone();
                        if !ev.is_empty() {
                            self.engine.play(ev, c.rate());
                        }
                    }
                }
            }
        }
    }
    fn keep_recording(self: &Arc<Self>) {
        self.engine.stop();
        if let Some(ev) = self.engine.take_recorded().filter(|e| e.len() > 1) {
            self.set_macro(ev);
        }
    }
    fn set_macro(self: &Arc<Self>, ev: Vec<Ev>) {
        let old = std::mem::replace(&mut *lock(&self.rec), Arc::new(ev));
        if !old.is_empty() {
            *lock(&self.before) = old;
        }
        self.store_soon();
    }
    /// The macro and the one before it change places.
    fn swap_macro(self: &Arc<Self>) {
        std::mem::swap(&mut *lock(&self.rec), &mut *lock(&self.before));
        self.store_soon();
    }
    /// False: it is not on the disk.
    fn save(&self) -> bool {
        if lock(&self.unread).is_some() {
            return false;
        }
        let _one = lock(&self.disk);
        let c = lock(&self.cfg).clone();
        let r = serde_json::to_vec_pretty(&c).map_err(Into::into).and_then(|b| settings::write_atomic(&self.dir.join("autoclicker.json"), &b));
        if let Err(e) = &r {
            *lock(&self.failed) = Some(e.to_string());
        }
        r.is_ok()
    }
    fn store_soon(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || me.store());
    }
    fn store(&self) {
        if lock(&self.unread).is_some() {
            return;
        }
        let _one = lock(&self.disk);
        for (name, ev) in [(BEFORE, &self.before), (LAST, &self.rec)] {
            let ev = lock(ev).clone();
            if ev.is_empty() {
                continue;
            }
            if let Err(e) = settings::write_atomic(&self.dir.join(name), &clicker::encode(&ev)) {
                *lock(&self.failed) = Some(e.to_string());
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Click,
    Points,
    Rec,
    Window,
}

enum Done {
    Nothing,
    Points(overlay::Points),
    Opened(Vec<Ev>, Option<Rate>),
    Saved(PathBuf),
}

/// The test over the page itself: only the clicks that really came are counted.
struct Test {
    since: Instant,
    /// The first and the last one.
    span: Option<(Instant, Instant)>,
    n: u32,
    /// When they came, 0..1 of the test, and where the last ones did.
    at: Vec<f32>,
    drops: Vec<(Pos2, Instant)>,
}
impl Test {
    fn running(&self) -> bool {
        self.since.elapsed() < TEST + Duration::from_millis(500)
    }
    /// Clicks per second.
    fn rate(&self) -> Option<f64> {
        let (a, b) = self.span?;
        (self.n > 1 && b > a).then(|| f64::from(self.n - 1) / (b - a).as_secs_f64())
    }
}

/// A macro and what it looks like.
type Drawn = (Arc<Vec<Ev>>, Trace);

pub struct Page {
    s: Arc<Shared>,
    electron: PathBuf,
    booted: bool,
    tab: Tab,
    job: ui::Job<Result<Done, String>>,
    notice: Option<(bool, String)>,
    /// Changed since then, not saved yet.
    dirty: Option<Instant>,
    test: Option<Test>,
    clear: bool,
    screens: Vec<Screen>,
    look: ui::Job<Vec<Screen>>,
    /// The monitors were asked for since the page opened.
    looked: bool,
    /// The point whose fields are open.
    chosen: Option<usize>,
    drawn: Option<Drawn>,
    draw: ui::Job<Drawn>,
    /// Rounds done, and since when: where the macro is now.
    round: (u64, Instant),
    window: window::Panel,
}
impl Default for Page {
    fn default() -> Self {
        Self::with(settings::data_dir(), settings::electron_dir(), Arc::new(Win))
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        if let Some(f) = dh_core::Page::close(self) {
            f();
        }
    }
}

fn convert_number(t: &I18n, n: f64) -> String {
    let s = crate::convert::number(n);
    if t.lang == dh_core::i18n::Lang::Pt { s.replace('.', ",") } else { s }
}

fn bad_rec(t: &I18n, e: BadRec) -> String {
    match e {
        BadRec::Format => t.tx("Este arquivo não é uma macro .rec válida.", "This file is not a valid .rec macro."),
        BadRec::Empty => t.tx("A macro está vazia.", "The macro is empty."),
        BadRec::OtherProgram => t.tx("Este programa não é o TinyTask 1.77.", "This program is not TinyTask 1.77."),
        BadRec::NoMacro => t.tx("Este é o TinyTask sem nenhuma macro dentro.", "This is TinyTask without a macro inside."),
    }.into()
}

fn read_limited(f: &Path) -> Result<Vec<u8>, String> {
    let n = std::fs::metadata(f).map_err(|e| e.to_string())?.len();
    if n > 64 << 20 { Err("> 64 MB".into()) } else { std::fs::read(f).map_err(|e| e.to_string()) }
}

impl Page {
    fn with(dir: PathBuf, electron: PathBuf, io: Arc<dyn Io>) -> Self {
        let window = window::Panel::new(dir.clone());
        let s = Shared { dir, engine: Engine::new(io), cfg: Mutex::default(), rec: Mutex::default(), before: Mutex::default(), disk: Mutex::default(), unread: Mutex::default(), capture: Mutex::default(), learned: Mutex::default(), failed: Mutex::default(), ready: AtomicBool::new(false), live: AtomicBool::new(false), used: AtomicBool::new(false) };
        Self { s: Arc::new(s), electron, booted: false, tab: Tab::Click, job: ui::Job::default(), notice: None, dirty: None, test: None, clear: false, screens: vec![], look: ui::Job::default(), looked: false, chosen: None, drawn: None, draw: ui::Job::default(), round: (0, Instant::now()), window }
    }

    /// Reads the settings and then watches the hotkeys, on a thread of its own.
    fn boot(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.booted, true) {
            return;
        }
        let (weak, electron, ctx, window) = (Arc::downgrade(&self.s), self.electron.clone(), ctx.clone(), self.window.s.clone());
        std::thread::spawn(move || {
            if let Some(s) = weak.upgrade() {
                s.used.fetch_or([&s.dir, &electron].iter().any(|d| d.join("autoclicker.json").exists()), Relaxed);
                match read(&s.dir, &electron) {
                    Ok((c, ev, before)) => {
                        *lock(&s.cfg) = c;
                        *lock(&s.rec) = Arc::new(ev);
                        *lock(&s.before) = Arc::new(before);
                    }
                    Err(e) => *lock(&s.unread) = Some(e.to_string()),
                }
                window.load();
                s.ready.store(true, Relaxed);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            let (mut watch, mut names, mut keys) = (Watch::default(), [const { String::new() }; 3], [None; 3]);
            while let Some(s) = weak.upgrade() {
                let mut cap = lock(&s.capture);
                let learning = cap.is_some();
                if let Some((i, k)) = cap.as_mut().and_then(|(i, c)| Some((*i, c.next(&*s.engine.io)?))) {
                    *lock(&s.learned) = Some((i, k));
                    *cap = None;
                    watch = Watch([true; 3]); // still held: it must not fire now
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
                drop(cap);
                let on = {
                    let c = lock(&s.cfg);
                    if names.each_ref() != c.keys() {
                        (names, keys) = (c.keys().map(String::clone), c.hotkeys());
                    }
                    c.on
                };
                let on = on && s.live.load(Relaxed) && keys.iter().any(Option::is_some);
                if on && !learning {
                    if let Some(i) = watch.pressed(&keys, &*s.engine.io) {
                        s.toggle(i);
                        if !s.used.swap(true, Relaxed) {
                            s.save(); // the next start knows it
                        }
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                    }
                }
                let quick = learning || on && s.used.load(Relaxed);
                drop(s);
                // 15 ms: a quick tap is still seen. Who never used it does not pay for that
                std::thread::sleep(Duration::from_millis(if quick { 15 } else { 100 }));
            }
        });
    }

    /// On a thread: a slow disk must not hold the window.
    fn save(&mut self) {
        if self.dirty.take().is_some() {
            let s = self.s.clone();
            std::thread::spawn(move || s.save());
        }
    }

    /// The keys of a shortcut, and what changes them.
    fn hotkey(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, which: usize) {
        if lock(&self.s.capture).as_ref().is_some_and(|x| x.0 == which) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            ui::badge(ui, t.t("autoclicker.hotkey.press"), P.corona);
            if ui::icon_button(ui, "X", t.tx("Cancelar", "Cancel")).clicked() {
                *lock(&self.s.capture) = None;
            }
            return;
        }
        let now = c.key(which).clone();
        if now.is_empty() {
            ui.label(RichText::new(t.t("autoclicker.hotkey.none")).color(P.muted));
        } else {
            ui.scope(|ui| {
                ui.multiply_opacity(if c.on { 1.0 } else { 0.45 });
                ui::keys(ui, &dh_core::keyname::shown(&now));
            });
        }
        if ui::icon_button(ui, "Edit3", t.tx("Trocar atalho", "Change the hotkey")).on_hover_text(t.t("autoclicker.hotkey.help")).clicked() {
            *lock(&self.s.capture) = Some((which, Capture::default()));
        }
        if !now.is_empty() && ui::icon_button(ui, "X", t.t("autoclicker.hotkey.clear")).clicked() {
            c.key(which).clear();
        }
    }

    fn learn(&mut self, t: &I18n, c: &mut Config) {
        let Some((i, Some(k))) = lock(&self.s.learned).take() else { return };
        if k.stops() {
            self.notice = Some((false, t.tx("Pause e Scroll Lock já servem para parar tudo na hora. Escolha outra tecla.", "Pause and Scroll Lock already stop everything at once. Choose another key.").into()));
            return;
        }
        if c.hotkeys().iter().enumerate().any(|(j, h)| j != i && *h == Some(k)) {
            self.notice = Some((false, format!("{} {}", dh_core::keyname::shown(&k.name()), t.tx("já está em uso em outro atalho desta tela.", "is already another hotkey of this page."))));
            return;
        }
        *c.key(i) = k.name();
        // alone, a key goes on doing what it does in the game
        self.notice = Some((true, t.t("autoclicker.hotkey.saved").replace("{k}", &dh_core::keyname::shown(&k.name())) + if k.bare() { ". " } else { "" } + if k.bare() { t.t("autoclicker.hotkey.bare") } else { "" }));
    }

    /// What is going on, for the line under the title.
    fn status(&self, ui: &Ui, t: &I18n, mode: Option<(Mode, Duration)>) -> String {
        let n = t.num(self.s.engine.count.load(Relaxed) as f64, 0);
        let Some((m, d)) = mode else {
            return if self.s.engine.killed.load(Relaxed) { t.tx("Parado pela tecla Pause ou Scroll Lock.", "Stopped by the Pause or Scroll Lock key.") } else { nav::about(t, "autoclicker") }.into();
        };
        let d = art::seconds(t, d.as_secs() as f32);
        match m {
            Mode::Click if !self.testing() && ui.input(|i| i.pointer.has_pointer()) => t.tx("Esperando o ponteiro sair do DarkHub.", "Waiting for the pointer to leave DarkHub.").into(),
            Mode::Click => format!("{n} {} {d}", t.tx("cliques em", "clicks in")),
            Mode::Record => format!("{n} {} {d}", t.tx("eventos em", "events in")),
            Mode::Steps => format!("{n} {} {d}", t.tx("cliques em", "clicks in")),
            Mode::Play | Mode::Window => format!("{n} {} {d}", t.tx("voltas completas em", "rounds done in")),
        }
    }
    fn testing(&self) -> bool {
        self.test.as_ref().is_some_and(Test::running)
    }

    /// What the button or the hotkey does, with the settings of this very frame.
    fn start(&mut self, ctx: &egui::Context, c: &Config, what: usize) {
        *lock(&self.s.cfg) = c.clone();
        self.notice = None;
        self.test = None;
        self.s.toggle(what);
        ctx.request_repaint();
    }

    fn click_tab(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, mode: Option<Mode>) {
        let on = mode == Some(Mode::Click) && !self.testing();
        let wide = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(wide, if wide < 860.0 { 336.0 } else { 316.0 }), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let left = r.with_max_x(r.left() + 424.0);
        let d = &mut c.defaults;
        // the scale of the needles: from one click in ten seconds to a thousand in one
        art::mouse(ui, t, left, &mut d.button, ((1000.0 / d.interval_ms as f32).log10() + 1.0) / 4.0, on);
        let mut side = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(left.right() + 12.0, r.top() + 18.0), r.max - vec2(24.0, 12.0))));
        let ui = &mut side;
        ui.spacing_mut().item_spacing.y = 10.0;
        let (now, twice) = (pace(d), if d.button == Button::Double { 2 } else { 1 });
        ui.horizontal(|ui| {
            let (n, unit) = if now < 1.0 { (now * 60.0, t.tx("cliques por minuto", "clicks per minute")) } else { (now, t.tx("cliques por segundo", "clicks per second")) };
            ui.label(RichText::new(brief(t, n)).font(theme::display(58.0)).color(P.strong));
            ui.label(RichText::new(unit).font(theme::medium(14.0)).color(P.soft));
            ui::tip(ui, t.tx("É a velocidade pedida. O teste abaixo mostra quantos cliques chegam de verdade.", "This is the speed you ask for. The test below shows how many clicks really arrive."));
        });
        ui.spacing_mut().slider_width = ui.available_width();
        let mut v = now;
        let s = ui.add(egui::Slider::new(&mut v, 0.1 * f64::from(twice)..=1000.0 * f64::from(twice)).logarithmic(true).show_value(false));
        s.widget_info(|| egui::WidgetInfo::slider(true, now, t.tx("Velocidade", "Speed")));
        if s.changed() {
            d.interval_ms = (1000.0 * f64::from(twice) / v).round().clamp(1.0, 10_000.0) as u32;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for n in [1, 5, 10, 20, 50, 100] {
                ui::choice(ui, &mut d.interval_ms, 1000 * twice / n, n.to_string());
            }
            if ui.max_rect().right() - ui.cursor().left() < 130.0 {
                ui.end_row(); // the words and the number stay together
                ui.set_row_height(ui.spacing().interact_size.y);
            } else {
                ui.add_space(12.0);
            }
            let l = ui.label(RichText::new(if twice == 2 { t.tx("um par a cada", "a pair every") } else { t.tx("um a cada", "one every") }).color(P.muted));
            ui.add(DragValue::new(&mut d.interval_ms).range(1..=10_000).suffix(" ms")).labelled_by(l.id);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if (if on { ui::stop(ui, t.tx("Parar", "Stop")) } else { ui::play(ui, t.tx("Iniciar", "Start"), true) }).clicked() {
                self.start(ui.ctx(), c, 0);
            }
            ui.add_space(8.0);
            self.hotkey(ui, t, c, 0);
        });
        ui::help(ui, t.tx("Pause ou Scroll Lock param na hora. Com o ponteiro sobre o DarkHub, os cliques esperam.", "Pause or Scroll Lock stop it at once. While the pointer is over DarkHub, the clicks wait."));
    }

    /// How many of the clicks really arrive: over the page itself, for three seconds.
    fn test_area(&mut self, ui: &mut Ui, t: &I18n, c: &Config, idle: bool) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 164.0), Sense::hover());
        let (now, tint) = (Instant::now(), ui::here(ui.ctx()).tint);
        ui.painter().add(ui::plate(r, P.card, P.line));
        let pad = Rect::from_min_max(r.min + Vec2::splat(14.0), pos2(r.left() + r.width() * 0.52, r.bottom() - 14.0));
        let resp = ui.interact(pad, ui.scope_id().with("test"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let title = t.tx("Clique aqui para testar", "Click here to test");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
        let running = self.testing();
        if let Some(x) = self.test.as_mut().filter(|_| running) {
            let at = (x.since.elapsed().as_secs_f32() / TEST.as_secs_f32()).min(1.0);
            for p in ui.input(|i| i.events.iter().filter_map(|e| match e { egui::Event::PointerButton { pressed: true, pos, .. } if pad.contains(*pos) => Some(*pos), _ => None }).collect::<Vec<_>>()) {
                (x.span, x.n) = (Some((x.span.map_or(now, |s| s.0), now)), x.n + 1);
                x.drops.push((p, now));
                if x.at.last().is_none_or(|l| at - l > 0.003) {
                    x.at.push(at);
                }
            }
            x.drops.retain(|d| now - d.1 < Duration::from_millis(700));
            ui.ctx().request_repaint();
        } else if resp.clicked() && idle {
            self.test = Some(Test { since: now, span: None, n: 0, at: vec![], drops: vec![] });
            self.s.engine.click(c.defaults.button, c.defaults.interval_ms, Some(TEST));
        }
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus() || running, motion::BASE);
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(pad));
        p.rect(pad, 10, P.bg, Stroke::new(1.0, P.line_strong.lerp_to_gamma(P.corona, hot)), StrokeKind::Inside);
        for n in 1..9 {
            p.circle_stroke(pad.center(), 34.0 * n as f32, Stroke::new(1.0, tint.gamma_multiply(0.10 + 0.08 * hot)));
        }
        if let Some(x) = self.test.as_ref().filter(|_| running) {
            for (at, since) in &x.drops {
                let f = (now - *since).as_secs_f32() / 0.7;
                p.circle_stroke(*at, 5.0 + 46.0 * motion::out(f), Stroke::new(2.0, P.corona.gamma_multiply((1.0 - f).max(0.0))));
            }
            p.text(pad.center(), Align2::CENTER_CENTER, x.n, theme::display(40.0), P.strong);
            let done = x.since.elapsed().as_secs_f32() / TEST.as_secs_f32();
            p.rect_filled(Rect::from_min_size(pos2(pad.left(), pad.bottom() - 3.0), vec2(pad.width() * done.min(1.0), 3.0)), 0, P.corona);
        } else {
            ui::glyph_at(ui, "Target", tint, Rect::from_center_size(pad.center() - vec2(0.0, 28.0), Vec2::splat(42.0)), hot);
            for (s, f, c, y) in [(title, theme::semibold(13.5), P.strong, 14.0), (t.tx("e deixe o ponteiro parado por 3 segundos", "and keep the pointer still for 3 seconds"), FontId::proportional(12.0), P.muted, 34.0)] {
                ui.painter().text(pad.center() + vec2(0.0, y), Align2::CENTER_CENTER, s, f, c);
            }
        }
        let mut side = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(pad.right() + 24.0, r.top() + 18.0), r.max - vec2(24.0, 10.0))));
        let ui = &mut side;
        let per = |v: f64| if v < 1.0 { format!("{} {}", brief(t, v * 60.0), t.tx("por minuto", "per minute")) } else { format!("{} {}", brief(t, v), t.tx("por segundo", "per second")) };
        let (asked, got) = (pace(&c.defaults), self.test.as_ref().and_then(Test::rate));
        let top = asked.max(got.unwrap_or(0.0));
        lane(ui, t.tx("Pedidos", "Asked"), &per(asked), asked / top, tint);
        lane(ui, t.tx("Recebidos", "Received"), &got.map_or(String::new(), per), got.unwrap_or(0.0) / top, P.corona);
        let (s, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
        ui.painter().hline(s.x_range(), s.center().y, Stroke::new(1.0, P.line_strong));
        for at in self.test.iter().flat_map(|x| &x.at) {
            ui.painter().vline(s.left() + 1.0 + (s.width() - 2.0) * at, s.y_range(), Stroke::new(1.2, P.corona.gamma_multiply(0.8)));
        }
        match &self.test {
            None => _ = ui::help(ui, t.tx("Mostra quantos cliques chegam de verdade a um programa.", "Shows how many clicks really reach a program.")),
            Some(x) if x.n > 0 => _ = ui::help(ui, &format!("{} {}", t.num(f64::from(x.n), 0), t.tx("cliques chegaram", "clicks arrived"))),
            Some(_) if running => _ = ui::help(ui, t.tx("Esperando os cliques…", "Waiting for the clicks…")),
            Some(_) => _ = ui.label(RichText::new(t.tx("Nenhum clique chegou. O ponteiro saiu da área?", "No click arrived. Did the pointer leave the area?")).size(12.0).color(P.warn)),
        }
    }

    /// Speed, how many times, and the button that plays. `ms`: how long one round takes at 1x.
    fn transport(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, points: bool, ms: u64, mode: Option<Mode>) {
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 9.0;
            ui.horizontal(|ui| {
                let name = if points { t.tx("Iniciar pontos", "Start points") } else { t.tx("Reproduzir", "Play") };
                let playing = mode == Some(Mode::Play);
                let mut hit = if playing { ui::stop(ui, t.tx("Parar", "Stop")) } else { ui::play(ui, name, ms > 0) };
                if ms == 0 {
                    hit = hit.on_hover_text(t.tx("Ligue ao menos um ponto da lista.", "Turn on at least one point of the list."));
                }
                if hit.clicked() && !points {
                    self.start(ui.ctx(), c, 2);
                } else if hit.clicked() && playing {
                    self.s.engine.stop();
                } else if hit.clicked() {
                    self.notice = None;
                    if mode == Some(Mode::Record) {
                        self.s.keep_recording();
                    }
                    let (p, curved) = (c.waypoints.clone(), c.waypoint_options.human_arc);
                    self.s.engine.play_made(move || Arc::new(clicker::from_points(&p, curved)), c.rate());
                }
                ui.add_space(8.0);
                if !points {
                    self.hotkey(ui, t, c, 2);
                } else if ms > 0 {
                    ui.label(RichText::new(format!("{} {}", t.tx("Uma volta leva", "One round takes"), art::seconds(t, (ms as f64 / 1000.0 / c.rec.speed) as f32))).color(P.soft));
                }
            });
            ui.add_space(3.0);
            choices(ui, t.tx("Velocidade", "Speed"), |ui| {
                for s in [0.5, 1.0, 2.0, 8.0, 100.0] {
                    ui::choice(ui, &mut c.rec.speed, s, format!("{}x", convert_number(t, s)));
                }
                let r = ui.add(DragValue::new(&mut c.rec.speed).range(0.1..=100.0).speed(0.05).max_decimals(2).suffix("x").custom_formatter(|n, _| convert_number(t, n)).custom_parser(|s| s.trim().trim_end_matches('x').replace(',', ".").parse().ok()));
                crate::named(&r, t.tx("Velocidade", "Speed"));
            });
            choices(ui, t.tx("Repetir", "Repeat"), |ui| {
                ui::choice(ui, &mut c.rec.continuous, true, t.tx("Sem parar (loop)", "Loop until stopped"));
                ui::choice(ui, &mut c.rec.continuous, false, t.tx("Contar", "Count"));
                if !c.rec.continuous {
                    let r = ui.add(DragValue::new(&mut c.rec.loops).range(1..=99_999).suffix("x"));
                    crate::named(&r, t.tx("Vezes", "Times"));
                }
            });
            if points {
                choices(ui, t.tx("Caminho", "Path"), |ui| {
                    ui::choice(ui, &mut c.waypoint_options.human_arc, true, t.tx("Em curva, como a mão", "Curved, like a hand"));
                    ui::choice(ui, &mut c.waypoint_options.human_arc, false, t.tx("Reto", "Straight"));
                });
            }
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| self.export(ui, t, c, points, ms > 0 && !self.job.running()));
            let plays = clicker::exe_speed(c.rec.speed);
            if (plays - c.rec.speed).abs() > 0.001 {
                let s = |n: f64| format!("{}x", convert_number(t, n));
                ui::help(ui, &t.tx("O .exe do TinyTask só aceita 0,5x e velocidades inteiras: {a} vira {b} nele.", "TinyTask's .exe only takes 0.5x and whole speeds: {a} becomes {b} in it.").replace("{a}", &s(c.rec.speed)).replace("{b}", &s(plays)));
            }
            // from inside a game there is no button to press
            let key = c.hotkeys()[2].filter(|_| c.on).map_or_else(
                || t.tx("Sem essas teclas no teclado? Defina no Gravador um atalho para reproduzir: ele também para.", "No such keys on your keyboard? Set a hotkey to play in the Recorder: it also stops.").to_string(),
                |k| format!("{} {}.", dh_core::keyname::shown(&k.name()), t.tx("também para", "stops it too")),
            );
            ui::help(ui, &format!("{} {key}", t.tx("Pause ou Scroll Lock param na hora.", "Pause or Scroll Lock stop it at once.")));
        });
    }

    fn export(&mut self, ui: &mut Ui, t: &I18n, c: &Config, points: bool, ok: bool) {
        let name = if points { t.tx("pontos", "points") } else { "macro" }.to_string();
        let (rec, r) = (self.s.clone(), c.rate());
        let points = points.then(|| c.waypoint_options.human_arc);
        let ev = move |p: &[Point]| points.map_or_else(|| lock(&rec.rec).clone(), |curved| Arc::new(clicker::from_points(p, curved)));
        if ui::act(ui, "Save", t.tx("Salvar .rec", "Save .rec"), ok).clicked() {
            let p = c.waypoints.clone();
            self.job.start(ui.ctx(), move || {
                let Some(f) = ui::file_dialog().add_filter("TinyTask", &["rec"]).set_file_name(format!("{name}.rec")).save_file() else { return Ok(Done::Nothing) };
                settings::write_atomic(&f, &clicker::encode(&ev(&p))).map_err(|e| e.to_string())?;
                Ok(Done::Saved(f))
            });
        } else if ui::act(ui, "FileOutput", t.tx("Criar .exe", "Make .exe"), ok).on_hover_text(t.tx("Cria um programa que repete a macro sozinho. Precisa da sua cópia do TinyTask 1.77.", "Makes a program that plays the macro alone. Needs your copy of TinyTask 1.77.")).clicked() {
            let (p, t) = (c.waypoints.clone(), t.clone());
            self.job.start(ui.ctx(), move || {
                let Some(base) = ui::file_dialog().set_title(t.tx("Escolha o seu TinyTask 1.77", "Choose your TinyTask 1.77")).add_filter("TinyTask", &["exe"]).pick_file() else { return Ok(Done::Nothing) };
                let out = clicker::compile(&read_limited(&base)?, &ev(&p), r).map_err(|e| bad_rec(&t, e))?;
                let Some(f) = ui::file_dialog().add_filter("exe", &["exe"]).set_file_name(format!("{name}.exe")).save_file() else { return Ok(Done::Nothing) };
                if f == base {
                    return Err(t.tx("Escolha outro nome: este é o próprio TinyTask.", "Choose another name: this is TinyTask itself.").into());
                }
                settings::write_atomic(&f, &out).map_err(|e| e.to_string())?;
                Ok(Done::Saved(f))
            });
        }
    }

    fn points_tab(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, mode: Option<Mode>) {
        let was = self.chosen;
        let all = ui.available_width();
        let list = if all < 700.0 { all } else { (all * 0.4).clamp(320.0, 410.0) };
        let map = if all < 700.0 { all } else { all - list - 10.0 };
        let (side, down) = (egui::Layout::left_to_right(egui::Align::Min), egui::Layout::top_down(egui::Align::Min));
        ui.with_layout(if all < 700.0 { down } else { side }, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(10.0);
            ui.vertical(|ui| {
                ui.set_width(map);
                self.map(ui, t, c, mode == Some(Mode::Play));
                self.transport(ui, t, c, true, clicker::round_ms(&c.waypoints), mode);
            });
            ui.vertical(|ui| {
                ui.set_width(list);
                ui::card(ui, |ui| self.list(ui, t, c, self.chosen != was));
            });
        });
    }
    /// The monitors with the points on them.
    fn map(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, playing: bool) {
        let wide = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(wide, art::tall(&self.screens, wide - 28.0).clamp(150.0, 290.0) + 50.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        ui::glow(ui, r.shrink(1.0), r.center(), 320.0, ui::here(ui.ctx()).tint, 0.06);
        let fit = art::Fit::new(Rect::from_min_max(r.min + Vec2::splat(14.0), r.max - vec2(14.0, 36.0)), &self.screens, c.waypoints.iter().map(|p| (p.x, p.y)));
        art::monitors(ui.painter(), &fit, &self.screens);
        art::map(ui, &fit, &mut c.waypoints, &mut self.chosen, c.waypoint_options.human_arc, playing.then(|| self.s.engine.io.cursor()));
        let line = if c.waypoints.is_empty() { t.tx("O DarkHub vai de um ponto a outro, na ordem, e clica em cada um.", "DarkHub goes from one point to the next, in order, and clicks each one.") } else { t.tx("Arraste um ponto para mudar o lugar dele.", "Drag a point to change its place.") };
        ui.painter().text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, line, FontId::proportional(12.0), P.muted);
    }
    /// `jump`: a point was chosen on the monitors, and its line has to be seen.
    fn list(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, jump: bool) {
        let n = c.waypoints.len();
        let room = n < MAX_POINTS;
        let mut mark = false;
        if n == 0 {
            ui::empty(ui, "Route", t.tx("Nenhum ponto ainda", "No points yet"), t.tx("Marque na tela os lugares onde clicar.", "Mark on the screen the places to click."), |ui| {
                mark = ui::go(ui, "Crosshair", t.tx("Marcar na tela", "Mark on the screen"), !self.job.running()).clicked();
                if ui::act(ui, "Plus", t.tx("Adicionar à mão", "Add by hand"), true).clicked() {
                    self.add(c);
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    mark = ui::act(ui, "Crosshair", t.tx("Marcar na tela", "Mark on the screen"), room && !self.job.running()).clicked();
                    ui.add_enabled_ui(room, |ui| {
                        if ui::icon_button(ui, "Plus", t.tx("Adicionar à mão", "Add by hand")).clicked() {
                            self.add(c);
                        }
                    });
                    self.clear |= ui::icon_button(ui, "Trash2", t.tx("Limpar lista", "Clear list")).clicked();
                });
                ui::section(ui, t.tx("Pontos", "Points"));
            });
        }
        if mark {
            let help = t.tx("Clique em cada ponto. Enter termina, Backspace desfaz, Esc cancela.", "Click each point. Enter finishes, Backspace undoes, Esc cancels.").to_string();
            self.job.start(ui.ctx(), move || Ok(overlay::points(MAX_POINTS - n, n, &help)?.map_or(Done::Nothing, Done::Points)));
        }
        let mut go = None;
        let tall = (ui.ctx().content_rect().height() - 340.0).max(250.0);
        egui::ScrollArea::vertical().id_salt("points").max_height(tall).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for i in 0..n {
                let on = self.chosen == Some(i);
                let p = &mut c.waypoints[i];
                let name = if p.label.is_empty() { format!("{} {}", t.tx("Ponto", "Point"), i + 1) } else { p.label.clone() };
                let r = ui::row(ui, ("point", i), &name, on, 46.0, |ui| {
                    ui::at_right(ui, |ui| ui::switch(ui, &mut p.enabled, &format!("{} {}", t.tx("Usar", "Use"), i + 1)));
                    ui.multiply_opacity(if p.enabled { 1.0 } else { 0.5 });
                    let (b, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    art::bead(ui, b.center(), i + 1, p.enabled, 0.0, f32::from(u8::from(on)));
                    ui::lines(ui, &name, &format!("{}, {}   {}", p.x, p.y, button(t, p.button)));
                });
                if r.clicked() {
                    self.chosen = (!on).then_some(i);
                }
                if on && jump {
                    r.scroll_to_me(None);
                }
                if on && let Some(to) = fields(ui, t, p, i, n) {
                    go = Some((i, to));
                }
            }
        });
        if let Some((i, to)) = go {
            if i == to {
                c.waypoints.remove(i);
                self.chosen = None;
            } else {
                c.waypoints.swap(i, to);
                self.chosen = Some(to);
            }
        }
    }
    fn add(&mut self, c: &mut Config) {
        // in the middle of the main monitor, where it can be seen and dragged
        let at = self.screens.iter().find(|s| s.primary).map_or([0; 4], |s| s.at);
        self.chosen = Some(c.waypoints.len());
        c.waypoints.push(Point { x: (at[0] + at[2]) / 2, y: (at[1] + at[3]) / 2, ..Default::default() });
    }

    fn rec_tab(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, mode: Option<(Mode, Duration)>) {
        let ev = lock(&self.s.rec).clone();
        if let Some(Ok(d)) = self.draw.poll() {
            self.drawn = Some(d);
        }
        if !ev.is_empty() && !self.draw.running() && !self.drawn.as_ref().is_some_and(|d| Arc::ptr_eq(&d.0, &ev)) {
            let ev = ev.clone();
            self.draw.start(ui.ctx(), move || { let d = clicker::trace(&ev); (ev, d) });
        }
        let recording = mode.filter(|m| m.0 == Mode::Record).map(|m| m.1);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let left = (ui.available_width() * 0.32).clamp(262.0, 330.0);
            ui.vertical(|ui| {
                ui.set_width(left);
                ui::card(ui, |ui| self.record(ui, t, c, recording));
            });
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                if recording.is_some() {
                    ui::card(ui, |ui| ui::empty(ui, "Disc", t.tx("Gravando", "Recording"), t.tx("Faça agora o que quer repetir. O que acontece sobre a janela do DarkHub fica de fora.", "Do now what you want to repeat. What happens over the DarkHub window is left out."), |_| {}));
                } else if ev.is_empty() {
                    ui::card(ui, |ui| ui::empty(ui, "Route", t.tx("Nenhuma macro ainda", "No macro yet"), t.tx("Grave o que você faz com o mouse e o teclado, ou abra um arquivo .rec ou .exe do TinyTask.", "Record what you do with the mouse and the keyboard, or open a TinyTask .rec or .exe file."), |_| {}));
                } else {
                    let ms = clicker::length_ms(&ev);
                    ui::card(ui, |ui| self.picture(ui, t, c, ms, mode.is_some_and(|m| m.0 == Mode::Play)));
                    self.transport(ui, t, c, false, u64::from(ms).max(1), mode.map(|m| m.0));
                }
            });
        });
    }
    fn record(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, since: Option<Duration>) {
        let line = since.map_or_else(|| t.tx("O mouse e o teclado", "Mouse and keyboard").to_string(), |d| art::seconds(t, d.as_secs() as f32));
        if art::recorder(ui, since.is_some(), if since.is_some() { t.tx("Parar gravação", "Stop recording") } else { t.tx("Gravar", "Record") }, &line).clicked() {
            self.start(ui.ctx(), c, 1);
        }
        ui::middle(ui, |ui| self.hotkey(ui, t, c, 1));
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            ui::icon(ui, "AlertTriangle", 14.0, P.soft);
            ui.vertical(|ui| ui::help(ui, t.tx("Guarda tudo o que você digitar, inclusive senhas. A roda e os botões laterais do mouse ficam de fora.", "It keeps everything you type, passwords included. The mouse wheel and the side buttons are left out.")));
        });
        ui.add_space(6.0);
        let idle = !self.job.running();
        if ui::act(ui, "FolderOpen", t.tx("Abrir arquivo", "Open file"), idle).on_hover_text(t.tx("Um .rec ou um .exe feito pelo TinyTask. Também pode ser solto aqui.", "A .rec or an .exe made by TinyTask. It can also be dropped here.")).clicked() {
            let t = t.clone();
            self.job.start(ui.ctx(), move || ui::file_dialog().add_filter("TinyTask", &["rec", "exe"]).pick_file().map_or(Ok(Done::Nothing), |f| open(&t, &f)));
        }
        let kept = !lock(&self.s.before).is_empty();
        if kept && ui::act(ui, "Undo2", t.tx("Trazer a macro anterior", "Bring back the previous macro"), since.is_none()).on_hover_text(t.tx("Troca a macro atual pela que ela substituiu.", "Swaps the current macro with the one it replaced.")).clicked() {
            self.s.swap_macro();
        }
    }
    /// The macro as a drawing: where the pointer went, and when there were clicks and keys.
    fn picture(&mut self, ui: &mut Ui, t: &I18n, c: &Config, ms: u32, playing: bool) {
        let size = vec2(ui.available_width(), art::tall(&self.screens, ui.available_width()).clamp(130.0, 230.0));
        let Some((_, m)) = &self.drawn else {
            ui::skeleton(ui, size + vec2(0.0, 98.0));
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let n = |n: usize, one: &str, many: &str| format!("{} {}", t.num(n as f64, 0), if n == 1 { one } else { many });
            for (icon, text) in [
                ("Timer", art::seconds(t, ms as f32 / 1000.0)),
                ("MousePointerClick", n(m.clicks, t.tx("clique", "click"), t.tx("cliques", "clicks"))),
                ("Keyboard", n(m.keys, t.tx("tecla", "key"), t.tx("teclas", "keys"))),
                ("Route", n(m.moves, t.tx("movimento", "move"), t.tx("movimentos", "moves"))),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui::icon(ui, icon, 16.0, ui::here(ui.ctx()).tint);
                    ui.label(RichText::new(text).font(theme::medium(13.0)).color(P.text));
                });
            }
        });
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        let fit = art::Fit::new(r, &self.screens, m.path.iter().copied());
        art::monitors(ui.painter(), &fit, &self.screens);
        art::trace(ui, &fit, m, playing.then(|| self.s.engine.io.cursor()));
        let done = self.round.1.elapsed().as_secs_f64() * c.rec.speed * 1000.0 / f64::from(ms.max(1));
        art::strip(ui, t, m, playing.then_some(done.min(1.0) as f32));
    }

    fn receive(&mut self, t: &I18n, c: &mut Config, r: Result<Result<Done, String>, ()>) {
        match r {
            Ok(Ok(Done::Points(p))) => {
                self.chosen = None;
                for (x, y) in p {
                    c.waypoints.push(Point { x, y, label: format!("{} {}", t.tx("Ponto", "Point"), c.waypoints.len() + 1), ..Default::default() });
                }
            }
            Ok(Ok(Done::Opened(ev, r))) => {
                if let Some(r) = r {
                    c.rec.speed = r.speed;
                    c.rec.continuous = r.loops.is_none();
                    c.rec.loops = r.loops.unwrap_or(1).clamp(1, 99_999);
                }
                self.tab = Tab::Rec;
                self.s.set_macro(ev);
            }
            Ok(Ok(Done::Saved(f))) => self.notice = Some((true, format!("{} {}", t.tx("Salvo em", "Saved to"), f.display()))),
            Ok(Ok(Done::Nothing)) => {}
            Ok(Err(e)) => self.notice = Some((false, e)),
            Err(()) => self.notice = Some((false, t.tx("A operação parou no meio. Tente de novo.", "The operation stopped halfway. Try again.").into())),
        }
    }
}

/// Clicks per second that are asked for.
fn pace(d: &Clicks) -> f64 {
    if d.button == Button::Double { 2000.0 / f64::from(d.interval_ms) } else { 1000.0 / f64::from(d.interval_ms) }
}
/// Decimals only when there are any.
fn brief(t: &I18n, n: f64) -> String {
    t.num(n, usize::from((n - n.round()).abs() >= 0.05))
}
fn button(t: &I18n, b: Button) -> &str {
    t.t(BUTTONS.iter().find(|x| x.0 == b).map_or("", |x| x.1))
}
fn open(t: &I18n, f: &Path) -> Result<Done, String> {
    clicker::decode(&read_limited(f)?).map(|(e, r)| Done::Opened(e, r)).map_err(|e| bad_rec(t, e))
}

/// One of two bars that are compared, with its value at the right.
fn lane(ui: &mut Ui, name: &str, value: &str, share: f64, color: Color32) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {value}")));
    let p = ui.painter();
    p.text(r.left_top(), Align2::LEFT_TOP, name, theme::medium(12.5), P.soft);
    p.text(r.right_top(), Align2::RIGHT_TOP, value, theme::semibold(12.5), P.strong);
    let track = Rect::from_min_max(pos2(r.left(), r.bottom() - 7.0), r.max);
    p.rect_filled(track, 3.5, P.line);
    let v = motion::to(ui.ctx(), resp.id.with("share"), share as f32, motion::SLOW);
    if v > 0.0 {
        ui.painter().rect_filled(track.with_max_x(track.left() + (track.width() * v).max(7.0)), 3.5, color);
    }
}
/// A line of choices, with its name at the left.
fn choices(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        let (r, _) = ui.allocate_exact_size(vec2(82.0, 28.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, theme::medium(13.0), P.soft);
        add(ui);
    });
}
/// What a point does. The answer is where it goes in the list: its own place means out of it.
fn fields(ui: &mut Ui, t: &I18n, p: &mut Point, i: usize, n: usize) -> Option<usize> {
    let name = |r: &Response, what: &str| crate::named(r, &format!("{what} {}", i + 1));
    fn over(ui: &mut Ui, what: &str) {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(what).size(11.5).color(P.muted));
    }
    let mut go = None;
    egui::Frame::new().inner_margin(egui::Margin { left: 10, right: 10, top: 4, bottom: 12 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let what = t.tx("Nome", "Name");
        name(&ui.add(egui::TextEdit::singleline(&mut p.label).id_salt(("name", i)).hint_text(what).char_limit(48).desired_width(f32::INFINITY)), what);
        ui.columns(3, |ui| {
            for (ui, (what, v)) in ui.iter_mut().zip([("X", &mut p.x), ("Y", &mut p.y)]) {
                over(ui, what);
                name(&ui.add_sized([ui.available_width(), 28.0], DragValue::new(v).range(-32768..=32767)), what);
            }
            let (ui, what) = (&mut ui[2], t.tx("Botão", "Button"));
            over(ui, what);
            let r = ui::combo(("button", i)).width(ui.available_width()).selected_text(button(t, p.button)).show_ui(ui, |ui| {
                for (b, k) in BUTTONS {
                    ui::choice(ui, &mut p.button, b, t.t(k));
                }
            });
            name(&r.response, what);
        });
        ui.columns(3, |ui| {
            for (ui, (what, v, range)) in ui.iter_mut().zip([(t.tx("Chegar em", "Arrive in"), &mut p.move_ms, 0..=30_000), (t.tx("Segurar", "Hold"), &mut p.hold_ms, 12..=5_000), (t.tx("Esperar", "Wait"), &mut p.wait_ms, 10..=600_000)]) {
                over(ui, what);
                name(&ui.add_sized([ui.available_width(), 28.0], DragValue::new(v).range(range).suffix(" ms")), what);
            }
        });
        ui.horizontal(|ui| {
            for (icon, what, ok, to) in [("ChevronUp", t.tx("Subir", "Move up"), i > 0, i.wrapping_sub(1)), ("ChevronDown", t.tx("Descer", "Move down"), i + 1 < n, i + 1), ("Trash2", t.tx("Remover", "Remove"), true, i)] {
                ui.add_enabled_ui(ok, |ui| {
                    if ui::icon_button(ui, icon, what).clicked() {
                        go = Some(to);
                    }
                });
            }
        });
    });
    go
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        self.s.live.store(true, Relaxed);
        self.boot(ctx);
    }
    fn hidden(&mut self, _: &mut Cx) {
        *lock(&self.s.capture) = None;
        self.looked = false;
        self.window.hidden();
        self.save();
    }
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "points" => Tab::Points,
            "recorder" => Tab::Rec,
            "window" => Tab::Window,
            _ => Tab::Click,
        };
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.s.engine.mode().map(|m| (doing(t, m.0).into(), P.ok))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let c = lock(&self.s.cfg);
        let line = if c.hotkey.is_empty() { t.tx("Os atalhos de cliques e macros, em qualquer programa.", "The hotkeys of clicks and macros, in any program.").into() } else { format!("{} {}", dh_core::keyname::shown(&c.hotkey), t.tx("liga e desliga os cliques, em qualquer programa.", "turns the clicks on and off, in any program.")) };
        Some(Background { on: c.on, line })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        lock(&self.s.cfg).on = on;
        self.dirty = Some(Instant::now());
        self.save();
    }
    fn choose(&mut self, on: bool, _: &I18n, _: &egui::Context) -> bool {
        // before the file was read, the reading would write over the choice; one that could not be read is never replaced, and
        // the choice waits for a start that reads it
        if !self.s.ready.load(Relaxed) || lock(&self.s.unread).is_some() {
            return false;
        }
        lock(&self.s.cfg).on = on;
        self.s.used.fetch_or(on, Relaxed); // the hotkey answers a quick tap from now on
        self.s.save()
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let (s, dirty) = (self.s.clone(), self.dirty.take().is_some());
        if self.s.engine.mode().is_some_and(|m| m.0 == Mode::Steps) {
            self.s.engine.stop(); // quick: it only looks at the mouse
        }
        let (window, changed) = (self.window.s.clone(), self.window.pending());
        Some(Box::new(move || {
            if dirty {
                s.save();
            }
            if s.engine.full() || s.engine.mode().is_some_and(|m| m.0 == Mode::Record) {
                s.keep_recording();
                s.store(); // now: the thread that writes would end with the app
            }
            if changed {
                window.save();
            }
            window.give_back();
            s.engine.stop(); // no key may stay held after the app closes
        }))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.boot(ui.ctx());
        if !self.s.ready.load(Relaxed) {
            ui::head(ui, t, |_| {});
            ui::waiting(ui, t, None, 2, 180.0);
            return;
        }
        if self.s.live.load(Relaxed) && !self.s.used.swap(true, Relaxed) {
            self.dirty = Some(Instant::now()); // the next start knows it
        }
        let before = lock(&self.s.cfg).clone();
        let mut c = before.clone();
        self.learn(t, &mut c);
        if let Some(r) = self.job.poll() {
            self.receive(t, &mut c, r);
        }
        if let Some(e) = lock(&self.s.failed).take() {
            self.notice = Some((false, e));
        }
        if let Some(Ok(s)) = self.look.poll() {
            self.screens = s;
        }
        if !matches!(self.tab, Tab::Click | Tab::Window) && !std::mem::replace(&mut self.looked, true) {
            self.look.start(ui.ctx(), dh_core::sys::screens);
        }
        let file = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(f) = file.filter(|_| !self.job.running()) {
            let t = t.clone();
            self.job.start(ui.ctx(), move || open(&t, &f));
        }
        if self.s.engine.full() {
            self.s.keep_recording();
        }
        let mode = self.s.engine.mode();
        let n = self.s.engine.count.load(Relaxed);
        if self.round.0 != n || !mode.is_some_and(|m| m.0 == Mode::Play) {
            self.round = (n, Instant::now());
        }
        if mode.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(if motion::flows(ui.ctx()) { 16 } else { 100 }));
        }
        ui::page(ui, nav::name(t, "autoclicker"), &self.status(ui, t, mode), |ui| {
            let name = t.tx("Atalhos", "Hotkeys");
            ui::switch(ui, &mut c.on, name).on_hover_text(t.tx("Desligado, os atalhos do teclado param de valer. Os botões daqui continuam.", "Off, the keyboard hotkeys stop working. The buttons here go on."));
            ui.label(RichText::new(name).color(P.soft));
            if let Some(m) = mode {
                ui::badge(ui, doing(t, m.0), P.ok);
            }
        });
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Click, "MousePointerClick", t.tx("Clicador", "Clicker")), (Tab::Points, "Route", t.tx("Pontos", "Points")), (Tab::Rec, "Disc", t.tx("Gravador", "Recorder")), (Tab::Window, "AppWindow", t.tx("Em uma janela", "In a window"))]);
        if let Some(e) = &*lock(&self.s.unread) {
            ui::notice(ui, P.bad, &format!("{} {e}", t.tx("As configurações e a macro guardadas não puderam ser lidas, por isso o que mudar aqui não será salvo. Reabra o DarkHub para tentar de novo.", "The saved settings and macro could not be read, so changes made here are not saved. Reopen DarkHub to try again.")));
        }
        if let Some((ok, s)) = &self.notice {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        match self.tab {
            Tab::Click => {
                self.click_tab(ui, t, &mut c, mode.map(|m| m.0));
                self.test_area(ui, t, &c, mode.is_none());
            }
            Tab::Points => self.points_tab(ui, t, &mut c, mode.map(|m| m.0)),
            Tab::Rec => self.rec_tab(ui, t, &mut c, mode),
            Tab::Window => self.window.show(ui, t, &self.s.engine, mode.map(|m| m.0)),
        }
        if self.clear {
            let text = format!("{} {}", c.waypoints.len(), t.tx("pontos saem da lista. Isto não pode ser desfeito.", "points leave the list. This cannot be undone."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "clear-points", t.tx("Limpar a lista?", "Clear the list?"), &text, t.tx("Limpar", "Clear")) {
                self.clear = false;
                if yes {
                    c.waypoints.clear();
                    self.chosen = None;
                }
            }
        }
        if c != before {
            *lock(&self.s.cfg) = c;
            self.dirty = Some(Instant::now());
        }
        // a second after the last change: dragging a number would write the file on every frame
        if let Some(d) = self.dirty {
            if d.elapsed() > Duration::from_secs(1) { self.save() } else { ui.ctx().request_repaint_after(Duration::from_secs(1)) }
        }
    }
}
fn doing(t: &I18n, m: Mode) -> &'static str {
    let (pt, en) = match m {
        Mode::Click => ("Clicando", "Clicking"),
        Mode::Record | Mode::Steps => ("Gravando", "Recording"),
        Mode::Play | Mode::Window => ("Reproduzindo", "Playing"),
    };
    t.tx(pt, en)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clicker::tests::Fake;
    use crate::vault::tests::Dir;
    use dh_core::i18n::Lang;
    use dh_core::sensors::Sensors;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn the_first_time_reads_the_electron_settings() {
        let d = Dir::new("ac");
        let (ours, theirs) = (d.0.join("n"), d.0.join("e"));
        std::fs::create_dir_all(&ours).unwrap();
        std::fs::create_dir_all(&theirs).unwrap();
        assert!(read(&ours, &theirs).unwrap().0 == Config::default());
        std::fs::write(theirs.join("autoclicker.json"), r#"{"hotkey":"F6","defaults":{"button":"double","intervalMs":0},"macro":{"speed":2,"loops":7,"continuous":true,"recordHotkey":"","playHotkey":"Alt+P","fileName":"x"},"waypoints":[{"id":"p","x":-5,"y":9,"button":"right","moveMs":1,"waitMs":1,"enabled":false}],"waypointOptions":{"humanArc":false}}"#).unwrap();
        let ev = vec![Ev { kind: 0x200, a: 1, b: 2, ms: 0, hwnd: 0 }];
        std::fs::write(theirs.join("autoclicker-last.rec"), clicker::encode(&ev)).unwrap();
        let (c, e, _) = read(&ours, &theirs).unwrap();
        assert_eq!((c.hotkey.as_str(), c.defaults.button, c.defaults.interval_ms), ("Ctrl+Shift+F6", Button::Double, 1));
        assert_eq!((c.hotkeys()[1], c.hotkeys()[2].unwrap().name(), c.rate(), e), (None, "Alt+P".into(), Rate { speed: 2.0, loops: None }, ev));
        assert_eq!(c.waypoints[0], Point { enabled: false, x: -5, y: 9, button: Button::Right, move_ms: 1, wait_ms: 10, ..Default::default() });
        // once there is one here, the other is not read again
        std::fs::write(ours.join("autoclicker.json"), serde_json::to_vec(&Config::default()).unwrap()).unwrap();
        assert!(read(&ours, &theirs).unwrap().0 == Config::default());
        // in use: an error, not the defaults; damaged: kept aside
        use std::os::windows::fs::OpenOptionsExt;
        let f = ours.join("autoclicker.json");
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        assert!(read(&ours, &theirs).is_err());
        drop(held);
        std::fs::write(&f, b"{oops").unwrap();
        assert!(read(&ours, &theirs).unwrap().0 == Config::default());
        assert_eq!(std::fs::read(ours.join("autoclicker.json.broken")).unwrap(), b"{oops");
        // a key that stops everything is no hotkey
        assert_eq!(Config { hotkey: "Ctrl+Pause".into(), ..Default::default() }.fix().hotkey, "");
    }
    #[test]
    fn a_new_macro_keeps_the_one_before() {
        let d = Dir::new("acprev");
        let io = Arc::new(Fake::default());
        let page = Page::with(d.0.clone(), d.0.join("none"), io.clone());
        let m = |a| vec![Ev { kind: 0x200, a, b: 0, ms: 0, hwnd: 0 }, Ev { kind: 0x200, a, b: 1, ms: 5, hwnd: 0 }];
        page.s.set_macro(m(1));
        page.s.set_macro(m(2));
        page.s.store();
        let kept = || { let k = read(&d.0, &d.0.join("none")).unwrap(); (k.1, k.2) };
        std::fs::write(d.0.join("autoclicker.json"), b"{}").unwrap();
        assert_eq!(kept(), (m(2), m(1)));
        page.s.swap_macro();
        page.s.store();
        assert_eq!(kept(), (m(1), m(2)));
        // closing in the middle of a recording keeps it, and the macro it replaces
        page.s.engine.record(vec![]);
        for i in 1..=15 {
            *io.at.lock().unwrap() = (i, i);
            std::thread::sleep(Duration::from_millis(40));
        }
        drop(page);
        let (now, before) = kept();
        assert!(now.len() > 2 && before == m(1));
    }

    /// Who never opened the page: the thread rests, and the hotkey works all the same.
    #[test]
    fn the_first_press_of_a_hotkey_counts() {
        let d = Dir::new("acidle");
        let io = Arc::new(Fake::default());
        let mut page = Page::with(d.0.clone(), d.0.join("none"), io.clone());
        dh_core::Page::start(&mut page, &egui::Context::default());
        let until = |f: &dyn Fn() -> bool| assert!((0..500).any(|_| { std::thread::sleep(Duration::from_millis(10)); f() }));
        until(&|| page.s.ready.load(Relaxed));
        assert!(!page.s.used.load(Relaxed));
        io.hold(&[0x11, 0x10, 0x75]);
        until(&|| page.s.engine.mode().is_some() && d.0.join("autoclicker.json").exists());
        io.hold(&[]);
        assert!(page.s.used.load(Relaxed));
    }

    /// Start and stop by the button, then by the hotkey, with a pretend mouse.
    #[test]
    fn starts_and_stops() {
        let d = Dir::new("acui");
        let io = Arc::new(Fake::default());
        let page = Page::with(d.0.clone(), d.0.join("none"), io.clone());
        page.s.live.store(true, Relaxed);
        let sensors = Sensors::start(|| {});
        let mut first = true;
        let mut h = Harness::builder().with_size(vec2(1100.0, 900.0)).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(Lang::En), sensors: &sensors, go: &mut None });
        }, page);
        let wait = |h: &mut Harness<'_, Page>, what: &str| {
            for _ in 0..1000 {
                h.step();
                if h.query_by_label(what).is_some() {
                    return h.run_steps(2);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("waited too long for {what}");
        };
        wait(&mut h, "Start");
        h.get_by_label("Start").click();
        wait(&mut h, "Stop");
        std::thread::sleep(Duration::from_millis(120));
        h.get_by_label("Stop").click();
        wait(&mut h, "Start");
        assert!(io.sent.lock().unwrap().len() >= 2 && h.state().s.engine.mode().is_none());
        io.hold(&[0x11, 0x10, 0x75]);
        wait(&mut h, "Stop");
        io.hold(&[]);
        std::thread::sleep(Duration::from_millis(60));
        io.hold(&[0x11, 0x10, 0x75]);
        wait(&mut h, "Start");
        io.hold(&[]); // a macro waits for the keys that started it
        lock(&h.state().s.cfg).waypoints = vec![Point::default(); 3];
        h.get_by_label("Points").click();
        h.run_steps(3);
        h.get_by_label("Point 1").click();
        h.run_steps(3);
        h.get_by_label("Move down").click();
        h.run_steps(2);
        h.get_by_label("Start points").click();
        h.run_steps(2);
        wait(&mut h, "Start points");
        h.get_by_label("Recorder").click();
        h.run_steps(3);
    }

    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        use dh_core::Page as _;
        let d = Dir::new("acchoose");
        let (ctx, t) = (egui::Context::default(), I18n::new(Lang::En));
        let mut page = Page::with(d.0.clone(), d.0.join("none"), Arc::new(Fake::default()));
        assert!(!page.choose(false, &t, &ctx) && !d.0.join("autoclicker.json").exists());
        dh_core::Page::start(&mut page, &ctx);
        assert!((0..500).any(|_| page.choose(false, &t, &ctx) || { std::thread::sleep(Duration::from_millis(10)); false }));
        assert!(!page.background(&t).unwrap().on && !read(&d.0, &d.0.join("none")).unwrap().0.on);
        assert!(page.choose(true, &t, &ctx) && read(&d.0, &d.0.join("none")).unwrap().0.on);
    }
}
