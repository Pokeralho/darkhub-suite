//! DarkPacer: FPS limit and even frame delivery. The shipped limiter does the work and decides which games it may enter
//! (never one with anti-cheat, never a protected process); this file only starts it, talks to it and shows what it says.
use crate::frames;
use crate::fsx::{self, Fail, Res, fail};
use crate::layer::{self, Mode};
use crate::library::{self, Game};
use crate::overlay;
use crate::say::{Say, fill, settle};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Background, Cx, chart, motion, nav, proc, settings};
use eframe::egui::{self, Color32, Rect, RichText, Role, Sense, Shape, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const FILES: [&str; 4] = ["DarkHub.FrameLimiter.exe", "DarkHub.PacerHook.x64.dll", "DarkHub.PacerHook.x86.dll", "DarkHub.PacerInject.x86.exe"];
const PRESETS: [u32; 8] = [60, 75, 120, 144, 165, 240, 360, 0];
/// And their icons.
const MODES: [(&str, &str); 2] = [("flatline", "Activity"), ("reflex", "Zap")];
/// Below this a game is not playable, and passing through 1, 2, 3 while typing 144 would freeze it.
const LEAST: u32 = 20;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
struct Config {
    /// 0: no limit.
    fps: u32,
    mode: String,
    /// Program of the only game to enter. Empty: any game of the library or of a store folder.
    game: String,
}
impl Default for Config {
    fn default() -> Self {
        Self { fps: 144, mode: MODES[0].0.into(), game: String::new() }
    }
}
impl Config {
    fn checked(mut self) -> Self {
        // "only measure" of earlier versions: the same as no limit
        self.fps = if self.fps == 0 || self.mode == "uncapped" { 0 } else { self.fps.clamp(LEAST, 1000) };
        if !MODES.iter().any(|m| m.0 == self.mode) {
            self.mode = MODES[0].0.into();
        }
        self
    }
    fn line(&self, library: &[Game]) -> String {
        let path = |p: &str| p.replace('\\', "/");
        let all = library.iter().map(|g| path(&g.exe_path)).collect::<Vec<_>>().join("|");
        serde_json::json!({ "targetFps": self.fps, "pacingMode": self.mode, "adapterLuid": "0", "game": path(&self.game), "library": all }).to_string()
    }
    /// What the limiter aims at, in milliseconds.
    fn target(&self) -> Option<f32> {
        (self.fps > 0).then(|| 1000.0 / self.fps as f32)
    }
}

/// Milliseconds a frame is held to right now, as bits; 0: no game is limited. And when the limiter said so.
static HELD: AtomicU32 = AtomicU32::new(0);
static HEARD: AtomicU64 = AtomicU64::new(0);
/// The limiter writes twelve lines a second. One that stopped answering says nothing about now.
const SILENT: Duration = Duration::from_secs(10);
/// The target line of the overlay's graph.
pub fn holding() -> Option<f32> {
    let old = frames::real() - HEARD.load(Relaxed) as f64 > SILENT.as_secs_f64() * 1000.0;
    Some(f32::from_bits(HELD.load(Relaxed))).filter(|v| *v > 0.0 && !old)
}

/// One line of the limiter.
#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default, rename_all = "camelCase")]
struct Metrics {
    has_live_telemetry: bool,
    current_fps: f32,
    avg_fps: f32,
    low1_percent: f32,
    low01_percent: Option<f32>,
    current_frametime_ms: f32,
    frametime_jitter_ms: f32,
    stutter_count: u32,
    active_game: String,
    inject_status: String,
    history: Vec<f32>,
}
impl Metrics {
    fn parse(line: &str) -> Option<Self> {
        serde_json::from_str::<serde_json::Value>(line).ok().filter(|v| v["isRunning"].is_boolean())?;
        serde_json::from_str(line).ok()
    }
    fn game(&self) -> Option<&str> {
        // how the limiter says "none"
        (!["", "Nenhum Jogo Detectado", "Sistema Global"].contains(&self.active_game.as_str())).then_some(&self.active_game)
    }
    /// Why the game in front is not limited, as (text key, code).
    fn refused(&self) -> Option<(&'static str, &str)> {
        let (kind, code) = self.inject_status.split_once(':')?;
        if kind == "ok" {
            return None;
        }
        Some((match code {
            "anticheat" => "framepacer.refused.anticheat",
            // DarkHub is an administrator: what still says no is protected
            "protected_process" | "access_denied" => "framepacer.refused.protected_process",
            _ => "framepacer.refused.other",
        }, code))
    }
}

#[derive(Default)]
struct State {
    on: bool,
    /// Which start the running thread belongs to.
    turn: u64,
    config: Config,
    metrics: Metrics,
    /// When the limiter wrote them.
    heard: Option<Instant>,
    library: Vec<Game>,
    /// Inside the game, and no frame came since.
    silent: Option<Instant>,
    error: Option<Fail>,
    input: Option<Sender<String>>,
    child: Option<Arc<Mutex<Child>>>,
}
/// The second: when the page was last drawn, in ms of `frames::real`.
#[derive(Default)]
struct Engine(Mutex<State>, AtomicU64);
impl Engine {
    fn get(&self) -> MutexGuard<'_, State> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.heard.is_some_and(|h| h.elapsed() > SILENT) {
            (s.metrics, s.heard, s.silent) = Default::default();
        }
        s
    }
    fn start(self: &Arc<Self>, ctx: &egui::Context) {
        let turn = {
            let mut s = self.get();
            if s.on {
                return;
            }
            s.on = true;
            s.turn += 1;
            s.error = None;
            s.metrics = Metrics::default();
            s.turn
        };
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let end = me.run(turn, &ctx);
            let mut s = me.get();
            if s.turn == turn {
                s.on = false;
                s.error = end.err();
                s.input = None;
                s.child = None;
            }
            drop(s);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }
    /// Until stopped. A limiter that dies comes back, but not forever.
    fn run(&self, turn: u64, ctx: &egui::Context) -> Res<()> {
        let mut falls: Vec<Instant> = vec![];
        let games = library::all().games;
        self.get().library = games;
        loop {
            let c = self.get().config.clone();
            let exe = fsx::shipped(&FILES)?;
            let mut child = proc::hidden(exe).args([&c.fps.to_string(), &c.mode, "--adapter-luid", "0", "--wait-config"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
                .map_err(|e| fail("Não foi possível iniciar o limitador:", "The limiter could not start:").with(e))?;
            let _group = proc::Group::new(&child);
            let (out, input) = (child.stdout.take().expect("piped"), child.stdin.take());
            let child = Arc::new(Mutex::new(child));
            {
                let mut s = self.get();
                s.input = input.map(writer);
                s.child = Some(child.clone());
                if s.turn != turn || !s.on {
                    drop(s);
                    stop(None, child);
                    return Ok(());
                }
                s.send(); // it waits for this before looking for a game
            }
            let mut next = Instant::now();
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let Some(m) = Metrics::parse(l.trim()) else { continue };
                let mut s = self.get();
                if s.turn != turn {
                    break;
                }
                s.silent = (m.game().is_some() && !m.has_live_telemetry && m.inject_status.starts_with("ok:")).then(|| s.silent.unwrap_or_else(Instant::now));
                HELD.store(s.config.target().filter(|_| m.has_live_telemetry && m.refused().is_none()).unwrap_or(0.0).to_bits(), Relaxed);
                HEARD.store(frames::real() as u64, Relaxed);
                let what = |m: &Metrics| (m.active_game.clone(), m.inject_status.clone(), m.has_live_telemetry);
                let new = what(&s.metrics) != what(&m);
                (s.metrics, s.heard) = (m, Some(Instant::now()));
                drop(s);
                // the numbers are only on its own page: over another one, or beside a game, they would paint for nobody
                let seen = frames::real() - (self.1.load(Relaxed) as f64) < 1000.0;
                if new || seen && Instant::now() >= next {
                    next = Instant::now() + Duration::from_millis(150);
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            }
            let code = ended(&child);
            {
                let mut s = self.get();
                if s.turn != turn || !s.on {
                    return Ok(());
                }
                HELD.store(0, Relaxed);
                s.metrics = Metrics::default();
            }
            falls.retain(|t| t.elapsed() < Duration::from_secs(60));
            falls.push(Instant::now());
            if falls.len() > 5 {
                return Err(fail("O limitador fechou várias vezes seguidas e foi parado. Código:", "The limiter closed several times in a row and was stopped. Code:").with(code.map_or("--".into(), |c| c.to_string())));
            }
            std::thread::sleep(Duration::from_secs(2));
            if self.get().turn != turn {
                return Ok(());
            }
        }
    }
    /// Asks it to give the game back its own pace, then makes sure it left.
    fn stop(&self) -> Option<std::thread::JoinHandle<()>> {
        let (input, child) = {
            let mut s = self.get();
            s.on = false;
            s.turn += 1;
            HELD.store(0, Relaxed);
            s.metrics = Metrics::default();
            (s.input.take(), s.child.take()?)
        };
        Some(std::thread::spawn(move || stop(input, child)))
    }
    fn set(&self, c: Config) {
        let mut s = self.get();
        s.config = c;
        s.send();
    }
}
impl State {
    fn send(&self) {
        if let Some(i) = &self.input {
            let _ = i.send(self.config.line(&self.library));
        }
    }
}
/// Writes to the limiter from a thread of its own: one that does not read never holds DarkHub's window.
fn writer(mut i: ChildStdin) -> Sender<String> {
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        for l in rx {
            // a closed pipe means the limiter died: the next one starts with the configuration of that moment
            if writeln!(i, "{l}").and_then(|()| i.flush()).is_err() {
                return;
            }
        }
    });
    tx
}
/// Waits for its end and returns its code. The program is let go of between two looks: `stop` needs it to end one that does not obey.
fn ended(child: &Mutex<Child>) -> Option<i32> {
    loop {
        let now = child.lock().unwrap_or_else(|e| e.into_inner()).try_wait();
        match now {
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            now => return now.ok().flatten()?.code(),
        }
    }
}
fn stop(input: Option<Sender<String>>, child: Arc<Mutex<Child>>) {
    if let Some(i) = input {
        let _ = i.send("STOP".into());
        for _ in 0..10 {
            // busy: the reading thread is looking at it too
            if child.try_lock().is_ok_and(|mut c| matches!(c.try_wait(), Ok(Some(_)))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
    let _ = c.kill();
    let _ = c.wait();
}

#[derive(Default)]
pub struct Page {
    engine: Arc<Engine>,
    config: Option<Config>,
    /// What the limiter was told last, and a limit that is only for the game that is open: that one is never written.
    sent: Option<Config>,
    hold: Option<u32>,
    /// Only one game is chosen, and it may be another: while the limit of that game is there, all of them count.
    all: bool,
    games: Vec<Game>,
    list: Job<Vec<Game>>,
    /// The game whose page sent the user here, until the library is read.
    want: Option<String>,
    /// When the page was last drawn.
    seen: f64,
    layer: Option<Mode>,
    look: Job<Mode>,
    change: Job<Res<bool>>,
    wanted: Mode,
    /// The layer was turned off, but its file is still held by a game.
    left: bool,
    nvidia_anyway: bool,
    say: Say,
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        self.load();
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        // half a second at most: the game must not stay limited after DarkHub closes
        let j = self.engine.stop()?;
        Some(Box::new(move || drop(j.join())))
    }
    fn open_tab(&mut self, id: &str) {
        // a limit for the open game only: it is not written, and what the person chose comes back
        if let Some(f) = id.strip_prefix("hold:") {
            self.load();
            let own = saved();
            let c = match f.parse() {
                Ok(fps) => Config { fps, game: String::new(), ..own.clone() }.checked(),
                Err(_) => own.clone(),
            };
            (self.hold, self.all) = ((c.fps != own.fps).then_some(c.fps), c.game != own.game);
            return self.tell(c);
        }
        self.want = id.strip_prefix("game:").filter(|g| !g.is_empty()).map(String::from);
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = self.engine.get();
        s.on.then(|| (if s.config.fps == 0 { t.tx("Ligado", "On").into() } else { format!("{} FPS", s.config.fps) }, P.ok))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let s = self.engine.get();
        let line = if s.on { state(t, &s) } else { t.tx("Limita o FPS dos jogos da biblioteca e das lojas.", "Limits the FPS of the games of the library and of the stores.").into() };
        Some(Background { on: s.on, line })
    }
    fn set_background(&mut self, on: bool, ctx: &egui::Context) {
        if on {
            self.engine.start(ctx);
        } else {
            self.engine.stop();
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.load();
        self.engine.1.store(frames::real() as u64, Relaxed);
        let (on, m, error, silent, line) = {
            let s = self.engine.get();
            (s.on, s.metrics.clone(), s.error.clone(), s.silent.is_some_and(|i| i.elapsed() > Duration::from_secs(10)), state(t, &s))
        };
        ui::page(ui, nav::name(t, "darkpacer"), &line, |ui| {
            if on {
                if ui::act(ui, "Power", t.tx("Desligar", "Turn off"), true).clicked() {
                    self.engine.stop();
                }
            } else if ui::go(ui, "Power", t.t("framepacer.activate"), true).clicked() {
                self.engine.start(ui.ctx());
            }
        });
        if let Some(e) = &error {
            ui::notice(ui, P.bad, &e.text(t));
        }
        if let Some((k, code)) = m.refused().filter(|_| on) {
            ui::notice(ui, P.warn, &fill(t.t(k), &[("code", code)]));
        }
        if silent && on {
            ui::notice(ui, P.warn, t.tx("O jogo está aberto, mas nenhum quadro chegou em 10 segundos, então o FPS não está limitado. Se ele não está minimizado, provavelmente usa Vulkan ou DirectX 9, que o DarkPacer não limita: use o limite do próprio jogo ou do driver.", "The game is open, but no frame arrived in 10 seconds, so FPS is not limited. If it is not minimized, it probably uses Vulkan or DirectX 9, which DarkPacer does not limit: use the cap in the game or the driver."));
        }
        if self.hold.is_some() {
            let own = saved().fps;
            let own = if own == 0 { t.tx("sem limite", "no limit").to_string() } else { format!("{own} FPS") };
            ui::notice(ui, P.soft, &fill(t.tx("Este limite é só do jogo aberto pela área de trabalho. Quando ele fechar, volta o seu: {n}.", "This limit is only for the game opened from the desktop. When it closes, yours comes back: {n}."), &[("n", &own)]));
        }
        let mut c = self.config.clone().unwrap_or_default();
        limit(ui, t, &mut c);
        modes(ui, t, &mut c, &m);
        pace(ui, t, on, &m, &c);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            self.which(ui, t, &mut c);
            let e = &overlay::ENGINE;
            let mut over = e.on();
            let name = t.tx("Mostrar no jogo", "Show in the game");
            ui::setting(ui, "Overlay", name, t.tx("O overlay marca de vermelho os quadros que passam do limite.", "The overlay marks in red the frames that miss the limit."), |ui| {
                if ui.add_enabled_ui(e.config().is_some(), |ui| ui::switch(ui, &mut over, name)).inner.clicked() {
                    e.change(|c| c.settings.on = over);
                }
            });
            e.need(ui.ctx());
        });
        if self.config.as_ref() != Some(&c) {
            self.config = Some(c);
        }
        // sent and written when the slider is let go, not on every step: the game would follow all of them
        if self.config != self.sent && !ui.input(|i| i.pointer.any_down()) {
            let c = self.config.take().expect("set above").checked();
            self.hold = self.hold.filter(|f| *f == c.fps);
            self.all &= c.game.is_empty();
            let own = own(&c, self.hold, self.all, &saved());
            if own != saved() {
                keep(&own);
            }
            self.tell(c);
        }
        self.vulkan(ui, cx);
        self.say.show(ui);
    }
}
/// What it is doing, in words.
fn state(t: &I18n, s: &State) -> String {
    let named = |exe| s.library.iter().find(|g| file(&g.exe_path) == file(exe)).map_or(exe, |g| g.name.as_str());
    match (s.on, s.metrics.game().map(named), s.config.fps) {
        (false, ..) => t.tx("Desligado. Trava o FPS num valor que o jogo aguenta, e os quadros saem no mesmo ritmo.", "Off. It holds the FPS at a value the game can keep, and the frames come out at an even pace.").into(),
        (true, Some(g), _) if s.metrics.refused().is_some() => fill(t.tx("{g} está aberto, sem limite.", "{g} is open, with no limit."), &[("g", g)]),
        (true, Some(g), 0) => fill(t.tx("Medindo {g}, sem limite.", "Measuring {g}, no limit."), &[("g", g)]),
        (true, Some(g), n) if s.metrics.has_live_telemetry => fill(t.tx("Segurando {g} em {n} FPS.", "Holding {g} at {n} FPS."), &[("g", g), ("n", &n.to_string())]),
        (true, Some(g), _) => fill(t.tx("{g} está aberto. Esperando os quadros dele.", "{g} is open. Waiting for its frames."), &[("g", g)]),
        (true, None, _) => t.tx("Ligado. Entra em ação quando um jogo abrir.", "On. It starts working when a game opens.").into(),
    }
}

/// What of this configuration is the person's own: the rest changed while a limit of one game was in its place.
fn own(c: &Config, hold: Option<u32>, all: bool, before: &Config) -> Config {
    Config { fps: if hold.is_some() { before.fps } else { c.fps }, game: if all { &before.game } else { &c.game }.clone(), ..c.clone() }
}
/// Last configuration written, so a frame never touches the disk to compare.
static SAVED: Mutex<Option<Config>> = Mutex::new(None);
fn saved() -> Config {
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| settings::load::<Config>("pacer").checked()).clone()
}
fn keep(c: &Config) {
    *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
    settings::save_later("pacer", c);
}
fn ms(t: &I18n, v: f32) -> String {
    format!("{} ms", t.num(v as f64, 2))
}

