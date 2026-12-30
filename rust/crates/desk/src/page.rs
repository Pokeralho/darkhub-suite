//! The page: what is on the desktop, how it moves, what Windows takes from the theme, and whether it works on this PC.
use crate::engine::{self, Seen};
use crate::mine;
use crate::pictures::{self, Album, Found};
use desk_model::files::{Border, Check, Config, Corners, Frames, Mode, Show, Why};
use desk_model::shell::Layout;
use desk_model::{ELEVEN, OLDEST};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Background, Cx, motion};
use eframe::egui::{self, Color32, Context, FontId, Label, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ECLIPSE: &str = "pokeralho.eclipse";
/// The tone of it without red.
const IVORY: &str = "ivory";
/// How many of the Wallpaper Engine are shown before asking for more.
const SOME: usize = 12;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Tab {
    #[default]
    Wallpaper,
    Style,
    Bars,
    Windows,
    Test,
}

#[derive(Default)]
pub struct Page {
    /// `None`: not read yet.
    config: Option<Config>,
    load: Job<(Config, u32)>,
    build: u32,
    tab: Tab,
    work: Job<Result<(), String>>,
    /// Changed while the last change was still being made.
    again: bool,
    /// Changed by something that is still held: it goes to the desktop when it is let go.
    held: bool,
    /// The set of widgets that is being changed.
    profile: String,
    error: Option<String>,
    /// Whether it opens with Windows, to be written with the next change.
    startup: Option<bool>,
    seen: Option<Seen>,
    look: Job<Seen>,
    looked: Option<Instant>,
    found: Option<Vec<Found>>,
    find: Job<Vec<Found>>,
    all: bool,
    album: Album,
    ask: Ask<PathBuf>,
    folder: Ask<PathBuf>,
    /// The programs with a window now, to leave one as it is.
    open: Job<Vec<String>>,
    programs: Vec<String>,
    /// Another page to go to.
    go: Option<&'static str>,
    /// Our explorer, being opened.
    files: Job<Result<(), String>>,
    /// The look that is running began after the last change was saved: what it read counts.
    fresh: bool,
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &Context) {
        self.load.start(ctx, || (engine::load(), engine::build()));
        std::thread::spawn(engine::wake);
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "wallpaper" => Tab::Wallpaper,
            "style" => Tab::Style,
            "bars" => Tab::Bars,
            "windows" => Tab::Windows,
            "test" => Tab::Test,
            _ => return,
        };
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.config.as_ref()?.on.then(|| (t.tx("Ligado", "On").into(), P.ok))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        Some(Background { on: self.config.as_ref()?.on, line: t.tx("Barra, dock, widgets e papel de parede do tema. Continuam com o DarkHub fechado e somem durante os jogos.", "Bar, dock, widgets and wallpaper of the theme. They go on with DarkHub closed and leave during games.").into() })
    }
    fn set_background(&mut self, on: bool, ctx: &Context) {
        if let Some(mut c) = self.config.clone().filter(|c| c.on != on) {
            self.turn(&mut c, on);
            self.config = Some(c);
            self.apply(ctx);
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.news(&ctx);
        let old = self.build != 0 && self.build < ELEVEN;
        ui::head(ui, t, |ui| {
            if old {
                ui::badge(ui, t.tx("Experimental no Windows 10", "Experimental on Windows 10"), P.warn).on_hover_text(t.tx("Feito para o Windows 10 pela documentação da Microsoft, sem ter sido testado nele. O autoteste confere cada parte antes de deixar ligada.", "Made for Windows 10 from the documentation of Microsoft, without being tested on it. The self-test checks each part before leaving it on."));
            }
        });
        let Some(mut c) = self.config.clone() else {
            ui::waiting(ui, t, None, 3, 120.0);
            return;
        };
        if self.build != 0 && self.build < OLDEST {
            return ui::empty(ui, "Palette", t.tx("Precisa do Windows 10 2004 ou mais novo", "Needs Windows 10 2004 or later"), t.tx("Atualize o Windows para usar esta página.", "Update Windows to use this page."), |_| {});
        }
        // the button changes `c` as everything else on the page does: a change made to `self.config` here would be undone below
        self.hero(ui, t, &mut c);
        ui.add_space(10.0);
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Wallpaper, "Image", t.tx("Papel de parede", "Wallpaper")), (Tab::Style, "Palette", t.tx("Estilo", "Style")), (Tab::Bars, "LayoutGrid", t.tx("Barra e widgets", "Bar and widgets")), (Tab::Windows, "AppWindow", t.tx("Windows no tom do tema", "Windows in the tone of the theme")), (Tab::Test, "ShieldCheck", t.tx("Autoteste", "Self-test"))]);
        ui.add_space(8.0);
        match self.tab {
            Tab::Wallpaper => self.wallpaper(ui, t, &mut c),
            Tab::Style => mine::style(ui, t, &mut c),
            Tab::Bars => self.bars(ui, t, &mut c),
            Tab::Windows => {
                self.windows(ui, t, &mut c);
                *cx.go = self.go.take().or(cx.go.take());
            }
            Tab::Test => self.test(ui, t, &c),
        }
        if self.config.as_ref() != Some(&c) {
            // what is being read now is of before
            (self.config, self.held, self.fresh) = (Some(c), true, false);
        }
        if self.held && !ctx.input(|i| i.pointer.any_down()) {
            self.held = false;
            self.apply(&ctx);
        }
        self.album.tick(&ctx);
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

impl Page {
    fn news(&mut self, ctx: &Context) {
        if self.config.is_none() && !self.load.running() {
            self.load.start(ctx, || (engine::load(), engine::build()));
        }
        if let Some(r) = self.load.poll() {
            let (c, build) = r.unwrap_or_default();
            (self.config, self.build) = (Some(c), build);
        }
        if let Some(r) = self.work.poll() {
            self.error = r.unwrap_or_else(|()| Err("stopped".into())).err();
            self.looked = None;
            if std::mem::take(&mut self.again) {
                self.apply(ctx);
            }
        }
        if let Some(Ok(s)) = self.look.poll() {
            // the bar itself has a way back to the one of Windows, and a shortcut too
            if self.fresh && let Some(c) = &s.config {
                self.config = Some(c.clone());
            }
            self.seen = Some(s);
        }
        if !self.look.running() && self.looked.is_none_or(|t| t.elapsed() > Duration::from_millis(950)) {
            self.looked = Some(Instant::now());
            self.fresh = !self.work.running() && !self.held;
            let before = self.seen.clone();
            self.look.start(ctx, move || engine::look(before.as_ref()));
        }
        if self.found.is_none() && !self.find.running() {
            self.find.start(ctx, pictures::wallpaper_engine);
        }
        if let Some(r) = self.find.poll() {
            self.found = Some(r.unwrap_or_default());
        }
        if let Some(f) = self.ask.poll() && let Some(c) = &mut self.config {
            c.video = Some(f);
            self.apply(ctx);
        }
        if let Some(f) = self.folder.poll() && let Some(c) = &mut self.config && !c.projects.contains(&f) {
            c.projects.push(f);
            self.apply(ctx);
        }
    }
    fn apply(&mut self, ctx: &Context) {
        if cfg!(test) {
            return; // the desktop of who runs the tests is left alone
        }
        self.fresh = false;
        if self.work.running() {
            self.again = true;
        } else if let Some(c) = self.config.clone() {
            self.error = None;
            let startup = self.startup.take();
            self.work.start(ctx, move || {
                engine::apply(&c)?;
                startup.map_or(Ok(()), engine::set_with_windows)
            });
        }
    }
    /// Turning it on also opens it with Windows, as anybody expects of a desktop; there is a switch for that too.
    fn turn(&mut self, c: &mut Config, on: bool) {
        (c.on, c.startup) = (on, on);
        self.startup = Some(on);
    }

