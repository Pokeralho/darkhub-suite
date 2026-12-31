//! The Optimizer: how this PC is, ready-made profiles, the tweaks by area, and what DarkHub changed with the way back.
//! The other tools (apps, programs, processes...) are in `tools`. Nothing here reads the system on the thread of the window.
use crate::about::{self, Area, Kind, kind};
use crate::apps::{GIVE_UP, Left};
use crate::catalog::{Catalog, Item, Risk, catalog, one_die_rests};
use crate::engine::{Engine, State, engine};
use crate::search::{says, search};
use crate::state::{All, Button, Control, Count, Line, buttons, control, count, detail, essentials, in_area, is_plan, missing, of_profile, twin};
use crate::tools::{Tool, Tools};
use crate::work::{Act, DEFENDER, Need, News, Note, PLANS, Queue, changes, owner_name, reason, why};
use crate::{oldtcp, win};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::work::{Stream, each};
use dh_core::{Cx, Page, activity, motion, nav, proc, sys};
use eframe::egui::{self, Align, Color32, FontId, Id, Layout, Margin, Rect, Response, RichText, Role, Sense, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The narrowest that a tile of the opening view gets; all of what is written on them has room there.
const TILE: f32 = 190.0;
const HAGS: [&str; 2] = ["group:hags", "group:hags-off"];

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum View {
    #[default]
    Home,
    Area(Area),
    /// The deep ones for games, of all areas.
    Advanced,
    Changed,
    Tool(Tool),
}

pub struct Source(pub fn() -> &'static Engine);
impl Default for Source {
    fn default() -> Self {
        Self(engine)
    }
}

/// What the reading thread hands over, the quick things first.
enum Part {
    /// What can be undone; and: the record was damaged, another window holds it, this is DarkOS, it was not read, and
    /// DarkHub runs as another account than the one at the desktop.
    Record(Vec<String>, [bool; 5]),
    States(All),
    /// The active power plan; what the first versions left in the network settings: still there, and taken away; and whether
    /// this is a processor that rests one of its two dies during a game.
    Rest(String, (Vec<&'static str>, Vec<String>), bool, Option<(bool, bool)>),
}

#[derive(PartialEq)]
enum Step {
    Waiting,
    Working,
    Done(Result<Note, String>),
    Skipped,
}

struct Task {
    n: u64,
    act: Act,
    step: Step,
}
impl Task {
    fn open(&self) -> bool {
        matches!(self.step, Step::Waiting | Step::Working)
    }
}

/// A question that says exactly what will happen.
pub struct Ask {
    pub question: String,
    pub text: String,
    pub go: String,
    pub acts: Vec<Act>,
}

/// The line that is open, and what its tweak sets.
struct Open {
    id: String,
    read: Job<Vec<Line>>,
    lines: Option<Vec<Line>>,
    stale: bool,
    /// Not seen whole yet: the page moves until it fits.
    fresh: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Essentials(Option<Area>),
    Profile(usize),
}

/// A set that is about to be turned on, shown before anything happens. `picked`: what the person changed in it.
struct Plan {
    scope: Scope,
    picked: HashMap<&'static str, bool>,
}

#[derive(Default)]
pub struct OptimizerPage {
    pub source: Source,
    pub view: View,
    /// The one drawn in the last frame.
    drawn: View,
    /// What is searched: every tweak and tool here, what is in the list inside a tool.
    pub query: String,
    shown: bool,
    load: Stream<Part>,
    pub all: All,
    /// What DarkHub can undo, newest first. None: not read yet.
    pub applied: Option<Vec<String>>,
    flags: [bool; 5],
    plan: String,
    old_tcp: (Vec<&'static str>, Vec<String>),
    one_die: bool,
    /// HAGS as it works since the start: the card can, and it is on.
    hags_now: Option<(bool, bool)>,
    /// When it was last read.
    fresh: Option<Instant>,
    queue: Option<Queue>,
    tasks: Vec<Task>,
    /// How the last try of each tweak ended.
    said: HashMap<String, Result<Note, String>>,
    /// The result of the last round was closed, and what is still needed was put off.
    seen: bool,
    later: bool,
    open: Option<Open>,
    /// The line that a link asked to open.
    wanted: Option<String>,
    ask: Option<Ask>,
    /// Questions that came by themselves, for after the one on the screen.
    next: Vec<Ask>,
    /// Asks before restarting Windows (true) or signing out.
    pub leave: Option<bool>,
    planned: Option<Plan>,
    report: bool,
    pub tools: Tools,
}

/// What somebody asked for on a line.
enum Wish {
    Do(Act),
    Open(String),
}

// ---- drawing

fn mix(text: &str, data: &[(&str, &str)]) -> String {
    data.iter().fold(text.into(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

/// The number in a sentence that has one form for one and another for many.
fn many(n: usize, one: &str, more: &str) -> String {
    mix(if n == 1 { one } else { more }, &[("n", &n.to_string())])
}

pub use ui::inner;

/// The keys that mean "back", when nothing else is waiting for them.
pub fn goes_back(ui: &Ui) -> bool {
    ui::back_keys(ui)
}

/// To the top of the page, with the margin above the header: first thing when the view changes.
pub fn to_top(ui: &Ui) {
    let top = Rect::from_min_size(ui.cursor().min - vec2(0.0, 24.0), Vec2::splat(1.0));
    ui.scroll_to_rect_animation(top, Some(Align::TOP), egui::style::ScrollAnimation::none());
}

/// A card for lines: they reach almost to its edges.
pub fn group<R>(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    motion::staged(ui, |ui| {
        let back = ui.painter().add(egui::Shape::Noop);
        let r = egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            add(ui)
        });
        ui.painter().set(back, ui::plate(r.response.rect, P.card, edge));
        r.inner
    })
}

/// The head of such a card: its name and, quieter, what is in it. `right` as in `ui::at_right`.
pub fn group_head(ui: &mut Ui, name: &str, line: &str, right: impl FnOnce(&mut Ui)) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), 36.0));
    let mut ui = ui.new_child(UiBuilder::new().id_salt((name, "head")).max_rect(r.shrink2(vec2(12.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
    ui::at_right(&mut ui, right);
    ui.label(RichText::new(name).font(theme::semibold(13.5)).color(P.strong));
    if !line.is_empty() {
        let g = ui::text_in(&ui, line, FontId::proportional(12.0), P.muted, ui.available_width(), 1);
        ui.add(egui::Label::new(g).selectable(false));
    }
}

/// A line that is not a button itself. As in `ui::row`: `at_right` first, then the rest.
pub fn line(ui: &mut Ui, id: impl egui::AsIdSalt, tall: f32, add: impl FnOnce(&mut Ui)) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), tall));
    if ui.is_rect_visible(r) {
        add(&mut ui.new_child(UiBuilder::new().id_salt(id).max_rect(r.shrink2(vec2(12.0, 2.0))).layout(Layout::left_to_right(Align::Center))));
    }
}

/// A button on a line, that says what it acts on to screen readers: the lines repeat the same words.
pub fn small(ui: &mut Ui, verb: &str, on: &str) -> Response {
    let r = ui::small(ui, verb);
    let enabled = ui.is_enabled();
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{verb}: {on}")));
    r
}

/// Clicked? One round at a time: while one goes on the button waits, and says so.
fn after(r: Response, t: &I18n) -> bool {
    r.on_disabled_hover_text(t.tx("Espere terminar o que está em andamento", "Wait for what is going on to end")).clicked()
}

/// A line that opens something else.
pub fn link(ui: &mut Ui, icon: &'static str, tint: Color32, name: &str, line: &str) -> bool {
    ui::row(ui, name, &format!("{name}. {line}"), false, 52.0, |ui| {
        ui::at_right(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
            ui::chevron(ui, r.center(), 0.0, P.muted);
        });
        ui::glyph(ui, icon, tint, 34.0);
        ui.add_space(4.0);
        ui::lines(ui, name, line);
    }).clicked()
}

/// Name and line, the line in a color of its own.
pub fn two(ui: &mut Ui, name: &str, line: &str, color: Color32) {
    let wide = ui.available_width();
    let a = ui::text_in(ui, name, theme::medium(13.0), P.text, wide, 1);
    let b = ui::text_in(ui, line, FontId::proportional(12.0), color, wide, 1);
    let (r, resp) = ui.allocate_exact_size(vec2(wide, a.size().y + 2.0 + b.size().y), Sense::hover());
    let (y, cut) = (a.size().y + 2.0, b.elided);
    ui.painter().galley(r.min, a, P.text);
    ui.painter().galley(r.min + vec2(0.0, y), b, color);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}. {line}")));
    if cut {
        resp.on_hover_text(line);
    }
}

/// A card to click, with how much of it is on around its icon.
pub struct Card<'a> {
    pub icon: &'static str,
    pub tint: Color32,
    /// None: only the icon.
    pub share: Option<Count>,
    pub name: &'a str,
    pub line: &'a str,
    /// The color of the line, when it says how something is.
    pub tone: Color32,
    /// At the top right.
    pub mark: Option<(String, Color32)>,
    pub busy: bool,
    pub tall: f32,
}
impl Card<'_> {
    /// Its parts are one under the other when there is room for it, otherwise side by side.
    fn stacked(&self) -> bool {
        self.tall > 100.0
    }
    fn icon_size(&self) -> f32 {
        if self.stacked() { 46.0 } else { (self.tall - 24.0).min(46.0) }
    }
    /// Its name and its line on a card this wide; the line takes two rows where there is room for them.
    fn words(&self, ui: &Ui, wide: f32, tone: Color32) -> [Arc<egui::Galley>; 2] {
        let (w, name, line, rows) = if self.stacked() { (wide - 28.0, 14.5, 12.0, if self.tall < 120.0 { 1 } else { 2 }) } else { (wide - self.icon_size() - 35.0, 13.0, 11.5, 2) };
        [ui::text_in(ui, self.name, theme::semibold(name), P.strong, w, 1), ui::text_in(ui, self.line, FontId::proportional(line), tone, w, rows)]
    }
}

pub fn card(ui: &mut Ui, c: &Card) -> Response {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), c.tall), Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{}. {}", c.name, c.line)));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let hot = ui::surface(ui, r, &resp, c.tint, false);
        let (stacked, size) = (c.stacked(), c.icon_size());
        let g = Rect::from_min_size(pos2(r.left() + 14.0, if stacked { r.top() + 13.0 } else { r.center().y - size / 2.0 }), Vec2::splat(size));
        let mut inside = ui.new_child(UiBuilder::new().id_salt("card").max_rect(g).layout(Layout::left_to_right(Align::Center)));
        if stacked {
            // the icon again, large and barely there, as on every tile
            let mut far = ui.new_child(UiBuilder::new().id_salt("echo").max_rect(r));
            far.shrink_clip_rect(r.shrink(1.0));
            ui::icon_at(&far, c.icon, pos2(r.right() - 34.0, r.bottom() - 26.0), 92.0, c.tint.gamma_multiply(0.05 + 0.04 * hot));
        }
        if c.busy {
            inside.add_space((size - 18.0) / 2.0);
            ui::spinner(&mut inside);
        } else if let Some(n) = c.share {
            ui::ring(&mut inside, size, (!n.blank()).then_some(n.share()), c.tint, c.name, "");
            ui::icon_lit(ui, c.icon, g.center(), size * 0.44, c.tint, hot);
        } else {
            ui::glyph_at(ui, c.icon, c.tint, g, hot);
        }
        if let Some((s, color)) = &c.mark {
            let m = ui::text_in(ui, s, theme::medium(11.0), *color, r.width() - size - 40.0, 1);
            ui.painter().galley(pos2(r.right() - 16.0 - m.size().x, r.top() + 14.0), m, *color);
        }
        let tone = if c.tone == P.muted { ui::quiet(hot) } else { c.tone };
        let [name, line] = c.words(ui, r.width(), tone);
        let (x, y) = if stacked { (g.left() + 1.0, g.bottom() + 8.0) } else { (g.right() + 11.0, r.center().y - (name.size().y + 2.0 + line.size().y) / 2.0) };
        let (below, cut) = (y + name.size().y + 2.0, line.elided || name.elided);
        ui.painter().galley(pos2(x, y), name, P.strong);
        ui.painter().galley(pos2(x, below), line, tone);
        if cut { resp.on_hover_text(format!("{}\n{}", c.name, c.line)) } else { resp }
    })
}

/// Words about how something ended, short enough for a line.
pub fn result(r: &Result<Note, String>, t: &I18n) -> (Color32, String) {
    match r {
        Ok(Note::Done) => (P.ok, t.tx("Feito e conferido", "Done and checked").into()),
        Ok(Note::Relogin) => (P.ok, t.tx("Feito; uma parte aparece depois de sair e entrar no Windows", "Done; part of it shows after signing out and in").into()),
        Ok(Note::Restart) => (P.warn, t.tx("Feito; vale depois de reiniciar o Windows", "Done; takes effect after restarting Windows").into()),
        Ok(Note::Freed(0)) => (P.ok, t.tx("Nada para apagar", "Nothing to delete").into()),
        Ok(Note::Freed(b)) => (P.ok, format!("{} {}", t.bytes(*b as f64), t.tx("de volta no disco", "back on the disk"))),
        Ok(Note::Ram(_, 0)) => (P.ok, t.tx("Já estava tudo em uso", "All of it was in use").into()),
        Ok(Note::Ram(_, b)) => (P.ok, format!("{} {}", t.bytes(*b as f64), t.tx("a mais livres", "more free"))),
        Ok(Note::Text(s)) => (P.ok, s.clone()),
        Ok(Note::Point) => (P.ok, t.tx("Criado: DarkHub Optimizer Checkpoint. A Proteção do Sistema fica ligada", "Created: DarkHub Optimizer Checkpoint. System Protection stays on").into()),
        Ok(Note::Partly(f)) => (P.warn, format!("{}: {}", t.tx("Feito em parte; o Windows recusou", "Partly done; Windows refused"), f.iter().map(|(s, e)| format!("{s} ({})", why(t, e))).collect::<Vec<_>>().join("; "))),
        Ok(Note::Left(l, _)) => (P.ok, many(l.len(), t.tx("Desinstalado; ficou {n} sobra", "Uninstalled; {n} leftover"), t.tx("Desinstalado; ficaram {n} sobras", "Uninstalled; {n} leftovers"))),
        Err(e) => (P.bad, reason(t, e)),
    }
}