impl Page {
    fn load(&mut self) {
        if self.config.is_none() {
            let c = saved();
            self.engine.get().config = c.clone();
            (self.config, self.sent) = (Some(c.clone()), Some(c));
        }
    }
    fn tell(&mut self, c: Config) {
        (self.config, self.sent) = (Some(c.clone()), Some(c.clone()));
        self.engine.set(c);
    }
    fn which(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        // read again each time the page is opened: a game may have been added meanwhile
        let now = ui.input(|i| i.time);
        if now - std::mem::replace(&mut self.seen, now) > 1.0 && !self.list.running() || self.want.is_some() && self.games.is_empty() && !self.list.running() {
            self.list.start(ui.ctx(), || library::all().games);
        }
        if let Some(Ok(l)) = self.list.poll() {
            let mut s = self.engine.get();
            if s.library != l {
                s.library = l.clone();
                s.send(); // the limiter that is running only knows what it was told
            }
            drop(s);
            self.games = l;
            if let Some(g) = self.want.take().and_then(|w| wanted(&self.games, &w)) {
                c.game = g;
            }
        }
        let name = t.tx("Jogo", "Game");
        ui::setting(ui, "Gamepad2", name, t.tx("Falta algum? Adicione-o à Biblioteca.", "Is one missing? Add it to the Library."), |ui| {
            let auto = t.tx("Todos da biblioteca e das lojas", "All of the library and stores");
            let text = if c.game.is_empty() { auto } else { self.games.iter().find(|g| g.exe_path == c.game).map_or(c.game.as_str(), |g| &g.name) }.to_string();
            let r = ui::combo("pacer-game").width(270.0).truncate().selected_text(&text).show_ui(ui, |ui| {
                ui::choice(ui, &mut c.game, String::new(), auto);
                for g in &self.games {
                    ui::choice(ui, &mut c.game, g.exe_path.clone(), &g.name);
                }
            }).response;
            r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{name}: {text}")));
        });
    }
    fn vulkan(&mut self, ui: &mut Ui, cx: &Cx) {
        let t = cx.t;
        if self.layer.is_none() && !self.look.running() {
            self.look.start(ui.ctx(), layer::mode);
        }
        if let Some(m) = self.look.poll() {
            self.layer = Some(m.unwrap_or_default());
            self.wanted = self.layer.unwrap_or_default();
        }
        if let Some(r) = self.change.poll() {
            match settle(r) {
                Ok(true) => {
                    self.left = true;
                    self.say.warn(t.t("lowlatency.offFilesLeft"));
                }
                Ok(false) => self.say.ok(t.t(if self.wanted == Mode::Off { "lowlatency.offDone" } else { "lowlatency.onDone" })),
                Err(e) => self.say.bad(t, &e),
            }
            self.layer = None;
        }
        ui::fold(format!("{} ({})", t.t("lowlatency.title"), t.t("lowlatency.badge"))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui::help(ui, t.tx("Resposta mais rápida em jogos Vulkan, com placas AMD e Intel.", "Faster response in Vulkan games, with AMD and Intel cards."));
                ui::tip(ui, &["lowlatency.desc", "lowlatency.noteVulkanOnly", "lowlatency.noteRestart", "lowlatency.noteCredits"].map(|k| t.t(k)).join("\n\n"));
            });
            let gpus = cx.sensors.snapshot().gpus;
            ui.label(format!("{} {}", t.t("lowlatency.gpu"), if gpus.is_empty() { t.t("lowlatency.gpuUnknown").into() } else { gpus.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(", ") }));
            // the driver of these cards already has Reflex
            let nvidia = !gpus.is_empty() && gpus.iter().all(|g| ["nvidia", "geforce", "quadro", "rtx"].iter().any(|n| g.name.to_lowercase().contains(n)));
            if nvidia {
                ui::notice(ui, P.warn, t.t("lowlatency.nvidiaNote"));
                ui::check(ui, &mut self.nvidia_anyway, t.t("lowlatency.nvidiaAllow"));
            }
            for (m, k) in [(Mode::Off, "off"), (Mode::AntiLag, "antilag"), (Mode::Reflex, "reflex")] {
                ui.add_enabled_ui(m == Mode::Off || !nvidia || self.nvidia_anyway, |ui| ui::radio(ui, &mut self.wanted, m, t.t(&format!("lowlatency.mode.{k}"))));
                ui.indent(k, |ui| ui::help(ui, t.t(&format!("lowlatency.mode.{k}Desc"))));
            }
            let ready = self.layer.is_some_and(|m| m != self.wanted || (self.left && m == Mode::Off)) && !self.change.running();
            if ui::button(ui, t.tx("Aplicar", "Apply"), ready).clicked() {
                self.say.clear();
                let m = self.wanted;
                self.left = false;
                self.change.start(ui.ctx(), move || layer::apply(m));
            }
            ui::help(ui, t.t("lowlatency.noteAntiCheat"));
        });
    }
}