    /// What is on the desktop, how it is, and the big button.
    fn hero(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let seen = self.seen.clone().unwrap_or_default();
        // the picture made for this monitor, or the one that came with the theme
        let picture = seen.state.picture.clone().filter(|_| seen.alive && c.on && c.video.is_some()).or_else(|| if c.video.is_none() { engine::preview(&c.theme, &c.tone) } else { self.found.iter().flatten().find(|f| Some(&f.video) == c.video.as_ref()).and_then(|f| f.picture.clone()) });
        ui::card(ui, |ui| {
            let wide = ui.available_width();
            let w = if wide > 720.0 { (wide * 0.46).min(520.0) } else { wide };
            let size = vec2(w, w * 9.0 / 16.0);
            let small = c.video.is_none() && mine::changed(c);
            let as_it = c.clone();
            let frame = |ui: &mut Ui, page: &mut Self| {
                if small {
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    mine::mini(ui, r, &as_it, if page.profile.is_empty() { "code" } else { &page.profile });
                    ui.painter().rect_stroke(r, 10.0, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
                } else {
                    page.frame(ui, picture.as_deref(), size);
                }
            };
            let mut words = |ui: &mut Ui, page: &mut Self| {
                ui.label(RichText::new(title(t, c)).font(theme::display(22.0)).color(P.strong));
                let (line, color) = status(t, c, &seen, page.work.running());
                ui.add(Label::new(RichText::new(line).size(13.5).color(color)).wrap());
                if let Some(p) = seen.state.baking.filter(|_| seen.alive) {
                    ui.add_space(4.0);
                    if p > 0.0 { ui::bar(ui, p, P.corona, 220.0) } else { _ = ui::spinner(ui) }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 26.0;
                    let cost = seen.cost.filter(|_| c.on);
                    fact(ui, t.tx("Processador", "Processor"), &cost.map_or("--".into(), |x| format!("{} %", t.num(f64::from(x.0), 1))));
                    fact(ui, t.tx("Memória", "Memory"), &cost.map_or("--".into(), |x| t.bytes(x.1 as f64)));
                });
                ui.add_space(14.0);
                if c.on {
                    if ui::stop(ui, t.tx("Desligar e devolver o Windows", "Turn off and give Windows back")).clicked() {
                        page.turn(c, false);
                    }
                } else if ui::play(ui, t.tx("Ligar na área de trabalho", "Put it on the desktop"), !page.work.running()).clicked() {
                    page.turn(c, true);
                }
            };
            if wide > 720.0 {
                ui.horizontal_top(|ui| {
                    frame(ui, self);
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add_space(10.0);
                        words(ui, self);
                    });
                });
            } else {
                frame(ui, self);
                ui.add_space(8.0);
                words(ui, self);
            }
        });
        if seen.state.spotlight && !c.on {
            ui.add_space(8.0);
            ui::notice(ui, P.warn, t.tx("A imagem voltou, mas a troca diária do Destaque do Windows só você pode religar: Personalizar o plano de fundo, Destaque do Windows.", "The picture is back, but only you can turn the daily change of Windows Spotlight on again: Personalize your background, Windows spotlight."));
            ui.add_space(4.0);
            if ui::act(ui, "Settings", t.tx("Abrir a tela de fundo do Windows", "Open the background settings of Windows"), true).clicked() {
                dh_core::sys::open_settings("ms-settings:personalization-background");
            }
        }
        let shown = self.error.clone().map(|e| (P.bad, plain(t, &e))).or_else(|| c.on.then(|| trouble(t, &seen)).flatten());
        if let Some((color, text)) = shown {
            ui.add_space(8.0);
            ui::notice(ui, color, &text);
        }
    }
    fn frame(&mut self, ui: &mut Ui, picture: Option<&Path>, size: egui::Vec2) {
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        self.paint(ui, r, picture, 10.0);
        ui.painter().rect_stroke(r, 10.0, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    }
    /// The picture fills `r` without stretching; without one, the icon of the page.
    fn paint(&mut self, ui: &Ui, r: Rect, picture: Option<&Path>, round: f32) {
        ui.painter().rect_filled(r, round, P.bg);
        match picture.and_then(|p| self.album.get(p)) {
            Some(x) => {
                let s = x.resolution_vec2();
                let [w, h] = desk_model::rules::fill([s.x as u32, s.y as u32], [r.width() as u32, r.height() as u32]);
                let uv = Rect::from_min_max(pos2((1.0 - w) / 2.0, (1.0 - h) / 2.0), pos2((1.0 + w) / 2.0, (1.0 + h) / 2.0));
                egui::Image::new(x).uv(uv).corner_radius(round).paint_at(ui, r);
            }
            None => ui::icon_at(ui, "Film", r.center(), 26.0, P.faint),
        }
    }

    fn wallpaper(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let found = self.found.clone().unwrap_or_default();
        let mine = c.video.clone().filter(|v| !found.iter().any(|f| f.video == *v));
        ui::section(ui, t.tx("O que aparece", "What is shown"));
        ui.add_space(4.0);
        ui.scope(|ui| {
            ui.set_max_width(860.0); // three pictures, not three posters
            let tones = [("", t.tx("Eclipse vermelho", "Red Eclipse"), t.tx("A íris do DarkHub", "The iris of DarkHub")), (IVORY, t.tx("Eclipse marfim", "Ivory Eclipse"), t.tx("Tudo claro, sem vermelho", "All light, with no red"))];
            ui::grid(ui, 200.0, 3, |ui, n| {
                if let Some((tone, name, line)) = tones.get(n) {
                    let p = engine::preview(ECLIPSE, tone);
                    if self.shot(ui, name, line, p.as_deref(), c.video.is_none() && c.tone == *tone) {
                        (c.theme, c.tone, c.video) = (ECLIPSE.into(), (*tone).into(), None);
                    }
                } else {
                    let name = mine.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
                    let picture = self.seen.as_ref().filter(|_| mine.is_some()).and_then(|s| s.state.picture.clone());
                    if self.shot(ui, t.tx("Seu vídeo ou GIF", "Your video or GIF"), name.as_deref().unwrap_or(t.tx("Escolher um arquivo deste PC", "Choose a file of this PC")), picture.as_deref(), mine.is_some()) {
                        self.ask.open(ui.ctx(), |d| d.add_filter("Video", &["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "gif"]).pick_file());
                    }
                }
            });
        });
        if !found.is_empty() {
            ui.add_space(14.0);
            ui::section(ui, t.tx("Vídeos do Wallpaper Engine neste PC", "Videos of Wallpaper Engine on this PC"));
            ui::help(ui, t.tx("Tocam direto da pasta dele, sem abrir o Wallpaper Engine. As cenas dele não entram: usam um formato fechado.", "They play from its own folder, without opening Wallpaper Engine. Its scenes are left out: they use a closed format."));
            ui.add_space(4.0);
            let n = if self.all { found.len() } else { found.len().min(SOME) };
            ui::grid(ui, 180.0, n, |ui, n| {
                let f = &found[n];
                if self.shot(ui, &f.title, "", f.picture.as_deref(), c.video.as_ref() == Some(&f.video)) {
                    c.video = Some(f.video.clone());
                }
            });
            if n < found.len() && ui::small(ui, t.tx("Mostrar todos os {n}", "Show all {n}").replace("{n}", &found.len().to_string())).clicked() {
                self.all = true;
            }
        }
        ui.add_space(16.0);
        ui::section(ui, t.tx("Como se mexe", "How it moves"));
        ui.add_space(4.0);
        ui::card(ui, |ui| {
            let own = c.video.is_some();
            let (name, help) = match c.mode {
                Mode::Still => (t.tx("Imagem parada", "Still picture"), t.tx("Só a imagem, com o Windows cuidando dela. Não gasta nada.", "Only the picture, with Windows taking care of it. It uses nothing.")),
                _ if own => (t.tx("Vídeo em repetição", "Repeating video"), t.tx("Sem som, decodificado pela placa de vídeo.", "Without sound, decoded by the graphics card.")),
                Mode::Auto => (t.tx("Automático", "Automatic"), t.tx("Desenha ao vivo em placa de vídeo dedicada e toca um vídeo pronto nas outras.", "Draws live on a dedicated graphics card and plays a ready video on the others.")),
                Mode::Live => (t.tx("Ao vivo", "Live"), t.tx("Desenhado na hora: o relógio anda e a imagem pode reagir ao som.", "Drawn on the spot: the clock goes round and the picture can answer to the sound.")),
                Mode::Baked => (t.tx("Vídeo pronto", "Ready video"), t.tx("O desenho vira um vídeo uma vez, neste PC. Mais leve em placa fraca; o relógio fica parado.", "The drawing becomes a video once, on this PC. Lighter on a weak card; the clock stands still.")),
            };
            ui::setting(ui, "Sparkles", name, help, |ui| {
                // added from the right
                ui::choice(ui, &mut c.mode, Mode::Still, t.tx("Parado", "Still"));
                if own {
                    if ui::pick(ui, c.mode != Mode::Still, t.tx("Em movimento", "Moving")).clicked() {
                        c.mode = Mode::Auto;
                    }
                } else {
                    ui::choice(ui, &mut c.mode, Mode::Baked, t.tx("Vídeo", "Video"));
                    ui::choice(ui, &mut c.mode, Mode::Live, t.tx("Ao vivo", "Live"));
                    ui::choice(ui, &mut c.mode, Mode::Auto, t.tx("Automático", "Automatic"));
                }
            });
            if c.mode != Mode::Still {
                if !own {
                    ui.add_space(6.0);
                    let name = t.tx("Reagir ao som do PC", "Answer to the sound of the PC");
                    ui::setting(ui, "Music", name, t.tx("Cada linha em volta da marca segue uma faixa do som, do grave ao agudo. Ele é medido na hora e esquecido, nada é gravado. Vale para o desenho ao vivo.", "Each line around the mark follows its own part of the sound, from low to high. It is measured and forgotten, nothing is recorded. For the live drawing."), |ui| ui::switch(ui, &mut c.music, name));
                }
                ui.add_space(6.0);
                let name = t.tx("Continuar na bateria", "Go on with the battery");
                ui::setting(ui, "Battery", name, t.tx("Desligado, a imagem para quando o notebook sai da tomada.", "Off, the picture stops when the laptop is unplugged."), |ui| ui::switch(ui, &mut c.battery, name));
            }
            ui.add_space(6.0);
            let name = t.tx("Abrir com o Windows", "Open with Windows");
            let mut on = self.seen.as_ref().is_some_and(|s| s.with_windows);
            let r = ui::setting(ui, "Rocket", name, t.tx("Começa junto com a sua entrada, com a barra do Windows já fora da tela. Segure Shift ao entrar para começar sem ele.", "It starts together with your sign-in, with the bar of Windows already off the screen. Hold Shift while signing in to start without it."), |ui| ui.add_enabled_ui(c.on, |ui| ui::switch(ui, &mut on, name)).inner);
            if r.changed() && !self.work.running() {
                (c.startup, self.startup) = (on, Some(on));
                if let Some(s) = &mut self.seen {
                    s.with_windows = on;
                }
            }
        });
    }
    fn bars(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        ui::section(ui, t.tx("Barra de tarefas", "Taskbar"));
        ui.add_space(4.0);
        let all = [
            (Layout::Theme, t.tx("Barra e dock", "Bar and dock"), t.tx("Como no macOS, com o desenho do Eclipse", "As on macOS, in the drawing of Eclipse")),
            (Layout::Single, t.tx("Uma barra só", "One bar"), t.tx("Tudo na mesma barra, como no KDE", "Everything on the same bar, as on KDE")),
            (Layout::Dock, t.tx("Só a dock", "Only the dock"), t.tx("Sem barra nenhuma em cima", "With no bar at the top")),
            (Layout::Windows, t.tx("A do Windows", "The one of Windows"), t.tx("Deixa a barra de tarefas como está", "Leaves the taskbar as it is")),
        ];
        ui.scope(|ui| {
            ui.set_max_width(820.0);
            ui::grid(ui, 200.0, all.len(), |ui, n| {
                let (l, name, line) = all[n];
                let as_it = Config { bars: l, ..c.clone() };
                if mine::card(ui, &as_it, name, line, c.bars == l) {
                    c.bars = l;
                }
            });
        });
        if c.bars != Layout::Windows {
            ui.add_space(6.0);
            ui::help(ui, t.tx("Ctrl + Alt + Shift + D devolve a barra do Windows na hora. Ela também volta sozinha se a nossa fechar por qualquer motivo.", "Ctrl + Alt + Shift + D gives the bar of Windows back at once. It also comes back by itself if ours closes for any reason."));
            ui.add_space(6.0);
            ui::card(ui, |ui| {
                if matches!(c.bars, Layout::Theme | Layout::Dock) {
                    let name = t.tx("Esconder a dock", "Hide the dock");
                    ui::setting(ui, "ChevronDown", name, t.tx("Sai quando uma janela precisa do lugar e volta com o mouse na borda de baixo.", "It leaves when a window needs its place and comes back with the mouse at the bottom edge."), |ui| ui::switch(ui, &mut c.dock_hides, name));
                    ui.add_space(8.0);
                }
                let name = t.tx("Menu Iniciar do DarkHub", "Start menu of DarkHub");
                ui::setting(ui, "Search", name, t.tx("Abre em cima da dock, pelo botão e pela tecla Windows, com busca de programas e ajustes. Desligado, abre o do Windows. Com um programa de administrador na frente, a tecla ainda abre o do Windows.", "It opens over the dock, with the button and with the Windows key, and looks for programs and settings. Off, the one of Windows opens. With a program of an administrator in front, the key still opens the one of Windows."), |ui| ui::switch(ui, &mut c.start, name));
                ui.add_space(8.0);
                let name = t.tx("Ícones no tom do tema", "Icons in the tone of the theme");
                ui::setting(ui, "Palette", name, t.tx("Todos os programas na mesma cor. Desligado, cada um fica com o ícone de sempre.", "Every program in the same colour. Off, each one keeps its own icon."), |ui| ui::switch(ui, &mut c.tinted, name));
            });
        }
        if c.bars != Layout::Windows {
            mine::bars(ui, t, c);
        }
        ui.add_space(16.0);
        ui::section(ui, t.tx("Widgets na área de trabalho", "Widgets on the desktop"));
        ui.add_space(4.0);
        ui::card(ui, |ui| {
            let name = t.tx("Mostrar os widgets", "Show the widgets");
            ui::setting(ui, "LayoutGrid", name, t.tx("Código: repositórios, portas, PC e copiados. Jogo: biblioteca, última sessão e placa de vídeo. Foco: só o relógio e a música.", "Code: repositories, ports, PC and copied texts. Play: library, last session and graphics card. Focus: only the clock and the music."), |ui| ui::switch(ui, &mut c.widgets, name));
            if !c.widgets {
                return;
            }
            ui.add_space(8.0);
            let name = t.tx("Manter os ícones da área de trabalho", "Keep the icons of the desktop");
            ui::setting(ui, "Monitor", name, t.tx("Desligado, eles somem enquanto os widgets estiverem lá. Nenhum arquivo muda de lugar.", "Off, they are out of sight while the widgets are there. No file is moved."), |ui| ui::switch(ui, &mut c.icons, name));
            ui.add_space(8.0);
            let line = if c.projects.is_empty() { t.tx("Procura nas pastas mais comuns. Escolha as suas para ser exato.", "It looks in the most common folders. Choose yours to be exact.") } else { t.tx("O widget de repositórios olha só estas pastas.", "The widget of repositories looks only at these folders.") };
            ui::setting(ui, "Folder", t.tx("Pastas dos projetos", "Folders of projects"), line, |ui| {
                if ui::small(ui, t.tx("Adicionar pasta", "Add a folder")).clicked() {
                    self.folder.open(ui.ctx(), |d| d.pick_folder());
                }
            });
            let mut gone = None;
            for (n, p) in c.projects.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(34.0);
                    ui.add(Label::new(RichText::new(p.to_string_lossy()).font(theme::mono(12.0)).color(P.muted)).truncate());
                    if ui::small(ui, t.tx("Tirar", "Remove")).clicked() {
                        gone = Some(n);
                    }
                });
            }
            if let Some(n) = gone {
                c.projects.remove(n);
            }
        });
        if c.widgets {
            ui.add_space(8.0);
            mine::widgets(ui, t, c, &mut self.profile);
        }
        if !c.on {
            ui.add_space(8.0);
            ui::notice(ui, P.muted, t.tx("Vale quando você ligar a área de trabalho.", "It counts when you turn the desktop on."));
        }
    }
    /// Something to put on the desktop, by its picture.
    fn shot(&mut self, ui: &mut Ui, name: &str, line: &str, picture: Option<&Path>, on: bool) -> bool {
        motion::staged(ui, |ui| {
            let w = ui.available_width();
            let tall = if line.is_empty() { 34.0 } else { 52.0 };
            let (r, resp) = ui.allocate_exact_size(vec2(w, w * 9.0 / 16.0 + tall), Sense::click());
            let enabled = ui.is_enabled();
            resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, if line.is_empty() { name.to_string() } else { format!("{name}. {line}") }));
            if !ui.is_rect_visible(r) {
                return false;
            }
            let hot = ui::surface(ui, r, &resp, P.corona, on);
            let at = Rect::from_min_size(r.min + vec2(5.0, 5.0), vec2(w - 10.0, (w - 10.0) * 9.0 / 16.0));
            self.paint(ui, at, picture, 8.0);
            let a = ui::text_in(ui, name, theme::medium(13.0), P.strong, w - 24.0, 1);
            ui.painter().galley(pos2(r.left() + 12.0, at.bottom() + 7.0), a, P.strong);
            if !line.is_empty() {
                let b = ui::text_in(ui, line, FontId::proportional(12.0), ui::quiet(hot), w - 24.0, 1);
                ui.painter().galley(pos2(r.left() + 12.0, at.bottom() + 26.0), b, P.muted);
            }
            if on {
                let c = at.right_top() + vec2(-15.0, 15.0);
                ui.painter().circle_filled(c, 10.0, P.corona);
                ui::icon_at(ui, "Check", c, 12.0, P.ink);
            }
            resp.on_hover_text(name).clicked()
        })
    }

    fn test(&mut self, ui: &mut Ui, t: &I18n, c: &Config) {
        ui.add(Label::new(RichText::new(t.tx("Na primeira vez em cada versão do Windows, cada parte é tentada por um instante antes de ficar ligada. O que não passar fica desligado, e a imagem parada continua valendo.", "The first time on each version of Windows, each part is tried for a moment before it is left on. What does not pass stays off, and the still picture goes on working.")).size(12.5).color(P.muted)).wrap());
        ui.add_space(8.0);
        let report = self.seen.as_ref().map(|s| s.state.report.clone()).unwrap_or_default();
        if report.checks.is_empty() {
            let (title, text) = if c.on { (t.tx("Testando agora", "Testing now"), t.tx("Leva alguns segundos.", "It takes a few seconds.")) } else { (t.tx("Ainda não foi feito", "Not done yet"), t.tx("Ele roda sozinho quando você liga.", "It runs by itself when you turn it on.")) };
            return ui::empty(ui, "ShieldCheck", title, text, |_| {});
        }
        ui::card(ui, |ui| {
            for (check, ok, detail) in &report.checks {
                let (name, help) = said(t, *check);
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    ui::icon(ui, if *ok { "Check" } else { "X" }, 15.0, if *ok { P.ok } else { P.bad });
                    ui.add_space(4.0);
                    ui::lines(ui, name, if *ok { help } else { detail });
                });
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui::act(ui, "RefreshCw", t.tx("Testar de novo", "Test again"), c.on && !self.work.running()).clicked() {
                self.work.start(ui.ctx(), engine::test_again);
            }
            if ui::act(ui, "Copy", t.tx("Copiar o relatório", "Copy the report"), true).on_hover_text(t.tx("Só a versão do Windows e os resultados, sem dados seus", "Only the version of Windows and the results, with nothing of yours")).clicked() {
                let lines: String = report.checks.iter().map(|(c, ok, d)| format!("{} {c:?}: {d}\n", if *ok { "ok  " } else { "FAIL" })).collect();
                ui.ctx().copy_text(format!("DarkHub Desk {} Windows {}\n{lines}", env!("CARGO_PKG_VERSION"), report.build));
            }
        });
    }

    /// What Windows itself takes from the theme.
    fn windows(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        ui::section(ui, t.tx("Janelas dos programas", "Windows of the programs"));
        ui.add_space(4.0);
        self.frames(ui, t, c);
        ui.add_space(16.0);
        ui::section(ui, t.tx("Pastas e arquivos", "Folders and files"));
        ui.add_space(4.0);
        ui::card(ui, |ui| {
            let name = t.tx("Usar o explorador do DarkHub", "Use the explorer of DarkHub");
            ui::setting(ui, "FolderOpen", name, t.tx("As pastas abrem nele, de onde quer que venham: dock, área de trabalho, Win+E e outros programas. O do Windows continua no PC e abre pelo menu do botão direito.", "Folders open in it, wherever they come from: the dock, the desktop, Win+E and other programs. The one of Windows stays on the PC and opens from the right-click menu."), |ui| {
                ui::switch(ui, &mut c.files, name);
                if ui::small(ui, t.tx("Abrir agora", "Open now")).clicked() {
                    self.files.start(ui.ctx(), engine::folders);
                }
            });
        });
        if let Some(r) = self.files.poll() {
            self.error = r.unwrap_or_else(|()| Err("stopped".into())).err();
        }
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            let name = t.tx("Menu do botão direito", "Menu of the right button");
            ui::setting(ui, "MousePointerClick", name, t.tx("Na área de trabalho abre o menu do DarkHub, com exibir, classificar, novo e o que seus programas oferecem. No conjunto Jogo ele abre o jogo já otimizado. Com Shift abre o do Windows.", "On the desktop it opens the menu of DarkHub, with view, sort, new and what your programs offer. In the Play set it opens the game already optimized. With Shift it opens the one of Windows."), |ui| {
                ui::switch(ui, &mut c.menu, name);
            });
        });
        if dh_core::nav::find("share").is_some() {
            ui.add_space(8.0);
            ui::card(ui, |ui| ui::setting(ui, "Camera", t.tx("Print da tela", "Screenshots"), t.tx("O PrintScreen e o Win+Shift+S podem abrir a captura do DarkHub no lugar da do Windows. A chave fica no Susuya.", "PrintScreen and Win+Shift+S can open the capture of DarkHub in place of the one of Windows. The switch is in Susuya."), |ui| {
                if ui::small(ui, t.tx("Abrir o Susuya", "Open Susuya")).clicked() {
                    self.go = Some("share");
                }
            }));
        }
        ui.add_space(16.0);
        ui::section(ui, t.tx("Cores, ponteiros e sons", "Colours, pointers and sounds"));
        ui.add_space(4.0);
        ui.add(Label::new(RichText::new(t.tx("Ajustes do próprio Windows com as cores e o desenho do tema. Valem enquanto a área de trabalho estiver ligada. O que era seu fica guardado e volta ao desligar, a não ser que você mude no Windows depois.", "Settings of Windows itself with the colours and the drawing of the theme. They count while the desktop is on. What was yours is kept and comes back when you turn it off, unless you change it in Windows afterwards.")).size(12.5).color(P.muted)).wrap());
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            let l = &mut c.look;
            let rows = [
                (&mut l.dark, "Moon", t.tx("Modo escuro", "Dark mode"), t.tx("Janelas, menu Iniciar e barra escuros.", "Dark windows, Start menu and taskbar.")),
                (&mut l.accent, "Palette", t.tx("Cor de destaque", "Accent colour"), t.tx("O marfim do Eclipse nos botões e seleções do Windows.", "The ivory of Eclipse on the buttons and selections of Windows.")),
                (&mut l.cursors, "MousePointerClick", t.tx("Ponteiros do mouse", "Mouse pointers"), t.tx("Treze ponteiros desenhados para o tema, nítidos em qualquer escala.", "Thirteen pointers drawn for the theme, sharp at any scale.")),
                (&mut l.sounds, "Volume", t.tx("Sons do Windows", "Windows sounds"), t.tx("Avisos curtos e baixos no lugar dos originais.", "Short and quiet alerts in place of the original ones.")),
            ];
            for (n, (on, icon, name, help)) in rows.into_iter().enumerate() {
                if n > 0 {
                    ui.add_space(8.0);
                }
                ui::setting(ui, icon, name, help, |ui| ui::switch(ui, on, name));
            }
        });
        if !c.on {
            ui.add_space(8.0);
            ui::notice(ui, P.muted, t.tx("Vale quando você ligar a área de trabalho.", "It counts when you turn the desktop on."));
        }
    }

    /// The windows of the other programs, with a drawing of how they stay.
    fn frames(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        if self.build != 0 && self.build < ELEVEN {
            return ui::notice(ui, P.muted, t.tx("Cantos, linha e cor das janelas dependem do Windows 11.", "Corners, line and colour of windows depend on Windows 11."));
        }
        if let Some(Ok(l)) = self.open.poll() {
            self.programs = l;
        }
        let f = &mut c.frames;
        ui::card(ui, |ui| {
            let name = t.tx("Vestir as janelas com o tema", "Dress the windows in the theme");
            ui::setting(ui, "AppWindow", name, t.tx("Vale na hora para o que está aberto e para o que abrir. Jogos ficam de fora, e nada entra dentro dos programas.", "It counts at once for what is open and for what opens. Games are left out, and nothing goes inside the programs."), |ui| ui::switch(ui, &mut f.on, name));
            if !f.on {
                return;
            }
            ui.add_space(10.0);
            sample(ui, f);
            ui.add_space(10.0);
            ui::setting(ui, "Square", t.tx("Cantos", "Corners"), t.tx("Pequenos são os que o Windows usa em menus.", "Small ones are what Windows uses on menus."), |ui| {
                // added from the right
                for (v, s) in [(Corners::Windows, t.tx("Do Windows", "Of Windows")), (Corners::Square, t.tx("Retos", "Square")), (Corners::Small, t.tx("Pequenos", "Small")), (Corners::Round, t.tx("Redondos", "Round"))] {
                    ui::choice(ui, &mut f.corners, v, s);
                }
            });
            ui.add_space(8.0);
            let line = match f.border {
                Border::Windows => t.tx("A que o Windows desenhar.", "Whatever Windows draws."),
                Border::Hidden => t.tx("Sem linha em volta das janelas.", "No line around the windows."),
                Border::Quiet => t.tx("Escura, quase da cor do fundo.", "Dark, almost the colour of the background."),
                Border::Lit => t.tx("Discreta, com a luz do tema na janela em uso.", "Discreet, with the light of the theme on the window in use."),
            };
            ui::setting(ui, "AppWindow", t.tx("Linha em volta", "Line around"), line, |ui| {
                for (v, s) in [(Border::Windows, t.tx("Do Windows", "Of Windows")), (Border::Hidden, t.tx("Nenhuma", "None")), (Border::Lit, t.tx("Acesa", "Lit")), (Border::Quiet, t.tx("Discreta", "Quiet"))] {
                    ui::choice(ui, &mut f.border, v, s);
                }
            });
            ui.add_space(8.0);
            let name = t.tx("Barra de título na cor do tema", "Title bar in the colour of the theme");
            ui::setting(ui, "Palette", name, t.tx("Nos programas que deixam o Windows desenhar o título. Os que desenham o próprio ficam com o deles.", "On the programs that let Windows draw the title. The ones that draw their own keep it."), |ui| ui::switch(ui, &mut f.title, name));
            ui.add_space(8.0);
            ui::setting(ui, "Shield", t.tx("Deixar como estão", "Leave as they are"), t.tx("Programas que o tema não toca.", "Programs that the theme does not touch."), |ui| {
                let r = ui::combo("except").selected_text(t.tx("Escolher um programa aberto", "Choose an open program")).width(230.0).show_ui(ui, |ui| {
                    for p in &self.programs {
                        if !f.except.iter().any(|e| e.eq_ignore_ascii_case(p)) && ui.selectable_label(false, p.as_str()).clicked() {
                            f.except.push(p.clone());
                        }
                    }
                });
                if r.response.clicked() {
                    self.open.start(ui.ctx(), || dh_games::open_programs());
                }
            });
            let mut gone = None;
            for (n, p) in f.except.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(34.0);
                    ui.add(Label::new(RichText::new(p).font(theme::mono(12.0)).color(P.muted)).truncate());
                    if ui::small(ui, t.tx("Tirar", "Remove")).clicked() {
                        gone = Some(n);
                    }
                });
            }
            if let Some(n) = gone {
                f.except.remove(n);
            }
        });
    }
}

