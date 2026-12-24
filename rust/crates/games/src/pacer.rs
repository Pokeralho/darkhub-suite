//! DarkPacer: FPS limit and even frame delivery. The shipped limiter does the work and decides which games it may enter
//! (never one with anti-cheat, never a protected process); this file only starts it, talks to it and shows what it says.
use crate::float::{self, Hotkey};
use crate::fsx::{self, Fail, Res, fail};
use crate::layer::{self, Mode};
use crate::library::{self, Game};
use crate::say::{Say, fill, settle};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, proc, settings};
use eframe::egui::{self, Color32, Margin, RichText, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const HUD: &str = "DarkPacer";
const KEYS: &str = "Ctrl+Shift+F";
const FILES: [&str; 4] = ["DarkHub.FrameLimiter.exe", "DarkHub.PacerHook.x64.dll", "DarkHub.PacerHook.x86.dll", "DarkHub.PacerInject.x86.exe"];
const PRESETS: [u32; 8] = [60, 75, 120, 144, 165, 240, 360, 0];
const MODES: [&str; 2] = ["flatline", "reflex"];
/// Below this a game is not playable, and passing through 1, 2, 3 while typing 144 would freeze it.
const LEAST: u32 = 20;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
struct Config {
    /// 0: no limit.
    fps: u32,
    mode: String,
    through: bool,
    /// Program of the only game to enter. Empty: any game of the library or of a store folder.
    game: String,
}
impl Default for Config {
    fn default() -> Self {
        Self { fps: 144, mode: MODES[0].into(), through: false, game: String::new() }
    }
}
impl Config {
    fn checked(mut self) -> Self {
        // "only measure" of earlier versions: the same as no limit
        self.fps = if self.fps == 0 || self.mode == "uncapped" { 0 } else { self.fps.clamp(LEAST, 1000) };
        if !MODES.contains(&self.mode.as_str()) {
            self.mode = MODES[0].into();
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
            "protected_process" => "framepacer.refused.protected_process",
            "access_denied" => "framepacer.refused.access_denied",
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
    library: Vec<Game>,
    /// Inside the game, and no frame came since.
    silent: Option<Instant>,
    error: Option<Fail>,
    input: Option<ChildStdin>,
    child: Option<Arc<Mutex<Child>>>,
}
#[derive(Default)]
struct Engine(Mutex<State>);
impl Engine {
    fn get(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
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
            ctx.request_repaint();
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
                s.input = input;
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
                s.metrics = m;
                drop(s);
                if Instant::now() >= next {
                    next = Instant::now() + Duration::from_millis(150);
                    ctx.request_repaint();
                }
            }
            let code = child.lock().unwrap_or_else(|e| e.into_inner()).wait().ok().and_then(|s| s.code());
            {
                let mut s = self.get();
                if s.turn != turn || !s.on {
                    return Ok(());
                }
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
    fn send(&mut self) {
        let l = self.config.line(&self.library);
        if let Some(i) = &mut self.input {
            // a closed pipe means the limiter died: the next one starts with this configuration
            let _ = writeln!(i, "{l}").and_then(|()| i.flush());
        }
    }
}
fn stop(input: Option<ChildStdin>, child: Arc<Mutex<Child>>) {
    if let Some(mut i) = input {
        let _ = writeln!(i, "STOP").and_then(|()| i.flush());
        for _ in 0..10 {
            // busy: the reading thread already waits for its end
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
struct Hud {
    open: Arc<AtomicBool>,
    through: Arc<AtomicBool>,
    placed: AtomicBool,
    /// Where the user left it.
    at: Mutex<Option<egui::Pos2>>,
    /// Dragged since it opened.
    moved: AtomicBool,
}
/// English texts in the display: it is drawn away from the page that knows the language.
static ENGLISH: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub struct Page {
    engine: Arc<Engine>,
    hud: Arc<Hud>,
    config: Option<Config>,
    games: Vec<Game>,
    list: Job<Vec<Game>>,
    /// When the page was last drawn.
    seen: f64,
    /// Taken: another program holds the shortcut.
    key: Option<Result<Hotkey, &'static str>>,
    /// Not a picture or a test: shortcuts and displays may be used.
    live: bool,
    layer: Option<Mode>,
    look: Job<Mode>,
    change: Job<Res<bool>>,
    wanted: Mode,
    /// The layer was turned off, but its file is still held by a game.
    left: bool,
    nvidia_anyway: bool,
    say: Say,
}
impl Drop for Page {
    fn drop(&mut self) {
        if let Some(j) = self.engine.stop() {
            let _ = j.join(); // half a second at most; the game must not stay limited after DarkHub closes
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        self.load();
        let (e, h) = (self.engine.clone(), self.hud.clone());
        float::window(ctx, HUD, h.open.clone(), h.through.clone(), move |ui| hud(ui, &e, &h));
        self.live = true;
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.load();
        ENGLISH.store(t.lang == Lang::En, Relaxed);
        let (on, m, error, silent) = {
            let s = self.engine.get();
            (s.on, s.metrics.clone(), s.error.clone(), s.silent.is_some_and(|i| i.elapsed() > Duration::from_secs(10)))
        };
        // the shortcut is taken from other programs only while there is something to show or hide
        let useful = self.live && (on || self.hud.open.load(Relaxed));
        if useful != self.key.is_some() {
            let (h, c) = (self.hud.clone(), ui.ctx().clone());
            self.key = useful.then(|| Hotkey::new(KEYS, move || h.toggle(&c)));
        }
        ui::title(ui, "DarkPacer", t.t("framepacer.pageSubtitle"));
        ui.horizontal(|ui| {
            if on {
                if ui::button(ui, t.t("framepacer.disable"), true).clicked() {
                    self.engine.stop();
                }
                ui.label(RichText::new(t.t("framepacer.running")).color(P.ok));
            } else if ui::primary(ui, t.t("framepacer.activate"), true).clicked() {
                self.engine.start(ui.ctx());
            }
        });
        if !on {
            ui::help(ui, t.tx("Ligado, o DarkPacer carrega um componente dentro do jogo. Jogos com anti-cheat conhecido são recusados; mesmo assim, não o use em jogos online competitivos.", "While on, DarkPacer loads a component inside the game. Games with a known anti-cheat are refused; even so, do not use it in competitive online games."));
        }
        if let Some(e) = &error {
            ui::notice(ui, P.bad, &e.text(t));
        }
        if let Some((k, code)) = m.refused().filter(|_| on) {
            ui::notice(ui, P.warn, &fill(t.t(k), &[("code", code)]));
        }
        if silent && on {
            ui::notice(ui, P.warn, t.tx("O jogo está aberto, mas nenhum quadro chegou em 10 segundos, então o FPS não está limitado. Se ele não está minimizado, provavelmente usa Vulkan ou DirectX 9, que o DarkPacer não limita: use o limite do próprio jogo ou do driver.", "The game is open, but no frame arrived in 10 seconds, so FPS is not limited. If it is not minimized, it probably uses Vulkan or DirectX 9, which DarkPacer does not limit: use the cap in the game or the driver."));
        }
        let mut c = self.config.clone().unwrap_or_default();
        self.metrics(ui, t, on, &m, &c);
        self.which(ui, t, &mut c);
        limits(ui, t, &mut c, &m);
        self.display(ui, t, &mut c);
        if self.config.as_ref() != Some(&c) {
            self.hud.through.store(c.through, Relaxed);
            float::wake(ui.ctx(), HUD);
            self.config = Some(c);
        }
        // sent and written when the slider is let go, not on every step: the game would follow all of them
        if self.config.as_ref() != Some(&saved()) && !ui.input(|i| i.pointer.any_down()) {
            let c = self.config.take().expect("set above").checked();
            self.config = Some(c.clone());
            self.engine.set(c.clone());
            if let Err(e) = keep(&c) {
                self.say.bad(t, &e.into());
            }
        }
        self.vulkan(ui, cx);
        self.say.show(ui);
    }
}

/// Last configuration written, so a frame never touches the disk to compare.
static SAVED: Mutex<Option<Config>> = Mutex::new(None);
fn saved() -> Config {
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| settings::load::<Config>("pacer").checked()).clone()
}
fn keep(c: &Config) -> std::io::Result<()> {
    // also after a failure: once is enough to say it
    *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
    settings::save("pacer", c)
}

impl Hud {
    fn toggle(&self, ctx: &egui::Context) {
        self.open.fetch_xor(true, Relaxed);
        self.moved.store(false, Relaxed);
        self.placed.store(false, Relaxed); // a new window: it is put back where it was
        float::wake(ctx, HUD);
    }
}
fn ms(t: &I18n, v: f32) -> String {
    format!("{} ms", t.num(v as f64, 2))
}

impl Page {
    fn load(&mut self) {
        if self.config.is_none() {
            let c = saved();
            self.engine.get().config = c.clone();
            self.hud.through.store(c.through, Relaxed);
            self.config = Some(c);
        }
    }
    fn which(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        // read again each time the page is opened: a game may have been added meanwhile
        let now = ui.input(|i| i.time);
        if self.live && now - std::mem::replace(&mut self.seen, now) > 1.0 && !self.list.running() {
            self.list.start(ui.ctx(), || library::all().games);
        }
        if let Some(Ok(l)) = self.list.poll() {
            self.engine.get().library = l.clone();
            self.games = l;
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Jogo", "Game"));
            let auto = t.tx("Automático: jogos da biblioteca e das pastas de lojas", "Automatic: library games and store folders");
            let text = if c.game.is_empty() { auto } else { self.games.iter().find(|g| g.exe_path == c.game).map_or(c.game.as_str(), |g| &g.name) }.to_string();
            let r = dh_core::ui::combo("pacer-game").width(420.0).selected_text(text).show_ui(ui, |ui| {
                dh_core::ui::choice(ui, &mut c.game, String::new(), auto);
                for g in &self.games {
                    dh_core::ui::choice(ui, &mut c.game, g.exe_path.clone(), &g.name);
                }
            }).response;
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t.tx("Jogo", "Game")));
            ui::help(ui, t.tx("Nenhum outro programa é tocado. Se o seu jogo fica em outra pasta, adicione-o à Biblioteca e escolha-o aqui.", "No other program is touched. If your game is in another folder, add it to the Library and choose it here."));
        });
    }
    fn metrics(&self, ui: &mut Ui, t: &I18n, on: bool, m: &Metrics, c: &Config) {
        let live = on && m.has_live_telemetry;
        ui::card(ui, |ui| {
            ui.label(RichText::new(m.game().filter(|_| on).unwrap_or(t.t("framepacer.noGame"))).font(theme::semibold(15.0)).color(P.strong));
            let v = |x: String| if live { x } else { "--".into() };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 30.0;
                ui::stat(ui, "FPS", &v(t.num(m.current_fps as f64, 0)), P.strong);
                ui::stat(ui, t.tx("Média", "Average"), &v(t.num(m.avg_fps as f64, 0)), P.strong);
                ui::stat(ui, "1% low", &v(t.num(m.low1_percent as f64, 0)), P.strong);
                ui::stat(ui, "0.1% low", &m.low01_percent.filter(|_| live).map_or("--".into(), |x| t.num(x as f64, 0)), P.strong);
                ui::stat(ui, "Frametime", &v(ms(t, m.current_frametime_ms)), P.strong);
                ui::stat(ui, t.tx("Variação", "Jitter"), &v(ms(t, m.frametime_jitter_ms)), P.strong);
                ui::stat(ui, t.tx("Engasgos", "Stutters"), &v(m.stutter_count.to_string()), if live && m.stutter_count > 0 { P.warn } else { P.strong });
            });
            let w = ui.available_width();
            let label = format!("{}: {}", t.t("framepacer.oscilloscope"), v(ms(t, m.current_frametime_ms)));
            float::scope(ui, vec2(w, 130.0), if live { &m.history } else { &[] }, c.target(), &label);
            ui::help(ui, t.t(if live { "framepacer.pacingHelp" } else if on { "framepacer.waitingTelemetry" } else { "framepacer.inactiveHint" }));
        });
    }
    fn display(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Mostrador sobre o jogo", "Display over the game"));
            let open = self.hud.open.load(Relaxed);
            ui.horizontal(|ui| {
                if ui::button(ui, t.t(if open { "framepacer.hud.hide" } else { "framepacer.hud.show" }), self.live).clicked() {
                    self.hud.toggle(ui.ctx());
                }
                dh_core::ui::check(ui, &mut c.through, t.t("framepacer.hud.clickDesc"));
            });
            match &self.key {
                Some(Err(k)) => ui::notice(ui, P.warn, &format!("{KEYS}: {}", t.t(k))),
                _ => {
                    ui::help(ui, &format!("{KEYS}: {}. {}", t.t("framepacer.hud.hotkeyDesc"), t.tx("O atalho vale com o limitador ligado ou o mostrador aberto. Arraste o mostrador para mudá-lo de lugar quando os cliques não o atravessam. Ele não liga o limitador.", "The shortcut works while the limiter is on or the display is open. Drag the display to move it while clicks do not pass through it. It does not turn the limiter on.")));
                }
            }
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
        dh_core::ui::fold(format!("{} ({})", t.t("lowlatency.title"), t.t("lowlatency.badge"))).show(ui, |ui| {
            ui::help(ui, t.t("lowlatency.desc"));
            let gpus = cx.sensors.snapshot().gpus;
            ui.label(format!("{} {}", t.t("lowlatency.gpu"), if gpus.is_empty() { t.t("lowlatency.gpuUnknown").into() } else { gpus.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(", ") }));
            // the driver of these cards already has Reflex
            let nvidia = !gpus.is_empty() && gpus.iter().all(|g| ["nvidia", "geforce", "quadro", "rtx"].iter().any(|n| g.name.to_lowercase().contains(n)));
            if nvidia {
                ui::notice(ui, P.warn, t.t("lowlatency.nvidiaNote"));
                dh_core::ui::check(ui, &mut self.nvidia_anyway, t.t("lowlatency.nvidiaAllow"));
            }
            for (m, k) in [(Mode::Off, "off"), (Mode::AntiLag, "antilag"), (Mode::Reflex, "reflex")] {
                ui.add_enabled_ui(m == Mode::Off || !nvidia || self.nvidia_anyway, |ui| dh_core::ui::radio(ui, &mut self.wanted, m, t.t(&format!("lowlatency.mode.{k}"))));
                ui.indent(k, |ui| ui::help(ui, t.t(&format!("lowlatency.mode.{k}Desc"))));
            }
            if ui::admin_gate(ui, t, "darkpacer") {
                let ready = self.layer.is_some_and(|m| m != self.wanted || (self.left && m == Mode::Off)) && !self.change.running();
                if ui::button(ui, t.tx("Aplicar", "Apply"), ready).clicked() {
                    self.say.clear();
                    let m = self.wanted;
                    self.left = false;
                    self.change.start(ui.ctx(), move || layer::apply(m));
                }
            }
            for k in ["noteVulkanOnly", "noteRestart", "noteAntiCheat", "noteCredits"] {
                ui::help(ui, t.t(&format!("lowlatency.{k}")));
            }
        });
    }
}

fn limits(ui: &mut Ui, t: &I18n, c: &mut Config, m: &Metrics) {
    ui::card(ui, |ui| {
        ui::section(ui, t.t("framepacer.fpsTargetTitle"));
        ui::help(ui, t.t("framepacer.fpsTargetDesc"));
        ui.horizontal_wrapped(|ui| {
            for p in PRESETS {
                dh_core::ui::choice(ui, &mut c.fps, p, if p == 0 { t.t("framepacer.preset.unlocked").into() } else { p.to_string() });
            }
        });
        ui.spacing_mut().slider_width = 420.0;
        ui.add(egui::Slider::new(&mut c.fps, 0..=360).update_while_editing(false).clamping(egui::SliderClamping::Never).suffix(" FPS")).on_hover_text(t.tx("0 deixa sem limite; o menor limite é 20. Digite o número para passar de 360.", "0 means no limit; the lowest limit is 20. Type the number to go over 360."));
        c.fps = c.fps.min(1000);
        ui.add_space(6.0);
        ui::section(ui, t.t("framepacer.pacingModeTitle"));
        for k in MODES {
            dh_core::ui::radio(ui, &mut c.mode, k.into(), t.t(&format!("framepacer.mode.{k}.title")));
            ui.indent(k, |ui| ui::help(ui, t.t(&format!("framepacer.mode.{k}.desc"))));
        }
        if c.mode == "reflex" && m.inject_status == "ok:x86" {
            ui::notice(ui, P.warn, t.t("framepacer.mode.reflex32"));
        }
    });
}

fn hud(ui: &mut Ui, e: &Engine, h: &Hud) {
    let (on, m, c) = {
        let s = e.get();
        (s.on, s.metrics.clone(), s.config.clone())
    };
    let en = ENGLISH.load(Relaxed);
    let (size, live) = (vec2(320.0, 150.0), on && m.has_live_telemetry);
    if !h.placed.load(Relaxed) {
        if let Some(area) = ui.ctx().input(|i| i.viewport().monitor_size) {
            let left = *h.at.lock().unwrap_or_else(|e| e.into_inner());
            float::settle(ui, left.unwrap_or_else(|| float::place(egui::Rect::from_min_size(egui::Pos2::ZERO, area), size, "tr", vec2(-16.0, 16.0))), size);
            h.placed.store(true, Relaxed);
        }
    }
    let r = ui.interact(ui.ctx().content_rect(), ui.scope_id().with("drag"), egui::Sense::drag());
    if r.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        h.moved.store(true, Relaxed);
    }
    // only after a drag: a window that just opened is not where the user put it yet
    if h.moved.load(Relaxed) {
        if let Some(r) = ui.ctx().input(|i| i.viewport().outer_rect) {
            *h.at.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.min);
        }
    }
    egui::Frame::new().fill(Color32::from_rgba_unmultiplied(9, 9, 11, 200)).corner_radius(8.0).inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_min_size(size - vec2(20.0, 20.0));
        let what = if live { format!("{:.0} FPS   {:.1} ms   1% {:.0}", m.current_fps, m.current_frametime_ms, m.low1_percent) } else if !on { if en { "Limiter off" } else { "Limitador desligado" }.into() } else if en { "Waiting for the game".into() } else { "Aguardando o jogo".into() };
        ui.label(RichText::new(&what).font(theme::mono(16.0)).color(P.strong));
        ui.label(RichText::new(m.game().filter(|_| live).unwrap_or("DarkPacer")).size(11.0).color(P.muted));
        let w = ui.available_width();
        float::scope(ui, vec2(w, 78.0), if live { &m.history } else { &[] }, c.target(), &what);
    });
    ui.ctx().request_repaint_after(Duration::from_millis(if live { 80 } else { 500 }));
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
        assert_eq!((Config { fps: 3, ..Default::default() }.checked().fps, Config { fps: 90, mode: "uncapped".into(), ..Default::default() }.checked()), (LEAST, Config { fps: 0, ..Default::default() }));
        assert_eq!(Config { fps: 0, ..Default::default() }.target(), None);
    }
    /// The same life cycle with a harmless program in the limiter's place.
    #[test]
    fn stops_a_program_that_ignores_the_request() {
        let child = proc::hidden("ping.exe").args(["-n", "30", "127.0.0.1"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map(|mut c| (c.stdin.take(), Arc::new(Mutex::new(c)))).unwrap();
        let t = Instant::now();
        stop(child.0, child.1.clone());
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(child.1.lock().unwrap().try_wait().unwrap().is_some());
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
            e.set(Config { fps, mode: mode.into(), through: false, game: game.clone() });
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