/// The game that a link named: by its program, with or without the folder.
fn wanted(all: &[Game], w: &str) -> Option<String> {
    all.iter().find(|g| fsx::key(&g.exe_path) == fsx::key(w)).or_else(|| all.iter().find(|g| file(&g.exe_path) == file(w))).map(|g| g.exe_path.clone())
}
fn file(path: &str) -> String {
    fsx::key(path).rsplit('\\').next().unwrap_or("").to_string()
}

/// The limit: the number on an eclipse, and what changes it beside it.
fn limit(ui: &mut Ui, t: &I18n, c: &mut Config) {
    const TALL: f32 = 206.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
    ui.painter().add(ui::plate(r, P.card, P.line));
    let tint = ui::here(ui.ctx()).tint;
    let (mid, out) = (pos2(r.left() + 118.0, r.center().y), 78.0);
    let share = motion::to(ui.ctx(), ui.scope_id().with("limit"), if c.fps == 0 { 1.0 } else { (c.fps as f32 / 360.0).min(1.0) }, motion::SLOW);
    ui::glow(ui, r.shrink(1.0), mid, 190.0, tint, 0.10);
    let p = ui.painter();
    ui::engraving(p, mid, out + 6.0, out + 21.0, 120, tint.gamma_multiply(0.55), |at| {
        // the needles are lit up to the limit, like the scale of an instrument
        let a = (at - mid).angle() + std::f32::consts::FRAC_PI_2;
        if a.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU <= share { 1.0 } else { 0.16 }
    });
    p.circle_filled(mid, out, P.bg);
    ui::crescent(p, mid, out, 5.0, -2.2, P.corona);
    let (n, unit) = if c.fps == 0 { (t.tx("Livre", "Free").to_string(), t.tx("sem limite", "no limit").to_string()) } else { (c.fps.to_string(), "FPS".into()) };
    let g = ui::text_in(ui, &n, theme::display(if c.fps == 0 { 34.0 } else { 46.0 }), P.strong, out * 2.0, 1);
    let u = ui::text_in(ui, &unit, theme::medium(12.5), P.soft, out * 2.0, 1);
    let top = mid.y - (g.size().y + u.size().y - 4.0) / 2.0;
    let under = top + g.size().y - 4.0;
    ui.painter().galley(pos2(mid.x - g.size().x / 2.0, top), g, P.strong);
    ui.painter().galley(pos2(mid.x - u.size().x / 2.0, under), u, P.soft);
    let side = Rect::from_min_max(pos2(mid.x + out + 52.0, r.top() + 22.0), r.max - vec2(24.0, 12.0));
    // a child of its own: the page goes on under the card, not under what is in it
    let mut child = ui.new_child(UiBuilder::new().max_rect(side));
    {
        let ui = &mut child;
        ui.spacing_mut().item_spacing.y = 9.0;
        ui.horizontal(|ui| {
            ui::section(ui, t.t("framepacer.fpsTargetTitle"));
            ui::tip(ui, t.t("framepacer.fpsTargetDesc"));
        });
        ui::help(ui, &c.target().map_or_else(|| t.tx("O DarkPacer só mede.", "DarkPacer only measures.").into(), |v| fill(t.tx("Um quadro a cada {n}", "One frame every {n}"), &[("n", &ms(t, v))])));
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 58.0).max(80.0);
            let s = ui.add(egui::Slider::new(&mut c.fps, 0..=360).update_while_editing(false).clamping(egui::SliderClamping::Never)).on_hover_text(t.tx("0 deixa sem limite; o menor limite é 20. Digite o número para passar de 360.", "0 means no limit; the lowest limit is 20. Type the number to go over 360."));
            s.widget_info(|| WidgetInfo::labeled(Role::Slider, true, t.t("framepacer.fpsTargetTitle")));
        });
        c.fps = c.fps.min(1000);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for p in PRESETS {
                ui::choice(ui, &mut c.fps, p, if p == 0 { t.tx("Sem limite", "No limit").into() } else { p.to_string() });
            }
        });
        // beside what turns it on: who plays online has to know it before
        ui.horizontal_top(|ui| {
            ui::icon(ui, "AlertTriangle", 14.0, P.soft);
            ui.vertical(|ui| ui::help(ui, t.tx("Entra no jogo para segurar o FPS. Recusa os que têm anti-cheat conhecido; mesmo assim, não use em jogos online competitivos.", "It enters the game to hold the FPS. It refuses the ones with a known anti-cheat; even so, do not use it in competitive online games.")));
        });
    }
}
/// What matters more: two cards.
fn modes(ui: &mut Ui, t: &I18n, c: &mut Config, m: &Metrics) {
    let tint = ui::here(ui.ctx()).tint;
    ui::grid(ui, 380.0, MODES.len(), |ui, i| {
        let (k, icon) = MODES[i];
        let (on, name) = (c.mode == k, t.t(&format!("framepacer.mode.{k}.title")).to_string());
        let wide = ui.available_width();
        let about = match k {
            "flatline" => t.tx("O movimento mais regular", "The steadiest motion"),
            _ if c.fps == 0 => t.tx("Só tem efeito com um limite de FPS", "Only has an effect with an FPS limit"),
            _ => t.tx("O mouse e o teclado respondem antes", "The mouse and the keyboard answer sooner"),
        };
        let (a, b) = (ui::text_in(ui, &name, theme::semibold(14.0), P.strong, wide - 96.0, 1), ui::text_in(ui, about, egui::FontId::proportional(12.0), P.muted, wide - 96.0, 1));
        let (r, resp) = ui.allocate_exact_size(vec2(wide, 128.0), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, &name));
        let hot = ui::surface(ui, r, &resp, if on { P.corona } else { tint }, on);
        let line = r.top() + 38.0;
        ui::glyph_at(ui, icon, tint, Rect::from_center_size(pos2(r.left() + 38.0, line), Vec2::splat(42.0)), hot);
        let left = r.left() + 74.0;
        let top = line - (a.size().y + 3.0 + b.size().y) / 2.0;
        let y = top + a.size().y + 3.0;
        ui.painter().galley(pos2(left, top), a, P.strong);
        ui.painter().galley(pos2(left, y), b, P.muted);
        order(ui, Rect::from_min_max(pos2(r.left() + 20.0, r.bottom() - 48.0), pos2(r.right() - 46.0, r.bottom() - 14.0)), k == "flatline");
        let v = motion::on(ui.ctx(), resp.id.with("on"), on, motion::BASE);
        if v > 0.0 {
            let at = pos2(r.right() - 22.0, r.bottom() - 22.0);
            ui.painter().circle_filled(at, 9.0 * v, P.corona);
            ui::icon_at(ui, "Check", at, 11.0 * v, P.ink);
        }
        let drawing = t.tx("No desenho, cada traço vai do seu comando até o quadro aparecer na tela.", "In the drawing, each stroke goes from your input to the frame on the screen.");
        if resp.on_hover_text(format!("{}\n\n{drawing}", t.t(&format!("framepacer.mode.{k}.desc")))).clicked() {
            c.mode = k.into();
        }
    });
    if c.mode == "reflex" && m.inject_status == "ok:x86" {
        ui::notice(ui, P.warn, t.t("framepacer.mode.reflex32"));
    }
}
/// What a mode does: frames on the screen (dots) and how long before each one the mouse was read (its stroke). The ticks
/// are the exact times: held frames land on them, the others come a little before or after, but soon after the mouse.
fn order(ui: &Ui, r: Rect, even: bool) {
    const FRAMES: usize = 7;
    let (p, step) = (ui.painter(), r.width() / FRAMES as f32);
    let y = r.top() + r.height() * 0.4;
    p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, P.line));
    for i in 0..FRAMES {
        let x = r.left() + step * (i as f32 + 0.86);
        p.vline(x, r.bottom() - 6.0..=r.bottom(), Stroke::new(1.0, P.line_strong));
        let (late, long) = if even { (0.0, 0.72) } else { ([0.04, -0.07, 0.06, -0.03, 0.08, -0.06, 0.02][i], 0.28) };
        let at = pos2(x + step * late, y);
        p.hline(at.x - step * long..=at.x, y, Stroke::new(2.0, P.corona.gamma_multiply(0.45)));
        p.circle_filled(at, 3.5, P.corona);
    }
}
/// How even the frames of the game come out. While it is off, what it does, as a picture.
fn pace(ui: &mut Ui, t: &I18n, on: bool, m: &Metrics, c: &Config) {
    // nothing will come from a game that it does not enter
    if on && m.refused().is_some() {
        return;
    }
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            if !on {
                ui::at_right(ui, |ui| ui.label(RichText::new(t.tx("Exemplo", "Sample")).font(theme::medium(11.5)).color(P.muted)));
            }
            ui::section(ui, t.tx("Ritmo dos quadros", "Frame pace"));
            ui::tip(ui, t.t("framepacer.pacingHelp"));
        });
        if !on {
            // the same time each time it is drawn, in ms
            let target = c.target().unwrap_or(16.0);
            let luck = |i: u32| ((i as f32 * 12.9898).sin() * 43758.547).rem_euclid(1.0);
            let loose: Vec<f32> = (0..90).map(|i| target * (0.62 + luck(i) * 0.5 + if i % 23 == 11 { 0.9 } else { 0.0 })).collect();
            let held: Vec<f32> = (0..90).map(|i| target * (0.99 + luck(i) * 0.02)).collect();
            ui.spacing_mut().item_spacing.x = 26.0;
            ui.columns(2, |cols| {
                for (ui, (name, v)) in cols.iter_mut().zip([(t.tx("Sem o DarkPacer", "Without DarkPacer"), loose), (t.tx("Com o DarkPacer", "With DarkPacer"), held)]) {
                    ui.label(RichText::new(name).size(12.5).color(P.soft));
                    scope(ui, 74.0, &v, Some(target), name);
                }
            });
            return;
        }
        let live = m.has_live_telemetry;
        if live {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 30.0;
                ui::stat(ui, "FPS", &t.num(m.current_fps as f64, 0), P.strong);
                ui::stat(ui, t.tx("Média", "Average"), &t.num(m.avg_fps as f64, 0), P.strong);
                ui::stat(ui, "1% low", &t.num(m.low1_percent as f64, 0), P.strong);
                ui::stat(ui, "0.1% low", &m.low01_percent.map_or("--".into(), |x| t.num(x as f64, 0)), P.strong);
                ui::stat(ui, t.t("ovl.m.frametime"), &ms(t, m.current_frametime_ms), P.strong);
                ui::stat(ui, t.tx("Variação", "Jitter"), &ms(t, m.frametime_jitter_ms), P.strong);
                ui::stat(ui, t.tx("Engasgos", "Stutters"), &m.stutter_count.to_string(), if m.stutter_count > 0 { P.warn } else { P.strong });
            });
        }
        let label = format!("{}: {}", t.t("framepacer.oscilloscope"), if live { ms(t, m.current_frametime_ms) } else { "--".into() });
        scope(ui, if live { 130.0 } else { 64.0 }, if live { &m.history } else { &[] }, c.target(), &label);
        if !live {
            ui::help(ui, t.t("framepacer.waitingTelemetry"));
        }
    });
}
/// Frame times: a flat line is an even pace. The dashed line is the target, and red is what the player feels.
fn scope(ui: &mut Ui, tall: f32, v: &[f32], target: Option<f32>, label: &str) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, label));
    let top = target.map_or(33.3, |t| t * 2.2);
    let y = |ms: f32| r.bottom() - (ms / top).clamp(0.0, 1.0) * r.height();
    let p = ui.painter();
    p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, P.line));
    if let Some(t) = target {
        p.extend(Shape::dashed_line(&[pos2(r.left(), y(t)), pos2(r.right(), y(t))], Stroke::new(1.0, P.corona.gamma_multiply(0.5)), 4.0, 4.0));
    }
    chart::spark(ui, r, v, top, P.corona);
    let step = r.width() / v.len().saturating_sub(1).max(1) as f32;
    for (i, ms) in v.iter().enumerate().filter(|(_, ms)| target.is_some_and(|t| **ms > t * 1.35)) {
        let at = pos2(r.left() + step * i as f32, y(*ms));
        p.vline(at.x, at.y..=r.bottom(), Stroke::new(1.0, P.bad.gamma_multiply(0.5)));
        p.circle_filled(at, 2.5, P.bad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LINE: &str = r#"{"isRunning":true,"hasLiveTelemetry":true,"targetFps":144,"pacingMode":"flatline","targetFrametimeMs":6.94,"currentFps":143.9,"avgFps":143,"low1Percent":130,"low01Percent":null,"currentFrametimeMs":6.95,"frametimeJitterMs":0.1,"stutterCount":2,"sampleCount":10,"activeGame":"game.exe","driverMethod":"x","injectStatus":"refused:anticheat","history":[6.9,7.0]}"#;
    #[test]
    fn limiter_lines() {
        let m = Metrics::parse(LINE).unwrap();
        assert!(m.has_live_telemetry && m.history.len() == 2 && m.low01_percent.is_none());
        assert_eq!((m.game(), m.refused()), (Some("game.exe"), Some(("framepacer.refused.anticheat", "anticheat"))));
        assert!(Metrics::parse("{}").is_none() && Metrics::parse("lixo").is_none());
        let none = Metrics { active_game: "Nenhum Jogo Detectado".into(), inject_status: "ok:x64".into(), ..Default::default() };
        assert!(none.game().is_none() && none.refused().is_none());
        assert_eq!(Metrics { inject_status: "failed:5".into(), ..Default::default() }.refused(), Some(("framepacer.refused.other", "5")));
    }
    #[test]
    fn configuration_is_checked() {
        let c: Config = serde_json::from_str(r#"{"fps":99999,"mode":"rm -rf"}"#).unwrap();
        let c = c.checked();
        assert_eq!((c.fps, c.mode.as_str(), c.target()), (1000, "flatline", Some(1.0)));
        let c = Config { game: r"C:\Jogos\Ação\a.exe".into(), ..c };
        assert_eq!(c.line(&[Game::from_exe("b", std::path::Path::new(r"D:\b.exe")), Game::from_exe("c", std::path::Path::new(r"D:\c.exe"))]), r#"{"targetFps":1000,"pacingMode":"flatline","adapterLuid":"0","game":"C:/Jogos/Ação/a.exe","library":"D:/b.exe|D:/c.exe"}"#);
        // the switch of the display that it no longer has is not in the way
        assert_eq!(serde_json::from_str::<Config>(r#"{"fps":90,"through":true}"#).unwrap().fps, 90);
        assert_eq!((Config { fps: 3, ..Default::default() }.checked().fps, Config { fps: 90, mode: "uncapped".into(), ..Default::default() }.checked()), (LEAST, Config { fps: 0, ..Default::default() }));
        assert_eq!(Config { fps: 0, ..Default::default() }.target(), None);
    }
    #[test]
    fn a_link_finds_its_game() {
        let all = [Game::from_exe("b", std::path::Path::new(r"D:\x\b.exe")), Game::from_exe("c", std::path::Path::new(r"D:\Jogos\C.exe"))];
        assert_eq!((wanted(&all, "c.EXE").as_deref(), wanted(&all, "d:/x/B.exe").as_deref(), wanted(&all, "z.exe")), (Some(r"D:\Jogos\C.exe"), Some(r"D:\x\b.exe"), None));
    }
    /// The page draws, off and holding a game, and changes nothing by itself. A folder in `DH_RASTER` gets the picture.
    #[test]
    fn the_page_draws() {
        use dh_core::Page as _;
        let (t, sensors) = (I18n::new(dh_core::i18n::Lang::Pt), dh_core::sensors::Sensors::start(|| {}));
        crate::raster::shots::rooms("pacer-room", "darkpacer", |_| {
            let mut p = Page { config: Some(Config::default()), sent: Some(Config::default()), ..Default::default() };
            p.open_tab("hold:60");
            p
        }, |p, ui, t| p.show(ui, &mut Cx { t, sensors: &sensors, go: &mut None }));
        for name in ["off", "on", "refused"] {
            let mut p = Page { config: Some(Config::default()), sent: Some(Config::default()), ..Default::default() };
            if name != "off" {
                let line = r#"{"isRunning":true,"hasLiveTelemetry":true,"currentFps":143.9,"avgFps":143,"low1Percent":130,"currentFrametimeMs":6.95,"frametimeJitterMs":0.1,"stutterCount":2,"activeGame":"hl2.exe","injectStatus":"ok:x64"}"#;
                let mut s = p.engine.get();
                s.on = true;
                s.library = vec![Game { name: "Half-Life 2".into(), ..Game::from_exe("hl2", std::path::Path::new(r"D:\Jogos\hl2.exe")) }];
                assert!(s.metrics.game().is_none());
                s.metrics = Metrics { history: (0..200).map(|i| 6.94 + (i as f32 * 1.7).sin() * 0.2 + if i == 120 { 7.0 } else { 0.0 }).collect(), ..Metrics::parse(line).unwrap() };
                if name == "refused" {
                    s.metrics = Metrics { inject_status: "refused:anticheat".into(), active_game: "hl2.exe".into(), ..Default::default() };
                }
            }
            let size = [1060, 900];
            let px = crate::raster::shots::frame(size, 1.0, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0, P.panel);
                ui::set_here(ui.ctx(), ui::Here { id: "darkpacer", icon: "Activity", tint: P.violet });
                ui.scope_builder(UiBuilder::new().max_rect(ui.max_rect().shrink(17.0)), |ui| p.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None }));
            });
            assert_eq!(p.config, Some(Config::default()));
            crate::raster::shots::save(&format!("pacer-{name}"), size, &px);
        }
    }
    /// The limit of one game, opened from the desktop, does not take the place of the one that the person chose.
    #[test]
    fn a_limit_for_one_game_is_not_kept() {
        use dh_core::Page as _;
        let (t, sensors) = (I18n::new(dh_core::i18n::Lang::En), dh_core::sensors::Sensors::still(Default::default(), Default::default()));
        let (mine, mut p) = (saved(), Page::default());
        let see = |p: &mut Page| _ = crate::raster::shots::frame([1060, 900], 1.0, |ui| p.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None }));
        p.open_tab("hold:61");
        assert_eq!((p.engine.get().config.fps, p.hold), (61, Some(61)));
        see(&mut p);
        assert_eq!((saved(), p.engine.get().config.fps), (mine.clone(), 61), "looking at the page is not choosing");
        p.open_tab("hold:");
        see(&mut p);
        assert_eq!((saved(), p.engine.get().config.clone(), p.hold), (mine.clone(), mine.clone(), None));
        // the mode was changed meanwhile: that is kept, the limit is not. Another limit is a choice
        let c = Config { fps: 61, mode: "reflex".into(), ..mine.clone() };
        assert_eq!(own(&c, Some(61), false, &mine), Config { mode: "reflex".into(), ..mine.clone() });
        assert_eq!(own(&c, None, false, &mine), c);
        // the person holds only one game, and opens another from the desktop: the limiter would not even look at it
        let only = Config { game: r"C:\Games\a.exe".into(), ..mine.clone() };
        *SAVED.lock().unwrap() = Some(only.clone());
        p.open_tab("hold:62");
        see(&mut p);
        assert_eq!((p.engine.get().config.game.clone(), saved()), (String::new(), only.clone()));
        p.config.as_mut().unwrap().fps = 90; // another limit is a choice; the game was not chosen again
        see(&mut p);
        assert_eq!(saved(), Config { fps: 90, ..only.clone() });
        p.open_tab("hold:");
        assert_eq!(p.engine.get().config.clone(), Config { fps: 90, ..only });
        keep(&mine);
    }
    #[test]
    fn a_limiter_that_went_silent_holds_nothing() {
        let e = Engine::default();
        let full = || Metrics { active_game: "a.exe".into(), has_live_telemetry: true, current_fps: 60.0, ..Default::default() };
        (e.get().metrics, e.get().heard) = (full(), Some(Instant::now()));
        assert!(e.get().metrics.game().is_some());
        e.get().heard = Instant::now().checked_sub(SILENT + Duration::from_secs(1));
        assert!(e.get().metrics.game().is_none() && !e.get().metrics.has_live_telemetry);
    }
    /// The same life cycle with a harmless program in the limiter's place.
    #[test]
    fn stops_a_program_that_ignores_the_request() {
        let mut child = proc::hidden("ping.exe").args(["-n", "30", "127.0.0.1"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        // it reads nothing: far more than the pipe holds, and what changes the limit still answers at once
        let s = State { config: Config { game: "x".repeat(200_000), ..Default::default() }, input: child.stdin.take().map(writer), ..Default::default() };
        let t = Instant::now();
        (0..5).for_each(|_| s.send());
        assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
        let child = Arc::new(Mutex::new(child));
        // the reading thread already waits for its end
        let reader = std::thread::spawn({ let c = child.clone(); move || ended(&c) });
        std::thread::sleep(Duration::from_millis(100));
        let t = Instant::now();
        stop(s.input, child.clone());
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(reader.join().unwrap().is_some());
        assert!(child.lock().unwrap().try_wait().unwrap().is_some());
    }
    #[test]
    fn a_refused_game_is_not_held() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let game = |status: &str, fps| state(&t, &State { on: true, config: Config { fps, ..Default::default() }, metrics: Metrics { active_game: "hl2.exe".into(), has_live_telemetry: true, inject_status: status.into(), ..Default::default() }, ..Default::default() });
        assert_eq!([game("ok:x64", 60), game("ok:x64", 0), game("refused:anticheat", 60), game("refused:anticheat", 0)], ["Segurando hl2.exe em 60 FPS.", "Medindo hl2.exe, sem limite.", "hl2.exe está aberto, sem limite.", "hl2.exe está aberto, sem limite."]);
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_limits_a_real_window() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("dhpace");
        let e = Arc::new(Engine::default());
        let game = exe.display().to_string();
        e.set(Config { fps: 60, game: game.clone(), ..Default::default() });
        let mut c = std::process::Command::new(exe).arg("40").spawn().unwrap();
        std::thread::sleep(Duration::from_secs(4));
        e.start(&egui::Context::default());
        for (fps, mode) in [(60, "flatline"), (30, "flatline"), (60, "reflex"), (0, "flatline")] {
            e.set(Config { fps, mode: mode.into(), game: game.clone() });
            std::thread::sleep(Duration::from_secs(6));
            let s = e.get();
            println!("{fps} {mode}: on={} game={:?} inject={} fps={:.1} avg={:.1} low1={:.1} ms={:.2} jitter={:.3} error={:?}\n   {}", s.on, s.metrics.game(), s.metrics.inject_status, s.metrics.current_fps, s.metrics.avg_fps, s.metrics.low1_percent, s.metrics.current_frametime_ms, s.metrics.frametime_jitter_ms, s.error, std::fs::read_to_string(r"C:\dh\game.txt").unwrap().lines().last().unwrap_or(""));
        }
        e.set(Config { fps: 60, game, ..Default::default() });
        std::thread::sleep(Duration::from_secs(1));
        e.stop().unwrap().join().unwrap();
        let _ = c.wait();
        println!("{}", std::fs::read_to_string(r"C:\dh\game.txt").unwrap());
        assert!(!fsx::processes().iter().any(|p| p.2.eq_ignore_ascii_case(FILES[0])));
    }
}