/// Two windows as they stay, one of them in use.
fn sample(ui: &mut Ui, f: &Frames) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 132.0), Sense::hover());
    let k = |ui: &Ui, what: &'static str, v: f32| ui.ctx().animate_value_with_time(egui::Id::unique(("sample", what)), v, if motion::full(ui.ctx()) { motion::BASE } else { 0.0 });
    let round = k(ui, "round", match f.corners {
        Corners::Windows | Corners::Round => 9.0,
        Corners::Small => 4.0,
        Corners::Square => 0.0,
    });
    let title = k(ui, "title", if f.title { 1.0 } else { 0.0 });
    let line = |front: bool| match f.border {
        Border::Windows => P.faint,
        Border::Hidden => Color32::TRANSPARENT,
        Border::Lit if front => P.line_strong.lerp_to_gamma(P.corona, 0.55),
        _ => P.line_strong,
    };
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 10.0, P.bg);
    for (x, y, front) in [(-86.0, -8.0, false), (56.0, 10.0, true)] {
        let w = Rect::from_center_size(r.center() + vec2(x, y), vec2(212.0, 92.0));
        p.rect_filled(w.expand(5.0).translate(vec2(0.0, 5.0)), round + 5.0, Color32::from_black_alpha(90));
        p.rect(w, round, P.panel, Stroke::new(1.0, line(front)), StrokeKind::Outside);
        let top = Rect::from_min_size(w.min, vec2(w.width(), 20.0));
        let (n, z) = (round as u8, 0);
        p.rect_filled(top, egui::CornerRadius { nw: n, ne: n, sw: z, se: z }, Color32::from_gray(58).lerp_to_gamma(P.raised, title));
        for b in 0..3 {
            p.circle_filled(pos2(top.right() - 12.0 - 12.0 * b as f32, top.center().y), 2.0, if front { P.text } else { P.muted });
        }
        for l in 0..4 {
            let long = [0.62, 0.8, 0.45, 0.7][l];
            p.rect_filled(Rect::from_min_size(pos2(w.left() + 12.0, top.bottom() + 12.0 + 13.0 * l as f32), vec2((w.width() - 24.0) * long, 4.0)), 2.0, if front { P.line_strong } else { P.line });
        }
    }
}
fn fact(ui: &mut Ui, name: &str, value: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(name).size(11.5).color(P.muted));
        ui.label(RichText::new(value).font(theme::mono(15.0)).color(P.text));
    });
}
fn title(t: &I18n, c: &Config) -> String {
    match &c.video {
        Some(v) => v.file_stem().map_or_else(|| t.tx("Seu vídeo", "Your video").into(), |n| n.to_string_lossy().into_owned()),
        None => "Eclipse".into(),
    }
}
fn status(t: &I18n, c: &Config, s: &Seen, working: bool) -> (String, Color32) {
    let (text, color) = match (c.on, s.alive) {
        (false, _) if working => (t.tx("Devolvendo o Windows", "Giving Windows back"), P.muted),
        (false, _) => (t.tx("Desligado. A sua área de trabalho está como sempre.", "Off. Your desktop is as always."), P.muted),
        (true, false) if s.state.fell => (t.tx("Desligou sozinho depois de cair três vezes.", "Turned itself off after falling three times."), P.bad),
        (true, false) => (t.tx("Abrindo", "Opening"), P.muted),
        (true, true) => match s.state.show {
            Show::Off => (t.tx("Abrindo", "Opening"), P.muted),
            Show::Live => (t.tx("Ao vivo na área de trabalho", "Live on the desktop"), P.ok),
            Show::Video => (t.tx("Vídeo tocando na área de trabalho", "Video playing on the desktop"), P.ok),
            Show::Still(w) => match w {
                Why::Asked => (t.tx("Imagem parada, como você escolheu", "Still picture, as you chose"), P.ok),
                Why::Game if c.free => (t.tx("Fechado: há um jogo aberto. A memória de vídeo está toda com ele.", "Closed: a game is open. All of the video memory is with it."), P.ok),
                Why::Game => (t.tx("Parado: há um jogo aberto. O tema continua no lugar, sem desenhar nada.", "Stopped: a game is open. The theme stays in place, drawing nothing."), P.ok),
                Why::Battery => (t.tx("Parado: o PC está na bateria", "Stopped: the PC is on battery"), P.warn),
                Why::Contrast => (t.tx("Parado: o alto contraste está ligado", "Stopped: high contrast is on"), P.warn),
                Why::Remote => (t.tx("Parado: a sessão é remota", "Stopped: the session is remote"), P.warn),
                Why::Calm => (t.tx("Parado: os efeitos de animação do Windows estão desligados. Escolha Ao vivo ou Vídeo abaixo para mexer mesmo assim.", "Stopped: the animation effects of Windows are off. Choose Live or Video below to move anyway."), P.warn),
                Why::NoCard => (t.tx("Parado: o Windows está sem o driver da placa de vídeo, e o processador teria que desenhar tudo", "Stopped: Windows has no driver for the graphics card, and the processor would have to draw everything"), P.warn),
                Why::Away => (t.tx("Parado: a tela está bloqueada ou apagada", "Stopped: the screen is locked or off"), P.muted),
                Why::NoPlace => (t.tx("Só a imagem parada: este Windows não deixa desenhar atrás dos ícones", "Only the still picture: this Windows does not let anything be drawn behind the icons"), P.warn),
                Why::Baking => (t.tx("Preparando para este PC", "Getting ready for this PC"), P.muted),
                Why::Failed => (t.tx("Só a imagem parada: algo não abriu", "Only the still picture: something did not open"), P.bad),
            },
        },
    };
    (text.into(), color)
}
/// What the person should know even with everything on.
fn trouble(t: &I18n, s: &Seen) -> Option<(Color32, String)> {
    if s.state.fell {
        return Some((P.bad, t.tx("O papel de parede caiu três vezes em um minuto e foi desligado, com o Windows de volta como era. Ligar de novo tenta mais uma vez. Motivo: {e}", "The wallpaper fell three times in a minute and was turned off, with Windows back as it was. Turning it on tries once more. Reason: {e}").replace("{e}", &s.state.error)));
    }
    if s.alive && s.state.shell_fell {
        return Some((P.bad, t.tx("A barra e os widgets caíram três vezes em um minuto, e a barra do Windows voltou. Mude qualquer opção aqui para tentar de novo. Motivo: {e}", "The bar and the widgets fell three times in a minute, and the bar of Windows is back. Change any option here to try again. Reason: {e}").replace("{e}", &s.state.error)));
    }
    if s.alive && !s.state.error.is_empty() {
        return Some((P.warn, plain(t, &s.state.error)));
    }
    s.rival.map(|r| (P.warn, t.tx("O {r} também está desenhando na área de trabalho. Feche um dos dois para não gastar em dobro.", "{r} is also drawing on the desktop. Close one of the two so as not to spend twice.").replace("{r}", r)))
}
fn plain(t: &I18n, e: &str) -> String {
    match e {
        "missing" => t.tx("O programa da área de trabalho não está na pasta do DarkHub. Um antivírus pode ter apagado; reinstalar o DarkHub traz de volta.", "The desktop program is not in the folder of DarkHub. An antivirus may have deleted it; reinstalling DarkHub brings it back.").into(),
        "missing-files" => t.tx("O explorador não está na pasta do DarkHub. Um antivírus pode ter apagado; reinstalar o DarkHub traz de volta.", "The explorer is not in the folder of DarkHub. An antivirus may have deleted it; reinstalling DarkHub brings it back.").into(),
        "account" => t.tx("O DarkHub foi aberto com outra conta. Abra com a conta que entrou no Windows para mexer na área de trabalho.", "DarkHub was opened with another account. Open it with the account that signed in to Windows to change the desktop.").into(),
        "closed" => t.tx("O programa da área de trabalho fechou logo ao abrir. Um antivírus pode ter barrado; libere o DarkHubDesk.exe e tente de novo.", "The desktop program closed as soon as it opened. An antivirus may have stopped it; allow DarkHubDesk.exe and try again.").into(),
        "stopped" => t.tx("A tarefa parou no meio. Tente de novo.", "The task stopped halfway. Try again.").into(),
        e => t.tx("Não deu certo: {e}", "It did not work: {e}").replace("{e}", e),
    }
}
fn said<'a>(t: &'a I18n, c: Check) -> (&'a str, &'a str) {
    match c {
        Check::Draw => (t.tx("Desenho", "Drawing"), t.tx("O Direct3D abriu e desenhou o tema", "Direct3D opened and drew the theme")),
        Check::Place => (t.tx("Lugar atrás dos ícones", "Place behind the icons"), t.tx("O Windows mostrou onde fica", "Windows showed where it is")),
        Check::Behind => (t.tx("Papel de parede no lugar", "Wallpaper in place"), t.tx("Ficou atrás dos ícones, com a imagem certa", "It stayed behind the icons, with the right picture")),
        Check::Back => (t.tx("Volta ao que era", "Back to what it was"), t.tx("Saiu sem deixar nada na área de trabalho", "It left without leaving anything on the desktop")),
        Check::Video => (t.tx("Vídeo", "Video"), t.tx("Um vídeo curto foi feito e tocado", "A short video was made and played")),
        Check::Picture => (t.tx("Imagem oficial do Windows", "Official picture of Windows"), t.tx("O Windows disse quais são os monitores e as imagens de agora", "Windows told which monitors and pictures there are now")),
        Check::Bars => (t.tx("Barra e widgets", "Bar and widgets"), t.tx("A barra do Windows foi encontrada, e a nossa desenha", "The bar of Windows was found, and ours draws")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::Page as _;
    use dh_core::i18n::Lang;
    use dh_core::sensors::Sensors;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn screen(page: Page, lang: Lang) -> Harness<'static, Page> {
        let (t, sensors, mut first) = (I18n::new(lang), Sensors::start(|| {}), true);
        Harness::builder().with_size([1100.0, 1500.0]).build_ui_state(
            move |ui, page: &mut Page| {
                if std::mem::take(&mut first) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                    ui::set_here(ui.ctx(), ui::Here { id: "desk", icon: "Palette", tint: P.corona });
                }
                page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
            },
            page,
        )
    }
    fn seen(show: Show) -> Seen {
        let mut s = Seen { alive: true, ..Default::default() };
        (s.state.show, s.state.guard) = (show, 1);
        s.state.report.build = 26300;
        s.state.report.checks = vec![(Check::Draw, true, String::new()), (Check::Behind, false, "the window did not stay".into())];
        s
    }
    /// A page that looks at nothing real.
    fn made(c: Config, s: Seen, tab: Tab) -> Page {
        Page { config: Some(c), build: 26300, tab, looked: Some(Instant::now() + Duration::from_secs(3600)), seen: Some(s), found: Some(vec![Found { title: "Rain".into(), video: "D:/x/rain.mp4".into(), picture: None }]), ..Default::default() }
    }
    #[test]
    fn every_state_has_its_words() {
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let on = Config { on: true, ..Default::default() };
            let mut all = std::collections::HashSet::new();
            let why = [Why::Asked, Why::Game, Why::Battery, Why::Contrast, Why::Remote, Why::Calm, Why::NoCard, Why::Away, Why::NoPlace, Why::Baking, Why::Failed];
            for s in why.map(Show::Still).into_iter().chain([Show::Live, Show::Video, Show::Off]) {
                assert!(all.insert(status(&t, &on, &seen(s), false).0), "{s:?}");
            }
            assert!(trouble(&t, &seen(Show::Live)).is_none());
            assert!(trouble(&t, &Seen { rival: Some("Rainmeter"), ..seen(Show::Live) }).unwrap().1.contains("Rainmeter"));
        }
    }
    #[test]
    fn the_big_button_turns_it_on_and_off() {
        for tab in [Tab::Wallpaper, Tab::Style, Tab::Bars, Tab::Windows, Tab::Test] {
            let mut h = screen(made(Config::default(), seen(Show::Off), tab), Lang::En);
            h.run_steps(3);
            for (button, on) in [("Put it on the desktop", true), ("Turn off and give Windows back", false)] {
                h.get_by_label(button).click();
                h.run_steps(4);
                let p = h.state();
                assert_eq!((p.config.as_ref().map(|c| c.on), p.startup), (Some(on), Some(on)), "{button}");
            }
        }
    }
    #[test]
    fn a_choice_changes_only_what_was_chosen() {
        let mut h = screen(made(Config::default(), seen(Show::Off), Tab::Windows), Lang::En);
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Mouse pointers").click();
        h.run_steps(3);
        assert!(h.state().config.as_ref().is_some_and(|c| !c.look.cursors && c.look.dark && !c.on));
        h.state_mut().tab = Tab::Bars;
        h.run_steps(3);
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Switch, "Hide the dock").is_some());
        h.get_by_label_contains("The one of Windows").click();
        h.run_steps(3);
        assert!(h.state().config.as_ref().is_some_and(|c| c.bars == Layout::Windows && c.widgets) && h.query_by_label("Hide the dock").is_none());
        h.state_mut().tab = Tab::Wallpaper;
        h.run_steps(3);
        h.get_by_label_contains("Ivory Eclipse").click();
        h.run_steps(3);
        assert!(h.state().config.as_ref().is_some_and(|c| c.tone == IVORY && c.video.is_none()));
        h.get_by_label("Rain").click();
        h.run_steps(3);
        assert_eq!(h.state().config.as_ref().unwrap().video, Some("D:/x/rain.mp4".into()));
        // a video has no modes of a drawing
        assert!(h.query_by_label("Automatic").is_none() && h.query_by_label("Moving").is_some());
        h.state_mut().tab = Tab::Test;
        h.run_steps(3);
        assert!(h.query_by_label_contains("the window did not stay").is_some());
    }
    #[test]
    fn the_windows_of_programs_have_their_choices() {
        let mut h = screen(made(Config::default(), seen(Show::Off), Tab::Windows), Lang::En);
        h.state_mut().programs = vec!["claude.exe".into(), "notes.exe".into()];
        h.run_steps(3);
        h.get_by_label("Small").click();
        h.get_by_label("Lit").click();
        h.run_steps(3);
        let f = |h: &Harness<'static, Page>| h.state().config.clone().unwrap().frames;
        assert_eq!((f(&h).corners, f(&h).border, f(&h).on), (Corners::Small, Border::Lit, true));
        h.state_mut().config.as_mut().unwrap().frames.except.push("claude.exe".into());
        h.run_steps(3);
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(f(&h).except.is_empty());
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Use the explorer of DarkHub").click();
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Menu of the right button").click();
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Dress the windows in the theme").click();
        h.run_steps(3);
        assert!(!f(&h).on && !h.state().config.as_ref().unwrap().files && !h.state().config.as_ref().unwrap().menu && h.query_by_label("Square").is_none());
        // on Windows 10 there is nothing to choose
        h.state_mut().build = 19045;
        h.run_steps(3);
        assert!(h.query_by_label_contains("depend on Windows 11").is_some());
    }
    #[test]
    fn the_desktop_is_changed_in_every_way() {
        let mut h = screen(made(Config::default(), seen(Show::Off), Tab::Style), Lang::En);
        h.set_size(vec2(1100.0, 3200.0));
        h.run_steps(3);
        let c = |h: &Harness<'static, Page>| h.state().config.clone().unwrap();
        let has = |h: &Harness<'static, Page>, n: &str| h.query_by_role_and_label(egui::accesskit::Role::Switch, n).is_some();
        h.get_by_label("Blue").click();
        h.get_by_label_contains("Like Windows 11").click();
        h.run_steps(3);
        assert_eq!((c(&h).tone.as_str(), c(&h).bars, c(&h).custom.bar_center), ("#3b82f6", Layout::Single, true));
        h.get_by_label("No hour").click();
        h.get_by_label("Light").click();
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "12-hour clock").click();
        h.run_steps(3);
        assert_eq!((c(&h).custom.clock, c(&h).pace, c(&h).custom.half_day), (desk_model::custom::Clock::Off, desk_model::files::Pace::Light, true));
        h.state_mut().tab = Tab::Bars;
        h.run_steps(3);
        // what is of the only bar is asked for, and what is of the dock is not
        assert!(has(&h, "Programs in the middle") && !has(&h, "Hide the dock"));
        h.get_by_label("Volume").click();
        h.run_steps(3);
        assert_eq!(c(&h).custom.hide, ["volume"]);
        h.get_by_label("Volume").click();
        h.get_by_label("Play").click();
        h.run_steps(3);
        h.get_all_by_label("Not shown").next().unwrap().click();
        h.get_all_by_label("Right").nth(1).unwrap().click();
        h.run_steps(3);
        assert!(c(&h).custom.hide.is_empty() && c(&h).custom.widgets["play"]["ports"] == "right" && c(&h).custom.widgets.len() == 1);
        h.get_by_label_contains("Only the dock").click();
        h.run_steps(3);
        assert!(has(&h, "Hide the dock") && !has(&h, "Programs in the middle"));
        h.state_mut().tab = Tab::Style;
        h.run_steps(3);
        h.get_by_label("Everything back to the theme").click();
        h.run_steps(3);
        assert_eq!((c(&h).custom, c(&h).tone.as_str()), (Default::default(), "#3b82f6"));
    }
    #[test]
    fn an_old_windows_is_told_so() {
        let mut p = made(Config::default(), seen(Show::Off), Tab::Wallpaper);
        p.build = 19045;
        let mut h = screen(p, Lang::En);
        h.run_steps(3);
        assert!(h.query_by_label_contains("Experimental on Windows 10").is_some());
        h.state_mut().build = 18363;
        h.run_steps(3);
        assert!(h.query_by_label_contains("Needs Windows 10 2004").is_some() && h.query_by_label("Put it on the desktop").is_none());
    }
}