/// Before and after, one setting per line; the place of each one is behind the mouse.
fn changed(ui: &mut Ui, t: &I18n, id: &str, lines: &[Line]) {
    const MAX: usize = 8;
    // in a small window the names and the values share what there is
    let all = ui.available_width() - 61.0;
    let (name, value) = ((all * 0.42).min(330.0), (all * 0.29).min(220.0));
    egui::Grid::new((id, "changes")).num_columns(2).spacing([22.0, 5.0]).show(ui, |ui| {
        for l in lines.iter().take(MAX) {
            let g = ui::text_in(ui, &l.what, FontId::proportional(12.0), P.soft, name, 1);
            let r = ui.add(egui::Label::new(g).sense(Sense::hover()).selectable(false));
            r.on_hover_text(if l.place.is_empty() { l.what.clone() } else { format!("{}\n{}", l.what, l.place) });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let show = |ui: &mut Ui, s: &str, c| {
                    let g = ui::text_in(ui, s, theme::mono(11.5), c, value, 1);
                    ui.add(egui::Label::new(g).selectable(false)).on_hover_text(s);
                };
                show(ui, &l.from, P.muted);
                ui::icon(ui, "ArrowRight", 11.0, P.muted);
                show(ui, &l.to, P.strong);
            });
            ui.end_row();
        }
    });
    if lines.len() > MAX {
        ui::help(ui, &many(lines.len() - MAX, t.tx("e mais {n}", "and {n} more"), t.tx("e mais {n}", "and {n} more")));
    }
}

/// What it costs to turn this on. `careful`: it is among the ones that need care, where that goes without saying.
fn risk(ui: &mut Ui, t: &I18n, i: &Item, careful: bool) {
    if i.security {
        ui::badge(ui, t.tx("Menos segurança", "Less security"), P.bad);
    } else if i.risk == Risk::Advanced {
        ui::badge(ui, t.tx("Risco alto", "High risk"), P.bad);
    } else if i.risk == Risk::Moderate && !careful {
        ui::badge(ui, t.tx("Risco médio", "Medium risk"), P.warn);
    }
}

/// Icon, name and few words of a profile of the catalogue.
fn profile<'a>(id: &str, t: &'a I18n) -> (&'static str, Color32, &'a str, &'a str) {
    match id {
        "safe" => ("ShieldCheck", P.teal, t.tx("Seguro", "Safe"), t.tx("Limpeza e visual direto", "Cleaning and a plain look")),
        "recommended" => ("Star", P.corona, t.tx("Recomendado", "Recommended"), t.tx("Seguro e mais privado", "Safe and more private")),
        "gaming" => ("Gamepad2", P.violet, t.tx("Jogos", "Gaming"), t.tx("O jogo antes de tudo", "The game before the rest")),
        "lowLatency" => ("Timer", P.sky, t.tx("Latência mínima", "Lowest latency"), t.tx("Mais resposta, mais energia", "Quicker, uses more power")),
        _ => ("ShieldAlert", P.peach, t.tx("Avançado", "Advanced"), t.tx("Tudo, com menos proteção", "All of it, less protection")),
    }
}

/// On the tile of an area without a number: while it is read, when that failed, and when none of it is for this PC.
fn nothing(t: &I18n) -> [&str; 3] {
    [t.tx("Conferindo", "Checking"), t.tx("Não conferido", "Not checked"), t.tx("Nada para este PC", "Nothing for this PC")]
}

type Quick<'a> = (Act, &'static str, Color32, &'a str, &'a str);
/// What the opening view offers to do at once: icon, name and few words of each.
fn quick(t: &I18n) -> [Quick<'_>; 6] {
    let item = |id: &str| Act::Item(format!("optimizer:{id}"));
    [
        (item("optimizeRAM"), "MemoryStick", P.peach, t.tx("Liberar memória", "Free memory"), t.tx("Efeito de alguns minutos", "Lasts a few minutes")),
        (item("cleanTemp"), "Eraser", P.teal, t.tx("Limpar temporários", "Clean temp files"), t.tx("Arquivos que sobraram", "Files left behind")),
        (item("cleanShaderCache"), "Gpu", P.rose, t.tx("Limpar shaders", "Clear shaders"), t.tx("Se trocou o driver", "After a new driver")),
        (item("flushDns"), "RefreshCw", P.lime, t.tx("Limpar DNS", "Flush DNS"), t.tx("Se um site não abre", "When a site won't open")),
        (item("optimizeAudioLatency"), "Headphones", P.violet, t.tx("Áudio na frente", "Audio first"), t.tx("Vale até reiniciar", "Until you restart")),
        (Act::RestorePoint, "LifeBuoy", P.sky, t.tx("Restauração", "Restore point"), t.tx("Cria um ponto agora", "Creates one now")),
    ]
}

/// Why a tweak is not for this PC.
fn not_here<'a>(i: &Item, one_die: bool, t: &'a I18n) -> &'a str {
    let id = i.id.to_lowercase();
    if one_die && i.id == "optimizer:cpuUnpark" {
        t.tx("Neste processador, deixar metade dos núcleos dormir é o que mantém o jogo na outra metade, perto do mesmo cache. Acordar todos pode tirar FPS", "On this processor, letting half of the cores rest is what keeps the game on the other half, near the same cache. Waking them all may cost FPS")
    } else if i.leftover {
        t.tx("Não há nada disso neste PC, e é assim que deve ser", "There is none of it on this PC, which is how it should be")
    } else if i.id == "tweak:cpuMitigations" {
        t.tx("Este processador não tem a falha, ou o Windows não soube dizer", "This processor does not have the flaw, or Windows could not tell")
    } else if i.dynamic == "battery" {
        t.tx("Este PC não tem bateria, ou o Windows é outro", "This PC has no battery, or runs another Windows")
    } else if i.id == "tweak:s3Sleep" {
        t.tx("Este PC não usa o Modern Standby, então não há o que trocar", "This PC does not use Modern Standby, so there is nothing to change")
    } else if i.dynamic == "standby" {
        t.tx("Este PC já dorme sem internet", "This PC already sleeps without internet")
    } else if i.id == "tweak:nicGreen" {
        t.tx("Nenhuma placa de rede em uso oferece isto", "No network card in use offers this")
    } else if id.contains("nvidia") {
        t.tx("Para placas NVIDIA", "For NVIDIA cards")
    } else if id.contains(":amd") {
        t.tx("Para placas AMD", "For AMD cards")
    } else if id.contains(":intel") {
        t.tx("Para vídeo Intel", "For Intel graphics")
    } else if i.uses.iter().filter_map(|u| catalog().get(u)).chain([i]).any(|i| i.min_build > 0 || i.max_build > 0) {
        t.tx("Para outra versão do Windows", "For another version of Windows")
    } else {
        t.tx("Este PC não tem o que ele muda", "This PC does not have what it changes")
    }
}

