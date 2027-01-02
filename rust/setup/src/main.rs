#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The installer of DarkHub: the window. It opens where DarkHub opens and ends with the picture that DarkHub begins with.
//! `/S` installs without a window; `--updated` (from DarkHub, also the Electron edition) begins by itself; `--force-run` opens
//! DarkHub at the end. `--uninstall`, as `Remove.exe` in the folder of DarkHub, is the same window the other way round.
mod engine;
mod functions;

use dh_core::choices::{self, Choices, Preset};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::tour::Tour;
use dh_core::{eclipse, motion, settings, ui, window};
use eframe::egui::{self, Id, Rect, Role, Sense, Ui, UiBuilder, ViewportCommand, WidgetInfo, pos2, vec2};
use engine::{Failure, Phase, Progress};
use std::sync::Arc;

fn main() {
    dh_core::sys::only_our_code();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    // `DarkHub-Setup --shot <scene> <file.png>`: paints one scene, installs nothing (layout checks)
    #[cfg(debug_assertions)]
    let shot = (args.first().map(String::as_str) == Some("--shot") && args.len() == 3).then(|| (args[1].clone(), std::path::PathBuf::from(&args[2])));
    #[cfg(not(debug_assertions))]
    let shot: Shot = None;
    let software = std::env::var_os(window::SOFTWARE).is_some();
    // also opened with two clicks in the folder, with no argument
    let remover = std::env::current_exe().is_ok_and(|e| e.file_name().is_some_and(|n| n.eq_ignore_ascii_case(engine::REMOVER)));
    let removing = has("--uninstall") || remover || shot.as_ref().is_some_and(|s| s.0.starts_with("remov"));
    if shot.is_none() {
        // the Electron edition starts this one in its own folder (its shortcut says so), which then could not be renamed
        engine::leave_folder();
        if removing && let Some(code) = engine::step_out() {
            std::process::exit(code);
        }
        if !software && !engine::alone() {
            std::process::exit(2);
        }
        if has("/S") {
            std::process::exit(engine::pass_on(&args));
        }
        if software && !engine::software() {
            if removing {
                std::process::exit(engine::remove_plain());
            }
            std::process::exit(engine::pass_on(&args)); // no way to draw: the setup inside has a window of its own
        }
    }
    let mut vp = egui::ViewportBuilder::default().with_title("DarkHub Setup").with_inner_size(window::SIZE).with_min_inner_size([960.0, 540.0]).with_decorations(false).with_resizable(false);
    if let Ok(i) = eframe::icon_data::from_png_bytes(include_bytes!("../../../build/icon.png")) {
        vp = vp.with_icon(i);
    }
    if shot.is_some() {
        vp = vp.with_active(false).with_taskbar(false).with_position([-30_000.0, -30_000.0]);
        if let Some(size) = std::env::var("DARKHUB_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse().ok()?]))) {
            vp = vp.with_inner_size(size);
        }
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: shot.is_none(), ..Default::default() };
    let (updating, run) = (has("--updated"), has("--force-run"));
    let r = eframe::run_native("DarkHub Setup", opts, Box::new(move |cc| Ok(Box::new(Setup::new(cc, updating, run, removing, shot)))));
    if r.is_err() && !software {
        // a program can have only one window loop in its life
        let again = std::env::current_exe().and_then(|e| std::process::Command::new(e).args(&args).env(window::SOFTWARE, "1").status());
        engine::tidy();
        std::process::exit(again.ok().and_then(|s| s.code()).unwrap_or(2));
    }
    std::process::exit(CODE.load(std::sync::atomic::Ordering::Relaxed));
}
/// What this program answers: 0 installed, 1 closed before, 2 failed.
static CODE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);

/// Said once it is gone.
struct Text(&'static str, &'static str);
impl Text {
    fn of<'a>(&self, t: &'a I18n) -> &'a str {
        t.tx(self.0, self.1)
    }
}
const KEEPS: Text = Text("Suas senhas, configurações e registros para desfazer continuam em %APPDATA%\\DarkHub Native; a quarentena e as cópias da limpeza, em %ProgramData%, nas pastas DarkHub-. Apague essas pastas se não quiser mais nada; se voltar, tudo estará lá.", "Your passwords, settings and undo records stay in %APPDATA%\\DarkHub Native; the quarantine and the cleaning copies, in %ProgramData%, in the DarkHub- folders. Delete these folders if you want nothing kept; if you come back, all will be there.");

type Shot = Option<(String, std::path::PathBuf)>;

enum Step {
    /// The two of somebody who has nothing of DarkHub: the language, then what works in the background.
    Language,
    Functions,
    Ask,
    /// DarkHub is in the middle of some work: it begins when that ends.
    Wait,
    Install,
    Open,
    /// It is gone from this PC.
    Removed,
    Failed(Failure),
}

