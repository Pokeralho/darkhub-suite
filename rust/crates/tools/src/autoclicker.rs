use crate::bridge::lock;
use crate::clicker::{self, BadRec, Button, Capture, Engine, Ev, Hotkey, Io, MAX_POINTS, Mode, Point, Rate, Watch, Win};
use crate::overlay;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{Cx, settings, ui};
use eframe::egui::{self, DragValue, RichText, Sense, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LAST: &str = "autoclicker-last.rec";
const BEFORE: &str = "autoclicker-previous.rec";
const BUTTONS: [(Button, &str); 4] = [(Button::Left, "autoclicker.btnLeft"), (Button::Right, "autoclicker.btnRight"), (Button::Middle, "autoclicker.btnMiddle"), (Button::Double, "autoclicker.btnDouble")];

/// The same shape as the Electron edition's file, so it can be read once.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Config {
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
impl Default for Macro {
    fn default() -> Self {
        Self { speed: 1.0, loops: 1, continuous: false, record_hotkey: "Ctrl+Shift+F7".into(), play_hotkey: "Ctrl+Shift+F8".into() }
    }
}
impl Default for PointOptions {
    fn default() -> Self {
        Self { human_arc: true }
    }
}
impl Default for Config {
    fn default() -> Self {
        Self { hotkey: "Ctrl+Shift+F6".into(), hotkey_chosen: true, defaults: Clicks::default(), rec: Macro::default(), waypoints: vec![], waypoint_options: PointOptions::default() }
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
    /// Turn on and off, record, play.
    fn hotkeys(&self) -> [Option<Hotkey>; 3] {
        [&self.hotkey, &self.rec.record_hotkey, &self.rec.play_hotkey].map(|s| Hotkey::parse(s))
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
    if from == electron && c.hotkey == "F6" && !c.hotkey_chosen {
        c.hotkey = Config::default().hotkey; // the default of old versions, which got in the way of games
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
    /// One writer of the two macros at a time.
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
    points: AtomicBool,
}
impl Shared {
    fn toggle(self: &Arc<Self>, what: usize) {
        let was = self.engine.mode().map(|m| m.0);
        let c = lock(&self.cfg).clone();
        match what {
            0 if was == Some(Mode::Click) => self.engine.stop(),
            1 if was == Some(Mode::Record) => self.keep_recording(),
            2 if was == Some(Mode::Play) => self.engine.stop(),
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
                            self.points.store(false, Relaxed);
                            self.engine.play(ev.to_vec(), c.rate());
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
}

enum Done {
    Nothing,
    Points(overlay::Points),
    Opened(Vec<Ev>, Option<Rate>),
    Saved(PathBuf),
}

/// The 3-second test: when it began, first and last click seen, how many.
struct Test(Instant, Option<(Instant, Instant)>, u32);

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
}
impl Default for Page {
    fn default() -> Self {
        Self::with(settings::data_dir(), settings::electron_dir(), Arc::new(Win))
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        self.save();
        if self.s.engine.mode().is_some_and(|m| m.0 == Mode::Record) {
            self.s.keep_recording();
            self.s.store(); // now: the thread that writes would end with the app
        }
        self.s.engine.stop(); // no key may stay held after the app closes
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
        let s = Shared { dir, engine: Engine::new(io), cfg: Mutex::default(), rec: Mutex::default(), before: Mutex::default(), disk: Mutex::default(), unread: Mutex::default(), capture: Mutex::default(), learned: Mutex::default(), failed: Mutex::default(), ready: AtomicBool::new(false), live: AtomicBool::new(false), points: AtomicBool::new(false) };
        Self { s: Arc::new(s), electron, booted: false, tab: Tab::Click, job: ui::Job::default(), notice: None, dirty: None, test: None, clear: false }
    }

    /// Reads the settings and then watches the hotkeys, on a thread of its own.
    fn boot(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.booted, true) {
            return;
        }
        let (weak, electron, ctx) = (Arc::downgrade(&self.s), self.electron.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(s) = weak.upgrade() {
                match read(&s.dir, &electron) {
                    Ok((c, ev, before)) => {
                        *lock(&s.cfg) = c;
                        *lock(&s.rec) = Arc::new(ev);
                        *lock(&s.before) = Arc::new(before);
                    }
                    Err(e) => *lock(&s.unread) = Some(e.to_string()),
                }
                s.ready.store(true, Relaxed);
                ctx.request_repaint();
            }
            let mut watch = Watch::default();
            while let Some(s) = weak.upgrade() {
                let mut cap = lock(&s.capture);
                let learning = cap.is_some();
                if let Some((i, k)) = cap.as_mut().and_then(|(i, c)| Some((*i, c.next(&*s.engine.io)?))) {
                    *lock(&s.learned) = Some((i, k));
                    *cap = None;
                    watch = Watch([true; 3]); // still held: it must not fire now
                    ctx.request_repaint();
                }
                drop(cap);
                let keys = lock(&s.cfg).hotkeys();
                let on = s.live.load(Relaxed) && keys.iter().any(Option::is_some);
                if on && !learning {
                    if let Some(i) = watch.pressed(&keys, &*s.engine.io) {
                        s.toggle(i);
                        ctx.request_repaint();
                    }
                }
                drop(s);
                // 15 ms: a quick tap is still seen
                std::thread::sleep(Duration::from_millis(if on || learning { 15 } else { 100 }));
            }
        });
    }

    fn save(&mut self) {
        if self.dirty.take().is_some() && lock(&self.s.unread).is_none() {
            let c = lock(&self.s.cfg).clone();
            if let Err(e) = serde_json::to_vec_pretty(&c).map_err(Into::into).and_then(|b| settings::write_atomic(&self.s.dir.join("autoclicker.json"), &b)) {
                self.notice = Some((false, e.to_string()));
            }
        }
    }

    fn hotkey(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, which: usize) {
        let label = [t.t("autoclicker.hotkey.title"), t.tx("Atalho para gravar", "Hotkey to record"), t.tx("Atalho para reproduzir", "Hotkey to play")][which];
        let now = [&c.hotkey, &c.rec.record_hotkey, &c.rec.play_hotkey][which].clone();
        let learning = lock(&self.s.capture).as_ref().is_some_and(|x| x.0 == which);
        ui.horizontal(|ui| {
            ui.label(label);
            let text = if learning { t.t("autoclicker.hotkey.press") } else if now.is_empty() { t.t("autoclicker.hotkey.none") } else { &now };
            if ui::button(ui, text, !learning).on_hover_text(t.t("autoclicker.hotkey.help")).clicked() {
                *lock(&self.s.capture) = Some((which, Capture::default()));
            }
            if !now.is_empty() && !learning && dh_core::ui::small(ui, t.t("autoclicker.hotkey.clear")).clicked() {
                *[&mut c.hotkey, &mut c.rec.record_hotkey, &mut c.rec.play_hotkey][which] = String::new();
            }
        });
        if learning {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if Hotkey::parse(&now).is_some_and(Hotkey::bare) {
            ui::help(ui, t.t("autoclicker.hotkey.bare"));
        }
    }

    fn learn(&mut self, t: &I18n, c: &mut Config) {
        let Some((i, Some(k))) = lock(&self.s.learned).take() else { return };
        if k.stops() {
            self.notice = Some((false, t.tx("Pause e Scroll Lock já servem para parar tudo na hora. Escolha outra tecla.", "Pause and Scroll Lock already stop everything at once. Choose another key.").into()));
            return;
        }
        if c.hotkeys().iter().enumerate().any(|(j, h)| j != i && *h == Some(k)) {
            self.notice = Some((false, format!("{} {}", k.name(), t.tx("já está em uso em outro atalho desta tela.", "is already another hotkey of this page."))));
            return;
        }
        *[&mut c.hotkey, &mut c.rec.record_hotkey, &mut c.rec.play_hotkey][i] = k.name();
        self.notice = Some((true, t.t("autoclicker.hotkey.saved").replace("{k}", &k.name())));
    }

    fn click_tab(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let on = self.s.engine.mode().is_some_and(|m| m.0 == Mode::Click);
        let d = &c.defaults;
        let twice = if d.button == Button::Double { 2.0 } else { 1.0 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 28.0;
            ui::stat(ui, t.tx("Velocidade pedida", "Requested speed"), &format!("{} CPS", t.num(twice * 1000.0 / f64::from(d.interval_ms), 1)), P.strong);
            ui::stat(ui, t.t("autoclicker.intervalTitle"), &format!("{} ms", d.interval_ms), P.strong);
        });
        ui::card(ui, |ui| {
            let d = &mut c.defaults;
            ui.horizontal(|ui| {
                ui.label(t.t("autoclicker.mouseBtnLabel"));
                for (b, k) in BUTTONS {
                    dh_core::ui::choice(ui, &mut d.button, b, t.t(k));
                }
            });
            ui.horizontal(|ui| {
                let l = ui.label(t.t("autoclicker.intervalLabel"));
                ui.add(DragValue::new(&mut d.interval_ms).range(1..=10_000).suffix(" ms")).labelled_by(l.id);
                for ms in [10, 50, 100, 200] {
                    if dh_core::ui::small(ui, format!("{ms} ms")).clicked() {
                        d.interval_ms = ms;
                    }
                }
            });
            self.hotkey(ui, t, c, 0);
            if ui::primary(ui, t.t(if on { "autoclicker.stopBtn" } else { "autoclicker.startBtn" }), true).clicked() {
                self.start(ui.ctx(), c, 0);
            }
            ui::help(ui, t.tx("Com o ponteiro sobre a janela do DarkHub, os cliques esperam. Programas abertos como administrador só recebem os cliques se o DarkHub também estiver como administrador.", "While the pointer is over the DarkHub window, the clicks wait. Programs running as administrator only get the clicks if DarkHub also runs as administrator."));
        });
        self.test_area(ui, t, c);
    }

    /// What the button or the hotkey does, with the settings of this very frame.
    fn start(&mut self, ctx: &egui::Context, c: &Config, what: usize) {
        *lock(&self.s.cfg) = c.clone();
        self.notice = None;
        self.test = None;
        self.s.toggle(what);
        ctx.request_repaint();
    }

    fn test_area(&mut self, ui: &mut Ui, t: &I18n, c: &Config) {
        const LENGTH: Duration = Duration::from_secs(3);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::click());
        let title = t.tx("Teste: clique aqui e deixe o ponteiro parado por 3 segundos", "Test: click here and keep the pointer still for 3 seconds");
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
        ui.painter().rect(rect, 10.0, if r.hovered() { P.raised } else { P.card }, egui::Stroke::new(1.0, if r.has_focus() { P.corona } else { P.line }), egui::StrokeKind::Inside);
        let running = self.test.as_ref().is_some_and(|x| x.0.elapsed() < LENGTH + Duration::from_millis(500));
        if let Some(Test(_, span, n)) = self.test.as_mut().filter(|_| running) {
            // clicks that really arrived, not the ones sent
            let hits = ui.input(|i| i.events.iter().filter(|e| matches!(e, egui::Event::PointerButton { pressed: true, pos, .. } if rect.contains(*pos))).count() as u32);
            if hits > 0 {
                let now = Instant::now();
                *span = Some((span.map_or(now, |s| s.0), now));
                *n += hits;
            }
            ui.ctx().request_repaint();
        } else if r.clicked() && self.s.engine.mode().is_none() {
            self.test = Some(Test(Instant::now(), None, 0));
            self.s.engine.click(c.defaults.button, c.defaults.interval_ms, Some(LENGTH));
        }
        let text = match &self.test {
            Some(Test(_, Some((a, b)), n)) if *n > 1 && *b > *a => format!("{n} {}: {} CPS", t.tx("cliques recebidos", "clicks received"), t.num(f64::from(n - 1) / (*b - *a).as_secs_f64(), 1)),
            Some(_) if !running => t.tx("Nenhum clique chegou. O ponteiro saiu da área?", "No click arrived. Did the pointer leave the area?").into(),
            _ => title.into(),
        };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, theme::medium(13.0), P.soft);
    }

    fn rate(ui: &mut Ui, t: &I18n, m: &mut Macro) {
        ui.horizontal(|ui| {
            let l = ui.label(t.tx("Velocidade", "Speed"));
            ui.add(DragValue::new(&mut m.speed).range(0.1..=100.0).speed(0.05).max_decimals(2).suffix("x")).labelled_by(l.id);
            for s in [0.5, 1.0, 2.0, 8.0, 100.0] {
                if dh_core::ui::small(ui, format!("{s}x")).clicked() {
                    m.speed = s;
                }
            }
        });
        ui.horizontal(|ui| {
            dh_core::ui::check(ui, &mut m.continuous, t.tx("Repetir até parar", "Repeat until stopped"));
            let l = ui.label(t.tx("Vezes", "Times"));
            ui.add_enabled(!m.continuous, DragValue::new(&mut m.loops).range(1..=99_999)).labelled_by(l.id);
        });
    }

    fn points_tab(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let playing = self.s.engine.mode().is_some_and(|m| m.0 == Mode::Play);
        let idle = !self.job.running();
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                if ui::button(ui, t.tx("Marcar na tela", "Pick on screen"), idle && c.waypoints.len() < MAX_POINTS).clicked() {
                    let (room, n) = (MAX_POINTS - c.waypoints.len(), c.waypoints.len());
                    let help = t.tx("Clique em cada ponto. Enter termina, Backspace desfaz, Esc cancela.", "Click each point. Enter finishes, Backspace undoes, Esc cancels.").to_string();
                    self.job.start(ui.ctx(), move || Ok(overlay::points(room, n, &help)?.map_or(Done::Nothing, Done::Points)));
                }
                if ui::button(ui, t.tx("Adicionar à mão", "Add by hand"), c.waypoints.len() < MAX_POINTS).clicked() {
                    c.waypoints.push(Point::default());
                }
                if ui::button(ui, t.tx("Limpar lista", "Clear list"), !c.waypoints.is_empty()).clicked() {
                    self.clear = true;
                }
            });
            if c.waypoints.is_empty() {
                ui::help(ui, t.tx("Marque os lugares da tela onde clicar. O DarkHub vai de um a outro, na ordem, quantas vezes você escolher abaixo.", "Pick the places on the screen to click. DarkHub goes from one to the next, in order, as many times as you choose below."));
            }
            let (mut swap, mut remove) = (None, None);
            let n = c.waypoints.len();
            egui::ScrollArea::both().id_salt("points").max_height(360.0).show(ui, |ui| {
                egui::Grid::new("points").num_columns(9).striped(true).show(ui, |ui| {
                    if n > 0 {
                        for h in ["", t.tx("Nome", "Name"), "X", "Y", t.tx("Botão", "Button"), t.tx("Ir (ms)", "Move (ms)"), t.tx("Segurar (ms)", "Hold (ms)"), t.tx("Esperar (ms)", "Wait (ms)"), ""] {
                            ui.label(RichText::new(h).size(12.0).color(P.muted));
                        }
                        ui.end_row();
                    }
                    for (i, p) in c.waypoints.iter_mut().enumerate() {
                        let name = |r: egui::Response, what: &str| crate::named(&r, &format!("{what} {}", i + 1));
                        dh_core::ui::check(ui, &mut p.enabled, format!("{}", i + 1));
                        name(ui.add(egui::TextEdit::singleline(&mut p.label).id_salt(i).char_limit(48).min_size(egui::vec2(130.0, 0.0))), t.tx("Nome", "Name"));
                        name(ui.add(DragValue::new(&mut p.x).range(-32768..=32767)), "X");
                        name(ui.add(DragValue::new(&mut p.y).range(-32768..=32767)), "Y");
                        let r = dh_core::ui::combo(("b", i)).width(110.0).selected_text(t.t(BUTTONS.iter().find(|b| b.0 == p.button).map_or("", |b| b.1))).show_ui(ui, |ui| {
                            for (b, k) in BUTTONS {
                                dh_core::ui::choice(ui, &mut p.button, b, t.t(k));
                            }
                        });
                        name(r.response, t.tx("Botão", "Button"));
                        name(ui.add(DragValue::new(&mut p.move_ms).range(0..=30_000)), t.tx("Ir (ms)", "Move (ms)"));
                        name(ui.add(DragValue::new(&mut p.hold_ms).range(12..=5_000)), t.tx("Segurar (ms)", "Hold (ms)"));
                        name(ui.add(DragValue::new(&mut p.wait_ms).range(10..=600_000)), t.tx("Esperar (ms)", "Wait (ms)"));
                        ui.horizontal(|ui| {
                            for (icon, name, ok, to) in [("ChevronUp", t.tx("Subir", "Move up"), i > 0, i.wrapping_sub(1)), ("ChevronDown", t.tx("Descer", "Move down"), i + 1 < n, i + 1)] {
                                let r = ui.add_enabled(ok, egui::Button::image(ui::icon_image(icon, 14.0, P.soft))).on_hover_text(name);
                                crate::named(&r, name);
                                if r.clicked() {
                                    swap = Some((i, to));
                                }
                            }
                            let r = ui.add(egui::Button::image(ui::icon_image("X", 14.0, P.soft))).on_hover_text(t.tx("Remover", "Remove"));
                            crate::named(&r, t.tx("Remover", "Remove"));
                            if r.clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            if let Some((a, b)) = swap {
                c.waypoints.swap(a, b);
            }
            if let Some(i) = remove {
                c.waypoints.remove(i);
            }
        });
        ui::card(ui, |ui| {
            Self::rate(ui, t, &mut c.rec);
            dh_core::ui::check(ui, &mut c.waypoint_options.human_arc, t.tx("Mover em curva, como a mão", "Move along a curve, like a hand"));
            let any = c.waypoints.iter().any(|p| p.enabled);
            if any {
                let ms: u64 = clicker::from_points(&c.waypoints, false).last().map_or(0, |e| u64::from(e.ms));
                ui::help(ui, &format!("{} {} s", t.tx("Uma volta leva", "One round takes"), t.num(ms as f64 / 1000.0 / c.rec.speed, 1)));
            }
            ui.horizontal(|ui| {
                if ui::primary(ui, if playing { t.tx("Parar", "Stop") } else { t.tx("Iniciar pontos", "Start points") }, playing || any).clicked() {
                    self.notice = None;
                    if playing {
                        self.s.engine.stop();
                    } else {
                        if self.s.engine.mode().is_some_and(|m| m.0 == Mode::Record) {
                            self.s.keep_recording();
                        }
                        self.s.points.store(true, Relaxed);
                        self.s.engine.play(clicker::from_points(&c.waypoints, c.waypoint_options.human_arc), c.rate());
                    }
                }
                self.export(ui, t, any && idle, "pontos", || clicker::from_points(&c.waypoints, c.waypoint_options.human_arc), c.rate());
            });
            Self::exe_help(ui, t, c);
            Self::kill_help(ui, t, c);
        });
    }

    fn kill_help(ui: &mut Ui, t: &I18n, c: &Config) {
        let all = t.tx("Pause ou Scroll Lock param na hora, de qualquer programa.", "Pause or Scroll Lock stop it at once, from any program.");
        let key = c.hotkeys()[2].map_or_else(
            || t.tx("Seu teclado não tem essas teclas? Defina um atalho para reproduzir no Gravador: ele também para.", "No such keys on your keyboard? Set a hotkey to play in the Recorder: it also stops.").to_string(),
            |k| format!("{} {}.", t.tx("O atalho de reproduzir também para:", "The hotkey to play also stops it:"), k.name()),
        );
        ui::help(ui, &format!("{all} {key}"));
    }
    fn exe_help(ui: &mut Ui, t: &I18n, c: &Config) {
        let plays = clicker::exe_speed(c.rec.speed);
        if (plays - c.rec.speed).abs() > 0.001 {
            let s = |n: f64| format!("{}x", convert_number(t, n));
            ui::help(ui, &t.tx("O .exe do TinyTask só aceita 0,5x e velocidades inteiras: {a} vira {b} nele.", "TinyTask's .exe only takes 0.5x and whole speeds: {a} becomes {b} in it.").replace("{a}", &s(c.rec.speed)).replace("{b}", &s(plays)));
        }
    }

    fn export(&mut self, ui: &mut Ui, t: &I18n, ok: bool, name: &'static str, ev: impl Fn() -> Vec<Ev>, r: Rate) {
        if ui::button(ui, t.tx("Salvar .rec", "Save .rec"), ok).clicked() {
            let ev = ev();
            self.job.start(ui.ctx(), move || {
                let Some(f) = rfd::FileDialog::new().add_filter("TinyTask", &["rec"]).set_file_name(format!("{name}.rec")).save_file() else { return Ok(Done::Nothing) };
                settings::write_atomic(&f, &clicker::encode(&ev)).map_err(|e| e.to_string())?;
                Ok(Done::Saved(f))
            });
        }
        let help = t.tx("Cria um programa que repete a macro sozinho. Precisa da sua cópia do TinyTask 1.77.", "Makes a program that plays the macro alone. Needs your copy of TinyTask 1.77.");
        if ui::button(ui, t.tx("Criar .exe...", "Make .exe..."), ok).on_hover_text(help).clicked() {
            let (ev, t) = (ev(), I18n::new(t.lang));
            self.job.start(ui.ctx(), move || {
                let Some(base) = rfd::FileDialog::new().set_title(t.tx("Escolha o seu TinyTask 1.77", "Choose your TinyTask 1.77")).add_filter("TinyTask", &["exe"]).pick_file() else { return Ok(Done::Nothing) };
                let out = clicker::compile(&read_limited(&base)?, &ev, r).map_err(|e| bad_rec(&t, e))?;
                let Some(f) = rfd::FileDialog::new().add_filter("exe", &["exe"]).set_file_name(format!("{name}.exe")).save_file() else { return Ok(Done::Nothing) };
                if f == base {
                    return Err(t.tx("Escolha outro nome: este é o próprio TinyTask.", "Choose another name: this is TinyTask itself.").into());
                }
                settings::write_atomic(&f, &out).map_err(|e| e.to_string())?;
                Ok(Done::Saved(f))
            });
        }
    }

    fn rec_tab(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let mode = self.s.engine.mode().map(|m| m.0);
        let ev = lock(&self.s.rec).clone();
        let idle = !self.job.running();
        ui::card(ui, |ui| {
            let keys = ev.iter().filter(|e| e.kind < 0x200).count();
            let moves = ev.iter().filter(|e| e.kind == 0x200).count();
            if ev.is_empty() {
                ui::help(ui, t.tx("Nenhuma macro. Grave uma, ou abra um arquivo .rec ou .exe do TinyTask.", "No macro. Record one, or open a TinyTask .rec or .exe file."));
            } else {
                ui::facts(ui, "macro", &[
                    (t.tx("Duração", "Length").into(), format!("{} s", t.num(f64::from(clicker::length_ms(&ev)) / 1000.0, 1))),
                    (t.tx("Teclas", "Keys").into(), t.num(keys as f64, 0)),
                    (t.tx("Botões do mouse", "Mouse buttons").into(), t.num((ev.len() - keys - moves) as f64, 0)),
                    (t.tx("Movimentos", "Moves").into(), t.num(moves as f64, 0)),
                ]);
            }
            self.hotkey(ui, t, c, 1);
            self.hotkey(ui, t, c, 2);
            ui.horizontal(|ui| {
                let rec = mode == Some(Mode::Record);
                if ui::button(ui, if rec { t.tx("Parar gravação", "Stop recording") } else { t.tx("Gravar", "Record") }, true).clicked() {
                    self.start(ui.ctx(), c, 1);
                }
                if ui::button(ui, t.tx("Abrir...", "Open..."), idle).clicked() {
                    let t = I18n::new(t.lang);
                    self.job.start(ui.ctx(), move || {
                        let Some(f) = rfd::FileDialog::new().add_filter("TinyTask", &["rec", "exe"]).pick_file() else { return Ok(Done::Nothing) };
                        clicker::decode(&read_limited(&f)?).map(|(e, r)| Done::Opened(e, r)).map_err(|e| bad_rec(&t, e))
                    });
                }
                self.export(ui, t, !ev.is_empty() && idle, "macro", || ev.to_vec(), c.rate());
                let kept = !lock(&self.s.before).is_empty();
                if kept && ui::button(ui, t.tx("Trazer a macro anterior", "Bring back the previous macro"), mode.is_none()).on_hover_text(t.tx("Troca a macro atual pela que ela substituiu.", "Swaps the current macro with the one it replaced.")).clicked() {
                    self.s.swap_macro();
                }
            });
            Self::exe_help(ui, t, c);
            ui::help(ui, t.tx("A gravação guarda tudo o que você digitar, inclusive senhas. O que acontece sobre a janela do DarkHub, a roda e os botões laterais do mouse ficam de fora.", "Recording keeps everything you type, passwords included. What happens over the DarkHub window, the mouse wheel and the side buttons are left out."));
        });
        ui::card(ui, |ui| {
            Self::rate(ui, t, &mut c.rec);
            let on = mode == Some(Mode::Play);
            if ui::primary(ui, if on { t.tx("Parar", "Stop") } else { t.tx("Reproduzir", "Play") }, on || !ev.is_empty()).clicked() {
                self.start(ui.ctx(), c, 2);
            }
            Self::kill_help(ui, t, c);
        });
    }

    fn receive(&mut self, t: &I18n, c: &mut Config, r: Result<Result<Done, String>, ()>) {
        match r {
            Ok(Ok(Done::Points(p))) => {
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
                self.s.set_macro(ev);
            }
            Ok(Ok(Done::Saved(f))) => self.notice = Some((true, format!("{} {}", t.tx("Salvo em", "Saved to"), f.display()))),
            Ok(Ok(Done::Nothing)) => {}
            Ok(Err(e)) => self.notice = Some((false, e)),
            Err(()) => self.notice = Some((false, t.tx("A operação parou no meio. Tente de novo.", "The operation stopped halfway. Try again.").into())),
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        self.s.live.store(true, Relaxed);
        self.boot(ctx);
    }
    fn hidden(&mut self, _: &mut Cx) {
        *lock(&self.s.capture) = None;
        self.save();
    }
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "points" => Tab::Points,
            "recorder" => Tab::Rec,
            _ => Tab::Click,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.boot(ui.ctx());
        ui::title(ui, t.t("autoclicker.title"), t.tx("Cliques repetidos, sequências de pontos e macros gravadas, com atalhos que funcionam dentro dos jogos.", "Repeated clicks, sequences of points and recorded macros, with hotkeys that work inside games."));
        if !self.s.ready.load(Relaxed) {
            dh_core::ui::spinner(ui);
            return;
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
        ui::tabs(ui, &mut self.tab, &[(Tab::Click, t.tx("Clicador", "Clicker")), (Tab::Points, t.tx("Pontos", "Points")), (Tab::Rec, t.tx("Gravador", "Recorder"))]);
        let n = self.s.engine.count.load(Relaxed);
        if let Some((m, d)) = self.s.engine.mode() {
            let what = match m {
                Mode::Click => format!("{}: {n} {}", t.t("autoclicker.statusActive"), t.tx("cliques", "clicks")),
                Mode::Record => format!("{}: {n} {}", t.tx("Gravando", "Recording"), t.tx("eventos", "events")),
                Mode::Play => format!("{}: {n} {}", t.tx("Reproduzindo", "Playing"), t.tx("voltas completas", "rounds done")),
            };
            ui::notice(ui, P.corona, &format!("{what}, {} s", d.as_secs()));
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if self.s.engine.killed.load(Relaxed) {
            ui::notice(ui, P.warn, t.tx("Parado pela tecla Pause ou Scroll Lock.", "Stopped by the Pause or Scroll Lock key."));
        }
        if let Some(e) = &*lock(&self.s.unread) {
            ui::notice(ui, P.bad, &format!("{} {e}", t.tx("As configurações e a macro guardadas não puderam ser lidas, por isso o que mudar aqui não será salvo. Reabra o DarkHub para tentar de novo.", "The saved settings and macro could not be read, so changes made here are not saved. Reopen DarkHub to try again.")));
        }
        if let Some((ok, s)) = &self.notice {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        match self.tab {
            Tab::Click => self.click_tab(ui, t, &mut c),
            Tab::Points => self.points_tab(ui, t, &mut c),
            Tab::Rec => self.rec_tab(ui, t, &mut c),
        }
        if self.clear {
            let text = format!("{} {}", c.waypoints.len(), t.tx("pontos saem da lista. Isto não pode ser desfeito.", "points leave the list. This cannot be undone."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "clear-points", t.tx("Limpar a lista?", "Clear the list?"), &text, t.tx("Limpar", "Clear")) {
                self.clear = false;
                if yes {
                    c.waypoints.clear();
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
        for i in 1..=10 {
            *io.at.lock().unwrap() = (i, i);
            std::thread::sleep(Duration::from_millis(15));
        }
        drop(page);
        let (now, before) = kept();
        assert!(now.len() > 2 && before == m(1));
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
            for _ in 0..200 {
                h.step();
                if h.query_by_label(what).is_some() {
                    return h.run_steps(2);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("waited too long for {what}");
        };
        wait(&mut h, "Start AutoClicker");
        h.get_by_label("Start AutoClicker").click();
        wait(&mut h, "Stop AutoClicker");
        std::thread::sleep(Duration::from_millis(120));
        h.get_by_label("Stop AutoClicker").click();
        wait(&mut h, "Start AutoClicker");
        assert!(io.sent.lock().unwrap().len() >= 2 && h.state().s.engine.mode().is_none());
        io.hold(&[0x11, 0x10, 0x75]);
        wait(&mut h, "Stop AutoClicker");
        io.hold(&[]);
        std::thread::sleep(Duration::from_millis(60));
        io.hold(&[0x11, 0x10, 0x75]);
        wait(&mut h, "Start AutoClicker");
        lock(&h.state().s.cfg).waypoints = vec![Point::default(); 3];
        h.get_by_label("Points").click();
        h.run_steps(3);
        h.get_all_by_label("Move down").next().unwrap().click();
        h.run_steps(2);
        h.get_by_label("Start points").click();
        h.run_steps(2);
        wait(&mut h, "Start points");
        h.get_by_label("Recorder").click();
        h.run_steps(3);
    }
}
