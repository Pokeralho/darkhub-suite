//! The page of one game: how long it was played, what DarkHub does for it and how it opens. Also the wide art with the
//! name and the button to play, which the library shows too.
use crate::fsx::{self, Res, fail};
use crate::launch::Playing;
use crate::library::{self, Game, Library, Opti};
use crate::optiscaler::{self, Choice, Gpu};
use crate::say::{Say, settle};
use crate::{art, discover, playtime, saves};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job, Metric};
use dh_core::work::Stream;
use dh_core::{Cx, motion, nav, settings};
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, Rect, RichText, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the person asked for, with the id of the game.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Play(String),
    /// Stops waiting for the game, or counting its time.
    Leave,
    /// Opens the page of the game.
    Open(String),
    Back,
    /// Takes it out of the library: asks first when it would be erased.
    Remove(String),
    Show(String),
    /// Hands an address to Windows (the store).
    Address(String),
    Folder(PathBuf),
}

// --------------------------------------------------------------------- words
/// Time played, as people say it.
pub fn time(t: &I18n, seconds: u64) -> String {
    let h = seconds as f64 / 3600.0;
    match seconds {
        0..60 => t.tx("menos de 1 min", "under 1 min").into(),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h", t.num(h, usize::from(h < 9.95 && (h * 10.0).round() % 10.0 != 0.0))),
    }
}
/// A word at the start of a line.
pub fn upper(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
pub fn files(t: &I18n, n: usize) -> String {
    if n == 1 { t.tx("1 arquivo", "1 file").into() } else { format!("{} {}", t.num(n as f64, 0), t.tx("arquivos", "files")) }
}
/// How long ago, from today back.
pub fn ago(t: &I18n, ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let then = Local.timestamp_millis_opt(ms).single().filter(|_| ms > 0);
    then.map(|d| days(t, (Local::now().date_naive() - d.date_naive()).num_days())).unwrap_or_default()
}
fn days(t: &I18n, n: i64) -> String {
    let say = |n: i64, pt: [&'static str; 2], en: [&'static str; 2]| {
        let w = usize::from(n != 1);
        t.tx("há {n} {w}", "{n} {w} ago").replace("{n}", &n.to_string()).replace("{w}", t.tx(pt[w], en[w]))
    };
    match n {
        ..=0 => t.tx("hoje", "today").into(),
        1 => t.tx("ontem", "yesterday").into(),
        2..14 => say(n, ["dia", "dias"], ["day", "days"]),
        14..60 => say(n / 7, ["semana", "semanas"], ["week", "weeks"]),
        60..365 => say(n / 30, ["mês", "meses"], ["month", "months"]),
        _ => say(n / 365, ["ano", "anos"], ["year", "years"]),
    }
}
/// What is known of a game, most wanted first: hours, the last time, size. Hours of the store and of DarkHub are told apart.
pub fn facts_line(t: &I18n, g: &Game) -> Vec<String> {
    let mut v = vec![];
    if g.shop.seconds > 0 {
        let h = t.tx("{h} na {s}", "{h} on {s}").replace("{h}", &time(t, g.shop.seconds)).replace("{s}", &g.store);
        v.push(if g.shop.other { h + t.tx(", em outra conta deste PC", ", with another account on this PC") } else { h });
    }
    if g.playtime_seconds >= 60 {
        let h = time(t, g.playtime_seconds);
        v.push(if g.shop.seconds > 0 { t.tx("{h} pelo DarkHub", "{h} through DarkHub") } else { t.tx("{h} de jogo", "{h} played") }.replace("{h}", &h));
    }
    if g.last() > 0 {
        v.push(format!("{} {}", t.tx("jogado", "played"), ago(t, g.last())));
    }
    if g.shop.size > 0 {
        v.push(t.bytes(g.shop.size as f64));
    }
    if v.is_empty() || g.shop.seconds == 0 && !g.store.is_empty() {
        v.push(store_name(t, g).into());
    }
    v
}
pub fn store_name<'a>(t: &'a I18n, g: &'a Game) -> &'a str {
    if g.store.is_empty() { t.tx("Adicionado por você", "Added by you") } else { &g.store }
}

// ---------------------------------------------------------- the wide art
/// The art of the game from edge to edge of the page, under its header. Gives the part where words go. `was`: the game that
/// was there before, `e` how far the new one took its place (0 to 1).
pub fn stage(ui: &mut Ui, g: Option<&Game>, was: Option<&Game>, e: f32) -> Rect {
    let (top, clip, page) = (ui.cursor().top() - 24.0, ui.clip_rect(), ui.max_rect());
    let wide = page.width() + 56.0;
    let tall = (wide * 0.30).min(clip.height() * 0.42).max(235.0).round();
    let r = Rect::from_min_max(pos2(page.left() - 28.0, top), pos2(clip.right().min(page.right() + 40.0), top + tall));
    ui.allocate_space(vec2(ui.available_width(), tall - 24.0));
    let corners = CornerRadius { nw: 13, ..Default::default() };
    match g {
        Some(g) => {
            let e = e * art::shown(ui, g);
            if let Some(was) = was.filter(|_| e < 1.0) {
                art::wide(ui, r, was, corners, 1.0);
            }
            art::wide(ui, r, g, corners, e);
            art::shade(ui, r, CornerRadius::ZERO, P.panel);
        }
        None => ui::glow(ui, r, r.left_top() + vec2(r.width() * 0.75, 40.0), r.width() * 0.5, P.violet, 0.12),
    }
    // the page has a round corner, and the art passes under it when it is scrolled
    let edge = clip.left_top().max(pos2(r.left(), clip.top()));
    if top < clip.top() - 0.5 && clip.top() < r.bottom() {
        const ROUND: f32 = 13.0;
        let mut m = egui::Mesh::default();
        m.colored_vertex(edge, P.bg);
        for n in 0..=8 {
            let a = std::f32::consts::FRAC_PI_2 * n as f32 / 8.0;
            m.colored_vertex(edge + Vec2::splat(ROUND) - vec2(a.sin(), a.cos()) * ROUND, P.bg);
        }
        (1..=8).for_each(|n| m.add_triangle(0, n, n + 1));
        ui.painter().add(m);
    }
    Rect::from_min_max(pos2(page.left(), r.top() + 20.0), pos2(page.right(), r.bottom() - 20.0))
}

/// How far down the page is. `top`: where it began to draw, under its margin.
pub fn place(ui: &Ui, top: f32) -> f32 {
    ui.clip_rect().top() - (top - 24.0)
}
/// Goes there at once: this frame is drawn again before anybody sees it. To be called at the end of a frame with the page
/// one goes to, which says how far down there is.
pub fn jump(ui: &Ui, top: f32, y: f32) {
    ui.scroll_with_delta_animation(vec2(0.0, place(ui, top) - y), egui::style::ScrollAnimation::none());
    ui.ctx().request_discard("another place of the page");
}

/// Name or logo of the game over a line with what is known of it (none is fine), both standing on the bottom of `area`.
pub fn words(ui: &Ui, area: Rect, g: &Game, over: (&str, Color32), line: &[String]) {
    let mut y = area.bottom() - 2.0;
    if !line.is_empty() {
        let line = ui::text_in(ui, &line.join("   ·   "), egui::FontId::proportional(13.5), P.text, area.width(), 1);
        y = area.bottom() - line.size().y;
        ui.painter().galley(pos2(area.left(), y), line, P.text);
        y -= 12.0;
    }
    let small = ui::text_in(ui, over.0, theme::medium(12.0), over.1, area.width(), 1);
    let above = small.size().y + 8.0;
    let room = Rect::from_min_max(pos2(area.left(), (area.top() + above).max(y - 118.0)), pos2(area.left() + (area.width() * 0.56).clamp(260.0, 460.0).min(area.width()), y));
    if let Some(y) = art::title(ui, room, g).map(|top| top - above).filter(|y| *y >= area.top() - 1.0) {
        ui.painter().galley(pos2(area.left(), y), small, over.1);
    }
}
/// The window is too short for the line under the name: the logo needs that room, and the line goes beside the buttons.
pub fn low(inner: Rect) -> bool {
    inner.height() < 230.0
}
/// That line, after the buttons.
pub fn beside(ui: &mut Ui, line: &[String]) {
    ui.add_space(8.0);
    ui.add(egui::Label::new(RichText::new(line.join("   ·   ")).size(13.0).color(P.text)).truncate());
}
/// What to say over the name: open now, or `rest`.
pub fn state<'a>(t: &'a I18n, g: &Game, open: Option<&Playing>, rest: &'a str) -> (&'a str, Color32) {
    match open.filter(|p| p.id == g.id) {
        Some(p) if !p.waiting => (t.tx("Jogando agora", "Playing now"), P.ok),
        None if g.shop.gone => (t.tx("Não está neste PC", "Not on this PC"), P.warn),
        _ => (rest, P.soft),
    }
}