struct Setup {
    t: I18n,
    /// Taking DarkHub out instead of putting it in.
    removing: bool,
    step: Step,
    window: isize,
    had: Option<String>,
    size: u64,
    /// The update of a program that asked not to be opened again.
    open: bool,
    progress: Arc<Progress>,
    /// Whether DarkHub started with Windows as asked, and whether the choices were kept.
    installing: ui::Job<Result<(bool, bool), Failure>>,
    asking: ui::Job<bool>,
    opening: ui::Job<bool>,
    tour: Tour,
    licence: bool,
    /// Start with Windows. None: nothing to ask here, it stays as it is.
    starts: Option<bool>,
    /// How it was before.
    started: bool,
    /// It could not be set: said before DarkHub opens.
    no_start: bool,
    /// Nothing of DarkHub is here: the functions are asked, and only then something is written for DarkHub to read.
    newcomer: bool,
    /// What works in the background, as chosen here.
    on: choices::On,
    /// Windows 11: on Windows 10 the desktop is experimental.
    eleven: bool,
    /// The language was chosen here: DarkHub opens in it.
    picked: bool,
    /// The choices could not be written: said before DarkHub opens.
    no_choices: bool,
    shot: Shot,
    asked: bool,
}

impl Setup {
    fn new(cc: &eframe::CreationContext, updating: bool, run: bool, removing: bool, shot: Shot) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::install(&cc.egui_ctx);
        let window = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        let mut lang = settings::lang();
        if shot.is_some() && std::env::var_os("DARKHUB_EN").is_some() {
            lang = Lang::En;
        }
        let saved = settings::load::<settings::Settings>("settings");
        if shot.is_none() {
            motion::set(&cc.egui_ctx, motion::of_windows());
            // where DarkHub was
            if !saved.window.is_some_and(|at| window::put(window, at)) {
                window::fit(&cc.egui_ctx);
            }
            window::first_picture(&cc.egui_ctx, window);
        }
        let size = std::env::current_exe().and_then(|e| engine::payload(&e)).map_or(0, |p| p.unpacked);
        // a picture is the same on every PC
        let had = if shot.is_some() { None } else { engine::installed() };
        let was = if shot.is_some() { Some(false) } else if updating || removing { None } else { engine::starts() };
        let eleven = shot.is_some() || dh_core::sys::eleven();
        let step = match shot.as_ref().map(|s| s.0.as_str()) {
            Some("language") => Step::Language,
            Some(s) if s.starts_with("functions") => Step::Functions,
            Some(_) => Step::Ask,
            None => first(updating, removing, had.is_some(), choices::newcomer),
        };
        // on for who sees this for the first time; from then on, what the person chose
        let starts = was.map(|on| on || had.is_none() || !saved.welcomed);
        let mut s = Self {
            removing, starts, started: was.unwrap_or_default(), no_start: false,
            newcomer: matches!(step, Step::Language | Step::Functions), on: Preset::Recommended.on(eleven), eleven, picked: false, no_choices: false,
            t: I18n::new(lang), step, window, had, size, open: run || !updating, progress: Default::default(), installing: Default::default(), asking: Default::default(),
            opening: Default::default(), tour: Default::default(), licence: false, shot, asked: false,
        };
        match s.shot.as_ref().map(|s| s.0.as_str()) {
            None if updating => s.install(&cc.egui_ctx),
            Some("functions-all") => s.on = Preset::All.on(eleven),
            Some("licence") => s.licence = true,
            Some("wait") => s.step = Step::Wait,
            Some("removed") => s.step = Step::Removed,
            Some("install" | "removing") => {
                s.progress.set(Phase::Copying, 0.62);
                s.step = Step::Install;
            }
            Some("open") => s.step = Step::Open,
            Some("failed") => s.step = Step::Failed(Failure::Files),
            _ => {}
        }
        s
    }

    fn install(&mut self, ctx: &egui::Context) {
        self.step = Step::Install;
        self.progress = Default::default();
        let p = self.progress.clone();
        if self.removing {
            return self.installing.start(ctx, move || engine::remove(&p).map(|()| (true, true)));
        }
        let starts = self.starts.filter(|on| *on != self.started);
        let chosen = self.newcomer.then(|| Choices { language: Some(self.code().into()), on: self.on.clone() });
        self.installing.start(ctx, move || {
            engine::install(&p)?;
            let started = starts.is_none_or(|on| dh_core::autostart::set(&engine::folder().join("DarkHub.exe"), on).is_ok());
            // the program is in: choices that cannot be kept do not undo that
            Ok((started, chosen.is_none_or(|c| choices::write(&c).is_ok())))
        });
    }

    /// The language on screen, as DarkHub takes it.
    fn code(&self) -> &'static str {
        choices::LANGUAGES[usize::from(self.t.lang == Lang::En)]
    }

    fn choose(&mut self, ctx: &egui::Context, lang: Lang) {
        self.t.lang = lang;
        self.picked = true;
        ctx.request_repaint();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.installing.poll() {
            CODE.store(if matches!(r, Ok(Ok(_))) { 0 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
            match r.unwrap_or_else(|()| Err(Failure::Code("--".into()))) {
                Ok(_) if self.removing => {
                    self.step = Step::Removed;
                    engine::forget();
                }
                Ok((started, kept)) if self.open => {
                    self.step = Step::Open;
                    (self.no_start, self.no_choices) = (!started, !kept);
                    let time = if started && kept { 900 } else { 4000 };
                    let at = window::place(self.window).map(|p| p.0);
                    let lang = (self.picked || self.newcomer).then(|| self.code());
                    // the ring closes and the iris wakes up before DarkHub covers it
                    self.opening.start(ctx, move || {
                        std::thread::sleep(std::time::Duration::from_millis(time));
                        engine::open(at, lang)
                    });
                }
                Ok(_) => ctx.send_viewport_cmd(ViewportCommand::Close),
                Err(Failure::Working) => self.step = Step::Wait,
                Err(f) => self.step = Step::Failed(f),
            }
        }
        if let Some(opened) = self.opening.poll() {
            if opened == Ok(true) {
                std::thread::sleep(std::time::Duration::from_millis(250)); // it begins with the picture of this one: nobody sees the change
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                self.step = Step::Failed(Failure::Other(self.t.tx("O DarkHub foi instalado, mas não abriu. Abra pelo menu Iniciar.", "DarkHub was installed, but it did not open. Open it from the Start menu.").into()));
            }
        }
        if matches!(self.step, Step::Wait) && self.shot.is_none() {
            match self.asking.poll() {
                Some(Ok(false)) => self.install(ctx),
                _ if !self.asking.running() => self.asking.start(ctx, || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    engine::working()
                }),
                _ => {}
            }
        }
    }

    fn scene(&mut self, ui: &mut Ui, r: Rect) {
        let ctx = ui.ctx().clone();
        let id = |s: &str| Id::unique(("setup", s));
        // the list needs the room: no eclipse here
        if matches!(self.step, Step::Functions) {
            let e = motion::enter(&ctx, id("functions"), 0.4);
            return motion::arriving(ui, e, 12.0, |ui| self.functions(ui, r));
        }
        let (install, done) = (matches!(self.step, Step::Install), matches!(self.step, Step::Open));
        let turn = match self.step {
            // it opens as DarkHub does and goes out
            Step::Install if self.removing => 1.0 - self.progress.all(),
            Step::Ask | Step::Wait if self.removing => 1.0,
            Step::Install => self.progress.all(),
            Step::Open => 1.0,
            _ => 0.0,
        };
        let turn = motion::to(&ctx, id("turn"), turn, 0.5);
        let woke = motion::on(&ctx, id("woke"), done, 0.7);
        let (eye, y) = eclipse::stage_at_work(ui, r, turn, motion::grow(&ctx, id("open"), 1.1), woke, install || matches!(self.step, Step::Wait));
        let seen = motion::on(&ctx, id("count"), install, motion::SLOW);
        if seen > 0.0 {
            let text = format!("{:.0}%", if self.removing { 1.0 - turn } else { turn } * 100.0);
            ui.painter().text(eye.center(), egui::Align2::CENTER_CENTER, &text, theme::display(eye.height() * 0.24), P.strong.gamma_multiply(seen));
            ui.interact(eye, id("eye"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &text));
        }
        let name = match self.step {
            Step::Language => "language",
            Step::Functions => "functions",
            Step::Ask => "ask",
            Step::Wait => "wait",
            Step::Install => "install",
            Step::Open => "open",
            Step::Removed => "removed",
            Step::Failed(_) => "failed",
        };
        // what changes with the step arrives; the eclipse stays
        let e = motion::enter(&ctx, id(name), 0.4);
        motion::arriving(ui, e, 12.0, |ui| match self.step {
            Step::Language => self.language(ui, r, y),
            Step::Functions => {} // drawn above
            Step::Ask => self.ask(ui, r, y),
            Step::Wait => {
                let line = if self.removing { self.t.tx("Ele está no meio de uma cópia, um download ou uma instalação. Quando terminar, a remoção começa sozinha. Nada foi alterado.", "It is in the middle of a copy, a download or an installation. When that ends, the removal begins by itself. Nothing was changed.") } else { self.t.tx("Ele está no meio de uma cópia, um download ou uma instalação. Quando terminar, a instalação começa sozinha. Nada foi alterado.", "It is in the middle of a copy, a download or an installation. When that ends, the installation begins by itself. Nothing was changed.") };
                let y = eclipse::words(ui, r, y, self.t.tx("O DarkHub está trabalhando", "DarkHub is working"), line);
                self.row(ui, r, y + 26.0, |s, ui| {
                    ui::spinner(ui);
                    if ui::button(ui, s.t.t("common.cancel"), true).clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    }
                });
            }
            Step::Install => self.working(ui, r, y),
            Step::Open => {
                let mut wrong = vec![];
                if self.no_start {
                    wrong.push(self.t.tx("O início com o Windows não ligou. Ligue em Opções, dentro do DarkHub.", "Start with Windows could not be set. Turn it on in Settings, inside DarkHub."));
                }
                if self.no_choices {
                    wrong.push(self.t.tx("As suas escolhas não foram guardadas. Ligue as funções em Opções, dentro do DarkHub.", "Your choices were not kept. Turn the functions on in Settings, inside DarkHub."));
                }
                let line = if wrong.is_empty() { self.t.tx("Abrindo o DarkHub", "Opening DarkHub").to_string() } else { wrong.join(" ") };
                eclipse::words(ui, r, y, self.t.tx("Pronto", "Ready"), &line);
            }
            Step::Removed => {
                let y = eclipse::words(ui, r, y, self.t.tx("DarkHub removido", "DarkHub removed"), KEEPS.of(&self.t));
                self.row(ui, r, y + 26.0, |s, ui| if ui::button(ui, s.t.t("common.close"), true).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                });
                self.links(ui, r, y + 90.0, r.bottom() - 90.0);
            }
            Step::Failed(_) => self.failed(ui, r, y),
        });
    }

    /// A line of controls in the middle.
    fn row(&mut self, ui: &mut Ui, r: Rect, y: f32, add: impl FnOnce(&mut Self, &mut Ui)) {
        let mut row = ui.new_child(UiBuilder::new().id_salt(("row", y as i32)).max_rect(Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), 40.0))));
        ui::middle(&mut row, |ui| add(self, ui));
    }

    /// Both languages at once: nobody has said yet which one is theirs.
    fn language(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let y = eclipse::words(ui, r, y, "DarkHub", "Escolha o idioma  ·  Choose your language");
        for (n, (lang, _, name)) in LANGUAGES.into_iter().enumerate() {
            let at = Rect::from_min_size(pos2(r.center().x - 248.0 + 256.0 * n as f32, y + 28.0), vec2(240.0, 56.0));
            let resp = ui.interact(at, Id::unique(("setup-language", n)), Sense::click());
            let on = self.t.lang == lang;
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
            ui::surface(ui, at, &resp, P.corona, on);
            ui.painter().text(at.center(), egui::Align2::CENTER_CENTER, name, theme::semibold(15.0), P.strong);
            if on {
                ui::icon_at(ui, "Check", pos2(at.right() - 22.0, at.center().y), 15.0, P.corona);
            }
            if resp.clicked() {
                self.choose(ui.ctx(), lang);
                self.step = Step::Functions;
            }
        }
    }

    /// The switch of "Start with Windows" and its words, when there is something to ask.
    fn start_with_windows(&mut self, ui: &mut Ui) {
        let Some(mut on) = self.starts else { return };
        let t = self.t.clone();
        let name = t.t("settings.startupToggle");
        let words = ui.add(egui::Label::new(egui::RichText::new(name).size(13.0).color(P.soft)).sense(Sense::click())).on_hover_text(t.tx("Ele fica pronto perto do relógio, sem janela. Dá para mudar depois em Opções.", "It stays ready near the clock, with no window. You can change it later in Settings."));
        if words.clicked() {
            on = !on;
        }
        ui::switch(ui, &mut on, name);
        self.starts = Some(on);
    }

    /// Before installing: what is accepted by doing it.
    fn accepts(&mut self, ui: &mut Ui) {
        ui.label(egui::RichText::new(self.t.tx("Ao instalar, você aceita a", "By installing, you accept the")).size(12.0).color(P.muted));
        if ui::more(ui, self.t.tx("licença GPL", "GPL licence")).clicked() {
            self.licence = true;
        }
    }

    fn ask_remove(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let t = self.t.clone();
        let y = eclipse::words(ui, r, y, t.tx("Remover o DarkHub?", "Remove DarkHub?"), t.tx("O programa sai deste PC, com o início com o Windows. O que o Otimizador mudou continua como está, e a quarentena fica guardada: para desfazer ou recuperar, faça isso antes, dentro do DarkHub.", "The program leaves this PC, and so does its start with Windows. What the Optimizer changed stays as it is, and the quarantine is kept: to undo or restore, do so first, inside DarkHub."));
        self.row(ui, r, y + 30.0, |s, ui| {
            if ui::button(ui, t.tx("Ficar com ele", "Keep it"), true).clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            if ui::danger(ui, t.tx("Remover", "Remove"), true).clicked() {
                s.install(ui.ctx());
            }
        });
        let facts = format!("{} {}  ·  {}", t.tx("Versão", "Version"), self.had.as_deref().unwrap_or(env!("CARGO_PKG_VERSION")), engine::folder().display());
        ui.painter().text(pos2(r.center().x, r.bottom() - 58.0), egui::Align2::CENTER_CENTER, facts, theme::mono(11.0), P.muted);
    }

    fn ask(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        if self.removing {
            return self.ask_remove(ui, r, y);
        }
        let t = self.t.clone();
        let now = env!("CARGO_PKG_VERSION");
        let (line, action) = match &self.had {
            Some(v) if v == now => (t.tx("Esta versão já está neste PC. Instalar de novo repõe os arquivos dela; senhas e configurações ficam.", "This version is already on this PC. Installing again puts its files back; passwords and settings stay.").to_string(), t.tx("Instalar de novo", "Install again").to_string()),
            Some(v) if newer(v, now) => (t.tx("Este PC tem a versão {v}, mais nova que a deste instalador. Dá para voltar; senhas, configurações e registros para desfazer ficam.", "This PC has version {v}, newer than the one of this installer. You can go back; passwords, settings and undo records stay.").replace("{v}", v), t.tx("Voltar para a {v}", "Go back to {v}").replace("{v}", now)),
            Some(v) => (t.tx("Você tem a versão {v}. Senhas, configurações e registros para desfazer ficam.", "You have version {v}. Passwords, settings and undo records stay.").replace("{v}", v), t.tx("Atualizar", "Update").into()),
            None => (t.tx("Jogos, hardware, Windows, arquivos e servidores em um programa só, e cada função explicada.", "Games, hardware, Windows, files and servers in a single program, and each function explained.").into(), t.tx("Instalar", "Install").into()),
        };
        let y = eclipse::words(ui, r, y, "DarkHub", &line);
        self.row(ui, r, y + 30.0, |s, ui| {
            if ui::go(ui, "Download", &action, true).clicked() {
                s.install(ui.ctx());
            }
        });
        let mut y = y + 30.0 + 40.0;
        if self.starts.is_some() {
            self.row(ui, r, y + 6.0, |s, ui| s.start_with_windows(ui));
            y += 40.0;
        }
        self.links(ui, r, y, r.bottom() - 128.0);
        let size = if self.size > 0 { format!("{}  ·  ", t.bytes(self.size as f64)) } else { String::new() };
        let facts = format!("{} {now}  ·  {size}{}", t.tx("Versão", "Version"), engine::folder().display());
        ui.painter().text(pos2(r.center().x, r.bottom() - 58.0), egui::Align2::CENTER_CENTER, facts, theme::mono(11.0), P.muted);
        self.row(ui, r, r.bottom() - 46.0, |s, ui| s.accepts(ui));
        // in a corner, out of the way of the rest; last, so that the Tab key reaches "Install" first
        let mut corner = ui.new_child(UiBuilder::new().id_salt("language").max_rect(Rect::from_min_size(pos2(r.right() - 104.0, r.top() + 8.0), vec2(96.0, 30.0))));
        corner.horizontal(|ui| {
            for (lang, short, name) in LANGUAGES {
                let b = ui::pick(ui, self.t.lang == lang, short).on_hover_text(name);
                ui.ctx().accesskit_node_builder(b.id, |n| n.set_label(name));
                if b.clicked() {
                    self.choose(ui.ctx(), lang);
                }
            }
        });
    }

    /// Where people find DarkHub, at `at`, when it fits after `y`.
    fn links(&mut self, ui: &mut Ui, r: Rect, y: f32, at: f32) {
        if at >= y {
            self.row(ui, r, at, |_, ui| ui::links(ui));
        }
    }

    fn working(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let t = self.t.clone();
        if self.removing {
            let line = if self.progress.phase() == Phase::Checking { t.tx("Fechando o DarkHub e devolvendo os ajustes temporários", "Closing DarkHub and giving back the temporary settings") } else { t.tx("Apagando os arquivos do programa", "Deleting the files of the program") };
            eclipse::words(ui, r, y, t.tx("Removendo", "Removing"), line);
            return again_soon(ui);
        }
        let line = match self.progress.phase() {
            Phase::Checking => t.tx("Conferindo o instalador", "Checking the installer"),
            Phase::Copying => t.tx("Copiando os arquivos", "Copying the files"),
            Phase::Swapping if self.had.is_some() => t.tx("Trocando a versão anterior. Senhas e configurações ficam.", "Replacing the previous version. Passwords and settings stay."),
            Phase::Swapping => t.tx("Registrando no Windows", "Registering in Windows"),
        };
        let y = eclipse::words(ui, r, y, if self.had.is_some() { t.tx("Atualizando", "Updating") } else { t.tx("Instalando", "Installing") }, line);
        self.tour.show(ui, &t, r, y + 28.0);
        self.links(ui, r, y + 28.0 + 156.0 + 12.0, r.bottom() - 64.0);
        again_soon(ui);
    }

    fn failed(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let t = self.t.clone();
        let Step::Failed(why) = &self.step else { return };
        let (line, again) = match why {
            Failure::Files | Failure::Working if self.removing => (t.tx("Alguns arquivos do DarkHub estão em uso. Feche os navegadores e os jogos abertos e tente de novo.", "Some files of DarkHub are in use. Close the browsers and games that are open and try again.").to_string(), true),
            Failure::Damaged => (t.tx("O instalador está incompleto ou foi alterado. Baixe de novo na página do DarkHub no GitHub. Nada foi alterado neste PC.", "The installer is incomplete or was changed. Download it again from the page of DarkHub on GitHub. Nothing was changed on this PC.").to_string(), false),
            Failure::Space(n) => (t.tx("Faltam {n} no disco do Windows. Libere espaço e tente de novo. Nada foi alterado.", "{n} are missing on the drive of Windows. Free some space and try again. Nothing was changed.").replace("{n}", &t.bytes(*n as f64)), true),
            Failure::Files | Failure::Working if self.had.is_none() => (t.tx("O Windows não deixou gravar os arquivos. O antivírus pode estar segurando algum. Espere um pouco e tente de novo.", "Windows did not let the files be written. The antivirus may be holding one. Wait a little and try again.").into(), true),
            Failure::Files | Failure::Working => (t.tx("Os arquivos do DarkHub estão em uso. Feche o DarkHub, os navegadores e os jogos e tente de novo. Se continuar, reinicie o PC e abra o instalador outra vez.", "The files of DarkHub are in use. Close DarkHub, the browsers and the games and try again. If it goes on, restart the PC and open the installer once more.").into(), true),
            Failure::Code(c) => (t.tx("O instalador parou no meio (código {c}). O antivírus pode ter impedido. Tente de novo.", "The installer stopped halfway (code {c}). The antivirus may have blocked it. Try again.").replace("{c}", c), true),
            Failure::Other(e) => (e.clone(), CODE.load(std::sync::atomic::Ordering::Relaxed) != 0),
        };
        let title = if CODE.load(std::sync::atomic::Ordering::Relaxed) == 0 { t.tx("Instalado", "Installed") } else if self.removing { t.tx("Não deu para remover", "Could not remove") } else { t.tx("Não deu para instalar", "Could not install") };
        let y = eclipse::words(ui, r, y, title, &line);
        self.row(ui, r, y + 30.0, |s, ui| {
            if again && ui::go(ui, "RotateCcw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                s.install(ui.ctx());
            }
            if ui::button(ui, t.t("common.close"), true).clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        });
    }
}

