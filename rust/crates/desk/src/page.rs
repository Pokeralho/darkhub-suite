//! The page: what is on the desktop, how it moves, what Windows takes from the theme, and whether it works on this PC.
use crate::engine::{self, ECLIPSE, File, IVORY, Seen};
use crate::mine;
use crate::pictures::{self, Album, Found};
use desk_model::files::{self, Border, Check, Config, Corners, Frames, Mode, Show, Why};
use desk_model::shell::Layout;
use desk_model::{ELEVEN, OLDEST};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Background, Cx, motion};
use std::sync::atomic::Ordering::Relaxed;
use eframe::egui::{self, Color32, Context, CornerRadius, FontId, Label, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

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

/// Takes the choices to the desktop, one after the other. It is not of the page on the screen: what was changed just before
/// going to another page, or closing DarkHub, arrives too.
#[derive(Default)]
struct Keeper {
    /// The last choice, and whether it opens with Windows when that changed. One that comes while another is being made waits.
    want: Option<(Config, Option<bool>)>,
    /// What the page knew of the file when the person began to change it.
    known: Config,
    busy: bool,
    done: Option<Result<(), String>>,
}
type Shared = Arc<Mutex<Keeper>>;
fn hold(k: &Shared) -> MutexGuard<'_, Keeper> {
    k.lock().unwrap_or_else(|e| e.into_inner())
}
fn keep_all(k: &Shared) {
    loop {
        let mut l = hold(k);
        let Some((c, startup)) = l.want.take() else {
            l.busy = false;
            return;
        };
        let from = std::mem::replace(&mut l.known, c.clone());
        drop(l);
        let r = std::panic::catch_unwind(|| {
            engine::apply(&from, &c)?;
            startup.map_or(Ok(()), engine::set_with_windows)
        });
        let r = r.unwrap_or_else(|_| Err("stopped".into()));
        let mut l = hold(k);
        if r.is_err() {
            l.known = from; // it may not be in the file: the next one takes it along
        }
        l.done = Some(r);
    }
}