/// The button to play, or what is going on with this game.
pub fn controls(ui: &mut Ui, t: &I18n, g: &Game, open: Option<&Playing>) -> Option<Do> {
    let mut ask = None;
    match open.filter(|p| p.id == g.id) {
        Some(p) if p.waiting => {
            ui::spinner(ui);
            let say = if g.by_store { t.tx("Esperando a {s} abrir o jogo", "Waiting for {s} to open the game").replace("{s}", &g.store) } else { t.tx("Abrindo o jogo", "Opening the game").into() };
            ui.label(RichText::new(say).font(theme::medium(14.0)).color(P.strong));
            if g.by_store && ui::act(ui, "X", t.tx("Parar de esperar", "Stop waiting"), true).clicked() {
                ask = Some(Do::Leave);
            }
        }
        Some(p) => {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 42.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, P.ok);
            ui.label(RichText::new(t.tx("Aberto há {n}", "Open for {n}").replace("{n}", &time(t, p.count.seconds()))).font(theme::medium(14.0)).color(P.strong));
            if ui::act(ui, "StopFill", t.tx("Encerrar acompanhamento", "Stop following"), true).on_hover_text(t.tx("Use se o jogo já fechou e um launcher ficou aberto. Guarda o tempo até aqui e desfaz a preparação do Windows; nenhum programa é fechado.", "Use this if the game already closed and a launcher stayed open. Saves the time so far and undoes the Windows preparation; no program is closed.")).clicked() {
                ask = Some(Do::Leave);
            }
        }
        None if g.shop.gone => {
            if g.store == "Steam" && !g.store_id.is_empty() {
                if ui::act(ui, "Download", t.tx("Instalar pela Steam", "Install from Steam"), true).clicked() {
                    ask = Some(Do::Address(format!("steam://install/{}", g.store_id)));
                }
            } else {
                ui::play(ui, t.tx("Jogar", "Play"), false).on_hover_text(t.tx("O programa do jogo não foi encontrado. Conecte o disco dele ou escolha o programa nos detalhes.", "The game's program was not found. Connect its disk or choose the program in the details."));
            }
        }
        None => {
            if ui::play(ui, t.tx("Jogar", "Play"), true).clicked() {
                ask = Some(Do::Play(g.id.clone()));
            }
        }
    }
    ask
}

/// One line of a menu.
fn item(ui: &mut Ui, icon: &'static str, text: &str) -> bool {
    let yes = ui.add(egui::Button::new((ui::icon_image(icon, 15.0, P.soft), text)).frame_when_inactive(false).min_size(vec2(210.0, 32.0)).right_text("")).clicked();
    if yes {
        ui.close();
    }
    yes
}
/// What can be done with a game anywhere it is shown. `page`: it is already open on its own page.
pub fn menu(ui: &mut Ui, t: &I18n, g: &Game, page: bool) -> Option<Do> {
    let mut ask = None;
    ui.spacing_mut().item_spacing.y = 2.0;
    if !page {
        if !g.shop.gone && item(ui, "PlayFill", t.tx("Jogar", "Play")) {
            ask = Some(Do::Play(g.id.clone()));
        }
        if item(ui, "Settings2", t.tx("Detalhes e ajustes", "Details and settings")) {
            ask = Some(Do::Open(g.id.clone()));
        }
    }
    if !g.shop.gone && item(ui, "FolderOpen", t.tx("Abrir a pasta do jogo", "Open the game's folder")) {
        ask = Some(Do::Folder(g.root()));
    }
    if g.store == "Steam" && !g.store_id.is_empty() && item(ui, "ExternalLink", t.tx("Ver na Steam", "See on Steam")) {
        ask = Some(Do::Address(format!("steam://nav/games/details/{}", g.store_id)));
    }
    if g.hidden {
        if item(ui, "Eye", t.tx("Mostrar na biblioteca", "Show in the library")) {
            ask = Some(Do::Show(g.id.clone()));
        }
    } else if g.store.is_empty() {
        if item(ui, "Trash2", t.tx("Tirar da biblioteca", "Remove from the library")) {
            ask = Some(Do::Remove(g.id.clone()));
        }
    } else if item(ui, "EyeOff", t.tx("Ocultar", "Hide")) {
        ask = Some(Do::Remove(g.id.clone()));
    }
    ask
}

