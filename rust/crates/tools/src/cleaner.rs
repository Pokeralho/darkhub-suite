//! Cleaning. It opens with how much can go, counted by itself; only what is ticked, counted and confirmed is deleted. The engine is
//! the one of DarkHub.Cleaner.exe, linked in.
mod engine;
mod parts;

use cleaner_core::Watch;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::work::Stream;
use dh_core::{Cx, activity, motion, proc, sys};
use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use engine::{BROWSERS, Database, Dead, Done, Files, Found, Item, News, Places, Reading};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Tab {
    #[default]
    Files,
    Browsers,
    Registry,
    /// The downloaded list of programs.
    List,
    Shred,
}

/// What waits for a yes.
enum Ask {
    Clean,
    Compact,
    Registry,
    Restore(Reading),
}

/// What is ticked, added up whenever something changes.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Sum {
    /// Ticked and counted.
    items: u64,
    files: u64,
    bytes: u64,
    kept: u64,
    /// Ticked and not counted.
    unknown: u64,
}

type Asked<T> = Job<Result<T, String>>;

#[derive(Default)]
pub struct Page {
    at: Places,
    tab: Tab,
    /// The look at everything; `looking` is how far it is and what stops it.
    look: Stream<News>,
    looking: Arc<Watch>,
    looked: bool,
    /// The page was left: what it knows may be old when it comes back.
    away: bool,
    /// What this look already counted.
    fresh: BTreeSet<String>,
    /// Our own first. `None` until the first answer.
    items: Option<Vec<Item>>,
    /// Rules of the downloaded list that the engine does not accept.
    refused: u64,
    files: Option<Files>,
    /// A size stays until there is a newer one: ticking never throws it away.
    found: HashMap<String, Found>,
    chosen: BTreeSet<String>,
    sum: Sum,
    /// To be counted because they were ticked or just cleaned, and what is being counted now.
    queue: BTreeSet<String>,
    count: Job<Vec<(String, Found)>>,
    counting: BTreeSet<String>,
    counter: Arc<Watch>,
    clean: Asked<Done>,
    cleaning: Arc<Watch>,
    goal: Sum,
    done: Option<Done>,
    /// Times each file is written over before it goes.
    shred: u32,
    ask: Option<Ask>,
    /// The item whose folders are shown.
    open: Option<String>,
    /// In which part something went wrong, and what.
    error: Option<(Tab, String)>,
    said: Option<(Tab, String)>,
    filter: String,
    list: Asked<(Files, Vec<Item>, u64)>,
    /// Browsers that were left out.
    off: BTreeSet<&'static str>,
    compact: Asked<Vec<Database>>,
    dbs: Option<Vec<Database>>,
    compacted: bool,
    scan: Asked<Vec<Dead>>,
    dead: Option<Vec<Dead>>,
    remove: BTreeSet<String>,
    /// How many entries were just removed.
    gone: u64,
    reg: Asked<parts::Reg>,
}
impl Drop for Page {
    fn drop(&mut self) {
        [&self.looking, &self.counter, &self.cleaning].iter().for_each(|w| w.cancel.store(true, Relaxed));
    }
}

/// `one` or `more`, with the number in the place of `{n}`.
fn many(t: &I18n, n: u64, one: &str, more: &str) -> String {
    (if n == 1 { one } else { more }).replace("{n}", &t.num(n as f64, 0))
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn ago(t: &I18n, at: i64) -> String {
    let m = (now() - at).max(0) / 60_000;
    let (k, n) = match m {
        0 => return t.t("dashboard.ago.now").into(),
        1..60 => ("dashboard.ago.min", m),
        60..1440 => ("dashboard.ago.h", m / 60),
        _ => ("dashboard.ago.d", m / 1440),
    };
    t.t(k).replace("{n}", &n.to_string())
}
/// The letter of the drive with Windows.
fn system() -> String {
    std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase()
}
fn died(t: &I18n) -> String {
    t.tx("O motor da limpeza parou no meio.", "The cleaning engine stopped halfway.").into()
}
fn icon(x: &Item) -> &'static str {
    match x.id.as_str() {
        "dh:user-temp" => "Clock",
        "dh:windows-temp" => "AppWindow",
        "dh:wu-download" => "Download",
        "dh:wer" => "Bug",
        "dh:windows-logs" => "FileText",
        "dh:crash-dumps" => "MemoryStick",
        "dh:thumbcache" => "Image",
        "dh:recycle-bin" => "Trash2",
        _ if x.own => "Globe",
        _ => "Package",
    }
}
/// Why it is not ticked, in a line.
fn but(t: &I18n, x: &Item, found: Option<&Found>) -> String {
    match x.id.as_str() {
        _ if found.is_some_and(|f| f.waits) => t.tx("Uma atualização ainda precisa deles.", "An update still needs them."),
        "dh:recycle-bin" => t.tx("Esvaziar é definitivo: nada volta.", "Emptying is for good: nothing comes back."),
        "dh:crash-dumps" => t.tx("Ajudam a achar a causa de uma tela azul.", "They help to find the cause of a blue screen."),
        "dh:thumbcache" => t.tx("O Explorador refaz as miniaturas aos poucos.", "Explorer rebuilds the thumbnails slowly."),
        _ => return x.warning(t, found).unwrap_or_default(),
    }.into()
}

// ---- the pieces of this page

/// Ticked or not, for something that is the button itself.
fn mark(ui: &Ui, c: egui::Pos2, on: bool) {
    if on {
        ui::icon_at(ui, "CheckCircle2", c, 19.0, P.corona);
    } else {
        ui.painter().circle(c, 7.5, P.bg, Stroke::new(1.2, P.line_strong));
    }
}
/// The same at the start of a line.
fn tick(ui: &mut Ui, on: bool) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    mark(ui, r.center(), on);
    ui.add_space(4.0);
}
/// A short sentence with its icon.
fn note(ui: &mut Ui, icon: &'static str, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        ui::icon(ui, icon, 16.0, color);
        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(if color == P.warn { P.warn } else { P.muted })).wrap());
    });
}

