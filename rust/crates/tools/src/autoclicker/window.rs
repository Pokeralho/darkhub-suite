//! The tab of the clicks in one window: which program, a picture of it to point at, and the steps. The macros are in a file of
//! their own, because they carry pictures.
use super::{BUTTONS, art, button, choices};
use crate::background::{self, Area, Live, MAX_STEPS, Script, Seek, Step, Target, Why, Win};
use crate::bridge::lock;
use crate::clicker::{Engine, Mode};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::{settings, ui};
use eframe::egui::{self, ColorImage, CursorIcon, DragValue, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use image::{RgbImage, imageops};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FILE: &str = "autoclicker-window.json";

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Set {
    scripts: Vec<Script>,
    chosen: usize,
    /// A window that is off the screen, and where it was: it comes back even if DarkHub did not close well.
    hidden: Option<(Target, i32, i32)>,
}
impl Default for Set {
    fn default() -> Self {
        Self { scripts: vec![Script::default()], chosen: 0, hidden: None }
    }
}
impl Set {
    fn fix(mut self) -> Self {
        self.scripts.iter_mut().for_each(Script::fix);
        if self.scripts.is_empty() {
            self.scripts.push(Script::default());
        }
        self.chosen = self.chosen.min(self.scripts.len() - 1);
        self
    }
    fn now(&mut self) -> &mut Script {
        &mut self.scripts[self.chosen]
    }
}

pub struct Shared {
    file: PathBuf,
    set: Mutex<Set>,
    /// What is on the disk could not be read, so it is not replaced: why.
    unread: Mutex<Option<String>>,
    failed: Mutex<Option<String>>,
    disk: Mutex<()>,
    ready: AtomicBool,
    live: Arc<Live>,
    /// What the recording added and the page did not take yet.
    fresh: Arc<Mutex<Vec<Option<Step>>>>,
}
impl Shared {
    /// On the thread of the page that reads the other settings.
    pub fn load(&self) {
        match settings::read(&self.file) {
            Ok(b) => {
                let read = b.as_deref().map(|b| serde_json::from_slice::<Set>(settings::no_bom(b)));
                if matches!(read, Some(Err(_))) {
                    let _ = std::fs::rename(&self.file, self.file.with_added_extension("broken"));
                }
                *lock(&self.set) = read.and_then(Result::ok).unwrap_or_default().fix();
            }
            Err(e) => *lock(&self.unread) = Some(e.to_string()),
        }
        self.give_back();
        self.ready.store(true, Relaxed);
    }
    pub fn save(&self) {
        if lock(&self.unread).is_some() || !self.ready.load(Relaxed) {
            return;
        }
        let _one = lock(&self.disk);
        let s = lock(&self.set).clone();
        if let Err(e) = serde_json::to_vec_pretty(&s).map_err(Into::into).and_then(|b| settings::write_atomic(&self.file, &b)) {
            *lock(&self.failed) = Some(e.to_string());
        }
    }
    /// The hidden window goes back to its place.
    pub fn give_back(&self) {
        let Some((t, x, y)) = lock(&self.set).hidden.take() else { return };
        if let Some(w) = background::find(&t) {
            background::give_back(w, (x, y));
        }
        self.ready.store(true, Relaxed);
        self.save();
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Kind {
    #[default]
    Spot,
    Picture,
    Text,
}

/// A picture of the window, and the other windows of the program.
struct Shot {
    image: Arc<RgbImage>,
    shown: TextureHandle,
    /// None: the chosen window.
    dialog: Option<(String, String)>,
    others: Vec<(String, String)>,
}
type Taken = Result<(RgbImage, Option<(String, String)>, Vec<(String, String)>), Why>;

pub struct Panel {
    pub s: Arc<Shared>,
    windows: Vec<(Win, Target)>,
    list: ui::Job<Vec<(Win, Target)>>,
    main: Option<Win>,
    /// The program was looked for since the page opened.
    looked: bool,
    shot: Option<Shot>,
    take: ui::Job<Taken>,
    kind: Kind,
    typed: String,
    /// Reading or looking for a text before its step is made.
    seek: ui::Job<Result<Step, Why>>,
    drag: Option<(Pos2, Pos2)>,
    chosen: Option<usize>,
    dirty: Option<Instant>,
    delete: bool,
    /// Each new step is also done in the program, and the picture follows: the macro is made by just using the picture.
    live: bool,
    /// The new step to do.
    now: Option<usize>,
    /// A run or a recording was going on, and when to take the picture after it.
    was: bool,
    again: Option<Instant>,
    /// The picture comes by itself: what was said before stays.
    quiet: bool,
    /// Macros read from files, each one or the name of what was not one.
    bring: ui::Ask<Vec<Result<Script, String>>>,
    give: ui::Ask<Result<PathBuf, String>>,
    pub notice: Option<(bool, String)>,
}

impl Panel {
    pub fn new(dir: PathBuf) -> Self {
        let s = Shared { file: dir.join(FILE), set: Mutex::default(), unread: Mutex::default(), failed: Mutex::default(), disk: Mutex::default(), ready: AtomicBool::new(false), live: Arc::default(), fresh: Arc::default() };
        Self { s: Arc::new(s), windows: vec![], list: ui::Job::default(), main: None, looked: false, shot: None, take: ui::Job::default(), kind: Kind::Spot, typed: String::new(), seek: ui::Job::default(), drag: None, chosen: None, dirty: None, delete: false, live: false, now: None, was: false, again: None, quiet: false, bring: ui::Ask::default(), give: ui::Ask::default(), notice: None }
    }
    pub fn hidden(&mut self) {
        self.looked = false;
        self.save();
    }
    /// True when there was something to save, which `close` does on its own thread.
    pub fn pending(&mut self) -> bool {
        self.collect();
        self.dirty.take().is_some()
    }
    fn save(&mut self) {
        if self.pending() {
            let s = self.s.clone();
            std::thread::spawn(move || s.save());
        }
    }
    /// The steps of the recording, as they come.
    fn collect(&mut self) {
        let fresh = std::mem::take(&mut *lock(&self.s.fresh));
        if fresh.is_empty() {
            return;
        }
        let mut set = lock(&self.s.set);
        let steps = &mut set.now().steps;
        for f in fresh {
            match f {
                Some(s) if steps.len() < MAX_STEPS => steps.push(s),
                Some(_) => {}
                None => if let Some(s) = steps.last_mut() { s.button = crate::clicker::Button::Double },
            }
        }
        drop(set);
        self.dirty = Some(Instant::now());
    }

    /// What the last run left to say.
    fn outcome(&mut self, t: &I18n, mode: Option<Mode>) {
        if let Some(e) = lock(&self.s.failed).take() {
            self.notice = Some((false, e));
        }
        if let Some((i, e)) = lock(&self.s.live.failed).take() {
            self.chosen = Some(i);
            self.notice = Some((false, format!("{} {}. {}", t.tx("Parou no passo", "Stopped at step"), i + 1, e.text(t))));
        } else if mode.is_none() {
            let n = self.s.live.skipped.swap(0, Relaxed);
            if n > 0 {
                self.notice = Some((true, format!("{} {n}", t.tx("Passos pulados porque não apareceram:", "Steps skipped because they did not appear:"))));
            }
        }
    }

    fn look(&mut self, ctx: &egui::Context) {
        if !self.list.running() {
            self.list.start(ctx, background::windows);
        }
    }
    fn picture(&mut self, ctx: &egui::Context, dialog: Option<(String, String)>) {
        let Some(w) = self.main.filter(|_| !self.take.running()) else { return };
        let quiet = self.quiet;
        self.take.start(ctx, move || {
            let others = background::dialogs(w);
            let dialog = dialog.filter(|d| !quiet || others.iter().any(|o| o.1 == *d)); // the last click may have closed it
            let from = match &dialog {
                None => w,
                Some(d) => others.iter().find(|o| o.1 == *d).ok_or_else(|| Why::NoDialog(d.1.clone()))?.0,
            };
            let mut others: Vec<_> = others.into_iter().map(|o| o.1).collect();
            others.dedup();
            Ok((background::shot(from)?, dialog, others))
        });
    }

    fn receive(&mut self, ctx: &egui::Context, t: &I18n, c: &mut Script) {
        if let Some(Ok(l)) = self.list.poll() {
            self.windows = l;
            if !self.main.is_some_and(|m| self.windows.iter().any(|w| w.0 == m)) {
                self.main = background::find(&c.target);
                self.shot = None;
                self.picture(ctx, None);
            }
        }
        match self.take.poll() {
            Some(Ok(Ok((i, dialog, others)))) => {
                // a good one also takes away what was said of the one before
                let plain = background::plain(&i);
                if plain || !self.quiet {
                    self.notice = plain.then(|| (false, t.tx("A foto saiu vazia: este programa não mostra a tela dele em segundo plano. Use posição, ou a gravação.", "The picture came out empty: this program does not show its screen in the background. Use positions, or the recording.").into()));
                }
                self.quiet = false;
                let shown = ctx.load_texture("autoclicker-window", ColorImage::from_rgb([i.width() as usize, i.height() as usize], &i), TextureOptions::LINEAR);
                self.shot = Some(Shot { image: Arc::new(i), shown, dialog, others });
            }
            Some(Ok(Err(e))) => {
                self.quiet = false;
                self.notice = Some((false, e.text(t)));
            }
            _ => {}
        }
        match self.seek.poll() {
            Some(Ok(Ok(s))) => {
                self.typed.clear();
                self.add(c, s);
            }
            Some(Ok(Err(e))) => self.notice = Some((false, e.text(t))),
            Some(Err(())) => self.notice = Some((false, t.tx("A leitura parou no meio. Tente de novo.", "The reading stopped halfway. Try again.").into())),
            None => {}
        }
    }
    /// After the chosen step, or at the end.
    fn add(&mut self, c: &mut Script, s: Step) {
        if c.steps.len() < MAX_STEPS {
            let i = self.chosen.map_or(c.steps.len(), |i| (i + 1).min(c.steps.len()));
            c.steps.insert(i, s);
            self.chosen = Some(i);
            self.now = self.live.then_some(i);
            self.notice = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n, engine: &Engine, mode: Option<Mode>) {
        if !self.s.ready.load(Relaxed) {
            ui::waiting(ui, t, None, 2, 180.0);
            return;
        }
        self.collect();
        self.outcome(t, mode);
        let before = lock(&self.s.set).clone();
        let mut set = before.clone();
        self.receive(ui.ctx(), t, set.now());
        if !std::mem::replace(&mut self.looked, true) {
            self.look(ui.ctx());
        }
        if let Some(e) = &*lock(&self.s.unread) {
            ui::notice(ui, P.bad, &format!("{} {e}", t.tx("As macros guardadas não puderam ser lidas, por isso o que mudar aqui não será salvo. Reabra o DarkHub para tentar de novo.", "The saved macros could not be read, so changes made here are not saved. Reopen DarkHub to try again.")));
        }
        if let Some((ok, s)) = &self.notice {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        let busy = matches!(mode, Some(Mode::Window | Mode::Steps));
        if std::mem::replace(&mut self.was, busy) && !busy {
            self.again = Some(Instant::now() + Duration::from_millis(900)); // what the clicks changed had time to appear
        }
        if let Some(at) = self.again.filter(|_| !busy) {
            if Instant::now() < at {
                ui.ctx().request_repaint_after(at - Instant::now());
            } else if !self.take.running() {
                (self.again, self.quiet) = (None, true);
                self.picture(ui.ctx(), self.shot.as_ref().and_then(|s| s.dialog.clone()));
            }
        }
        ui::card(ui, |ui| ui.add_enabled_ui(!busy, |ui| {
            self.programs(ui, t, &mut set);
            self.macros(ui, t, &mut set);
        }));
        let all = ui.available_width();
        let list = if all < 700.0 { all } else { (all * 0.4).clamp(320.0, 410.0) };
        let map = if all < 700.0 { all } else { all - list - 10.0 };
        let (side, down) = (egui::Layout::left_to_right(egui::Align::Min), egui::Layout::top_down(egui::Align::Min));
        ui.with_layout(if all < 700.0 { down } else { side }, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(10.0);
            ui.vertical(|ui| {
                ui.set_width(map);
                ui::card(ui, |ui| self.point(ui, t, set.now(), busy));
                ui::card(ui, |ui| self.run(ui, t, set.now(), engine, mode));
            });
            ui.vertical(|ui| {
                ui.set_width(list);
                ui::card(ui, |ui| self.steps(ui, t, set.now(), engine, mode));
            });
        });
        if let Some(i) = self.now.take() {
            self.start(set.now(), engine, Some(i));
        }
        if self.delete {
            let c = &set.scripts[set.chosen];
            let text = format!("\"{}\": {} {}", named(t, c, set.chosen), c.steps.len(), t.tx("passos. Isto não pode ser desfeito.", "steps. This cannot be undone."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "delete-window-macro", t.tx("Apagar a macro?", "Delete the macro?"), &text, t.tx("Apagar", "Delete")) {
                self.delete = false;
                if yes {
                    set.scripts.remove(set.chosen);
                    set = set.fix();
                    self.changed_macro();
                }
            }
        }
        if set != before {
            *lock(&self.s.set) = set;
            self.dirty = Some(Instant::now());
        }
        if let Some(d) = self.dirty {
            if d.elapsed() > Duration::from_secs(1) { self.save() } else { ui.ctx().request_repaint_after(Duration::from_secs(1)) }
        }
    }
    fn changed_macro(&mut self) {
        (self.main, self.shot, self.chosen, self.looked, self.notice) = (None, None, None, false, None);
    }

    /// Which window, and where it is.
    fn programs(&mut self, ui: &mut Ui, t: &I18n, set: &mut Set) {
        choices(ui, t.tx("Programa", "Program"), |ui| {
            let name = |w: &Target| format!("{}   {}", w.title, w.exe);
            let now = self.main.and_then(|m| self.windows.iter().find(|w| w.0 == m)).map_or_else(
                || if set.now().target.exe.is_empty() { t.tx("Escolha um programa aberto", "Choose an open program").to_string() } else { format!("{} {}", set.now().target.exe, t.tx("(fechado)", "(closed)")) },
                |w| name(&w.1),
            );
            let mut hit = None;
            let r = ui::combo("window").width((ui.available_width() - 190.0).clamp(160.0, 460.0)).selected_text(now).truncate().show_ui(ui, |ui| {
                for w in &self.windows {
                    if ui::pick(ui, self.main == Some(w.0), name(&w.1)).clicked() {
                        hit = Some(w.clone());
                    }
                }
            });
            crate::named(&r.response, t.tx("Programa", "Program"));
            if r.response.clicked() {
                self.look(ui.ctx());
            }
            if let Some((w, target)) = hit {
                self.main = Some(w);
                set.now().target = target;
                self.notice = None;
                self.shot = None;
                self.picture(ui.ctx(), None);
            }
            if ui::icon_button(ui, "RefreshCw", t.tx("Procurar de novo", "Look again")).clicked() {
                self.look(ui.ctx());
            }
            let Some(w) = self.main else { return };
            if set.hidden.is_some() || background::away(w) {
                if ui::act(ui, "Eye", t.tx("Mostrar janela", "Show window"), true).clicked() {
                    let at = set.hidden.take().map(|h| (h.1, h.2));
                    background::show(w, at);
                }
            } else if ui::act(ui, "EyeOff", t.tx("Esconder janela", "Hide window"), true).on_hover_text(t.tx("Tira a janela da tela sem fechar nem minimizar. Ela volta aqui, ou quando o DarkHub fechar.", "Takes the window off the screen without closing or minimizing it. It comes back here, or when DarkHub closes.")).clicked() {
                // on the disk before it goes: it comes back even if DarkHub is ended now
                set.hidden = background::place(w).map(|(x, y)| (set.now().target.clone(), x, y));
                if set.hidden.is_some() {
                    *lock(&self.s.set) = set.clone();
                    self.s.save();
                    background::hide(w);
                }
            }
        });
    }
    fn macros(&mut self, ui: &mut Ui, t: &I18n, set: &mut Set) {
        choices(ui, "Macro", |ui| {
            let mut to = set.chosen;
            let at = to;
            let now = named(t, &set.scripts[to], to);
            let r = ui::combo("macro").width(200.0).selected_text(now).truncate().show_ui(ui, |ui| {
                for (i, s) in set.scripts.iter().enumerate() {
                    ui::choice(ui, &mut to, i, named(t, s, i));
                }
            });
            crate::named(&r.response, "Macro");
            if to != set.chosen {
                set.chosen = to;
                self.changed_macro();
            }
            let what = t.tx("Nome da macro", "Name of the macro");
            crate::named(&ui.add(egui::TextEdit::singleline(&mut set.now().name).hint_text(what).char_limit(48).desired_width(170.0)), what);
            if ui::act(ui, "Plus", t.tx("Nova", "New"), true).clicked() {
                let target = set.now().target.clone();
                set.scripts.push(Script { target, ..Default::default() });
                set.chosen = set.scripts.len() - 1;
                self.changed_macro();
            }
            self.delete |= ui::icon_button(ui, "Trash2", t.tx("Apagar macro", "Delete macro")).clicked();
            if ui::act(ui, "Download", t.tx("Importar", "Import"), !self.bring.running()).on_hover_text(t.tx("Abre macros salvas por Exportar. Também dá para soltar os arquivos nesta página.", "Opens macros saved by Export. The files can also be dropped on this page.")).clicked() {
                self.bring.open(ui.ctx(), |d| Some(load(d.add_filter("Macro", &["json"]).pick_files()?)));
            }
            let c = set.now();
            if ui::act(ui, "Upload", t.tx("Exportar", "Export"), !c.steps.is_empty() && !self.give.running()).on_hover_text(t.tx("Salva esta macro em um arquivo para guardar ou mandar para alguém. Os pedaços de foto e os textos dos passos vão junto.", "Saves this macro in a file to keep or to send to somebody. The pieces of picture and the texts of the steps go along.")).clicked() {
                let name = named(t, c, at).replace(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c), "_");
                let b = c.export();
                self.give.open(ui.ctx(), move |d| {
                    let f = d.add_filter("Macro", &["json"]).set_file_name(format!("{}.json", name.trim_end_matches(['.', ' ']))).save_file()?;
                    Some(settings::write_atomic(&f, &b).map(|()| f).map_err(|e| e.to_string()))
                });
            }
        });
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.bring.open(ui.ctx(), move |_| Some(load(dropped)));
        }
        match self.give.poll() {
            Some(Ok(f)) => self.notice = Some((true, format!("{} {}", t.tx("Macro salva em", "Macro saved in"), f.display()))),
            Some(Err(e)) => self.notice = Some((false, e)),
            None => {}
        }
        if let Some(l) = self.bring.poll() {
            self.brought(t, set, l);
        }
    }
    fn brought(&mut self, t: &I18n, set: &mut Set, l: Vec<Result<Script, String>>) {
        let (good, bad): (Vec<_>, Vec<_>) = l.into_iter().partition(Result::is_ok);
        let (good, bad): (Vec<Script>, Vec<String>) = (good.into_iter().flatten().collect(), bad.into_iter().filter_map(Result::err).collect());
        let n = good.len();
        if n > 0 {
            // the empty one of the start gives its place
            set.scripts.retain(|s| !s.steps.is_empty() || !s.name.is_empty());
            set.scripts.extend(good);
            set.chosen = set.scripts.len() - 1;
            self.changed_macro();
        }
        let mut say = vec![];
        if n > 0 {
            say.push(format!("{} {n}. {}", t.tx("Macros importadas:", "Macros imported:"), t.tx("Confira os passos antes de iniciar.", "Check the steps before you start.")));
        }
        if !bad.is_empty() {
            say.push(format!("{} {}", t.tx("Não é uma macro exportada pelo DarkHub:", "Not a macro exported by DarkHub:"), bad.join(", ")));
        }
        if !say.is_empty() {
            self.notice = Some((bad.is_empty(), say.join(" ")));
        }
    }

    /// The picture of the window: a click or a rectangle on it makes a step.
    fn point(&mut self, ui: &mut Ui, t: &I18n, c: &mut Script, busy: bool) {
        choices(ui, t.tx("Clicar em", "Click on"), |ui| {
            for (k, s) in [(Kind::Spot, t.tx("Posição", "Position")), (Kind::Picture, t.tx("Imagem", "Picture")), (Kind::Text, t.tx("Texto", "Text"))] {
                ui::choice(ui, &mut self.kind, k, s);
            }
            if self.kind == Kind::Text {
                let what = t.tx("Digite o texto", "Type the text");
                let r = ui.add(egui::TextEdit::singleline(&mut self.typed).hint_text(what).char_limit(80).desired_width(150.0));
                crate::named(&r, what);
                let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let can = !self.typed.trim().is_empty() && self.shot.is_some() && !self.seek.running();
                if (ui::act(ui, "Search", t.tx("Procurar", "Find"), can).clicked() || go) && can {
                    self.find(ui.ctx());
                }
            }
            if self.seek.running() || self.take.running() {
                ui::spinner(ui);
            }
        });
        let Some(s) = &self.shot else {
            let (title, line) = if self.main.is_some() { (t.tx("Sem foto da janela", "No picture of the window"), t.tx("Tire uma foto para escolher onde clicar.", "Take a picture to choose where to click.")) } else { (t.tx("Nenhum programa escolhido", "No program chosen"), t.tx("Abra o programa e escolha a janela dele ali em cima.", "Open the program and choose its window up there.")) };
            let mut again = false;
            ui::empty(ui, "AppWindow", title, line, |ui| if self.main.is_some() { again = ui::act(ui, "Camera", t.tx("Tirar foto", "Take a picture"), !self.take.running()).clicked() });
            if again {
                self.picture(ui.ctx(), None);
            }
            return;
        };
        let (image, dialog, others) = (s.image.clone(), s.dialog.clone(), s.others.clone());
        let size = vec2(image.width() as f32, image.height() as f32);
        let k = (ui.available_width() / size.x).min((ui.ctx().content_rect().height() * 0.5).max(220.0) / size.y).min(1.0);
        let (r, resp) = ui.allocate_exact_size(size * k, Sense::click_and_drag());
        let name = t.tx("Foto da janela", "Picture of the window");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
        let p = ui.painter().with_clip_rect(r.expand(1.0).intersect(ui.clip_rect()));
        p.image(s.shown.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), egui::Color32::WHITE);
        p.rect_stroke(r, 0, Stroke::new(1.0, P.line_strong), StrokeKind::Outside);
        let on = |x: i32, y: i32| r.min + vec2(x as f32, y as f32) * k;
        for (i, s) in c.steps.iter().enumerate().filter(|(_, s)| s.dialog == dialog) {
            let m = [image.width() as i32, image.height() as i32];
            let at = s.at(m);
            art::bead(ui, on(at.0, at.1), i + 1, s.enabled, 0.0, f32::from(u8::from(self.chosen == Some(i))));
        }
        if !busy && !self.seek.running() {
            let resp = resp.on_hover_cursor(CursorIcon::Crosshair);
            let px = |p: Pos2| { let v = (p.clamp(r.min, r.max) - r.min) / k; ((v.x as i32).min(image.width() as i32 - 1), (v.y as i32).min(image.height() as i32 - 1)) };
            let new = || Step { size: [image.width() as i32, image.height() as i32], dialog: dialog.clone(), ..Default::default() };
            if self.kind == Kind::Spot {
                if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
                    let (x, y) = px(at);
                    self.add(c, Step { x, y, ..new() });
                }
            } else {
                if resp.clicked() {
                    self.marked(ui.ctx(), t, c, &image, [0; 4], new()); // says that it takes a rectangle
                }
                if resp.drag_started() {
                    self.drag = ui.input(|i| i.pointer.press_origin()).map(|o| (o, o));
                }
                if let (Some(d), Some(at)) = (&mut self.drag, resp.interact_pointer_pos()) {
                    d.1 = at;
                }
                if resp.drag_stopped() && let Some((a, b)) = self.drag.take() {
                    let m = Rect::from_two_pos(a, b);
                    let ((x0, y0), (x1, y1)) = (px(m.min), px(m.max));
                    self.marked(ui.ctx(), t, c, &image, [x0, y0, x1 - x0, y1 - y0], new());
                }
            }
        }
        if let Some((a, b)) = self.drag {
            p.rect(Rect::from_two_pos(a, b), 2, P.corona.gamma_multiply(0.18), Stroke::new(1.5, P.corona), StrokeKind::Outside);
        }
        ui.horizontal_wrapped(|ui| {
            if ui::act(ui, "Camera", t.tx("Nova foto", "New picture"), !self.take.running()).clicked() {
                self.picture(ui.ctx(), dialog.clone());
            }
            ui::check(ui, &mut self.live, t.tx("Clicar também no programa", "Also click in the program")).on_hover_text(t.tx("Cada passo novo já é feito no programa e a foto se atualiza: monte a macro só clicando na foto.", "Each new step is done in the program at once and the picture follows: make the macro just by clicking the picture."));
            if !others.is_empty() || dialog.is_some() {
                let mut to = dialog.clone();
                let label = |d: &Option<(String, String)>| d.as_ref().map_or(t.tx("Janela principal", "Main window").to_string(), |d| if d.1.is_empty() { t.tx("(sem título)", "(no title)").into() } else { d.1.clone() });
                let r = ui::combo("dialog").width(180.0).selected_text(label(&dialog)).truncate().show_ui(ui, |ui| {
                    for d in std::iter::once(None).chain(others.iter().cloned().map(Some)) {
                        let text = label(&d);
                        ui::choice(ui, &mut to, d, text);
                    }
                });
                crate::named(&r.response, t.tx("Janela do programa", "Window of the program"));
                if to != dialog {
                    self.picture(ui.ctx(), to);
                }
            }
            ui::help(ui, match self.kind {
                Kind::Spot => t.tx("Clique na foto onde o DarkHub deve clicar.", "Click the picture where DarkHub should click."),
                Kind::Picture => t.tx("Arraste em volta do botão ou ícone. Ele é encontrado mesmo que mude de lugar.", "Drag around the button or icon. It is found even if it moves."),
                Kind::Text => t.tx("Digite o texto, ou arraste em volta dele na foto.", "Type the text, or drag around it on the picture."),
            });
        });
    }
    /// The typed text has to be there now: a step that cannot be found would only fail later.
    fn find(&mut self, ctx: &egui::Context) {
        let Some(s) = &self.shot else { return };
        let (i, dialog, text) = (s.image.clone(), s.dialog.clone(), self.typed.trim().to_string());
        self.seek.start(ctx, move || {
            let size = [i.width() as i32, i.height() as i32];
            let s = Step { seek: Seek::Text(text), x: size[0] / 2, y: size[1] / 2, size, dialog, ..Default::default() };
            let a = background::look(&i, &s, &AtomicBool::new(false))?;
            Ok(Step { x: a[0] + a[2] / 2, y: a[1] + a[3] / 2, ..s })
        });
    }
    fn marked(&mut self, ctx: &egui::Context, t: &I18n, c: &mut Script, i: &Arc<RgbImage>, a: Area, new: Step) {
        let bad = |s: &str| Some((false, s.to_string()));
        if a[2] < 8 || a[3] < 8 {
            self.notice = bad(t.tx("Arraste um retângulo maior em volta do que deve ser clicado.", "Drag a larger rectangle around what should be clicked."));
            return;
        }
        let new = Step { x: a[0] + a[2] / 2, y: a[1] + a[3] / 2, ..new };
        if self.kind == Kind::Picture {
            let piece = imageops::crop_imm(&**i, a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32).to_image();
            if background::plain(&piece) {
                self.notice = bad(t.tx("Essa parte é lisa demais para reconhecer. Inclua o texto ou o desenho do botão.", "This part is too plain to recognize. Include the text or the drawing of the button."));
                return;
            }
            match background::pack(&piece) {
                Ok(p) => self.add(c, Step { seek: Seek::Picture(p), ..new }),
                Err(e) => self.notice = Some((false, e)),
            }
            return;
        }
        let i = i.clone();
        let nothing = t.tx("Nenhum texto foi lido aí. Digite o texto ou use Imagem.", "No text was read there. Type the text or use Picture.").to_string();
        self.seek.start(ctx, move || {
            // the whole picture is read: a piece of one word alone is read worse
            let on = |w: &Area| (a[0] - 4..a[0] + a[2] + 4).contains(&(w[0] + w[2] / 2)) && (a[1] - 4..a[1] + a[3] + 4).contains(&(w[1] + w[3] / 2));
            let mut why = nothing;
            for tess in [false, true] {
                match dh_media::read_lines(&i, tess, &AtomicBool::new(false)) {
                    Ok(l) => {
                        let s = l.into_iter().flatten().filter(|w| on(&w.1)).map(|w| w.0).collect::<Vec<_>>().join(" ");
                        if !s.is_empty() {
                            return Ok(Step { seek: Seek::Text(s), ..new });
                        }
                    }
                    Err(e) if tess => why = format!("{why} {e}"),
                    Err(_) => {}
                }
            }
            Err(Why::Ocr(why))
        });
    }

    fn run(&mut self, ui: &mut Ui, t: &I18n, c: &mut Script, engine: &Engine, mode: Option<Mode>) {
        let (playing, recording) = (mode == Some(Mode::Window), mode == Some(Mode::Steps));
        ui.spacing_mut().item_spacing.y = 9.0;
        ui.horizontal(|ui| {
            let can = self.main.is_some() && c.steps.iter().any(|s| s.enabled);
            if playing || recording {
                if ui::stop(ui, if playing { t.tx("Parar", "Stop") } else { t.tx("Parar gravação", "Stop recording") }).clicked() {
                    engine.stop();
                }
                if recording {
                    ui::help(ui, t.tx("Use o programa normalmente. Pause termina sem voltar aqui.", "Use the program as usual. Pause finishes without coming back here."));
                }
                return;
            }
            if ui::play(ui, t.tx("Iniciar na janela", "Start in the window"), can).clicked() {
                self.start(c, engine, None);
            }
            ui.add_space(8.0);
            self.record(ui, t, engine);
        });
        ui.add_space(3.0);
        ui.add_enabled_ui(!playing, |ui| {
            choices(ui, t.tx("Repetir", "Repeat"), |ui| {
                ui::choice(ui, &mut c.continuous, true, t.tx("Sem parar (loop)", "Loop until stopped"));
                ui::choice(ui, &mut c.continuous, false, t.tx("Contar", "Count"));
                if !c.continuous {
                    crate::named(&ui.add(DragValue::new(&mut c.loops).range(1..=99_999).suffix("x")), t.tx("Vezes", "Times"));
                }
            });
            choices(ui, t.tx("Jeito", "Way"), |ui| {
                ui::choice(ui, &mut c.flash, false, t.tx("Segundo plano", "Background"));
                ui::choice(ui, &mut c.flash, true, t.tx("Mouse por um instante", "Mouse for an instant"));
                ui::tip(ui, t.tx("Em segundo plano a janela fica onde está, mesmo atrás das outras. Seu mouse e teclado ficam livres. Jogos feitos com Unity precisam de um componente do DarkHub dentro do jogo enquanto ele estiver aberto; nada aparece na tela. Jogo online pode punir a conta, e jogos com anti-cheat são recusados. Se o programa ignorar esses cliques, o outro jeito traz a janela para a frente, clica com o mouse de verdade e devolve tudo.", "In the background the window stays where it is, also behind the others. Your mouse and keyboard stay free. Games made with Unity need a DarkHub component inside the game while it is open; nothing shows on the screen. Online games may punish the account, and games with anti-cheat are refused. If the program ignores these clicks, the other way brings the window to the front, clicks with the real mouse and gives everything back."));
            });
        });
        ui::help(ui, t.tx("Muitos jogos online proíbem cliques automáticos e podem banir a sua conta. Não use neles.", "Many online games forbid automatic clicks and may ban your account. Do not use it in them."));
        ui::help(ui, t.tx("Pause ou Scroll Lock param na hora. A janela pode ficar coberta, mas não minimizada: se estiver, ela abre atrás das outras.", "Pause or Scroll Lock stop it at once. The window can be covered, but not minimized: if it is, it opens behind the others."));
    }
    fn record(&mut self, ui: &mut Ui, t: &I18n, engine: &Engine) {
        if ui::act(ui, "Disc", t.tx("Gravar cliques", "Record clicks"), self.main.is_some()).on_hover_text(t.tx("O programa vem para a frente: use normalmente, e cada clique vira um passo, com o tempo entre eles. Pause termina.", "The program comes to the front: use it as usual, and each click becomes a step, with the time between them. Pause finishes.")).clicked() && let Some(w) = self.main {
            self.notice = None;
            self.s.give_back(); // it has to be seen
            background::front(w);
            engine.steps(w, self.s.fresh.clone());
        }
    }
    fn start(&mut self, c: &Script, engine: &Engine, only: Option<usize>) {
        let Some(w) = self.main else { return };
        self.notice = None;
        self.s.live.skipped.store(0, Relaxed);
        if c.flash {
            self.s.give_back(); // the mouse cannot go off the screen
        }
        engine.window(w, c.clone(), only, self.s.live.clone());
    }

    fn steps(&mut self, ui: &mut Ui, t: &I18n, c: &mut Script, engine: &Engine, mode: Option<Mode>) {
        ui::section(ui, t.tx("Passos", "Steps"));
        let n = c.steps.len();
        if n == 0 {
            ui::empty(ui, "Route", t.tx("Nenhum passo ainda", "No steps yet"), t.tx("O jeito mais fácil: grave os cliques usando o programa. Ou clique na foto.", "The easiest way: record the clicks while you use the program. Or click the picture."), |ui| if mode.is_none() { self.record(ui, t, engine) });
            return;
        }
        let playing = (mode == Some(Mode::Window)).then(|| self.s.live.step.load(Relaxed));
        let (mut go, mut test) = (None, None);
        let tall = (ui.ctx().content_rect().height() - 340.0).max(250.0);
        egui::ScrollArea::vertical().id_salt("window-steps").max_height(tall).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for i in 0..n {
                let (open, s) = (self.chosen == Some(i), &mut c.steps[i]);
                let name = if s.label.is_empty() { what(t, s) } else { s.label.clone() };
                let r = ui::row(ui, ("step", i), &format!("{} {}", i + 1, name), playing.map_or(open, |p| p == i), 46.0, |ui| {
                    ui::at_right(ui, |ui| ui::switch(ui, &mut s.enabled, &format!("{} {}", t.tx("Usar", "Use"), i + 1)));
                    ui.multiply_opacity(if s.enabled { 1.0 } else { 0.5 });
                    let (b, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    art::bead(ui, b.center(), i + 1, s.enabled, 0.0, f32::from(u8::from(open)));
                    let place = s.dialog.as_ref().map(|d| format!("   {}", d.1)).unwrap_or_default();
                    ui::lines(ui, &name, &format!("{} {}   {}{place}", t.tx("espera", "waits"), art::seconds(t, s.wait_ms as f32 / 1000.0), button(t, s.button)));
                });
                if r.clicked() {
                    self.chosen = (!open).then_some(i);
                }
                if open {
                    ui.add_enabled_ui(mode.is_none(), |ui| fields(ui, t, s, i, n, &mut go, &mut test));
                }
            }
        });
        if let Some(i) = test {
            self.start(c, engine, Some(i));
        }
        if let Some((i, to)) = go {
            if i == to {
                c.steps.remove(i);
                self.chosen = None;
            } else if to >= n {
                if n < MAX_STEPS {
                    c.steps.insert(i + 1, c.steps[i].clone());
                    self.chosen = Some(i + 1);
                }
            } else {
                c.steps.swap(i, to);
                self.chosen = Some(to);
            }
        }
    }
}