// ------------------------------------------------------------- the page
/// What the disk says of the game, read on another thread each time the page is opened. The quickest comes first.
#[derive(Clone, Default)]
struct Facts {
    /// How much is known: 1 the tools of DarkHub, 2 also the saves, 3 also the upscale, 4 also the size.
    known: u8,
    anticheat: Option<String>,
    /// Limit of DarkPacer, and whether it is for this game, for all, or for another.
    limit: Option<(u64, bool, bool)>,
    /// Shortcut of the overlay.
    keys: String,
    /// Files and bytes of its saves. None: nobody knows where they are.
    save: Option<(usize, f64)>,
    /// The list of where games keep their saves was never read on this PC.
    unlisted: bool,
    /// It keeps something in the Windows registry.
    registry: bool,
    copies: usize,
    last_copy: i64,
    /// Played after the last copy.
    changed: bool,
    /// OptiScaler is in the game: whether it is on, its version and how it was set.
    upscale: Option<(bool, String, Opti)>,
    /// The game brings one of these: DLSS, FSR, XeSS.
    brings: Vec<&'static str>,
    /// Bytes on the disk, when no store says it.
    size: u64,
}
fn read(g: &Game, gpu: Gpu, tell: impl Fn(&Facts)) {
    let (exe, root) = (Path::new(&g.exe_path), g.root());
    let pacer: serde_json::Value = settings::load("pacer");
    let overlay: serde_json::Value = settings::load("overlay");
    let limit = pacer["fps"].as_u64().map(|f| {
        let game = pacer["game"].as_str().unwrap_or("");
        (f, !game.is_empty() && fsx::key(game) == fsx::key(exe), game.is_empty())
    });
    let mut f = Facts { known: 1, anticheat: fsx::anticheat_near(&root), limit, keys: overlay["settings"]["hotkey"].as_str().unwrap_or("Ctrl+Shift+F9").into(), ..Default::default() };
    tell(&f);
    if let Some(r) = saves::one(&g.name, exe) {
        (f.save, f.registry, f.changed, f.copies) = (Some((r.files, r.bytes)), r.registry, r.changed, r.versions.len());
        f.last_copy = r.versions.first().map_or(0, |v| v.info.at as i64);
    }
    f.unlisted = f.save.is_none() && !saves::listed();
    f.known = 2;
    tell(&f);
    let dir = Some(PathBuf::from(g.optiscaler.target_dir.trim())).filter(|d| d.is_dir());
    if let Ok(a) = optiscaler::analyze(exe, dir.as_deref(), &Choice::from(&g.optiscaler), gpu) {
        f.brings = [(a.found.dlss, "DLSS"), (a.found.fsr, "FSR"), (a.found.xess, "XeSS")].into_iter().filter(|x| x.0).map(|x| x.1).collect();
        let on = a.active();
        f.anticheat = a.anticheat.or(f.anticheat);
        f.upscale = a.installed.map(|r| {
            let o = r.optiscaler;
            let set = Opti { enabled: true, apply_on_launch: true, target_dir: g.optiscaler.target_dir.clone(), loader: o.loader, upscaler: o.upscaler, input_api: o.input_api, frame_gen: o.frame_gen, include_agility_sdk: o.include_agility_sdk };
            (on, o.source_version.unwrap_or_default(), set)
        });
    }
    f.known = 3;
    tell(&f);
    if g.shop.size == 0 && !g.shop.gone && !fsx::shelf(&root) {
        f.size = discover::folder_size(&root);
    }
    f.known = 4;
    tell(&f);
}

pub struct Page {
    pub id: String,
    /// The game in the library when it was last looked at, and with what the person is changing.
    was: Game,
    now: Game,
    /// The tags as they are typed.
    tags: String,
    /// The keyboard is in one of the fields.
    pub typing: bool,
    facts: Facts,
    look: Stream<Facts>,
    looked: bool,
    write: Job<Res<Game>>,
    sent: Option<Game>,
    pick: Ask<(Field, PathBuf)>,
    days: playtime::Kept,
    say: Say,
}
#[derive(Clone, Copy)]
enum Field {
    Program,
    Folder,
    Cover,
}

/// Leaving while something is typed keeps it.
impl Drop for Page {
    fn drop(&mut self) {
        self.leave();
    }
}
/// Writes what was changed in a game, and gives it as the library has it then.
pub fn write(g: Game) -> Res<Game> {
    library::change(|l| {
        if l.get(&g.id).is_none() {
            return Ok(g); // taken out meanwhile: it does not come back because of this
        }
        let id = l.upsert(g)?;
        Ok(l.get(&id).cloned().unwrap_or_default())
    })
}

impl Page {
    pub fn new(g: &Game) -> Self {
        Self { id: g.id.clone(), was: g.clone(), now: g.clone(), tags: g.tags.join(", "), typing: false, facts: Default::default(), look: Default::default(), looked: false, write: Default::default(), sent: None, pick: Default::default(), days: Default::default(), say: Default::default() }
    }
    /// Another page comes. What is typed is written now, and a tool opened from here may change the game meanwhile.
    pub fn leave(&mut self) {
        if let Some(g) = self.unsaved() {
            std::thread::spawn(move || write(g));
        }
        self.looked = false;
    }
    /// What was changed and is not on its way to the library yet. Nothing here is newer than the library after this.
    pub fn unsaved(&mut self) -> Option<Game> {
        let new = self.now != self.was && self.sent.as_ref() != Some(&self.now);
        self.set(self.now.clone());
        new.then(|| self.now.clone())
    }
    /// The game with a change that may still be on its way to the library.
    pub fn changed(&self) -> Option<&Game> {
        (self.now != self.was).then_some(&self.now)
    }
    /// The game as the library has it now.
    fn set(&mut self, g: Game) {
        let who = |g: &Game| (g.exe_path.clone(), g.name.clone(), g.steam_app_id.clone(), g.root());
        if who(&g) != who(&self.was) {
            // what was read is of another program
            (self.looked, self.facts) = (false, Facts::default());
        }
        self.was = g;
    }

