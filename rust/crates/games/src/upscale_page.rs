//! The games of this PC with their upscalers: what is newer goes in with one click, and everything has a way back.
use crate::fsx::{self, Fail, Res, fail};
use crate::game_page::upper;
use crate::library::{self, Game};
use crate::optiscaler::{self, Analysis, Backup, Choice, Gpu, LOADERS};
use crate::say::{fill, settle};
use crate::upscale::{self, Event, Get, Kind, Look, Report, State, Step, Store, Want, name_of};
use crate::watch::Watch;
use crate::{covers, discover, dlss};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::work::Stream;
use dh_core::{Cx, activity, motion, nav, settings, sys};
use eframe::egui::{self, Align, Color32, FontId, Key, Layout, Rect, RichText, Role, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Until here the cards are big, with everything about the game on them.
const FEW: usize = 4;
/// From here on there is a search.
const MANY: usize = 8;

/// How a job on one game went, in both languages. False: only in part.
type Told = Res<(bool, [String; 2])>;
enum Msg {
    On(Event),
    /// The download that was going on ended, well or not.
    Got,
    Batch(Report),
    One(String, Told),
}
/// How it went with one game.
#[derive(Clone, Copy)]
enum End {
    Well,
    Part,
    Same,
}
/// The job that is running.
#[derive(Default)]
struct Doing {
    /// The games in it, and how it went with the ones that are done.
    games: BTreeMap<String, Option<End>>,
    now: Option<String>,
    /// What is being downloaded, bytes so far and in all.
    get: Option<(&'static str, u64, u64)>,
}

/// What a button on a game asks for.
#[derive(Clone, PartialEq, Debug)]
enum Do {
    Sheet,
    Update,
    /// These stay as they are, though there are newer ones.
    Leave(Vec<Step>),
    /// NVIDIA's files back to the game's own.
    Dlss,
    /// OptiScaler with these choices; the version, when it is not the newest one.
    Install(Choice, Option<String>),
    /// OptiScaler out, and maybe the files of a copy made by hand on top.
    Out(Option<String>),
    /// These copies of files.
    Delete(Vec<String>),
    Old(PathBuf),
}
impl Do {
    /// Puts files in a game: with anti-cheat only after a question.
    fn changes(&self) -> bool {
        matches!(self, Do::Update | Do::Install(..))
    }
}

/// Everything about one game that takes the disk.
struct More {
    a: Analysis,
    backups: Vec<Backup>,
    /// The copies that nothing needs any more, and their size.
    spare: (Vec<String>, u64),
    /// There is something to make a copy of.
    loose: bool,
}
#[derive(Default)]
struct Sheet {
    /// Key of the game; empty: the DLSS 5 Autopilot.
    key: String,
    drawn: bool,
    choice: Option<Choice>,
    more: Job<Res<More>>,
    /// What was read, and of which reading of the game.
    seen: Option<(i64, Res<More>)>,
}

#[derive(Default)]
pub struct Page {
    /// Set when somebody asks for a reading, and then left alone: nothing moves under the mouse.
    order: Vec<String>,
    sort: bool,
    sheet: Option<Sheet>,
    /// Asked for from outside, and whether the list was read again for it.
    wanted: Option<(String, bool)>,
    /// The card to go back to when the sheet closes.
    back: Option<String>,
    query: String,
    only: u8,
    load: Job<()>,
    scan: Job<Option<Fail>>,
    /// The list was looked after since the page opened.
    kept: bool,
    watch: Watch<BTreeSet<String>>,
    /// The games that are running, by key.
    opened: BTreeSet<String>,
    job: Stream<Msg>,
    stop: Arc<AtomicBool>,
    doing: Option<Doing>,
    fails: BTreeMap<String, Fail>,
    said: Option<(Color32, String)>,
    /// Waits for a yes.
    ask: Option<(String, Do)>,
    program: Ask<PathBuf>,
    folder: Ask<PathBuf>,
    /// The game, and the program or folder that was chosen for it.
    place: Ask<(String, PathBuf)>,
    added: Job<Res<String>>,
    /// A small choice on its way to the disk.
    quick: Job<()>,
    /// The switch of the sheet as it was just left, until then.
    launch: Option<bool>,
}

// --------------------------------------------------------------------- words
fn word(t: &I18n, s: &Store, l: &Look, state: State) -> (&'static str, Color32) {
    let (pt, en, c) = match state {
        State::Unread => ("Lendo", "Reading", P.muted),
        State::Open => ("Aberto", "Open", P.sky),
        State::AntiCheat => ("Anti-cheat", "Anti-cheat", P.warn),
        State::Broken => ("Incompleto", "Incomplete", P.bad),
        State::Update => ("Atualização", "Update", P.violet),
        State::Fine if !s.compared(l) => ("Por conferir", "Not checked yet", P.muted),
        State::Fine if !s.newer(l).is_empty() => ("Como você deixou", "As you left it", P.muted),
        State::Fine if l.by_hand => ("Instalado à mão", "Installed by hand", P.muted),
        State::Fine if l.fixed() => ("Não se atualiza", "Cannot be updated", P.muted),
        State::Fine => match upscale::offer(s.gpu(), l) {
            (Some(_), _) => ("Pode melhorar", "Can be better", P.soft),
            (_, upscale::LOST) => ("Falta o programa", "Program not found", P.muted),
            _ => ("Em dia", "Up to date", P.ok),
        },
        State::Nothing => ("Sem upscaler", "No upscaler", P.muted),
    };
    (if t.lang == dh_core::i18n::Lang::En { en } else { pt }, c)
}
/// 310.9.1.0 is 310.9.1 to people.
fn short(v: &str) -> String {
    let mut p: Vec<&str> = v.trim_start_matches('v').split('.').take(3).collect();
    while p.len() > 2 && p.last() == Some(&"0") {
        p.pop();
    }
    p.join(".")
}
/// One upscaler of a game: its name, the version there and the newest one, when that is another.
struct Line {
    name: &'static str,
    now: String,
    new: Option<String>,
    /// Where it is and the whole number, for who asks.
    file: String,
}
fn lines(s: &Store, l: &Look) -> Vec<Line> {
    let newer = s.newer(l);
    let line = |name, now: Option<&str>, new: Option<&str>, file: String| {
        let (a, b) = (now.unwrap_or_default(), new.unwrap_or_default());
        // the difference may be in the last number
        let cut = |v: &str| if short(a) == short(b) { v.to_string() } else { short(v) };
        Line { name, now: if a.is_empty() { "--".into() } else { cut(a) }, new: new.map(cut), file }
    };
    let mut v: Vec<Line> = Kind::ALL.iter().filter_map(|k| {
        let p = l.part(*k)?;
        let new = s.known.nvidia(&name_of(&p.file)).filter(|_| newer.contains(&Step::Dlss) && s.known.behind(p));
        Some(line(k.name(), p.version.as_deref(), new, format!("{}\n{}", p.file.display(), p.version.as_deref().unwrap_or_default())))
    }).collect();
    if let Some(i) = &l.opti {
        v.push(line("OptiScaler", i.source_version.as_deref(), s.opti().filter(|_| newer.contains(&Step::Opti)), l.target.join(&i.loader).display().to_string()));
    }
    v
}
/// What the advice calls an upscaler.
fn brand(upscaler: &str) -> &'static str {
    match upscaler {
        "dlss" => "DLSS",
        "fsr4" => "FSR 4",
        "fsr31" => "FSR 3.1",
        "fsr22" => "FSR 2.2",
        "xess" => "XeSS",
        _ => "OptiScaler",
    }
}
/// One sentence about a game that has nothing to update.
fn advice(t: &I18n, s: &Store, l: &Look, state: State) -> String {
    match state {
        State::Unread | State::Update => String::new(),
        State::Open if !s.steps(l).is_empty() => t.tx("Há versão mais nova. Feche o jogo para atualizar.", "There is a newer version. Close the game to update.").into(),
        State::AntiCheat => t.tx("Fica como está: trocar arquivos dele pode banir a sua conta.", "It stays as it is: replacing its files can get your account banned.").into(),
        State::Broken => t.tx("O OptiScaler ficou pela metade. Consertar devolve os arquivos do jogo.", "OptiScaler is only half there. Fixing gives the game its own files back.").into(),
        State::Fine if !s.newer(l).is_empty() => t.tx("Há versão mais nova, e você preferiu deixar como está.", "There is a newer version, and you chose to leave it.").into(),
        _ => {
            let [pt, en] = upscale::offer(s.gpu(), l).1;
            t.tx(pt, en).into()
        }
    }
}
/// The card's short name: "NVIDIA GeForce RTX 5060" is an RTX 5060.
fn card_name(s: &Store) -> String {
    let n = ["NVIDIA", "GeForce", "AMD", "Radeon", "Intel(R)", "Arc(TM)", "Graphics"].iter().fold(s.card.clone(), |n, w| n.replace(w, ""));
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() { s.card.clone() } else { n }
}
fn ago(t: &I18n, at: i64) -> String {
    let (m, n) = ((fsx::now_ms() - at).max(0) / 60_000, |s: &str, n: i64| s.replace("{n}", &n.to_string()));
    match m {
        _ if at == 0 => t.tx("ainda não", "not yet").into(),
        0 => t.tx("agora", "just now").into(),
        1..60 => n(t.tx("há {n} min", "{n} min ago"), m),
        60..1440 => n(t.tx("há {n} h", "{n} h ago"), m / 60),
        1440..2880 => t.tx("ontem", "yesterday").into(),
        _ => n(t.tx("há {n} dias", "{n} days ago"), m / 1440),
    }
}
fn games_word(t: &I18n, n: usize) -> String {
    if n == 1 { t.tx("1 jogo", "1 game").into() } else { t.tx("{n} jogos", "{n} games").replace("{n}", &n.to_string()) }
}
/// For the list of what DarkHub did lately, where tests have no place.
fn log(title: &str, detail: &str) {
    if !cfg!(test) {
        activity::add("optiscaler", title, detail);
    }
}
fn told(pt: impl Into<String>, en: impl Into<String>) -> Told {
    Ok((true, [pt.into(), en.into()]))
}
fn rank(s: &Store, l: &Look) -> (u8, String) {
    let n = match s.state(l, false) {
        State::Update => 0,
        State::Broken => 1,
        State::AntiCheat => 2,
        _ => 3,
    };
    (n, l.name.to_lowercase())
}

// ------------------------------------------------------------- shared fields
/// The labels of a form are one column.
fn label(ui: &mut Ui, text: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.set_min_width(158.0);
        ui.label(text)
    }).inner
}
pub fn pick(ui: &mut Ui, name: &str, v: &mut String, items: &[(&str, &str)]) {
    ui.horizontal(|ui| {
        let l = label(ui, name);
        let now = items.iter().find(|i| i.0 == v.as_str()).map_or(v.as_str(), |i| i.1).to_string();
        ui::combo(name).width(300.0).selected_text(now).show_ui(ui, |ui| {
            for (id, name) in items {
                ui::choice(ui, v, id.to_string(), *name);
            }
        }).response.labelled_by(l.id);
    });
}
fn upscalers(ui: &mut Ui, t: &I18n, c: &mut Choice) {
    pick(ui, "Upscaler", &mut c.upscaler, &[("auto", t.t("library.optiscaler.opt.auto")), ("dlss", "NVIDIA DLSS"), ("fsr4", "AMD FSR 4"), ("fsr31", "AMD FSR 3.1"), ("fsr22", "AMD FSR 2.2"), ("xess", "Intel XeSS")]);
}
/// `a`: the game, to say what "auto" is in it.
fn advanced(ui: &mut Ui, t: &I18n, c: &mut Choice, a: Option<&Analysis>) {
    let auto = t.t("library.optiscaler.opt.auto");
    pick(ui, t.tx("O que o jogo oferece", "What the game offers"), &mut c.input, &[("auto", auto), ("dlss", "DLSS"), ("fsr", "FSR"), ("xess", "XeSS")]);
    if let Some(a) = a.filter(|a| c.input == "auto" && a.input != "auto") {
        ui::help(ui, &format!("{} {}", t.tx("Achado neste jogo:", "Found in this game:"), if a.input == "xess" { "XeSS".into() } else { a.input.to_uppercase() }));
    }
    let mut l = vec![("auto", auto)];
    l.extend(LOADERS.iter().map(|l| (*l, *l)));
    pick(ui, t.t("library.optiscaler.loader"), &mut c.loader, &l);
    let here = a.filter(|_| c.loader == "auto").map(|a| format!("{} {}", t.tx("O que serve neste jogo:", "What works in this game:"), a.loader));
    ui::help(ui, here.as_deref().unwrap_or(match c.loader.split('.').next().unwrap_or_default() {
        "auto" => t.tx("O DarkHub escolhe o nome que serve neste jogo.", "DarkHub picks the name that works in this game."),
        "dxgi" => t.tx("O de quase todo jogo de DirectX 11 e 12.", "The one for most DirectX 11 and 12 games."),
        "winmm" => t.tx("Bom em jogos de Vulkan e do Game Pass.", "Good in Vulkan and Game Pass games."),
        "version" => t.tx("Costuma servir quando o dxgi não funciona.", "It often works when dxgi does not."),
        "d3d12" => t.tx("Só em jogos de DirectX 12.", "Only in DirectX 12 games."),
        _ => t.tx("Tente este se os outros não funcionarem.", "Try this one if the others do not work."),
    }));
    ui::check(ui, &mut c.agility, t.t("optiscaler.ui.agilityInject"));
    ui::help(ui, t.tx("Quando o jogo já traz o dele, o DarkHub não mexe: trocar daria o erro 0xc0000142.", "When the game already brings its own, DarkHub leaves it: replacing it would give the error 0xc0000142."));
}