/// Each file as a macro, or its name when it is not one. A macro without a name gets the one of the file.
fn load(files: Vec<PathBuf>) -> Vec<Result<Script, String>> {
    files.into_iter().map(|f| {
        let small = f.metadata().is_ok_and(|m| m.is_file() && m.len() <= 32 << 20);
        let mut s = small.then(|| std::fs::read(&f).ok()).flatten().and_then(|b| Script::import(&b)).ok_or_else(|| f.file_name().unwrap_or_default().to_string_lossy().into_owned())?;
        if s.name.trim().is_empty() {
            s.name = f.file_stem().unwrap_or_default().to_string_lossy().chars().take(48).collect();
        }
        Ok(s)
    }).collect()
}
fn named(t: &I18n, s: &Script, i: usize) -> String {
    if s.name.trim().is_empty() { format!("Macro {}", i + 1) } else if s.steps.is_empty() { format!("{} {}", s.name, t.tx("(vazia)", "(empty)")) } else { s.name.clone() }
}
fn what(t: &I18n, s: &Step) -> String {
    match &s.seek {
        Seek::Spot => format!("{} {}, {}", t.tx("Posição", "Position"), s.x, s.y),
        Seek::Picture(_) => t.tx("Imagem", "Picture").into(),
        Seek::Text(x) => format!("{} \"{x}\"", t.tx("Texto", "Text")),
    }
}