/// A card that is ticked by touching any part of it.
struct Tick<'a> {
    icon: &'static str,
    tint: Color32,
    name: &'a str,
    value: &'a str,
    line: &'a str,
    /// Of the line: quiet, or of a state.
    color: Color32,
    /// Why to think twice, on a line of its own.
    but: Option<&'a str>,
    on: bool,
    /// Its size is on the way.
    busy: bool,
    /// With a button in it, of this name.
    eye: Option<&'a str>,
    /// Only one of its group can be ticked.
    one: bool,
}
impl Default for Tick<'_> {
    fn default() -> Self {
        Self { icon: "File", tint: P.teal, name: "", value: "", line: "", color: P.muted, but: None, on: false, busy: false, eye: None, one: false }
    }
}
impl Tick<'_> {
    /// The card, and whether the button in it was clicked.
    fn show(self, ui: &mut Ui) -> (Response, bool) {
        const LINE: f32 = 62.0;
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if self.but.is_some() { LINE + 22.0 } else { LINE }), Sense::click());
            let enabled = ui.is_enabled();
            resp.widget_info(|| WidgetInfo::selected(if self.one { Role::RadioButton } else { Role::CheckBox }, enabled, self.on, format!("{}. {} {} {}", self.name, self.value, self.line, self.but.unwrap_or_default())));
            if !ui.is_rect_visible(r) {
                return (resp, false);
            }
            let hot = ui::surface(ui, r, &resp, self.tint, self.on);
            let y = r.top() + LINE / 2.0;
            ui::glyph_at(ui, self.icon, if self.on { self.tint } else { P.soft }, Rect::from_center_size(pos2(r.left() + 34.0, y), Vec2::splat(40.0)), hot);
            mark(ui, pos2(r.right() - 24.0, y), self.on);
            let (left, mut end, mut clicked) = (r.left() + 64.0, r.right() - 42.0, false);
            if let Some(name) = self.eye {
                let side = Rect::from_center_size(pos2(r.right() - 56.0, y), vec2(30.0, 28.0));
                let mut c = ui.new_child(UiBuilder::new().id_salt("eye").max_rect(side).layout(Layout::left_to_right(Align::Center)));
                clicked = ui::icon_button(&mut c, "Eye", name).clicked();
                end = side.left() - 4.0;
            }
            let wide = end - left;
            ui.painter().galley(pos2(left, y - 19.0), ui::text_in(ui, self.name, theme::medium(13.0), P.strong, wide, 1), P.strong);
            let mut at = pos2(left, y + 1.0);
            if self.busy {
                let mut c = ui.new_child(UiBuilder::new().id_salt("wait").max_rect(Rect::from_min_size(at - vec2(2.0, 1.0), Vec2::splat(18.0))));
                ui::spinner(&mut c);
                at.x += 22.0;
            }
            if !self.value.is_empty() {
                let g = ui::text_in(ui, self.value, theme::mono(12.5), P.strong, wide, 1);
                let used = g.size().x + 8.0;
                ui.painter().galley(at, g, P.strong);
                at.x += used;
            }
            let c = if self.color == P.muted { ui::quiet(hot) } else { self.color };
            let g = ui::text_in(ui, self.line, FontId::proportional(12.0), c, left + wide - at.x, 1);
            let cut = g.elided;
            ui.painter().galley(at + vec2(0.0, 0.5), g, c);
            if let Some(why) = self.but {
                ui::icon_at(ui, "AlertTriangle", pos2(r.left() + 34.0, r.bottom() - 17.0), 13.0, P.warn);
                ui.painter().galley(pos2(left, r.bottom() - 25.0), ui::text_in(ui, why, FontId::proportional(12.0), ui::quiet(hot), r.right() - left - 14.0, 1), P.muted);
            }
            (if cut { resp.on_hover_text(self.line) } else { resp }, clicked)
        })
    }
}

/// The big card that opens a part.
#[derive(Default)]
struct Banner {
    /// In the ring, and how full it is; without a level the icon takes its place.
    ring: String,
    level: Option<f32>,
    icon: &'static str,
    tint: Option<Color32>,
    label: String,
    big: String,
    line: String,
}
impl Banner {
    fn show(&self, ui: &mut Ui, right: impl FnOnce(&mut Ui)) {
        const TALL: f32 = 124.0;
        let tint = self.tint.unwrap_or(ui::here(ui.ctx()).tint);
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {}. {}", self.label, self.big, self.line)));
            ui.painter().add(ui::plate(r, P.card, P.line));
            let round = Rect::from_center_size(pos2(r.left() + 66.0, r.center().y), Vec2::splat(92.0));
            ui::glow(ui, r.shrink(1.0), round.center(), 300.0, tint, 0.10);
            if self.level.is_some() {
                let mut c = ui.new_child(UiBuilder::new().id_salt("ring").max_rect(round));
                ui::ring(&mut c, 92.0, self.level, tint, &self.label, &self.ring);
            } else {
                ui::glyph_at(ui, self.icon, tint, round.shrink(12.0), 0.0);
            }
            let inside = Rect::from_min_max(pos2(round.right() + 20.0, r.top()), pos2(r.right() - 20.0, r.bottom()));
            let mut c = ui.new_child(UiBuilder::new().id_salt("right").max_rect(inside).layout(Layout::right_to_left(Align::Center)));
            c.set_max_width((inside.width() - 250.0).max(120.0));
            right(&mut c);
            let wide = (if c.min_rect().width() > 1.0 { c.min_rect().left() } else { inside.right() }) - inside.left() - 16.0;
            let texts = [(&self.label, theme::medium(12.0), tint, 1), (&self.big, theme::display(34.0), P.strong, 1), (&self.line, FontId::proportional(12.5), P.muted, 2)].map(|(s, f, c, rows)| ui::text_in(ui, s, f, c, wide, rows));
            let mut y = r.center().y - texts.iter().map(|g| g.size().y).sum::<f32>() / 2.0 - 1.0;
            for g in texts {
                let h = g.size().y;
                ui.painter().galley(pos2(inside.left(), y), g, P.text);
                y += h + 1.0;
            }
        });
    }
}
/// A number of the big card: its icon, how much and of what. For a line that goes from the right to the left.
fn figure(ui: &mut Ui, icon: &'static str, value: &str, label: &str, hover: &str) {
    let tint = ui::here(ui.ctx()).tint;
    let (a, b) = (ui::text_in(ui, value, theme::mono(16.0), P.strong, 200.0, 1), ui::text_in(ui, label, FontId::proportional(11.5), P.muted, 200.0, 1));
    let (r, resp) = ui.allocate_exact_size(vec2((a.size().x + 21.0).max(b.size().x), 40.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{label}: {value}")));
    ui::icon_at(ui, icon, r.min + vec2(7.0, 10.0), 14.0, tint);
    ui.painter().galley(r.min + vec2(21.0, 0.0), a, P.strong);
    ui.painter().galley(r.min + vec2(0.0, 23.0), b, P.muted);
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
    ui.add_space(20.0);
}

/// A question with everything it is about in a list. `go` draws the button that says yes. `Some(false)`: closed.
fn question(ctx: &egui::Context, t: &I18n, id: &str, title: &str, sum: &str, list: impl FnOnce(&mut Ui), notes: impl FnOnce(&mut Ui), go: impl FnOnce(&mut Ui) -> bool) -> Option<bool> {
    let wide = 500f32.min(ctx.content_rect().width() - 80.0);
    let m = ui::modal(ctx, egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(wide);
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| ui.label(RichText::new(sum).font(theme::display(17.0)).color(P.strong)));
            ui.label(RichText::new(title).font(theme::semibold(17.0)).color(P.strong));
        });
        ui.add_space(6.0);
        ScrollArea::vertical().max_height((ctx.content_rect().height() - 300.0).clamp(120.0, 340.0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            list(ui);
        });
        ui.add_space(6.0);
        notes(ui);
        ui.add_space(8.0);
        ui.horizontal(|ui| (go(ui), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
    });
    if m.inner.0 { Some(true) } else { (m.inner.1 || m.should_close()).then_some(false) }
}