    /// Takes what changed in the library without losing what is being typed.
    fn follow(&mut self, t: &I18n, l: &Library) {
        if let Some(r) = self.write.poll() {
            let sent = self.sent.take();
            match settle(r) {
                Ok(g) => {
                    if sent.as_ref() == Some(&self.now) {
                        self.now = g.clone();
                        self.tags = g.tags.join(", ");
                    }
                    self.set(g);
                    self.say.clear();
                }
                Err(e) => {
                    // it was not kept: the screen goes back to what is
                    self.now = self.was.clone();
                    self.tags = self.now.tags.join(", ");
                    self.say.bad(t, &e);
                }
            }
        }
        let Some(g) = l.get(&self.id).filter(|g| **g != self.was && !self.write.running()) else { return };
        if self.now == self.was {
            self.now = g.clone();
            self.tags = g.tags.join(", ");
        } else {
            counted(&mut self.now, g);
        }
        self.set(g.clone());
    }

    /// `news`: how what was asked of the library went, such as opening this game.
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx, l: &Arc<Library>, open: Option<&Playing>, news: &Say) -> Option<Do> {
        let t = cx.t;
        self.follow(t, l);
        // read again: what was known stays until all of it is
        if let Some(f) = self.look.poll().pop().filter(|f| f.known >= self.facts.known) {
            self.facts = f;
        }
        if !self.looked {
            self.looked = true;
            let (g, gpu) = (self.was.clone(), optiscaler::gpu(cx.sensors.snapshot().main_gpu().map_or("", |g| g.name.as_str())));
            self.look.start(ui.ctx(), move |out| read(&g, gpu, |f| _ = out.send(f.clone())));
        }
        if let Some((what, p)) = self.pick.poll() {
            match what {
                Field::Program => self.now.change_exe(&p),
                Field::Folder => self.now.working_dir = p.display().to_string(),
                Field::Cover => self.now.cover_path = p.display().to_string(),
            }
        }
        let mut ask = self.top(ui, t, open);
        news.show(ui);
        self.say.show(ui);
        self.numbers(ui, t, &mut ask);
        playtime::game(ui, t, self.days.get(l, open, Some(&self.id)));
        ui.add_space(14.0);
        ui::section(ui, t.tx("O DarkHub neste jogo", "DarkHub in this game"));
        self.tools(ui, cx);
        ui.add_space(14.0);
        self.windows(ui, t);
        self.typing = self.rest(ui, t, &mut ask);
        if self.now != self.was && !self.typing && !self.write.running() {
            let g = self.now.clone();
            self.sent = Some(g.clone());
            self.write.start(ui.ctx(), move || write(g));
        }
        ask
    }

    fn top(&self, ui: &mut Ui, t: &I18n, open: Option<&Playing>) -> Option<Do> {
        let g = &self.was;
        let inner = stage(ui, Some(g), None, 1.0);
        let mut ask = None;
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_max_y(inner.top() + 32.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            if ui::act(ui, "ArrowLeft", nav::name(t, "library"), true).clicked() {
                ask = Some(Do::Back);
            }
        });
        words(ui, inner.with_min_y(inner.top() + 44.0).with_max_y(inner.bottom() - 56.0), g, state(t, g, open, store_name(t, g)), &[]);
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_min_y(inner.bottom() - 42.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            ask = controls(ui, t, g, open).or(ask.take());
            let b = on_art(ui, "MoreHorizontal", t.tx("Mais ações", "More actions"));
            if let Some(m) = egui::Popup::menu(&b).show(|ui| menu(ui, t, g, true)) {
                ask = m.inner.or(ask.take());
            }
        });
        ui.add_space(8.0);
        ask
    }

    /// How long, when, how much: always the same four, over the four tools.
    fn numbers(&self, ui: &mut Ui, t: &I18n, ask: &mut Option<Do>) {
        let g = &self.was;
        let none = || "--".to_string();
        let here = (g.play_count > 0).then(|| t.tx("{h} pelo DarkHub", "{h} through DarkHub").replace("{h}", &time(t, g.playtime_seconds)));
        let (label, hours, how) = if g.shop.seconds > 0 {
            let other = g.shop.other.then(|| if here.is_some() { t.tx("Outra conta", "Another account") } else { t.tx("Em outra conta deste PC", "With another account on this PC") }.to_string());
            (t.tx("Tempo na {s}", "Time on {s}").replace("{s}", &g.store), time(t, g.shop.seconds), other.into_iter().chain(here).collect::<Vec<_>>().join(" · "))
        } else {
            let times = if g.play_count == 1 { t.tx("Aberto 1 vez por aqui", "Opened once from here").to_string() } else { t.tx("Aberto {n} vezes por aqui", "Opened {n} times from here").replace("{n}", &g.play_count.to_string()) };
            (t.tx("Tempo de jogo", "Time played").into(), here.as_ref().map_or_else(none, |_| time(t, g.playtime_seconds)), here.map_or_else(|| t.tx("Conta quando você abre por aqui", "Counts when you open it from here").into(), |_| times))
        };
        let last = Some(ago(t, g.last())).filter(|s| !s.is_empty()).map_or_else(|| (none(), t.tx("Sem registro ainda", "No record yet").into()), |s| (upper(&s), fsx::when(t, g.last())));
        let size = Some(g.shop.size.max(self.facts.size)).filter(|n| *n > 0).map_or_else(none, |n| t.bytes(n as f64));
        let save = match self.facts.save {
            _ if self.facts.known < 2 => (none(), t.tx("Verificando…", "Checking…").into()),
            Some((n, bytes)) if n > 0 => (t.bytes(bytes), files(t, n)),
            Some(_) if self.facts.registry => (none(), t.tx("Fica no registro do Windows", "Kept in the Windows registry").into()),
            Some(_) => (none(), t.tx("Nenhum arquivo ainda", "No file yet").into()),
            None if self.facts.unlisted => (none(), t.tx("Ainda não procurado", "Not looked for yet").into()),
            None => (none(), t.tx("Lugar desconhecido", "Unknown place").into()),
        };
        let v = [
            ("Clock", label.as_str(), hours, how, false),
            ("Calendar", t.tx("Última vez", "Last played"), last.0, last.1, false),
            ("HardDrive", t.tx("Espaço no disco", "Space on disk"), size, g.root().display().to_string(), !g.shop.gone),
            ("Save", t.tx("Save do jogo", "The game's save"), save.0, save.1, false),
        ];
        ui::spans(ui, 195.0, 4, &[(1, 88.0); 4], |ui, n| {
            let (icon, label, value, detail, link) = &v[n];
            let r = ui::metric(ui, Metric { icon, tint: P.violet, label, value, detail, level: None, alarm: false, link: *link });
            if *link && r.on_hover_text(t.tx("Abrir a pasta do jogo", "Open the game's folder")).clicked() {
                *ask = Some(Do::Folder(g.root()));
            }
        });
    }

    /// One card for each tool, with how it is for this game. The card opens the tool; the switch, where there is one, does it here.
    fn tools(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, g, f) = (cx.t, &self.was, &self.facts);
        let wait = t.tx("Verificando…", "Checking…");
        let plain = |s: &str| (s.to_string(), P.muted);
        let upscale = match &f.upscale {
            _ if f.known < 3 => plain(wait),
            Some((true, v, _)) => (t.tx("OptiScaler {v} ativo", "OptiScaler {v} on").replace("{v}", v).replace("  ", " "), P.ok),
            Some((false, ..)) => (t.tx("OptiScaler instalado, mas não está ativo", "OptiScaler is installed but not on").into(), P.warn),
            None if !f.brings.is_empty() => plain(&t.tx("O jogo tem {x}", "The game has {x}").replace("{x}", &f.brings.join(", "))),
            None => plain(t.tx("Nada instalado neste jogo", "Nothing installed in this game")),
        };
        let overlay = if f.known < 1 { plain(wait) } else if f.keys.is_empty() { plain(nav::about(t, "overlay")) } else { plain(&t.tx("{k} mostra e esconde", "{k} shows and hides it").replace("{k}", &f.keys)) };
        let limit = match (&f.anticheat, f.limit) {
            _ if f.known < 1 => plain(wait),
            (Some(a), _) => (t.tx("Não entra neste jogo: ele tem {a}", "Stays out of this game: it has {a}").replace("{a}", a), P.warn),
            (_, Some((0, ..)) | None) => plain(t.tx("Sem limite escolhido", "No limit chosen")),
            (_, Some((n, here, all))) => plain(&if here { t.tx("{n} FPS, só neste jogo", "{n} FPS, only in this game") } else if all { t.tx("{n} FPS em qualquer jogo", "{n} FPS in any game") } else { t.tx("Escolhido para outro jogo", "Chosen for another game") }.replace("{n}", &n.to_string())),
        };
        let save = match f.copies {
            _ if f.known < 2 => plain(wait),
            _ if f.unlisted => plain(nav::about(t, "savebackup")),
            0 => plain(t.tx("Nenhuma cópia guardada", "No copy kept yet")),
            _ if f.changed => (t.tx("O save mudou depois da última cópia", "The save changed after the last copy").into(), P.warn),
            1 => plain(&t.tx("1 cópia, {d}", "1 copy, {d}").replace("{d}", &ago(t, f.last_copy))),
            n => plain(&t.tx("{n} cópias, a última {d}", "{n} copies, the last {d}").replace("{n}", &n.to_string()).replace("{d}", &ago(t, f.last_copy))),
        };
        let all: [(&'static str, &'static str, &str, (String, Color32), Option<&str>); 4] = [
            ("optiscaler", "Expand", nav::name(t, "optiscaler"), upscale, None),
            ("overlay", "Overlay", nav::name(t, "overlay"), overlay, Some(t.tx("Mostrar quando um jogo abre", "Show when a game opens"))),
            ("darkpacer", "Activity", t.tx("Limite de FPS", "FPS limit"), limit, Some(t.tx("Limitar agora", "Limit now"))),
            ("savebackup", "Archive", t.tx("Backup do save", "Save backup"), save, Some(t.tx("Guardar quando um jogo fecha", "Back up when a game closes"))),
        ];
        let tab = format!("game:{}", g.exe_path);
        let mut go = None;
        ui::spans(ui, 215.0, 4, &[(1, 92.0); 4], |ui, n| {
            let (page, icon, title, line, switch) = &all[n];
            if tool(ui, page, icon, title, line, *switch) {
                go = Some(*page);
            }
        });
        if let Some(page) = go {
            nav::go_to(cx, page, &tab);
        }
    }

    /// The options of Windows while the game is open: one switch, and which ones in a fold.
    fn windows(&mut self, ui: &mut Ui, t: &I18n) {
        let g = &mut self.now;
        let cheat = &self.facts.anticheat;
        ui::card(ui, |ui| {
            let mut on = g.profile().is_some_and(|p| p.any());
            let name = t.tx("Preparar o Windows para este jogo", "Prepare Windows for this game");
            ui::setting(ui, "Rocket", name, t.tx("Energia, prioridade, placa de vídeo e mouse. Só enquanto o jogo está aberto: ao fechar, tudo volta a ser como era.", "Power, priority, graphics card and mouse. Only while the game is open: when it closes, everything goes back to how it was."), |ui| {
                if ui::switch(ui, &mut on, name).changed() {
                    g.prepare(on, t.tx("Padrão", "Default"));
                }
            });
            if !on {
                return;
            }
            if g.profile().is_some_and(|p| p.disable_fullscreen_optimizations) {
                ui::notice(ui, P.warn, t.tx("As otimizações de tela cheia estão desligadas neste jogo: em tela cheia, o overlay pode não aparecer e o clipe pode travar. Para usar os dois, desmarque isso abaixo.", "Fullscreen optimizations are off in this game: in full screen the overlay may not show and the clip may freeze. To use both, untick it below."));
            }
            ui::fold(t.tx("Escolher o que muda", "Choose what changes")).id_salt("prepare").show(ui, |ui| {
                if g.profiles.len() > 1 {
                    // profiles made in the earlier versions: the ones that are not used keep their options
                    ui.horizontal(|ui| {
                        let l = ui.label(t.tx("Perfil", "Profile"));
                        let now = g.profile().map(|p| p.name.clone()).unwrap_or_default();
                        ui::combo("profile").width(220.0).selected_text(now).show_ui(ui, |ui| {
                            for p in &g.profiles {
                                ui::choice(ui, &mut g.default_profile_id, p.id.clone(), p.name.clone());
                            }
                        }).response.labelled_by(l.id);
                    });
                }
                let id = g.default_profile_id.clone();
                let Some(p) = g.profiles.iter_mut().find(|p| p.id == id) else { return };
                let priority = t.tx("Prioridade alta para o jogo", "High priority for the game");
                ui::check(ui, &mut p.power_plan_high, t.tx("Plano de energia de alto desempenho", "High performance power plan"));
                match cheat {
                    Some(a) => ui::check(ui, &mut p.process_priority_high, format!("{priority} ({})", t.tx("não neste: ele tem {a}", "not in this one: it has {a}").replace("{a}", a))),
                    None => ui::check(ui, &mut p.process_priority_high, priority),
                };
                ui::check(ui, &mut p.gpu_high_performance, t.tx("Usar a placa de vídeo mais rápida", "Use the fastest graphics card"));
                ui::check(ui, &mut p.disable_fullscreen_optimizations, t.tx("Desligar as otimizações de tela cheia do Windows", "Turn off Windows fullscreen optimizations"));
                ui::check(ui, &mut p.disable_mouse_acceleration, t.tx("Desligar a aceleração do mouse", "Turn off mouse acceleration"));
                // the last one unmarked is the same as the switch
                if !p.any() {
                    g.default_profile_id.clear();
                }
            });
        });
    }

    /// The rare settings, folded. True while something is being typed.
    fn rest(&mut self, ui: &mut Ui, t: &I18n, ask: &mut Option<Do>) -> bool {
        let mut typing = false;
        let busy = self.pick.running();
        let mut pick: Option<Field> = None;
        let g = &mut self.now;
        let kept = self.facts.upscale.as_ref().map(|u| &u.2);
        ui::fold(t.tx("Avançado", "Advanced")).id_salt("advanced").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let mut text = |ui: &mut Ui, v: &mut String, name: &str, hint: &str, on: bool| {
                // a place of its own: in what the line leaves it would grow a little in each frame
                let r = ui.allocate_ui(vec2(320.0, 32.0), |ui| ui.add_enabled(on, egui::TextEdit::singleline(v).hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7)))).inner;
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
                typing |= r.has_focus();
            };
            let name = t.tx("Nome", "Name");
            ui::setting(ui, "Type", name, "", |ui| text(ui, &mut g.name, name, "", true));
            ui::setting(ui, "AppWindow", t.tx("Programa", "Program"), &g.exe_path, |ui| {
                if ui::button(ui, t.tx("Trocar", "Change"), !busy).clicked() {
                    pick = Some(Field::Program);
                }
            });
            if matches!(g.store.as_str(), "Steam" | "Epic" | "Riot") && !g.store_id.is_empty() {
                ui::setting(ui, "Plug", t.tx("Como abrir", "How it opens"), t.tx("Pela loja o jogo entra na sua conta e se atualiza sozinho.", "Through the store the game signs in to your account and updates itself."), |ui| {
                    ui::choice(ui, &mut g.by_store, false, t.tx("Direto pelo programa", "Its program directly"));
                    ui::choice(ui, &mut g.by_store, true, t.tx("Pela {s}", "Through {s}").replace("{s}", &g.store));
                });
            }
            let deaf = g.by_store && matches!(g.store.as_str(), "Epic" | "Riot");
            let name = t.tx("Argumentos", "Arguments");
            ui::setting(ui, "Terminal", name, if deaf { t.tx("A loja abre este jogo sem argumentos. Para usar os seus, abra direto pelo programa.", "The store opens this game without arguments. To use yours, open its program directly.") } else { "" }, |ui| text(ui, &mut g.args, name, "-windowed -novid", !deaf));
            let name = t.tx("Pasta inicial", "Start folder");
            ui::setting(ui, "Folder", name, "", |ui| {
                if ui::icon_button(ui, "FolderOpen", t.tx("Escolher a pasta", "Choose the folder")).clicked() && !busy {
                    pick = Some(Field::Folder);
                }
                text(ui, &mut g.working_dir, name, t.tx("A pasta do programa", "The program's folder"), true);
            });
            let own = !g.cover_path.is_empty() && !crate::covers::found(&g.cover_path);
            let from = if own { g.cover_path.clone() } else { t.tx("Achada sozinha pelo DarkHub.", "Found by DarkHub on its own.").into() };
            ui::setting(ui, "Image", t.tx("Capa", "Cover"), &from, |ui| {
                if own && ui::button(ui, t.tx("Voltar à da loja", "Back to the store's"), true).clicked() {
                    g.cover_path.clear();
                    return;
                }
                if ui::button(ui, t.tx("Escolher imagem", "Choose a picture"), !busy).clicked() {
                    pick = Some(Field::Cover);
                }
            });
            if g.store != "Steam" {
                let name = t.tx("Número na Steam", "Number on Steam");
                ui::setting(ui, "Hash", name, t.tx("Para achar a capa e os saves quando o nome não basta.", "To find the cover and the saves when the name is not enough."), |ui| text(ui, &mut g.steam_app_id, name, "1145360", true));
            }
            let name = t.tx("Etiquetas", "Tags");
            ui::setting(ui, "Tag", name, t.tx("Separadas por vírgula. A busca também procura nelas.", "Separated by commas. The search looks in them too."), |ui| text(ui, &mut self.tags, name, "rpg, coop", true));
            if kept.is_some() || g.optiscaler.enabled {
                let mut on = g.optiscaler.enabled && g.optiscaler.apply_on_launch;
                let name = t.tx("Manter o OptiScaler instalado", "Keep OptiScaler installed");
                ui::setting(ui, "Expand", name, t.tx("Uma atualização do jogo pode tirar o OptiScaler. Ligado, ele é conferido antes de abrir e volta com as mesmas escolhas.", "A game update may take OptiScaler out. When on, it is checked before the game opens and comes back with the same choices."), |ui| {
                    if ui::switch(ui, &mut on, name).changed() {
                        match kept {
                            // the same choices it has now
                            Some(now) if on => g.optiscaler = now.clone(),
                            _ => (g.optiscaler.enabled, g.optiscaler.apply_on_launch) = (on, on),
                        }
                    }
                });
            }
            let (icon, title, help, act) = if g.store.is_empty() {
                ("Trash2", t.tx("Tirar da biblioteca", "Remove from the library"), t.tx("O jogo e os saves continuam no PC.", "The game and its saves stay on the PC."), t.tx("Tirar", "Remove"))
            } else if g.hidden {
                ("Eye", t.tx("Este jogo está oculto", "This game is hidden"), "", t.tx("Mostrar", "Show"))
            } else {
                ("EyeOff", t.tx("Ocultar este jogo", "Hide this game"), t.tx("Ele sai da biblioteca e fica em Ocultos. Nada é desinstalado.", "It leaves the library and stays under Hidden. Nothing is uninstalled."), t.tx("Ocultar", "Hide"))
            };
            ui::setting(ui, icon, title, help, |ui| {
                if ui::button(ui, act, true).clicked() {
                    *ask = Some(if g.hidden { Do::Show(g.id.clone()) } else { Do::Remove(g.id.clone()) });
                }
            });
        });
        g.tags = self.tags.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        if let Some(what) = pick {
            let from = PathBuf::from(if g.working_dir.is_empty() { g.root() } else { PathBuf::from(&g.working_dir) });
            let title = match what { Field::Program => t.tx("Programa do jogo", "The game's program"), Field::Folder => t.tx("Pasta inicial", "Start folder"), Field::Cover => t.tx("Capa do jogo", "The game's cover") }.to_string();
            self.pick.open(ui.ctx(), move |d| {
                let d = d.set_title(title);
                match what {
                    Field::Program => d.add_filter("exe", &["exe"]).set_directory(from).pick_file(),
                    Field::Folder => d.set_directory(from).pick_folder(),
                    Field::Cover => d.add_filter("png, jpg, webp", &["png", "jpg", "jpeg", "webp"]).pick_file(),
                }.map(|p| (what, p))
            });
        }
        typing
    }
}

