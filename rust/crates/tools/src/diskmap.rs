use crate::diskbin::{self, Bin};
use crate::diskfilter::{CATEGORIES, CLASSES, Filter, JUNK, SYSTEM, category, class_of, segments};
use crate::diskscan::{Node, Progress, real, scan, squarify};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, oklch};
use dh_core::ui::{self, Job};
use dh_core::{Cx, proc, sys};
use eframe::egui::{self, Align, Color32, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// Names from the root to an item.
type Names = Vec<String>;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum By {
    #[default]
    Category,
    Type,
}
impl By {
    fn len(self) -> usize {
        if self == Self::Category { CATEGORIES.len() } else { CLASSES.len() }
    }
    fn of(self, segs: &[String], name: &str) -> usize {
        if self == Self::Category { category(segs, false) } else { class_of(name) }
    }
    fn name(self, t: &I18n, i: usize) -> String {
        t.t(&if self == Self::Category { format!("diskmap.cat.{}", CATEGORIES[i]) } else { format!("diskmap.cls.{}", CLASSES[i].0) }).into()
    }
    fn color(self, i: usize) -> Color32 {
        let (l, c, h) = if self == Self::Category {
            [(0.33, 0.006, 80.0), (0.45, 0.075, 262.0), (0.46, 0.095, 305.0), (0.50, 0.075, 195.0), (0.50, 0.075, 95.0), (0.47, 0.085, 150.0), (0.64, 0.155, 48.0), (0.40, 0.005, 80.0)][i]
        } else if i == 8 {
            (0.36, 0.006, 80.0)
        } else {
            (0.47, 0.09, [300.0, 340.0, 200.0, 95.0, 262.0, 150.0, 40.0, 20.0][i])
        };
        oklch(l, c, h)
    }
}
const TAGS: [(&str, Color32); 4] = [("red", Color32::from_rgb(214, 84, 74)), ("yellow", Color32::from_rgb(217, 179, 72)), ("green", Color32::from_rgb(98, 170, 110)), ("blue", Color32::from_rgb(92, 142, 214))];

/// A rectangle of the map, laid out once and painted many times.
struct Cell {
    rect: Rect,
    up: Option<usize>,
    name: Box<str>,
    size: u64,
    dir: bool,
    tag: u8,
    color: Color32,
}

/// Totals of the folder on screen, and its largest files of each kind.
struct Summary {
    total: Vec<u64>,
    top: Vec<Vec<(u64, Names)>>,
}
const TOP: usize = 40;

type SumKey = (u64, Names, By);
type MapKey = (u64, Names, By, Option<usize>, [i32; 4]);

enum Done {
    Recycled(Names, u64, Result<(), String>),
    Exported(Result<bool, String>),
}

#[derive(Default)]
pub struct Page {
    root: Option<PathBuf>,
    /// Everything that was read, and the part the filter lets through (nothing when there is no filter).
    all: Option<Arc<Node>>,
    kept: Option<Arc<Node>>,
    /// Grows whenever what is shown changes.
    turn: u64,
    path: Names,
    back: Vec<Names>,
    forward: Vec<Names>,
    chosen: Option<Names>,
    /// Of the chosen item, when it is inside a Recycle Bin: where it came from.
    origin: Job<Option<PathBuf>>,
    came: Option<Option<PathBuf>>,
    scan: Job<Result<Node, String>>,
    progress: Arc<Progress>,
    started: Option<Instant>,
    took: f32,
    auto: Option<PathBuf>,
    by: By,
    light: Option<usize>,
    filter: String,
    /// The text the shown tree was made with.
    applied: String,
    bad: Option<String>,
    /// With the turn it started from.
    filtering: Job<(u64, Node)>,
    /// Colour asked for, given when nothing else holds the tree: a copy of a whole drive would freeze the window.
    mark: Option<(Names, u8)>,
    /// Colours from before scanning again.
    tags: Vec<(Names, u8)>,
    summing: Job<(SumKey, Summary)>,
    sum: Option<(SumKey, Summary)>,
    cells: Option<(MapKey, Vec<Cell>)>,
    work: Job<Done>,
    ask: Option<Names>,
    said: Option<(bool, String)>,
}

fn now() -> u32 {
    chrono::Utc::now().timestamp() as u32
}

fn summary(n: &Node, base: &Path, by: By) -> Summary {
    fn walk(n: &Node, by: By, segs: &mut Vec<String>, names: &mut Names, out: &mut Summary) {
        for c in &n.children {
            if by == By::Category || c.dir {
                segs.push(c.name.to_lowercase());
            }
            names.push(c.name.to_string());
            if c.dir {
                walk(c, by, segs, names, out);
            } else {
                let k = by.of(segs, &c.name);
                out.total[k] += c.size;
                let top = &mut out.top[k];
                if top.len() < TOP || top.last().is_some_and(|x| x.0 < c.size) {
                    let at = top.partition_point(|x| x.0 >= c.size);
                    top.insert(at, (c.size, names.clone()));
                    top.truncate(TOP);
                }
            }
            names.pop();
            if by == By::Category || c.dir {
                segs.pop();
            }
        }
    }
    let mut out = Summary { total: vec![0; by.len()], top: vec![vec![]; by.len()] };
    walk(n, by, &mut segments(&base.to_string_lossy()), &mut vec![], &mut out);
    out
}

const MAX_CELLS: usize = 12_000;
struct Plan<'a> {
    by: By,
    light: Option<usize>,
    segs: Vec<String>,
    out: &'a mut Vec<Cell>,
}
impl Plan<'_> {
    fn lay(&mut self, n: &Node, r: Rect, depth: usize, up: Option<usize>) {
        let sizes: Vec<f64> = n.children.iter().map(|c| c.size as f64).collect();
        for (c, (x, y, w, h)) in n.children.iter().zip(squarify(&sizes, (r.left(), r.top(), r.width(), r.height()))) {
            if w < 2.5 || h < 2.5 {
                continue; // too small to see: the folder shows through
            }
            if self.out.len() >= MAX_CELLS {
                return;
            }
            let rect = Rect::from_min_size(pos2(x, y), vec2(w, h)).shrink(0.75);
            self.segs.push(c.name.to_lowercase());
            let color = if c.dir {
                oklch(0.215 + 0.03 * depth.min(6) as f32, 0.005, 80.0)
            } else {
                let k = self.by.of(&self.segs, &c.name);
                if self.light.is_some_and(|l| l != k) { oklch(0.27, 0.004, 80.0) } else { self.by.color(k) }
            };
            self.out.push(Cell { rect, up, name: c.name.clone(), size: c.size, dir: c.dir, tag: c.tag, color });
            if c.dir && depth < 24 && w > 14.0 && h > 14.0 {
                let mut inner = rect.shrink(2.0);
                if titled(rect) {
                    inner.min.y += 15.0;
                }
                if inner.height() > 6.0 {
                    self.lay(c, inner, depth + 1, Some(self.out.len() - 1));
                }
            }
            self.segs.pop();
        }
    }
}
fn titled(r: Rect) -> bool {
    r.width() > 44.0 && r.height() > 16.0
}
/// The names from the folder on screen down to a cell.
fn chain(cells: &[Cell], i: usize) -> Names {
    let mut v: Names = std::iter::successors(Some(i), |i| cells[*i].up).map(|i| cells[i].name.to_string()).collect();
    v.reverse();
    v
}