/// What was clicked on an item.
enum Click {
    Tick(String),
    Open(String),
    Tab(Tab),
}

impl Page {
    // ----------------------------------------------------------------- counting

    /// Everything again: the sizes stay on the screen until the new ones come.
    fn look(&mut self, ctx: &egui::Context) {
        (self.looked, self.done, self.error, self.looking) = (true, None, None, Arc::default());
        self.fresh.clear();
        let (at, watch) = (self.at.clone(), self.looking.clone());
        let mine = self.chosen.iter().filter(|i| i.starts_with("w2:")).cloned().collect();
        self.look.start(ctx, move |out| {
            activity::list(); // read from the disk here, so that `stale` finds it in memory
            engine::look(out, &at, &watch, &mine);
        });
    }
    /// The oldest of the sizes on the screen.
    fn oldest(&self) -> Option<i64> {
        self.found.values().map(|f| f.at as i64).filter(|a| *a > 0).min()
    }
    /// They are old, or the dashboard cleaned meanwhile.
    fn stale(&self) -> bool {
        self.oldest().is_some_and(|at| now() - at > 600_000 || activity::list().iter().any(|e| e.page == "cleaner" && e.at > at))
    }

    fn arrived(&mut self, ctx: &egui::Context, t: &I18n) {
        for n in self.look.poll() {
            match n {
                News::Items(l) => {
                    if self.items.is_none() {
                        // what has a warning (the Recycle Bin...) is never chosen for the person, nor is anything of the downloaded list
                        self.chosen = l.iter().filter(|x| x.own && x.harmless()).map(|x| x.id.clone()).collect();
                    }
                    let list = self.items.take().unwrap_or_default().into_iter().filter(|x| !x.own);
                    self.items = Some(l.into_iter().chain(list).collect());
                }
                News::More(l, refused) => self.listed(l, refused),
                News::Found(l) => {
                    self.fresh.extend(l.iter().map(|x| x.0.clone()));
                    self.counted(l);
                }
                News::Files(f) => self.files = Some(f),
                News::Failed(e) => self.error = Some((Tab::Files, format!("{} {e}", t.t("cleaner.loadFail")))),
            }
        }
        if self.look.died() && self.error.is_none() {
            self.error = Some((Tab::Files, died(t)));
        }
        if let Some(r) = self.count.poll() {
            let asked = std::mem::take(&mut self.counting);
            self.counted(r.unwrap_or_else(|()| asked.into_iter().map(|i| (i, Found { error: died(t), ..Default::default() })).collect()));
        }
        if let Some(r) = self.clean.poll() {
            match r.unwrap_or_else(|()| Err(died(t))) {
                Ok(d) => {
                    for (id, f) in &d.each {
                        // said here: the new count takes its place in the card
                        if !f.error.is_empty() && self.error.is_none() {
                            let name = self.items.iter().flatten().find(|x| x.id == *id).map_or_else(|| id.clone(), |x| x.name(t));
                            self.error = Some((Tab::Files, format!("{name}: {}", f.error)));
                        }
                        self.found.remove(id);
                        self.queue.insert(id.clone());
                    }
                    self.done = Some(d);
                }
                Err(e) => {
                    self.error = Some((Tab::Files, format!("{} {e}", t.t("cleaner.cleanFail"))));
                    self.queue = self.chosen.clone(); // some of it may be gone
                }
            }
        }
        self.parts_arrived(t);
        if !self.queue.is_empty() && !self.count.running() && !self.clean.running() {
            (self.counting, self.counter) = (std::mem::take(&mut self.queue), Arc::default());
            let (at, watch, ids) = (self.at.clone(), self.counter.clone(), self.counting.clone());
            self.count.start(ctx, move || engine::count(&at, &ids, &watch));
        }
        self.add_up();
    }
    fn listed(&mut self, l: Vec<Item>, refused: u64) {
        let items = self.items.get_or_insert_default();
        items.retain(|x| x.own);
        items.extend(l);
        self.refused = refused;
        let items = &*items;
        self.chosen.retain(|c| items.iter().any(|x| x.id == *c));
    }
    fn counted(&mut self, l: Vec<(String, Found)>) {
        for (id, f) in l {
            // ticked before it was known that an update still needs it
            if f.waits && !self.found.get(&id).is_some_and(|f| f.waits) {
                self.chosen.remove(&id);
            }
            self.found.insert(id, f);
        }
    }
    fn add_up(&mut self) {
        self.sum = self.chosen.iter().fold(Sum::default(), |s, c| match self.found.get(c) {
            Some(f) => Sum { items: s.items + 1, files: s.files + f.files, bytes: s.bytes + f.bytes, kept: s.kept + f.kept, ..s },
            None => Sum { unknown: s.unknown + 1, ..s },
        });
    }
    /// One that has no size yet is counted now.
    fn tick(&mut self, id: String, on: bool) {
        self.done = None;
        if !on {
            self.chosen.remove(&id);
            return;
        }
        let coming = self.look.running() && id.starts_with("dh:") || self.counting.contains(&id);
        if !coming && !self.found.contains_key(&id) {
            self.queue.insert(id.clone());
        }
        self.chosen.insert(id);
    }
    fn click(&mut self, c: Option<Click>) {
        match c {
            Some(Click::Tick(id)) => {
                let on = !self.chosen.contains(&id);
                self.tick(id, on);
            }
            Some(Click::Open(id)) => self.open = Some(id),
            Some(Click::Tab(t)) => self.tab = t,
            None => {}
        }
    }
    /// The size of this one is on the way.
    fn coming(&self, x: &Item) -> bool {
        !self.found.contains_key(&x.id) && (self.look.running() && x.own || self.counting.contains(&x.id) || self.queue.contains(&x.id))
    }
    fn counting(&self) -> bool {
        self.look.running() || self.count.running() || !self.queue.is_empty()
    }