// ------------------------------------------------------------------ painting
/// A word in a coloured pill, as on the tiles. Gives where it ends.
fn pill(ui: &Ui, at: egui::Pos2, text: &str, color: Color32) -> f32 {
    let g = ui::text_in(ui, text, theme::medium(10.5), color, 160.0, 1);
    let r = Rect::from_min_size(at, g.size() + vec2(12.0, 6.0));
    ui.painter().rect_filled(r, 6.0, color.gamma_multiply(0.13));
    ui.painter().galley(r.min + vec2(6.0, 3.0), g, color);
    r.right()
}
/// "310.2.1 -> 310.9.16", with the new one in colour.
fn versions(ui: &Ui, at: egui::Pos2, l: &Line, size: f32) {
    let g = ui::text_in(ui, &l.now, theme::mono(size), if l.new.is_some() { P.soft } else { P.text }, 140.0, 1);
    let (w, h) = (g.size().x, g.size().y);
    ui.painter().galley(at, g, P.text);
    if let Some(new) = &l.new {
        ui::icon_at(ui, "ArrowRight", pos2(at.x + w + 13.0, at.y + h / 2.0), 12.0, P.muted);
        let g = ui::text_in(ui, new, theme::mono(size), P.violet, 140.0, 1);
        ui.painter().galley(pos2(at.x + w + 26.0, at.y), g, P.violet);
    }
}
fn inside(ui: &mut Ui, id: &str, r: Rect, layout: Layout) -> Ui {
    ui.new_child(UiBuilder::new().id_salt(id).max_rect(r).layout(layout))
}
fn progress(t: &I18n, s: &Store, d: &Doing) -> (String, f32) {
    let mb = |n: u64| (n as f64 / 1e6).round().to_string();
    let part = d.games.values().filter(|g| g.is_some()).count() as f32 / d.games.len().max(1) as f32;
    match (&d.get, d.now.as_ref().and_then(|k| s.find(k))) {
        (Some((name, n, all)), _) if *all > 0 => (format!("{} {name}: {} {} {} MB", t.tx("Baixando", "Downloading"), mb(*n), t.tx("de", "of"), mb(*all)), *n as f32 / *all as f32),
        (Some((name, n, _)), _) => (format!("{} {name}: {} MB", t.tx("Baixando", "Downloading"), mb(*n)), 0.0),
        (None, Some(l)) => (format!("{} {}", t.tx("Trocando os arquivos de", "Replacing the files of"), l.name), part),
        _ => (t.tx("Preparando", "Getting ready").into(), 0.0),
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        upscale::watch(ctx.clone());
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.kept = false;
        self.watch = Watch::default();
        // the next visit starts with what there is to do, and without the news of this one
        self.order.clear();
        self.said = None;
    }
    /// "game:" and a program, a folder or a name; "autopilot".
    fn open_tab(&mut self, tab: &str) {
        self.sheet = (tab == "autopilot").then(Sheet::default);
        self.wanted = tab.strip_prefix("game:").map(|g| (g.into(), false));
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let n = upscale::now()?.waiting.len();
        (n > 0).then(|| (t.tx("{n} para atualizar", "{n} to update").replace("{n}", &n.to_string()), P.violet))
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.arrived(ui, t);
        let Some(s) = upscale::now() else {
            if !self.load.running() {
                self.load.start(ui.ctx(), || drop(upscale::load()));
            }
            ui::head(ui, t, |_| {});
            ui::grid(ui, 420.0, 2, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 285.0)));
            return;
        };
        self.look_after(ui.ctx(), &s);
        self.find_wanted(ui.ctx(), t, &s);
        let mut act = None;
        match self.sheet.take() {
            Some(mut x) if x.key.is_empty() => {
                if self.autopilot(ui, t, &s, &mut x) {
                    self.sheet = Some(x);
                }
            }
            Some(mut x) => match s.find(&x.key) {
                Some(l) => {
                    if self.game(ui, t, &s, l, &mut x, &mut act) {
                        self.sheet = Some(x);
                    } else {
                        self.back = Some(x.key);
                    }
                }
                None => self.list(ui, t, &s, &mut act), // it was uninstalled
            },
            None => self.list(ui, t, &s, &mut act),
        }
        if let Some((key, what)) = act {
            self.wish(ui.ctx(), &s, key, what);
        }
        self.question(ui, t, &s);
        self.dock(ui, t, &s);
    }
}

impl Page {
    fn idle(&self) -> bool {
        self.doing.is_none()
    }
    fn reading(&self) -> bool {
        self.scan.running() || self.added.running() || upscale::reading()
    }

    // ----------------------------------------------------------------- jobs
    fn arrived(&mut self, ui: &Ui, t: &I18n) {
        let crash = || settle::<()>(Err(())).unwrap_err().text(t);
        self.load.poll();
        if self.quick.poll().is_some() {
            self.launch = None;
        }
        if let Some(o) = self.watch.poll() {
            self.opened = o;
        }
        if let Some(r) = self.scan.poll() {
            if std::mem::take(&mut self.sort) {
                self.order.clear();
            }
            match r {
                Ok(None) => {}
                Ok(Some(e)) => {
                    let before = upscale::now().is_some_and(|s| s.known.dlss.at.max(s.known.opti.at) > 0);
                    self.said = Some((P.warn, format!("{}{}", e.text(t), if before { t.tx(" Valem as versões da última vez.", " The versions of the last time still count.") } else { "" })));
                }
                Err(()) => self.said = Some((P.bad, crash())),
            }
        }
        for m in self.job.poll() {
            let d = self.doing.get_or_insert_default();
            match m {
                Msg::On(Event::Get(name, n, all)) => d.get = Some((name, n, all)),
                Msg::On(Event::Game(k)) => (d.now, d.get) = (Some(k), None),
                Msg::On(Event::Did(k, r, changed)) => {
                    d.games.insert(k.clone(), Some(if r.is_ok() { End::Well } else if changed { End::Part } else { End::Same }));
                    if let Err(e) = r {
                        self.fails.insert(k, e);
                    }
                }
                Msg::Got => d.get = None,
                Msg::Batch(r) => {
                    self.said = Some(summary(t, &r, upscale::now().is_none_or(|s| s.waiting.is_empty())));
                    if r.done > 0 {
                        log(t.tx("Upscalers atualizados", "Upscalers updated"), &games_word(t, r.done));
                    }
                    self.ended();
                }
                Msg::One(key, r) => {
                    match r {
                        Ok((ok, text)) => {
                            let text = &text[usize::from(t.lang == dh_core::i18n::Lang::En)];
                            if !text.is_empty() {
                                self.said = Some((if ok { P.ok } else { P.warn }, text.clone()));
                                let name = upscale::now().and_then(|s| s.find(&key).map(|l| l.name.clone()));
                                log(text, name.as_deref().unwrap_or_default());
                            }
                        }
                        Err(_) if self.stop.load(Relaxed) => self.said = Some((P.soft, t.tx("Parado. Nada mudou.", "Stopped. Nothing changed.").into())),
                        Err(e) => {
                            self.said = Some((P.bad, e.text(t)));
                            self.fails.insert(key, e);
                        }
                    }
                    self.ended();
                }
            }
        }
        if self.doing.is_some() && !self.job.running() {
            self.said = Some((P.bad, crash()));
            self.ended();
        }
        let ctx = ui.ctx();
        if let Some(f) = self.program.poll() {
            self.add(ctx, f, false);
        }
        if let Some(d) = self.folder.poll() {
            self.add(ctx, d, true);
        }
        if let Some(r) = self.added.poll() {
            match settle(r) {
                Ok(what) => self.wanted = Some((what, false)).filter(|w| !w.0.is_empty()),
                Err(e) => self.said = Some((P.warn, e.text(t))),
            }
        }
        // while something runs, the choice waits
        if self.idle() && let Some((key, d)) = self.place.poll() {
            self.one(ctx, key.clone(), move |_| {
                // of a game that has no program yet the choice is the program, not a folder
                let (exe, chosen) = if d.is_file() { (Some(d), None) } else { (None, Some(d)) };
                upscale::point(&key, exe, chosen);
                told("", "")
            });
        }
    }
    fn ended(&mut self) {
        self.doing = None;
        self.watch.again();
    }
    /// The list is read again when the page opens after a while, and asks for versions once a day.
    fn look_after(&mut self, ctx: &egui::Context, s: &Arc<Store>) {
        // a game without an answer: DarkHub was closed in the middle of a reading
        let old = !(0..5 * 60_000).contains(&(fsx::now_ms() - s.at)) || s.games.iter().any(|l| l.at == 0);
        if !std::mem::replace(&mut self.kept, true) && old {
            self.sort = s.at == 0;
            self.refresh(ctx, false);
        }
        self.watch.keep(ctx, || upscale::now().map(|s| upscale::open(&s.games)).unwrap_or_default());
    }
    /// `ask`: also for the newest versions, whenever the last answer was.
    fn refresh(&mut self, ctx: &egui::Context, ask: bool) {
        if self.scan.running() || !self.idle() {
            return;
        }
        self.fails.clear(); // of files that are looked at again
        let c = ctx.clone();
        self.scan.start(ctx, move || {
            dh_core::work::quiet();
            let told = || c.request_repaint_of(egui::ViewportId::ROOT);
            upscale::scan(&told);
            if ask || upscale::load().known.due(fsx::now_ms()) { upscale::check_now().filter(|_| ask) } else { None }
        });
    }
    fn find_wanted(&mut self, ctx: &egui::Context, t: &I18n, s: &Store) {
        let busy = self.reading() || self.doing.is_some();
        let Some((w, looked)) = &mut self.wanted else { return };
        if let Some(l) = s.named(w) {
            self.open_sheet(l.key());
            self.wanted = None;
        } else if busy {
            // it may still come
        } else if !std::mem::replace(looked, true) {
            self.refresh(ctx, false);
        } else {
            self.said = Some((P.warn, t.tx("Este jogo não está na lista. Use \"Adicionar jogo\".", "This game is not on the list. Use \"Add game\".").into()));
            self.wanted = None;
        }
    }
    fn open_sheet(&mut self, key: String) {
        self.sheet = Some(Sheet { key, ..Default::default() });
    }
    fn add(&mut self, ctx: &egui::Context, f: PathBuf, folder: bool) {
        self.said = None;
        self.added.start(ctx, move || {
            let what = f.display().to_string();
            if upscale::load().named(&what).is_some() {
                return Ok(what); // it is there: open it
            }
            if folder {
                if f.parent().is_none() || upscale::parts(&f).is_empty() {
                    return Err(fail("Nenhum arquivo de DLSS, FSR ou XeSS nesta pasta.", "No DLSS, FSR or XeSS file in this folder."));
                }
                let mut l: Vec<PathBuf> = settings::load("dlss-folders");
                l.push(f);
                settings::save("dlss-folders", &l)?;
            } else {
                let name = f.file_stem().unwrap_or_default().to_string_lossy().replace("-Win64-Shipping", "");
                library::change(|l| {
                    l.add_new(vec![Game::from_exe(&name, &f)]);
                    Ok(())
                })?;
            }
            Ok(what) // not on the list yet: it is read again for this one
        });
    }
    fn begin(&mut self, games: impl IntoIterator<Item = String>) {
        self.stop = Arc::default();
        self.said = None;
        self.doing = Some(Doing { games: games.into_iter().map(|g| (g, None)).collect(), ..Default::default() });
    }
    /// `work` gets the way to bring files, and everything it says goes to the page.
    fn job(&mut self, ctx: &egui::Context, work: impl FnOnce(Get, &AtomicBool, &dyn Fn(Event)) -> Msg + Send + 'static) {
        let stop = self.stop.clone();
        self.job.start(ctx, move |out| {
            let say = |e: Event| _ = out.send(Msg::On(e));
            let last = Cell::new(None::<Instant>);
            let get = |w: &Want| {
                let f = upscale::supply(w, &stop, &|n, all| {
                    if n == all || last.get().is_none_or(|l| l.elapsed() > Duration::from_millis(60)) {
                        last.set(Some(Instant::now()));
                        say(Event::Get(w.name(), n, all));
                    }
                });
                out.send(Msg::Got);
                f
            };
            let end = work(&get, &stop, &say);
            out.send(end);
        });
    }
    fn batch(&mut self, ctx: &egui::Context, list: Vec<(String, Vec<Step>)>, force: bool) {
        self.fails.retain(|k, _| !list.iter().any(|l| l.0 == *k));
        self.begin(list.iter().map(|l| l.0.clone()));
        self.job(ctx, move |get, stop, say| {
            list.iter().for_each(|(k, steps)| upscale::hold(k, steps, false)); // asked for: it is not left as it is any more
            Msg::Batch(upscale::run(&list, force, stop, get, say))
        });
    }
    fn one(&mut self, ctx: &egui::Context, key: String, work: impl FnOnce(Get) -> Told + Send + 'static) {
        self.fails.remove(&key);
        self.begin([key.clone()]);
        self.job(ctx, move |get, _, say| {
            say(Event::Game(key.clone()));
            let r = work(get);
            Msg::One(key, r)
        });
    }