/// Icon and hue of the advanced ones.
fn deep_look() -> (&'static str, Color32) {
    ("Rocket", P.peach)
}
fn deep(cat: &'static Catalog) -> impl Iterator<Item = &'static Item> {
    cat.listed().filter(|i| about::advanced(i))
}

impl OptimizerPage {
    // ---- reading and working

    fn read(&mut self, ctx: &egui::Context) {
        let source = self.source.0;
        self.fresh = Some(Instant::now());
        self.load.start(ctx, move |out| {
            let e = source();
            out.send(Part::Record(changes(e), [e.broken, e.other_open, sys::is_darkos(), e.unread, !dh_core::user::is_at_desktop()]));
            let facts = e.sys.facts();
            let late = Mutex::new(vec![]);
            each(Area::ALL.to_vec(), 3, |a| {
                let mut items: Vec<&Item> = in_area(e.cat, a).collect();
                if a == Area::Graphics {
                    items.extend(HAGS.iter().filter_map(|id| e.cat.get(id)));
                }
                let states = e.status_for(&items, &facts, true);
                late.lock().unwrap_or_else(PoisonError::into_inner).extend(items.into_iter().filter(|i| states.get(&i.id).is_some_and(|s| s.state == State::Unknown(String::new()))));
                out.send(Part::States(states))
            });
            out.send(Part::Rest(win::active_plan().map_or(String::new(), |p| win::plan_name(&p)), (oldtcp::found(&*e.sys), oldtcp::removed()), one_die_rests(&facts.cpu), win::hags()));
            // what only PowerShell can read takes seconds
            let late = late.into_inner().unwrap_or_else(PoisonError::into_inner);
            if !late.is_empty() && !out.stopped() {
                out.send(Part::States(e.status_for(&late, &facts, false)));
            }
        });
    }

    fn poll(&mut self, ctx: &egui::Context, t: &I18n) {
        for p in self.load.poll() {
            match p {
                Part::Record(applied, flags) => (self.applied, self.flags) = (Some(applied), flags),
                Part::Rest(plan, tcp, one, hags) => (self.plan, self.old_tcp, self.one_die, self.hags_now) = (plan, tcp, one, hags),
                // what is still on its way does not hide what was known
                Part::States(s) => self.all.extend(s.into_iter().filter(|(_, s)| s.state != State::Unknown(String::new())).collect::<Vec<_>>()),
            }
        }
        let news = self.queue.as_ref().map(Queue::poll).unwrap_or_default();
        let any = !news.is_empty();
        for n in news {
            let (n, step) = match n {
                News::Started(n) => (n, Step::Working),
                News::Skipped(n) => (n, Step::Skipped),
                News::Done(n, r, fresh) => {
                    self.all.extend(fresh.states);
                    if fresh.applied.is_some() {
                        self.applied = fresh.applied;
                    }
                    (n, Step::Done(r))
                }
            };
            let Some(k) = self.tasks.iter_mut().find(|k| k.n == n) else { continue };
            if let (Step::Done(r), Some(id)) = (&step, k.act.item()) {
                self.said.insert(id.into(), r.clone());
                if let Some(o) = self.open.as_mut().filter(|o| o.id == id) {
                    o.stale = true;
                }
            }
            if let Step::Done(Ok(Note::Left(l, _))) = &step {
                let list: Vec<String> = l.iter().map(|l| match l {
                    Left::Folder(d, n) => format!("{} ({})", d.display(), t.bytes(*n as f64)),
                    Left::Key(k) => k.clone(),
                }).collect();
                self.next.push(Ask {
                    question: t.tx("Apagar o que o programa deixou?", "Delete what the program left behind?").into(),
                    text: format!("{}\n\n{}", t.tx("O programa foi desinstalado. Isto pode ter configurações e dados salvos dele, e não vai para a Lixeira:", "The program was uninstalled. This may hold its settings and saved data, and does not go to the Recycle Bin:"), list.join("\n")),
                    go: t.tx("Apagar", "Delete").into(),
                    acts: vec![Act::Leftovers(l.clone())],
                });
            }
            k.step = step;
        }
        if any && !self.tasks.iter().any(Task::open) {
            self.finished(t);
            self.read(ctx);
        }
        if let Some(o) = &mut self.open {
            if let Some(l) = o.read.poll() {
                o.lines = Some(l.unwrap_or_default());
            }
            if std::mem::take(&mut o.stale) {
                let (source, id, t) = (self.source.0, o.id.clone(), t.clone());
                o.read.start(ctx, move || detail(source(), &id, &t));
            }
        }
    }

    /// A round ended.
    fn finished(&mut self, t: &I18n) {
        self.tools.stale();
        if self.tasks.len() > 1 {
            let title = self.summary(t).0;
            let what = self.tasks.iter().take(3).map(|k| k.act.name(t)).collect::<Vec<_>>().join(", ");
            std::thread::spawn(move || activity::add("optimizer", &title, &what));
        }
    }

    /// Is one of these waiting or being done?
    pub fn busy(&self, which: impl Fn(&Act) -> bool) -> bool {
        self.tasks.iter().any(|k| k.open() && which(&k.act))
    }
    fn on_it(&self, id: &str) -> bool {
        self.busy(|a| a.item() == Some(id))
    }

    /// Done one after the other, from now on.
    pub fn push(&mut self, ctx: &egui::Context, acts: Vec<Act>) {
        if acts.is_empty() {
            return;
        }
        if !self.tasks.iter().any(Task::open) {
            self.tasks.clear();
        }
        // a reading that began before would bring the old state back
        self.load.stop();
        (self.seen, self.later) = (false, false);
        let q = self.queue.get_or_insert_with(|| Queue::new(ctx, self.source.0));
        for act in acts {
            if let Some(id) = act.item() {
                self.said.remove(id);
            }
            self.tasks.push(Task { n: q.push(act.clone()), act, step: Step::Waiting });
        }
    }

    /// At once when it is light and has a way back; what costs something asks first and says what.
    pub fn request(&mut self, ctx: &egui::Context, t: &I18n, act: Act) {
        let name = act.name(t);
        let item = act.item().and_then(|id| catalog().get(id));
        let ask = match (&act, item) {
            (Act::Item(_), Some(i)) if i.asks(t) => {
                let mut text = i.desc(t);
                let warning = i.warning(t);
                if !warning.is_empty() {
                    text += &format!("\n\n{warning}");
                }
                // most of them say it already
                if i.reboot && !text.to_lowercase().contains(t.tx("reinici", "restart")) {
                    text += &format!("\n\n{}", t.tx("Só vale depois de reiniciar o Windows.", "Takes effect after restarting Windows."));
                }
                Some((format!("{name}?"), text, if i.action { t.tx("Fazer isso", "Do it") } else { t.tx("Aplicar mesmo assim", "Apply anyway") }))
            }
            (Act::Undo(id), _) if id == "optimizer:removeCapabilities" => Some((
                t.tx("Trazer os recursos de volta?", "Bring the features back?").into(),
                t.tx("O Windows Update baixa de novo cada recurso removido. Isso pode demorar muito ou falhar.", "Windows Update downloads each removed feature again. That can take very long or fail.").into(),
                t.tx("Baixar de novo", "Download again"),
            )),
            _ => None,
        };
        match ask {
            Some((question, text, go)) => self.ask = Some(Ask { question, text, go: go.into(), acts: vec![act] }),
            None => self.push(ctx, vec![act]),
        }
    }

    pub fn ask(&mut self, ask: Ask) {
        self.ask = Some(ask);
    }
    /// Is something open in front of the page?
    fn asking(&self) -> bool {
        self.ask.is_some() || self.leave.is_some() || self.planned.is_some() || self.report
    }

    fn wishes(&mut self, ctx: &egui::Context, t: &I18n, l: Vec<Wish>) {
        for w in l {
            match w {
                Wish::Do(a) => self.request(ctx, t, a),
                Wish::Open(id) => self.unfold(id),
            }
        }
    }
    fn unfold(&mut self, id: String) {
        self.open = if self.open.as_ref().is_some_and(|o| o.id == id) { None } else { Some(Open { id, read: Job::default(), lines: None, stale: true, fresh: true }) };
    }

    fn ask_undo(&mut self, t: &I18n, ids: Vec<String>, question: String) {
        let hard = ids.iter().any(|i| i == "optimizer:removeCapabilities");
        self.ask = Some(Ask {
            question,
            text: t.tx("Cada configuração volta ao valor exato que tinha antes. O que você nunca mudou pelo DarkHub não é tocado.", "Every setting returns to the exact value it had before. What you never changed through DarkHub is not touched.").to_string()
                + if hard { t.tx("\n\nExceção: os recursos opcionais removidos são baixados de novo pelo Windows Update; isso pode demorar muito ou falhar.", "\n\nException: the removed optional features are downloaded again from Windows Update; that can take very long or fail.") } else { "" }
                + "\n\n" + &names(&ids.iter().map(|i| owner_name(i, t)).collect::<Vec<_>>(), t),
            go: mix(t.tx("Desfazer {n}", "Undo {n}"), &[("n", &ids.len().to_string())]),
            acts: ids.into_iter().map(Act::Undo).collect(),
        });
    }

    // ---- the opening view

    fn home(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let query = &mut self.query;
        ui::head(ui, t, |ui| _ = ui::search(ui, query, t.tx("Buscar ajuste ou ferramenta", "Search a tweak or tool"), 250.0));
        self.notices(ui, t);
        if !self.query.trim().is_empty() {
            return self.found(ui, t);
        }
        // side by side, or one under the other over the whole width
        let wide = ui.available_width();
        let cells = if wide > 790.0 { [(3, 126.0), (2, 126.0)] } else { [(5, 126.0); 2] };
        ui::spans(ui, 150.0, 5, &cells, |ui, n| if n == 0 { self.health(ui, t) } else { self.record(ui, t) });

        let cat = catalog();
        // in sight without scrolling: these weigh the most in games
        let c = count(deep(cat), &self.all);
        let what = t.tx("O que mais pesa em jogos: driver, relógio, VBS e rede", "What weighs most in games: driver, clock, VBS and network");
        let line = if c.blank() { what.to_string() } else { format!("{}  ·  {what}", Count { lost: 0, ..c }.text(t)) };
        if card(ui, &Card { icon: deep_look().0, tint: deep_look().1, share: Some(c), name: t.tx("Avançados", "Advanced"), line: &line, tone: P.muted, mark: None, busy: false, tall: 68.0 }).clicked() {
            self.view = View::Advanced;
        }
        ui::section(ui, t.tx("Perfis prontos", "Ready-made profiles"));
        // all of them on one line, also in the smallest window
        let (min, tall) = if wide < 1000.0 { (150.0, 126.0) } else { (TILE, 112.0) };
        ui::grid(ui, min, cat.profiles.len(), |ui, n| {
            // the riskiest one last
            let n = [0, 1, 2, 4, 3].get(n).copied().filter(|_| cat.profiles.len() == 5).unwrap_or(n);
            let p = &cat.profiles[n];
            let c = count(of_profile(cat, p), &self.all);
            let (icon, tint, name, line) = profile(&p.id, t);
            let mark = if c.blank() { None } else if c.on == c.of { Some((t.tx("Ligado", "On").into(), P.ok)) } else { Some((format!("{} {} {}", c.on, t.tx("de", "of"), c.of), P.muted)) };
            if card(ui, &Card { icon, tint, share: Some(c), name, line, tone: P.muted, mark, busy: false, tall }).clicked() {
                self.planned = Some(Plan { scope: Scope::Profile(n), picked: HashMap::new() });
            }
        });
        ui::section(ui, t.tx("Ajustes por área", "Tweaks by area"));
        // what could not be read is told inside; five in a line at most, as in the other rows: never four under six
        ui::grid(ui, TILE.max(wide / 6.0), Area::ALL.len(), |ui, n| {
            let a = Area::ALL[n];
            let c = count(in_area(cat, a), &self.all);
            let line = if c.blank() { nothing(t)[if c.of + c.lost == 0 { 2 } else { usize::from(c.lost > 0 || self.load.died()) }].to_string() } else { Count { lost: 0, ..c }.text(t) };
            if card(ui, &Card { icon: a.icon(), tint: a.tint(), share: Some(c), name: a.name(t), line: &line, tone: P.muted, mark: None, busy: false, tall: 68.0 }).clicked() {
                self.view = View::Area(a);
            }
        });
        ui::section(ui, t.tx("Mais ferramentas", "More tools"));
        // six in lines of three: never one alone below five
        let third = TILE.max(wide / 4.0);
        ui::grid(ui, third, Tool::HOME.len() + 1, |ui, n| {
            let Some(k) = Tool::HOME.get(n).copied() else {
                if card(ui, &Card { icon: "Tune", tint: P.lime, share: None, name: nav::name(t, "tuning"), line: nav::about(t, "tuning"), tone: P.muted, mark: None, busy: false, tall: 58.0 }).clicked() {
                    nav::go_to(cx, "tuning", "");
                }
                return;
            };
            if card(ui, &Card { icon: k.icon(), tint: k.tint(), share: None, name: k.name(t), line: k.line(t), tone: P.muted, mark: None, busy: false, tall: 58.0 }).clicked() {
                self.view = View::Tool(k);
            }
        });
        ui::section(ui, t.tx("Fazer agora", "Do now"));
        // each one answers on its own card
        let quick = quick(t);
        let mut run = None;
        ui::grid(ui, third, quick.len(), |ui, n| {
            let (act, icon, tint, name, line) = &quick[n];
            let said = act.item().and_then(|id| self.said.get(id)).map(|r| result(r, t));
            let (tone, line) = said.as_ref().map_or((P.muted, *line), |(c, s)| (*c, s.as_str()));
            let busy = self.busy(|a| a == act);
            if card(ui, &Card { icon, tint: *tint, share: None, name, line, tone, mark: None, busy, tall: 58.0 }).clicked() && !busy {
                run = Some(act.clone());
            }
        });
        if let Some(a) = run {
            self.request(ui.ctx(), t, a);
        }
    }

    /// How this PC is: the essentials, and the one button for the ones that are missing.
    fn health(&mut self, ui: &mut Ui, t: &I18n) {
        let cat = catalog();
        let c = count(essentials(cat, None, t), &self.all);
        let left = essentials(cat, None, t).filter(|i| missing(i, &self.all)).count();
        // none is missing among the ones read until now: that says nothing yet
        let (checking, dead) = (c.blank() || left == 0 && c.unread > 0, self.load.died());
        let tint = ui::here(ui.ctx()).tint;
        let mut ask = false;
        motion::staged(ui, |ui| {
            let r = ui.max_rect();
            ui.painter().add(ui::plate(r, P.card, P.line));
            ui::glow(ui, r.shrink(1.0), r.left_center() + vec2(66.0, 0.0), 300.0, tint, 0.11);
            let dial = Rect::from_center_size(pos2(r.left() + 66.0, r.center().y), Vec2::splat(98.0));
            let mut inside = ui.new_child(UiBuilder::new().id_salt("ring").max_rect(dial));
            let text = if c.blank() { String::new() } else { format!("{}/{}", c.on, c.of) };
            ui::ring(&mut inside, 98.0, (!c.blank()).then_some(c.share()), tint, t.tx("Ajustes essenciais ligados", "Essential tweaks on"), &text);
            if c.blank() && !dead {
                ui::spinner(&mut ui.new_child(UiBuilder::new().id_salt("wait").max_rect(Rect::from_center_size(dial.center(), Vec2::splat(18.0)))));
            }
            let mut ui = ui.new_child(UiBuilder::new().id_salt("words").max_rect(Rect::from_min_max(pos2(dial.right() + 18.0, r.top() + 19.0), r.max - vec2(16.0, 10.0))));
            ui.spacing_mut().item_spacing.y = 3.0;
            let (title, line) = if checking && dead {
                (t.tx("Não deu para conferir este PC", "This PC could not be checked").to_string(), t.tx("Nada foi mudado.", "Nothing was changed."))
            } else if checking {
                (t.tx("Conferindo este PC", "Checking this PC").into(), t.tx("Só leitura: nada muda sozinho.", "Only reading: nothing changes by itself."))
            } else if left == 0 {
                (t.tx("Este PC está em dia", "This PC is up to date").into(), if c.lost > 0 { t.tx("O essencial que deu para ler está ligado.", "The essential tweaks that could be read are on.") } else { t.tx("Todo o essencial está ligado. O resto é gosto seu.", "Everything essential is on. The rest is up to you.") })
            } else {
                (many(left, t.tx("Falta {n} ajuste essencial", "{n} essential tweak missing"), t.tx("Faltam {n} ajustes essenciais", "{n} essential tweaks missing")), t.tx("Seguros, bons para qualquer PC e com volta.", "Safe, good for any PC, and they can be undone."))
            };
            ui.label(RichText::new(title).font(theme::display(18.0)).color(P.strong));
            ui.add(egui::Label::new(RichText::new(line).size(12.5).color(P.muted)).truncate());
            ui.add_space(7.0);
            if checking {
                if !dead {
                    ui::skeleton(&mut ui, vec2(190.0, 32.0));
                }
            } else if left == 0 {
                ui::badge(&mut ui, t.tx("Essenciais ligados", "Essentials on"), P.ok);
            } else {
                ask = after(ui::go(&mut ui, "Zap", &many(left, t.tx("Ligar o que falta", "Turn on the missing one"), t.tx("Ligar os {n} que faltam", "Turn on the {n} missing")), !self.busy(|_| true)), t);
            }
        });
        if ask {
            self.planned = Some(Plan { scope: Scope::Essentials(None), picked: HashMap::new() });
        }
    }

    /// What DarkHub changed, and the way back.
    fn record(&mut self, ui: &mut Ui, t: &I18n) {
        let n = self.applied.as_ref().map(Vec::len);
        let (mut all, mut see) = (false, false);
        motion::staged(ui, |ui| {
            let r = ui.max_rect();
            let title = t.tx("O que o DarkHub mudou", "What DarkHub changed");
            let line = match n {
                None if self.load.died() => t.tx("Não deu para ler agora", "Could not be read right now").to_string(),
                None => t.tx("Um momento", "One moment").into(),
                Some(0) => t.tx("Nada ainda. O valor de antes fica guardado aqui.", "Nothing yet. The old values are kept here.").into(),
                Some(n) => many(n, t.tx("{n} ajuste, com o valor de antes guardado", "{n} tweak, with its old value kept"), t.tx("{n} ajustes, com o valor de antes guardado", "{n} tweaks, with their old values kept")),
            };
            let resp = ui.interact(r, ui.scope_id().with("record"), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {line}")));
            let hot = ui::surface(ui, r, &resp, P.corona, false);
            let g = Rect::from_min_size(pos2(r.left() + 16.0, if n > Some(0) { r.top() + 18.0 } else { r.center().y - 21.0 }), Vec2::splat(42.0));
            ui::glyph_at(ui, "History", P.corona, g, hot);
            let wide = r.right() - g.right() - 30.0;
            let a = ui::text_in(ui, title, theme::semibold(14.5), P.strong, wide - 14.0, 1);
            let b = ui::text_in(ui, &line, FontId::proportional(12.0), ui::quiet(hot), wide, if n > Some(0) { 1 } else { 2 });
            ui.painter().galley(pos2(g.right() + 12.0, g.top() + 3.0), a, P.strong);
            ui.painter().galley(pos2(g.right() + 12.0, g.top() + 23.0), b, P.muted);
            ui::chevron(ui, pos2(r.right() - 20.0 + 2.0 * hot, g.top() + 12.0), 0.0, P.muted.lerp_to_gamma(P.strong, hot));
            if let Some(n) = n.filter(|n| *n > 0) {
                let mut ui = ui.new_child(UiBuilder::new().id_salt("undo").max_rect(Rect::from_min_max(pos2(r.left() + 16.0, r.bottom() - 48.0), r.max - vec2(16.0, 14.0))).layout(Layout::left_to_right(Align::Center)));
                all = after(ui::act(&mut ui, "Undo2", &mix(t.tx("Desfazer tudo ({n})", "Undo everything ({n})"), &[("n", &n.to_string())]), !self.busy(|_| true)), t);
            }
            see = resp.clicked();
        });
        if all {
            self.ask_undo(t, self.applied.clone().unwrap_or_default(), t.tx("Desfazer tudo o que o DarkHub mudou?", "Undo everything DarkHub changed?").into());
        } else if see {
            self.view = View::Changed;
        }
    }

    fn notices(&mut self, ui: &mut Ui, t: &I18n) {
        if self.load.died() {
            ui::notice(ui, P.bad, t.tx("Não deu para ler tudo o que está ligado neste Windows. O que aparece aqui pode estar incompleto.", "Not everything that is on in this Windows could be read. What shows here may be incomplete."));
            if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                self.read(&ui.ctx().clone());
            }
        }
        if self.flags[0] {
            ui::notice(ui, P.warn, t.tx("A lista do que o DarkHub mudou estava danificada e foi guardada à parte. O que foi ligado antes não pode ser desfeito por aqui; use um ponto de restauração.", "The list of what DarkHub changed was damaged and was set aside. What was turned on before cannot be undone here; use a restore point."));
        }
        if self.flags[1] {
            ui::notice(ui, P.warn, t.tx("Outra janela do DarkHub está aberta. Feche-a e abra o DarkHub de novo para mudar algo aqui.", "Another DarkHub window is open. Close it and open DarkHub again to change anything here."));
        }
        if self.flags[4] {
            ui::notice(ui, P.sky, t.tx("O DarkHub foi aberto com a senha de outra conta. O que é de cada conta, como barra de tarefas, tema e mouse, muda na sua, a que entrou no Windows. Para desfazer depois, abra o DarkHub com a mesma senha.", "DarkHub was opened with the password of another account. What belongs to each account, such as the taskbar, theme and mouse, changes in yours, the one signed in to Windows. To undo it later, open DarkHub with the same password."));
        }
        if self.flags[3] {
            ui::notice(ui, P.warn, t.tx("Não deu para ler a lista do que o DarkHub mudou, então nada muda por aqui. Feche o DarkHub e abra de novo.", "The list of what DarkHub changed could not be read, so nothing changes here. Close DarkHub and open it again."));
        }
    }

    // ---- inside

    /// Header of a view, with the way back. `actions` as in `ui::page`.
    pub fn header(&mut self, ui: &mut Ui, t: &I18n, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) {
        if inner(ui, t.tx("Voltar ao Otimizador", "Back to the Optimizer"), title, sub, actions) {
            self.view = View::Home;
        }
        self.notices(ui, t);
    }

    /// The deep ones for games of all areas together, each with what it costs in sight.
    fn advanced(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let c = count(deep(catalog()), &self.all);
        let line = t.tx("Cada um diz quanto rende, o que custa e quando não muda nada", "Each one says what it gives, what it costs and when it changes nothing");
        let sub = if c.blank() { line.to_string() } else { format!("{}  ·  {line}", c.text(t)) };
        let mut query = std::mem::take(&mut self.query);
        self.header(ui, t, t.tx("Avançados", "Advanced"), &sub, |ui| _ = ui::search(ui, &mut query, t.tx("Buscar em tudo", "Search everything"), 170.0));
        self.query = query;
        if !self.query.trim().is_empty() {
            return self.found(ui, t);
        }
        let mut go = None;
        group(ui, P.line, |ui| for (id, icon) in [("tuning", "Tune"), ("benchmark", "Gauge")] {
            if link(ui, icon, P.lime, nav::name(t, id), if id == "tuning" { nav::about(t, id) } else { t.tx("Meça o seu jogo antes e depois: fica só o que deu resultado", "Measure your game before and after: keep only what worked") }) {
                go = Some(id);
            }
        });
        if let Some(id) = go {
            nav::go_to(cx, id, "");
        }
        let mut want = vec![];
        let (absent, here): (Vec<_>, Vec<_>) = deep(catalog()).partition(|i| self.absent(i));
        for a in about::ADVANCED {
            let mut l: Vec<_> = here.iter().filter(|i| about::of(&i.id).is_some_and(|x| x.area == a)).copied().collect();
            l.sort_by_key(|i| (i.risk, i.security));
            if !l.is_empty() {
                ui.add_space(4.0);
                self.rows(ui, t, a.name(t), a.line(t), false, &l, &mut want);
            }
        }
        self.not_for_this_pc(ui, t, absent);
        self.wishes(ui.ctx(), t, want);
    }

    fn absent(&self, i: &Item) -> bool {
        self.all.get(&i.id).is_some_and(|s| s.state == State::Absent)
    }
    fn not_for_this_pc(&self, ui: &mut Ui, t: &I18n, l: Vec<&'static Item>) {
        if l.is_empty() {
            return;
        }
        ui.add_space(4.0);
        let title = many(l.len(), t.tx("Não se aplica a este PC ({n})", "Does not apply to this PC ({n})"), t.tx("Não se aplicam a este PC ({n})", "Do not apply to this PC ({n})"));
        ui::fold(RichText::new(title).color(P.muted)).show(ui, |ui| {
            for i in l {
                ui.add(egui::Label::new(RichText::new(format!("{}  ·  {}", about::of(&i.id).map_or("", |a| a.name(t)), not_here(i, self.one_die, t))).size(12.0).color(P.muted)).wrap());
            }
        });
    }

    fn area(&mut self, ui: &mut Ui, cx: &mut Cx, a: Area) {
        let t = cx.t;
        let cat = catalog();
        let c = count(in_area(cat, a), &self.all);
        let left = essentials(cat, Some(a), t).filter(|i| missing(i, &self.all)).count();
        let mine: Vec<String> = self.applied.iter().flatten().filter(|id| about::of(id).is_some_and(|x| x.area == a)).cloned().collect();
        let idle = !self.busy(|_| true);
        let sub = if c.blank() { a.line(t).to_string() } else { format!("{}  ·  {}", c.text(t), a.line(t)) };
        let mut query = std::mem::take(&mut self.query);
        let (mut on, mut undo) = (false, false);
        self.header(ui, t, a.name(t), &sub, |ui| {
            if left > 0 {
                on = after(ui::go(ui, "Zap", &many(left, t.tx("Ligar o essencial que falta", "Turn on the missing essential"), t.tx("Ligar os {n} essenciais", "Turn on the {n} essentials")), idle), t);
            }
            if mine.len() > 1 {
                undo = after(ui::act(ui, "Undo2", &mix(t.tx("Desfazer {n}", "Undo {n}"), &[("n", &mine.len().to_string())]), idle), t);
            }
            ui::search(ui, &mut query, t.tx("Buscar em tudo", "Search everything"), 170.0);
        });
        self.query = query;
        if on {
            self.planned = Some(Plan { scope: Scope::Essentials(Some(a)), picked: HashMap::new() });
        }
        if undo {
            self.ask_undo(t, mine, format!("{}: {}?", t.tx("Desfazer", "Undo"), a.name(t)));
        }
        if !self.query.trim().is_empty() {
            return self.found(ui, t);
        }
        let mut want = vec![];
        match a {
            Area::Energy => group(ui, P.line, |ui| self.plans(ui, t, &mut want)),
            Area::Graphics => {
                let go = group(ui, P.line, |ui| {
                    self.hags(ui, t, &mut want);
                    link(ui, Tool::Gpus.icon(), Tool::Gpus.tint(), Tool::Gpus.name(t), Tool::Gpus.line(t))
                });
                if go {
                    self.view = View::Tool(Tool::Gpus);
                }
            }
            Area::Network => {
                let (dns, more) = group(ui, P.line, |ui| (
                    link(ui, Tool::Dns.icon(), Tool::Dns.tint(), Tool::Dns.name(t), Tool::Dns.line(t)),
                    link(ui, "Sliders", P.lime, t.tx("Mais ajustes da placa de rede", "More settings of the network card"), t.tx("Interrupções, controle de fluxo e economia, em Rede", "Interrupts, flow control and power saving, in Network")),
                ));
                if dns {
                    self.view = View::Tool(Tool::Dns);
                } else if more {
                    nav::go_to(cx, "networktools", "tweaks");
                }
                self.old_tcp(ui, t, &mut want);
            }
            _ => {}
        }
        let (absent, here): (Vec<_>, Vec<_>) = in_area(cat, a).filter(|i| !is_plan(&i.id)).partition(|i| self.absent(i));
        for (k, name, line) in [
            (Kind::Once, t.tx("Fazer agora", "Do now"), t.tx("Roda uma vez", "Runs once")),
            (Kind::Essential, t.tx("Essenciais", "Essentials"), t.tx("Bons para qualquer PC", "Good for any PC")),
            (Kind::Taste, t.tx("A seu gosto", "Up to you"), t.tx("Depende de como você usa o PC", "It depends on how you use the PC")),
            (Kind::Careful, t.tx("Com cuidado", "With care"), t.tx("Perguntam antes e dizem o que pode parar", "They ask first and say what may stop")),
        ] {
            let l: Vec<_> = here.iter().filter(|i| kind(i, t) == k).copied().collect();
            let groups = if a == Area::Visual && k == Kind::Taste {
                about::PLACES.iter().map(|(name, ids)| (t.tx(name[0], name[1]), "", ids.iter().filter_map(|id| l.iter().find(|i| i.id == *id).copied()).collect())).collect()
            } else {
                vec![(name, line, l)]
            };
            for (name, line, l) in groups.into_iter().filter(|g| !g.2.is_empty()) {
                ui.add_space(4.0);
                self.rows(ui, t, name, line, k == Kind::Careful, &l, &mut want);
            }
        }
        self.not_for_this_pc(ui, t, absent);
        self.wishes(ui.ctx(), t, want);
    }

    /// What the search found, tools first.
    fn found(&mut self, ui: &mut Ui, t: &I18n) {
        let l: Vec<&'static Item> = search(catalog().listed(), &self.query, t);
        let tools: Vec<Tool> = Tool::ALL.into_iter().filter(|k| says(&format!("{} {} {}", k.name(t), k.line(t), k.words()), &self.query)).collect();
        let advanced = says("avancado avancados advanced", &self.query);
        if advanced && group(ui, P.line, |ui| link(ui, deep_look().0, deep_look().1, t.tx("Avançados", "Advanced"), t.tx("O que mais pesa em jogos", "What weighs most in games"))) {
            self.view = View::Advanced;
        }
        if l.is_empty() && tools.is_empty() {
            if advanced {
                return;
            }
            return ui::empty(ui, "Search", t.tx("Nada com esse nome", "Nothing by that name"), t.tx("Tente uma palavra do que você quer mudar: anúncios, barra, energia.", "Try a word of what you want to change: ads, taskbar, power."), |ui| {
                if ui::button(ui, t.tx("Limpar a busca", "Clear the search"), true).clicked() {
                    self.query.clear();
                }
            });
        }
        if !tools.is_empty() {
            let mut open = None;
            group(ui, P.line, |ui| for k in tools {
                if link(ui, k.icon(), k.tint(), k.name(t), k.line(t)) {
                    open = Some(k);
                }
            });
            if let Some(k) = open {
                self.query.clear();
                self.view = View::Tool(k);
            }
            ui.add_space(4.0);
        }
        if !l.is_empty() {
            let mut want = vec![];
            self.rows(ui, t, &many(l.len(), t.tx("{n} ajuste", "{n} tweak"), t.tx("{n} ajustes", "{n} tweaks")), "", false, &l, &mut want);
            self.wishes(ui.ctx(), t, want);
        }
    }

    fn rows(&self, ui: &mut Ui, t: &I18n, name: &str, line: &str, risky: bool, l: &[&'static Item], want: &mut Vec<Wish>) {
        group(ui, if risky { P.bad.gamma_multiply(0.45) } else { P.line }, |ui| {
            group_head(ui, name, line, |ui| {
                if risky {
                    ui::icon(ui, "AlertTriangle", 15.0, P.bad);
                }
            });
            for i in l {
                self.row(ui, t, i, risky, want);
            }
        });
    }

    fn row(&self, ui: &mut Ui, t: &I18n, i: &'static Item, careful: bool, want: &mut Vec<Wish>) {
        let Some(a) = about::of(&i.id) else { return };
        let (name, gain) = (a.name(t), a.gain(t));
        let c = control(i, self.all.get(&i.id));
        let held = twin(i, &c).unwrap_or(&i.id);
        let open = self.open.as_ref().is_some_and(|o| o.id == i.id);
        // only what went wrong, or what an action brought, takes the place of the benefit
        let said = self.said.get(held).filter(|r| i.action || matches!(r, Err(_) | Ok(Note::Partly(_)))).map(|r| result(r, t));
        let r = ui::row(ui, &i.id, &format!("{name}. {gain}"), open, 52.0, |ui| {
            ui::at_right(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
                let turn = motion::to(ui.ctx(), ui.scope_id().with("turn"), f32::from(u8::from(open)), motion::BASE);
                ui::chevron(ui, r.center(), turn, P.muted);
                ui.add_space(4.0);
                if self.on_it(&i.id) || self.on_it(held) {
                    ui.add_space(9.0);
                    ui::spinner(ui);
                    ui.add_space(9.0);
                } else {
                    self.control(ui, t, i, name, &c, want);
                }
                ui.add_space(4.0);
                risk(ui, t, i, careful);
                if i.reboot {
                    ui::badge(ui, t.tx("Reiniciar", "Restart"), P.soft).on_hover_text(t.tx("Só vale depois de reiniciar o Windows", "Only takes effect after restarting Windows"));
                }
            });
            ui::glyph(ui, a.icon, a.area.tint(), 34.0);
            ui.add_space(4.0);
            // open, what went wrong is right below, whole
            match said.as_ref().filter(|s| !open || s.0 == P.ok) {
                Some((c, text)) => two(ui, name, text, *c),
                None => _ = ui::lines(ui, name, gain),
            }
        });
        if r.clicked() {
            want.push(Wish::Open(i.id.clone()));
        }
        if open {
            let inside = self.inside(ui, t, i, said.as_ref());
            self.reveal(ui, r.rect.union(inside.rect));
        }
    }

    fn control(&self, ui: &mut Ui, t: &I18n, i: &Item, name: &str, c: &Control, want: &mut Vec<Wish>) {
        let held = twin(i, c);
        if let (Control::Switch(_), _) | (_, Some(_)) = (c, held) {
            let mut v = held.is_some() || *c == Control::Switch(true);
            if ui::switch(ui, &mut v, name).changed() {
                want.push(Wish::Do(if v { Act::Item(i.id.clone()) } else { Act::Undo(held.unwrap_or(&i.id).into()) }));
            }
            return;
        }
        for b in buttons(c).iter().rev() {
            let (verb, act) = match b {
                Button::Run => (t.tx("Executar", "Run"), Act::Item(i.id.clone())),
                Button::On if matches!(c, Control::Partly(..)) => (t.tx("Completar", "Complete"), Act::Item(i.id.clone())),
                Button::On => (t.tx("Ligar de novo", "Turn on again"), Act::Item(i.id.clone())),
                Button::Undo => (t.tx("Desfazer", "Undo"), Act::Undo(i.id.clone())),
                Button::Reset => {
                    // on half of the lines of a PC in use: only its icon
                    if ui::icon_button(ui, "RotateCcw", &format!("{}: {name}", t.tx("Voltar ao padrão do Windows", "Back to the Windows default"))).clicked() {
                        want.push(Wish::Do(Act::Reset(i.id.clone())));
                    }
                    continue;
                }
                Button::Again => (t.tx("Conferir de novo", "Check again"), Act::Check(i.id.clone())),
            };
            if small(ui, verb, name).clicked() {
                want.push(Wish::Do(act));
            }
        }
        let (text, color, tip) = match c {
            Control::Run | Control::Switch(_) => return,
            Control::Reading if self.load.died() => (t.tx("Não deu para ler", "Could not be read").into(), P.warn, t.tx("Aperte Ler de novo, no alto da página", "Press Read again, at the top of the page").into()),
            Control::Reading => return drop(ui::skeleton(ui, vec2(36.0, 20.0))),
            Control::Changed => (t.tx("Mudou por fora", "Changed elsewhere").to_string(), P.warn, t.tx("O DarkHub tinha ligado; outro programa ou o Windows voltou atrás.", "DarkHub had turned it on; another program or Windows changed it back.").to_string()),
            Control::Partly(a, b) => (format!("{a} {} {b}", t.tx("de", "of")), P.warn, t.tx("Só uma parte está ligada", "Only part of it is on").into()),
            Control::Through(o) => (format!("{} {}", t.tx("Ligado por", "On through"), owner_name(o, t)), P.ok, t.tx("Outro ajuste ligado já faz isto. Desligue aquele para mudar este.", "Another tweak that is on already does this. Turn that one off to change this one.").into()),
            Control::Already(_) if self.flags[2] => (t.tx("Já ligado", "Already on").into(), P.ok, t.tx("Já vem assim no DarkOS, ou foi ligado por você. Desligar põe o padrão do Windows", "DarkOS comes this way, or you turned it on. Turning it off puts the Windows default").into()),
            Control::Already(_) => (t.tx("Já ligado", "Already on").into(), P.ok, t.tx("Ligado por você ou pelo próprio Windows, não pelo DarkHub", "Turned on by you or by Windows itself, not by DarkHub").into()),
            Control::Unknown(e) => (t.tx("Não deu para ler", "Could not be read").into(), P.warn, reason(t, e)),
            Control::Absent => (t.tx("Não se aplica", "Does not apply").into(), P.muted, not_here(i, self.one_die, t).into()),
        };
        ui::badge(ui, &text, color).on_hover_text(tip);
    }

    /// Under an open line: how the last try ended when it did not go well, what it does in full, its risk, and each value
    /// before and after.
    fn inside(&self, ui: &mut Ui, t: &I18n, i: &Item, said: Option<&(Color32, String)>) -> Response {
        egui::Frame::new().inner_margin(Margin { left: 58, right: 20, top: 4, bottom: 12 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.0;
            let words = |ui: &mut Ui, s: &str, c| ui.add(egui::Label::new(RichText::new(s).size(12.5).color(c)).wrap());
            if let Some((c, s)) = said.filter(|s| s.0 != P.ok) {
                words(ui, s, *c);
            }
            words(ui, &i.desc(t), P.soft);
            let w = i.warning(t);
            if !w.is_empty() {
                ui.horizontal_top(|ui| {
                    ui::icon(ui, "AlertTriangle", 15.0, P.warn);
                    words(ui, &w, P.warn);
                });
            }
            let lines = self.open.as_ref().and_then(|o| o.lines.as_deref());
            match lines {
                _ if i.action => {}
                None => _ = ui::skeleton(ui, vec2(380.0, 16.0)),
                Some([]) => {}
                Some(l) => changed(ui, t, &i.id, l),
            }
            ui.label(RichText::new(format!("{} {}", t.tx("Nome técnico:", "Technical name:"), i.title(t))).size(11.5).color(P.muted));
        }).response
    }

    /// The line that was just opened, with what is under it, comes whole into view.
    fn reveal(&self, ui: &Ui, r: Rect) {
        if self.open.as_ref().is_some_and(|o| o.fresh) {
            ui.scroll_to_rect(r, None);
        }
    }

    // ---- choices that are not a switch

    fn plans(&self, ui: &mut Ui, t: &I18n, want: &mut Vec<Wish>) {
        let held = PLANS.iter().any(|p| self.applied.iter().flatten().any(|a| a == p));
        let busy = PLANS.iter().any(|p| self.on_it(p)) || self.on_it("optimizer:powerPlanRestore");
        let line = if self.one_die {
            format!("{} {}", t.tx("Neste processador, o Equilibrado rende mais em jogos. Agora:", "On this processor Balanced does better in games. Now:"), self.plan)
        } else if self.plan.is_empty() { t.tx("Quanto o processador pode acelerar", "How fast the processor may go").to_string() } else { format!("{} {}", t.tx("Agora:", "Now:"), self.plan) };
        let name = t.tx("Plano de energia", "Power plan");
        choice_row(ui, ("Zap", P.peach, name, &line), busy, |ui| {
            // a copy that another program made of one of them has its name
            for (id, text, known) in [(PLANS[1], t.tx("Máximo", "Ultimate"), ["Desempenho Máximo", "Ultimate Performance"]), (PLANS[0], t.tx("Alto desempenho", "High performance"), ["Alto desempenho", "High performance"]), (PLANS[2], t.tx("Equilibrado", "Balanced"), ["Equilibrado", "Balanced"])] {
                let on = self.all.get(id).is_some_and(|s| s.state == State::On) || known.iter().any(|n| n.eq_ignore_ascii_case(&self.plan));
                let gain = about::of(id).map_or("", |a| a.gain(t));
                if ui::pick(ui, on, text).on_hover_text(gain).clicked() && !on {
                    want.push(Wish::Do(Act::Item(id.into())));
                }
            }
            if held && small(ui, t.tx("Voltar ao anterior", "Back to the previous one"), name).clicked() {
                want.push(Wish::Do(Act::Item("optimizer:powerPlanRestore".into())));
            }
        });
    }

    fn hags(&self, ui: &mut Ui, t: &I18n, want: &mut Vec<Wish>) {
        let st = HAGS.map(|id| self.all.get(id));
        let on = st.map(|s| s.is_some_and(|s| s.state == State::On));
        let name = t.tx("Agendamento pela placa de vídeo (HAGS)", "Hardware-accelerated GPU scheduling (HAGS)");
        let line = match self.hags_now {
            Some((false, _)) => t.tx("Esta placa de vídeo, ou o driver dela, não tem este recurso", "This graphics card, or its driver, does not have this feature"),
            Some((_, true)) => t.tx("Agora: ligado; muda ao reiniciar. A geração de quadros da DLSS precisa dele", "Now: on; changes after a restart. DLSS frame generation needs it"),
            Some(_) => t.tx("Agora: desligado; muda ao reiniciar. A geração de quadros da DLSS precisa dele", "Now: off; changes after a restart. DLSS frame generation needs it"),
            None => t.tx("A geração de quadros da DLSS precisa dele. Vale depois de reiniciar", "DLSS frame generation needs it. Takes effect after a restart"),
        };
        choice_row(ui, ("Cpu", P.violet, name, line), HAGS.iter().any(|id| self.on_it(id)), |ui| {
            for (n, text) in [(1, t.tx("Desligado", "Off")), (0, t.tx("Ligado", "On"))] {
                if ui::pick(ui, on[n], text).clicked() && !on[n] {
                    want.push(Wish::Do(Act::Item(HAGS[n].into())));
                }
            }
            // back to what was there, or to the value of a standard Windows
            let back = (0..2).find(|n| on[*n]).and_then(|n| match st[n] {
                Some(s) if s.ours => Some(Act::Undo(HAGS[n].into())),
                Some(s) if s.usual => Some(Act::Reset(HAGS[n].into())),
                _ => None,
            });
            if ui::pick(ui, on == [false, false] && st[0].is_some(), t.tx("Padrão", "Default")).clicked() && let Some(a) = back {
                want.push(Wish::Do(a));
            }
        });
    }

    /// The first versions wrote values that do not help in the global key of TCP/IP.
    fn old_tcp(&self, ui: &mut Ui, t: &I18n, want: &mut Vec<Wish>) {
        let (there, gone) = &self.old_tcp;
        if there.is_empty() && gone.is_empty() {
            return;
        }
        ui.add_space(4.0);
        let name = t.tx("Sobras de versões antigas do DarkHub", "Leftovers of old DarkHub versions");
        let line = if there.is_empty() { format!("{} {}", t.tx("Já removidos:", "Already removed:"), gone.join(", ")) } else { format!("{} {}", t.tx("Valores de TCP que não ajudam:", "TCP values that do not help:"), there.join(", ")) };
        group(ui, P.line, |ui| choice_row(ui, ("Archive", P.lime, name, &line), self.busy(|a| matches!(a, Act::OldTcp(_))), |ui| {
            if !there.is_empty() && small(ui, t.tx("Remover", "Remove"), name).on_hover_text(t.tx("Só saem os que têm exatamente o número que o DarkHub gravava", "Only those with exactly the number DarkHub wrote are removed")).clicked() {
                want.push(Wish::Do(Act::OldTcp(true)));
            }
            if !gone.is_empty() && small(ui, t.tx("Devolver", "Put back"), name).clicked() {
                want.push(Wish::Do(Act::OldTcp(false)));
            }
        }));
    }

    // ---- what DarkHub changed

    fn changed(&mut self, ui: &mut Ui, t: &I18n) {
        let l = self.applied.clone().unwrap_or_default();
        let idle = !self.busy(|_| true);
        let mut all = false;
        self.header(ui, t, t.tx("O que o DarkHub mudou", "What DarkHub changed"), t.tx("Cada um volta ao valor exato que tinha antes.", "Each one goes back to the exact value it had before."), |ui| {
            if !l.is_empty() {
                all = after(ui::act(ui, "Undo2", &mix(t.tx("Desfazer tudo ({n})", "Undo everything ({n})"), &[("n", &l.len().to_string())]), idle), t);
            }
        });
        if all {
            return self.ask_undo(t, l, t.tx("Desfazer tudo o que o DarkHub mudou?", "Undo everything DarkHub changed?").into());
        }
        if self.applied.is_none() {
            // when it could not be read, the header says so and has the way to try again
            if !self.load.died() {
                ui::waiting(ui, t, None, 4, 52.0);
            }
            return;
        }
        if l.is_empty() {
            return ui::empty(ui, "History", t.tx("Nada mudado", "Nothing changed"), t.tx("O que você ligar aparece aqui, com o valor de antes e o de agora.", "What you turn on shows up here, with the value before and now."), |ui| {
                if ui::button(ui, t.tx("Ver os ajustes", "See the tweaks"), true).clicked() {
                    self.view = View::Home;
                }
            });
        }
        let mut want = vec![];
        group(ui, P.line, |ui| for id in &l {
            let (icon, tint, line) = about::of(id).map_or_else(|| owner_look(id, t), |a| (a.icon, a.area.tint(), a.area.name(t)));
            let name = owner_name(id, t);
            let open = self.open.as_ref().is_some_and(|o| o.id == *id);
            let said = self.said.get(id).filter(|r| r.is_err()).map(|r| result(r, t));
            let r = ui::row(ui, id, &format!("{name}. {line}"), open, 52.0, |ui| {
                ui::at_right(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
                    let turn = motion::to(ui.ctx(), ui.scope_id().with("turn"), f32::from(u8::from(open)), motion::BASE);
                    ui::chevron(ui, r.center(), turn, P.muted);
                    ui.add_space(4.0);
                    if self.on_it(id) {
                        ui::spinner(ui);
                    } else if small(ui, t.tx("Desfazer", "Undo"), &name).clicked() {
                        want.push(Wish::Do(Act::Undo(id.clone())));
                    }
                });
                ui::glyph(ui, icon, tint, 34.0);
                ui.add_space(4.0);
                match said.as_ref().filter(|_| !open) {
                    Some((c, text)) => two(ui, &name, text, *c),
                    None => _ = ui::lines(ui, &name, line),
                }
            });
            if r.clicked() {
                want.push(Wish::Open(id.clone()));
            }
            if open {
                let inside = egui::Frame::new().inner_margin(Margin { left: 58, right: 20, top: 4, bottom: 12 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some((c, s)) = &said {
                        ui.add(egui::Label::new(RichText::new(s).size(12.5).color(*c)).wrap());
                        ui.add_space(4.0);
                    }
                    match self.open.as_ref().and_then(|o| o.lines.as_deref()) {
                        None => _ = ui::skeleton(ui, vec2(380.0, 16.0)),
                        Some(l) => changed(ui, t, id, l),
                    }
                });
                self.reveal(ui, r.rect.union(inside.response.rect));
            }
        });
        self.wishes(ui.ctx(), t, want);
    }

    // ---- a whole set

    /// Everything that will be turned on, before anything happens.
    fn plan(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(p) = &mut self.planned else { return };
        let cat = catalog();
        let (of, icon, tint, title, line): (Vec<&'static Item>, _, _, String, &str) = match p.scope {
            Scope::Essentials(a) => (essentials(cat, a, t).collect(), a.map_or("Zap", Area::icon), a.map_or(P.teal, Area::tint), t.tx("Ligar os essenciais", "Turn on the essentials").into(), t.tx("Seguros, bons para qualquer PC e com volta.", "Safe, good for any PC, and they can be undone.")),
            Scope::Profile(n) => {
                let p = &cat.profiles[n];
                let (icon, tint, name, line) = profile(&p.id, t);
                (of_profile(cat, p).collect(), icon, tint, mix(t.tx("Perfil {n}", "{n} profile"), &[("n", name)]), line)
            }
        };
        let left: Vec<&'static Item> = of.iter().filter(|i| missing(i, &self.all)).copied().collect();
        let once: Vec<&'static Item> = of.iter().filter(|i| i.action).copied().collect();
        let mine: Vec<String> = if matches!(p.scope, Scope::Profile(_)) { of.iter().filter(|i| self.all.get(&i.id).is_some_and(|s| s.ours)).map(|i| i.id.clone()).collect() } else { vec![] };
        let (careful, plain): (Vec<_>, Vec<_>) = left.iter().chain(&once).copied().partition(|i| kind(i, t) == Kind::Careful);
        let c = count(of.iter().copied(), &self.all);
        let lost = of.iter().filter(|i| matches!(control(i, self.all.get(&i.id)), Control::Unknown(_) | Control::Reading)).count();
        // the number of the tile that opened it, in words
        let line = if c.blank() || matches!(p.scope, Scope::Essentials(_)) { line.to_string() } else { format!("{}  ·  {line}", Count { lost: 0, ..c }.text(t)) };
        let checking = c.unread > 0 && self.load.running();
        // what costs something, and what runs once, only with a mark from the person
        let start = |i: &Item| !i.action && kind(i, t) != Kind::Careful;
        let (mut go, mut undo, mut close) = (None, false, false);
        let m = ui::modal(ctx, Id::unique("optimizer-plan")).show(ctx, |ui| {
            ui.set_width(620.0f32.min(ctx.content_rect().width() - 60.0));
            ui.horizontal(|ui| {
                ui::glyph(ui, icon, tint, 46.0);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(&title).font(theme::display(18.0)).color(P.strong));
                    ui.label(RichText::new(&line).size(12.5).color(P.muted));
                });
            });
            ui.add_space(8.0);
            if checking {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(RichText::new(t.tx("Conferindo o que já está ligado", "Checking what is already on")).size(12.5).color(P.soft));
                });
            } else if lost > 0 {
                ui.label(RichText::new(many(lost, t.tx("{n} ajuste não deu para ler e ficou de fora", "{n} tweak could not be read and was left out"), t.tx("{n} ajustes não deram para ler e ficaram de fora", "{n} tweaks could not be read and were left out"))).size(12.5).color(P.warn));
            } else if left.is_empty() {
                ui.label(RichText::new(if once.is_empty() { t.tx("Tudo já está ligado.", "Everything is already on.") } else { t.tx("Os ajustes deste perfil já estão ligados.", "The tweaks of this profile are already on.") }).color(P.soft));
            }
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 236.0).max(160.0)).auto_shrink([false, true]).show(ui, |ui| {
                ui.set_width(ui.available_width() - 8.0);
                let (now, runs): (Vec<_>, Vec<_>) = plain.iter().copied().partition(|i| !i.action);
                for (l, name) in [(now, ""), (runs, t.tx("Também dá para fazer agora, uma vez", "You can also do this now, once"))] {
                    if l.is_empty() {
                        continue;
                    }
                    if !name.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(name).font(theme::medium(12.5)).color(P.soft));
                    }
                    ui::grid(ui, 270.0, l.len(), |ui, n| {
                        let i = l[n];
                        ui.set_height(26.0);
                        let v = p.picked.entry(i.id.as_str()).or_insert_with(|| start(i));
                        tick(ui, t, i, v);
                    });
                }
                if !careful.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::new().fill(P.bad.gamma_multiply(0.06)).stroke(egui::Stroke::new(1.0, P.bad.gamma_multiply(0.4))).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui::icon(ui, "AlertTriangle", 15.0, P.bad);
                            ui.label(RichText::new(t.tx("Com cuidado: marque só o que você quer mesmo", "With care: mark only what you really want")).font(theme::medium(12.5)).color(P.text));
                        });
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for i in &careful {
                            ui.add_space(8.0);
                            let v = p.picked.entry(i.id.as_str()).or_insert_with(|| start(i));
                            tick(ui, t, i, v);
                            let text = i.warning(t);
                            egui::Frame::new().inner_margin(Margin { left: 25, ..Margin::ZERO }).show(ui, |ui| ui.add(egui::Label::new(RichText::new(if text.is_empty() { i.desc(t) } else { text }).size(12.0).color(P.muted)).wrap()));
                        }
                    });
                }
            });
            ui.add_space(10.0);
            let picked: Vec<&Item> = left.iter().chain(&once).copied().filter(|i| p.picked.get(i.id.as_str()).copied().unwrap_or(false)).collect();
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                ui::at_right(ui, |ui| {
                    if ui::go(ui, "Zap", &many(picked.len(), t.tx("Ligar {n}", "Turn on {n}"), t.tx("Ligar {n}", "Turn on {n}")), !picked.is_empty()).clicked() {
                        go = Some(picked.iter().map(|i| Act::Item(i.id.clone())).collect::<Vec<_>>());
                    }
                    close = ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked();
                    if !mine.is_empty() {
                        undo = ui::act(ui, "Undo2", &mix(t.tx("Desfazer {n} deste perfil", "Undo {n} of this profile"), &[("n", &mine.len().to_string())]), true).clicked();
                    }
                });
                let boots = picked.iter().filter(|i| i.reboot).count();
                if boots > 0 {
                    ui.add(egui::Label::new(RichText::new(many(boots, t.tx("{n} vale depois de reiniciar", "{n} needs a restart"), t.tx("{n} valem depois de reiniciar", "{n} need a restart"))).size(12.0).color(P.muted)).truncate());
                }
            });
        });
        close |= m.should_close();
        if let Some(acts) = go {
            self.planned = None;
            self.push(ctx, acts);
        } else if undo {
            self.planned = None;
            self.ask_undo(t, mine, format!("{}: {title}?", t.tx("Desfazer", "Undo")));
        } else if close {
            self.planned = None;
        }
    }

    // ---- how it goes

    /// The round in few words; for one task alone, how it ended; whether all went well, and how many did not work.
    fn summary(&self, t: &I18n) -> (String, String, Color32, usize) {
        let mut l = self.tasks.iter().filter_map(|k| if let Step::Done(r) = &k.step { Some((&k.act, r)) } else { None });
        let bad = l.clone().filter(|(_, r)| matches!(r, Err(_) | Ok(Note::Partly(_)))).count();
        let good = l.clone().count() - bad;
        let skipped = self.tasks.iter().filter(|k| k.step == Step::Skipped).count();
        if self.tasks.len() == 1 && let Some((a, r)) = l.next() {
            let (c, text) = result(r, t);
            return (a.name(t), text, c, bad);
        }
        let back = l.clone().all(|(a, _)| matches!(a, Act::Undo(_)));
        let mut s = if back { many(good, t.tx("{n} ajuste desfeito", "{n} tweak undone"), t.tx("{n} ajustes desfeitos", "{n} tweaks undone")) } else { many(good, t.tx("{n} ajuste feito", "{n} tweak done"), t.tx("{n} ajustes feitos", "{n} tweaks done")) };
        if skipped > 0 {
            s += &format!(", {}", many(skipped, t.tx("{n} ficou como estava", "{n} left as it was"), t.tx("{n} ficaram como estavam", "{n} left as they were")));
        }
        if bad > 0 {
            s += &format!(", {}", many(bad, t.tx("{n} não deu certo", "{n} did not work"), t.tx("{n} não deram certo", "{n} did not work")));
        }
        (s, String::new(), if bad > 0 { P.warn } else { P.ok }, bad)
    }

    /// At the bottom while a round is going on, when it ends, and while something still waits for a restart.
    fn dock(&mut self, ui: &mut Ui, t: &I18n) {
        let going = self.tasks.iter().any(Task::open);
        // one tweak alone shows how it goes on its own line
        let round = self.tasks.len() > 1 || self.tasks.first().is_some_and(|k| match &k.step {
            Step::Done(Err(_)) => k.act.item().is_none_or(|id| catalog().get(id).is_some_and(|i| i.action)),
            _ => k.act.item().is_none(),
        });
        let need = self.queue.as_ref().map_or(Need::Nothing, Queue::need);
        let need = if going || self.later { Need::Nothing } else { need };
        let result = round && !going && !self.seen;
        if !(round && going || result || need != Need::Nothing) {
            return;
        }
        let waiting = self.tasks.iter().filter(|k| k.step == Step::Waiting).count();
        let now = self.tasks.iter().find(|k| k.step == Step::Working);
        let hand = now.is_some_and(|k| matches!(k.act, Act::Uninstall(_)));
        let (mut stop, mut close, mut see, mut act, mut leave) = (false, false, false, None, None);
        ui::dock(ui, "round", |ui| {
            if going {
                ui::at_right(ui, |ui| {
                    if hand {
                        if ui::act(ui, "X", t.tx("Parar de esperar", "Stop waiting"), true).clicked() {
                            GIVE_UP.store(true, Relaxed);
                        }
                    } else if waiting > 0 {
                        stop = ui::act(ui, "StopFill", t.tx("Parar", "Stop"), true).on_hover_text(t.tx("O que está sendo feito termina; os outros não começam", "What is being done ends; the others do not begin")).clicked();
                    }
                });
                ui::spinner(ui);
                ui.add_space(6.0);
                let (done, of) = (self.tasks.iter().filter(|k| !k.open()).count(), self.tasks.len());
                let name = now.or(self.tasks.iter().find(|k| k.open())).map_or(String::new(), |k| k.act.name(t));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let line = if hand { t.tx("Termine na janela do desinstalador", "Finish in the window of the uninstaller").to_string() } else if of > 1 { format!("{} {} {of}", (done + 1).min(of), t.tx("de", "of")) } else { t.tx("Um momento", "One moment").into() };
                    ui.horizontal(|ui| {
                        ui.add_space(0.0);
                        ui.label(RichText::new(line).font(theme::medium(12.5)).color(P.muted));
                        ui.add(egui::Label::new(RichText::new(name).font(theme::medium(13.0)).color(P.strong)).truncate());
                    });
                    if of > 1 {
                        let wide = ui.available_width();
                        ui::bar(ui, done as f32 / of as f32, P.corona, wide);
                    }
                });
                return;
            }
            let (title, text, color, bad) = if result { self.summary(t) } else { (String::new(), String::new(), P.warn, 0) };
            ui::at_right(ui, |ui| {
                if ui::icon_button(ui, "X", t.tx("Depois", "Later")).clicked() {
                    close = true;
                }
                match need {
                    Need::Nothing => {}
                    Need::Explorer => if ui::act(ui, "RefreshCw", t.tx("Reiniciar o Explorador", "Restart Explorer"), true).on_hover_text(t.tx("Fecha as janelas de pastas abertas. Sem isso, aparece quando você sair e entrar no Windows.", "Closes open folder windows. Without it, the change shows once you sign out and in.")).clicked() {
                        act = Some(Act::Explorer);
                    },
                    Need::SignIn => if ui::act(ui, "LogOut", t.tx("Sair do Windows", "Sign out"), true).clicked() {
                        leave = Some(false);
                    },
                    Need::Restart => if ui::act(ui, "Power", t.tx("Reiniciar o Windows", "Restart Windows"), true).clicked() {
                        leave = Some(true);
                    },
                }
                if bad > 0 {
                    see = ui::button(ui, t.tx("Ver o que houve", "See what happened"), true).clicked();
                }
            });
            ui::icon(ui, if color == P.ok { "CheckCircle" } else { "AlertTriangle" }, 20.0, color);
            ui.add_space(4.0);
            let more = match need {
                Need::Nothing => "",
                Need::Explorer => t.tx("Aparece quando o Explorador reiniciar", "Shows once Explorer restarts"),
                Need::SignIn => t.tx("Uma parte aparece depois de sair e entrar no Windows", "Part of it shows after signing out and in"),
                Need::Restart => t.tx("Uma parte só vale depois de reiniciar o Windows", "Part of it only takes effect after restarting Windows"),
            };
            if title.is_empty() {
                ui::lines(ui, more, "");
            } else if text.is_empty() || color == P.ok && need != Need::Nothing {
                ui::lines(ui, &title, more);
            } else {
                two(ui, &title, &text, if color == P.ok { P.muted } else { color });
            }
        });
        if stop && let Some(q) = &self.queue {
            q.stop();
        }
        if close {
            (self.seen, self.later) = (true, true);
        }
        self.report |= see;
        self.leave = self.leave.or(leave);
        if let Some(a) = act {
            self.push(ui.ctx(), vec![a]);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, t: &I18n) {
        // never in the place of another one: the click for that one would answer this
        if !self.asking() && !self.next.is_empty() {
            self.ask = Some(self.next.remove(0));
        }
        if let Some(a) = &self.ask
            && let Some(yes) = ui::confirm(ctx, t, "optimizer-ask", &a.question, &a.text, &a.go)
        {
            let acts = self.ask.take().map(|a| a.acts).unwrap_or_default();
            if yes {
                self.push(ctx, acts);
            }
        }
        if let Some(restart) = self.leave {
            let (q, go) = if restart { (t.tx("Reiniciar o Windows agora?", "Restart Windows now?"), t.tx("Reiniciar", "Restart")) } else { (t.tx("Sair do Windows agora?", "Sign out now?"), t.tx("Sair", "Sign out")) };
            if let Some(yes) = ui::confirm(ctx, t, "optimizer-leave", q, t.tx("Salve o que estiver aberto antes: os programas vão fechar.", "Save what is open first: the programs will close."), go) {
                self.leave = None;
                if yes {
                    // a shutdown set for later would make Windows refuse this one
                    if restart {
                        let _ = proc::hidden(win::system32("shutdown.exe")).arg("/a").status();
                    }
                    let mut c = proc::hidden(win::system32("shutdown.exe"));
                    if restart { c.args(["/r", "/t", "0"]) } else { c.arg("/l") };
                    let _ = c.spawn();
                }
            }
        }
        self.plan(ctx, t);
        if self.report {
            let mut close = false;
            let m = ui::modal(ctx, Id::unique("optimizer-report")).show(ctx, |ui| {
                ui.set_width(560.0);
                ui::section(ui, t.tx("Como foi", "How it went"));
                egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 260.0).max(160.0)).auto_shrink([false, true]).show(ui, |ui| for k in &self.tasks {
                    let (c, text) = match &k.step {
                        Step::Done(r) => result(r, t),
                        _ => (P.muted, t.tx("Não começou", "Did not begin").into()),
                    };
                    ui.horizontal_top(|ui| {
                        ui::icon(ui, if c == P.ok { "Check" } else if c == P.muted { "Minus" } else { "AlertTriangle" }, 14.0, c);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(k.act.name(t)).font(theme::medium(13.0)).color(P.text));
                            if c != P.ok {
                                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(c)).wrap());
                            }
                        });
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    ui::at_right(ui, |ui| close = ui::button(ui, t.tx("Fechar", "Close"), true).clicked());
                });
            });
            self.report = !(close || m.should_close());
        }
    }
}