    // ----------------------------------------------------------------- cleaning

    /// What would go: ticked, counted, and with something in it.
    fn ready(&self) -> Vec<(&Item, &Found)> {
        self.items.iter().flatten().filter(|x| self.chosen.contains(&x.id)).filter_map(|x| Some((x, self.found.get(&x.id).filter(|f| f.files > 0)?))).collect()
    }
    fn start_cleaning(&mut self, ctx: &egui::Context, t: &I18n) {
        let ready = self.ready();
        let ids: BTreeSet<String> = ready.iter().map(|x| x.0.id.clone()).collect();
        // only what was there when the oldest of these counts was made
        let Some(before) = ready.iter().map(|x| x.1.at).min() else { return };
        let bin = self.found.get(engine::BIN).map_or(before, |f| f.at);
        (self.goal, self.done, self.error, self.cleaning) = (self.sum, None, None, Arc::default());
        let (at, watch, shred, t) = (self.at.clone(), self.cleaning.clone(), self.shred, t.clone());
        let busy = proc::Busy::new("a limpeza de arquivos", "the file cleanup");
        self.clean.start(ctx, move || {
            let _busy = busy;
            let r = engine::clean(&at, &ids, before, bin, shred, &watch);
            if let Ok(d) = &r && d.files > 0 && at.extra.is_empty() {
                activity::add("cleaner", t.t("dashboard.cleanActivity"), &format!("{} {}", t.bytes(d.bytes as f64), t.tx("liberados", "freed")));
            }
            r
        });
    }

    // ----------------------------------------------------------------- the first part

    /// How much can go, how much is going or how much went.
    fn banner(&self, t: &I18n) -> Banner {
        let size = |b: u64| t.bytes(b as f64);
        let deleted = |n| many(t, n, t.tx("{n} arquivo apagado", "{n} file deleted"), t.tx("{n} arquivos apagados", "{n} files deleted"));
        let own = self.items.iter().flatten().filter(|x| x.own).count();
        let (s, can) = (self.sum, t.tx("Pode ser liberado", "Can be freed").to_string());
        if self.clean.running() {
            let (bytes, files) = (self.cleaning.bytes.load(Relaxed), self.cleaning.files.load(Relaxed));
            let level = if self.goal.bytes == 0 { 0.0 } else { (bytes as f32 / self.goal.bytes as f32).min(1.0) };
            return Banner { level: Some(level), ring: format!("{:.0}%", level * 100.0), label: t.tx("Limpando", "Cleaning").into(), big: size(bytes), line: format!("{} {}, {}", t.tx("de", "of"), size(self.goal.bytes), deleted(files)), ..Default::default() };
        }
        if self.look.running() || self.items.is_none() {
            let done = self.fresh.iter().filter(|i| i.starts_with("dh:")).count();
            let level = if own == 0 { 0.0 } else { done as f32 / own as f32 };
            let seen = self.looking.files.load(Relaxed);
            return Banner { level: Some(level), ring: if own == 0 { "...".into() } else { format!("{done}/{own}") }, label: t.tx("Contando o que pode ser liberado", "Counting what can be freed").into(), big: size(s.bytes), line: many(t, seen, t.tx("{n} arquivo visto até agora", "{n} file seen so far"), t.tx("{n} arquivos vistos até agora", "{n} files seen so far")), ..Default::default() };
        }
        if let Some(d) = &self.done {
            let mut line = vec![deleted(d.files)];
            if d.stopped {
                line.push(t.tx("você parou antes do fim", "you stopped before the end").into());
            }
            if d.left > 0 {
                line.push(many(t, d.left, t.tx("{n} em uso ou sem permissão ficou", "{n} in use or without permission stayed"), t.tx("{n} em uso ou sem permissão ficaram", "{n} in use or without permission stayed")));
            }
            return Banner { icon: if d.files > 0 { "CheckCircle2" } else { "Eraser" }, tint: (d.files > 0).then_some(P.ok), label: t.tx("Limpeza feita", "Cleaning done").into(), big: format!("{} {}", size(d.bytes), t.tx("liberados", "freed")), line: line.join(", "), ..Default::default() };
        }
        if self.chosen.is_empty() {
            return Banner { level: Some(0.0), ring: format!("0/{own}"), label: can, big: t.tx("Nada marcado", "Nothing ticked").into(), line: t.tx("Toque no que você quer limpar", "Click what you want to clean").into(), ..Default::default() };
        }
        let when = format!("{} {}", t.tx("contado", "counted"), self.oldest().map_or(String::new(), |a| ago(t, a)));
        if s.files == 0 && s.unknown == 0 {
            return Banner { icon: "CheckCircle2", tint: Some(P.ok), label: can, big: t.tx("Nada para limpar", "Nothing to clean").into(), line: format!("{}, {when}", t.tx("O que está marcado já está vazio", "What is ticked is already empty")), ..Default::default() };
        }
        let all: u64 = self.found.values().map(|f| f.bytes).sum();
        let ticked = self.items.iter().flatten().filter(|x| x.own && self.chosen.contains(&x.id)).count();
        let line = if s.unknown > 0 && !self.counting() {
            many(t, s.unknown, t.tx("{n} item marcado ainda não foi contado", "{n} ticked item is not counted yet"), t.tx("{n} itens marcados ainda não foram contados", "{n} ticked items are not counted yet"))
        } else {
            format!("{}, {when}", many(t, s.items, t.tx("Em {n} item marcado", "In {n} ticked item"), t.tx("Em {n} itens marcados", "In {n} ticked items")))
        };
        Banner { level: Some(if all == 0 { 0.0 } else { s.bytes as f32 / all as f32 }), ring: format!("{ticked}/{own}"), label: can, big: size(s.bytes), line, ..Default::default() }
    }