    // -------------------------------------------------------------- actions
    fn wish(&mut self, ctx: &egui::Context, s: &Store, key: String, what: Do) {
        let Some(l) = s.find(&key) else { return };
        if what == Do::Sheet {
            self.open_sheet(key);
        } else if what.changes() && l.anticheat.is_some() || matches!(what, Do::Delete(_)) || matches!(&what, Do::Out(c) if c.is_some() || !l.broken) {
            self.ask = Some((key, what));
        } else {
            self.act(ctx, s, key, what);
        }
    }
    /// Does it. What the person was asked about was answered with a yes.
    fn act(&mut self, ctx: &egui::Context, s: &Store, key: String, what: Do) {
        let Some(l) = s.find(&key).cloned() else { return };
        let force = l.anticheat.is_some();
        let k = key.clone();
        match what {
            Do::Sheet => {}
            Do::Leave(steps) => self.quick.start(ctx, move || upscale::hold(&k, &steps, true)),
            Do::Update => {
                let steps = s.todo(&l);
                self.batch(ctx, vec![(key, steps)], force);
            }
            Do::Dlss => self.one(ctx, key, move |_| {
                let r = dlss::restore(&l.dir);
                if r.is_ok() {
                    upscale::hold(&k, &[Step::Dlss], true);
                }
                upscale::again(&k);
                let (back, newer) = r?;
                if newer > 0 {
                    return told(format!("{}: uma atualização do jogo já trouxe arquivos próprios, que ficaram.{}", l.name, if back > 0 { " Os outros voltaram ao original." } else { "" }), format!("{}: an update of the game already brought its own files, which stayed.{}", l.name, if back > 0 { " The others are back to the original." } else { "" }));
                }
                told(format!("{} voltou ao DLSS original.", l.name), format!("{} is back to its original DLSS.", l.name))
            }),
            Do::Install(c, version) => self.one(ctx, key, move |get| {
                upscale::install(&k, &c, version.as_deref(), force, get)?;
                // the newest one would only come back with the next click on "update all"
                upscale::hold(&k, &[Step::Opti], version.is_some());
                let was = l.opti.as_ref().filter(|_| !l.by_hand).map(|i| i.source_version.as_deref());
                match (was, version.as_deref()) {
                    (None, _) => told(format!("OptiScaler instalado em {}. Abra o jogo e ligue {} nos gráficos.", l.name, input_names(&l)), format!("OptiScaler installed in {}. Open the game and turn on {} in its graphics options.", l.name, input_names(&l))),
                    (Some(now), Some(v)) if now != Some(v) => told(format!("{} voltou ao OptiScaler {}.", l.name, short(v)), format!("{} is back to OptiScaler {}.", l.name, short(v))),
                    _ => told(format!("Escolhas aplicadas em {}.", l.name), format!("Choices applied in {}.", l.name)),
                }
            }),
            Do::Out(copy) => self.one(ctx, key, move |_| {
                let lost = upscale::take_out(&k, copy.as_deref())?.join(", ");
                if l.by_hand && copy.is_none() {
                    return told(format!("O OptiScaler saiu de {}. {}", l.name, BY_HAND[0]), format!("OptiScaler is out of {}. {}", l.name, BY_HAND[1]));
                }
                if lost.is_empty() {
                    return told(format!("{} voltou aos arquivos originais.", l.name), format!("{} is back to its original files.", l.name));
                }
                Ok((false, [format!("O OptiScaler saiu, mas a cópia destes arquivos do jogo não existe mais. Use \"Verificar arquivos\" na loja do jogo para recuperá-los: {lost}"), format!("OptiScaler is out, but the copy of these game files no longer exists. Use \"Verify files\" in the game's store to get them back: {lost}")]))
            }),
            Do::Delete(copies) => self.one(ctx, key, move |_| {
                let r = copies.iter().try_for_each(|id| optiscaler::delete_backup(&l.target, id));
                upscale::again(&k);
                r?;
                if copies.len() == 1 { told("Cópia apagada.", "Copy deleted.") } else { told("Cópias apagadas.", "Copies deleted.") }
            }),
            Do::Old(dir) => self.one(ctx, key, move |_| {
                let r = dlss::old_remove(&dir);
                upscale::again(&k);
                let gone = r?.join(", ");
                if gone.is_empty() {
                    return told("A instalação antiga do DLSS 5 saiu.", "The old DLSS 5 install is out.");
                }
                Ok((false, [format!("Removido, mas a cópia destes arquivos do jogo não existe mais. Use \"Verificar arquivos\" na loja do jogo: {gone}"), format!("Removed, but the copy of these game files no longer exists. Use \"Verify files\" in the game's store: {gone}")]))
            }),
        }
    }
    fn question(&mut self, ui: &Ui, t: &I18n, s: &Store) {
        let Some((key, what)) = self.ask.clone() else { return };
        let (name, guard, by_hand) = s.find(&key).map(|l| (l.name.clone(), l.anticheat.clone().unwrap_or_default(), l.by_hand)).unwrap_or_default();
        let yes = match &what {
            Do::Delete(copies) => ui::confirm(ui.ctx(), t, "upscale-delete", if copies.len() == 1 { t.tx("Apagar esta cópia?", "Delete this copy?") } else { t.tx("Apagar estas cópias?", "Delete these copies?") }, t.tx("Os arquivos saem do disco e não voltam. O jogo não muda.", "The files leave the disk for good. The game does not change."), t.tx("Apagar", "Delete")),
            Do::Out(Some(_)) => plain_question(ui, t, "upscale-copy", &t.tx("Usar esta cópia em {n}?", "Use this copy in {n}?").replace("{n}", &name), t.tx("Os arquivos dela voltam para a pasta do jogo. Se o OptiScaler estiver instalado, ele sai, e o que você ajustou com a tecla Insert se perde.", "Its files go back to the folder of the game. If OptiScaler is installed, it is taken out, and what you set with the Insert key is lost."), t.tx("Usar esta cópia", "Use this copy")),
            Do::Out(None) => {
                let text = if by_hand { t.tx(BY_HAND[0], BY_HAND[1]) } else { t.tx("O jogo volta aos arquivos dele. Os ajustes que você fez com a tecla Insert se perdem.", "The game goes back to its own files. What you set with the Insert key is lost.") };
                plain_question(ui, t, "upscale-out", &t.tx("Tirar o OptiScaler de {n}?", "Take OptiScaler out of {n}?").replace("{n}", &name), text, t.tx("Tirar", "Take out"))
            }
            _ => plain_question(ui, t, "upscale-force", &t.tx("Trocar arquivos de {n}?", "Replace files of {n}?").replace("{n}", &name), &t.tx("Este jogo tem anti-cheat ({a}). Trocar arquivos dele pode banir a sua conta: use só offline.", "This game has an anti-cheat ({a}). Replacing its files can get your account banned: use it offline only.").replace("{a}", &guard), t.tx("Trocar mesmo assim", "Replace anyway")),
        };
        if let Some(yes) = yes {
            self.ask = None;
            if yes {
                self.act(ui.ctx(), s, key, what);
            }
        }
    }
    fn dock(&mut self, ui: &mut Ui, t: &I18n, s: &Store) {
        if let Some(d) = &self.doing {
            let (text, part) = progress(t, s, d);
            let (stop, stopping, many) = (&self.stop, self.stop.load(Relaxed), d.games.len() > 1);
            ui::dock(ui, "upscale", |ui| {
                ui::spinner(ui);
                ui.add_space(4.0);
                ui::at_right(ui, |ui| {
                    // the files of one game go in as a whole: there is nothing to stop or to count once they came
                    let counts = many || d.get.is_some();
                    if counts {
                        let r = ui::act(ui, "StopFill", if stopping { t.tx("Parando", "Stopping") } else { t.tx("Parar", "Stop") }, !stopping);
                        let r = if many { r.on_hover_text(t.tx("O jogo em que está termina; os outros ficam como estão.", "The game it is at is finished; the others stay as they are.")) } else { r };
                        if r.clicked() {
                            stop.store(true, Relaxed);
                        }
                        ui.add_space(8.0);
                    }
                    ui.vertical(|ui| {
                        ui.add_space(if counts { 5.0 } else { 11.0 });
                        ui.label(RichText::new(text).color(P.text));
                        if counts {
                            ui::bar(ui, part, P.violet, ui.available_width());
                        }
                    });
                });
            });
        } else if let Some((color, text)) = self.said.clone() {
            ui::dock(ui, "upscale", |ui| {
                ui::icon(ui, if color == P.ok { "CheckCircle2" } else { "AlertTriangle" }, 17.0, color);
                ui.add_space(4.0);
                ui::at_right(ui, |ui| {
                    if ui::icon_button(ui, "X", t.tx("Fechar aviso", "Close message")).clicked() {
                        self.said = None;
                    }
                    let r = ui.available_rect_before_wrap();
                    let g = ui::text_in(ui, &text, FontId::proportional(13.0), P.text, r.width() - 12.0, 2);
                    let resp = ui.interact(r, ui.scope_id().with("said"), Sense::hover());
                    resp.widget_info(|| WidgetInfo::labeled(Role::Status, true, &text));
                    ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, P.text);
                    resp.on_hover_text(&text);
                });
            });
        }
    }

    // ----------------------------------------------------------------- list
    fn list(&mut self, ui: &mut Ui, t: &I18n, s: &Arc<Store>, act: &mut Option<(String, Do)>) {
        if self.order.is_empty() {
            let mut l: Vec<&Look> = s.games.iter().collect();
            if s.at > 0 {
                l.sort_by_cached_key(|l| rank(s, l));
            }
            self.order = l.iter().map(|l| l.key()).collect();
        }
        let by: BTreeMap<String, &Look> = s.games.iter().map(|l| (l.key(), l)).collect();
        self.order.extend(by.keys().filter(|k| !self.order.contains(k)).cloned().collect::<Vec<_>>());
        let all: Vec<(String, &Look)> = self.order.iter().filter_map(|k| Some((k.clone(), *by.get(k)?))).collect();
        let (with, without): (Vec<_>, Vec<_>) = all.into_iter().partition(|l| l.1.at == 0 || l.1.any());
        self.header(ui, t, s, &with);
        if s.games.is_empty() {
            if self.reading() || s.at == 0 {
                ui::grid(ui, 420.0, 2, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 285.0)));
            } else {
                let mut add = 0;
                ui::empty(ui, "Gamepad2", t.tx("Nenhum jogo encontrado", "No games found"), t.tx("O DarkHub procura na Steam, Epic, GOG, Xbox, Riot e na sua Biblioteca. Um jogo de outro lugar entra por aqui.", "DarkHub looks in Steam, Epic, GOG, Xbox, Riot and your Library. A game from elsewhere goes in here."), |ui| {
                    if ui::go(ui, "Gamepad2", t.tx("Escolher o programa do jogo", "Choose the game's program"), true).clicked() {
                        add = 1;
                    }
                    if ui::act(ui, "Folder", t.tx("Escolher a pasta", "Choose the folder"), true).clicked() {
                        add = 2;
                    }
                });
                self.choose(ui.ctx(), add);
            }
            return;
        }
        let q = self.query.trim().to_lowercase();
        let named = |l: &Look| q.is_empty() || l.name.to_lowercase().contains(&q);
        let bare: Vec<_> = without.iter().filter(|l| self.only == 0 && named(l.1)).collect();
        let shown: Vec<_> = with.iter().filter(|(k, l)| named(l) && match self.only {
            1 => s.waiting.contains(k),
            2 => l.opti.is_some(),
            _ => true,
        }).collect();
        if with.len() > MANY {
            ui.horizontal(|ui| {
                ui::search(ui, &mut self.query, t.tx("Procurar jogo", "Find a game"), 260.0);
                ui.add_space(6.0);
                let n = s.waiting.len();
                for (v, name) in [(0, t.tx("Todos", "All").to_string()), (1, format!("{} ({n})", t.tx("Para atualizar", "To update"))), (2, t.tx("Com OptiScaler", "With OptiScaler").to_string())] {
                    ui::choice(ui, &mut self.only, v, name);
                }
            });
            ui.add_space(4.0);
        } else {
            (self.only, self.query) = (0, String::new());
        }
        if shown.is_empty() && bare.is_empty() {
            let (icon, text) = match self.only {
                1 if q.is_empty() => ("CheckCircle2", t.tx("Nada a atualizar", "Nothing to update")),
                2 if q.is_empty() => ("Package", t.tx("Nenhum jogo com OptiScaler", "No game with OptiScaler")),
                _ => ("Search", t.tx("Nenhum jogo assim", "No such game")),
            };
            ui::empty(ui, icon, text, "", |_| {});
        }
        let big = with.len() <= FEW;
        ui::grid(ui, if big { 420.0 } else { 310.0 }, shown.len(), |ui, n| self.card(ui, t, s, &shown[n].0, shown[n].1, big, act));
        self.back = None;
        if !bare.is_empty() {
            ui.add_space(6.0);
            let fold = ui::fold(RichText::new(format!("{} ({})", t.tx("Sem upscaler", "Without an upscaler"), bare.len())).color(P.soft)).id_salt("upscale-none");
            fold.default_open(with.is_empty()).open((!q.is_empty()).then_some(true)).show(ui, |ui| {
                ui::help(ui, t.tx("Nenhum arquivo de DLSS, FSR ou XeSS foi achado nestes jogos.", "No DLSS, FSR or XeSS file was found in these games."));
                ui::grid(ui, 290.0, bare.len(), |ui, n| {
                    let (k, l) = bare[n];
                    let r = ui::row(ui, k, &l.name, false, 52.0, |ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(28.0, 42.0), Sense::hover());
                        covers::paint(ui, r, &l.game(), 5.0);
                        ui.add_space(4.0);
                        ui::lines(ui, &l.name, &l.store);
                    });
                    if r.clicked() {
                        *act = Some((k.clone(), Do::Sheet));
                    }
                });
            });
        }
        ui.add_space(12.0);
        self.newest(ui, t, s, &with);
    }

    fn header(&mut self, ui: &mut Ui, t: &I18n, s: &Store, with: &[(String, &Look)]) {
        let (reading, idle, wait) = (self.reading(), self.idle(), self.wait(t));
        let (mut all, mut again, mut add) = (false, false, 0);
        let versions = s.known.dlss.at.min(s.known.opti.at);
        // a game that is open stays out, and that is said before the click
        let (busy, todo): (Vec<_>, Vec<_>) = with.iter().filter(|l| s.waiting.contains(&l.0)).partition(|l| self.opened.contains(&l.0));
        let lead = match &busy[..] {
            [] if !todo.is_empty() || with.is_empty() => String::new(),
            [] => t.tx("Tudo em dia. ", "Everything is up to date. ").into(),
            [l] => t.tx("{n} está aberto: feche-o para atualizar.", "{n} is open: close it to update.").replace("{n}", &l.1.name),
            l => t.tx("{n} jogos estão abertos: feche-os para atualizar.", "{n} games are open: close them to update.").replace("{n}", &l.len().to_string()),
        };
        let sub = match () {
            () if reading => t.tx("Lendo os jogos e procurando versões novas", "Reading the games and looking for new versions").to_string(),
            () if s.at == 0 || s.games.is_empty() => nav::about(t, "optiscaler").into(),
            () if versions == 0 => t.tx("Sem resposta da internet sobre as versões mais novas", "No answer from the internet about the newest versions").into(),
            () if !busy.is_empty() => lead,
            () => format!("{lead}{} {}. {}", t.tx("Conferido", "Checked"), ago(t, versions), t.tx("O DarkHub confere sozinho todo dia.", "DarkHub checks by itself every day.")),
        };
        ui::page(ui, nav::name(t, "optiscaler"), &sub, |ui| {
            if !todo.is_empty() {
                const LINES: usize = 12;
                let mut tip: Vec<String> = todo.iter().take(LINES).map(|l| l.1.name.clone()).collect();
                if todo.len() > LINES {
                    tip.push(t.tx("e mais {n}", "and {n} more").replace("{n}", &(todo.len() - LINES).to_string()));
                }
                let guarded: Vec<&str> = with.iter().filter(|l| s.state(l.1, false) == State::AntiCheat && !s.steps(l.1).is_empty()).map(|l| l.1.name.as_str()).collect();
                if !guarded.is_empty() {
                    tip.push(format!("\n{} {}", t.tx("Ficam de fora, por causa do anti-cheat:", "Left out, because of their anti-cheat:"), guarded.join(", ")));
                }
                all = ui::go(ui, "Download", &format!("{} {}", t.tx("Atualizar", "Update"), games_word(t, todo.len())), idle).on_hover_text(tip.join("\n")).on_disabled_hover_text(wait).clicked();
            }
            again = ui::again(ui, t, reading || !idle);
            // the empty page has these two as its own buttons
            if reading || !s.games.is_empty() {
                let r = ui::act(ui, "Plus", t.tx("Adicionar jogo", "Add a game"), idle).on_disabled_hover_text(wait);
                egui::Popup::menu(&r).show(|ui| {
                    if ui::act(ui, "Gamepad2", t.tx("Programa do jogo (.exe)", "Program of the game (.exe)"), true).clicked() {
                        add = 1;
                    }
                    if ui::act(ui, "Folder", t.tx("Pasta do jogo", "Folder of the game"), true).clicked() {
                        add = 2;
                    }
                });
            }
        });
        if again {
            (self.said, self.sort) = (None, true);
            self.refresh(ui.ctx(), true);
        }
        if all {
            self.batch(ui.ctx(), todo.iter().map(|l| (l.0.clone(), s.steps(l.1))).collect(), false);
        }
        self.choose(ui.ctx(), add);
    }
    fn choose(&mut self, ctx: &egui::Context, what: u8) {
        match what {
            1 => self.program.open(ctx, |d| d.add_filter("exe", &["exe"]).pick_file()),
            2 => self.folder.open(ctx, |d| d.pick_folder()),
            _ => {}
        }
    }

    fn card(&self, ui: &mut Ui, t: &I18n, s: &Store, key: &str, l: &Look, big: bool, act: &mut Option<(String, Do)>) {
        let (tall, cover) = if big { (285.0, vec2(174.0, 261.0)) } else { (156.0, vec2(88.0, 132.0)) };
        let state = s.state(l, self.opened.contains(key));
        let (mark, color) = word(t, s, l, state);
        let all = lines(s, l);
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
            let enabled = ui.is_enabled();
            resp.widget_info(|| {
                let v: Vec<String> = all.iter().map(|x| x.new.as_ref().map_or(format!("{} {}", x.name, x.now), |new| format!("{} {} {} {new}", x.name, x.now, t.tx("para", "to")))).collect();
                WidgetInfo::labeled(Role::Button, enabled, format!("{}. {mark}. {}", l.name, v.join(", ")))
            });
            if self.back.as_deref() == Some(key) {
                resp.scroll_to_me(Some(Align::Center));
            }
            if resp.clicked() {
                *act = Some((key.into(), Do::Sheet));
            }
            if !ui.is_rect_visible(r) {
                return;
            }
            ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, false);
            let c = Rect::from_min_size(r.min + vec2(12.0, 12.0), cover);
            covers::paint(ui, c, &l.game(), if big { 10.0 } else { 7.0 });
            let (x, w) = (c.right() + 18.0, r.right() - 16.0 - c.right() - 18.0);
            let name = ui::text_in(ui, &l.name, if big { theme::display(18.0) } else { theme::semibold(14.0) }, P.strong, w, 2);
            // a name of two lines on a small card brings the rest closer together
            let [above, under, next] = if big { [16.0, 7.0, 32.0] } else if name.rows.len() < 2 { [16.0, 7.0, 28.0] } else { [12.0, 5.0, 25.0] };
            let mut y = r.top() + above;
            let h = name.size().y;
            ui.painter().galley(pos2(x, y), name, P.strong);
            y += h + under;
            let foot = Rect::from_min_max(pos2(x, r.bottom() - 12.0 - 32.0), pos2(r.right() - 14.0, r.bottom() - 12.0));
            if state == State::Unread {
                let mut ui = inside(ui, "bones", Rect::from_min_max(pos2(x, y + 4.0), foot.max), Layout::top_down(Align::Min));
                for part in [0.45, 0.8, 0.62] {
                    ui::skeleton(&mut ui, vec2(w * part, 14.0));
                }
                return;
            }
            let end = pill(ui, pos2(x, y), mark, color);
            let store = ui::text_in(ui, &l.store, FontId::proportional(11.5), P.muted, (r.right() - end - 22.0).max(20.0), 1);
            ui.painter().galley(pos2(end + 9.0, y + 3.0), store, P.muted);
            y += next;
            let fail = self.fails.get(key).filter(|_| self.idle());
            if !big && fail.is_some() {
                // what went wrong takes the place of the versions
            } else if big {
                for x1 in &all {
                    let g = ui::text_in(ui, x1.name, FontId::proportional(12.5), P.muted, 130.0, 1);
                    ui.painter().galley(pos2(x, y), g, P.muted);
                    versions(ui, pos2(x + 132.0, y), x1, 12.5);
                    y += 21.0;
                }
                y += 5.0;
            } else if let Some(new) = all.iter().find(|x| x.new.is_some()) {
                let g = ui::text_in(ui, new.name, FontId::proportional(12.0), P.muted, 60.0, 1);
                let wide = g.size().x;
                ui.painter().galley(pos2(x, y), g, P.muted);
                versions(ui, pos2(x + wide + 8.0, y), new, 12.0);
                y += 21.0;
            } else {
                let text: Vec<String> = all.iter().filter(|x| !["Frame Generation", "Ray Reconstruction"].contains(&x.name)).map(|x| format!("{} {}", x.name, x.now)).collect();
                let g = ui::text_in(ui, &text.join(" · "), FontId::proportional(12.0), P.soft, w, 2);
                let h = g.size().y;
                ui.painter().galley(pos2(x, y), g, P.soft);
                y += h + 5.0;
            }
            let mut ui = inside(ui, "foot", foot, Layout::left_to_right(Align::Center));
            let used = self.foot(&mut ui, t, s, key, l, state, big, act);
            // a sentence where there is room for it, or no button and a reason for that
            let why = big || fail.is_some() || state == State::AntiCheat || state == State::Open && !s.steps(l).is_empty();
            let (text, color) = fail.map_or_else(|| (advice(t, s, l, state), P.muted), |f| (upper(&f.text(t)), P.bad));
            let bottom = if used { foot.top() - 6.0 } else { foot.bottom() };
            let rows = ((bottom - y) / 15.0) as usize;
            if why && rows > 0 && !text.is_empty() {
                let g = ui::text_in(&ui, &text, FontId::proportional(12.0), color, w, rows);
                ui.painter().galley(pos2(x, bottom - g.size().y), g, color);
            }
        });
    }
    /// The way on, at the bottom of a card: how far its job is, or the one thing worth doing. False: nothing is there.
    #[allow(clippy::too_many_arguments)] // the parts of one card
    fn foot(&self, ui: &mut Ui, t: &I18n, s: &Store, key: &str, l: &Look, state: State, big: bool, act: &mut Option<(String, Do)>) -> bool {
        if let Some(d) = &self.doing {
            let Some(done) = d.games.get(key) else { return false };
            let (icon, text, color) = match done {
                Some(End::Well) => ("CheckCircle2", t.tx("Pronto", "Done"), P.ok),
                Some(End::Part) => ("AlertTriangle", t.tx("Atualizado em parte", "Updated in part"), P.warn),
                Some(End::Same) => ("AlertTriangle", t.tx("Ficou como estava", "Stayed as it was"), P.warn),
                None if d.now.as_deref() == Some(key) => ("", t.tx("Trocando os arquivos", "Replacing the files"), P.text),
                None if d.get.is_some() => ("Download", t.tx("Baixando", "Downloading"), P.soft),
                None => ("Clock", t.tx("Na fila", "Waiting"), P.muted),
            };
            if icon.is_empty() { ui::spinner(ui) } else { ui::icon(ui, icon, 15.0, color) };
            ui.label(RichText::new(text).size(12.5).color(color));
            return true;
        }
        let mut add = |what: Do| *act = Some((key.to_string(), what));
        let again = self.fails.contains_key(key);
        match state {
            State::Update => {
                if ui::act(ui, if again { "RefreshCw" } else { "Download" }, if again { t.tx("Tentar de novo", "Try again") } else { t.tx("Atualizar", "Update") }, true).clicked() {
                    add(Do::Update);
                }
            }
            State::Broken => {
                if ui::act(ui, "Wrench", t.tx("Consertar", "Fix"), true).clicked() {
                    add(Do::Out(None));
                }
            }
            State::Fine => match upscale::offer(s.gpu(), l).0 {
                Some(u) => {
                    if ui::act(ui, "TrendingUp", &format!("{} {}", t.tx("Melhorar com", "Improve with"), brand(u)), true).clicked() {
                        add(Do::Sheet);
                    }
                }
                // among many games the way back is one click further, on the sheet
                None if big && l.parts.iter().any(|p| p.kept.is_some()) => {
                    if ui::act(ui, "Undo2", t.tx("Voltar ao original", "Back to the original"), true).clicked() {
                        add(Do::Dlss);
                    }
                }
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// What there is to have: the card of this PC and the newest versions.
    fn newest(&mut self, ui: &mut Ui, t: &I18n, s: &Store, with: &[(String, &Look)]) {
        let behind = |step: Step| with.iter().filter(|l| s.waiting.contains(&l.0) && s.steps(l.1).contains(&step)).count();
        let opti = with.iter().filter(|l| l.1.opti.is_some()).count();
        let best = match s.gpu() {
            Gpu::Nvidia => t.tx("O melhor para ela é DLSS", "DLSS is the best for it"),
            Gpu::Rdna(_) => t.tx("O melhor para ela é FSR 4", "FSR 4 is the best for it"),
            Gpu::Intel => t.tx("O melhor para ela é XeSS", "XeSS is the best for it"),
            _ => t.tx("O melhor para ela é FSR", "FSR is the best for it"),
        };
        let left = |n: usize| match n {
            _ if s.known.dlss.tag.is_empty() => t.tx("Ainda não conferido", "Not checked yet").into(),
            0 => t.tx("Nada a atualizar", "Nothing to update").into(),
            n => format!("{} {}", games_word(t, n), t.tx("para atualizar", "to update")),
        };
        let value = |v: &str| if v.is_empty() { "--".to_string() } else { short(v) };
        let auto = s.autopilot.is_some() || dlss::tier(&s.card) > 0;
        let m = |icon, label, value, detail, link| ui::Metric { icon, tint: P.violet, label, value, detail, level: None, alarm: false, link };
        let (card, dlss, new) = (card_name(s), value(&s.known.dlss.tag), value(s.opti().unwrap_or_default()));
        let (d1, d2) = (left(behind(Step::Dlss)), if opti == 0 { t.tx("Em nenhum jogo", "In no game").to_string() } else { format!("{} {}", t.tx("Em", "In"), games_word(t, opti)) });
        let have = s.autopilot.as_deref().map_or(t.tx("Não instalado", "Not installed").to_string(), short);
        let mut go = 0;
        ui::grid(ui, 220.0, if auto { 4 } else { 3 }, |ui, n| match n {
            0 => _ = ui::metric(ui, m("Gpu", t.tx("Sua placa", "Your card"), if card.is_empty() { "--" } else { &card }, best, false)),
            1 => {
                let tip = format!("{} {}\n{}", t.tx("Visto", "Seen"), ago(t, s.known.dlss.at), t.tx("Abre o que mudou nesta versão", "Opens what changed in this version"));
                if ui::metric(ui, m("Layers", t.tx("DLSS mais novo", "Newest DLSS"), &dlss, &d1, !s.known.dlss.page.is_empty())).on_hover_text(tip).clicked() {
                    go = 1;
                }
            }
            2 => {
                let tip = format!("{} {}\n{}", t.tx("Visto", "Seen"), ago(t, s.known.opti.at), t.tx("Abre o que mudou nesta versão", "Opens what changed in this version"));
                if ui::metric(ui, m("Package", t.tx("OptiScaler mais novo", "Newest OptiScaler"), &new, &d2, !s.known.opti.page.is_empty())).on_hover_text(tip).clicked() {
                    go = 2;
                }
            }
            _ => {
                if ui::metric(ui, m("Lightbulb", "DLSS 5", &have, t.tx("Luz e materiais refeitos pela NVIDIA", "Light and materials redone by NVIDIA"), true)).clicked() {
                    go = 3;
                }
            }
        });
        match go {
            1 => _ = sys::open_url(&s.known.dlss.page),
            2 => _ = sys::open_url(&s.known.opti.page),
            3 => self.sheet = Some(Sheet::default()),
            _ => {}
        }
    }

    // ---------------------------------------------------------------- sheet
    /// The way back to the list. True when it was taken.
    fn leave(&self, ui: &mut Ui, t: &I18n, x: &mut Sheet) -> bool {
        if !std::mem::replace(&mut x.drawn, true) {
            // with the margin of the page above it
            ui.scroll_to_rect(Rect::from_min_size(ui.cursor().min - vec2(0.0, 60.0), vec2(1.0, 1.0)), Some(Align::TOP));
        }
        let esc = self.ask.is_none() && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(Key::Escape));
        let r = ui::act(ui, "ArrowLeft", t.tx("Todos os jogos", "All games"), true).clicked() || esc;
        ui.add_space(8.0);
        r
    }

    /// False: back to the list.
    fn game(&mut self, ui: &mut Ui, t: &I18n, s: &Store, l: &Look, x: &mut Sheet, act: &mut Option<(String, Do)>) -> bool {
        if self.leave(ui, t, x) {
            return false;
        }
        if let Some(r) = x.more.poll() {
            x.seen = Some((l.at, settle(r)));
        }
        if l.at > 0 && x.seen.as_ref().is_none_or(|m| m.0 != l.at) && !x.more.running() && self.idle() {
            let l = l.clone();
            x.more.start(ui.ctx(), move || {
                let exe = l.exe.clone().or_else(|| discover::main_exe(&l.dir)).ok_or_else(|| fail("Não achei o programa deste jogo. Escolha o .exe dele.", "The program of this game was not found. Choose its .exe."))?;
                let a = optiscaler::read(&exe, Some(l.target.as_path()).filter(|d| !d.as_os_str().is_empty()))?;
                if l.exe.is_none() || l.target.as_os_str().is_empty() {
                    upscale::learn(&l.key(), exe, a.target.clone());
                }
                let (backups, loose) = (optiscaler::backups(&a.target), !optiscaler::loose(&a.target).is_empty());
                let old: Vec<&Backup> = backups.iter().filter(|b| b.spare(a.there())).collect();
                let size = old.iter().flat_map(|b| upscale::find(&b.dir, |_| true)).filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
                let spare = (old.iter().map(|b| b.id.clone()).collect(), size);
                Ok(More { a, backups, spare, loose })
            });
        }
        let state = s.state(l, self.opened.contains(&x.key));
        let idle = self.idle();
        let mut out = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(200.0);
                let (r, _) = ui.allocate_exact_size(vec2(200.0, 300.0), Sense::hover());
                covers::paint(ui, r, &l.game(), 14.0);
                ui.add_space(4.0);
                ui.with_layout(Layout::top_down_justified(Align::Center), |ui| self.beside(ui, t, l));
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(&l.name).font(theme::display(26.0)).color(P.strong));
                ui.horizontal(|ui| {
                    let (mark, color) = word(t, s, l, state);
                    ui::badge(ui, mark, color);
                    ui.label(RichText::new(&l.store).size(12.0).color(P.muted));
                });
                ui.add_space(8.0);
                if state != State::Unread {
                    self.hero(ui, t, s, l, state, &mut out);
                    ui.add_space(8.0);
                }
                match &mut x.seen {
                    Some((_, Ok(m))) => {
                        let choice = x.choice.get_or_insert_with(|| match &l.opti {
                            Some(i) if !l.by_hand => Choice::from(i),
                            _ => Choice { upscaler: upscale::offer(s.gpu(), l).0.unwrap_or(best_of(s.gpu())).into(), ..Default::default() },
                        });
                        m.a.choose(choice, s.gpu());
                        self.another(ui, t, s, l, m, choice, &mut out);
                        ui.add_space(8.0);
                        self.way_back(ui, t, s, l, Some(m), &mut out);
                    }
                    Some((_, Err(e))) => {
                        // that a game has 32 bits, or that its program is missing, may have been said already
                        let lost = state == State::Fine && upscale::offer(s.gpu(), l).1 == upscale::LOST;
                        if if l.exe.is_some() { l.x64 } else { !lost } {
                            ui::notice(ui, P.warn, &e.text(t));
                        }
                        let choose = if lost { ui::go } else { ui::act };
                        if l.exe.is_none() && choose(ui, "Gamepad2", t.tx("Escolher o programa do jogo", "Choose the game's program"), idle).on_disabled_hover_text(self.wait(t)).clicked() {
                            let (key, d) = (l.key(), l.dir.clone());
                            self.place.open(ui.ctx(), move |x| Some((key, x.set_directory(d).add_filter("exe", &["exe"]).pick_file()?)));
                        }
                        self.way_back(ui, t, s, l, None, &mut out);
                    }
                    None => _ = ui::skeleton(ui, vec2(ui.available_width(), 120.0)),
                }
            });
        });
        if let Some(o) = out {
            *act = Some((x.key.clone(), o));
        }
        true
    }
    /// Under the cover.
    fn beside(&mut self, ui: &mut Ui, t: &I18n, l: &Look) {
        if ui::act(ui, "FolderOpen", t.tx("Abrir pasta", "Open folder"), true).on_hover_text(l.dir.display().to_string()).clicked() {
            sys::open_path(if l.target.is_dir() { &l.target } else { &l.dir });
        }
        if !l.store.is_empty() {
            return; // it is on the list while its store has it
        }
        // what a person added leaves from where it was put: a folder here, a program in the library
        if !l.id.is_empty() {
            let tip = t.tx("O jogo está na sua Biblioteca. Lá dá para tirar ele daqui também.", "The game is in your Library. Removing it there takes it out of here too.");
            if ui::act(ui, "LibraryBig", t.tx("Ver na Biblioteca", "See in the Library"), true).on_hover_text(tip).clicked() {
                nav::call("library", &format!("game:{}", l.game().exe_path));
            }
        } else if ui::act(ui, "X", t.tx("Tirar da lista", "Remove from the list"), self.idle()).on_disabled_hover_text(self.wait(t)).clicked() {
            let key = l.key();
            self.added.start(ui.ctx(), move || {
                let mut f: Vec<PathBuf> = settings::load("dlss-folders");
                f.retain(|d| fsx::key(d) != key);
                settings::save("dlss-folders", &f)?;
                upscale::change(|s| s.games.retain(|l| l.key() != key));
                Ok(String::new())
            });
        }
    }
    /// What the game has and what to do with it, with the only cream button.
    fn hero(&self, ui: &mut Ui, t: &I18n, s: &Store, l: &Look, state: State, out: &mut Option<Do>) {
        let (newer, idle, wait) = (s.todo(l), self.idle(), self.wait(t));
        let names = {
            let d = newer.contains(&Step::Dlss).then(|| format!("DLSS {}", short(&s.known.dlss.tag)));
            let o = newer.contains(&Step::Opti).then(|| format!("OptiScaler {}", short(s.opti().unwrap_or_default())));
            [d, o].into_iter().flatten().collect::<Vec<_>>().join(t.tx(" e ", " and "))
        };
        let many = newer.len() > 1;
        let (offer, [pt, en]) = upscale::offer(s.gpu(), l);
        let kept = t.tx("O DarkHub guarda os arquivos que o jogo trouxe, e você volta a eles quando quiser.", "DarkHub keeps the files that the game brought, and you can go back to them whenever you want.");
        let (icon, color, title, text) = match state {
            State::Broken => ("AlertTriangle", P.bad, t.tx("O OptiScaler ficou pela metade", "OptiScaler is only half there").to_string(), t.tx("Uma instalação parou no meio, ou uma atualização do jogo levou parte dela. Consertar devolve ao jogo os arquivos dele.", "An install stopped midway, or an update of the game took part of it. Fixing gives the game its own files back.")),
            State::AntiCheat => ("ShieldAlert", P.warn, format!("{} ({})", t.tx("Este jogo tem anti-cheat", "This game has an anti-cheat"), l.anticheat.as_deref().unwrap_or_default()), t.tx("Trocar arquivos dele pode banir a sua conta: use só offline. Por isso ele fica fora da atualização de todos.", "Replacing its files can get your account banned: use it offline only. That is why it stays out of updating all.")),
            State::Open => ("PlayFill", P.sky, t.tx("O jogo está aberto", "The game is open").to_string(), t.tx("Feche-o para trocar os arquivos dele.", "Close it to change its files.")),
            State::Fine if !newer.is_empty() => ("Pause", P.muted, format!("{names} {}", if many { t.tx("já existem, e você deixou como está", "are out, and you left it as it is") } else { t.tx("já existe, e você deixou como está", "is out, and you left it as it is") }), kept),
            _ if !newer.is_empty() => ("TrendingUp", P.violet, format!("{names} {}", if many { t.tx("disponíveis", "available") } else { t.tx("disponível", "available") }), kept),
            _ if offer.is_some() => ("TrendingUp", P.violet, format!("{} {}", t.tx("Pode ficar melhor com", "It can be better with"), brand(offer.unwrap_or_default())), t.tx(pt, en)),
            State::Nothing => ("Ban", P.muted, t.tx("Este jogo não tem upscaler", "This game has no upscaler").into(), t.tx(pt, en)),
            State::Fine if !s.compared(l) => ("Clock", P.muted, t.tx("Falta saber qual é a versão mais nova", "The newest version is not known yet").into(), t.tx(pt, en)),
            State::Fine if l.by_hand => ("Package", P.muted, t.tx("OptiScaler instalado à mão", "OptiScaler installed by hand").into(), t.tx(pt, en)),
            State::Fine if l.fixed() => ("Ban", P.muted, t.tx("Não há o que atualizar neste jogo", "There is nothing to update in this game").into(), t.tx(pt, en)),
            State::Fine if [pt, en] == upscale::LOST => ("Gamepad2", P.muted, t.tx("O programa do jogo não foi encontrado", "The game's program was not found").into(), t.tx(pt, en)),
            _ => ("CheckCircle2", P.ok, t.tx("Tudo em dia", "Everything is up to date").into(), t.tx(pt, en)),
        };
        // icon, words, cream or not, and what it does
        let button = match state {
            State::Broken => Some(("Wrench", t.tx("Consertar", "Fix").to_string(), true, Do::Out(None))),
            State::Update | State::Fine if !newer.is_empty() => Some(("Download", t.tx("Atualizar", "Update").into(), state == State::Update, Do::Update)),
            State::AntiCheat if !newer.is_empty() => Some(("Download", t.tx("Trocar mesmo assim", "Replace anyway").into(), false, Do::Update)),
            State::Fine | State::Nothing => offer.map(|u| ("Download", format!("{} {}", t.tx("Colocar", "Add"), brand(u)), true, Do::Install(Choice { upscaler: u.into(), ..Default::default() }, None))),
            _ => None,
        };
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, icon, 19.0, color);
                ui::section(ui, &title);
            });
            ui.add(egui::Label::new(RichText::new(text).color(P.soft)).wrap());
            if l.opti.is_some() && !l.by_hand && state != State::Broken {
                ui.add_space(2.0);
                let turn_on = format!("{} {} {}", t.tx("Ligue", "Turn on"), input_names(l), t.tx("nos gráficos", "in the graphics options"));
                steps(ui, &[t.tx("Abra o jogo", "Open the game"), &turn_on, t.tx("A tecla Insert abre o menu", "The Insert key opens the menu")]);
            }
            ui.add_space(6.0);
            has(ui, t, l, &lines(s, l));
            if let Some(f) = self.fails.get(&l.key()).filter(|_| idle) {
                ui.add_space(4.0);
                ui::notice(ui, P.bad, &upper(&f.text(t)));
            }
            let Some((icon, text, cream, what)) = button else { return };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if if cream { ui::go(ui, icon, &text, idle) } else { ui::act(ui, icon, &text, idle) }.on_disabled_hover_text(wait).clicked() {
                    *out = Some(what);
                }
                if state == State::Update && ui::button(ui, t.tx("Deixar como está", "Leave it as it is"), idle).on_disabled_hover_text(wait).clicked() {
                    *out = Some(Do::Leave(newer));
                }
            });
        });
    }
    /// OptiScaler with the choices of the person.
    #[allow(clippy::too_many_arguments)] // the parts of one screen
    fn another(&mut self, ui: &mut Ui, t: &I18n, s: &Store, l: &Look, m: &More, c: &mut Choice, out: &mut Option<Do>) {
        let there = l.opti.is_some() && !l.by_hand;
        let wait = self.wait(t);
        let (gpu, idle, state) = (s.gpu(), self.idle(), s.state(l, self.opened.contains(&l.key())));
        let title = if there { t.tx("Ajustes do OptiScaler", "OptiScaler options") } else { t.tx("Usar outro upscaler", "Use another upscaler") };
        ui::fold(RichText::new(title).font(theme::semibold(14.5)).color(P.strong)).id_salt("upscale-another").default_open(there && state != State::Broken).show_unindented(ui, |ui| {
            ui::help(ui, t.tx("O OptiScaler recebe o DLSS, FSR ou XeSS que o jogo oferece e coloca no lugar o que você escolher. É um programa livre, feito pela comunidade.", "OptiScaler takes the DLSS, FSR or XeSS that the game offers and puts what you choose in its place. It is free software, made by the community."));
            ui.add_space(2.0);
            let tiles = [
                ("dlss", t.tx("O mais nítido. Só em placas RTX.", "The sharpest. Only on RTX cards."), gpu == Gpu::Nvidia),
                ("fsr4", t.tx("Quase igual ao DLSS. Radeon RX 6000 ou mais nova.", "Close to DLSS. Radeon RX 6000 or newer."), matches!(gpu, Gpu::Rdna(_))),
                ("fsr31", t.tx("Funciona em qualquer placa.", "Works on any card."), true),
                ("xess", t.tx("Da Intel. Funciona em qualquer placa.", "By Intel. Works on any card."), true),
            ];
            let best = best_of(gpu);
            // four in a line, or two: never three and one
            let min = if ui.available_width() < 880.0 { 290.0 } else { 212.0 };
            ui::grid(ui, min, tiles.len(), |ui, n| {
                let (id, line, fits) = tiles[n];
                if upscaler_tile(ui, brand(id), line, c.upscaler == id, fits, (id == best).then_some(t.tx("Para a sua placa", "For your card"))) {
                    c.upscaler = id.into();
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.tx("Criar quadros", "Make frames")).color(P.soft));
                ui::tip(ui, t.tx("Põe quadros novos entre os que o jogo desenha. Quando o jogo tem Frame Generation, ele é a fonte. O ajuste fino fica na tecla Insert, dentro do jogo.", "Puts new frames between those that the game draws. When the game has Frame Generation, that is the source. Fine tuning is on the Insert key, in the game."));
                for (id, name) in [("off", t.tx("Não", "No")), ("fsrfg", t.tx("Com FSR", "With FSR")), ("xefg", t.tx("Com XeSS", "With XeSS"))] {
                    ui::choice(ui, &mut c.frame_gen, id.to_string(), name);
                }
            });
            let fold = ui::fold(t.tx("Avançado", "Advanced")).id_salt("upscale-advanced");
            fold.show(ui, |ui| {
                upscalers(ui, t, c);
                advanced(ui, t, c, Some(&m.a));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    label(ui, t.tx("Pasta", "Folder"));
                    ui.add(egui::Label::new(RichText::new(m.a.target.display().to_string()).font(theme::mono(12.0)).color(P.soft)).truncate());
                });
                ui.horizontal(|ui| {
                    if ui::act(ui, "Folder", t.tx("Trocar pasta", "Change folder"), idle && !there).on_hover_text(t.tx("A pasta do programa que desenha o jogo", "The folder of the program that draws the game")).on_disabled_hover_text(if there { t.tx("Tire o OptiScaler antes: é nesta pasta que ele está.", "Take OptiScaler out first: it is in this folder.") } else { wait }).clicked() {
                        let (key, d) = (l.key(), m.a.target.clone());
                        self.place.open(ui.ctx(), move |x| Some((key, x.set_directory(d).pick_folder()?)));
                    }
                    if m.a.active() && ui::act(ui, "FileText", t.tx("Abrir OptiScaler.ini", "Open OptiScaler.ini"), true).clicked() {
                        sys::open_path(&m.a.target.join("OptiScaler.ini"));
                    }
                });
                if !l.id.is_empty() {
                    let (mut on, name) = (self.launch.unwrap_or(l.on_launch), t.tx("Conferir ao abrir pela Biblioteca", "Check when opened from the Library"));
                    ui.horizontal(|ui| {
                        if ui::switch(ui, &mut on, name).clicked() && !self.quick.running() {
                            self.launch = Some(on);
                            let l = l.clone();
                            self.quick.start(ui.ctx(), move || upscale::on_launch(&l, on));
                        }
                        ui.label(name);
                        ui::tip(ui, t.tx("Se uma atualização do jogo tirar o OptiScaler, ele é colocado de novo antes de o jogo abrir.", "If an update of the game takes OptiScaler out, it is put back before the game opens."));
                    });
                }
            });
            for n in &m.a.notes {
                ui.horizontal_top(|ui| {
                    ui::icon(ui, "AlertCircle", 15.0, P.warn);
                    ui.add(egui::Label::new(RichText::new(n.text(t)).size(12.5).color(P.soft)).wrap());
                });
            }
            let same = optiscaler::same(&m.a, c, None);
            let text = if there { t.tx("Aplicar as escolhas", "Apply the choices").to_string() } else { format!("{} {}", t.tx("Instalar o OptiScaler com", "Install OptiScaler with"), if c.upscaler == "auto" { t.tx("a escolha dele", "its own choice") } else { brand(&c.upscaler) }) };
            let why = if same && state != State::Open { t.tx("É o que já está no jogo.", "It is what the game has now.") } else { wait };
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui::act(ui, if there { "Check" } else { "Download" }, &text, idle && !same && state != State::Open).on_disabled_hover_text(why).clicked() {
                    // a game that was left with an older OptiScaler does not get the newest one with its choices
                    let keep = l.opti.as_ref().filter(|_| there && s.held(l, Step::Opti)).and_then(|i| i.source_version.clone());
                    *out = Some(Do::Install(c.clone(), keep.filter(|v| s.packs.iter().flatten().any(|p| p == v))));
                }
                if same || state == State::Open {
                    ui::help(ui, why);
                }
            });
        });
    }
    /// Why a button does nothing now: something is being done, or its game is open.
    fn wait(&self, t: &I18n) -> &'static str {
        if self.idle() { t.tx("Feche o jogo antes.", "Close the game first.") } else { t.tx("Espere terminar o que está sendo feito.", "Wait for what is being done to finish.") }
    }
    /// `m`: None when the program of the game was not found; the files that DarkHub kept are there all the same.
    #[allow(clippy::too_many_arguments)] // the parts of one screen
    fn way_back(&mut self, ui: &mut Ui, t: &I18n, s: &Store, l: &Look, m: Option<&More>, out: &mut Option<Do>) {
        let open = self.opened.contains(&l.key());
        let (idle, wait) = (self.idle() && !open, self.wait(t));
        let mut keep = false;
        // icon, name, line, button and what it does, and the copies that can be deleted
        let mut all: Vec<(&'static str, String, String, Option<(&str, Do)>, Vec<String>)> = vec![];
        if let Some(v) = l.parts.iter().find_map(|p| p.kept.as_deref()) {
            all.push(("Undo2", t.tx("DLSS que veio com o jogo", "DLSS that came with the game").into(), if v.is_empty() { String::new() } else { format!("{} {}", t.tx("Versão", "Version"), short(v)) }, Some((t.tx("Voltar a ele", "Go back to it"), Do::Dlss)), vec![]));
        }
        if let (Some(i), Some(v)) = (&l.opti, &s.packs[1]) && !l.by_hand && i.source_version.as_ref() != Some(v) {
            all.push(("History", format!("OptiScaler {}", short(v)), t.tx("A versão anterior, se a de agora der problema neste jogo", "The version before, if this one gives trouble in this game").into(), Some((t.tx("Voltar a ela", "Go back to it"), Do::Install(Choice::from(i), Some(v.clone())))), vec![]));
        }
        // of one that is only half there, the main button does this
        if m.map_or(l.opti.is_some() || l.broken, |m| m.a.there()) && s.state(l, open) != State::Broken {
            all.push(("X", t.tx("Sem OptiScaler", "Without OptiScaler").into(), if l.by_hand { t.tx("Sai o programa; os arquivos trocados à mão ficam", "The program goes; the files replaced by hand stay") } else { t.tx("O jogo volta aos arquivos dele", "The game goes back to its own files") }.into(), Some((t.tx("Tirar", "Take out"), Do::Out(None))), vec![]));
        }
        if let Some(d) = &l.old {
            all.push(("Archive", t.tx("DLSS 5 de um DarkHub antigo", "DLSS 5 of an old DarkHub").into(), t.tx("O Autopilot ficou no lugar dele. Tirar devolve os arquivos do jogo", "The Autopilot took its place. Taking it out gives the game its files back").into(), Some((t.tx("Tirar", "Take out"), Do::Old(d.clone()))), vec![]));
        }
        for b in m.iter().flat_map(|m| &m.backups).filter(|b| b.manual) {
            let at = chrono::NaiveDateTime::parse_from_str(b.id.trim_start_matches("manual_").get(..15).unwrap_or_default(), "%Y%m%d-%H%M%S").map(|d| d.format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string());
            let files = if b.files == 1 { t.tx("1 arquivo", "1 file").into() } else { t.tx("{n} arquivos", "{n} files").replace("{n}", &b.files.to_string()) };
            all.push(("Save", format!("{} {}", t.tx("Cópia de", "Copy of"), at.unwrap_or(b.id.clone())), files, Some((t.tx("Usar esta", "Use this one"), Do::Out(Some(b.id.clone())))), vec![b.id.clone()]));
        }
        if let Some(m) = m.filter(|m| !m.spare.0.is_empty()) {
            all.push(("Save", t.tx("Cópias de instalações antigas", "Copies of old installs").into(), t.tx("O jogo não precisa mais delas. Ocupam {b}", "The game no longer needs them. They take {b}").replace("{b}", &t.bytes(m.spare.1 as f64)), None, m.spare.0.clone()));
        }
        let loose = m.filter(|m| m.loose);
        if all.is_empty() && loose.is_none() {
            return; // the game is as it came
        }
        ui::section(ui, t.tx("Voltar atrás", "Go back"));
        ui.add_space(2.0);
        ui::card(ui, |ui| {
            for (icon, name, line, button, copies) in all {
                ui::setting(ui, icon, &name, &line, |ui| {
                    if !copies.is_empty() && ui::risk(ui, "Trash2", t.tx("Apagar", "Delete"), idle).on_disabled_hover_text(wait).clicked() {
                        *out = Some(Do::Delete(copies));
                    }
                    if let Some((text, what)) = button && ui::button(ui, text, idle).on_disabled_hover_text(wait).clicked() {
                        *out = Some(what);
                    }
                });
            }
            if loose.is_some() {
                ui::setting(ui, "Archive", t.tx("Guardar uma cópia agora", "Keep a copy now"), t.tx("Dos arquivos que o OptiScaler costuma trocar, como estão agora", "Of the files that OptiScaler usually replaces, as they are now"), |ui| keep = ui::button(ui, t.tx("Guardar", "Keep"), idle).on_disabled_hover_text(wait).clicked());
            }
        });
        if let Some(m) = loose.filter(|_| keep) {
            let (d, key) = (m.a.target.clone(), l.key());
            self.one(ui.ctx(), key.clone(), move |_| {
                optiscaler::snapshot(&d)?;
                upscale::again(&key);
                told("Cópia guardada.", "Copy kept.")
            });
        }
    }

    /// The DLSS 5 Autopilot. False: back to the list.
    fn autopilot(&mut self, ui: &mut Ui, t: &I18n, s: &Store, x: &mut Sheet) -> bool {
        if self.leave(ui, t, x) {
            return false;
        }
        let (tier, idle, wait, new) = (dlss::tier(&s.card), self.idle(), self.wait(t), &s.known.autopilot);
        let have = s.autopilot.as_deref();
        ui::page(ui, "DLSS 5 Autopilot", &have.map_or(t.tx("Não instalado", "Not installed").into(), |v| t.tx("Versão {v} instalada", "Version {v} installed").replace("{v}", &short(v))), |ui| {
            if !new.page.is_empty() && ui::act(ui, "ExternalLink", t.t("dlss5.notes"), true).clicked() {
                sys::open_url(&new.page);
            }
        });
        ui::card(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(t.tx("A rede da NVIDIA que refaz a luz, os materiais e a pele no quadro pronto. O Autopilot leva isso a jogos que não vieram com ela.", "NVIDIA's network that redoes light, materials and skin on the finished frame. The Autopilot brings it to games that did not come with it.")).color(P.text)).wrap());
            ui.add_space(4.0);
            steps(ui, &[if have.is_some() { t.tx("Abra o Autopilot", "Open the Autopilot") } else { t.tx("Instale o Autopilot", "Install the Autopilot") }, t.tx("Escolha um jogo nele", "Choose a game in it"), t.tx("Ele instala o que esse jogo precisa, e tira quando você quiser", "It installs what that game needs, and takes it out whenever you want")]);
            ui.add_space(6.0);
            let (text, c) = match tier {
                0 => (t.tx("Esta placa não roda o DLSS 5, que exige uma NVIDIA RTX 20 ou mais nova.", "This card cannot run DLSS 5, which needs an NVIDIA RTX 20 or newer."), P.warn),
                1 => (t.tx("A sua placa roda uma versão da comunidade, pesada: conte com perto de metade do FPS.", "Your card runs a community version, a heavy one: expect about half the FPS."), P.warn),
                2 => (t.tx("A sua placa roda uma versão da comunidade, com custo médio em FPS.", "Your card runs a community version, with a medium cost in FPS."), P.text),
                _ => (t.tx("A sua placa roda a versão da própria NVIDIA, em velocidade total.", "Your card runs NVIDIA's own version at full speed."), P.ok),
            };
            ui.horizontal(|ui| {
                ui::icon(ui, "Gpu", 16.0, c);
                ui.add(egui::Label::new(RichText::new(text).color(c)).wrap()).on_hover_text(t.t("dlss5.tier.estimate"));
            });
            ui.horizontal(|ui| {
                ui::icon(ui, "ShieldAlert", 16.0, P.warn);
                ui.add(egui::Label::new(RichText::new(t.t("dlss5.anticheat")).color(P.soft)).wrap());
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let update = have.is_some() && !new.tag.is_empty() && have != Some(new.tag.as_str());
                if have.is_some() && ui::go(ui, "ExternalLink", t.t("dlss5.open"), idle).on_disabled_hover_text(wait).clicked() {
                    self.one(ui.ctx(), String::new(), |_| dlss::autopilot_open().and_then(|()| told("", "")));
                }
                let text = if have.is_some() { fill(t.t("dlss5.update"), &[("v", &short(&new.tag))]) } else { t.tx("Instalar", "Install").to_string() };
                let clicked = (have.is_none() || update) && if have.is_none() && tier > 0 { ui::go(ui, "Download", &text, idle) } else { ui::act(ui, "Download", &text, idle) }.on_disabled_hover_text(wait).clicked();
                if clicked {
                    self.begin([String::new()]);
                    self.job(ui.ctx(), |_, stop, say| {
                        let r = dlss::autopilot_install(stop, |n, all| say(Event::Get("DLSS 5 Autopilot", n, all)));
                        upscale::autopilot_now();
                        Msg::One(String::new(), r.and_then(|_| told("DLSS 5 Autopilot instalado.", "DLSS 5 Autopilot installed.")))
                    });
                }
                if have.is_some() && ui::act(ui, "Trash2", t.tx("Remover", "Remove"), idle).on_disabled_hover_text(wait).clicked() {
                    self.one(ui.ctx(), String::new(), |_| {
                        let r = dlss::autopilot_remove();
                        upscale::autopilot_now();
                        r.and_then(|()| told("DLSS 5 Autopilot removido. Os jogos em que ele mexeu continuam como estão.", "DLSS 5 Autopilot removed. The games it changed stay as they are."))
                    });
                }
            });
        });
        ui::help(ui, t.tx("Programa da comunidade (Kizzuwatnaa/DLSS5-Autopilot), baixado do GitHub e conferido pelo SHA-256 publicado. Não é feito pelo DarkHub.", "Community program (Kizzuwatnaa/DLSS5-Autopilot), downloaded from GitHub and checked against its published SHA-256. Not made by DarkHub."));
        true
    }
}