#[derive(Default)]
pub struct Page {
    /// `None`: not read yet.
    config: Option<Config>,
    load: Job<(Config, File, engine::Pc)>,
    /// Whether it is on, as soon as the file was read: nobody polls `load` while the page was never shown, and `background`
    /// is asked all the same.
    told: Arc<OnceLock<bool>>,
    file: File,
    pc: engine::Pc,
    tab: Tab,
    keep: Shared,
    /// The self-test being asked for again.
    work: Job<Result<(), String>>,
    /// Changed by something that is still held: it goes to the desktop when it is let go.
    held: bool,
    /// What there was before everything went back to the theme.
    before: Option<desk_model::custom::Custom>,
    /// The set of widgets that is being changed.
    profile: String,
    /// The block of the widget of games.
    shelf: mine::Shelf,
    /// It was asked for, and is far down the page.
    to_games: bool,
    /// The same for the button that edits the desktop.
    to_edit: bool,
    /// The sets of widgets, when the person has their own.
    sets: mine::Sets,
    /// The edit was asked for and waits for what is still being saved.
    edit_asked: bool,
    edit: Job<Result<(), String>>,
    /// The desktop of before, being read.
    back: Job<Result<Config, String>>,
    /// What going back left, while it is what is chosen.
    returned: Option<Config>,
    error: Option<String>,
    /// Whether it opens with Windows, to be written with the next change.
    startup: Option<bool>,
    /// The same, until Windows says how it is.
    asked: Option<bool>,
    seen: Option<Seen>,
    /// `seen` is of after the last change.
    current: bool,
    look: Job<Seen>,
    looked: Option<Instant>,
    found: Option<Vec<Found>>,
    find: Job<Vec<Found>>,
    /// The page was away: Wallpaper Engine may have others now.
    old: bool,
    all: bool,
    album: Album,
    ask: Ask<Result<PathBuf, String>>,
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
        let told = self.told.clone();
        self.load.start(ctx, move || {
            let (c, how) = engine::load();
            let w = c.clone();
            engine::WAKING.store(true, Relaxed);
            std::thread::spawn(move || {
                engine::wake(&w, how);
                engine::WAKING.store(false, Relaxed);
            });
            let pc = engine::pc();
            _ = told.set(c.on);
            (c, how, pc)
        });
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.old = true;
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let k = self.keep.clone();
        let mut l = hold(&k);
        if self.held && let Some(c) = &self.config {
            l.want = Some((c.clone(), self.startup.take()));
        }
        let (mine, busy) = (!l.busy, l.busy);
        l.busy |= l.want.is_some();
        let any = l.want.is_some();
        drop(l);
        (busy || any).then(|| Box::new(move || {
            if mine {
                return keep_all(&k);
            }
            while hold(&k).busy {
                std::thread::sleep(Duration::from_millis(30));
            }
        }) as _)
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "wallpaper" => Tab::Wallpaper,
            "style" => Tab::Style,
            "bars" => Tab::Bars,
            "widgets" => {
                self.to_edit = true;
                Tab::Bars
            }
            "games" => {
                self.to_games = true;
                Tab::Bars
            }
            "windows" => Tab::Windows,
            "test" => Tab::Test,
            _ => return,
        };
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.config.as_ref()?.on.then(|| (t.tx("Ligado", "On").into(), P.ok))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let on = self.config.as_ref().map(|c| c.on).or_else(|| self.told.get().copied())?;
        Some(Background { on, line: t.tx("Barra, dock, widgets e papel de parede do tema. Continuam com o DarkHub fechado e somem durante os jogos.", "Bar, dock, widgets and wallpaper of the theme. They go on with DarkHub closed and leave during games.").into() })
    }
    fn set_background(&mut self, on: bool, ctx: &Context) {
        self.take();
        if let Some(mut c) = self.config.clone().filter(|c| c.on != on) {
            self.turn(&mut c, on);
            self.config = Some(c);
            self.apply(ctx);
        }
    }
    fn choose(&mut self, on: bool, t: &I18n, ctx: &Context) -> bool {
        self.take();
        let Some(c) = &self.config else { return false };
        // what `start` woke may still be giving back what an off desktop owed: it would undo a turning on made now
        if engine::WAKING.load(Relaxed) {
            return false;
        }
        // this Windows cannot have it, and the page says so
        let old = self.pc.build != 0 && self.pc.build < OLDEST;
        if c.on != on && !(on && old) {
            self.set_background(on, ctx);
        }
        // only when the thread that writes it and opens the desktop ended
        if self.busy() {
            return false;
        }
        // the page may never be opened: what failed is said here, and left there for the page to show
        let failed = match &hold(&self.keep).done {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = failed {
            // the switch says what the file says, which is nothing new when it failed before writing
            let file: Config = desk_model::files::load(&dh_core::settings::data_dir().join(desk_model::files::CONFIG)).unwrap_or_default();
            if let Some(c) = &mut self.config {
                (c.on, c.startup) = (file.on, file.startup);
            }
            (self.startup, self.asked) = (None, None);
            if !cfg!(test) {
                dh_core::sys::notify(t.tx("Área de trabalho", "Desktop"), &plain(t, &e), true);
            }
        }
        true
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.news(&ctx);
        let old = self.pc.build != 0 && self.pc.build < ELEVEN;
        ui::head(ui, t, |ui| {
            if old {
                ui::badge(ui, t.tx("Experimental no Windows 10", "Experimental on Windows 10"), P.warn).on_hover_text(t.tx("Feito para o Windows 10 pela documentação da Microsoft, sem ter sido testado nele. O autoteste confere cada parte antes de deixar ligada.", "Made for Windows 10 from the documentation of Microsoft, without being tested on it. The self-test checks each part before leaving it on."));
            }
        });
        let Some(mut c) = self.config.clone() else {
            ui::waiting(ui, t, None, 3, 120.0);
            return;
        };
        if self.pc.build != 0 && self.pc.build < OLDEST {
            return ui::empty(ui, "Palette", t.tx("Precisa do Windows 10 2004 ou mais novo", "Needs Windows 10 2004 or later"), t.tx("Atualize o Windows para usar esta página.", "Update Windows to use this page."), |_| {});
        }
        // the button changes `c` as everything else on the page does: a change made to `self.config` here would be undone below
        self.hero(ui, t, &mut c);
        ui.add_space(10.0);
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Wallpaper, "Image", t.tx("Papel de parede", "Wallpaper")), (Tab::Style, "Palette", t.tx("Estilo", "Style")), (Tab::Bars, "LayoutGrid", t.tx("Barra e widgets", "Bar and widgets")), (Tab::Windows, "AppWindow", t.tx("Janelas e sistema", "Windows and system")), (Tab::Test, "ShieldCheck", t.tx("Autoteste", "Self-test"))]);
        ui.add_space(8.0);
        match self.tab {
            Tab::Wallpaper => self.wallpaper(ui, t, &mut c),
            Tab::Style => mine::style(ui, t, &mut c, &mut self.before),
            Tab::Bars => {
                self.bars(ui, t, &mut c);
                *cx.go = self.go.take().or(cx.go.take());
            }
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
        // a name half typed is not worth a desktop drawn again
        if !std::mem::take(&mut self.sets.typing) && self.held && !ctx.input(|i| i.pointer.any_down()) {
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
            self.load.start(ctx, || {
                let (c, how) = engine::load();
                (c, how, engine::pc())
            });
        }
        self.take();
        let done = hold(&self.keep).done.take().or_else(|| self.work.poll().map(|r| r.unwrap_or_else(|()| Err("stopped".into()))));
        if let Some(r) = done {
            self.error = r.err();
            self.looked = None;
            self.edit_asked &= self.error.is_none();
        }
        // after what was changed is there: the desktop would begin to edit the one of before
        if self.edit_asked && !self.held && !self.busy() && !self.edit.running() {
            self.edit_asked = false;
            self.edit.start(ctx, engine::edit);
        }
        if let Some(r) = self.edit.poll() {
            match r.unwrap_or_else(|()| Err("stopped".into())) {
                // out of the way, so that the desktop is seen
                Ok(()) => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(true)),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(r) = self.back.poll() {
            match r.unwrap_or_else(|()| Err("stopped".into())) {
                Ok(was) => if let Some(c) = &mut self.config {
                    *c = files::back(c, &was);
                    self.returned = Some(c.clone());
                    self.apply(ctx);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(Ok(s)) = self.look.poll() {
            if self.fresh {
                // the bar itself has a way back to the one of Windows, and a shortcut too
                if let Some(c) = &s.config {
                    hold(&self.keep).known = c.clone();
                    self.config = Some(c.clone());
                }
                (self.current, self.asked) = (true, None);
            }
            self.seen = Some(s);
        }
        if !self.look.running() && self.looked.is_none_or(|t| t.elapsed() > Duration::from_millis(950)) {
            self.looked = Some(Instant::now());
            self.fresh = !self.busy() && !self.held;
            let before = self.seen.clone();
            self.look.start(ctx, move || engine::look(before.as_ref()));
        }
        if (self.found.is_none() || self.old) && !self.find.running() {
            self.old = false;
            self.find.start(ctx, pictures::wallpaper_engine);
        }
        if let Some(r) = self.find.poll() {
            self.found = Some(r.unwrap_or_default());
        }
        match self.ask.poll() {
            Some(Ok(f)) => {
                if let Some(c) = &mut self.config {
                    (c.video, c.own) = (Some(f.clone()), Some(f));
                    self.apply(ctx);
                }
            }
            Some(Err(e)) => self.error = Some(e),
            None => {}
        }
        if let Some(f) = self.folder.poll() && let Some(c) = &mut self.config && !c.projects.contains(&f) {
            c.projects.push(f);
            self.apply(ctx);
        }
    }
    /// What was read, once it is there.
    fn take(&mut self) {
        if let Some(r) = self.load.poll() {
            let (c, file, pc) = r.unwrap_or_default();
            hold(&self.keep).known = c.clone();
            (self.config, self.file, self.pc) = (Some(c), file, pc);
        }
    }
    fn busy(&self) -> bool {
        hold(&self.keep).busy
    }
    fn apply(&mut self, ctx: &Context) {
        let Some(c) = self.config.clone() else { return };
        (self.fresh, self.current, self.error, self.file) = (false, false, None, File::Good);
        let mut l = hold(&self.keep);
        let startup = self.startup.take().or(l.want.take().and_then(|w| w.1));
        l.want = Some((c, startup));
        if !std::mem::replace(&mut l.busy, true) {
            drop(l);
            let (k, ctx) = (self.keep.clone(), ctx.clone());
            #[cfg(test)]
            engine::fake::WORK.fetch_add(1, Relaxed);
            std::thread::spawn(move || {
                keep_all(&k);
                #[cfg(test)]
                engine::fake::WORK.fetch_sub(1, Relaxed);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
        }
    }
    /// Turning it on also opens it with Windows, as anybody expects of a desktop; there is a switch for that too.
    fn turn(&mut self, c: &mut Config, on: bool) {
        (c.on, c.startup) = (on, on);
        (self.startup, self.asked) = (Some(on), Some(on));
    }
    /// The picture that came with a tone of the theme. Known since the page was read: `show` does not go to the disk.
    fn preview(&self, c: &Config) -> Option<PathBuf> {
        (c.theme == ECLIPSE).then(|| self.pc.pictures[usize::from(c.tone == IVORY)].clone())?
    }
    fn choose(&mut self, ctx: &Context) {
        self.ask.open(ctx, |d| d.add_filter("Video", &pictures::VIDEOS).pick_file().map(|f| pictures::playable(&f).map(|()| f)));
    }

    /// What is on the desktop, how it is, and the big button.
    fn hero(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let seen = self.seen.clone().unwrap_or_default();
        // the picture made for this monitor, or the one that came with the theme
        let theirs = self.found.iter().flatten().find(|f| Some(&f.video) == c.video.as_ref()).cloned();
        let picture = seen.state.picture.clone().filter(|_| seen.alive && c.on && c.video.is_some()).or_else(|| if c.video.is_none() { self.preview(c) } else { theirs.as_ref().and_then(|f| f.picture.clone()) });
        let (busy, known) = (self.busy(), self.current);
        // chosen, and nothing of it is there or on its way
        let closed = c.on && known && !busy && !seen.alive && !engine::WAKING.load(Relaxed);
        ui::card(ui, |ui| {
            let wide = ui.available_width();
            let w = if wide > 720.0 { (wide * 0.46).min(520.0) } else { wide };
            let size = vec2(w, w * 9.0 / 16.0);
            let small = c.video.is_none() && mine::changed(c);
            let as_it = c.clone();
            let frame = |ui: &mut Ui, page: &mut Self| {
                if small {
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    mine::mini(ui, r, &as_it, if page.profile.is_empty() { "code" } else { &page.profile }, CornerRadius::same(10));
                    ui.painter().rect_stroke(r, 10.0, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
                } else {
                    page.frame(ui, picture.as_deref(), size);
                }
            };
            let mut words = |ui: &mut Ui, page: &mut Self| {
                ui.label(RichText::new(theirs.as_ref().map_or_else(|| title(t, c), |f| f.title.clone())).font(theme::display(22.0)).color(P.strong));
                let (line, color) = status(t, c, &seen, busy, closed);
                ui.add(Label::new(RichText::new(line).size(13.5).color(color)).wrap());
                if let Some(p) = seen.state.baking.filter(|_| seen.alive) {
                    ui.add_space(4.0);
                    if p > 0.0 { ui::bar(ui, p, P.corona, 220.0) } else { _ = ui::spinner(ui) }
                }
                ui.add_space(10.0);
                if let Some((used, bytes)) = seen.cost.filter(|_| c.on && seen.alive) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 26.0;
                        fact(ui, t.tx("Processador", "Processor"), &format!("{} %", t.num(f64::from(used), 1)));
                        fact(ui, t.tx("Memória", "Memory"), &t.bytes(bytes as f64));
                    });
                    ui.add_space(14.0);
                }
                if closed {
                    if ui::play(ui, t.tx("Ligar de novo", "Turn it on again"), true).clicked() {
                        page.apply(ui.ctx()); // nothing changes in the choices, and it still has to open
                    }
                    ui.add_space(6.0);
                    if ui::small(ui, t.tx("Deixar desligado", "Leave it off")).clicked() {
                        page.turn(c, false);
                    }
                } else if c.on {
                    if ui::stop(ui, t.tx("Desligar e devolver o Windows", "Turn off and give Windows back")).clicked() {
                        page.turn(c, false);
                    }
                } else if ui::play(ui, t.tx("Ligar na área de trabalho", "Put it on the desktop"), true).clicked() {
                    page.turn(c, true);
                }
                if c.on && !closed {
                    ui.add_space(12.0);
                    let name = t.tx("Abrir com o Windows", "Open with Windows");
                    let mut on = page.asked.unwrap_or(seen.with_windows);
                    ui.horizontal(|ui| {
                        if ui::switch(ui, &mut on, name).changed() {
                            (c.startup, page.startup, page.asked) = (on, Some(on), Some(on));
                        }
                        ui.label(RichText::new(name).size(13.0).color(P.text));
                        ui::tip(ui, t.tx("Começa junto com a sua entrada, com a barra do Windows já fora da tela. Segure Shift ao entrar para começar sem ele.", "It starts together with your sign-in, with the bar of Windows already off the screen. Hold Shift while signing in to start without it."));
                    });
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
        let shown = self.error.clone().map(|e| (P.bad, plain(t, &e))).or_else(|| c.on.then(|| trouble(t, c, &seen)).flatten());
        if let Some((color, text)) = shown {
            ui.add_space(8.0);
            ui::notice(ui, color, &text);
            if c.on && seen.alive && seen.state.scene_fell.is_some() && self.error.is_none() {
                ui.add_space(4.0);
                if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), !self.work.running()).clicked() {
                    self.work.start(ui.ctx(), engine::test_again);
                }
            }
        }
        if self.file != File::Good {
            ui.add_space(8.0);
            ui::notice(ui, P.warn, if self.file == File::Broken { t.tx("O arquivo das suas escolhas estava danificado, e elas voltaram ao padrão. Uma cópia dele ficou ao lado, com o nome desk.broken.", "The file of your choices was damaged, and they are back to the default. A copy of it was left beside it, as desk.broken.") } else { t.tx("Outro programa está segurando o arquivo das suas escolhas, e elas não puderam ser lidas. Nada foi apagado. Feche o DarkHub e abra de novo.", "Another program is holding the file of your choices, and they could not be read. Nothing was erased. Close DarkHub and open it again.") });
        }
        if c.video.is_some() && seen.lost && known {
            ui.add_space(8.0);
            ui::notice(ui, P.warn, t.tx("O vídeo escolhido não está mais onde estava. Ele pode ter mudado de pasta, ou o disco dele não está ligado.", "The chosen video is not where it was any more. It may have moved to another folder, or its disk is not plugged in."));
            ui.add_space(4.0);
            if ui::act(ui, "Film", t.tx("Escolher outro vídeo", "Choose another video"), true).clicked() {
                self.choose(ui.ctx());
            }
        }
    }
    fn frame(&mut self, ui: &mut Ui, picture: Option<&Path>, size: egui::Vec2) {
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        self.paint(ui, r, picture, CornerRadius::same(10));
        ui.painter().rect_stroke(r, 10.0, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    }
    /// The picture fills `r` without stretching; without one, the icon of the page.
    fn paint(&mut self, ui: &Ui, r: Rect, picture: Option<&Path>, round: CornerRadius) {
        ui.painter().rect_filled(r, round, P.bg);
        match picture.and_then(|p| self.album.get(p, r.width() * ui.ctx().pixels_per_point())) {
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
        let found = self.found.take(); // given back below: hundreds of names are not copied in every frame
        let own = c.video.clone().filter(|v| !found.iter().flatten().any(|f| f.video == *v));
        let last = own.clone().or_else(|| c.own.clone());
        ui::section(ui, t.tx("O que aparece", "What is shown"));
        ui.add_space(4.0);
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(860.0)); // three pictures, not three posters
            let tones = [("", t.tx("Eclipse vermelho", "Red Eclipse"), t.tx("A íris do DarkHub", "The iris of DarkHub")), (IVORY, t.tx("Eclipse marfim", "Ivory Eclipse"), t.tx("Tudo claro, sem vermelho", "All light, with no red"))];
            // one of these must always be the one that is on
            let coloured = c.tone.starts_with('#');
            ui::grid(ui, 200.0, 3 + usize::from(coloured), |ui, n| {
                if let Some((tone, name, line)) = tones.get(n) {
                    let p = self.pc.pictures[n].clone();
                    if self.shot(ui, name, line, p.as_deref(), c.video.is_none() && c.tone == *tone) {
                        (c.theme, c.tone, c.video) = (ECLIPSE.into(), (*tone).into(), None);
                    }
                } else if n == 2 && coloured {
                    if mine::card(ui, &Config { video: None, ..c.clone() }, t.tx("Eclipse na sua cor", "Eclipse in your colour"), t.tx("A cor é escolhida em Estilo", "The colour is chosen in Style"), c.video.is_none()) {
                        c.video = None;
                    }
                } else {
                    let name = last.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
                    let picture = self.seen.as_ref().filter(|_| own.is_some()).and_then(|s| s.state.picture.clone());
                    if self.shot(ui, t.tx("Seu vídeo ou GIF", "Your video or GIF"), name.as_deref().unwrap_or(t.tx("Escolher um arquivo deste PC", "Choose a file of this PC")), picture.as_deref(), own.is_some()) {
                        if own.is_none() && last.is_some() {
                            c.video.clone_from(&last);
                        } else {
                            self.choose(ui.ctx());
                        }
                    }
                    if last.is_some() && ui::small(ui, t.tx("Escolher outro arquivo", "Choose another file")).clicked() {
                        self.choose(ui.ctx());
                    }
                }
            });
        });
        self.engine_videos(ui, t, c, found.as_deref().unwrap_or_default());
        self.found = found;
        ui.add_space(16.0);
        ui::section(ui, t.tx("Como se mexe", "How it moves"));
        ui.add_space(4.0);
        ui::card(ui, |ui| {
            let own = c.video.is_some();
            let (name, help) = match c.mode {
                Mode::Still => (t.tx("Imagem parada", "Still picture"), t.tx("Só a imagem, com o Windows cuidando dela. Não gasta nada.", "Only the picture, with Windows taking care of it. It uses nothing.")),
                _ if own => (t.tx("Vídeo em repetição", "Repeating video"), t.tx("Sem som, decodificado pela placa de vídeo. De um arquivo que o Windows não toca, o DarkHub faz uma cópia com até 10 minutos.", "Without sound, decoded by the graphics card. Of a file that Windows does not play, DarkHub makes a copy of up to 10 minutes.")),
                Mode::Auto => (t.tx("Automático", "Automatic"), t.tx("Mede a placa de vídeo deste PC e desenha só o que ela faz sem pesar. Em placa muito fraca, a imagem fica parada.", "Measures the graphics card of this PC and draws only what it does without effort. On a very weak card the picture stands still.")),
                Mode::Live => (t.tx("Ao vivo", "Live"), t.tx("Desenhado na hora: o relógio anda e a imagem pode reagir ao som.", "Drawn on the spot: the clock goes round and the picture can answer to the sound.")),
                Mode::Baked => (t.tx("Vídeo pronto", "Ready video"), t.tx("O desenho vira um vídeo uma vez, neste PC. Usa mais memória que o desenho ao vivo; o relógio fica parado.", "The drawing becomes a video once, on this PC. It uses more memory than the live drawing; the clock stands still.")),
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
                if !own && c.mode != Mode::Baked {
                    ui.add_space(6.0);
                    let name = t.tx("Reagir ao som do PC", "Answer to the sound of the PC");
                    ui::setting(ui, "Music", name, t.tx("Cada linha em volta da marca segue uma faixa do som, do grave ao agudo. Ele é medido na hora e esquecido, nada é gravado. Vale para o desenho ao vivo.", "Each line around the mark follows its own part of the sound, from low to high. It is measured and forgotten, nothing is recorded. For the live drawing."), |ui| ui::switch(ui, &mut c.music, name));
                }
                if self.pc.battery || c.battery {
                    ui.add_space(6.0);
                    let name = t.tx("Continuar na bateria", "Go on with the battery");
                    ui::setting(ui, "Battery", name, t.tx("Desligado, a imagem para quando o notebook sai da tomada.", "Off, the picture stops when the laptop is unplugged."), |ui| ui::switch(ui, &mut c.battery, name));
                }
            }
        });
    }
    fn engine_videos(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, found: &[Found]) {
        if found.is_empty() {
            return;
        }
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
    fn bars(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        ui::section(ui, t.tx("Barra de tarefas", "Taskbar"));
        ui.add_space(4.0);
        let all = [
            (Layout::Theme, t.tx("Barra e dock", "Bar and dock"), t.tx("Duas, como no macOS", "Two, as on macOS")),
            (Layout::Single, t.tx("Uma barra só", "One bar"), t.tx("Embaixo, como no KDE", "At the bottom, as on KDE")),
            (Layout::Dock, t.tx("Só a dock", "Only the dock"), t.tx("Sem barra nenhuma em cima", "With no bar at the top")),
            (Layout::Windows, t.tx("A do Windows", "The one of Windows"), t.tx("Deixa a barra como está", "Leaves the taskbar as it is")),
        ];
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(820.0));
            ui::grid(ui, 190.0, all.len(), |ui, n| {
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
                    ui::setting(ui, "ChevronDown", name, t.tx("Sai quando uma janela precisa do lugar e volta com o mouse na borda onde ela fica.", "It leaves when a window needs its place and comes back with the mouse at the edge where it is."), |ui| ui::switch(ui, &mut c.dock_hides, name));
                    ui.add_space(8.0);
                }
                let name = t.tx("Menu Iniciar do DarkHub", "Start menu of DarkHub");
                ui::setting(ui, "Search", name, t.tx("Abre em cima da dock, pelo botão e pela tecla Windows, com busca de programas e ajustes. Desligado, abre o do Windows. Também abre por cima de jogos; os de tela cheia exclusiva são minimizados.", "It opens over the dock, with the button and with the Windows key, and looks for programs and settings. Off, the one of Windows opens. It also opens over games; the ones in exclusive full screen are minimized."), |ui| ui::switch(ui, &mut c.start, name));
                ui.add_space(8.0);
                let name = t.tx("Alt+Tab do DarkHub", "Alt+Tab of DarkHub");
                ui::setting(ui, "Layers", name, t.tx("Todas as janelas ao vivo, no tom do tema, com Tab, setas ou mouse. Desligado, abre o do Windows, que também fica nos jogos em tela cheia exclusiva e com um leitor de tela ligado.", "Every window live, in the tone of the theme, with Tab, the arrows or the mouse. Off, the one of Windows opens, which also stays in games in exclusive full screen and with a screen reader on."), |ui| ui::switch(ui, &mut c.switcher, name));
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
        if std::mem::take(&mut self.to_edit) {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        self.editor(ui, t, c);
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            let name = t.tx("Mostrar os widgets", "Show the widgets");
            let line = if c.custom.sections.is_empty() { t.tx("Código: repositórios, portas, PC e copiados. Jogo: biblioteca, última sessão e placa de vídeo. Foco: só a hora.", "Code: repositories, ports, PC and copied texts. Play: library, last session and graphics card. Focus: only the hour.") } else { t.tx("Os do conjunto que está na tela. Os seus conjuntos estão logo abaixo.", "The ones of the set on the screen. Your sets are right below.") };
            ui::setting(ui, "LayoutGrid", name, line, |ui| ui::switch(ui, &mut c.widgets, name));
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
                if removable(ui, t, &p.to_string_lossy()) {
                    gone = Some(n);
                }
            }
            if let Some(n) = gone {
                c.projects.remove(n);
            }
        });
        if c.widgets {
            ui.add_space(8.0);
            mine::widgets(ui, t, c, &mut self.profile, &self.seen.as_ref().map(|s| s.out.clone()).unwrap_or_default(), &mut self.sets);
            if std::mem::take(&mut self.to_games) {
                ui.scroll_to_cursor(Some(egui::Align::TOP));
            }
            mine::games(ui, t, c, &mut self.shelf);
            if std::mem::take(&mut self.shelf.open_library) {
                self.go = Some("library");
            }
        }
        if !c.on {
            ui.add_space(8.0);
            ui::notice(ui, P.muted, t.tx("Vale quando você ligar a área de trabalho.", "It counts when you turn the desktop on."));
        }
    }
    /// The way into the editor, which is on the desktop itself, and back from what was done there.
    fn editor(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let seen = self.seen.as_ref();
        let why = if !c.on {
            Some(t.tx("Ligue a área de trabalho para editar nela.", "Turn the desktop on to edit on it."))
        } else if c.bars == Layout::Windows && !c.widgets {
            Some(t.tx("Com a barra do Windows e sem widgets não há o que editar. Mostre os widgets ou escolha uma barra.", "With the bar of Windows and no widgets there is nothing to edit. Show the widgets or choose a bar."))
        } else if seen.is_some_and(|s| s.alive && s.state.shell_fell) {
            Some(t.tx("A barra e os widgets caíram e estão fechados. Mude qualquer opção aqui para abrir de novo.", "The bar and the widgets fell and are closed. Change any option here to open them again."))
        } else if !seen.is_some_and(|s| s.shell) {
            Some(t.tx("A área de trabalho está abrindo. O botão acende quando ela estiver pronta; com um tema de alto contraste ela fica fechada.", "The desktop is starting. The button lights up when it is ready; with a high contrast theme it stays closed."))
        } else {
            None
        };
        // what "go back" would bring, when it is not what there is
        let previous = seen.and_then(|s| s.previous.as_ref()).is_some_and(|p| files::back(c, p) != *c);
        let (waiting, going) = (self.edit_asked || self.edit.running(), self.back.running());
        ui::card(ui, |ui| {
            let line = why.unwrap_or_else(|| t.tx("Lá você arrasta os widgets, muda o tamanho, adiciona e tira. Esta janela se recolhe para você ver.", "There you drag the widgets, change their size, add and take out. This window gets out of the way so you can see."));
            ui::setting(ui, "Move", t.tx("Editar na própria área de trabalho", "Edit on the desktop itself"), line, |_| {});
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui::primary(ui, t.tx("Editar área de trabalho", "Edit the desktop"), why.is_none() && !waiting).on_disabled_hover_text(why.unwrap_or_else(|| t.tx("Salvando o que você mudou.", "Saving what you changed."))).clicked() {
                    self.edit_asked = true;
                    ui.ctx().request_repaint();
                }
                if ui::act(ui, "RotateCcw", t.tx("Voltar ao anterior", "Go back to the previous one"), previous && !going).on_disabled_hover_text(t.tx("Ainda não há um desenho diferente deste para voltar.", "There is no desktop different from this one to go back to yet.")).clicked() {
                    let now = c.clone();
                    self.back.start(ui.ctx(), move || {
                        let data = dh_core::settings::data_dir();
                        // read before this one takes its place: pressing again comes back here
                        let was = files::previous(&data).ok_or("no-previous")?;
                        files::remember(&data, &now).map_err(|e| e.to_string())?;
                        Ok(was)
                    });
                }
                if waiting || going {
                    ui::spinner(ui);
                }
            });
        });
        if self.returned.as_ref() == Some(&*c) {
            ui.add_space(8.0);
            ui::notice(ui, P.ok, t.tx("Voltou ao que era antes da última edição. Aperte Voltar ao anterior outra vez para desfazer.", "It is back to what it was before the last edit. Press Go back again to undo it."));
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
            self.paint(ui, at, picture, mine::INSIDE);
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
            if ui::act(ui, "RefreshCw", t.tx("Testar de novo", "Test again"), c.on && !self.work.running()).on_disabled_hover_text(t.tx("Ele testa o que está ligado.", "It tests what is on.")).clicked() {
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
            ui::card(ui, |ui| ui::setting(ui, "Camera", t.tx("Print da tela", "Screenshots"), t.tx("Com o DarkHub aberto, o PrintScreen e o Win+Shift+S abrem a captura do DarkHub no lugar da do Windows. A chave fica no Susuya.", "With DarkHub open, PrintScreen and Win+Shift+S open the capture of DarkHub in place of the one of Windows. The switch is in Susuya."), |ui| {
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
        if self.pc.build != 0 && self.pc.build < ELEVEN {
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
                    let left = |p: &&String| !f.except.iter().any(|e| e.eq_ignore_ascii_case(p));
                    if self.open.running() {
                        ui.label(RichText::new(t.tx("Procurando", "Looking")).color(P.muted));
                    } else if !self.programs.iter().any(|p| left(&p)) {
                        ui.label(RichText::new(t.tx("Nenhum outro programa aberto", "No other program is open")).color(P.muted));
                    }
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
                if removable(ui, t, p) {
                    gone = Some(n);
                }
            }
            if let Some(n) = gone {
                f.except.remove(n);
            }
        });
    }
}

/// A line of a list, with the button that takes it away always in sight, whatever its length.
fn removable(ui: &mut Ui, t: &I18n, text: &str) -> bool {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let gone = ui::small(ui, t.tx("Tirar", "Remove")).clicked();
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(34.0);
            ui.add(Label::new(RichText::new(text).font(theme::mono(12.0)).color(P.muted)).truncate()).on_hover_text(text);
        });
        gone
    }).inner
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
/// `closed`: it should be there, and it is known that it is not.
fn status(t: &I18n, c: &Config, s: &Seen, working: bool, closed: bool) -> (String, Color32) {
    let (text, color) = match (c.on, s.alive) {
        (false, true) if working => (t.tx("Devolvendo o Windows", "Giving Windows back"), P.muted),
        (false, _) => (t.tx("Desligado. Ligar veste o Windows com este tema: papel de parede vivo, barra, dock, widgets e ponteiros. Desligar devolve tudo como estava.", "Off. Turning it on dresses Windows in this theme: live wallpaper, bar, dock, widgets and pointers. Turning it off gives everything back as it was."), P.muted),
        (true, false) if closed && s.owes => (t.tx("Fechou. Devolvendo o Windows", "It closed. Giving Windows back"), P.warn),
        (true, false) if closed => (t.tx("Fechou, e o Windows está como era.", "It closed, and Windows is as it was."), P.warn),
        (true, false) => (t.tx("Abrindo", "Opening"), P.muted),
        (true, true) if s.stuck => (t.tx("O programa da área de trabalho não está respondendo", "The desktop program is not answering"), P.warn),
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
                Why::Slow => (t.tx("Parado para não pesar na sua placa de vídeo. Escolha Ao vivo abaixo para mexer mesmo assim.", "Stopped so as not to weigh on your graphics card. Choose Live below to move anyway."), P.ok),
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
fn trouble(t: &I18n, c: &Config, s: &Seen) -> Option<(Color32, String)> {
    if let Some((_, why)) = s.state.scene_fell.as_ref().filter(|_| s.alive) {
        return Some((P.bad, t.tx("O papel de parede que se mexe caiu três vezes em um minuto e ficou só a imagem parada. O resto da área de trabalho continua como estava. Motivo: {e}", "The moving wallpaper fell three times in a minute, and only the still picture was left. The rest of the desktop goes on as it was. Reason: {e}").replace("{e}", why)));
    }
    if s.alive && s.state.shell_fell {
        return Some((P.bad, t.tx("A barra e os widgets caíram três vezes em um minuto, e a barra do Windows voltou. Mude qualquer opção aqui para tentar de novo. Motivo: {e}", "The bar and the widgets fell three times in a minute, and the bar of Windows is back. Change any option here to try again. Reason: {e}").replace("{e}", &s.state.error)));
    }
    if s.alive && !s.state.error.is_empty() {
        // the words of ffmpeg and of Windows say little to who only chose a file
        if s.state.error == "no-room" {
            return Some((P.warn, plain(t, &s.state.error)));
        }
        if c.video.is_some() && s.state.show == Show::Still(Why::Failed) {
            return (!s.lost).then(|| (P.warn, t.tx("Este arquivo não pôde ser tocado como vídeo. Escolha outro. Motivo: {e}", "This file could not be played as a video. Choose another one. Reason: {e}").replace("{e}", &s.state.error)));
        }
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
        "stuck" => t.tx("O programa da área de trabalho não respondeu ao pedido de sair. O que era do Windows foi devolvido; sair da sua conta e entrar de novo fecha o que sobrou.", "The desktop program did not answer when asked to leave. What was of Windows was given back; signing out and in again closes what is left.").into(),
        "kind" => t.tx("Este arquivo não é um vídeo nem um GIF. Servem MP4, MKV, WebM, MOV, AVI, WMV e GIF.", "This file is not a video nor a GIF. MP4, MKV, WebM, MOV, AVI, WMV and GIF will do.").into(),
        "empty" => t.tx("Este arquivo está vazio. O download dele pode não ter terminado.", "This file is empty. Its download may not have finished.").into(),
        "gone" => t.tx("Não foi possível abrir este arquivo. Ele pode ter saído do lugar ou estar em um disco desligado.", "This file could not be opened. It may have moved, or be on a disk that is not plugged in.").into(),
        "no-room" => t.tx("Falta espaço no disco do Windows para preparar o vídeo. Libere pelo menos 2 GB e escolha o vídeo de novo.", "There is no room on the disk of Windows to get the video ready. Free at least 2 GB and choose the video again.").into(),
        "stopped" => t.tx("A tarefa parou no meio. Tente de novo.", "The task stopped halfway. Try again.").into(),
        "no-shell" => t.tx("A área de trabalho ainda não está pronta para ser editada. Espere um instante e tente de novo.", "The desktop is not ready to be edited yet. Wait a moment and try again.").into(),
        "no-previous" => t.tx("Não há um anterior para voltar.", "There is no previous one to go back to.").into(),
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
    use crate::engine::fake;
    use desk_model::sections::When;
    use dh_core::Page as _;
    use dh_core::i18n::Lang;
    use dh_core::sensors::Sensors;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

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
    fn made(c: Config, mut s: Seen, tab: Tab) -> Page {
        s.alive &= c.on;
        s.shell = s.alive;
        // what the page reads later says the same
        desk_model::files::save(&engine::data().join(desk_model::files::STATE), &s.state).unwrap();
        engine::fake::change(|p| (p.alive, p.with_windows) = (s.alive, s.with_windows));
        if c != Config::default() {
            desk_model::files::save(&fake::file(), &c).unwrap();
        }
        Page { config: Some(c.clone()), keep: Arc::new(Mutex::new(Keeper { known: c, ..Default::default() })), pc: engine::Pc { build: 26300, battery: true, ..engine::pc() }, tab, looked: Some(Instant::now() + Duration::from_secs(3600)), seen: Some(s), found: Some(vec![Found { title: "Rain".into(), video: "D:/x/rain.mp4".into(), picture: None }]), ..Default::default() }
    }
    /// What is in the file that the engine reads.
    fn written() -> Config {
        desk_model::files::load(&fake::file()).unwrap_or_default()
    }
    #[track_caller]
    fn wait(h: &mut Harness<'static, Page>, done: impl Fn(&Page) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !done(h.state()) || h.state().busy() {
            assert!(Instant::now() < until, "{:?} {:?} {:?}", h.state().error, h.state().config, fake::now());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.run_steps(2);
    }
    /// Another program held the file for a moment, and the person went on choosing.
    #[test]
    fn a_choice_that_was_not_saved_goes_with_the_next_one() {
        let _one = fake::clean();
        let (was, k) = (Config::default(), Shared::default());
        desk_model::files::save(&fake::file(), &was).unwrap();
        let one = Config { tone: IVORY.into(), ..was.clone() };
        let two = Config { tinted: !was.tinted, ..one.clone() };
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(fake::file()).unwrap(); // others may only read
        (hold(&k).known, hold(&k).want) = (was.clone(), Some((one, None)));
        keep_all(&k);
        assert!(hold(&k).done.take().is_some_and(|r| r.is_err()) && written() == was);
        drop(held);
        hold(&k).want = Some((two.clone(), None));
        keep_all(&k);
        assert!(hold(&k).done.take() == Some(Ok(())) && written() == two, "{:?}", written());
    }
    #[test]
    fn every_state_has_its_words() {
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let on = Config { on: true, ..Default::default() };
            let mut all = std::collections::HashSet::new();
            let why = [Why::Asked, Why::Game, Why::Battery, Why::Contrast, Why::Remote, Why::Calm, Why::NoCard, Why::Slow, Why::Away, Why::NoPlace, Why::Baking, Why::Failed];
            for s in why.map(Show::Still).into_iter().chain([Show::Live, Show::Video, Show::Off]) {
                assert!(all.insert(status(&t, &on, &seen(s), false, false).0), "{s:?}");
            }
            assert!(trouble(&t, &on, &seen(Show::Live)).is_none());
            assert!(trouble(&t, &on, &Seen { rival: Some("Rainmeter"), ..seen(Show::Live) }).unwrap().1.contains("Rainmeter"));
        }
    }
    #[test]
    fn the_big_button_turns_it_on_and_off() {
        let _one = fake::clean();
        for tab in [Tab::Wallpaper, Tab::Style, Tab::Bars, Tab::Windows, Tab::Test] {
            let mut h = screen(made(Config::default(), seen(Show::Off), tab), Lang::En);
            h.run_steps(3);
            for (button, on) in [("Put it on the desktop", true), ("Turn off and give Windows back", false)] {
                h.get_by_label(button).click();
                h.run_steps(4);
                // on the disk, on the desktop and with Windows: not only on the page
                wait(&mut h, |_| written().on == on && fake::now().alive == on && fake::now().with_windows == on);
                assert!(written().startup == on && h.state().error.is_none(), "{button}");
            }
        }
    }
    #[test]
    fn a_choice_changes_only_what_was_chosen() {
        let _one = fake::clean();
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
        let _one = fake::clean();
        let mut h = screen(made(Config::default(), seen(Show::Off), Tab::Windows), Lang::En);
        h.state_mut().programs = vec!["claude.exe".into(), "notes.exe".into()];
        h.run_steps(3);
        h.get_by_label("Small").click();
        h.get_by_label("Lit").click();
        h.run_steps(3);
        let f = |h: &Harness<'static, Page>| h.state().config.clone().unwrap().frames;
        assert_eq!((f(&h).corners, f(&h).border, f(&h).on), (Corners::Small, Border::Lit, true));
        wait(&mut h, |p| p.current);
        h.state_mut().config.as_mut().unwrap().frames.except.push("claude.exe".into());
        h.state_mut().held = true;
        h.run_steps(3);
        wait(&mut h, |_| written().frames.except.len() == 1);
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(f(&h).except.is_empty());
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Use the explorer of DarkHub").click();
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Menu of the right button").click();
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Dress the windows in the theme").click();
        h.run_steps(3);
        assert!(!f(&h).on && !h.state().config.as_ref().unwrap().files && !h.state().config.as_ref().unwrap().menu && h.query_by_label("Square").is_none());
        // on Windows 10 there is nothing to choose
        h.state_mut().pc.build = 19045;
        h.run_steps(3);
        assert!(h.query_by_label_contains("depend on Windows 11").is_some());
    }
    #[test]
    fn the_desktop_is_changed_in_every_way() {
        let _one = fake::clean();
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
        h.get_by_label("Adjustments back to the theme").click();
        h.run_steps(3);
        assert_eq!((c(&h).custom, c(&h).tone.as_str()), (Default::default(), "#3b82f6"));
        h.get_by_label_contains("Undo").click();
        h.run_steps(3);
        assert!(c(&h).custom.half_day && h.query_by_label_contains("Undo").is_none());
        wait(&mut h, |p| Some(written()) == p.config);
    }
    #[test]
    fn an_old_windows_is_told_so() {
        let _one = fake::clean();
        let mut p = made(Config::default(), seen(Show::Off), Tab::Wallpaper);
        p.pc.build = 19045;
        let mut h = screen(p, Lang::En);
        h.run_steps(3);
        assert!(h.query_by_label_contains("Experimental on Windows 10").is_some());
        h.state_mut().pc.build = 18363;
        h.run_steps(3);
        assert!(h.query_by_label_contains("Needs Windows 10 2004").is_some() && h.query_by_label("Put it on the desktop").is_none());
    }

    use egui::accesskit::Role as R;
    fn page(c: Config, tab: Tab) -> Harness<'static, Page> {
        let mut h = screen(made(c, Seen { alive: true, ..seen(Show::Live) }, tab), Lang::En);
        h.set_size(vec2(1100.0, 3600.0));
        h.run_steps(3);
        h
    }
    /// Every switch, tile and choice of the page is pressed, and what it changed is looked for in the file of the engine.
    #[test]
    fn every_button_reaches_the_file() {
        let _one = fake::clean();
        let on = || Config { on: true, startup: true, ..Default::default() };
        // a button, how it is found, and what it must have changed
        type Is = fn(&Config) -> bool;
        let all: Vec<(Tab, Config, R, &str, Is)> = vec![
            (Tab::Wallpaper, on(), R::RadioButton, "Ivory Eclipse", |c| c.tone == IVORY),
            (Tab::Wallpaper, Config { tone: IVORY.into(), ..on() }, R::RadioButton, "Red Eclipse", |c| c.tone.is_empty()),
            (Tab::Wallpaper, Config { video: Some("D:/x/rain.mp4".into()), tone: "#112233".into(), ..on() }, R::RadioButton, "Eclipse in your colour", |c| c.video.is_none() && c.tone == "#112233"),
            (Tab::Wallpaper, on(), R::RadioButton, "Rain", |c| c.video == Some("D:/x/rain.mp4".into())),
            (Tab::Wallpaper, Config { own: Some("D:/x/mine.mp4".into()), ..on() }, R::RadioButton, "Your video or GIF", |c| c.video == Some("D:/x/mine.mp4".into())),
            (Tab::Wallpaper, on(), R::Button, "Live", |c| c.mode == Mode::Live),
            (Tab::Wallpaper, on(), R::Button, "Video", |c| c.mode == Mode::Baked),
            (Tab::Wallpaper, on(), R::Button, "Still", |c| c.mode == Mode::Still),
            (Tab::Wallpaper, Config { mode: Mode::Still, ..on() }, R::Button, "Automatic", |c| c.mode == Mode::Auto),
            (Tab::Wallpaper, Config { mode: Mode::Still, video: Some("D:/x/rain.mp4".into()), ..on() }, R::Button, "Moving", |c| c.mode == Mode::Auto),
            (Tab::Wallpaper, on(), R::Switch, "Answer to the sound of the PC", |c| !c.music),
            (Tab::Wallpaper, on(), R::Switch, "Go on with the battery", |c| c.battery),
            (Tab::Style, on(), R::RadioButton, "Like macOS", |c| c.custom.dock_grow == Some(1.7)),
            (Tab::Style, on(), R::RadioButton, "Like GNOME", |c| c.dock_hides && c.custom.hide.len() == 2),
            (Tab::Style, on(), R::RadioButton, "Like KDE", |c| c.bars == Layout::Single && !c.custom.bar_center),
            (Tab::Style, on(), R::RadioButton, "Like Windows 11", |c| c.bars == Layout::Single && c.custom.bar_center),
            (Tab::Style, on(), R::RadioButton, "Minimal", |c| c.bars == Layout::Dock && c.dock_hides),
            (Tab::Style, on(), R::RadioButton, "Bar of Windows", |c| c.bars == Layout::Windows),
            (Tab::Style, Config { bars: Layout::Dock, ..on() }, R::RadioButton, "Eclipse. ", |c| c.bars == Layout::Theme),
            (Tab::Style, on(), R::RadioButton, "Green", |c| c.tone == "#22c55e"),
            (Tab::Style, on(), R::Button, "All", |c| c.custom.clock == desk_model::custom::Clock::All),
            (Tab::Style, on(), R::Switch, "12-hour clock", |c| c.custom.half_day),
            (Tab::Style, on(), R::Button, "Smooth", |c| c.pace == desk_model::files::Pace::Smooth),
            (Tab::Style, on(), R::Switch, "Close the drawing in games", |c| c.free),
            (Tab::Bars, on(), R::RadioButton, "One bar", |c| c.bars == Layout::Single),
            (Tab::Bars, on(), R::RadioButton, "Only the dock", |c| c.bars == Layout::Dock),
            (Tab::Bars, on(), R::RadioButton, "The one of Windows", |c| c.bars == Layout::Windows),
            (Tab::Bars, Config { bars: Layout::Windows, ..on() }, R::RadioButton, "Bar and dock", |c| c.bars == Layout::Theme),
            (Tab::Bars, on(), R::Switch, "Hide the dock", |c| c.dock_hides),
            (Tab::Bars, on(), R::Switch, "Start menu of DarkHub", |c| !c.start),
            (Tab::Bars, on(), R::Switch, "Alt+Tab of DarkHub", |c| !c.switcher),
            (Tab::Bars, on(), R::Switch, "Icons in the tone of the theme", |c| !c.tinted),
            (Tab::Bars, on(), R::Switch, "Bar only on the main monitor", |c| c.custom.bar_main),
            (Tab::Bars, on(), R::Switch, "Dock on every monitor", |c| c.custom.dock_all),
            (Tab::Bars, Config { bars: Layout::Single, ..on() }, R::Switch, "Bar at the top", |c| c.custom.bar_top),
            (Tab::Bars, on(), R::Button, "Recycle Bin", |c| c.custom.hide == ["recycle-bin"]),
            (Tab::Bars, on(), R::Switch, "Show the widgets", |c| !c.widgets),
            (Tab::Bars, on(), R::Switch, "Keep the icons of the desktop", |c| c.icons),
            (Tab::Bars, Config { projects: vec!["C:/a".into()], ..on() }, R::Button, "Remove", |c| c.projects.is_empty()),
            (Tab::Windows, on(), R::Switch, "Dress the windows in the theme", |c| !c.frames.on),
            (Tab::Windows, on(), R::Button, "Square", |c| c.frames.corners == Corners::Square),
            (Tab::Windows, on(), R::Button, "None", |c| c.frames.border == Border::Hidden),
            (Tab::Windows, on(), R::Switch, "Title bar in the colour of the theme", |c| !c.frames.title),
            (Tab::Windows, on(), R::Switch, "Use the explorer of DarkHub", |c| !c.files),
            (Tab::Windows, on(), R::Switch, "Menu of the right button", |c| !c.menu),
            (Tab::Windows, on(), R::Switch, "Dark mode", |c| !c.look.dark),
            (Tab::Windows, on(), R::Switch, "Accent colour", |c| !c.look.accent),
            (Tab::Windows, on(), R::Switch, "Mouse pointers", |c| !c.look.cursors),
            (Tab::Windows, on(), R::Switch, "Windows sounds", |c| c.look.sounds),
        ];
        for (tab, c, role, name, is) in all {
            assert!(!is(&c), "{name} proves nothing");
            let mut h = page(c.clone(), tab);
            assert_eq!(h.state().config.as_ref(), Some(&c), "drawing {tab:?} changed something");
            let l: Vec<_> = h.query_all_by_role(role).filter(|n| n.accesskit_node().label().is_some_and(|l| if name.ends_with(' ') || role != R::RadioButton { l == name || role == R::RadioButton && l.starts_with(name) } else { l == name || l.starts_with(&format!("{name}. ")) })).collect();
            assert_eq!(l.len(), 1, "{name} in {tab:?}");
            l[0].click();
            drop(l);
            h.run_steps(3);
            wait(&mut h, |p| is(&written()) && p.config.as_ref() == Some(&written()));
            assert!(fake::now().told.contains(&desk_model::files::RELOAD), "{name}: the engine was not told");
        }
    }
    #[test]
    fn a_widget_of_each_set_reaches_the_theme() {
        let _one = fake::clean();
        let mut theme = desk_model::theme::Theme::read(include_str!("../../../desk/themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        for (n, set) in ["Code", "Play", "Focus"].into_iter().enumerate() {
            let mut h = page(Config { on: true, ..Default::default() }, Tab::Bars);
            h.get_by_label(set).click();
            h.run_steps(3);
            h.get_all_by_label("Right").nth(2).unwrap().click(); // the dock, the repositories, the ports
            h.run_steps(3);
            wait(&mut h, |p| !written().custom.widgets.is_empty() && p.config.as_ref() == Some(&written()));
            written().custom.theme(&mut theme);
            assert!(theme.profiles[n].widgets.iter().any(|w| w.name() == "ports" && w.at == "right"), "{set}");
        }
    }
    /// A slider that is dragged draws at once and is written when it is let go.
    #[test]
    fn a_drag_is_one_change() {
        let _one = fake::clean();
        let mut h = page(Config { on: true, ..Default::default() }, Tab::Style);
        let r = h.get_by_role_and_label(R::Slider, "Size of the ring").rect();
        let to = |h: &mut Harness<'static, Page>, x: f32| {
            h.event(egui::Event::PointerMoved(pos2(x, r.center().y)));
            h.step();
        };
        let press = |h: &mut Harness<'static, Page>, x: f32, pressed| {
            h.event(egui::Event::PointerButton { pos: pos2(x, r.center().y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.step();
        };
        to(&mut h, r.center().x);
        press(&mut h, r.center().x, true);
        for n in 0..60 {
            to(&mut h, r.center().x + n as f32);
            std::thread::sleep(Duration::from_millis(2));
        }
        let now = h.state().config.clone().unwrap().custom.ring;
        let there = h.get_by_role_and_label(R::Slider, "Size of the ring").rect();
        assert!(now > 1.0, "{now}: the slider was at {r:?} and is at {there:?}");
        assert!(fake::now().told.is_empty() && written().custom.ring == 1.0, "written before it was let go: {:?}", fake::now().told);
        press(&mut h, r.center().x + 60.0, false);
        wait(&mut h, |p| Some(&written()) == p.config.as_ref() && written().custom.ring > 1.0);
        assert_eq!(fake::now().told.len(), 1);
    }
    /// Every slider writes its own number, and only it.
    #[test]
    fn every_slider_reaches_the_file() {
        let _one = fake::clean();
        type Of = fn(&mut desk_model::custom::Custom);
        let all: [(Tab, &str, Of); 11] = [
            (Tab::Style, "Size of the ring", |c| c.ring = 0.0),
            (Tab::Style, "Place from the left", |c| c.place = None),
            (Tab::Style, "Place from the top", |c| c.place = None),
            (Tab::Style, "Strength of the lines", |c| c.lines = 0.0),
            (Tab::Bars, "Height of the bar", |c| c.bar_size = 0.0),
            (Tab::Bars, "Background of the bar", |c| c.bar_fill = None),
            (Tab::Bars, "Size of the dock", |c| c.dock_size = 0.0),
            (Tab::Bars, "Grow under the mouse", |c| c.dock_grow = None),
            (Tab::Bars, "Background of the dock", |c| c.dock_fill = None),
            (Tab::Bars, "Size of the widgets", |c| c.widget_size = 0.0),
            (Tab::Bars, "Background of the widgets", |c| c.widget_fill = None),
        ];
        for (tab, name, forget) in all {
            let was = Config { on: true, ..Default::default() };
            let mut h = page(was.clone(), tab);
            let r = h.get_by_role_and_label(R::Slider, name).rect();
            let at = pos2(r.left() + r.width() * 0.2, r.center().y);
            h.event(egui::Event::PointerMoved(at));
            h.step();
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
                h.step();
            }
            wait(&mut h, |p| written() != was && p.config.as_ref() == Some(&written()));
            let (mut now, mut before) = (written(), was);
            forget(&mut now.custom);
            forget(&mut before.custom);
            assert_eq!(now, before, "{name} changed something else");
        }
    }
    #[test]
    fn opening_with_windows_is_one_click() {
        let _one = fake::clean();
        let c = Config { on: true, startup: true, ..Default::default() };
        let mut h = screen(made(c, Seen { alive: true, with_windows: true, ..seen(Show::Live) }, Tab::Test), Lang::En);
        h.run_steps(3);
        for on in [false, true] {
            assert_ne!(fake::now().with_windows, on);
            h.get_by_role_and_label(R::Switch, "Open with Windows").click();
            h.run_steps(3);
            wait(&mut h, |_| written().startup == on && fake::now().with_windows == on);
        }
    }
    /// The first opening takes seconds. What is changed in them, and the page that is left, must not be lost.
    #[test]
    fn changes_while_it_opens_arrive_too() {
        let _one = fake::clean();
        let mut h = page(Config::default(), Tab::Style);
        fake::change(|p| p.slow = Duration::from_secs(3));
        h.get_by_label("Put it on the desktop").click();
        h.run_steps(3);
        assert!(h.state().busy() && h.query_by_label("Opening").is_some());
        for colour in ["Blue", "Green", "Pink"] {
            h.get_by_label(colour).click();
            h.run_steps(3);
        }
        // the page is not drawn any more: nobody but the thread takes it there
        let until = Instant::now() + Duration::from_secs(10);
        while written().tone != "#ec4899" && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!((written().tone.as_str(), written().on, written().startup), ("#ec4899", true, true));
        wait(&mut h, |p| p.seen.as_ref().is_some_and(|s| s.alive && s.with_windows));
        assert_eq!(fake::now().opened, 1);
        assert!(fake::now().told.len() <= 2, "the ones in between are not needed: {:?}", fake::now().told);
        // on and off as fast as one can press
        for _ in 0..3 {
            h.get_by_label("Turn off and give Windows back").click();
            h.run_steps(2);
            h.get_by_label("Put it on the desktop").click();
            h.run_steps(2);
        }
        wait(&mut h, |p| p.current);
        assert!(fake::now().alive && written().on && fake::now().with_windows);
    }
    #[test]
    fn closing_darkhub_saves_what_was_being_changed() {
        let _one = fake::clean();
        let mut p = made(Config { on: true, ..Default::default() }, Seen { alive: true, ..seen(Show::Live) }, Tab::Style);
        p.config.as_mut().unwrap().custom.ring = 1.3;
        p.held = true;
        assert!(written().custom.ring == 1.0);
        p.close().unwrap()();
        assert_eq!(written().custom.ring, 1.3);
        p.held = false;
        assert!(p.close().is_none());
    }
    #[test]
    fn an_engine_that_is_not_there_is_said_and_can_be_opened_again() {
        let _one = fake::clean();
        // an antivirus took the program
        let mut h = page(Config::default(), Tab::Wallpaper);
        fake::change(|p| p.there = false);
        h.get_by_label("Put it on the desktop").click();
        h.run_steps(3);
        wait(&mut h, |p| p.error.is_some());
        assert!(h.query_by_label_contains("is not in the folder of DarkHub").is_some() && !written().on);
        // it opens and closes at once
        fake::change(|p| (p.there, p.opens) = (true, false));
        h.state_mut().config = Some(Config::default());
        h.run_steps(2);
        h.get_by_label("Put it on the desktop").click();
        h.run_steps(3);
        wait(&mut h, |p| p.error.is_some() && p.current);
        assert!(h.query_by_label_contains("closed as soon as it opened").is_some() && h.query_by_label("Opening").is_none());
        // and one press is enough to try again
        fake::change(|p| p.opens = true);
        h.get_by_label("Turn it on again").click();
        h.run_steps(3);
        wait(&mut h, |p| p.current);
        assert!(fake::now().alive && h.query_by_label("Turn off and give Windows back").is_some());
        // it dies later, by the hand of the person or by a fall
        fake::change(|p| p.alive = false);
        h.state_mut().looked = None;
        wait(&mut h, |p| p.seen.as_ref().is_some_and(|s| !s.alive));
        assert!(h.query_by_label_contains("It closed").is_some());
        h.get_by_label("Leave it off").click();
        h.run_steps(3);
        wait(&mut h, |p| p.current && !written().on);
        assert!(!written().startup && !fake::now().with_windows && h.query_by_label("Put it on the desktop").is_some());
    }
    #[test]
    fn a_video_that_does_not_serve_says_why() {
        let _one = fake::clean();
        let mut h = page(Config { on: true, video: Some("Z:/gone/rain.mp4".into()), ..Default::default() }, Tab::Style);
        h.state_mut().looked = None;
        wait(&mut h, |p| p.current);
        assert!(h.query_by_label_contains("The chosen video is not where it was").is_some() && h.query_by_label("Choose another video").is_some());
        assert!(h.query_by_label_contains("With a video there is no ring").is_some() && h.query_by_label("Strength of the lines").is_none());
        let t = I18n::new(Lang::En);
        for e in ["kind", "empty", "gone", "stuck", "closed", "account", "missing", "stopped", "missing-files", "no-room", "no-shell", "no-previous"] {
            assert!(!plain(&t, e).starts_with("It did not work"), "{e}");
        }
        let mut s = seen(Show::Still(Why::Failed));
        s.state.error = "Invalid data found".into();
        let c = Config { on: true, video: Some("a.mp4".into()), ..Default::default() };
        assert!(trouble(&t, &c, &s).unwrap().1.contains("Choose another one"));
        s.lost = true;
        assert!(trouble(&t, &c, &s).is_none());
    }
    #[test]
    fn a_wallpaper_that_fell_is_said_and_can_be_tried_again() {
        let _one = fake::clean();
        let c = Config { on: true, ..Default::default() };
        let mut s = seen(Show::Still(Why::Failed));
        s.state.scene_fell = Some(("live a".into(), "device removed".into()));
        desk_model::files::save(&fake::file(), &c).unwrap();
        fake::change(|p| p.alive = true);
        let mut h = screen(made(c.clone(), s, Tab::Bars), Lang::En);
        h.run_steps(3);
        assert!(h.query_by_label_contains("The rest of the desktop goes on as it was. Reason: device removed").is_some());
        h.get_by_label("Try again").click();
        h.run_steps(3);
        wait(&mut h, |_| fake::now().told.contains(&desk_model::files::TEST));
        // widgets of the set in use that found no place, and the same set only
        let mut s = seen(Show::Live);
        s.out = ("code".into(), vec!["ports".into()]);
        for (set, there) in [("Code", true), ("Play", false)] {
            let mut h = screen(made(c.clone(), s.clone(), Tab::Bars), Lang::En);
            h.set_size(vec2(1100.0, 3600.0)); // below the window nothing is clicked
            h.run_steps(3);
            h.get_by_label(set).click();
            h.run_steps(3);
            h.get_all_by_label("Right").nth(2).unwrap().click();
            h.run_steps(3);
            assert_eq!(h.query_by_label_contains("It did not fit on the main monitor").is_some(), there, "{set}");
        }
    }
    /// The bar has a menu of its own: what it changes shows here, and what is changed here does not undo it.
    #[test]
    fn the_desktop_changes_the_file_too() {
        let _one = fake::clean();
        let was = Config { on: true, ..Default::default() };
        let mut h = page(was.clone(), Tab::Windows);
        desk_model::files::save(&fake::file(), &Config { bars: Layout::Windows, ..was }).unwrap();
        h.get_by_role_and_label(R::Switch, "Windows sounds").click();
        h.run_steps(3);
        wait(&mut h, |p| p.current);
        assert!(written().look.sounds && written().bars == Layout::Windows && h.state().config == Some(written()));
    }
    /// What `show` costs the window, in every tab. A build for development: the published one is faster.
    #[test]
    fn a_frame_is_quick() {
        let _one = fake::clean();
        for tab in [Tab::Wallpaper, Tab::Style, Tab::Bars, Tab::Windows, Tab::Test] {
            let mut p = made(Config { on: true, tone: "#3b82f6".into(), ..Default::default() }, Seen { alive: true, ..seen(Show::Live) }, tab);
            p.found = Some((0..400).map(|n| Found { title: format!("Rain {n}"), video: format!("D:/x/{n}.mp4").into(), picture: Some(format!("D:/x/{n}.jpg").into()) }).collect());
            p.all = true;
            let mut h = screen(p, Lang::Pt);
            h.run_steps(20);
            let mut all: Vec<Duration> = (0..60).map(|_| {
                let t = Instant::now();
                h.step();
                t.elapsed()
            }).collect();
            all.sort();
            println!("{tab:?}: {:?} usual, {:?} worst", all[30], all[59]);
            assert!(all[30] < Duration::from_millis(40), "{tab:?} {:?}", all[30]);
        }
    }
    /// Nothing goes past the edge, where nobody would find it: 960x600 is the smallest window, 1366x820 the usual one.
    #[test]
    fn everything_fits_in_the_window() {
        let _one = fake::clean();
        let long = "a-name-of-a-program-that-never-ends-".repeat(8);
        let states = |tab| {
            let on = Config { on: true, ..Default::default() };
            let video: PathBuf = format!("Z:/{long}.mp4").into();
            let mut lost = made(Config { video: Some(video.clone()), own: Some(video), ..on.clone() }, Seen { alive: true, lost: true, cost: Some((1.2, 90 << 20)), ..seen(Show::Still(Why::Failed)) }, tab);
            (lost.current, lost.file) = (true, File::Broken);
            let mut full = on.clone();
            (full.tone, full.projects, full.frames.except) = ("#3b82f6".into(), vec![format!("C:/{long}").into()], vec![long.clone()]);
            let mut full = made(full, Seen { alive: true, cost: Some((1.2, 90 << 20)), ..seen(Show::Still(Why::Calm)) }, tab);
            full.current = true;
            let mut closed = made(on.clone(), seen(Show::Off), tab);
            (closed.current, closed.error) = (true, Some("closed".into()));
            let mut sets = own(on);
            let s = &mut sets.custom.sections[0];
            s.name = "A name that is long enough".into();
            s.when = vec![When::Hours { from: 0, to: 60 }, When::Program { exe: "game.exe".into() }, When::Monitor { id: "ab".into() }];
            let mut sets = made(sets, Seen { alive: true, ..seen(Show::Live) }, tab);
            sets.current = true;
            vec![made(Config::default(), seen(Show::Off), tab), lost, full, closed, sets]
        };
        for (lang, wide) in [(Lang::Pt, 826.0), (Lang::En, 826.0), (Lang::Pt, 1026.0), (Lang::En, 1026.0)] {
            for tab in [Tab::Wallpaper, Tab::Style, Tab::Bars, Tab::Windows, Tab::Test] {
                for (n, p) in states(tab).into_iter().enumerate() {
                    let mut h = screen(p, lang);
                    h.set_size(vec2(wide + 16.0, 4000.0));
                    h.run_steps(4);
                    for node in h.query_all_by(|n| n.raw_bounds().is_some()) {
                        let r = node.rect();
                        assert!(r.left() >= -0.5 && r.right() <= wide + 16.5, "{lang:?} {tab:?} state {n} {wide}: {:?} at {r:?}", node.accesskit_node().label());
                    }
                }
            }
        }
    }
    /// The sets of the person, as the editor of the desktop leaves them.
    fn own(mut c: Config) -> Config {
        c.custom.own(&desk_model::theme::Theme::read(include_str!("../../../desk/themes/pokeralho.eclipse/darkhub-theme.json")).unwrap());
        c
    }
    fn names(c: &Config) -> Vec<&str> {
        c.custom.sections.iter().map(|s| s.name.as_str()).collect()
    }
    #[test]
    fn a_change_of_the_page_keeps_what_it_does_not_know_and_the_old_file() {
        let _one = fake::clean();
        let old = r#"{"on":true,"later":{"x":1},"custom":{"soon":[1]}}"#;
        let mut h = page(Config { on: true, ..Default::default() }, Tab::Windows);
        std::fs::write(fake::file(), old).unwrap();
        h.get_by_role_and_label(R::Switch, "Windows sounds").click();
        h.run_steps(3);
        wait(&mut h, |p| p.current && written().look.sounds);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(fake::file()).unwrap()).unwrap();
        assert_eq!((&v["later"]["x"], &v["custom"]["soon"][0], &v["version"]), (&1.into(), &1.into(), &files::VERSION.into()));
        assert_eq!(std::fs::read_to_string(engine::data().join(files::OLD)).unwrap(), old);
    }
    #[test]
    fn going_back_and_back_again() {
        let _one = fake::clean();
        let now = Config { on: true, dock_hides: true, tone: IVORY.into(), ..Default::default() };
        let was = Config { dock_hides: false, tone: String::new(), widgets: false, ..now.clone() };
        files::remember(&dh_core::settings::data_dir(), &was).unwrap();
        let mut h = page(now.clone(), Tab::Bars);
        let there = |h: &mut Harness<'static, Page>| {
            h.state_mut().looked = None;
            // the one read before the last change says what is there already
            wait(h, |p| p.seen.as_ref().and_then(|s| s.previous.as_ref()).zip(p.config.as_ref()).is_some_and(|(was, c)| was.dock_hides != c.dock_hides));
            h.get_by_label("Go back to the previous one").click();
            h.run_steps(3);
        };
        there(&mut h);
        // only what an edit changes goes back
        wait(&mut h, |p| !p.back.running() && !written().dock_hides);
        assert_eq!((written().widgets, written().tone.as_str()), (false, IVORY));
        assert!(h.query_by_label_contains("before the last edit").is_some());
        there(&mut h);
        wait(&mut h, |p| !p.back.running() && written().dock_hides);
        assert!(written().widgets && written().tone == IVORY);
    }
    #[test]
    fn the_button_that_edits_says_why_it_cannot() {
        let _one = fake::clean();
        for (c, s, why) in [
            (Config::default(), seen(Show::Off), "Turn the desktop on to edit"),
            (Config { on: true, ..Default::default() }, Seen { alive: false, ..seen(Show::Off) }, "The desktop is starting"),
            (Config { on: true, bars: Layout::Windows, widgets: false, ..Default::default() }, seen(Show::Live), "nothing to edit"),
        ] {
            let mut h = screen(made(c, s, Tab::Bars), Lang::En);
            h.set_size(vec2(1100.0, 3600.0));
            h.run_steps(3);
            assert!(h.get_by_label("Edit the desktop").accesskit_node().is_disabled(), "{why}");
            assert!(h.query_by_label_contains(why).is_some(), "{why}");
        }
        assert!(!fake::now().told.contains(&files::EDIT));
    }
    #[test]
    fn the_button_that_edits_asks_the_desktop_and_leaves_the_way() {
        let _one = fake::clean();
        let mut h = page(Config { on: true, ..Default::default() }, Tab::Bars);
        h.get_by_label("Edit the desktop").click();
        let mut left = false;
        for _ in 0..2000 {
            h.step();
            left |= h.output().viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Minimized(true)));
            if left {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(left && fake::now().told == [files::EDIT], "{:?}", fake::now().told);
    }
    #[test]
    fn sets_are_added_renamed_duplicated_and_deleted() {
        let _one = fake::clean();
        let mut h = page(own(Config { on: true, ..Default::default() }), Tab::Bars);
        h.set_size(vec2(1100.0, 5000.0));
        h.run_steps(3);
        let count = |h: &Harness<'static, Page>| h.state().config.as_ref().unwrap().custom.sections.len();
        let was = count(&h);
        h.get_by_label("New set").click();
        h.run_steps(3);
        wait(&mut h, |_| written().custom.sections.len() == was + 1);
        assert_eq!(names(&written()).last(), Some(&"New set"));
        h.get_by_role_and_label(R::TextInput, "Name of the set").focus();
        h.run_steps(3);
        h.get_by_role_and_label(R::TextInput, "Name of the set").type_text(" x");
        h.run_steps(3);
        assert_eq!(names(h.state().config.as_ref().unwrap()).last(), Some(&"New set x"));
        assert_eq!(names(&written()).last(), Some(&"New set"), "written while it was being typed");
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        wait(&mut h, |_| names(&written()).last() == Some(&"New set x"));
        h.get_by_label("Duplicate").click();
        h.run_steps(3);
        wait(&mut h, |_| written().custom.sections.len() == was + 2);
        assert_eq!(names(&written()).last(), Some(&"New set x 2"));
        h.get_by_label("Delete").click();
        h.run_steps(3);
        h.get_by_label("Delete the set").click();
        h.run_steps(3);
        wait(&mut h, |_| written().custom.sections.len() == was + 1);
        assert_eq!(names(&written()).last(), Some(&"New set x"));
        assert!(written().custom.widgets.is_empty());
        // what brings it
        h.get_by_label("Add hours").click();
        h.run_steps(3); // the other button moves down
        h.get_by_label("Add a program").click();
        h.run_steps(3);
        wait(&mut h, |_| written().custom.sections.iter().any(|s| s.when.len() == 2));
    }
    #[test]
    fn the_switches_of_a_set_of_the_person_put_and_take_widgets() {
        let _one = fake::clean();
        let mut c = own(Config { on: true, ..Default::default() });
        let s = &mut c.custom.sections[0];
        s.widgets.retain(|w| w.name() != "gpu");
        s.put("ports", Default::default()).unwrap();
        let mut h = page(c, Tab::Bars);
        h.set_size(vec2(1100.0, 5000.0));
        h.run_steps(3);
        let of = |kind: &str| written().custom.sections[0].widgets.iter().filter(|w| w.name() == kind).cloned().collect::<Vec<_>>();
        assert!(h.query_by_label_contains("2 of this kind").is_some());
        h.get_by_role_and_label(R::Switch, "Ports in use").click();
        h.run_steps(3);
        wait(&mut h, |_| of("ports").is_empty());
        h.get_by_role_and_label(R::Switch, "Graphics card").click();
        h.run_steps(3);
        wait(&mut h, |_| of("gpu").len() == 1);
        let w = &of("gpu")[0];
        assert!(w.place.is_none() && w.at == "right" && !w.id.is_empty(), "{w:?}");
        assert!(written().custom.widgets.is_empty());
    }
    #[test]
    fn the_dock_and_the_start_menu_have_their_new_choices() {
        let _one = fake::clean();
        let mut h = page(Config { on: true, ..Default::default() }, Tab::Bars);
        h.get_all_by_label("Left").next().unwrap().click(); // the dock comes before the widgets
        h.run_steps(3);
        wait(&mut h, |_| written().custom.dock_side == Some(desk_model::shell::Edge::Left));
        for name in ["Programs in a line", "Lines"] {
            let r = h.get_by_role_and_label(R::Slider, name).rect();
            let at = pos2(r.right() - 2.0, r.center().y);
            h.event(egui::Event::PointerMoved(at));
            h.step();
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
                h.step();
            }
        }
        wait(&mut h, |_| written().custom.start_size == Some([9, 6]));
    }
    /// The first opening: the page was started and never shown.
    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        let _one = fake::clean();
        let (ctx, t) = (Context::default(), I18n::new(Lang::En));
        let mut p = Page::default();
        assert!(!dh_core::Page::choose(&mut p, true, &t, &ctx) && p.background(&t).is_none());
        p.start(&ctx);
        let until = |f: &mut dyn FnMut() -> bool| assert!((0..2000).any(|_| f() || { std::thread::sleep(Duration::from_millis(5)); false }));
        until(&mut || p.background(&t).is_some()); // without being shown
        until(&mut || dh_core::Page::choose(&mut p, true, &t, &ctx));
        assert!(p.background(&t).unwrap().on && written().on && written().startup && fake::now().alive && fake::now().with_windows);
    }
    #[test]
    fn a_desktop_that_could_not_be_turned_on_is_not_said_to_be_on() {
        let _one = fake::clean();
        fake::change(|p| p.there = false);
        let (ctx, t) = (Context::default(), I18n::new(Lang::En));
        let mut p = Page::default();
        p.start(&ctx);
        assert!((0..2000).any(|_| dh_core::Page::choose(&mut p, true, &t, &ctx) || { std::thread::sleep(Duration::from_millis(5)); false }));
        assert!(!p.background(&t).unwrap().on && !p.config.as_ref().unwrap().startup && !written().on && !fake::now().alive);
        assert!(matches!(&hold(&p.keep).done, Some(Err(e)) if e == "missing"), "the page still has it to show");
    }
}