/// What a step does. `go`: where it goes in the list, its own place meaning out of it, and past the end a copy right after it.
fn fields(ui: &mut Ui, t: &I18n, s: &mut Step, i: usize, n: usize, go: &mut Option<(usize, usize)>, test: &mut Option<usize>) {
    let name = |r: &egui::Response, what: &str| crate::named(r, &format!("{what} {}", i + 1));
    fn over(ui: &mut Ui, what: &str) {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(what).size(11.5).color(P.muted));
    }
    egui::Frame::new().inner_margin(egui::Margin { left: 10, right: 10, top: 4, bottom: 12 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let what = t.tx("Nome", "Name");
        name(&ui.add(egui::TextEdit::singleline(&mut s.label).id_salt(("step-name", i)).hint_text(what).char_limit(48).desired_width(f32::INFINITY)), what);
        match &mut s.seek {
            Seek::Text(x) => {
                let what = t.tx("Texto procurado", "Text to find");
                name(&ui.add(egui::TextEdit::singleline(x).id_salt(("step-text", i)).hint_text(what).char_limit(80).desired_width(f32::INFINITY)), what);
            }
            Seek::Picture(p) => thumb(ui, p),
            Seek::Spot => {}
        }
        // seconds on the screen, milliseconds in the file
        let secs = |ui: &mut Ui, v: &mut u32, max: f64| {
            let mut x = f64::from(*v) / 1000.0;
            let r = ui.add_sized([ui.available_width(), 28.0], DragValue::new(&mut x).range(0.0..=max).speed(0.05).max_decimals(2).suffix(" s").custom_formatter(|n, _| super::convert_number(t, n)).custom_parser(|s| s.trim().trim_end_matches('s').trim().replace(',', ".").parse().ok()));
            if r.changed() {
                *v = (x * 1000.0).round() as u32;
            }
            r
        };
        ui.columns(2, |ui| {
            let (a, b) = (t.tx("Esperar antes", "Wait before"), t.tx("Procurar por até", "Look for up to"));
            over(&mut ui[0], a);
            name(&secs(&mut ui[0], &mut s.wait_ms, 86_400.0), a);
            over(&mut ui[1], b);
            name(&secs(&mut ui[1], &mut s.limit_ms, 3600.0), b);
        });
        ui.vertical(|ui| {
            let what = t.tx("Botão", "Button");
            over(ui, what);
            let r = ui::combo(("step-button", i)).width(ui.available_width()).selected_text(button(t, s.button)).show_ui(ui, |ui| {
                for (b, k) in BUTTONS {
                    ui::choice(ui, &mut s.button, b, t.t(k));
                }
            });
            name(&r.response, what);
        });
        if s.seek == Seek::Spot {
            ui.columns(2, |ui| {
                for (ui, (what, v, max)) in ui.iter_mut().zip([("X", &mut s.x, s.size[0]), ("Y", &mut s.y, s.size[1])]) {
                    over(ui, what);
                    name(&ui.add_sized([ui.available_width(), 28.0], DragValue::new(v).range(0..=(max - 1).max(0))), what);
                }
            });
        }
        ui::check(ui, &mut s.skip, t.tx("Se não aparecer, pular este passo", "If it does not appear, skip this step"));
        ui.horizontal(|ui| {
            if ui::act(ui, "Target", t.tx("Testar", "Test"), true).on_hover_text(t.tx("Faz só este passo, agora.", "Does only this step, now.")).clicked() {
                *test = Some(i);
            }
            for (icon, what, ok, to) in [("ChevronUp", t.tx("Subir", "Move up"), i > 0, i.wrapping_sub(1)), ("ChevronDown", t.tx("Descer", "Move down"), i + 1 < n, i + 1), ("Copy", t.tx("Duplicar", "Duplicate"), n < MAX_STEPS, n), ("Trash2", t.tx("Remover", "Remove"), true, i)] {
                ui.add_enabled_ui(ok, |ui| {
                    if ui::icon_button(ui, icon, what).clicked() {
                        *go = Some((i, to));
                    }
                });
            }
        });
    });
}
/// The picture of a step, unpacked once while it is on the screen.
fn thumb(ui: &mut Ui, packed: &str) {
    let id = egui::Id::unique(("step-picture", packed));
    let tex = ui.data(|d| d.get_temp::<Option<TextureHandle>>(id)).unwrap_or_else(|| {
        let x = background::unpack(packed).map(|i| ui.ctx().load_texture("step", ColorImage::from_rgb([i.width() as usize, i.height() as usize], &i), TextureOptions::LINEAR));
        ui.data_mut(|d| d.insert_temp(id, x.clone()));
        x
    });
    match tex {
        Some(x) => {
            let k = (ui.available_width() / x.resolution_vec2().x).min(64.0 / x.resolution_vec2().y).min(1.0);
            ui.add(egui::Image::new(&x).fit_to_exact_size(x.resolution_vec2() * k));
        }
        None => _ = ui.label(RichText::new("--").color(P.muted)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clicker::tests::Fake;
    use crate::vault::tests::Dir;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    fn panel(d: &Dir) -> Panel {
        let p = Panel::new(d.0.clone());
        p.s.load();
        p
    }
    fn open(d: &Dir, size: Vec2) -> Harness<'static, Panel> {
        let (engine, t) = (Engine::new(Arc::new(Fake::default())), I18n::new(Lang::Pt));
        let mut p = panel(d);
        p.looked = true;
        let mut first = true;
        let mut h = Harness::builder().with_size(size).build_ui_state(move |ui, p: &mut Panel| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                dh_core::theme::install(ui.ctx());
                let i = RgbImage::from_fn(400, 300, |x, y| image::Rgb(if x / 7 % 2 == y / 9 % 2 { [20; 3] } else { [230; 3] }));
                let shown = ui.ctx().load_texture("x", ColorImage::from_rgb([400, 300], &i), TextureOptions::LINEAR);
                (p.main, p.shot) = (Some(1), Some(Shot { image: Arc::new(i), shown, dialog: None, others: vec![] }));
                return;
            }
            p.show(ui, &t, &engine, None);
        }, p);
        h.run_steps(3);
        h
    }
    fn steps(h: &Harness<Panel>) -> Vec<Step> {
        lock(&h.state().s.set).now().steps.clone()
    }

    #[test]
    fn pointing_at_the_picture_makes_steps() {
        let d = Dir::new("acwin");
        let mut h = open(&d, vec2(1100.0, 900.0));
        let r = h.get_by_label("Foto da janela").rect();
        let k = 400.0 / r.width();
        let click = |h: &mut Harness<Panel>, from: Pos2, to: Pos2| {
            h.hover_at(from);
            h.run_steps(1);
            h.drag_at(from);
            h.run_steps(1);
            if from != to {
                h.hover_at(from.lerp(to, 0.5));
                h.run_steps(1);
                h.hover_at(to);
                h.run_steps(1);
            }
            h.drop_at(to);
            h.run_steps(2);
        };
        let at = r.min + vec2(100.0, 50.0) / k;
        click(&mut h, at, at);
        let s = steps(&h);
        assert!(s.len() == 1 && (s[0].x - 100).abs() <= 1 && (s[0].y - 50).abs() <= 1 && s[0].size == [400, 300], "{s:?}");
        // a picture: the piece that was marked, and the click in its middle
        h.get_by_label("Imagem").click();
        h.run_steps(2);
        let r = h.get_by_label("Foto da janela").rect();
        click(&mut h, r.min + vec2(200.0, 100.0) / k, r.min + vec2(260.0, 140.0) / k);
        let s = steps(&h);
        assert_eq!(s.len(), 2, "{:?}", h.state().notice);
        let Seek::Picture(p) = &s[1].seek else { panic!("{:?}", s[1]) };
        let p = background::unpack(p).unwrap();
        assert!(p.width().abs_diff(60) <= 1 && p.height().abs_diff(40) <= 1 && (s[1].x - 230).abs() <= 1, "{:?} {}", p.dimensions(), s[1].x);
        // too small to mean anything
        click(&mut h, r.min + vec2(20.0, 20.0), r.min + vec2(24.0, 24.0));
        assert!(steps(&h).len() == 2 && h.state().notice.as_ref().is_some_and(|n| !n.0));
        // kept, and read again
        h.state_mut().save();
        for _ in 0..300 {
            if d.0.join(FILE).exists() { break }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(lock(&panel(&d).s.set).now().steps == s);
        h.get_by_label("Remover").click();
        h.run_steps(2);
        assert_eq!(steps(&h), s[..1]);
    }
    #[test]
    fn several_macros_and_what_the_recording_adds() {
        let d = Dir::new("acwin2");
        let mut h = open(&d, vec2(620.0, 1500.0)); // a narrow window: one column
        let s = h.state().s.clone();
        lock(&s.fresh).extend([Some(Step { x: 3, ..Default::default() }), Some(Step { x: 9, ..Default::default() }), None]);
        h.run_steps(2);
        assert_eq!(steps(&h).iter().map(|s| (s.x, s.button)).collect::<Vec<_>>(), [(3, crate::clicker::Button::Left), (9, crate::clicker::Button::Double)]);
        h.get_by_label("Nova").click();
        h.run_steps(2);
        assert!(steps(&h).is_empty() && lock(&s.set).scripts.len() == 2);
        h.get_by_label("Apagar macro").click();
        h.run_steps(2);
        h.get_by_label("Apagar").click();
        h.run_steps(2);
        assert!(steps(&h).len() == 2 && lock(&s.set).scripts.len() == 1);
    }
    #[test]
    fn macros_come_from_files_and_steps_are_copied() {
        let d = Dir::new("acwin4");
        let (good, other) = (d.0.join("farm.json"), d.0.join("list.json"));
        std::fs::write(&good, Script { steps: vec![Step { x: 7, size: [400, 300], ..Default::default() }], ..Default::default() }.export()).unwrap();
        std::fs::write(&other, b"[1, 2]").unwrap();
        let mut h = open(&d, vec2(1100.0, 1000.0));
        let (t, s) = (I18n::new(Lang::Pt), h.state().s.clone());
        h.state_mut().brought(&t, &mut lock(&s.set), load(vec![good, other, d.0.join("none.json")]));
        // the empty macro of the start gave its place, and the file gave the name
        assert!(lock(&s.set).scripts.iter().map(|s| s.name.as_str()).eq(["farm"]));
        assert!(h.state().notice.as_ref().is_some_and(|n| !n.0 && n.1.contains("list.json") && n.1.contains("none.json")));
        h.state_mut().looked = true;
        h.state_mut().chosen = Some(0);
        h.run_steps(3);
        h.get_by_label("Duplicar").click();
        h.run_steps(2);
        assert_eq!(steps(&h).iter().map(|s| s.x).collect::<Vec<_>>(), [7, 7]);
        assert_eq!(h.state().chosen, Some(1));
    }
    #[test]
    fn a_broken_file_is_kept_aside() {
        let d = Dir::new("acwin3");
        std::fs::write(d.0.join(FILE), b"{oops").unwrap();
        assert!(*lock(&panel(&d).s.set) == Set::default());
        assert_eq!(std::fs::read(d.0.join(format!("{FILE}.broken"))).unwrap(), b"{oops");
        std::fs::write(d.0.join(FILE), br#"{"scripts":[],"chosen":9}"#).unwrap();
        assert!(*lock(&panel(&d).s.set) == Set::default());
    }
}