/// The upscaler that suits a card, when the game leaves the choice open.
fn best_of(g: Gpu) -> &'static str {
    match g {
        Gpu::Nvidia => "dlss",
        Gpu::Rdna(_) => "fsr4",
        Gpu::Intel => "xess",
        _ => "fsr31",
    }
}
fn input_names(l: &Look) -> String {
    let n: Vec<&str> = [Kind::Dlss, Kind::Fsr, Kind::Xess].into_iter().filter(|k| l.part(*k).is_some()).map(Kind::name).collect();
    if n.is_empty() { "DLSS/FSR/XeSS".into() } else { n.join("/") }
}
/// The number of a step, in a disc.
pub fn number(ui: &mut Ui, n: usize) {
    let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 10.0, P.violet.gamma_multiply(0.16));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, theme::semibold(11.0), P.violet);
}
/// Taking out an OptiScaler that somebody else put there: DarkHub has no copies of what it replaced.
const BY_HAND: [&str; 2] = ["Os arquivos do jogo que foram trocados à mão ficam como estão. Se ele não abrir, use \"Verificar arquivos\" na loja do jogo.", "The files of the game that were replaced by hand stay as they are. If it does not open, use \"Verify files\" in the game's store."];
/// What is left for the person to do.
fn steps(ui: &mut Ui, list: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        for (n, text) in list.iter().enumerate() {
            number(ui, n + 1);
            ui.label(RichText::new(*text).size(12.5).color(P.text));
            ui.add_space(8.0);
        }
    });
}
/// The upscalers of a game, one per line, with what there is to say about each at the right.
fn has(ui: &mut Ui, t: &I18n, l: &Look, all: &[Line]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for x in all {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            let note = match l.parts.iter().find(|p| p.kind.name() == x.name) {
                Some(p) if !p.x64 => t.tx("32 bits, não atualizável", "32-bit, cannot be updated").to_string(),
                Some(p) if p.first() => t.tx("DLSS 1: não aceita versões mais novas", "DLSS 1: it does not take newer versions").to_string(),
                Some(p) => p.kept.as_deref().filter(|k| !k.is_empty()).map(|k| format!("{} {}", t.tx("O jogo trouxe a", "The game brought"), short(k))).unwrap_or_default(),
                None => String::new(),
            };
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} {} {} {note}", x.name, x.now, x.new.as_deref().unwrap_or_default())));
            let y = r.center().y;
            let g = ui::text_in(ui, x.name, FontId::proportional(13.0), P.muted, 160.0, 1);
            ui.painter().galley(pos2(r.left(), y - g.size().y / 2.0), g, P.muted);
            versions(ui, pos2(r.left() + 170.0, y - 8.0), x, 13.0);
            let g = ui::text_in(ui, &note, FontId::proportional(12.0), P.muted, (r.width() - 420.0).max(60.0), 1);
            ui.painter().galley(pos2(r.right() - g.size().x, y - g.size().y / 2.0), g, P.muted);
            resp.on_hover_text(&x.file);
        }
    });
}
/// One upscaler to choose. True when it was clicked.
fn upscaler_tile(ui: &mut Ui, name: &str, line: &str, on: bool, fits: bool, mark: Option<&str>) -> bool {
    let wide = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(wide, if wide > 340.0 { 62.0 } else { 78.0 }), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, format!("{name}. {line}")));
    if ui.is_rect_visible(r) {
        ui::surface(ui, r, &resp, P.violet, on);
        let c = pos2(r.left() + 20.0, r.top() + 22.0);
        ui.painter().circle_stroke(c, 6.5, egui::Stroke::new(1.4, if on { P.violet } else { P.line_strong }));
        if on {
            ui.painter().circle_filled(c, 3.5, P.violet);
        }
        let color = if fits { P.strong } else { P.muted };
        let g = ui::text_in(ui, name, theme::semibold(14.5), color, r.width() - 50.0, 1);
        let end = r.left() + 36.0 + g.size().x;
        ui.painter().galley(pos2(r.left() + 36.0, c.y - g.size().y / 2.0), g, color);
        if let Some(m) = mark {
            pill(ui, pos2(end + 8.0, c.y - 9.5), m, P.ok);
        }
        let g = ui::text_in(ui, line, FontId::proportional(12.0), P.muted, r.width() - 50.0, 2);
        ui.painter().galley(pos2(r.left() + 36.0, r.top() + 37.0), g, P.muted);
    }
    resp.clicked()
}
/// A question that is not about losing something: `ui::confirm` is red.
fn plain_question(ui: &Ui, t: &I18n, id: &str, title: &str, text: &str, action: &str) -> Option<bool> {
    let m = ui::modal(ui.ctx(), egui::Id::unique(id)).show(ui.ctx(), |ui| {
        ui.set_width(420.0);
        ui::section(ui, title);
        ui.label(text);
        ui.add_space(8.0);
        ui.horizontal(|ui| (ui::button(ui, action, true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
    });
    let (yes, no) = m.inner;
    if yes { Some(true) } else { (no || m.should_close()).then_some(false) }
}
/// How an update went, in one line. `all`: nothing is left to update in any game.
fn summary(t: &I18n, r: &Report, all: bool) -> (Color32, String) {
    let fine = if all { t.tx(" Tudo em dia.", " Everything is up to date.") } else { "" };
    let n = |s: &str| s.replace("{n}", &r.done.to_string()).replace("{all}", &(r.done + r.left.len()).to_string());
    let left = r.left.iter().map(|(name, e)| format!("{name}: {}", e.text(t))).collect::<Vec<_>>().join(" ");
    if r.part > 0 {
        let part = if r.part == 1 { t.tx("1 jogo mudou só em parte.", "1 game changed only in part.").into() } else { t.tx("{n} jogos mudaram só em parte.", "{n} games changed only in part.").replace("{n}", &r.part.to_string()) };
        return (P.warn, if r.done > 0 { format!("{} {part} {left}", n(t.tx("{n} de {all} atualizados.", "{n} of {all} updated."))) } else { format!("{part} {left}") });
    }
    match (r.stopped, r.done, r.left.is_empty()) {
        (true, 0, _) => (P.soft, t.tx("Parado. Nenhum jogo mudou.", "Stopped. No game changed.").into()),
        (true, 1, _) => (P.soft, t.tx("Parado. 1 jogo foi atualizado; os outros ficaram como estavam.", "Stopped. 1 game was updated; the others stayed as they were.").into()),
        (true, ..) => (P.soft, n(t.tx("Parado. {n} jogos foram atualizados; os outros ficaram como estavam.", "Stopped. {n} games were updated; the others stayed as they were."))),
        (_, 0, true) => (P.ok, t.tx("Nada a trocar: os arquivos já são os mais novos.", "Nothing to replace: the files are already the newest ones.").into()),
        (_, 1, true) => (P.ok, format!("{}{fine}", t.tx("1 jogo atualizado.", "1 game updated."))),
        (_, _, true) => (P.ok, format!("{}{fine}", n(t.tx("{n} jogos atualizados.", "{n} games updated.")))),
        (_, 0, _) => (P.bad, left),
        _ => (P.warn, format!("{} {left}", n(t.tx("{n} de {all} atualizados.", "{n} of {all} updated.")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::{done_with, temp};
    use crate::testing::harness;
    use crate::upscale::tests::{program, seen};
    use crate::upscale::{Known, alone as only, look};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use std::path::Path;

    fn game(d: &Path, name: &str, v: [u32; 4]) -> Look {
        let dir = d.join(name);
        program(&dir.join("game.exe"));
        std::fs::write(dir.join("nvngx_dlss.dll"), dlss::fake(v)).unwrap();
        // this cover is no picture: none is looked for on the internet
        look(&Look { name: name.into(), store: "Steam".into(), cover: r"C:\Windows\System32\where.exe".into(), dir, ..Default::default() })
    }
    fn store(games: Vec<Look>) -> Store {
        Store { games, at: fsx::now_ms(), card: "NVIDIA GeForce RTX 5060".into(), known: Known { dlss: seen("v310.9.16"), opti: seen("v0.9.5"), tried: fsx::now_ms(), ..Default::default() }, ..Default::default() }
    }
    /// Draws until something with these words is there.
    fn until(h: &mut Harness<'static, Page>, words: &str) {
        for _ in 0..500 {
            h.step();
            if h.query_all_by_label_contains(words).next().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{words}");
    }
    fn version(l: &Look) -> String {
        fsx::file_version(&l.dir.join("nvngx_dlss.dll")).unwrap()
    }

    #[test]
    fn the_games_are_there_at_once_with_what_each_one_has() {
        let d = temp("page-list");
        let all = vec![game(&d, "Fine", [310, 9, 16, 0]), game(&d, "Old", [310, 2, 1, 0]), Look { name: "Bare".into(), dir: d.join("Bare"), at: 1, ..Default::default() }];
        let _one = only(store(all));
        let mut h = harness(Page::default());
        h.run_steps(2); // the first one only brings the fonts
        h.get_by_label("Old. Atualização. DLSS 310.2.1 para 310.9.16");
        h.get_by_label("Fine. Em dia. DLSS 310.9.16");
        h.get_by_label("Atualizar 1 jogo");
        h.get_by_label("Sem upscaler (1)");
        assert_eq!(h.state().order[0], upscale::now().unwrap().named("Old").unwrap().key());
        assert_eq!(dh_core::Page::badge(h.state(), &I18n::new(dh_core::i18n::Lang::Pt)).unwrap().0, "1 para atualizar");
        // nothing moves while the page is open
        let before = h.state().order.clone();
        upscale::change(|s| s.games[0].parts[0].version = Some("310.1.0.0".into()));
        h.run_steps(2);
        assert_eq!(h.state().order, before);
        h.get_by_label("Atualizar 2 jogos");
        done_with(d);
    }

    #[test]
    fn the_search_finds_games_without_an_upscaler_too() {
        let part = upscale::Part { kind: Kind::Dlss, file: "x".into(), version: Some("310.9.16.0".into()), kept: None, x64: true };
        let one = |n: usize| Look { name: format!("Game {n}"), cover: r"C:\Windows\System32\where.exe".into(), dir: format!(r"C:\nowhere\{n}").into(), at: 1, parts: vec![part.clone()], ..Default::default() };
        let bare = Look { name: "Bare".into(), parts: vec![], ..one(99) };
        let _one = only(store((0..=MANY).map(one).chain([bare]).collect()));
        // `kept` and `next`: nothing is read again in this test
        let mut h = harness(Page { kept: true, watch: Watch::off(), query: "bar".into(), ..Default::default() });
        h.run_steps(3);
        h.get_by_label("Bare");
        assert!(h.query_by_label_contains("Game 1").is_none() && h.query_by_label("Nenhum jogo assim").is_none());
        h.state_mut().query = "zzz".into();
        h.run_steps(3);
        h.get_by_label("Nenhum jogo assim");
        assert!(h.query_by_label("Bare").is_none());
    }

    #[test]
    fn nothing_is_up_to_date_before_the_first_answer() {
        let d = temp("page-unknown");
        let mut s = store(vec![game(&d, "Mine", [310, 2, 1, 0])]);
        s.known = Known { tried: fsx::now_ms(), ..Default::default() };
        let _one = only(s);
        let mut h = harness(Page::default());
        h.run_steps(2);
        h.get_by_label("Mine. Por conferir. DLSS 310.2.1");
        h.get_by_label("Sem resposta da internet sobre as versões mais novas");
        assert!(h.query_by_label_contains("Em dia").is_none() && h.query_by_label_contains("Tudo em dia").is_none());
        done_with(d);
    }

    #[test]
    fn a_game_that_is_open_is_said_before_the_click() {
        let d = temp("page-open");
        let l = game(&d, "Mine", [310, 2, 1, 0]);
        let _one = only(store(vec![l.clone()]));
        // `watch`: what is really open on this PC stays out of this test
        let mut h = harness(Page { opened: [l.key()].into(), watch: Watch::off(), ..Default::default() });
        h.run_steps(2);
        h.get_by_label("Mine. Aberto. DLSS 310.2.1 para 310.9.16");
        assert!(h.query_by_label_contains("Mine está aberto: feche-o para atualizar.").is_some() && h.query_by_label_contains("Atualizar 1 jogo").is_none());
        h.state_mut().opened.clear();
        h.run_steps(2);
        h.get_by_label("Atualizar 1 jogo");
        done_with(d);
    }

    #[test]
    fn a_game_that_is_still_read_says_nothing_about_itself() {
        let l = Look { name: "New".into(), dir: r"C:\nowhere\New".into(), ..Default::default() };
        let _one = only(store(vec![l]));
        // `kept`: the list is not read again in this test
        let mut h = harness(Page { kept: true, watch: Watch::off(), wanted: Some(("new".into(), true)), ..Default::default() });
        h.run_steps(3);
        h.get_by_label("Lendo");
        assert!(h.query_by_label_contains("em dia").is_none() && h.query_by_label_contains("32 bits").is_none());
    }

    #[test]
    fn a_game_opens_and_goes_back_to_its_own_files() {
        let d = temp("page-sheet");
        let l = game(&d, "Mine", [310, 2, 1, 0]);
        let new = d.join("nvngx_dlss.dll");
        std::fs::write(&new, dlss::fake([310, 9, 16, 0])).unwrap();
        let _one = only(store(vec![l.clone()]));
        let r = upscale::run(&[(l.key(), vec![Step::Dlss])], false, &AtomicBool::new(false), &|_| Ok(new.clone()), &|_| {});
        assert!(r.done == 1 && version(&l) == "310.9.16.0" && upscale::now().unwrap().waiting.is_empty());
        let mut h = harness(Page::default());
        h.run_steps(2);
        h.get_by_label("Mine. Em dia. DLSS 310.9.16").click();
        until(&mut h, "Voltar atrás");
        h.get_by_label("Tudo em dia");
        h.key_press(Key::Escape);
        until(&mut h, "DLSS mais novo");
        // as the library opens it, by the program
        dh_core::Page::open_tab(h.state_mut(), &format!("game:{}", l.dir.join("game.exe").display()));
        until(&mut h, "DLSS que veio com o jogo");
        h.get_by_label("Voltar a ele").click();
        until(&mut h, "Mine voltou ao DLSS original.");
        assert_eq!(version(&l), "310.2.1.0");
        // it stays so: the next click on "update all" does not touch it, its own button does
        let s = upscale::now().unwrap();
        assert!(s.waiting.is_empty() && s.todo(s.named("Mine").unwrap()) == [Step::Dlss]);
        until(&mut h, "Como você deixou");
        h.get_by_label("Atualizar");
        done_with(d);
    }

    #[test]
    fn a_copy_is_made_by_hand_and_deleted_after_a_yes() {
        let d = temp("page-copies");
        let l = game(&d, "Mine", [310, 9, 16, 0]);
        let _one = only(store(vec![l.clone()]));
        let mut h = harness(Page::default());
        dh_core::Page::open_tab(h.state_mut(), "game:mine");
        until(&mut h, "Usar outro upscaler");
        // the game is as it came, and has nothing that OptiScaler would replace
        assert!(h.query_by_label("Voltar atrás").is_none());
        std::fs::write(l.dir.join("version.dll"), b"of a mod").unwrap();
        upscale::again(&l.key());
        until(&mut h, "Guardar uma cópia agora");
        h.get_by_label("Guardar").click();
        until(&mut h, "Cópia guardada.");
        until(&mut h, "Usar esta");
        assert_eq!(optiscaler::backups(&l.dir).len(), 1);
        h.get_by_label("Apagar").click();
        until(&mut h, "Apagar esta cópia?");
        assert_eq!(optiscaler::backups(&l.dir).len(), 1);
        h.query_all_by_label("Apagar").last().unwrap().click();
        until(&mut h, "Cópia apagada.");
        assert!(optiscaler::backups(&l.dir).is_empty() && std::fs::read(l.dir.join("version.dll")).unwrap() == b"of a mod");
        done_with(d);
    }

    #[test]
    fn anti_cheat_asks_first_and_what_is_not_there_is_said() {
        let d = temp("page-guard");
        std::fs::create_dir_all(d.join("Guarded").join("EasyAntiCheat")).unwrap();
        let l = game(&d, "Guarded", [310, 2, 1, 0]);
        let _one = only(store(vec![l.clone()]));
        let mut h = harness(Page::default());
        dh_core::Page::open_tab(h.state_mut(), "game:guarded");
        until(&mut h, "Este jogo tem anti-cheat (");
        h.get_by_label("Trocar mesmo assim").click();
        until(&mut h, "Trocar arquivos de Guarded?");
        assert!(h.state().doing.is_none());
        h.get_by_label("Cancelar").click();
        h.run_steps(3);
        assert!(h.state().ask.is_none() && h.state().doing.is_none() && version(&l) == "310.2.1.0");
        // the list was read again for this one, and it is not there
        h.state_mut().sheet = None;
        h.state_mut().wanted = Some((r"C:\nowhere\x.exe".into(), true));
        until(&mut h, "Este jogo não está na lista");
        done_with(d);
    }

    #[test]
    fn without_games_the_page_says_where_they_come_from() {
        let _one = only(store(vec![]));
        let mut h = harness(Page::default());
        h.run_steps(2);
        h.get_by_label("Nenhum jogo encontrado");
        h.get_by_label("Escolher o programa do jogo");
        // nothing to update ("Atualizar 2 jogos"), but the page can be read again
        h.get_by_label("Atualizar");
        assert!(h.query_by_label_contains("Atualizar ").is_none());
    }

    #[test]
    fn the_words() {
        assert_eq!(["v310.9.16", "310.9.1.0", "2.0.0.0", "4.1.1.2740", "3", ""].map(short), ["310.9.16", "310.9.1", "2.0", "4.1.1", "3", ""]);
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let part = |v: &str| upscale::Part { kind: Kind::Dlss, file: "nvngx_dlss.dll".into(), version: Some(v.into()), kept: None, x64: true };
        let mut s = store(vec![]);
        s.known.dlss.tag = "v310.9.16.5".into();
        // the difference is in the last number: both are said whole
        let l = Look { at: 1, parts: vec![part("310.9.16.0")], ..Default::default() };
        assert_eq!(lines(&s, &l).iter().map(|l| (l.now.as_str(), l.new.as_deref())).collect::<Vec<_>>(), [("310.9.16.0", Some("310.9.16.5"))]);
        let f = || fail("está aberto.", "is open.");
        for (r, all, want) in [
            (Report { done: 1, ..Default::default() }, true, "1 jogo atualizado. Tudo em dia."),
            (Report { done: 3, ..Default::default() }, false, "3 jogos atualizados."),
            (Report { done: 1, left: vec![("A".into(), f())], ..Default::default() }, false, "1 de 2 atualizados. A: está aberto."),
            (Report { left: vec![("A".into(), f())], ..Default::default() }, false, "A: está aberto."),
            (Report { stopped: true, ..Default::default() }, false, "Parado. Nenhum jogo mudou."),
            (Report { left: vec![("A".into(), f())], part: 1, stopped: true, ..Default::default() }, false, "1 jogo mudou só em parte. A: está aberto."),
            (Report::default(), true, "Nada a trocar: os arquivos já são os mais novos."),
        ] {
            assert_eq!(summary(&t, &r, all).1, want);
        }
        // only what can have a newer version is up to date
        let old = Look { at: 1, exe: Some("x.exe".into()), x64: true, parts: vec![part("1.0.13.0")], ..Default::default() };
        let fsr = Look { parts: vec![upscale::Part { kind: Kind::Fsr, ..part("2") }], ..old.clone() };
        let hand = Look { by_hand: true, ..fsr.clone() };
        let lost = Look { exe: None, ..fsr.clone() };
        assert_eq!([&old, &fsr, &hand, &lost].map(|l| word(&t, &s, l, State::Fine).0), ["Não se atualiza", "Pode melhorar", "Instalado à mão", "Falta o programa"]);
        let now = fsx::now_ms();
        assert_eq!([0, now, now - 5 * 60_000, now - 3 * 3_600_000, now - 30 * 3_600_000, now - 72 * 3_600_000].map(|a| ago(&t, a)), ["ainda não", "agora", "há 5 min", "há 3 h", "ontem", "há 3 dias"]);
    }
}