/// How something that is not a tweak looks in the list of changes.
fn owner_look<'a>(id: &str, t: &'a I18n) -> (&'static str, Color32, &'a str) {
    let k = match id {
        "dns" => Tool::Dns,
        DEFENDER => Tool::Defender,
        _ if id.starts_with("gpu:") || HAGS.contains(&id) => Tool::Gpus,
        _ => Tool::Windows,
    };
    (k.icon(), k.tint(), if HAGS.contains(&id) { Area::Graphics.name(t) } else { k.name(t) })
}

/// Icon, name and line at the left, a few options at the right (the last one first), or a spinner.
fn choice_row(ui: &mut Ui, (icon, tint, name, line): (&'static str, Color32, &str, &str), busy: bool, options: impl FnOnce(&mut Ui)) {
    self::line(ui, name, 56.0, |ui| {
        ui::at_right(ui, |ui| if busy { drop(ui::spinner(ui)) } else { options(ui) });
        ui::glyph(ui, icon, tint, 34.0);
        ui.add_space(4.0);
        ui::lines(ui, name, line);
    });
}

/// A tweak in a set: its mark, icon and name; what it gives is behind the mouse.
fn tick(ui: &mut Ui, t: &I18n, i: &Item, on: &mut bool) {
    let Some(a) = about::of(&i.id) else { return };
    let name = a.name(t);
    ui.horizontal(|ui| {
        ui::check(ui, on, name).on_hover_text(a.gain(t));
        risk(ui, t, i, kind(i, t) == Kind::Careful);
    });
}

/// A few names, and how many more.
pub fn names(l: &[String], t: &I18n) -> String {
    const MAX: usize = 14;
    let mut s: Vec<String> = l.iter().take(MAX).map(|n| format!("·  {n}")).collect();
    if l.len() > MAX {
        s.push(mix(t.tx("e mais {n}", "and {n} more"), &[("n", &(l.len() - MAX).to_string())]));
    }
    s.join("\n")
}

impl Page for OptimizerPage {
    /// For the opening page of the section: how many of the essentials are on, in one card. It only opens the Optimizer.
    fn widget(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        // shown on its own, nobody tells it that Windows may have changed
        if !self.load.running() && !self.tasks.iter().any(Task::open) && self.fresh.is_none_or(|f| f.elapsed() > Duration::from_secs(300)) {
            self.read(ui.ctx());
        }
        self.poll(&ui.ctx().clone(), t);
        let c = count(essentials(catalog(), None, t), &self.all);
        let left = essentials(catalog(), None, t).filter(|i| missing(i, &self.all)).count();
        let known = !c.blank() && (left > 0 || c.unread == 0);
        let title = t.tx("Ajustes essenciais do Windows", "Essential Windows tweaks");
        let line = if !known {
            if self.load.died() { t.tx("Não deu para conferir", "Could not be checked") } else { t.tx("Conferindo este PC...", "Checking this PC...") }.to_string()
        } else if left == 0 {
            t.tx("Todos ligados", "All of them on").into()
        } else {
            many(left, t.tx("Falta {n} ajuste", "{n} tweak missing"), t.tx("Faltam {n} ajustes", "{n} tweaks missing"))
        };
        let (mut see, tint) = (false, if known && left == 0 { P.ok } else { P.corona });
        let resp = motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {line}")));
            if !ui.is_rect_visible(r) {
                return resp;
            }
            let hot = ui::surface(ui, r, &resp, tint, false);
            let at = Rect::from_center_size(pos2(r.left() + 53.0, r.center().y), Vec2::splat(72.0));
            let text = if known { format!("{}/{}", c.on, c.of) } else { String::new() };
            ui::ring(&mut ui.new_child(UiBuilder::new().id_salt("ring").max_rect(at)), 72.0, known.then(|| c.share()), tint, title, &text);
            let x = at.right() + 16.0;
            let wide = r.right() - 14.0 - x;
            let a = ui::text_in(ui, title, FontId::proportional(12.0), ui::quiet(hot), wide, 1);
            let b = ui::text_in(ui, &line, theme::display(17.0), P.strong, wide, 1);
            let button = if known && left > 0 { 34.0 } else { 0.0 };
            let y = r.center().y - (a.size().y + 2.0 + b.size().y + button) / 2.0;
            let below = y + a.size().y + 2.0;
            let end = below + b.size().y + 8.0;
            ui.painter().galley(pos2(x, y), a, P.text);
            ui.painter().galley(pos2(x, below), b, P.text);
            if button > 0.0 {
                let mut ui = ui.new_child(UiBuilder::new().id_salt("see").max_rect(Rect::from_min_size(pos2(x, end), vec2(wide, 26.0))).layout(Layout::left_to_right(Align::Center)));
                see = small(&mut ui, t.tx("Ver o que falta", "See what is missing"), title).clicked();
            }
            resp
        });
        if see || resp.clicked() {
            nav::go_to(cx, "optimizer", if see { "essentials" } else { "" });
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if !std::mem::replace(&mut self.shown, true) && !self.tasks.iter().any(Task::open) {
            self.read(&ctx);
        }
        self.poll(&ctx, t);
        if self.view != View::Home && !self.asking() && goes_back(ui) {
            self.view = View::Home;
        }
        let view = self.view;
        if std::mem::replace(&mut self.drawn, view) != view {
            self.query.clear();
            self.open = None;
            to_top(ui);
        }
        if let Some(id) = self.wanted.take() {
            self.open = None;
            self.unfold(id);
        }
        let n = match view {
            View::Home => 0,
            View::Changed => 1,
            View::Advanced => 19,
            View::Area(a) => 2 + Area::ALL.iter().position(|x| *x == a).unwrap_or(0),
            View::Tool(k) => 20 + Tool::ALL.iter().position(|x| *x == k).unwrap_or(0),
        };
        ui.multiply_opacity(motion::changed(&ctx, Id::unique("optimizer-view"), n));
        // inside, the header takes the icon and the hue of the place
        let look = match view {
            View::Home => None,
            View::Changed => Some(("History", P.corona)),
            View::Advanced => Some(deep_look()),
            View::Area(a) => Some((a.icon(), a.tint())),
            View::Tool(k) => Some((k.icon(), k.tint())),
        };
        if let Some((icon, tint)) = look {
            ui::set_here(&ctx, ui::Here { icon, tint, ..ui::here(&ctx) });
        }
        match view {
            View::Home => self.home(ui, cx),
            View::Area(a) => self.area(ui, cx, a),
            View::Advanced => self.advanced(ui, cx),
            View::Changed => self.changed(ui, t),
            View::Tool(k) => self.tool(ui, cx, k),
        }
        if let Some(o) = &mut self.open {
            o.fresh &= o.lines.is_none();
        }
        self.dock(ui, t);
        self.dialogs(&ctx, t);
    }

    fn hidden(&mut self, _: &mut Cx) {
        self.shown = false; // Windows can change meanwhile
        self.tools.stale();
        // what was read here is old when somebody comes back; how a round that is still going on ends is not
        self.said.clear();
        self.seen |= !self.tasks.iter().any(Task::open);
    }

    /// An area, a tool, "advanced", "changed", the id of a tweak (its line opens), "essentials" or a profile ("profile-gaming").
    fn open_tab(&mut self, tab: &str) {
        self.view = if let Some(a) = Area::ALL.into_iter().find(|a| a.id() == tab) {
            View::Area(a)
        } else if let Some(k) = Tool::ALL.into_iter().find(|k| k.ids().contains(&tab)) {
            View::Tool(k)
        } else if let Some(a) = about::of(tab) {
            self.wanted = Some(tab.into());
            View::Area(a.area)
        } else if tab == "advanced" {
            View::Advanced
        } else if tab == "changed" {
            View::Changed
        } else {
            let profile = tab.strip_prefix("profile-").and_then(|id| catalog().profiles.iter().position(|p| p.id == id)).map(Scope::Profile);
            self.planned = profile.or((tab == "essentials").then_some(Scope::Essentials(None))).map(|scope| Plan { scope, picked: HashMap::new() });
            View::Home
        };
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let q = self.queue.as_ref()?;
        if let Some((done, of)) = q.progress() {
            return Some((if of > 1 { format!("{} {} {of}", (done + 1).min(of), t.tx("de", "of")) } else { t.tx("Trabalhando", "Working").into() }, P.corona));
        }
        (q.need() == Need::Restart).then(|| (t.tx("Falta reiniciar", "Restart needed").into(), P.warn))
    }

    /// What is being done ends (a tweak half way goes back at the next start by its record); nothing new begins.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.queue.take().map(|q| Box::new(move || q.end()) as Box<dyn FnOnce() + Send>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Dir, Fake};
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::OnceLock;
    use std::time::Duration;

    /// The page on a pretend Windows.
    fn harness(page: OptimizerPage, lang: Lang) -> Harness<'static, OptimizerPage> {
        let t = I18n::new(lang);
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut ready = false;
        Harness::builder().with_size(vec2(1100.0, 1400.0)).build_ui_state(move |ui, page: &mut OptimizerPage| {
            if !ready {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
                ready = true;
            }
            egui::ScrollArea::vertical().show(ui, |ui| page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None }));
        }, page)
    }
    fn wait(h: &mut Harness<OptimizerPage>, what: &str, done: impl Fn(&Harness<OptimizerPage>) -> bool) {
        for _ in 0..400 {
            h.step();
            if done(h) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let p = h.state();
        panic!("never happened: {what}. {:?} {:?} {:?} {:?}", p.applied, p.said, p.tasks.iter().map(|k| (k.n, &k.act)).collect::<Vec<_>>(), p.ask.as_ref().map(|a| &a.question));
    }

    fn click(h: &mut Harness<OptimizerPage>, label: &str) {
        // what just appeared fades in, and cannot be clicked before it is seen
        for _ in 0..4 {
            h.step();
        }
        h.get_by_label(label).click();
        h.step();
    }

    /// Search, switch on, see it among the changes, undo, and everything is as before. What costs something, and a whole set,
    /// say what they will do first, and "Cancel" does nothing.
    #[test]
    fn apply_and_undo_through_the_screen() {
        static ENGINE: OnceLock<&'static Engine> = OnceLock::new();
        let dir = Dir::new("page");
        let f = Fake::new(26100);
        assert!(ENGINE.set(Box::leak(Box::new(dir.engine(&f)))).is_ok());
        let e = *ENGINE.get().unwrap();
        let before = f.w.lock().unwrap().clone();
        let same = || *f.w.lock().unwrap() == before;
        let mut h = harness(OptimizerPage { source: Source(|| ENGINE.get().unwrap()), ..Default::default() }, Lang::Pt);
        wait(&mut h, "the states", |h| !h.state().load.running() && h.query_by_label_contains("que faltam").is_some());

        let id = "tweak:showFileExtensions";
        let name = about::of(id).unwrap().name(&I18n::new(Lang::Pt));
        h.state_mut().query = name.into();
        wait(&mut h, "the switch", |h| h.query_by_label(name).is_some());
        click(&mut h, name);
        wait(&mut h, "it is on", |h| h.state().applied.as_deref() == Some(&[id.to_string()]));
        assert!(!same() && e.holds(id));
        h.state_mut().view = View::Changed;
        let undo = format!("Desfazer: {name}");
        wait(&mut h, "the way back", |h| h.query_by_label(&undo).is_some());
        click(&mut h, &undo);
        wait(&mut h, "it is off", |h| h.state().applied.as_deref() == Some(&[]));
        assert!(same());

        h.state_mut().view = View::Home;
        wait(&mut h, "the opening view", |h| !h.state().load.running() && h.query_by_label_contains("que faltam").is_some());
        let left = essentials(catalog(), None, &I18n::new(Lang::Pt)).filter(|i| missing(i, &h.state().all)).count();
        assert!(left > 20);
        click(&mut h, &format!("Ligar os {left} que faltam"));
        wait(&mut h, "what it will do", |h| h.query_by_label("Cancelar").is_some());
        click(&mut h, "Cancelar");
        wait(&mut h, "it closed", |h| h.state().planned.is_none());
        assert!(same() && h.state().tasks.iter().all(|k| !k.open()));

        let risky = about::of("optimizer:disableCoreIsolation").unwrap().name(&I18n::new(Lang::Pt));
        h.state_mut().query = risky.into();
        wait(&mut h, "the risky one", |h| h.query_by_label(risky).is_some());
        click(&mut h, risky);
        wait(&mut h, "it asks", |h| h.state().ask.is_some());
        click(&mut h, "Cancelar");
        wait(&mut h, "it closed", |h| h.state().ask.is_none());
        assert!(same());
    }

    /// Escape and the side button of the mouse leave a view, a question first; a word that is nowhere says so; and undoing
    /// everything leaves Windows as it was, with a choice of the person's own among the values.
    #[test]
    fn back_a_strange_word_and_undo_everything() {
        static ENGINE: OnceLock<&'static Engine> = OnceLock::new();
        let dir = Dir::new("back");
        let f = Fake::new(26100);
        f.put(r"HKCU\Control Panel\Desktop", "MenuShowDelay", crate::latency::sz("250"));
        let before = f.w.lock().unwrap().clone();
        assert!(ENGINE.set(Box::leak(Box::new(dir.engine(&f)))).is_ok());
        for id in ["tweak:fasterMenus", "tweak:showFileExtensions"] {
            ENGINE.get().unwrap().apply(id).unwrap();
        }
        let mut h = harness(OptimizerPage { source: Source(|| ENGINE.get().unwrap()), ..Default::default() }, Lang::Pt);
        h.step();
        wait(&mut h, "the states", |h| !h.state().load.running());
        h.state_mut().open_tab("network");
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        wait(&mut h, "home by the key", |h| h.state().view == View::Home);
        h.state_mut().open_tab("dns");
        h.run_steps(3);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: egui::pos2(500.0, 700.0), button: egui::PointerButton::Extra1, pressed, modifiers: Default::default() });
            h.run_steps(2);
        }
        wait(&mut h, "home by the mouse", |h| h.state().view == View::Home);
        h.state_mut().query = "zzxq".into();
        wait(&mut h, "nothing found", |h| h.query_by_label_contains("Nada com esse nome").is_some());
        h.state_mut().query.clear();
        wait(&mut h, "the button", |h| h.query_by_label("Desfazer tudo (2)").is_some());
        click(&mut h, "Desfazer tudo (2)");
        wait(&mut h, "it asks", |h| h.state().ask.is_some());
        h.key_press(egui::Key::Escape);
        wait(&mut h, "no", |h| h.state().ask.is_none());
        assert_eq!(ENGINE.get().unwrap().applied().len(), 2);
        click(&mut h, "Desfazer tudo (2)");
        wait(&mut h, "it asks again", |h| h.state().ask.is_some());
        click(&mut h, "Desfazer 2");
        wait(&mut h, "all undone", |h| h.state().applied.as_deref() == Some(&[]));
        assert_eq!(*f.w.lock().unwrap(), before);
    }

    /// Every view, at once and again with everything read, in both languages: nothing fails and each has its name on top.
    #[test]
    fn every_view_draws() {
        static ENGINE: OnceLock<&'static Engine> = OnceLock::new();
        let dir = Dir::new("views");
        let f = Fake::new(26100);
        assert!(ENGINE.set(Box::leak(Box::new(dir.engine(&f)))).is_ok());
        ENGINE.get().unwrap().apply("tweak:showFileExtensions").unwrap();
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let mut h = harness(OptimizerPage { source: Source(|| ENGINE.get().unwrap()), ..Default::default() }, lang);
            h.step();
            wait(&mut h, "the states", |h| !h.state().load.running());
            for a in Area::ALL {
                h.state_mut().open_tab(a.id());
                h.step();
                h.step();
                assert!(h.query_all_by_label_contains(a.name(&t)).next().is_some(), "{a:?}");
            }
            for tab in ["changed", "advanced", "essentials", "profile-gaming", "profile-advanced", "tweak:disableIPv6", "programs", "gpus"] {
                h.state_mut().open_tab(tab);
                for _ in 0..3 {
                    h.step();
                }
                h.state_mut().planned = None;
            }
            assert!(h.state().view == View::Tool(Tool::Gpus));
            // a link to one tweak opens its line and brings it into view, whole
            h.set_size(vec2(1100.0, 420.0));
            h.state_mut().open_tab("tweak:disableIPv6");
            let last = t.tx("Nome técnico:", "Technical name:");
            wait(&mut h, "the line that a link opened", |h| h.query_by_label_contains(last).is_some_and(|n| n.rect().top() > 24.0 && n.rect().bottom() < 420.0) && h.state().open.as_ref().is_some_and(|o| !o.fresh));
        }
    }

    /// Opened with the password of an administrator: the page says whose settings change, and how to undo them later.
    #[test]
    fn another_account_is_told() {
        for (lang, what) in [(Lang::Pt, "senha de outra conta"), (Lang::En, "password of another account")] {
            for other in [false, true] {
                let mut h = harness(OptimizerPage { shown: true, fresh: Some(Instant::now()), applied: Some(vec![]), flags: [false, false, false, false, other], ..Default::default() }, lang);
                h.run_steps(3);
                assert_eq!(h.query_all_by_label_contains(what).count() > 0, other);
            }
        }
    }

    /// The card for the opening page of the section: as tall before the answer as after it, whole in the narrowest window, and
    /// its button only opens the list.
    #[test]
    fn the_card_for_the_section_does_not_jump() {
        static ENGINE: OnceLock<&'static Engine> = OnceLock::new();
        let dir = Dir::new("widget");
        let f = Fake::new(26100);
        assert!(ENGINE.set(Box::leak(Box::new(dir.engine(&f)))).is_ok());
        let before = f.w.lock().unwrap().clone();
        for (lang, wide) in [(Lang::Pt, 300.0), (Lang::En, 300.0), (Lang::Pt, 480.0)] {
            let (t, sensors) = (I18n::new(lang), dh_core::sensors::Sensors::still(Default::default(), Default::default()));
            let gone = Arc::new(Mutex::new((0.0f32, None)));
            let (out, mut ready) = (gone.clone(), false);
            let mut h = Harness::builder().with_size(vec2(wide, 300.0)).build_ui_state(move |ui, p: &mut OptimizerPage| {
                if !std::mem::replace(&mut ready, true) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                    return; // the fonts come with the next frame
                }
                let mut go = None;
                let top = ui.cursor().top();
                p.widget(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut go });
                let mut o = out.lock().unwrap();
                assert!(o.0 == 0.0 || o.0 == ui.min_rect().bottom() - top);
                *o = (ui.min_rect().bottom() - top, o.1.or(go));
            }, OptimizerPage { source: Source(|| ENGINE.get().unwrap()), ..Default::default() });
            let see = if lang == Lang::Pt { "Ver o que falta: Ajustes essenciais do Windows" } else { "See what is missing: Essential Windows tweaks" };
            wait(&mut h, "the count", |h| h.query_by_label(see).is_some());
            let r = h.get_by_label(see).rect();
            assert!(r.right() < wide && gone.lock().unwrap().0 == 118.0, "{r:?}");
            click(&mut h, see);
            h.step();
            assert_eq!(gone.lock().unwrap().1, Some("optimizer"));
            assert!(h.state().tasks.is_empty() && *f.w.lock().unwrap() == before);
        }
    }

    /// In the smallest window and in the usual one, in both languages, nothing on the tiles is cut,
    /// and the small ones keep to two rows, so that they line up.
    #[test]
    fn every_tile_has_room_for_its_words() {
        // what a tile gets at 1366 (five in a line) and at 960 (four)
        const REAL: f32 = 197.0;
        let mut frames = 0;
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = seen.clone();
        let mut h = Harness::builder().build_ui(move |ui| {
            if frames == 0 {
                theme::install(ui.ctx());
            }
            frames += 1;
            if frames < 3 {
                return; // the fonts come with the next frame
            }
            for lang in [Lang::Pt, Lang::En] {
                let t = I18n::new(lang);
                let fits = |name: &str, line: &str, tall: f32, wide: f32| {
                    let c = Card { icon: "Zap", tint: P.teal, share: None, name, line, tone: P.muted, mark: None, busy: false, tall };
                    let words = c.words(ui, wide, P.muted);
                    assert!(words.iter().all(|g| !g.elided), "{name}: {line}");
                    n.fetch_add(1, Relaxed);
                    words.iter().map(|g| g.rows.len()).sum::<usize>()
                };
                for p in &catalog().profiles {
                    let (_, _, name, line) = profile(&p.id, &t);
                    fits(name, line, 126.0, 150.0);
                    fits(name, line, 112.0, (1000.0 - 40.0) / 5.0);
                }
                let most = Count { on: 28, of: 28, unread: 0, lost: 0 }.text(&t);
                for a in Area::ALL {
                    fits(a.name(&t), &most, 68.0, TILE);
                    for line in nothing(&t) {
                        fits(a.name(&t), line, 68.0, TILE);
                    }
                }
                for k in Tool::HOME {
                    fits(k.name(&t), k.line(&t), 58.0, TILE);
                    assert_eq!(fits(k.name(&t), k.line(&t), 58.0, REAL), 2, "{}", k.line(&t));
                }
                fits(nav::name(&t, "tuning"), nav::about(&t, "tuning"), 58.0, 230.0);
                for (act, _, _, name, line) in quick(&t) {
                    fits(name, line, 58.0, TILE);
                    assert_eq!(fits(name, line, 58.0, REAL), 2, "{line}");
                    if act.item().is_some() {
                        for r in [Note::Done, Note::Freed(1_234_567_890), Note::Freed(0), Note::Ram(9, 1_234_567_890), Note::Ram(0, 0)] {
                            fits(name, &result(&Ok(r), &t).1, 58.0, TILE);
                        }
                    }
                }
            }
        });
        for _ in 0..4 {
            h.step();
        }
        assert!(seen.load(Relaxed) > 100);
    }

    /// Whatever the state of a tweak is, its name and what it gives are whole in the smallest window, in both languages.
    #[test]
    fn every_line_has_room_for_its_words() {
        use crate::engine::Status;
        let dir = Dir::new("room");
        let e = dir.engine(&Fake::new(26100));
        let facts = e.sys.facts();
        let listed: Vec<&'static Item> = catalog().listed().filter(|i| !i.action && !is_plan(&i.id)).collect();
        // the ones that are on because another one is
        let mut through = vec![];
        for o in &listed {
            if e.apply(&o.id).is_ok() {
                through.extend(e.status_for(&listed, &facts, false).into_iter().filter(|(id, s)| s.by.is_some() && *id != o.id));
                e.undo(&o.id).unwrap();
            }
        }
        assert!(!through.is_empty());
        let plain = |state: State, ours| Status { state, ours, by: None, usual: true };
        let mut cases: Vec<All> = [plain(State::Off, false), plain(State::Off, true), plain(State::On, false), plain(State::Partial(10, 12), true), plain(State::Unknown("x".into()), false)].into_iter()
            .map(|s| listed.iter().map(|i| (i.id.clone(), s.clone())).collect()).collect();
        for (id, s) in through {
            match cases.iter_mut().skip(5).find(|c| !c.contains_key(&id)) {
                Some(c) => _ = c.insert(id, s),
                None => cases.push(HashMap::from([(id, s)])),
            }
        }
        let mut cut = std::collections::BTreeSet::new();
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let mut h = harness(OptimizerPage { shown: true, applied: Some(vec![]), ..Default::default() }, lang);
            h.set_size(vec2(820.0, 3000.0));
            for case in &cases {
                h.state_mut().all.clone_from(case);
                for a in Area::ALL {
                    h.state_mut().view = View::Area(a);
                    h.run_steps(3);
                    for i in listed.iter().filter(|i| case.contains_key(&i.id)) {
                        let x = about::of(&i.id).unwrap();
                        if x.area != a {
                            continue;
                        }
                        let (name, gain) = (x.name(&t), x.gain(&t));
                        let room = h.get_by_role_and_label(Role::Label, &format!("{name}. {gain}")).rect().width();
                        let p = h.ctx.debug_painter();
                        let need = [(name, theme::medium(13.0)), (gain, FontId::proportional(12.0))].map(|(s, f)| p.layout_no_wrap(s.into(), f, P.text).size().x).into_iter().fold(0.0, f32::max);
                        if need > room {
                            cut.insert(format!("{need:.0} in {room:.0}: {name} | {gain} | {:?}", control(i, case.get(&i.id))));
                        }
                    }
                }
            }
        }
        assert!(cut.is_empty(), "{} are cut:\n{}", cut.len(), cut.into_iter().collect::<Vec<_>>().join("\n"));
    }

    /// The question before a tweak that needs a restart says so, and does not say it again when its own words did.
    #[test]
    fn a_question_tells_of_the_restart_once() {
        let mut asked = 0;
        for (lang, word, more) in [(Lang::Pt, "reinici", "só vale depois de reiniciar o windows."), (Lang::En, "restart", "takes effect after restarting windows.")] {
            let t = I18n::new(lang);
            // the ones that ask: `request` only opens the question for them
            for i in catalog().listed().filter(|i| i.reboot && i.asks(&t)) {
                let mut p = OptimizerPage::default();
                p.request(&egui::Context::default(), &t, Act::Item(i.id.clone()));
                assert!(p.tasks.is_empty(), "{}", i.id);
                let text = p.ask.take().unwrap().text.to_lowercase();
                assert!(text.contains(word), "{}: {text}", i.id);
                assert!(!text.strip_suffix(more).is_some_and(|own| own.contains(word)), "{}: {text}", i.id);
                asked += 1;
            }
        }
        assert!(asked > 10, "{asked}");
    }

    /// What two uninstallers left is asked one after the other, and never in the place of a question that is open.
    #[test]
    fn questions_wait_for_each_other() {
        let ask = |q: &str| Ask { question: q.into(), text: String::new(), go: "Apagar".into(), acts: vec![] };
        let page = OptimizerPage { shown: true, applied: Some(vec![]), ask: Some(ask("um")), next: vec![ask("dois"), ask("três")], ..Default::default() };
        let mut h = harness(page, Lang::Pt);
        for q in ["um", "dois", "três"] {
            wait(&mut h, q, |h| h.query_by_label(q).is_some());
            assert!(h.state().ask.as_ref().is_some_and(|a| a.question == q));
            click(&mut h, "Cancelar");
        }
        wait(&mut h, "no more questions", |h| !h.state().asking());
    }

    /// One task alone tells how it ended and offers the whole story when it did not go well; of several, how many.
    #[test]
    fn a_round_in_few_words() {
        let t = I18n::new(Lang::Pt);
        let task = |n, act, step| Task { n, act, step };
        let page = |tasks| OptimizerPage { tasks, ..Default::default() };
        let mut p = page(vec![task(1, Act::RestorePoint, Step::Done(Err("did not create the restore point".into())))]);
        let (title, text, color, bad) = p.summary(&t);
        assert!(title == Act::RestorePoint.name(&t) && text.contains("Proteção do Sistema") && color == P.bad && bad == 1);
        // what was read goes with the page, what is still going on does not
        p.said.insert("x".into(), Ok(Note::Done));
        let sensors = dh_core::sensors::Sensors::still(Default::default(), Default::default());
        p.hidden(&mut Cx { t: &t, sensors: &sensors, go: &mut None });
        assert!(p.said.is_empty() && p.seen && !p.shown);
        p.seen = false;
        p.tasks.push(task(2, Act::Explorer, Step::Working));
        p.hidden(&mut Cx { t: &t, sensors: &sensors, go: &mut None });
        assert!(!p.seen);

        let p = page(vec![task(1, Act::RestorePoint, Step::Done(Ok(Note::Point)))]);
        let (_, text, color, bad) = p.summary(&t);
        assert!(text.contains("DarkHub Optimizer Checkpoint") && color == P.ok && bad == 0);
        let item = |id: &str| Act::Item(id.into());
        let p = page(vec![task(1, item("a"), Step::Done(Ok(Note::Restart))), task(2, item("b"), Step::Done(Err("x".into()))), task(3, item("c"), Step::Skipped)]);
        assert_eq!(p.summary(&t), ("1 ajuste feito, 1 ficou como estava, 1 não deu certo".into(), String::new(), P.warn, 1));
        let p = page(vec![task(1, Act::Undo("a".into()), Step::Done(Ok(Note::Done))), task(2, Act::Undo("b".into()), Step::Done(Ok(Note::Done)))]);
        assert_eq!(p.summary(&t).0, "2 ajustes desfeitos");
    }

    /// Every tweak is on one line of one area, and the profiles say what they are for.
    #[test]
    fn everything_has_a_place() {
        let t = I18n::new(Lang::Pt);
        for i in catalog().listed().filter(|i| !is_plan(&i.id)) {
            assert!(about::of(&i.id).is_some(), "{}", i.id);
            assert!(!not_here(i, false, &t).is_empty());
        }
        let l: Vec<_> = catalog().profiles.iter().map(|p| profile(&p.id, &t).2).collect();
        assert_eq!(l, ["Seguro", "Recomendado", "Jogos", "Avançado", "Latência mínima"]);
        assert_eq!((many(1, "{n} a", "{n} b"), many(2, "{n} a", "{n} b")), ("1 a".into(), "2 b".into()));
        let l: Vec<String> = (0..20).map(|n| n.to_string()).collect();
        assert!(names(&l, &t).ends_with("e mais 6") && names(&l[..2], &t) == "·  0\n·  1");
    }
}