/// What DarkHub and the stores count, which nobody types: taken from the library into a copy that is being changed.
fn counted(mine: &mut Game, now: &Game) {
    *mine = Game {
        playtime_seconds: now.playtime_seconds,
        play_count: now.play_count,
        last_played_at: now.last_played_at,
        updated_at: now.updated_at,
        created_at: now.created_at,
        store: now.store.clone(),
        store_id: now.store_id.clone(),
        install_dir: now.install_dir.clone(),
        hidden: now.hidden,
        is_new: now.is_new,
        shop: now.shop.clone(),
        ..std::mem::take(mine)
    };
}

/// A button with only an icon over the art: it needs a ground of its own to be seen on a light picture.
pub fn on_art(ui: &mut Ui, icon: &'static str, name: &str) -> egui::Response {
    let under = ui.painter().add(egui::Shape::Noop);
    let r = ui::icon_button(ui, icon, name);
    ui.painter().set(under, egui::epaint::RectShape::filled(r.rect.expand2(vec2(1.0, 2.0)), 9.0, P.panel.gamma_multiply(0.72)));
    r
}

/// The card of a tool. True when it was clicked, away from its switch.
fn tool(ui: &mut Ui, page: &'static str, icon: &'static str, title: &str, line: &(String, Color32), switch: Option<&str>) -> bool {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{title}. {}", line.0)));
        if !ui.is_rect_visible(r) {
            return resp.clicked();
        }
        let hot = ui::surface(ui, r, &resp, P.violet, false);
        ui::glyph_at(ui, icon, P.violet, Rect::from_center_size(pos2(r.left() + 38.0, r.center().y), Vec2::splat(44.0)), hot);
        let left = r.left() + 72.0;
        let mut right = r.right() - 14.0;
        if let Some((name, now)) = switch.and_then(|s| Some((s, nav::switch(page)?))) {
            right -= 44.0;
            let mut on = now;
            let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(pos2(r.right() - 32.0, r.center().y), vec2(36.0, 20.0))));
            if ui::switch(&mut u, &mut on, name).on_hover_text(if line.1 == P.warn { format!("{name}. {}", line.0) } else { name.into() }).changed() {
                nav::set_switch(page, on);
            }
        } else {
            ui::chevron(ui, pos2(r.right() - 18.0 + 2.0 * hot, r.center().y), 0.0, P.muted.lerp_to_gamma(P.strong, hot));
            right -= 14.0;
        }
        let name = ui::text_in(ui, title, theme::semibold(14.5), P.strong, right - left, 1);
        let about = ui::text_in(ui, &line.0, egui::FontId::proportional(12.0), line.1, right - left, 2);
        let top = r.center().y - (name.size().y + 3.0 + about.size().y) / 2.0;
        let y = top + name.size().y + 3.0;
        ui.painter().galley(pos2(left, top), name, P.strong);
        ui.painter().galley(pos2(left, y), about, line.1);
        resp.clicked()
    })
}