fn csv(n: &Node, dir: &Path, t: &I18n, w: &mut impl Write) -> std::io::Result<()> {
    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    write!(w, "\u{feff}{}\r\n", t.tx("Caminho,Nome,Tamanho (bytes),Modificado", "Path,Name,Size (bytes),Modified"))?;
    let mut r = Ok(());
    n.each(dir, &mut |d, f| {
        if r.is_ok() {
            let when = if f.times[0] > 0 { crate::convert::iso(i64::from(f.times[0]) * 1000).unwrap_or_default() } else { String::new() };
            r = write!(w, "{},{},{},{when}\r\n", q(&d.join(&*f.name).to_string_lossy()), q(&f.name), f.size);
        }
    });
    r
}
fn report(n: &Node, dir: &Path, filter: &str, t: &I18n, w: &mut impl Write) -> std::io::Result<()> {
    write!(w, "{}: {}\r\nTotal: {}", t.t("diskmap.title"), dir.display(), t.bytes(n.size as f64))?;
    if !filter.is_empty() {
        write!(w, "  ({}: {filter})", t.t("diskmap.filterLabel"))?;
    }
    write!(w, "\r\n{}\r\n\r\n{}\r\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), t.tx("Itens deste nível", "Items of this level"))?;
    for c in &n.children {
        write!(w, "{:>10}  {:>5}%  {}{}\r\n", t.bytes(c.size as f64), t.num(c.size as f64 / n.size.max(1) as f64 * 100.0, 1), c.name, if c.dir { "\\" } else { "" })?;
    }
    let mut top: Vec<(u64, PathBuf)> = vec![];
    n.each(dir, &mut |d, f| {
        if top.len() < 100 || top.last().is_some_and(|x| x.0 < f.size) {
            top.insert(top.partition_point(|x| x.0 >= f.size), (f.size, d.join(&*f.name)));
            top.truncate(100);
        }
    });
    write!(w, "\r\n{}\r\n", t.tx("100 maiores arquivos", "100 largest files"))?;
    top.iter().try_for_each(|(s, p)| write!(w, "{:>10}  {}\r\n", t.bytes(*s as f64), p.display()))
}

impl Page {
    fn start(&mut self, ctx: &egui::Context, root: PathBuf) {
        self.progress.cancel.store(true, Relaxed); // one at a time
        let (by, filter) = (self.by, std::mem::take(&mut self.filter));
        // the same place again: stays in the folder, with the colours
        let (mut path, mut tags) = (vec![], vec![]);
        if self.root.as_ref() == Some(&root) {
            path = std::mem::take(&mut self.path);
            tags = std::mem::take(&mut self.tags);
            if let Some(n) = &self.all {
                tags.clear();
                n.tags(&mut vec![], &mut tags);
            }
        }
        *self = Self { root: Some(root.clone()), started: Some(Instant::now()), turn: self.turn + 1, by, filter, path, tags, ..Self::default() };
        let p = self.progress.clone();
        self.scan.start(ctx, move || {
            std::fs::read_dir(&root).map_err(|e| format!("{} ({e})", root.display()))?;
            Ok(scan(&root, &p))
        });
    }

    fn shown(&self) -> Option<&Arc<Node>> {
        self.kept.as_ref().or(self.all.as_ref())
    }
    fn dir(&self, n: &Node) -> PathBuf {
        real(n, &self.path)
    }

    fn go(&mut self, to: Names) {
        if to != self.path && self.shown().and_then(|n| n.at(&to)).is_some_and(|n| n.dir) {
            self.back.push(std::mem::replace(&mut self.path, to));
            self.forward.clear();
            self.pick(None);
        }
    }
    fn step(&mut self, forward: bool) {
        let from = if forward { &mut self.forward } else { &mut self.back };
        let Some(to) = from.pop() else { return };
        let was = std::mem::replace(&mut self.path, to);
        if forward { self.back.push(was) } else { self.forward.push(was) }
        self.pick(None);
    }
    fn up(&mut self) {
        if !self.path.is_empty() {
            let was = self.path.clone();
            self.go(self.path[..self.path.len() - 1].to_vec());
            self.pick(Some(was)); // stays on where you came from
        }
    }
    fn pick(&mut self, what: Option<Names>) {
        self.chosen = what;
        self.came = None;
        self.origin = Job::default();
    }

    /// The tree changed: what was made from it no longer holds.
    fn changed(&mut self) {
        self.turn += 1;
        if let Some(n) = self.shown().cloned() {
            while n.at(&self.path).is_none_or(|x| !x.dir) {
                self.path.pop();
            }
            if self.chosen.as_ref().is_some_and(|c| n.at(c).is_none()) {
                self.pick(None);
            }
        }
    }
    /// The same change in the whole tree and in the filtered one.
    fn edit(&mut self, f: impl Fn(&mut Node)) {
        for n in [&mut self.all, &mut self.kept].into_iter().flatten() {
            f(Arc::make_mut(n));
        }
        self.changed();
    }

    fn receive(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(r) = self.scan.poll() {
            self.took = self.started.map_or(0.0, |s| s.elapsed().as_secs_f32());
            if !self.progress.cancel.load(Relaxed) {
                match r {
                    Ok(Ok(mut n)) => {
                        for (p, tag) in std::mem::take(&mut self.tags) {
                            if let Some(x) = n.at_mut(&p) {
                                x.tag = tag;
                            }
                        }
                        self.all = Some(Arc::new(n));
                    }
                    Ok(Err(e)) => self.said = Some((false, format!("{} {e}", t.tx("O Windows não deixou ler este local:", "Windows did not let this place be read:")))),
                    Err(()) => self.said = Some((false, t.t("diskmap.fail").into())),
                }
                self.changed();
            }
        }
        if let Some(r) = self.filtering.poll() {
            match r {
                Ok((turn, n)) if turn == self.turn => self.kept = Some(Arc::new(n)),
                // something was deleted meanwhile: once more, with what is there now
                Ok(_) => {
                    self.kept = None;
                    self.applied.clear();
                }
                Err(()) => self.said = Some((false, t.t("diskmap.fail").into())),
            }
            self.changed();
        }
        if let Some(Ok(r)) = self.origin.poll() {
            self.came = Some(r);
        }
        if let Some(Ok(s)) = self.summing.poll() {
            self.sum = Some(s);
        }
        if let Some(r) = self.work.poll() {
            match r {
                Ok(Done::Recycled(names, size, Ok(()))) => {
                    self.edit(|n| _ = n.forget(&names));
                    self.said = Some((true, format!("{} ({}) {}. {}", names.last().map_or("", String::as_str), t.bytes(size as f64), t.t("diskmap.trashed"), t.tx("O espaço só é liberado quando a Lixeira for esvaziada.", "The space is only freed when the Recycle Bin is emptied."))));
                }
                Ok(Done::Recycled(.., Err(e)) | Done::Exported(Err(e))) => self.said = Some((false, e)),
                Ok(Done::Exported(Ok(true))) => self.said = Some((true, t.t("diskmap.exported").into())),
                Ok(Done::Exported(Ok(false))) => {}
                Err(()) => self.said = Some((false, t.t("diskmap.fail").into())),
            }
        }
        if !self.summing.running() && !self.filtering.running() && let Some((c, tag)) = self.mark.take() {
            self.edit(|n| if let Some(x) = n.at_mut(&c) { x.tag = if x.tag == tag { 0 } else { tag } });
        }
        // the filter follows the text, one run at a time
        if let Some(all) = self.all.as_ref().filter(|_| self.filter != self.applied && !self.filtering.running()) {
            self.applied = self.filter.clone();
            match Filter::parse(&self.filter, t) {
                Err(e) => self.bad = Some(e), // the last good result stays on screen
                Ok(f) => {
                    self.bad = None;
                    if f.is_empty() {
                        self.kept = None;
                        self.changed();
                    } else {
                        let (all, turn) = (all.clone(), self.turn);
                        self.filtering.start(ctx, move || (turn, f.apply(&all, now())));
                    }
                }
            }
        }
        let key = (self.turn, self.path.clone(), self.by);
        if let Some(n) = self.shown().filter(|_| !self.summing.running() && self.sum.as_ref().is_none_or(|s| s.0 != key)).cloned() {
            self.summing.start(ctx, move || {
                let s = n.at(&key.1).map_or(Summary { total: vec![0; key.2.len()], top: vec![vec![]; key.2.len()] }, |f| summary(f, &real(&n, &key.1), key.2));
                (key, s)
            });
        }
    }

    fn keys(&mut self, ui: &Ui, list: &[Names]) {
        if ui.memory(|m| m.focused()).is_some() || self.ask.is_some() {
            return;
        }
        let hit = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::ALT, Key::ArrowLeft) {
            self.step(false);
        } else if hit(Modifiers::ALT, Key::ArrowRight) {
            self.step(true);
        } else if hit(Modifiers::NONE, Key::Backspace) {
            self.up();
        } else if let Some(c) = self.chosen.clone().filter(|_| hit(Modifiers::NONE, Key::Enter)) {
            self.go(c);
        } else if self.chosen.is_some() && !self.work.running() && hit(Modifiers::NONE, Key::Delete) {
            self.ask = self.chosen.clone();
        }
        let by = isize::from(hit(Modifiers::NONE, Key::ArrowDown)) - isize::from(hit(Modifiers::NONE, Key::ArrowUp));
        if by != 0 && !list.is_empty() {
            let at = self.chosen.as_ref().and_then(|c| list.iter().position(|x| x == c));
            let to = at.map_or(0, |i| (i as isize + by).clamp(0, list.len() as isize - 1) as usize);
            self.pick(Some(list[to].clone()));
        }
        for (i, k) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4].into_iter().enumerate() {
            if hit(Modifiers::CTRL, k) {
                self.tag(i as u8 + 1);
            }
        }
    }
    fn tag(&mut self, tag: u8) {
        self.mark = self.chosen.clone().map(|c| (c, tag));
    }

    fn bar(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal_wrapped(|ui| {
            for (icon, key, on, act) in [("ChevronLeft", "diskmap.back", !self.back.is_empty(), 0), ("ChevronRight", "diskmap.forward", !self.forward.is_empty(), 1), ("ChevronUp", "diskmap.up", !self.path.is_empty(), 2)] {
                let r = ui.add_enabled(on, egui::Button::image(ui::icon_image(icon, 14.0, P.soft))).on_hover_text(t.t(key));
                crate::named(&r, t.t(key));
                if r.clicked() {
                    match act { 0 => self.step(false), 1 => self.step(true), _ => self.up() }
                }
            }
            let mut goto = None;
            if ui.link(self.root.as_ref().map(|r| r.to_string_lossy().into_owned()).unwrap_or_default()).clicked() {
                goto = Some(vec![]);
            }
            for (i, n) in self.path.iter().enumerate() {
                ui.label(RichText::new("›").color(P.muted));
                if ui.link(n).clicked() {
                    goto = Some(self.path[..=i].to_vec());
                }
            }
            if let Some(g) = goto {
                self.go(g);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let l = ui.label(t.t("diskmap.filterLabel"));
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t.t("diskmap.filter")).font(theme::mono(12.5)).desired_width(300.0).margin(8)).labelled_by(l.id);
            for (name, f) in [(t.tx("Mais de 1 GB", "Over 1 GB"), ">1gb"), (t.tx("Último dia", "Last day"), "m<1day"), (t.tx("Vídeos", "Videos"), ":class:video"), (t.tx("Compactados", "Archives"), ":class:archive"), (t.tx("Sem programas", "No programs"), "|:class:program")] {
                if dh_core::ui::small(ui, RichText::new(name).size(12.0)).on_hover_text(f).clicked() {
                    self.filter = f.into();
                }
            }
            if !self.filter.is_empty() && dh_core::ui::small(ui, t.t("diskmap.clear")).clicked() {
                self.filter.clear();
            }
            if self.filtering.running() {
                dh_core::ui::spinner(ui);
            }
            let free = !self.work.running();
            for (kind, name) in [("csv", "CSV"), ("txt", t.t("diskmap.exportTxt"))] {
                if ui::button(ui, name, free).clicked() {
                    self.export(ui.ctx(), t, kind);
                }
            }
        });
        if let Some(e) = &self.bad {
            ui::notice(ui, P.warn, e);
        }
        dh_core::ui::fold(t.t("diskmap.syntax")).show(ui, |ui| {
            for (s, k) in [("*.iso", "name"), ("\\temp", "folder"), (">100mb  <1gb", "size"), ("m<1week  c>1year  a>30d", "age"), (":class:video", "class"), (":attr:h  :attr:-r", "attr"), (":red  :tag:r+y", "tag"), ("|*.dll", "not"), (">1gb;:class:video", "join")] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{s:<26}")).font(theme::mono(12.0)));
                    ui::help(ui, t.t(&format!("diskmap.help.{k}")));
                });
            }
        });
    }

    fn export(&mut self, ctx: &egui::Context, t: &I18n, kind: &'static str) {
        let Some(n) = self.shown().cloned() else { return };
        let (t, path, filter) = (I18n::new(t.lang), self.path.clone(), if self.kept.is_some() { self.applied.clone() } else { String::new() });
        self.said = None;
        self.work.start(ctx, move || {
            let Some(to) = rfd::FileDialog::new().add_filter(kind, &[kind]).set_file_name(format!("disco.{kind}")).save_file() else { return Done::Exported(Ok(false)) };
            let _cut = proc::Busy::new("a gravação do relatório de disco", "the saving of the disk report");
            let write = || -> std::io::Result<()> {
                let mut w = std::io::BufWriter::new(std::fs::File::create(&to)?);
                let Some(f) = n.at(&path) else { return Ok(()) };
                let dir = real(&n, &path);
                if kind == "csv" { csv(f, &dir, &t, &mut w)? } else { report(f, &dir, &filter, &t, &mut w)? }
                w.flush()
            };
            Done::Exported(write().map(|()| true).map_err(|e| e.to_string()))
        });
    }

    fn map(&mut self, ui: &mut Ui, t: &I18n, n: &Node, size: egui::Vec2) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{}. {}", t.t("diskmap.title"), t.t("diskmap.navHint"))));
        let key = (self.turn, self.path.clone(), self.by, self.light, [rect.left(), rect.top(), rect.width(), rect.height()].map(|v| v as i32));
        if self.cells.as_ref().is_none_or(|c| c.0 != key) {
            let mut out = vec![];
            Plan { by: self.by, light: self.light, segs: segments(&self.dir(n).to_string_lossy()), out: &mut out }.lay(n.at(&self.path).unwrap_or(n), rect, 0, None);
            self.cells = Some((key, out));
        }
        let cells = &self.cells.as_ref().expect("just laid out").1;
        let p = ui.painter().with_clip_rect(rect);
        for c in cells {
            p.rect_filled(c.rect, 3.0, c.color);
            if titled(c.rect) {
                let clip = p.with_clip_rect(c.rect.shrink(2.0));
                clip.text(c.rect.min + vec2(5.0, 2.0), egui::Align2::LEFT_TOP, &c.name, theme::medium(11.0), P.strong);
                if c.rect.width() > 170.0 {
                    clip.text(c.rect.right_top() + vec2(-5.0, 2.0), egui::Align2::RIGHT_TOP, t.bytes(c.size as f64), theme::mono(10.5), P.text);
                }
            }
            if c.tag > 0 {
                p.rect_stroke(c.rect, 3.0, Stroke::new(1.5, TAGS[c.tag as usize - 1].1), StrokeKind::Inside);
            }
        }
        let full = |i| [self.path.clone(), chain(cells, i)].concat();
        if let Some(c) = &self.chosen
            && let Some(i) = (0..cells.len()).filter(|i| c.last().is_some_and(|l| **l == *cells[*i].name)).find(|i| full(*i) == *c)
        {
            p.rect_stroke(cells[i].rect, 3.0, Stroke::new(2.0, P.strong), StrokeKind::Inside);
        }
        let Some(i) = resp.hover_pos().and_then(|at| cells.iter().rposition(|c| c.rect.contains(at))) else { return };
        p.rect_stroke(cells[i].rect, 3.0, Stroke::new(1.5, P.corona), StrokeKind::Inside);
        let mut to = full(i);
        let tip = format!("{}\n{}", chain(cells, i).join("\\"), t.bytes(cells[i].size as f64));
        let dir = cells[i].dir;
        if resp.double_clicked() {
            if !dir {
                to.pop(); // a file: its folder
            }
            self.go(to);
        } else if resp.clicked() {
            self.pick(Some(to));
        }
        resp.on_hover_text_at_pointer(tip);
    }

    fn details(&mut self, ui: &mut Ui, t: &I18n) {
        // sizes of what is really there, not of what the filter shows
        let Some((c, all)) = self.chosen.clone().zip(self.all.clone()) else { return };
        let Some(x) = all.at(&c) else { return };
        let p = real(&all, &c);
        ui::section(ui, &x.name);
        let cat = category(&segments(&p.to_string_lossy()), x.dir);
        let day = |s: u32| if s == 0 { "--".into() } else { crate::convert::local(i64::from(s) * 1000).unwrap_or("--".into()) };
        let attrs: Vec<&str> = [(2, "hidden"), (4, "system"), (1, "readonly"), (0x800, "compressed"), (0x4000, "encrypted"), (0x40_1000, "offline"), (0x400, "link")].iter().filter(|a| x.attr & a.0 != 0).map(|a| a.1).collect();
        let mut rows = vec![
            (t.t("diskmap.size").into(), t.bytes(x.size as f64)),
            (t.t("diskmap.type").into(), if x.dir { format!("{} {}", t.num(f64::from(x.files), 0), t.t("diskmap.files")) } else { By::Type.name(t, class_of(&x.name)) }),
            (t.tx("Categoria", "Category").into(), By::Category.name(t, cat)),
            (t.t("diskmap.modified").into(), day(x.times[0])),
            (t.t("diskmap.created").into(), day(x.times[1])),
        ];
        if !attrs.is_empty() {
            rows.push((t.t("diskmap.attrs").into(), attrs.iter().map(|a| t.t(&format!("diskmap.attr.{a}")).to_string()).collect::<Vec<_>>().join(", ")));
        }
        ui::facts(ui, "item", &rows);
        ui.add(egui::Label::new(RichText::new(p.to_string_lossy()).font(theme::mono(11.0)).color(P.muted)).wrap());
        match cat {
            SYSTEM => _ = ui::help(ui, t.t("diskmap.cat.systemHint")),
            JUNK => _ = ui::help(ui, t.t("diskmap.cat.junkHint")),
            _ => {}
        }
        if matches!(diskbin::bin_place(&p), Some(Bin::Item { .. })) {
            match &self.came {
                None if !self.origin.running() => self.origin.start(ui.ctx(), { let p = p.clone(); move || diskbin::deleted_from(&p) }),
                None => {}
                Some(Some(o)) => _ = ui::help(ui, &format!("{} {}", t.t("diskmap.bin.from"), o.display())),
                Some(None) => _ = ui::help(ui, t.tx("Item órfão da Lixeira: o Windows perdeu o registro dele, então ele não aparece na Lixeira. A Limpeza do DarkHub também esvazia estes.", "Orphaned Recycle Bin item: Windows lost its record, so it does not show in the bin. DarkHub's Deep clean empties these too.")),
            }
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.t("diskmap.tag")).color(P.muted));
            for (i, (name, color)) in TAGS.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                let name = t.t(&format!("diskmap.tagColor.{name}")).to_string();
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, usize::from(x.tag) == i + 1, &name));
                ui.painter().circle_filled(r.center(), 7.0, *color);
                if usize::from(x.tag) == i + 1 || resp.has_focus() {
                    ui.painter().circle_stroke(r.center(), 8.5, Stroke::new(1.5, P.strong));
                }
                if resp.on_hover_text(format!("{name} (Ctrl+{})", i + 1)).clicked() {
                    self.tag(i as u8 + 1);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if x.dir && ui::button(ui, t.t("diskmap.openIn"), true).clicked() {
                self.go(c.clone());
            }
            if ui::button(ui, t.t(if x.dir { "diskmap.openFolder" } else { "diskmap.openFile" }), true).clicked() && !sys::open_path(&p) {
                self.said = Some((false, t.t("diskmap.fail").into()));
            }
            if ui::button(ui, t.t("diskmap.reveal"), true).clicked() {
                sys::show_in_folder(&p);
            }
            if ui::button(ui, t.t("diskmap.copy"), true).clicked() {
                ui.ctx().copy_text(p.to_string_lossy().into_owned());
                self.said = Some((true, t.t("diskmap.copied").into()));
            }
            if ui::danger(ui, t.t("diskmap.trash"), !self.work.running()).clicked() {
                self.ask = Some(c.clone());
            }
        });
        ui.separator();
    }

    fn confirm(&mut self, ui: &Ui, t: &I18n) {
        let Some((c, all)) = self.ask.clone().zip(self.all.clone()) else { return };
        let Some(x) = all.at(&c) else { return self.ask = None };
        let p = real(&all, &c);
        let mut s = format!("{}\n\n{}", p.display(), t.bytes(x.size as f64));
        if x.dir {
            s += &format!(", {} {}", t.num(f64::from(x.files), 0), t.t("diskmap.files"));
        }
        if x.cloud {
            s += &format!("\n\n{}", t.tx("Há arquivos que estão só na nuvem: eles não ocupam espaço aqui, e apagar daqui também os tira da nuvem.", "Some files are only in the cloud: they take no space here, and deleting them here also removes them from the cloud."));
        }
        if self.kept.is_some() && x.dir {
            s += &format!(". {}", t.tx("A pasta vai inteira, não só o que o filtro mostra.", "The whole folder goes, not only what the filter shows."));
        }
        if category(&segments(&p.to_string_lossy()), x.dir) == SYSTEM {
            s += &format!("\n\n{}", t.t("diskmap.cat.systemTrashWarn"));
        }
        if let Some(yes) = ui::confirm(ui.ctx(), t, "disk-trash", t.t("diskmap.trashConfirm"), &s, t.t("diskmap.trashYes")) {
            self.ask = None;
            if yes {
                self.said = None;
                let (t, size) = (I18n::new(t.lang), x.size);
                self.work.start(ui.ctx(), move || {
                    let _cut = proc::Busy::new("um envio para a Lixeira", "a move to the Recycle Bin");
                    Done::Recycled(c, size, diskbin::recycle(&p, size, &t))
                });
            }
        }
    }

    fn side(&mut self, ui: &mut Ui, t: &I18n, n: &Node) {
        self.details(ui, t);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.t("diskmap.colorBy")).size(12.0).color(P.muted));
            let was = self.by;
            dh_core::ui::choice(ui, &mut self.by, By::Category, t.t("diskmap.colorByCategory"));
            dh_core::ui::choice(ui, &mut self.by, By::Type, t.t("diskmap.colorByType"));
            if was != self.by {
                self.light = None;
            }
        });
        let sum = self.sum.as_ref().filter(|s| s.0.2 == self.by).map(|s| &s.1);
        if let Some(s) = sum {
            let mut order: Vec<usize> = (0..self.by.len()).filter(|i| s.total[*i] > 0).collect();
            order.sort_by_key(|i| std::cmp::Reverse(s.total[*i]));
            for i in order {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, 3.0, self.by.color(i));
                    let on = self.light == Some(i);
                    if dh_core::ui::pick(ui, on, self.by.name(t, i)).clicked() {
                        self.light = (!on).then_some(i);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(t.bytes(s.total[i] as f64)).font(theme::mono(12.0))));
                });
            }
        } else {
            dh_core::ui::spinner(ui);
        }
        ui.separator();
        let folder = n.at(&self.path).unwrap_or(n);
        // a kind was chosen: its largest files at any depth; otherwise what is in this folder
        let list: Vec<(u64, Names, bool)> = match (self.light, sum) {
            (Some(i), Some(s)) => s.top[i].iter().map(|(size, p)| (*size, p.clone(), false)).collect(),
            _ => folder.children.iter().take(300).map(|c| (c.size, vec![c.name.to_string()], c.dir)).collect(),
        };
        ui::section(ui, &self.light.map_or(t.t("diskmap.largest").into(), |i| format!("{}: {}", t.t("diskmap.cat.largestOf"), self.by.name(t, i))));
        let full: Vec<Names> = list.iter().map(|x| [&self.path[..], &x.1[..]].concat()).collect();
        self.keys(ui, &full);
        if list.is_empty() {
            ui::help(ui, t.t(if self.light.is_some() { "diskmap.cat.none" } else { "diskmap.empty" }));
        }
        let mut goto = None;
        for ((size, names, dir), full) in list.iter().zip(full) {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(t.bytes(*size as f64)).font(theme::mono(12.0)));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let on = self.chosen.as_ref() == Some(&full);
                        let r = ui.add(egui::Button::selectable(on, RichText::new(format!("{}{}", names.last().map_or("", String::as_str), if *dir { "\\" } else { "" })).color(if *dir { P.text } else { P.soft })).truncate()).on_hover_text(names.join("\\"));
                        if r.double_clicked() && *dir {
                            goto = Some(full);
                        } else if r.clicked() {
                            self.pick(Some(full));
                        }
                    });
                });
            });
        }
        let more = folder.children.len().saturating_sub(300);
        if self.light.is_none() && more > 0 {
            ui::help(ui, &format!("+ {} {}", t.num(more as f64, 0), t.t("diskmap.smaller")));
        }
        if let Some(g) = goto {
            self.go(g);
        }
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        if Path::new(t).is_dir() {
            self.auto = Some(t.into());
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("diskmap.title"), t.t("diskmap.subtitle"));
        if let Some(r) = self.auto.take() {
            self.start(ui.ctx(), r);
        }
        self.receive(ui.ctx(), t);
        let busy = self.scan.running();
        let volumes = cx.sensors.snapshot().volumes;
        ui.horizontal_wrapped(|ui| {
            // first: the drives come a moment later and would push it from under the pointer
            if ui::button(ui, t.t("diskmap.pickFolder"), !busy).clicked() && let Some(d) = rfd::FileDialog::new().pick_folder() {
                self.start(ui.ctx(), d);
            }
            for v in &volumes {
                if ui::button(ui, &format!("{}  {} {}", v.mount, t.bytes(v.free as f64), t.t("diskmap.freeShort")), !busy).clicked() {
                    self.start(ui.ctx(), v.mount.clone().into());
                }
            }
            if let Some(r) = self.root.clone().filter(|_| self.all.is_some()) && ui::button(ui, t.t("diskmap.rescan"), !busy && !self.work.running()).clicked() {
                self.start(ui.ctx(), r);
            }
            if busy && ui::danger(ui, t.tx("Parar", "Stop"), true).clicked() {
                self.progress.cancel.store(true, Relaxed);
            }
        });
        if let Some((ok, s)) = &self.said {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        if busy {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(format!("{} {} · {}", t.num(self.progress.files.load(Relaxed) as f64, 0), t.tx("arquivos lidos", "files read"), t.bytes(self.progress.bytes.load(Relaxed) as f64)));
            });
            return;
        }
        let Some(n) = self.shown().cloned() else {
            ui::help(ui, t.tx("Escolha uma unidade ou pasta para começar.", "Choose a drive or folder to start."));
            return;
        };
        let folder = n.at(&self.path).unwrap_or(&n);
        let mut line = format!("{} {} · {} · {} s", t.num(f64::from(folder.files), 0), t.t("diskmap.files"), t.bytes(folder.size as f64), t.num(f64::from(self.took), 1));
        let denied = self.progress.denied.load(Relaxed);
        if denied > 0 {
            line += &format!(" · {} {}", t.num(denied as f64, 0), t.t("diskmap.denied"));
        }
        // a whole drive also says what is free and what could not be seen (system files, restore points)
        if let Some(v) = volumes.iter().find(|v| self.path.is_empty() && self.kept.is_none() && Path::new(&v.mount) == Path::new(&*n.name)) {
            line += &format!(" · {}: {}", t.t("diskmap.free"), t.bytes(v.free as f64));
            let hidden = v.total.saturating_sub(v.free).saturating_sub(n.size);
            if hidden > v.total / 500 {
                line += &format!(" · {}: {}", t.t("diskmap.unknown"), t.bytes(hidden as f64));
            }
        }
        ui.label(RichText::new(line).font(theme::mono(12.0)).color(P.soft)).on_hover_text(t.t("diskmap.deniedHelp"));
        self.bar(ui, t);
        // the bar may have changed the folder
        let Some(n) = self.shown().cloned() else { return };
        ui.horizontal_top(|ui| {
            let h = (ui.ctx().content_rect().height() - ui.cursor().top() - 24.0).max(320.0);
            let side = 310.0;
            self.map(ui, t, &n, vec2((ui.available_width() - side - 14.0).max(200.0), h));
            ui.vertical(|ui| {
                ui.set_width(side);
                egui::ScrollArea::vertical().id_salt("side").max_height(h).auto_shrink([false, true]).show(ui, |ui| self.side(ui, t, &n));
            });
        });
        self.confirm(ui, t);
        if self.mark.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::Dir;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    fn sample(d: &Path) {
        std::fs::create_dir_all(d.join("Movies\\old")).unwrap();
        std::fs::write(d.join("Movies\\a.mkv"), vec![0; 90_000]).unwrap();
        std::fs::write(d.join("Movies\\old\\b.zip"), vec![0; 40_000]).unwrap();
        std::fs::write(d.join("say, hi.txt"), vec![0; 20_000]).unwrap();
    }

    #[test]
    fn totals_reports_and_layout() {
        let d = Dir::new("map");
        sample(&d.0);
        let n = scan(&d.0, &Progress::default());
        let s = summary(&n, Path::new("E:\\"), By::Type);
        assert_eq!((s.total[0], s.total[3], s.total[6]), (90_000, 40_000, 20_000));
        assert_eq!(s.top[3], [(40_000, ["Movies", "old", "b.zip"].map(String::from).to_vec())]);
        let s = summary(&n, Path::new("E:\\"), By::Category);
        assert_eq!((s.total[3], s.total[4]), (110_000, 40_000));
        let mut out = vec![];
        csv(&n, Path::new("E:\\"), &I18n::new(Lang::En), &mut out).unwrap();
        let c = String::from_utf8(out).unwrap();
        assert!(c.starts_with('\u{feff}') && c.lines().count() == 4 && c.contains("\"E:\\say, hi.txt\",\"say, hi.txt\",20000,20"), "{c}");
        let mut out = vec![];
        report(&n, Path::new("E:\\"), "", &I18n::new(Lang::En), &mut out).unwrap();
        let r = String::from_utf8(out).unwrap();
        assert!(r.contains("Movies\\\r\n") && r.contains("E:\\Movies\\old\\b.zip"), "{r}");
        let mut cells = vec![];
        Plan { by: By::Category, light: None, segs: vec![], out: &mut cells }.lay(&n, Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0)), 0, None);
        assert_eq!(cells.len(), 5);
        let i = cells.iter().position(|c| &*c.name == "b.zip").unwrap();
        assert_eq!(chain(&cells, i), ["Movies", "old", "b.zip"]);
    }

    /// Scan, choose, filter, enter a folder and go back; asking to delete and cancelling leaves the file alone.
    #[test]
    fn walks_the_map() {
        let d = Dir::new("mapui");
        sample(&d.0);
        let mut page = Page::default();
        dh_core::Page::open_tab(&mut page, &d.0.to_string_lossy());
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut first = true;
        let mut h = Harness::builder().with_size(vec2(1300.0, 1000.0)).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(Lang::En), sensors: &sensors, go: &mut None });
        }, page);
        let wait = |h: &mut Harness<'_, Page>, what: &str, f: &dyn Fn(&Page) -> bool| {
            for _ in 0..500 {
                h.step();
                if f(h.state()) {
                    return h.run_steps(4);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("waited too long for {what}");
        };
        wait(&mut h, "the scan", &|p| p.sum.is_some());
        h.get_by_label("Movies\\").click();
        h.run_steps(4);
        assert_eq!(h.state().chosen, Some(vec!["Movies".to_string()]));
        h.get_by_label("Open in the map").click();
        h.run_steps(4);
        assert_eq!(h.state().path, ["Movies"]);
        h.key_press(Key::Backspace);
        h.run_steps(4);
        assert!(h.state().path.is_empty() && h.state().chosen.is_some());
        h.key_press_modifiers(Modifiers::CTRL, Key::Num3);
        wait(&mut h, "the colour", &|p| p.all.as_ref().is_some_and(|a| a.at(&["Movies"]).is_some_and(|x| x.tag == 3)));
        h.get_by_label("Scan again").click();
        h.step();
        wait(&mut h, "the scan again, with the colour", &|p| p.all.as_ref().is_some_and(|a| a.at(&["Movies"]).is_some_and(|x| x.tag == 3)) && p.sum.is_some());
        h.get_by_label("Movies\\").click();
        h.run_steps(4);
        h.key_press(Key::Delete);
        h.run_steps(3);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().ask.is_none() && d.0.join("Movies\\a.mkv").exists() && !h.state().work.running());
        h.state_mut().filter = ":green;:class:archive".into();
        wait(&mut h, "the filter", &|p| p.kept.as_ref().is_some_and(|k| k.size == 40_000));
        h.state_mut().filter = "|".into();
        wait(&mut h, "no filter", &|p| p.kept.is_none() && p.applied == "|");
        h.state_mut().filter = ">oops".into();
        wait(&mut h, "the error", &|p| p.bad.is_some());
    }
}