    fn hero(&self, ui: &mut Ui, cx: &Cx) {
        let (t, s) = (cx.t, self.sum);
        if self.look.running() || self.clean.running() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let drive = system();
        let free = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).0.volumes.iter().find(|v| v.mount.to_uppercase().starts_with(&drive)).map(|v| v.free);
        let here = |x: &Item| x.rules.first().is_none_or(|r| r.0.to_string_lossy().to_uppercase().starts_with(&drive));
        let gain: u64 = if self.done.is_some() || self.clean.running() { 0 } else { self.ready().iter().filter(|x| here(x.0)).map(|x| x.1.bytes).sum() };
        self.banner(t).show(ui, |ui| {
            let room = ui.available_width();
            if let Some(free) = free.filter(|_| room > 120.0) {
                let now = format!("{}: {}", t.tx("Livres agora", "Free now"), t.bytes(free as f64));
                figure(ui, "HardDrive", &t.bytes((free + gain) as f64), &format!("{} {drive}{}", t.tx("livres em", "free on"), if gain > 0 { t.tx(" depois", " after") } else { "" }), if gain > 0 { &now } else { "" });
            }
            if s.kept > 0 && room > 270.0 {
                figure(ui, "ShieldCheck", &t.num(s.kept as f64, 0), t.tx("mantidos", "kept"), t.tx("Recentes, protegidos ou links: ficam onde estão. Temporários com menos de 24 horas podem estar em uso.", "Recent, protected or links: they stay where they are. Temporary files under 24 hours old may be in use."));
            }
            if s.files > 0 && room > 400.0 {
                figure(ui, "FileText", &t.num(s.files as f64, 0), t.tx("arquivos", "files"), "");
            }
        });
    }

    /// One thing to clean.
    fn card(&self, ui: &mut Ui, t: &I18n, x: &Item, tint: Color32, reason: Option<&str>) -> Option<Click> {
        let found = self.found.get(&x.id);
        let left = self.done.iter().flat_map(|d| &d.each).find(|e| e.0 == x.id).map_or(0, |e| e.1.left);
        let busy = self.coming(x);
        let (value, line, color) = match found {
            _ if busy => (String::new(), t.tx("Contando", "Counting").into(), P.muted),
            Some(f) if !f.error.is_empty() => (String::new(), f.error.clone(), P.warn),
            Some(f) if left > 0 => (t.bytes(f.bytes as f64), many(t, left, t.tx("{n} em uso", "{n} in use"), t.tx("{n} em uso", "{n} in use")), P.warn),
            Some(f) if f.files == 0 => (String::new(), t.tx("Nada aqui", "Nothing here").into(), P.muted),
            Some(f) => (t.bytes(f.bytes as f64), many(t, f.files, t.tx("{n} arquivo", "{n} file"), t.tx("{n} arquivos", "{n} files")), P.muted),
            None => (String::new(), t.tx("Ainda não contado", "Not counted yet").into(), P.muted),
        };
        let (resp, eye) = Tick { icon: icon(x), tint, name: &x.name(t), value: &value, line: &line, color, but: reason, on: self.chosen.contains(&x.id), busy, eye: Some(t.tx("Ver o que entra", "See what goes")), one: false }.show(ui);
        if eye { Some(Click::Open(x.id.clone())) } else { resp.clicked().then(|| Click::Tick(x.id.clone())) }
    }

    /// The name of a group, and a way to tick or untick all of it. Gives back what to do with all of them.
    fn heading(&self, ui: &mut Ui, t: &I18n, name: &str, l: &[&Item]) -> Option<bool> {
        ui.add_space(6.0);
        let some = l.iter().any(|x| self.chosen.contains(&x.id));
        let all = some && l.iter().filter(|x| x.harmless()).all(|x| self.chosen.contains(&x.id));
        let r = ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            let clicked = ui::at_right(ui, |ui| l.len() > 1 && ui::small(ui, RichText::new(if all { t.tx("Desmarcar", "Clear") } else { t.tx("Marcar todos", "Tick all") }).size(12.0)).clicked());
            ui.label(RichText::new(name).font(theme::semibold(14.5)).color(P.strong));
            clicked.then_some(!all)
        }).inner;
        ui.add_space(-2.0);
        r
    }
    /// The ones with a warning are for the person to tick one by one.
    fn all(&mut self, ids: Vec<(String, bool)>, on: bool) {
        for (id, harmless) in ids {
            if !on || harmless && !self.chosen.contains(&id) {
                self.tick(id, on);
            }
        }
    }

    fn first(&mut self, ui: &mut Ui, cx: &Cx) {
        let t = cx.t;
        self.hero(ui, cx);
        let Some(items) = self.items.as_ref().filter(|l| !l.is_empty()) else {
            ui.add_space(8.0);
            if self.look.running() {
                ui::grid(ui, 300.0, 9, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 62.0)));
            }
            return;
        };
        let own: Vec<&Item> = items.iter().filter(|x| x.own).collect();
        let careful = |x: &Item| !x.harmless() || self.found.get(&x.id).is_some_and(|f| f.waits);
        let (mut click, mut whole) = (None, None);
        for (name, browser, tint) in [("Windows", false, P.teal), (t.tx("Navegadores", "Browsers"), true, P.sky)] {
            let l: Vec<&Item> = own.iter().filter(|x| !careful(x) && (x.group == "Navegadores") == browser).copied().collect();
            if l.is_empty() {
                continue;
            }
            if let Some(on) = self.heading(ui, t, name, &l) {
                whole = Some((l.iter().map(|x| (x.id.clone(), true)).collect(), on));
            }
            // never one alone across the whole page
            ui::grid(ui, 300.0, l.len().max(3), |ui, i| if let Some(x) = l.get(i) {
                click = self.card(ui, t, x, tint, None).or(click.take());
            });
        }
        let l: Vec<&Item> = own.iter().filter(|x| careful(x)).copied().collect();
        if !l.is_empty() {
            self.heading(ui, t, t.tx("Pense antes", "Think twice"), &[]);
            ui::grid(ui, 300.0, l.len().max(3), |ui, i| if let Some(x) = l.get(i) {
                click = self.card(ui, t, x, P.peach, Some(&but(t, x, self.found.get(&x.id)))).or(click.take());
            });
        }
        self.heading(ui, t, t.tx("Mais para limpar", "More to clean"), &[]);
        let listed = items.len() - own.len();
        let ticked = self.chosen.iter().filter(|c| c.starts_with("w2:")).count() as u64;
        let mut programs = if self.files.as_ref().is_none_or(|f| f.list.is_none()) { t.tx("Uma lista com milhares deles", "A list with thousands of them").to_string() } else { format!("{} {}", t.num(listed as f64, 0), t.tx("neste PC", "on this PC")) };
        if ticked > 0 {
            programs += &format!(", {}", many(t, ticked, t.tx("{n} marcado", "{n} ticked"), t.tx("{n} marcados", "{n} ticked")));
        }
        let registry = match &self.dead {
            Some(l) if l.is_empty() => t.tx("Nada sobrando", "Nothing left over").to_string(),
            Some(l) => many(t, l.len() as u64, t.tx("{n} entrada sem arquivo", "{n} entry without its file"), t.tx("{n} entradas sem arquivo", "{n} entries without their files")),
            None => t.tx("O que programas removidos deixaram", "What removed programs left behind").into(),
        };
        let more = [
            (Tab::List, "Package", P.violet, t.t("cleaner.tab.defs"), programs),
            (Tab::Registry, "Layers", P.peach, t.t("cleaner.tab.registry"), registry),
            (Tab::Browsers, "Globe", P.sky, t.t("cleaner.tab.browsers"), t.tx("Tira o espaço vazio, sem apagar nada", "Takes out the empty space, deletes nothing").into()),
        ];
        ui::grid(ui, 300.0, more.len(), |ui, i| {
            let (tab, icon, tint, name, line) = &more[i];
            if ui::tile(ui, icon, *tint, name, line, None).clicked() {
                click = Some(Click::Tab(*tab));
            }
        });
        if let Some((ids, on)) = whole {
            self.all(ids, on);
        }
        self.click(click);
    }

    /// The total and the button that deletes, always in sight.
    fn dock(&mut self, ui: &mut Ui, t: &I18n) {
        let (s, cleaning, counting) = (self.sum, self.clean.running(), self.counting());
        let stop = if cleaning { Some(&self.cleaning) } else if self.look.running() { Some(&self.looking) } else { counting.then_some(&self.counter) };
        let mut ask = false;
        ui::dock(ui, "clean", |ui| {
            ui::at_right(ui, |ui| {
                if !cleaning {
                    let why = if counting {
                        t.tx("A contagem ainda não terminou", "The count is not over yet")
                    } else if self.chosen.is_empty() {
                        t.tx("Marque o que você quer apagar", "Tick what you want to delete")
                    } else {
                        t.tx("Não há nada para apagar no que está marcado", "There is nothing to delete in what is ticked")
                    };
                    ask = ui::risk(ui, "Trash2", t.tx("Apagar", "Delete"), !counting && s.files > 0).on_disabled_hover_text(why).clicked();
                }
                if let Some(w) = stop {
                    let stopping = w.cancel.load(Relaxed);
                    if ui::act(ui, "StopFill", if stopping { t.tx("Parando", "Stopping") } else { t.tx("Parar", "Stop") }, !stopping).clicked() {
                        w.cancel.store(true, Relaxed);
                    }
                } else if self.shred > 0 {
                    ui.add_space(4.0);
                    ui::badge(ui, &many(t, u64::from(self.shred), t.t("cleaner.shred.1"), t.tx("{n} passagens", "{n} passes")), P.soft).on_hover_text(t.t("cleaner.shred"));
                }
            });
            if stop.is_some() {
                ui::spinner(ui);
            } else {
                ui::icon(ui, "Eraser", 18.0, ui::here(ui.ctx()).tint);
            }
            ui.add_space(6.0);
            let bytes = if cleaning { self.cleaning.bytes.load(Relaxed) } else { s.bytes };
            ui.label(RichText::new(t.bytes(bytes as f64)).font(theme::display(19.0)).color(P.strong));
            ui.add_space(4.0);
            let line = if cleaning {
                format!("{} {}", t.tx("de", "of"), t.bytes(self.goal.bytes as f64))
            } else {
                format!("{} {}", many(t, s.files, t.tx("{n} arquivo", "{n} file"), t.tx("{n} arquivos", "{n} files")), many(t, s.items, t.tx("em {n} item", "in {n} item"), t.tx("em {n} itens", "in {n} items")))
            };
            ui.add(egui::Label::new(RichText::new(line).size(12.5).color(P.muted)).truncate());
        });
        if ask {
            self.ask = Some(Ask::Clean);
        }
    }

    // ----------------------------------------------------------------- the windows over the page

    /// Everything that goes, with its size, before anything goes.
    fn ask_clean(&mut self, ctx: &egui::Context, t: &I18n) {
        let ready = self.ready();
        let bytes: u64 = ready.iter().map(|x| x.1.bytes).sum();
        let yes = question(ctx, t, "clean-confirm", t.tx("Apagar de vez?", "Delete for good?"), &t.bytes(bytes as f64), |ui| for (x, f) in &ready {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui::at_right(ui, |ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t.bytes(f.bytes as f64)).font(theme::mono(12.5)).color(P.strong));
                    ui.add_space(6.0);
                    ui.label(RichText::new(many(t, f.files, t.tx("{n} arquivo", "{n} file"), t.tx("{n} arquivos", "{n} files"))).size(12.0).color(P.muted));
                });
                ui::icon(ui, icon(x), 16.0, ui::here(ui.ctx()).tint);
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(x.name(t)).color(P.text)).truncate());
            });
            if let Some(w) = x.warning(t, Some(f)) {
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    ui.add(egui::Label::new(RichText::new(w).size(12.0).color(P.warn)).wrap());
                });
            }
        }, |ui| {
            note(ui, "Info", P.muted, t.tx("Nada disso passa pela Lixeira. O que estiver em uso fica: feche os navegadores para limpar tudo.", "None of it goes to the Recycle Bin. What is in use stays: close the browsers to clean everything."));
            note(ui, "ShieldCheck", P.muted, t.tx("Senhas, chaves e favoritos nunca são apagados.", "Passwords, keys and bookmarks are never deleted."));
            if self.shred > 0 {
                note(ui, "Flame", P.muted, &many(t, u64::from(self.shred), t.tx("Cada arquivo é sobrescrito antes. Demora mais.", "Each file is written over first. It takes longer."), t.tx("Cada arquivo é sobrescrito {n} vezes antes. Demora mais.", "Each file is written over {n} times first. It takes longer.")));
            }
        }, |ui| ui::risk(ui, "Trash2", t.tx("Apagar", "Delete"), !ready.is_empty()).clicked());
        if let Some(yes) = yes {
            self.ask = None;
            if yes {
                self.start_cleaning(ctx, t);
            }
        }
    }

    /// The folders of an item, what the engine does not accept, and some of the files.
    fn details(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(x) = self.open.as_ref().and_then(|o| self.items.iter().flatten().find(|x| x.id == *o)) else { return self.open = None };
        let found = self.found.get(&x.id);
        let wide = 620f32.min(ctx.content_rect().width() - 80.0);
        let m = ui::modal(ctx, egui::Id::unique("clean-details")).show(ctx, |ui| {
            ui.set_width(wide);
            let close = ui.horizontal(|ui| {
                let close = ui::at_right(ui, |ui| ui::icon_button(ui, "X", t.tx("Fechar", "Close")).clicked());
                ui::icon(ui, icon(x), 20.0, ui::here(ui.ctx()).tint);
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(x.name(t)).font(theme::semibold(17.0)).color(P.strong)).truncate());
                close
            }).inner;
            if let Some(f) = found.filter(|f| f.files > 0) {
                ui.label(RichText::new(format!("{} {} {}", t.bytes(f.bytes as f64), t.tx("em", "in"), many(t, f.files, t.tx("{n} arquivo", "{n} file"), t.tx("{n} arquivos", "{n} files")))).color(P.soft));
            }
            if let Some(w) = x.warning(t, found) {
                note(ui, "AlertTriangle", P.warn, &w);
            }
            let line = |ui: &mut Ui, s: String, c| _ = ui.add(egui::Label::new(RichText::new(s).font(theme::mono(11.5)).color(c)).wrap());
            ScrollArea::vertical().max_height((ctx.content_rect().height() - 220.0).max(140.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !x.rules.is_empty() {
                    ui::section(ui, t.tx("Onde", "Where"));
                }
                for (dir, what, deep) in &x.rules {
                    line(ui, format!("{}\\{what}{}", dir.display(), if *deep { format!(" ({})", t.t("cleaner.recurse")) } else { String::new() }), P.soft);
                }
                let sample = found.map_or(&[][..], |f| &f.sample);
                if !sample.is_empty() {
                    ui::section(ui, t.tx("Alguns dos arquivos", "Some of the files"));
                    sample.iter().for_each(|s| line(ui, s.clone(), P.muted));
                }
                if !x.refused.is_empty() {
                    ui::section(ui, t.tx("O que o DarkHub não aceita da lista", "What DarkHub does not accept from the list"));
                    x.refused.iter().for_each(|(rule, why)| line(ui, format!("{rule} ({why})"), P.warn));
                }
            });
            if let Some((dir, ..)) = x.rules.first() {
                ui.add_space(6.0);
                if ui::act(ui, "FolderOpen", t.t("cleaner.openFolder"), true).clicked() {
                    sys::open_folder(dir);
                }
            }
            close
        });
        if m.inner || m.should_close() {
            self.open = None;
        }
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "browsers" => Tab::Browsers,
            "registry" => Tab::Registry,
            "defs" => Tab::List,
            "shred" => Tab::Shred,
            _ => Tab::Files,
        };
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.away = true;
    }
    /// How much can go, once it is known.
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        if self.clean.running() {
            return Some((t.tx("Limpando", "Cleaning").into(), P.corona));
        }
        (!self.counting() && self.sum.bytes >= 1 << 20).then(|| (t.bytes(self.sum.bytes as f64), P.soft))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.arrived(&ctx, t);
        let back = std::mem::take(&mut self.away);
        if !self.looked || back && !self.counting() && !self.clean.running() && self.stale() {
            self.look(&ctx);
        } else if back && self.found.contains_key(engine::BIN) {
            self.queue.insert(engine::BIN.into()); // quick to ask, and the disk map puts things in it
        }
        let busy = match self.tab {
            Tab::Browsers => self.compact.running(),
            Tab::Registry => self.scan.running() || self.reg.running(),
            _ => self.look.running() || self.clean.running(),
        };
        let mut again = false;
        ui::head(ui, t, |ui| again = ui::act(ui, "Search", t.tx("Analisar", "Analyze"), !busy).on_hover_text(t.tx("Confere tudo de novo, sem apagar nada", "Checks everything again and deletes nothing")).clicked());
        if again {
            match self.tab {
                Tab::Browsers => self.look_at_browsers(&ctx, false),
                Tab::Registry => self.scan_registry(&ctx),
                _ => self.look(&ctx),
            }
        }
        let parts = [
            (Tab::Files, "Eraser", t.tx("Arquivos", "Files")),
            (Tab::Browsers, "Globe", t.t("cleaner.tab.browsers")),
            (Tab::Registry, "Layers", t.t("cleaner.tab.registry")),
            (Tab::List, "Package", t.t("cleaner.tab.defs")),
            (Tab::Shred, "Flame", t.t("cleaner.shred")),
        ];
        let before = self.tab;
        let mut tab = before;
        ui::side(ui, &mut tab, &parts, |ui, now| {
            if let Some((_, e)) = self.error.as_ref().filter(|e| e.0 == now) {
                ui::notice(ui, P.bad, e);
            }
            if let Some((_, s)) = self.said.as_ref().filter(|s| s.0 == now) {
                ui::notice(ui, P.ok, s);
            }
            match now {
                Tab::Files => self.first(ui, cx),
                Tab::Browsers => self.browsers(ui, t),
                Tab::Registry => self.registry(ui, t),
                Tab::List => self.programs(ui, t),
                Tab::Shred => self.shredding(ui, cx),
            }
            if matches!(now, Tab::Files | Tab::Shred) || now == Tab::List && self.files.as_ref().is_some_and(|f| f.list.is_some()) {
                self.dock(ui, t);
            }
        });
        // when it did not change, a card of the first part may have opened another one
        if tab != before {
            self.tab = tab;
        }
        if self.open.is_some() {
            self.details(&ctx, t);
        }
        match self.ask {
            Some(Ask::Clean) => self.ask_clean(&ctx, t),
            Some(_) => self.ask_part(&ctx, t),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::Dir;
    use dh_core::i18n::Lang;
    use dh_core::Page as _;
    use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
    use serde_json::json;

    /// A page that knows these items, and does not look at this PC.
    fn page(l: serde_json::Value) -> Page {
        let mut p = Page::default();
        p.looked = true;
        let l = engine::items(&json!({ "targets": l }));
        p.look.start(&egui::Context::default(), move |out| _ = out.send(News::Items(l)));
        settle(&mut p, |p| p.items.is_some());
        p
    }
    fn settle(p: &mut Page, until: fn(&Page) -> bool) {
        for _ in 0..2000 {
            p.arrived(&egui::Context::default(), &I18n::new(Lang::En));
            if until(p) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("nothing came: {:?}", p.error);
    }
    fn found(bytes: u64) -> Found {
        Found { at: 5, files: bytes / 10, bytes, ..Default::default() }
    }

    /// The downloaded list is never ticked for the person, nor is what has a warning; cookies are named.
    #[test]
    fn only_harmless_own_items_start_ticked() {
        let t = I18n::new(Lang::En);
        let p = page(json!([{ "id": "dh:user-temp", "source": "builtin" }, { "id": "dh:crash-dumps", "source": "builtin", "warning": "x" }, { "id": "w2:A", "source": "winapp2" }, { "id": "w2:C", "source": "winapp2", "personal": true }]));
        assert_eq!(p.chosen.iter().collect::<Vec<_>>(), ["dh:user-temp"]);
        let l = p.items.as_ref().unwrap();
        assert!(l[1].warning(&t, None).unwrap().contains("crashes") && l[3].warning(&t, None).unwrap().contains("cookies"));
        assert!(l[2].warning(&t, None).is_none() && l[2].warning(&t, Some(&Found { personal: true, ..Default::default() })).is_some());
    }

    /// The sum follows the ticks, a tick never throws a size away, and only what has none is counted.
    #[test]
    fn the_sum_follows_what_is_ticked() {
        let mut p = page(json!([{ "id": "dh:user-temp", "source": "builtin" }, { "id": "dh:wer", "source": "builtin" }, { "id": "w2:A", "source": "winapp2" }]));
        assert_eq!(p.sum, Sum { unknown: 2, ..Default::default() });
        p.counted(vec![("dh:user-temp".into(), found(1000)), ("dh:wer".into(), found(200))]);
        p.add_up();
        assert_eq!(p.sum, Sum { items: 2, files: 120, bytes: 1200, ..Default::default() });
        p.tick("dh:user-temp".into(), false);
        p.add_up();
        assert_eq!((p.sum.bytes, p.found.len(), p.queue.len()), (200, 2, 0));
        p.tick("dh:user-temp".into(), true);
        p.tick("w2:A".into(), true);
        p.add_up();
        assert_eq!((p.sum.bytes, p.sum.unknown, p.queue.iter().map(|q| &**q).collect::<Vec<_>>()), (1200, 1, vec!["w2:A"]));
        assert!(p.counting() && p.badge(&I18n::new(Lang::En)).is_none());
        // the ones with a warning are not part of "tick all"
        p.all(vec![("w2:B".into(), false), ("dh:wer".into(), true)], true);
        assert!(!p.chosen.contains("w2:B"));
        p.all(vec![("w2:B".into(), false), ("dh:wer".into(), true)], false);
        assert!(!p.chosen.contains("dh:wer"));
    }

    /// Ticked for being harmless, then Windows says that an update needs it: out, but only once.
    #[test]
    fn what_an_update_needs_is_not_ticked() {
        let mut p = page(json!([{ "id": "dh:wu-download", "source": "builtin" }]));
        let waits = || vec![("dh:wu-download".to_string(), Found { waits: true, ..found(50) })];
        assert!(p.chosen.contains("dh:wu-download"));
        p.counted(waits());
        assert!(p.chosen.is_empty());
        p.tick("dh:wu-download".into(), true);
        p.counted(waits());
        assert!(p.chosen.contains("dh:wu-download"), "the person knows and wants it");
        assert!(p.items.as_ref().unwrap()[0].warning(&I18n::new(Lang::En), p.found.get("dh:wu-download")).unwrap().contains("update"));
    }

    fn screen(page: Page) -> Harness<'static, Page> {
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut first = true;
        Harness::builder().with_size(egui::vec2(1100.0, 1300.0)).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(Lang::En), sensors: &sensors, go: &mut None });
        }, page)
    }
    fn wait(h: &mut Harness<'_, Page>, until: fn(&Page) -> bool, what: &str) {
        for _ in 0..800 {
            h.step();
            if until(h.state()) {
                return h.run_steps(2);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("waited too long for {what}: {:?}", h.state().error);
    }

    /// Counts by itself, asks, cleans and says what is really gone, in a pretend Windows inside a temporary folder.
    #[test]
    fn counts_asks_and_then_deletes() {
        let d = Dir::new("clean");
        let temp = d.0.join("pc\\Users\\me\\AppData\\Local\\Temp");
        std::fs::create_dir_all(&temp).unwrap();
        let old = |name: &str| {
            use std::os::windows::fs::FileTimesExt;
            let file = temp.join(name);
            std::fs::write(&file, vec![1; 5000]).unwrap();
            let at = std::time::SystemTime::now() - Duration::from_secs(90 * 86400);
            std::fs::File::options().write(true).open(&file).unwrap().set_times(std::fs::FileTimes::new().set_modified(at).set_created(at)).unwrap();
            file
        };
        let (file, used) = (old("old.tmp"), old("used.tmp"));
        std::fs::write(temp.join("new.tmp"), "x").unwrap();
        let at = Places { dir: d.0.join("data"), electron: d.0.join("none"), backups: Some(d.0.join("kept")), extra: vec!["--test-root".into(), d.0.join("pc").to_string_lossy().into()] };
        let mut h = {
            let mut p = Page::default();
            p.at = at;
            screen(p)
        };
        wait(&mut h, |p| p.items.is_some() && !p.counting(), "the count");
        assert_eq!((h.state().sum.files, h.state().sum.bytes, h.state().sum.kept), (2, 10_000, 1));
        // a tick changes the sum, not the sizes
        h.get_by_label_contains("User temporary files. ").click();
        h.run_steps(3);
        assert!(h.state().sum.bytes == 0 && h.get_by_label("Delete").accesskit_node().is_disabled());
        h.get_by_label_contains("User temporary files. ").click();
        h.run_steps(3);
        assert!(h.state().sum.bytes == 10_000 && !h.state().counting());
        // see what goes, and close it
        h.get_all_by_label("See what goes").next().unwrap().click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("old.tmp").is_some());
        h.get_by_label("Close").click();
        h.run_steps(3);
        h.get_by_label("Delete").click();
        h.run_steps(3);
        assert!(h.query_by_label("Delete for good?").is_some() && file.exists());
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.query_by_label("Delete for good?").is_none() && file.exists());
        let hold = std::fs::File::open(&used).unwrap(); // without the right to delete it for the others: Rust gives it, so take it away
        drop(hold);
        let _hold = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::File::options().read(true).share_mode(1).open(&used).unwrap()
        };
        h.get_by_label("Delete").click();
        h.run_steps(3);
        h.get_all_by_label("Delete").last().unwrap().click();
        wait(&mut h, |p| p.done.is_some() && !p.counting(), "the cleaning");
        assert!(!file.exists() && used.exists() && temp.join("new.tmp").exists() && h.state().error.is_none());
        let done = h.state().done.as_ref().unwrap();
        assert_eq!((done.files, done.bytes, done.left, done.stopped), (1, 5000, 1, false));
        assert!(h.query_by_label_contains("freed").is_some() && h.query_by_label_contains("User temporary files. 5 KB 1 in use").is_some());
    }
}