/// Adds what the person dropped or chose: a program, or a shortcut to one or to a game of Steam. Gives the id of the game.
pub fn add(file: &Path) -> Res<String> {
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let game = match ext.as_str() {
        "exe" => Game::from_exe(&name_of(file), file),
        "lnk" => {
            let (exe, args, dir) = shortcut(file).ok_or_else(|| fail("Este atalho não aponta para um programa:", "This shortcut does not point to a program:").with(file.display()))?;
            let g = Game::from_exe(&stem, &exe);
            Game { args, working_dir: if dir.is_empty() { g.working_dir.clone() } else { dir }, ..g }
        }
        "url" => {
            let text = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
            let id = steam_id(&text).ok_or_else(|| fail("Este atalho não é de um jogo da Steam:", "This shortcut is not for a Steam game:").with(file.display()))?;
            return library::change(|l| {
                let g = l.games.iter_mut().find(|g| g.steam_app_id == id).ok_or_else(|| fail("Este jogo ainda não está instalado neste PC. Instale pela Steam e ele aparece aqui sozinho.", "This game is not installed on this PC yet. Install it from Steam and it shows up here by itself."))?;
                g.hidden = false;
                Ok(g.id.clone())
            });
        }
        // several may be let go at once: which one
        _ => return Err(fail("Só entram programas (.exe) e atalhos de jogos. Este ficou de fora:", "Only programs (.exe) and shortcuts of games can be added. This one was left out:").with(file.display())),
    };
    library::change(|l| {
        let key = fsx::key(&game.exe_path);
        if let Some(g) = l.games.iter_mut().find(|g| fsx::key(&g.exe_path) == key) {
            g.hidden = false; // it was here already
            return Ok(g.id.clone());
        }
        l.upsert(game)
    })
}
/// `URL=steam://rungameid/620` of a shortcut that Steam makes.
fn steam_id(url_file: &str) -> Option<String> {
    let url = url_file.lines().find_map(|l| l.trim().strip_prefix("URL="))?;
    let id: String = url.strip_prefix("steam://rungameid/")?.chars().take_while(char::is_ascii_digit).collect();
    (!id.is_empty()).then_some(id)
}
/// A name from the program: its own, or of its folder when it is called like any other game.
fn name_of(exe: &Path) -> String {
    let tidy = |s: &str| {
        let s = s.trim_end_matches("-Win64-Shipping").trim_end_matches("-WinGDK-Shipping");
        crate::covers::clean_name(s).split(' ').filter(|w| !["x64", "x86", "win64", "win32", "64", "launcher"].contains(&w.to_lowercase().as_str())).collect::<Vec<_>>().join(" ")
    };
    let plain = |s: &str| s.len() < 3 || ["game", "play", "start", "client", "main", "app", "run"].contains(&s.to_lowercase().as_str());
    let own = tidy(&exe.file_stem().unwrap_or_default().to_string_lossy());
    if !plain(&own) {
        return own;
    }
    let place = ["bin", "binaries", "win64", "win32", "x64", "x86", "game", "build", "release"];
    exe.ancestors().skip(1).filter_map(|d| d.file_name()).map(|n| n.to_string_lossy()).find(|n| !place.contains(&n.to_lowercase().as_str())).map(|n| tidy(&n)).filter(|n| !n.is_empty()).unwrap_or(own)
}
/// Program, arguments and folder of a Windows shortcut.
fn shortcut(file: &Path) -> Option<(PathBuf, String, String)> {
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    let read = || unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(file), STGM_READ).ok()?;
        let (mut exe, mut args, mut dir) = ([0u16; 1024], [0u16; 2048], [0u16; 1024]);
        l.GetPath(&mut exe, std::ptr::null_mut(), 0).ok()?;
        let _ = (l.GetArguments(&mut args), l.GetWorkingDirectory(&mut dir));
        let exe = PathBuf::from(fsx::wide(&exe));
        exe.is_file().then(|| (exe, fsx::wide(&args), fsx::wide(&dir)))
    };
    unsafe {
        let on = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = read();
        if on {
            CoUninitialize();
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn hours_and_days_as_people_say_them() {
        let t = I18n::new(Lang::Pt);
        let en = I18n::new(Lang::En);
        assert_eq!([30, 90, 3600, 5400, 35_820, 360_360].map(|s| time(&t, s)), ["menos de 1 min", "1 min", "1 h", "1,5 h", "10 h", "100 h"]);
        assert_eq!([0, 1, 5, 15, 65, 400, 800].map(|n| days(&t, n)), ["hoje", "ontem", "há 5 dias", "há 2 semanas", "há 2 meses", "há 1 ano", "há 2 anos"]);
        assert_eq!([1, 13, 21, 731].map(|n| days(&en, n)), ["yesterday", "13 days ago", "3 weeks ago", "2 years ago"]);
        assert_eq!(ago(&t, 0), "");
    }
    #[test]
    fn hours_of_two_counts_are_told_apart() {
        let t = I18n::new(Lang::Pt);
        let mut g = Game { store: "Steam".into(), playtime_seconds: 7200, ..Default::default() };
        (g.shop.seconds, g.shop.other) = (360_000, true);
        assert_eq!(facts_line(&t, &g), ["100 h na Steam, em outra conta deste PC", "2 h pelo DarkHub"]);
        g.shop = Default::default();
        assert_eq!(facts_line(&t, &g), ["2 h de jogo", "Steam"]);
        assert_eq!(facts_line(&t, &Game::default()), ["Adicionado por você"]);
    }
    #[test]
    fn names_from_programs_and_shortcuts() {
        for (p, n) in [(r"C:\G\HollowKnight.exe", "Hollow Knight"), (r"C:\G\My Game\bin\x64\game.exe", "My Game"), (r"D:\G\Palworld\Pal\Binaries\Win64\Palworld-Win64-Shipping.exe", "Palworld"), (r"C:\Celeste\Celeste.exe", "Celeste")] {
            assert_eq!(name_of(Path::new(p)), n);
        }
        assert_eq!(steam_id("[InternetShortcut]\r\nIconIndex=0\r\nURL=steam://rungameid/620\r\n").as_deref(), Some("620"));
        assert!(steam_id("URL=https://example.com").is_none() && steam_id("URL=steam://rungameid/x").is_none());
        assert!(shortcut(Path::new(r"C:\none.lnk")).is_none() && add(Path::new(r"C:\a.txt")).is_err());
    }
    #[test]
    fn what_is_typed_is_not_lost_when_the_hours_change() {
        let mut mine = Game { id: "a".into(), name: "New name".into(), args: "-w".into(), ..Default::default() };
        counted(&mut mine, &Game { id: "a".into(), name: "Old".into(), playtime_seconds: 9, updated_at: 7, store: "Steam".into(), ..Default::default() });
        assert_eq!((mine.name.as_str(), mine.args.as_str(), mine.playtime_seconds, mine.updated_at, mine.store.as_str()), ("New name", "-w", 9, 7, "Steam"));
    }
    #[test]
    fn another_page_may_change_the_game_after_this_one_is_left() {
        let g = Game { id: "a".into(), name: "G".into(), ..Default::default() };
        let mut p = Page::new(&g);
        assert!(p.changed().is_none() && p.unsaved().is_none());
        p.now.args = "-w".into();
        assert!(p.changed().is_some_and(|g| g.args == "-w"));
        let typed = p.unsaved().unwrap();
        assert!(typed.args == "-w" && p.unsaved().is_none() && p.changed().is_none());
        // the tool that was opened from here changes something else
        let mut later = typed;
        later.optiscaler.enabled = true;
        p.follow(&I18n::new(Lang::Pt), &Library { games: vec![later.clone()], ..Default::default() });
        assert!(p.now == later && p.changed().is_none());
    }
}