/// In short and by name; each is written in itself.
const LANGUAGES: [(Lang, &str, &str); 2] = [(Lang::Pt, "PT", "Português (Brasil)"), (Lang::En, "EN", "English")];

/// Where the window begins. `nothing`: whether this person has nothing of DarkHub. Who updates, installs again or removes is
/// not asked about the functions.
fn first(updating: bool, removing: bool, had: bool, nothing: impl FnOnce() -> bool) -> Step {
    if updating { Step::Install } else if !removing && !had && nothing() { Step::Language } else { Step::Ask }
}

/// `a` is a later version than `b`: only the numbers count, "1.2.0-beta.1" is 1.2.0.
fn newer(a: &str, b: &str) -> bool {
    let n = |v: &str| v.split(['-', '+']).next().unwrap_or_default().split('.').map(|p| p.trim().parse::<u32>().unwrap_or(0)).chain([0; 3]).take(3).collect::<Vec<_>>();
    n(a) > n(b)
}

/// How far it is, seen again in a moment. With nothing that moves, only the number changes: twice a second is enough.
fn again_soon(ui: &Ui) {
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(if motion::full(ui.ctx()) { 120 } else { 500 }));
}

impl eframe::App for Setup {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        P.bg.to_normalized_gamma_f32()
    }

    /// The version that stayed opens again, whatever closed this window: it closed itself for the update.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        let gave_up = matches!(self.step, Step::Wait | Step::Failed(_)) && self.shot.is_none();
        if gave_up && !self.removing && self.open && self.had.is_some() && engine::folder().join("DarkHub.exe").exists() {
            let _ = std::process::Command::new(engine::folder().join("DarkHub.exe")).spawn();
        }
    }

    /// Here and not in `ui`, which a minimized window does not get: DarkHub would open only when it comes back.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        // the setup is working and would go on by itself: the window stays and says how far it is
        if matches!(self.step, Step::Install | Step::Open) && ctx.input(|i| i.viewport().close_requested()) && self.shot.is_none() && (self.installing.running() || self.opening.running()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ui::set_words(&ctx, &self.t);
        ui.painter().rect_filled(ctx.content_rect(), 0.0, P.bg);
        let bare = egui::Frame::new().fill(P.bg);
        let mut buttons = vec![("Minus", self.t.t("window.minimize"), ViewportCommand::Minimized(true))];
        if !matches!(self.step, Step::Install | Step::Open) {
            buttons.insert(0, ("X", self.t.t("window.close"), ViewportCommand::Close));
        }
        egui::Panel::top("title").exact_size(40.0).show_separator_line(false).resizable(false).frame(bare).show(ui, |ui| eclipse::title_bar(ui, env!("CARGO_PKG_VERSION"), false, &buttons));
        egui::CentralPanel::default().frame(bare).show(ui, |ui| {
            let r = ui.available_rect_before_wrap();
            self.scene(ui, r);
        });
        if self.licence {
            let r = ui::modal(&ctx, Id::unique("licence")).show(&ctx, |ui| {
                ui.set_width(620.0);
                ui::title(ui, self.t.tx("Licença", "Licence"), "");
                // in lines of its own in the files: here the width says where they end
                let flow = |s: &str| s.replace("\r\n", "\n").replace("\n\n", "\0").replace('\n', " ").replace('\0', "\n\n");
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| ui.label(flow(concat!(include_str!("../../../NOTICE"), "\n\n", include_str!("../../../LICENSE")))));
                ui.add_space(10.0);
                ui::button(ui, self.t.t("common.close"), true).clicked()
            });
            if r.inner || r.should_close() {
                self.licence = false;
            }
        }
        if let Some((_, file)) = &self.shot {
            ctx.request_repaint();
            if !self.asked && ctx.input(|i| i.time) > 1.5 {
                self.asked = true;
                let (file, ctx2) = (file.clone(), ctx.clone());
                ctx.request_screenshot(move |i| {
                    if let Err(e) = image::save_buffer(&file, i.as_raw(), i.width() as u32, i.height() as u32, image::ColorType::Rgba8) {
                        eprintln!("{e}");
                    }
                    ctx2.send_viewport_cmd(ViewportCommand::Close);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App;
    use std::time::Duration;

    fn setup(ctx: &egui::Context, level: motion::Level) -> Setup {
        egui_extras::install_image_loaders(ctx);
        theme::install(ctx);
        motion::set(ctx, level);
        Setup {
            t: I18n::new(Lang::En), removing: false, step: Step::Install, window: 0, had: None, size: 0, open: false, progress: Default::default(), installing: Default::default(),
            asking: Default::default(), opening: Default::default(), tour: Default::default(), licence: false, starts: None, started: false, no_start: false,
            newcomer: false, on: Preset::Recommended.on(true), eleven: true, picked: false, no_choices: false, shot: None, asked: false,
        }
    }

    /// Without a graphics driver each picture costs the processor what the copy needs.
    #[test]
    fn it_draws_little_when_nothing_moves() {
        for (level, least, most) in [(motion::Level::Fades, 400, 500), (motion::Level::Full, 0, 34)] {
            let ctx = egui::Context::default();
            let mut s = setup(&ctx, level);
            let mut wait = Duration::ZERO;
            for n in 0..90 {
                let input = egui::RawInput { time: Some(f64::from(n) / 30.0), screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, window::SIZE.into())), ..Default::default() };
                s.progress.set(Phase::Copying, n as f32 / 100.0);
                let mut o = ctx.run_ui(input, |ui| s.ui(ui, &mut eframe::Frame::_new_kittest()));
                o.textures_delta.clear();
                wait = o.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            }
            assert!((least..=most).contains(&wait.as_millis()), "{wait:?}");
        }
    }

    #[test]
    fn an_older_installer_says_so() {
        assert!(newer("1.10.0", "1.9.9") && newer("2", "1.2.0") && !newer("1.2.0", "1.2.0") && !newer("1.1.2", "1.2.0") && !newer("1.2.0-beta.1", "1.2.0") && !newer("", "1.0.0"));
    }

    /// One picture, and what a screen reader finds in it.
    fn frame(ctx: &egui::Context, s: &mut Setup, size: [f32; 2], events: Vec<egui::Event>) -> Vec<egui::accesskit::Node> {
        let time = Some(ctx.cumulative_pass_nr() as f64 / 10.0);
        let input = egui::RawInput { time, events, screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size.into())), ..Default::default() };
        let mut o = ctx.run_ui(input, |ui| s.ui(ui, &mut eframe::Frame::_new_kittest()));
        o.textures_delta.clear();
        o.platform_output.accesskit_update.map(|u| u.nodes.into_iter().map(|n| n.1).collect()).unwrap_or_default()
    }
    /// The window at a scene, with nothing running.
    fn at(step: Step, newcomer: bool, size: [f32; 2]) -> (egui::Context, Setup) {
        let ctx = egui::Context::default();
        let mut s = setup(&ctx, motion::Level::Off);
        ctx.enable_accesskit();
        (s.step, s.newcomer) = (step, newcomer);
        frame(&ctx, &mut s, size, vec![]);
        (ctx, s)
    }
    fn find(ctx: &egui::Context, s: &mut Setup, size: [f32; 2], name: &str) -> Option<egui::accesskit::Node> {
        let all = frame(ctx, s, size, vec![]);
        // a button or a switch first: the words of a card are only its value
        all.iter().find(|n| n.label() == Some(name)).or_else(|| all.iter().find(|n| n.value() == Some(name))).cloned()
    }
    /// With the mouse, in the middle of what has that name.
    fn click(ctx: &egui::Context, s: &mut Setup, size: [f32; 2], name: &str) {
        let b = find(ctx, s, size, name).unwrap_or_else(|| panic!("no {name}")).bounds().unwrap();
        let pos = pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(ctx, s, size, vec![egui::Event::PointerMoved(pos), button(true)]);
        frame(ctx, s, size, vec![button(false)]);
    }
    const USUAL: [f32; 2] = window::SIZE;
    /// Every card at once, with nothing to scroll.
    const TALL: [f32; 2] = [1366.0, 2600.0];

    #[test]
    fn the_language_changes_the_texts_and_goes_on() {
        let (ctx, mut s) = at(Step::Language, true, USUAL);
        click(&ctx, &mut s, USUAL, "Português (Brasil)");
        assert!(matches!(s.step, Step::Functions) && s.picked && s.code() == "pt-BR");
        assert!(find(&ctx, &mut s, USUAL, "Instalar").is_some() && find(&ctx, &mut s, USUAL, "Install").is_none());
        // back and forth: what was chosen stays
        click(&ctx, &mut s, USUAL, "Tudo");
        click(&ctx, &mut s, USUAL, "Voltar");
        assert!(matches!(s.step, Step::Language));
        click(&ctx, &mut s, USUAL, "English");
        assert!(s.code() == "en-US" && Preset::of(&s.on, true) == Some(Preset::All));
        assert!(find(&ctx, &mut s, USUAL, "Install").is_some());
    }

    #[test]
    fn the_shortcuts_set_the_switches_and_the_marked_one_follows() {
        let (ctx, mut s) = at(Step::Functions, true, TALL);
        let t = s.t.clone();
        let marked = |s: &mut Setup| Preset::ALL.into_iter().filter(|p| find(&ctx, s, TALL, p.name().of(&t)).unwrap().is_selected() == Some(true)).collect::<Vec<_>>();
        assert_eq!(marked(&mut s), [Preset::Recommended]);
        for p in [Preset::All, Preset::Minimal, Preset::Recommended] {
            click(&ctx, &mut s, TALL, p.name().of(&t));
            assert_eq!(s.on, p.on(true));
            assert_eq!(marked(&mut s), [p]);
        }
        click(&ctx, &mut s, TALL, "Instant replay");
        assert!(s.on["clips"]);
        assert!(marked(&mut s).is_empty());
    }

    #[test]
    fn the_fans_bring_their_driver() {
        let (ctx, mut s) = at(Step::Functions, true, TALL);
        click(&ctx, &mut s, TALL, "Fans");
        assert!(s.on[choices::FANS] && s.on[choices::DRIVER]);
        click(&ctx, &mut s, TALL, "Driver of the sensors (PawnIO)");
        assert!(!s.on[choices::FANS] && !s.on[choices::DRIVER]);
    }

    #[test]
    fn only_who_has_nothing_is_asked_about_the_functions() {
        assert!(matches!(first(false, false, false, || true), Step::Language));
        for (removing, had, nothing) in [(false, true, true), (false, false, false), (true, false, true)] {
            assert!(matches!(first(false, removing, had, || nothing), Step::Ask));
        }
        let (ctx, mut s) = at(Step::Ask, false, USUAL);
        assert!(find(&ctx, &mut s, USUAL, "Recommended").is_none());
        // the language changes where the person is
        click(&ctx, &mut s, USUAL, "Português (Brasil)");
        assert!(matches!(s.step, Step::Ask) && s.picked && find(&ctx, &mut s, USUAL, "Instalar").is_some());
        assert!(find(&ctx, &mut s, USUAL, "Recomendado").is_none());
    }

    #[test]
    fn an_update_begins_by_itself() {
        assert!(matches!(first(true, false, false, || unreachable!("nothing is looked at")), Step::Install));
        assert!(matches!(first(true, false, true, || true), Step::Install));
    }

    #[test]
    fn every_card_fits_the_smallest_window() {
        for lang in [Lang::Pt, Lang::En] {
            for eleven in [true, false] {
                // the least width of the window; tall, so that every card is drawn
                for size in [[960.0, 540.0], [960.0, 3200.0]] {
                    let (ctx, mut s) = at(Step::Functions, true, size);
                    (s.t.lang, s.eleven) = (lang, eleven);
                    let all = frame(&ctx, &mut s, size, vec![]);
                    for f in &choices::FEATURES {
                        let name = f.name.of(&s.t);
                        assert!(all.iter().any(|n| n.label() == Some(name) || n.value() == Some(name)), "{name}");
                        // the name begins after its icon; what it does begins under the icon
                        let left = |text: &str| all.iter().filter(|n| n.role() == egui::accesskit::Role::Label && n.value() == Some(text)).filter_map(|n| n.bounds()).map(|b| b.x0).next();
                        if let (Some(a), Some(b)) = (left(name), left(f.what.of(&s.t))) {
                            assert!(a >= b + 34.0, "{name} is over its icon");
                        } else {
                            assert!(size[1] < 1000.0, "{name} has no words");
                        }
                    }
                    for n in all.iter().filter(|n| n.label().is_some() || n.value().is_some()) {
                        let Some(b) = n.bounds() else { continue };
                        assert!(b.x0 >= 0.0 && b.x1 <= 960.0, "{:?} {:?} {b:?}", n.label(), n.value());
                    }
                }
            }
        }
    }

    /// A minimized window gets `logic` and no `ui`.
    #[test]
    fn it_ends_minimised_too() {
        let ctx = egui::Context::default();
        let mut s = setup(&ctx, motion::Level::Fades);
        let closing = |s: &mut Setup, by_the_person: bool| {
            let mut input = egui::RawInput::default();
            if by_the_person {
                input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            }
            ctx.run_logic(&input, |ctx| s.logic(ctx, &mut eframe::Frame::_new_kittest())).viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
        };
        let (end, wait) = std::sync::mpsc::channel::<()>();
        s.installing.start(&ctx, move || {
            let _ = wait.recv();
            Ok((true, true))
        });
        assert!(closing(&mut s, false).is_empty());
        assert_eq!(closing(&mut s, true), [ViewportCommand::CancelClose]);
        end.send(()).unwrap();
        let mut last = vec![];
        for _ in 0..200 {
            last = closing(&mut s, false);
            if !last.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(last, [ViewportCommand::Close]);
    }
}
