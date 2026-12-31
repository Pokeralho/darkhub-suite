//! The disk map: a drive or a folder as blocks that appear and split while it is read.
use crate::diskbin::{self, Bin};
use crate::diskdrives::{self, Drive, FOLDERS, More};
use crate::diskfilter::{CATEGORIES, CLASSES, Filter, JUNK, SYSTEM};
use crate::diskplan::{self, Glide, HEAD, Looks, NONE, Order, Paint, Plan, Want, What, key_of, titled};
use crate::diskscan::{Node, Scan, real};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Cx, motion, nav, proc, sensors, settings, sys, user};
use eframe::egui::emath::GuiRounding;
use eframe::egui::{self, Color32, Context, FontId, Id, Key, Label, Mesh, Modifiers, PointerButton, Pos2, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Names from the root to an item.
type Names = Vec<String>;
/// The colours that the person can give to an item.
const TAGS: [(&str, Color32); 4] = [("red", Color32::from_rgb(226, 88, 78)), ("yellow", Color32::from_rgb(232, 190, 76)), ("green", Color32::from_rgb(104, 190, 118)), ("blue", Color32::from_rgb(96, 154, 236))];
/// Icon of each class of file, in the order of `CLASSES`.
const ICONS: [&str; 9] = ["Film", "Music", "Image", "Archive", "AppWindow", "Code", "FileText", "Server", "File"];
/// Side of the smallest block, from a few large ones to as many as can be told apart.
const DETAIL: [f32; 6] = [18.0, 12.0, 8.0, 5.5, 4.0, 3.0];
/// Maps that are kept: the one on screen and the last ones before it, as long as those have no more items than this all together.
/// An item takes about 140 bytes.
const KEPT: (usize, u32) = (3, 4_000_000);

/// What the person asked for. It is done when the frame is drawn.
enum Act {
    // of the page
    /// Reads this place, or goes back to its map.
    Open(PathBuf),
    /// The drives and folders to choose from.
    Places,
    /// Asks again which drives and folders there are.
    Ask,
    /// A folder chosen in a window of Windows.
    Browse,
    /// The page that empties the bin.
    Clean,
    By(usize),
    Detail(bool),
    Free(bool),
    // of the map on screen
    Go(Names),
    Step(bool),
    Up,
    Pick(Option<Names>),
    /// Shows what this folder has where it is, also the small things.
    Unfold(u64),
    /// Pauses the reading, goes on with it or starts it again.
    Read,
    Again,
    Lit(Option<usize>),
    List(bool),
    Text(String),
    Tag(u8),
    Bin,
    Do(Do),
    Export(&'static str),
}
#[derive(Clone, Copy)]
enum Do {
    Open,
    Show,
    Copy,
    About,
}
type Acts = Vec<Act>;

/// What is remembered between two runs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// The last folders that were read.
    folders: Vec<PathBuf>,
    /// Colours: 0 by category, 1 by type of file.
    by: usize,
    detail: usize,
    free: bool,
    /// The colours that the person gave, by the place that was read. The last one changed is the first.
    tags: Vec<(PathBuf, HashMap<u64, u8>)>,
}
impl Default for Saved {
    fn default() -> Self {
        Self { folders: vec![], by: 0, detail: 3, free: false, tags: vec![] }
    }
}
impl Saved {
    fn tagged(&mut self, root: &Path, tags: &HashMap<u64, u8>) {
        self.tags.retain(|x| !same(&x.0, root));
        if !tags.is_empty() {
            self.tags.insert(0, (root.into(), tags.clone()));
            self.tags.truncate(20);
        }
    }
    fn tags_of(&self, root: &Path) -> HashMap<u64, u8> {
        self.tags.iter().find(|x| same(&x.0, root)).map(|x| x.1.clone()).unwrap_or_default()
    }
}

/// Something worked out from the tree on another thread: again when what it came from changed, and now and then while the tree grows.
struct Again<K, T> {
    job: Job<(T, Duration)>,
    from: Option<K>,
    at: Instant,
    pace: Duration,
}
impl<K, T> Default for Again<K, T> {
    fn default() -> Self {
        Self { job: Job::default(), from: None, at: Instant::now(), pace: Duration::ZERO }
    }
}
impl<K: PartialEq, T: Send + 'static> Again<K, T> {
    fn due(&self, k: &K, live: bool) -> bool {
        !self.job.running() && (self.from.as_ref() != Some(k) || live && self.at.elapsed() >= self.pace)
    }
    fn start(&mut self, ctx: &Context, k: K, work: impl FnOnce() -> T + Send + 'static) {
        (self.from, self.at) = (Some(k), Instant::now());
        self.job.start(ctx, move || {
            let t = Instant::now();
            (work(), t.elapsed())
        });
    }
    /// The next one begins `least` milliseconds after this one did, or later when it takes long.
    fn poll(&mut self, least: u64) -> Option<T> {
        let (v, took) = self.job.poll()?.ok()?;
        self.pace = Duration::from_millis(least).max(took * 3);
        Some(v)
    }
}

// ---- totals and reports ----

/// What the folder on screen has.
struct Sum {
    /// Bytes by category and by class.
    total: [Vec<u64>; 2],
    /// The largest files at any depth: of all, then of each category, then of each class.
    top: Vec<Vec<Big>>,
    /// What is right inside, the largest first, and how many more there are.
    here: Vec<Big>,
    more: usize,
}
struct Big {
    size: u64,
    /// From the folder on screen.
    names: Names,
    dir: bool,
    /// Category and class.
    kind: [u8; 2],
}
fn sum(n: &Node) -> Sum {
    type Tops = Vec<Vec<(u64, Vec<u32>)>>;
    fn walk(n: &Node, place: &mut Vec<u32>, total: &mut [Vec<u64>; 2], top: &mut Tops) {
        for (i, c) in n.here() {
            place.push(i);
            if c.dir() {
                walk(c, place, total, top);
            } else {
                let (size, a, b) = (c.size(), c.category(), c.class());
                total[0][a] += size;
                total[1][b] += size;
                for (l, most) in [(0, 100), (1 + a, 40), (1 + CATEGORIES.len() + b, 40)] {
                    let list = &mut top[l];
                    if size > 0 && (list.len() < most || list.last().is_some_and(|x| x.0 < size)) {
                        list.insert(list.partition_point(|x| x.0 >= size), (size, place.clone()));
                        list.truncate(most);
                    }
                }
            }
            place.pop();
        }
    }
    let (mut total, mut top) = ([vec![0; CATEGORIES.len()], vec![0; CLASSES.len()]], vec![vec![]; 1 + CATEGORIES.len() + CLASSES.len()]);
    walk(n, &mut vec![], &mut total, &mut top);
    let big = |size, place: &[u32]| {
        let mut x = n;
        let names = place.iter().filter_map(|i| { x = x.list().get(*i as usize)?; Some(x.name.to_string()) }).collect();
        Big { size, names, dir: x.dir(), kind: [x.category() as u8, x.class() as u8] }
    };
    let mut all: Vec<(u64, u32)> = n.here().map(|(i, c)| (c.size(), i)).collect();
    all.sort_by_key(|x| (std::cmp::Reverse(x.0), x.1));
    Sum { total, top: top.iter().map(|l| l.iter().map(|x| big(x.0, &x.1)).collect()).collect(), more: all.len().saturating_sub(300), here: all.iter().take(300).map(|x| big(x.0, &[x.1])).collect() }
}

fn csv(n: &Node, dir: &Path, t: &I18n, w: &mut impl Write) -> std::io::Result<()> {
    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    // a file called "=..." would run as a formula in the spreadsheet; the path beside it has the name as it is
    let name = |s: &str| if s.starts_with(['=', '+', '-', '@']) { q(&format!("'{s}")) } else { q(s) };
    let sep = t.tx(";", ","); // what Excel expects in each language
    write!(w, "\u{feff}{}\r\n", t.tx("Caminho;Nome;Tamanho (bytes);Modificado", "Path,Name,Size (bytes),Modified"))?;
    let mut r = Ok(());
    n.each(dir, &mut |d, f| {
        if r.is_ok() {
            // the hour of this PC, in a form that spreadsheets take for a date
            let when = chrono::DateTime::from_timestamp(f.times[0].into(), 0).filter(|_| f.times[0] > 0).map_or(String::new(), |d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string());
            r = write!(w, "{}{sep}{}{sep}{}{sep}{when}\r\n", q(&d.join(&*f.name).to_string_lossy()), name(&f.name), f.size());
        }
    });
    r
}
/// `whole`: everything in the folder was read.
fn report(n: &Node, dir: &Path, filter: &str, whole: bool, t: &I18n, w: &mut impl Write) -> std::io::Result<()> {
    write!(w, "{}: {}\r\nTotal: {}", t.t("diskmap.title"), dir.display(), t.bytes(n.size() as f64))?;
    if !filter.is_empty() {
        write!(w, "  ({}: {filter})", t.t("diskmap.filterLabel"))?;
    }
    write!(w, "\r\n{}\r\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"))?;
    if !whole {
        write!(w, "{}\r\n", t.tx("A leitura não tinha acabado: faltam itens aqui.", "The reading was not over: some items are missing here."))?;
    }
    write!(w, "\r\n{}\r\n", t.tx("Itens deste nível", "Items of this level"))?;
    let mut here: Vec<&Node> = n.here().map(|x| x.1).collect();
    here.sort_by_key(|c| std::cmp::Reverse(c.size()));
    for c in here {
        write!(w, "{:>10}  {:>5}%  {}{}\r\n", t.bytes(c.size() as f64), t.num(c.size() as f64 / n.size().max(1) as f64 * 100.0, 1), c.name, if c.dir() { "\\" } else { "" })?;
    }
    write!(w, "\r\n{}\r\n", t.tx("100 maiores arquivos", "100 largest files"))?;
    sum(n).top[0].iter().try_for_each(|b| write!(w, "{:>10}  {}\r\n", t.bytes(b.size as f64), b.names.iter().fold(dir.to_path_buf(), |p, n| p.join(n)).display()))
}

/// A report takes its place only when it is whole: a full disk leaves no half of one, nor costs the older one with this name.
fn save(to: &Path, write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>) -> std::io::Result<()> {
    let part = to.with_added_extension(format!("{}.part", std::process::id()));
    let done = (|| {
        let mut w = std::io::BufWriter::new(std::fs::File::create(&part)?);
        write(&mut w)?;
        w.into_inner()?.sync_all()?;
        std::fs::rename(&part, to)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

// ---- one map ----

/// What a plan was made from.
#[derive(PartialEq)]
struct Stamp {
    edition: u32,
    turn: u32,
    key: u64,
    size: [i32; 2],
    detail: usize,
    live: bool,
    rest: Vec<(What, u64)>,
}
/// Blocks on their way to the places of a new plan.
struct Way {
    glide: Glide,
    from: f64,
    lasts: f32,
    /// At one speed until the next plan of a map that grows; otherwise it slows down as it gets there.
    steady: bool,
    /// How far they are in the picture on screen, 0..1.
    part: f32,
}
/// What was under the first press: the map may move before the second one of a double click.
#[derive(Clone)]
struct Press {
    at: f64,
    what: What,
    key: u64,
    up: u64,
    names: Option<Names>,
    closed: bool,
}
enum Said {
    Good(String),
    /// It was done, but not all of it.
    Part(String),
    Bad(String),
    /// Something went to the bin: the way to empty it goes along.
    Binned(String),
}
/// What the picture that is kept was painted for.
type Look = (usize, Vec2, Pos2, usize, Option<usize>, Option<u64>, f32);

/// A place and everything done to its map. One that was left stays as it was, so that going back to it is at once.
struct Map {
    root: PathBuf,
    /// When it came on screen for the first time.
    born: f64,
    scan: Arc<Scan>,
    /// Of a whole drive: the name it has.
    label: Option<String>,
    /// Paused by the person, and not because another place was opened.
    held: bool,
    /// Read again: the old picture stays until this moment, or until there is this much to show.
    hold: Option<(Instant, u64)>,
    /// Goes up when the tree on screen is another one, and when something in it changed.
    edition: u32,
    turn: u32,

    /// The filter: what is written, the last text that was looked at and why it makes no sense, and the last one that does.
    text: String,
    read: String,
    bad: Option<String>,
    filter: Option<(String, Arc<Filter>)>,
    sift: Again<(String, u32, bool), Node>,
    /// A tree with only what passes.
    kept: Option<Arc<Node>>,

    path: Names,
    back: Vec<Names>,
    forward: Vec<Names>,
    /// Just entered: the next plan puts this folder in order.
    fresh: bool,
    chosen: Option<Names>,
    /// The panel at the side, and when it opens: a moment after the first click, not to move the map under a second one.
    panel: bool,
    due: Option<f64>,
    opened: HashSet<u64>,
    tags: HashMap<u64, u8>,
    lit: Option<usize>,
    list: bool,

    plans: Again<Stamp, (Plan, Order)>,
    order: Option<Order>,
    plan: Option<Arc<Plan>>,
    way: Option<Way>,
    /// The folder that is being entered, as it was: the new blocks grow over it.
    behind: Option<Arc<Mesh>>,
    mesh: Option<(Option<Look>, Arc<Mesh>)>,
    /// Where each block of the plan is now, from the corner of a map of this size; and for which plan and size that is settled.
    shown: Vec<Rect>,
    room: Vec2,
    settled: Option<(usize, Vec2)>,
    window: Vec2,
    press: Option<Press>,
    /// The keyboard came to the map: it shows a ring, which a click does not need.
    ring: bool,
    wheel: f32,
    /// What a folder has, with the way to it: another one may be on screen by the time it is known.
    sums: Again<(u32, u32, u64, bool), (Names, Sum)>,
    sum: Option<Arc<(Names, Sum)>>,

    /// The question before something goes to the bin.
    ask: bool,
    work: Job<(Names, Result<u64, String>)>,
    leaving: Option<u64>,
    /// Went to the bin from here: it is still on the disk, until the bin of that drive is found empty.
    binned: u64,
    emptied: u64,
    /// To be looked at again: the person may have emptied it. The answer is how much of `binned` is gone.
    look: bool,
    bin: Job<u64>,
    /// Saved, and whether the reading was over by then.
    export: Ask<Result<bool, String>>,
    doing: Job<Option<String>>,
    /// Where an item of the bin was before. None inside: not known yet.
    origin: Job<Option<PathBuf>>,
    came: Option<(Names, Option<Option<PathBuf>>)>,
    find: bool,
    /// The help of the filter was asked for; whether it is on screen.
    hints: bool,
    hinting: bool,
    said: Option<Said>,
    /// Height of what is under the map, as it was in the last frame.
    foot: f32,
}

fn scan(ctx: &Context, root: &Path) -> Arc<Scan> {
    let ctx = ctx.clone();
    Scan::start(root, move || ctx.request_repaint_of(egui::ViewportId::ROOT))
}

impl Map {
    fn new(ctx: &Context, root: PathBuf) -> Self {
        Self {
            scan: scan(ctx, &root), root, born: ctx.input(|i| i.time), label: None, held: false, hold: None, edition: 0, turn: 0,
            text: String::new(), read: String::new(), bad: None, filter: None, sift: Again::default(), kept: None,
            path: vec![], back: vec![], forward: vec![], fresh: false, chosen: None, panel: false, due: None, opened: HashSet::new(), tags: HashMap::new(), lit: None, list: false,
            plans: Again::default(), order: None, plan: None, way: None, behind: None, mesh: None, shown: vec![], room: Vec2::ZERO, settled: None, window: Vec2::ZERO, press: None, ring: false, wheel: 0.0, sums: Again::default(), sum: None,
            ask: false, work: Job::default(), leaving: None, binned: 0, emptied: 0, look: false, bin: Job::default(), export: Ask::default(), doing: Job::default(), origin: Job::default(), came: None, find: false, hints: false, hinting: false, said: None, foot: 54.0,
        }
    }
    /// "D:", or the name of the folder.
    fn short(&self) -> String {
        name_of(&self.root)
    }
    /// The tree on screen.
    fn tree(&self) -> &Arc<Node> {
        self.kept.as_ref().unwrap_or(&self.scan.root)
    }
    /// An item with its real sizes, also when a filter hides a part of it.
    fn node(&self, names: &[String]) -> Option<&Node> {
        self.scan.root.at(names).or_else(|| self.plan.as_ref()?.root.at(names))
    }
    fn paused(&self) -> bool {
        !self.scan.reading() && !self.scan.root.done() && self.scan.fail.get().is_none()
    }
    /// The name of the folder on screen.
    fn here(&self) -> String {
        self.path.last().cloned().unwrap_or_else(|| self.short())
    }

    // ---- moving around ----

    fn go(&mut self, to: Names) {
        if to != self.path {
            self.forward.clear();
            let from = std::mem::replace(&mut self.path, to);
            self.back.push(from);
            self.entered();
        }
    }
    fn step(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        if let Some(p) = from.pop() {
            to.push(std::mem::replace(&mut self.path, p));
            self.entered();
        }
    }
    fn up(&mut self) {
        let was = self.path.clone();
        if let Some((_, up)) = was.split_last() {
            self.go(up.to_vec());
            self.chosen = Some(was); // the way out shows where one was
        }
    }
    fn entered(&mut self) {
        (self.fresh, self.chosen, self.due) = (true, None, None);
    }
    fn pick(&mut self, what: Option<Names>) {
        self.chosen = what;
        if self.came.as_ref().is_some_and(|c| Some(&c.0) != self.chosen.as_ref()) {
            self.came = None;
        }
    }

    // ---- work on other threads ----

    /// Used and free bytes of a whole drive, as they were when the reading began but for what left the bin.
    fn drive(&self) -> (u64, u64) {
        self.scan.room.get().map_or((0, 0), |(used, free)| (used.saturating_sub(self.emptied), free + self.emptied.min(*used)))
    }
    /// What a whole drive has besides the files that were read, where all of it is on screen.
    fn rest(&self, free: bool) -> Vec<(What, u64)> {
        if !self.path.is_empty() || self.kept.is_some() {
            return vec![];
        }
        let (used, left) = self.drive();
        let files = used.saturating_sub(self.binned); // and everything else that is in use
        let mut rest = vec![(What::Bin, self.binned), (What::Free, if free { left } else { 0 })];
        if !self.scan.root.done() {
            rest.insert(1, (What::Unread, files));
        } else if files.saturating_sub(self.scan.root.size()) > used / 500 {
            rest.insert(1, (What::Unseen, files));
        }
        rest
    }

    /// Takes what is ready and starts what is due. Sizes of the map: `goal` when the panel stands still, `all` with the room of the panel.
    fn tick(&mut self, ctx: &Context, t: &I18n, [goal, all]: [Vec2; 2], saved: &Saved) {
        let live = self.scan.reading();
        if self.text != self.read {
            self.read = self.text.clone();
            match Filter::parse(&self.text, t) {
                Ok(f) => (self.bad, self.filter) = (None, (!f.is_empty()).then(|| (self.text.clone(), Arc::new(f)))),
                Err(e) => self.bad = Some(e), // the last good result stays on screen
            }
        }
        match self.filter.clone() {
            Some((text, f)) => {
                if let Some(n) = self.sift.poll(1500) {
                    free(self.kept.replace(Arc::new(n)));
                    self.edition += 1;
                }
                let k = (text, self.turn, live);
                if self.sift.due(&k, live) {
                    let (root, tags) = (self.scan.root.clone(), self.tags.clone());
                    self.sift.start(ctx, k, move || f.apply(&root, secs(), &tags));
                }
            }
            None => if let Some(old) = self.kept.take() {
                free(old);
                (self.sift, self.edition) = (Again::default(), self.edition + 1);
            },
        }
        // a folder that is not there any more: the one that had it
        while !self.path.is_empty() && (!live || self.kept.is_some()) && self.tree().at(&self.path).is_none_or(|n| !n.dir()) {
            self.path.pop();
        }
        // nor what was chosen, after everything was read again
        if !live && self.hold.is_none() && self.chosen.as_ref().is_some_and(|c| self.node(c).is_none()) {
            self.panel = false;
            self.pick(None);
        }
        // what a drive has in use says how large everything is on the map: without it the blocks would jump a moment later
        let known = self.hold.is_none() && self.scan.room.get().is_some();
        if self.hold.is_some_and(|(until, bytes)| !live || Instant::now() >= until || self.scan.root.size() >= bytes) {
            self.hold = None;
        }

        // the first ones follow each other closely: that is when the most is found
        if let Some((plan, order)) = self.plans.poll(if self.scan.root.files() < 30_000 { 180 } else if motion::flows(ctx) { 300 } else { 1000 }) {
            self.order = Some(order);
            self.arrive(ctx, plan);
        }
        let rest = self.rest(saved.free);
        let stamp = Stamp { edition: self.edition, turn: self.turn, key: key_of(&self.path), size: [all.x as i32, all.y as i32], detail: saved.detail, live, rest: if live { vec![] } else { rest.clone() } };
        if known && self.plans.due(&stamp, live) && let Some(place) = self.tree().find(&self.path) {
            // the panel only squeezes the map; another folder is laid out for the room there is
            let same = self.plans.from.as_ref().is_some_and(|f| f.size == stamp.size);
            let size = self.plan.as_ref().filter(|p| same && p.key == stamp.key).map_or(goal, |p| p.size);
            let w = Want { root: self.tree().clone(), place, key: stamp.key, size, detail: DETAIL[saved.detail.min(DETAIL.len() - 1)], opened: self.opened.clone(), tags: self.tags.clone(), live, fresh: std::mem::take(&mut self.fresh), rest };
            let mut order = self.order.take().unwrap_or_default();
            self.plans.start(ctx, stamp, move || (diskplan::plan(&w, &mut order), order));
        }
        // the legend keeps up with the blocks; lists that change places all the time could not be read
        if let Some(s) = self.sums.poll(if self.list { 1000 } else { 300 }) {
            self.sum = Some(Arc::new(s));
        }
        let k = (self.edition, self.turn, key_of(&self.path), live);
        if known && self.sums.due(&k, live) && let Some(place) = self.tree().find(&self.path) {
            let (root, path) = (self.tree().clone(), self.path.clone());
            self.sums.start(ctx, k, move || (path, sum(root.follow(&place).unwrap_or(&root))));
        }
        if live {
            ctx.request_repaint_after(self.plans.pace.clamp(Duration::from_millis(100), Duration::from_secs(1)));
        }

        if let Some(Ok(gone)) = self.bin.poll() {
            (self.binned, self.emptied) = (self.binned.saturating_sub(gone), self.emptied + gone);
        }
        if std::mem::take(&mut self.look) && self.binned > 0 && !self.bin.running() && !self.work.running() {
            let (root, all) = (self.root.clone(), self.binned);
            self.bin.start(ctx, move || if diskbin::empty(&root) { all } else { 0 });
        }
        if let Some(r) = self.work.poll() {
            // read again while it was moving: this reading may have passed there before it left, and has what is in the bin already
            let late = self.leaving.take().is_none();
            self.said = Some(match r {
                Ok((names, Ok(bytes))) => {
                    if !late {
                        self.binned += bytes;
                    }
                    self.turn += 1;
                    if self.chosen.as_ref().is_some_and(|c| c.starts_with(&names)) {
                        self.panel = false;
                        self.pick(None);
                    }
                    Said::Binned(format!("{} {}", names.last().map_or("", String::as_str), t.tx("foi para a Lixeira. O espaço só volta quando ela for esvaziada.", "is in the Recycle Bin. The space only comes back when it is emptied.")))
                }
                Ok((_, Err(e))) => Said::Bad(e),
                Err(()) => Said::Bad(t.t("diskmap.fail").into()),
            });
            if late {
                self.act(ctx, t, Act::Again);
            }
        }
        if let Some(r) = self.export.poll() {
            self.said = Some(match r {
                Ok(true) => Said::Good(t.t("diskmap.exported").into()),
                Ok(false) => Said::Part(t.tx("Relatório salvo, mas faltam itens nele: a leitura ainda não tinha acabado.", "Report saved, but some items are missing in it: the reading was not over yet.").into()),
                Err(e) => Said::Bad(e),
            });
        }
        if let Some(Ok(Some(e))) = self.doing.poll() {
            self.said = Some(Said::Bad(e));
        }
        if let Some(r) = self.origin.poll() && let Some(c) = &mut self.came {
            c.1 = Some(r.unwrap_or_default());
        }
    }
    /// A new plan: the blocks leave from where they are now.
    fn arrive(&mut self, ctx: &Context, plan: Plan) {
        let window = ctx.content_rect().size();
        // while the window changes size they just follow it, and behind the lists nobody sees them move
        let still = std::mem::replace(&mut self.window, window) == window && !self.list;
        let (way, mesh, old) = (self.way.take(), self.mesh.take(), self.plan.take());
        self.behind = None;
        // a map that the panel squeezes has another size than its plan: both are looked at in the size of the plan
        diskplan::fit(&mut self.shown, self.room, plan.size);
        if let Some(old) = old.as_ref().filter(|_| still && motion::flows(ctx)) && let Some(glide) = Glide::new(old, &self.shown, way.as_ref().map(|w| (&w.glide, w.part)), &plan) {
            let steady = self.scan.reading() && old.key == plan.key;
            if old.key != plan.key && old.find(plan.key).is_some() {
                self.behind = mesh.map(|m| m.1);
            }
            self.way = Some(Way { glide, from: ctx.input(|i| i.time), lasts: if steady { self.plans.pace.as_secs_f32() } else { motion::SLOW }, steady, part: 0.0 });
        }
        // a place for each block from now on, also when it is not the map that is on screen
        self.shown = self.way.as_ref().map_or_else(|| plan.cells.iter().map(|c| c.rect).collect(), |w| w.glide.at(&plan, 0.0));
        (self.room, self.settled) = (plan.size, None);
        if let Some(old) = old.filter(|o| !Arc::ptr_eq(&o.root, &plan.root)) {
            free(old); // the last one that held the tree there was before
        }
        self.plan = Some(Arc::new(plan));
    }

    fn act(&mut self, ctx: &Context, t: &I18n, a: Act) {
        match a {
            Act::Go(to) => self.go(to),
            Act::Step(forward) => self.step(forward),
            Act::Up => self.up(),
            Act::Pick(what) => {
                self.due = what.as_ref().filter(|_| !self.panel).map(|_| ctx.input(|i| i.time) + 0.32);
                self.panel &= what.is_some();
                self.pick(what);
            }
            Act::Unfold(key) => {
                self.opened.insert(key);
                self.turn += 1;
            }
            Act::Read if self.scan.reading() => {
                self.held = true;
                self.scan.pause();
            }
            Act::Read if self.paused() => {
                self.held = false;
                self.scan.go();
            }
            Act::Read | Act::Again => {
                self.scan.pause();
                self.hold = Some((Instant::now() + Duration::from_secs(1), self.scan.root.size() / 5 * 3));
                free(std::mem::replace(&mut self.scan, scan(ctx, &self.root)));
                (self.held, self.binned, self.emptied, self.bin, self.leaving) = (false, 0, 0, Job::default(), None);
                self.edition += 1;
            }
            Act::Lit(kind) => self.lit = kind,
            Act::List(on) => self.list = on,
            Act::Text(s) => self.text = s,
            Act::Tag(tag) => if let Some(c) = &self.chosen {
                let k = key_of(c);
                if self.tags.get(&k) == Some(&tag) { self.tags.remove(&k); } else { self.tags.insert(k, tag); }
                self.turn += 1;
            },
            Act::Bin => self.ask = self.chosen.is_some() && !self.work.running(),
            Act::Do(d) => {
                let p = real(&self.scan.root, self.chosen.as_ref().unwrap_or(&self.path));
                match d {
                    Do::Copy => {
                        ctx.copy_text(p.to_string_lossy().into_owned());
                        self.said = Some(Said::Good(t.t("diskmap.copied").into()));
                    }
                    // both answer later, by themselves, when Windows refuses
                    Do::Open => _ = sys::open_path(&p),
                    Do::Show => sys::show_in_folder(&p),
                    Do::About => {
                        let fail = t.tx("O Windows não mostrou as propriedades deste item.", "Windows did not show the properties of this item.").to_string();
                        self.doing.start(ctx, move || user::properties(&p).is_err().then_some(fail));
                    }
                }
            }
            Act::Export(kind) => {
                let (t, root, all, path, filter) = (t.clone(), self.tree().clone(), self.scan.root.clone(), self.path.clone(), self.filter.as_ref().map(|f| f.0.clone()).unwrap_or_default());
                self.export.open(ctx, move |d| {
                    let to = d.add_filter(kind, &[kind]).set_file_name(format!("disco.{kind}")).save_file()?;
                    let _cut = proc::Busy::new("a gravação do relatório de disco", "the saving of the disk report");
                    let whole = all.at(&path).is_some_and(Node::done);
                    let Some(f) = root.at(&path) else { return Some(Err(t.tx("Esta pasta não está mais no mapa: nada foi salvo.", "This folder is no longer in the map: nothing was saved.").into())) };
                    let dir = real(&root, &path);
                    Some(save(&to, |w| if kind == "csv" { csv(f, &dir, &t, w) } else { report(f, &dir, &filter, whole, &t, w) }).map(|()| whole).map_err(|e| e.to_string()))
                });
            }
            Act::Open(_) | Act::Places | Act::Ask | Act::Browse | Act::Clean | Act::By(_) | Act::Detail(_) | Act::Free(_) => {} // the page did it
        }
    }

    // ---- on screen ----

    /// What there is to say under the title, what matters most first: the rest is left out where there is no room for it.
    fn status(&self, t: &I18n) -> Vec<String> {
        let n = &self.scan.root;
        if self.scan.fail.get().is_some() {
            return vec![self.root.to_string_lossy().into_owned()];
        }
        let (files, size) = (count(t, n.files(), false), t.bytes(n.size() as f64));
        if !n.done() {
            let used = self.drive().0;
            let of = if used > 0 { format!(" {} {}", t.tx("de", "of"), t.bytes(used.max(n.size()) as f64)) } else { String::new() };
            return vec![format!("{}: {size}{of}", if self.scan.reading() { t.tx("Lendo", "Reading") } else { t.tx("Pausado", "Paused") }), format!(", {files}")];
        }
        let mut s = vec![format!("{size} {} {files}", t.tx("em", "in"))];
        if n.dirs() > 0 {
            s.push(format!(" {} {}", t.tx("e", "and"), count(t, n.dirs(), true)));
        }
        let denied = self.scan.denied.load(Relaxed);
        if denied > 0 {
            s.push(format!(", {} {}", t.num(f64::from(denied), 0), t.tx("sem acesso", "without access")));
        }
        let spent = self.scan.spent.load(Relaxed) as f64 / 1000.0;
        if spent >= 0.1 {
            s.push(format!(". {} {} s.", t.tx("Lido em", "Read in"), t.num(spent, 1)));
        }
        s
    }

    fn show(&mut self, ui: &mut Ui, t: &I18n, page: &Env, acts: &mut Acts) {
        if self.label.is_none() {
            self.label = page.drives.iter().find(|d| same(&d.root, &self.root)).map(|d| d.label.clone());
        }
        let title = match &self.label { Some(name) => format!("{}  {name}", self.short()), None => cut(&self.short(), 40) };
        // a second line would push the map down in the moment the reading ends
        let room = ui.available_width() - page.strip_width(ui) - 90.0;
        let line = fitting(self.status(t), |s| ui::text_in(ui, s, FontId::proportional(12.5), P.muted, f32::INFINITY, 1).size().x <= room);
        ui::page(ui, &title, &line, |ui| page.strip(ui, t, &self.root, acts));
        if let Some(e) = self.scan.fail.get() {
            let (title, why) = refused(e, &self.root, t);
            return ui::empty(ui, "FolderOpen", title, &why, |ui| {
                if ui::go(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    acts.push(Act::Again);
                }
                if ui::act(ui, "HardDrive", t.tx("Escolher outro", "Choose another"), true).clicked() {
                    acts.push(Act::Places);
                }
            });
        }
        self.tools(ui, t, page, acts);
        let all = ui.available_rect_before_wrap();
        // the margin of the page and the line around it: one point more and the page would scroll
        let all = all.with_max_y((ui.ctx().content_rect().bottom() - 25.0 - self.foot).max(all.top() + 300.0)).round_to_pixels(ui.ctx().pixels_per_point());
        ui.allocate_rect(all, Sense::hover());
        let time = ui.input(|i| i.time);
        if let Some(d) = self.due {
            if time >= d {
                (self.panel, self.due) = (self.chosen.is_some(), None);
            } else {
                ui.ctx().request_repaint_after(Duration::from_secs_f64(d - time));
            }
        }
        const SIDE: f32 = 284.0;
        let side = self.panel && all.width() > 2.2 * SIDE;
        let room = |open: f32| all.with_max_x((all.right() - (SIDE + 12.0) * open).round());
        let open = motion::on(ui.ctx(), ui.scope_id().with("side"), side, motion::SLOW);
        self.tick(ui.ctx(), t, [room(f32::from(u8::from(side))), all].map(|r| r.size()), page.saved);
        let resp = self.map(ui, t, room(open), page, acts);
        if side {
            self.side(ui, t, Rect::from_min_size(pos2(all.right() - SIDE * open, all.top()), vec2(SIDE, all.height())), acts);
        }
        self.keys(ui, &resp, acts);
        let foot = ui.scope(|ui| self.legend(ui, t, page, acts)).response.rect.height() + ui.spacing().item_spacing.y;
        if (foot - self.foot).abs() > 0.5 {
            self.foot = foot;
            ui.ctx().request_discard("the legend was measured");
        }
        self.confirm(ui, t);
    }

    /// Where one is, and what can be done with the whole map.
    fn tools(&mut self, ui: &mut Ui, t: &I18n, page: &Env, acts: &mut Acts) {
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            ui::at_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let r = ui::icon_button(ui, "MoreHorizontal", t.tx("Mais", "More"));
                egui::Popup::menu(&r).width(268.0).show(|ui| {
                    if self.label.is_some() && item(ui, "Disc", t.tx("Mostrar o espaço livre", "Show the free space"), "", page.saved.free) {
                        acts.push(Act::Free(!page.saved.free));
                    }
                    for (kind, icon, name) in [("csv", "List", t.tx("Salvar planilha (CSV)", "Save as spreadsheet (CSV)")), ("txt", "FileText", t.tx("Salvar relatório (TXT)", "Save as report (TXT)"))] {
                        if item(ui, icon, name, "", false) {
                            acts.push(Act::Export(kind));
                        }
                    }
                    if item(ui, "RefreshCw", t.tx("Ler tudo de novo", "Read it all again"), "F5", false) {
                        acts.push(Act::Again);
                    }
                });
                self.search(ui, t, acts);
                ui.add_space(6.0);
                for (more, icon, on, name) in [(true, "Plus", page.saved.detail + 1 < DETAIL.len(), t.tx("Mais detalhe (+)", "More detail (+)")), (false, "Minus", page.saved.detail > 0, t.tx("Menos detalhe (-)", "Less detail (-)"))] {
                    if ui.add_enabled_ui(on && !self.list, |ui| ui::icon_button(ui, icon, name)).inner.clicked() {
                        acts.push(Act::Detail(more));
                    }
                }
                ui.add_space(6.0);
                for (on, icon, name) in [(true, "List", t.tx("Lista dos maiores", "List of the largest")), (false, "Treemap", t.tx("Mapa", "Map"))] {
                    let r = ui::pick(ui, self.list == on, ui::icon_image(icon, 14.0, if self.list == on { P.strong } else { P.soft }));
                    crate::named(&r, name);
                    if r.on_hover_text(name).clicked() {
                        acts.push(Act::List(on));
                    }
                }
                ui.add_space(6.0);
                let r = if self.scan.reading() {
                    ui::act(ui, "Pause", t.tx("Pausar", "Pause"), true)
                } else if self.paused() {
                    ui::go(ui, "PlayFill", t.tx("Continuar", "Go on"), true)
                } else {
                    // like `ui::again`, but F5 is with the other keys: it also works while it reads, and not behind a question
                    ui::icon_button(ui, "RefreshCw", t.tx("Atualizar", "Refresh")).on_hover_text("F5")
                };
                if r.clicked() {
                    acts.push(Act::Read);
                }
                ui.add_space(8.0);
            });
            for (icon, key, on) in [("ChevronLeft", "diskmap.back", !self.back.is_empty()), ("ChevronRight", "diskmap.forward", !self.forward.is_empty()), ("ChevronUp", "diskmap.up", !self.path.is_empty())] {
                if ui.add_enabled_ui(on, |ui| ui::icon_button(ui, icon, t.t(key))).inner.clicked() {
                    acts.push(match icon { "ChevronLeft" => Act::Step(false), "ChevronRight" => Act::Step(true), _ => Act::Up });
                }
            }
            ui.add_space(4.0);
            self.crumbs(ui, t, acts);
        });
    }
    /// The way from the drives to the folder on screen; what does not fit goes into a menu.
    fn crumbs(&self, ui: &mut Ui, t: &I18n, acts: &mut Acts) {
        let text = |ui: &Ui, name: &str, most: f32| ui::text_in(ui, name, theme::medium(13.0), Color32::PLACEHOLDER, most, 1);
        let crumb = |ui: &mut Ui, name: &str, most: f32, last: bool| {
            let g = text(ui, name, most);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 12.0, 28.0), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, name));
            let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            let cut = g.elided;
            ui.painter().rect_filled(r, 7.0, P.raised.gamma_multiply(hot));
            ui.painter().galley(pos2(r.left() + 6.0, r.center().y - g.size().y / 2.0), g, if last { P.strong } else { P.soft.lerp_to_gamma(P.strong, hot) });
            if cut { resp.on_hover_text(name) } else { resp }
        };
        let arrow = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(8.0, 28.0), Sense::hover());
            ui::chevron(ui, r.center(), 0.0, P.faint);
        };
        ui.spacing_mut().item_spacing.x = 1.0;
        let end = ui.max_rect().right();
        if ui::icon_button(ui, "Home", t.tx("Discos e pastas", "Drives and folders")).clicked() {
            acts.push(Act::Places);
        }
        let short = self.short();
        let all: Vec<&str> = std::iter::once(&*short).chain(self.path.iter().map(String::as_str)).collect();
        let last = all.len() - 1;
        // room for one with the arrow before it, and for what opens the menu of the others
        let wide = |ui: &Ui, i: usize| text(ui, all[i], 190.0).size().x + 22.0;
        let menu = |from: usize| if from > 0 { 34.0 } else { 0.0 };
        let mut room = end - ui.cursor().left();
        // how much there is in this folder, or how much passes the filter: the line under the title only knows about everything
        let much = self.tree().at(&self.path).filter(|_| last > 0 || self.kept.is_some());
        let much = much.map(|n| (ui::text_in(ui, &t.bytes(n.size() as f64), FontId::proportional(12.5), P.muted, 100.0, 1), count(t, n.files(), false)));
        let much = much.filter(|m| wide(ui, last) + menu(last) + m.0.size().x + 12.0 <= room);
        room -= much.as_ref().map_or(0.0, |m| m.0.size().x + 12.0);
        // from the last one back, as many as there is room for
        let (mut from, mut used) = (last, wide(ui, last));
        while from > 0 && used + wide(ui, from - 1) + menu(from - 1) <= room {
            from -= 1;
            used += wide(ui, from);
        }
        let most = (room - menu(from) - 22.0).clamp(24.0, 190.0);
        if from > 0 {
            arrow(ui);
            egui::Popup::menu(&crumb(ui, "...", most, false)).width(240.0).show(|ui| {
                for (i, name) in all[..from].iter().enumerate() {
                    if item(ui, if i == 0 && self.root.parent().is_none() { "HardDrive" } else { "Folder" }, name, "", false) {
                        acts.push(Act::Go(self.path[..i].to_vec()));
                    }
                }
            });
        }
        for i in from..=last {
            arrow(ui);
            let r = crumb(ui, all[i], most, i == last);
            let r = if i == 0 { r.on_hover_text(self.root.to_string_lossy()) } else { r };
            if r.clicked() {
                acts.push(Act::Go(self.path[..i].to_vec()));
            }
        }
        if let Some((g, files)) = much {
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 11.0, 28.0), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, g.text()));
            ui.painter().galley(pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0), g, P.muted);
            resp.on_hover_text(files);
        }
    }
    /// The filter. It offers a few when it is empty, and says what it did not understand.
    fn search(&mut self, ui: &mut Ui, t: &I18n, acts: &mut Acts) {
        use egui::PopupCloseBehavior::IgnoreClicks;
        let help = ui::icon_button(ui, "HelpCircle", t.t("diskmap.syntax"));
        self.hints ^= help.clicked();
        let f = ui::search(ui, &mut self.text, t.tx("Filtrar: *.iso, >1gb", "Filter: *.iso, >1gb"), 190.0);
        if std::mem::take(&mut self.find) {
            f.request_focus();
        }
        if self.sift.job.running() && self.kept.is_none() {
            ui::spinner(ui);
        }
        let id = f.id.with("hints");
        // a press on what it offers takes the focus from the field before it is a click
        let over = self.hinting && ui.input(|i| i.pointer.latest_pos()).zip(egui::AreaState::load(ui.ctx(), id)).is_some_and(|(p, a)| a.rect().contains(p));
        if ui.input(|i| i.pointer.any_pressed()) && !over && !help.contains_pointer() && !f.contains_pointer() {
            self.hints = false;
        }
        self.hinting = self.hints || over || f.has_focus() && self.text.is_empty();
        if let Some(e) = self.bad.as_ref().filter(|_| !self.hinting) {
            egui::Popup::from_response(&f).id(f.id.with("bad")).open(true).close_behavior(IgnoreClicks).show(|ui| ui.label(RichText::new(e).color(P.warn)));
        }
        if !self.hinting {
            return;
        }
        egui::Popup::from_response(&f).id(id).open(true).close_behavior(IgnoreClicks).show(|ui| {
            ui.set_width(524.0);
            ui.horizontal_wrapped(|ui| {
                for (name, f) in [(t.tx("Mais de 1 GB", "Over 1 GB"), ">1gb"), (t.tx("Último dia", "Last day"), "m<1day"), (t.tx("Vídeos", "Videos"), ":class:video"), (t.tx("Compactados", "Archives"), ":class:archive"), (t.tx("Sem programas", "No programs"), "|:class:program")] {
                    if ui::small(ui, name).on_hover_text(f).clicked() {
                        acts.push(Act::Text(f.into()));
                        (self.hints, self.hinting) = (false, false);
                    }
                }
            });
            ui::fold(t.tx("O que mais ele entende", "What else it understands")).open(self.hints.then_some(true)).show(ui, |ui| {
                for (s, k) in [("*.iso", "name"), ("\\temp", "folder"), (">100mb  <1gb", "size"), ("m<1week  a>30d", "age"), (":class:video", "class"), (":attr:h  :attr:-r", "attr"), (":red  :tag:r+y", "tag"), ("|*.dll", "not"), (">1gb;:class:video", "")] {
                    ui.horizontal_top(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(126.0, 16.0), Sense::hover());
                        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, s, theme::mono(11.5), P.text);
                        let words = if k.is_empty() { t.tx("com ; entre as regras, todas precisam valer", "with ; between the rules, all of them must match").to_string() } else { t.t(&format!("diskmap.help.{k}")).to_string() };
                        ui.add(Label::new(RichText::new(words).size(12.0).color(P.muted)).wrap());
                    });
                }
                ui.add_space(4.0);
            });
        });
    }

    /// The map, or the lists in its place.
    fn map(&mut self, ui: &mut Ui, t: &I18n, rect: Rect, page: &Env, acts: &mut Acts) -> Response {
        let resp = ui.interact(rect, ui.scope_id().with("map"), Sense::click());
        let now = self.chosen.as_ref().and_then(|c| Some(format!("{}, {}", c.last()?, t.bytes(self.node(c)?.size() as f64)))).unwrap_or_default();
        resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("{}. {} {now}", t.t("diskmap.title"), t.t("diskmap.navHint"))));
        // read, and nothing in it has a size: there would be no block at all. The list still names what it has
        let none = self.tree().at(&self.path).filter(|n| n.done() && n.size() == 0 && (n.files() == 0 || !self.list) && self.rest(page.saved.free).iter().all(|b| b.1 == 0));
        if let Some(n) = none {
            let nothing = self.kept.is_some() && n.files() == 0;
            let (icon, title, more) = if nothing {
                ("Filter", t.tx("Nada passa por este filtro", "Nothing passes this filter"), if self.scan.reading() { t.tx("A leitura continua: o que aparecer entra aqui.", "The reading goes on: what shows up comes in here.").into() } else { String::new() })
            } else {
                weightless(n, t)
            };
            let names = n.files() > 0;
            ui.painter().rect(rect, 8.0, P.bg, Stroke::new(1.0, P.line), StrokeKind::Inside);
            let mut c = ui.new_child(UiBuilder::new().id_salt("none").max_rect(rect));
            c.add_space(rect.height() / 2.0 - 110.0);
            ui::empty(&mut c, icon, title, &more, |ui| {
                if nothing && ui::act(ui, "X", t.tx("Limpar o filtro", "Clear the filter"), true).clicked() {
                    acts.push(Act::Text(String::new()));
                }
                if names && ui::act(ui, "List", t.tx("Ver a lista", "See the list"), true).clicked() {
                    acts.push(Act::List(true));
                }
            });
        } else if self.list {
            self.lists(ui, t, rect, page, acts);
        } else {
            ui.painter().rect_filled(rect, 7.0, P.bg);
            if let Some(plan) = self.plan.clone().filter(|p| !p.cells.is_empty()) {
                self.blocks(ui, t, rect, &plan, page, &resp, acts);
            } else {
                // the first blocks come over what they will find: all of it still to be read
                let mut m = Mesh::default();
                diskplan::unread(&mut m, Rect::from_min_size(Pos2::ZERO, rect.size()), 1.0, ui.ctx().pixels_per_point());
                m.translate(rect.min.to_vec2());
                ui.painter().add(m);
                if self.paused() {
                    let g = ui::text_in(ui, word(What::Unread, t), theme::medium(14.0), P.soft, 300.0, 1);
                    let r = Rect::from_center_size(rect.center(), g.size());
                    ui.painter().rect_filled(r.expand2(vec2(14.0, 8.0)), 8.0, P.bg);
                    ui.painter().galley(r.min, g, P.soft);
                }
            }
            self.ring |= ui.input(|i| i.key_pressed(Key::Tab));
            if self.ring && resp.has_focus() && self.chosen.is_none() {
                ui.painter().rect_stroke(rect.expand(2.0), 9.0, Stroke::new(1.5, P.corona), StrokeKind::Outside);
            }
        }
        resp
    }

    #[allow(clippy::too_many_arguments)]
    fn blocks(&mut self, ui: &Ui, t: &I18n, rect: Rect, plan: &Arc<Plan>, page: &Env, resp: &Response, acts: &mut Acts) {
        let (ctx, corner) = (ui.ctx().clone(), rect.min.to_vec2());
        let (time, ppp, id) = (ui.input(|i| i.time), ctx.pixels_per_point(), Arc::as_ptr(plan) as usize);
        // where everything is now
        if let Some(w) = &mut self.way {
            let x = ((time - w.from) as f32 / w.lasts).clamp(0.0, 1.0);
            if x < 1.0 {
                w.part = if w.steady { x } else { motion::out(x) };
                self.shown = w.glide.at(plan, w.part);
                ctx.request_repaint_after(Duration::from_millis(16));
            } else {
                (self.way, self.behind) = (None, None);
            }
        }
        let moving = self.way.is_some();
        if moving || self.settled != Some((id, rect.size())) {
            if !moving {
                self.shown = plan.cells.iter().map(|c| c.rect).collect();
            }
            diskplan::fit(&mut self.shown, plan.size, rect.size());
            (self.room, self.settled) = (rect.size(), (!moving).then_some((id, rect.size())));
        }
        let way = self.way.as_ref().map(|w| (&w.glide, w.part));

        let paint = Paint { looks: page.looks, by: page.saved.by, lit: self.lit, leaving: self.leaving };
        let look: Look = (id, rect.size(), rect.min, page.saved.by, self.lit, self.leaving, ppp);
        let mesh = match &self.mesh {
            Some((Some(k), m)) if *k == look => m.clone(),
            _ => {
                let mut m = paint.mesh(plan, &self.shown, rect.size(), way, ppp, ctx.tessellation_options(|o| *o));
                m.translate(corner);
                Arc::new(m)
            }
        };
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if let Some(b) = &self.behind {
            p.add(Shape::Mesh(b.clone()));
            p.rect_filled(rect, 7.0, P.bg.gamma_multiply(way.map_or(1.0, |w| w.1)));
        }
        p.add(Shape::Mesh(mesh.clone()));
        self.names(ui, &p, t, plan, &paint, corner, |i| way.map_or(1.0, |w| w.0.alpha(i, w.1)));
        self.mesh = Some(((!moving).then_some(look), mesh));

        let at = |i: usize| self.shown[i].translate(corner).round_to_pixels(ppp);
        for (i, c) in plan.cells.iter().enumerate().filter(|(_, c)| c.tag > 0) {
            let (r, color) = (at(i), TAGS[usize::from(c.tag - 1).min(3)].1);
            if r.width().min(r.height()) > 16.0 {
                p.circle(r.right_top() + vec2(-9.0, 9.0), 4.5, color, Stroke::new(1.5, P.bg));
            } else {
                p.rect_stroke(r, 2.0, Stroke::new(1.5, color), StrokeKind::Inside);
            }
        }
        if let Some(i) = self.chosen.as_ref().and_then(|c| plan.find(key_of(c))) {
            p.rect_stroke(at(i), 5.0, Stroke::new(3.5, P.ink), StrokeKind::Inside);
            p.rect_stroke(at(i), 5.0, Stroke::new(2.0, P.corona), StrokeKind::Inside);
        }

        // what the mouse is on
        let pointer = ui.input(|i| i.pointer.latest_pos()).filter(|_| resp.contains_pointer() && !egui::Popup::is_any_open(&ctx) && !self.hinting);
        let over = pointer.and_then(|x| diskplan::hit(&self.shown, x - corner));
        // the mouse that just chose the drive is still there: nothing covers the map until it moves
        let still = ui.input(|i| i.pointer.time_since_last_movement());
        if let Some(i) = over && f64::from(still) < time - self.born {
            let what = plan.cells[i].what;
            let does = !matches!(what, What::Unread | What::Unseen | What::Free);
            if does {
                p.rect_stroke(at(i), 5.0, Stroke::new(1.5, P.strong), StrokeKind::Inside);
            }
            if does || still > 0.5 {
                egui::Tooltip::always_open(ctx.clone(), ui.layer_id(), resp.id.with("card"), egui::PopupAnchor::Pointer).gap(16.0).show(|ui| self.card(ui, t, plan, i, page));
            } else {
                ctx.request_repaint_after(Duration::from_secs_f32(0.51 - still));
            }
        }
        let pressed = ui.input(|i| i.pointer.button_pressed(PointerButton::Primary) || i.pointer.button_pressed(PointerButton::Secondary));
        if pressed && resp.contains_pointer() && self.press.as_ref().is_none_or(|p| time - p.at > 0.45) {
            self.press = over.map(|i| {
                let c = &plan.cells[i];
                Press { at: time, what: c.what, key: c.key, up: plan.cells.get(c.up as usize).map_or(plan.key, |u| u.key), names: plan.names(i), closed: c.closed }
            });
        }
        // a click with the keyboard is not one on a block
        let clicked = resp.clicked_by(PointerButton::Primary);
        if clicked || resp.secondary_clicked() {
            resp.request_focus();
            self.ring = false;
        }
        if let Some(on) = self.press.clone() {
            if resp.double_clicked() {
                if let Some(mut n) = on.names {
                    if on.what == What::File {
                        n.pop(); // a file: its folder
                    }
                    acts.push(Act::Go(n));
                }
            } else if clicked {
                if on.closed {
                    acts.push(Act::Unfold(on.key));
                }
                acts.push(match on.what { What::Smaller => Act::Unfold(on.up), What::Bin => Act::Clean, _ => Act::Pick(on.names) });
            } else if resp.secondary_clicked() {
                self.pick(on.names);
            }
        }
        if resp.contains_pointer() {
            self.wheel += ui.input(|i| i.zoom_delta()).ln();
            if self.wheel.abs() > 0.15 {
                acts.push(Act::Detail(self.wheel > 0.0));
                self.wheel = 0.0;
            }
        }
        if self.chosen.is_some() {
            egui::Popup::context_menu(resp).width(270.0).show(|ui| self.menu(ui, t, acts));
        }
    }

    /// Name and size of every block that has room for them.
    #[allow(clippy::too_many_arguments)]
    fn names(&self, ui: &Ui, p: &egui::Painter, t: &I18n, plan: &Plan, paint: &Paint, corner: Vec2, alpha: impl Fn(usize) -> f32) {
        for (i, (c, r)) in plan.cells.iter().zip(&self.shown).enumerate() {
            let open = c.what == What::Folder && !c.closed;
            if r.width() < 40.0 || r.height() < 16.0 || open && !titled(*r) || c.what == What::Smaller && (r.width() < 90.0 || r.height() < 34.0) {
                continue;
            }
            let r = r.translate(corner);
            let node = plan.node(i);
            let many = if c.what == What::Smaller { smaller(c.at, t) } else { String::new() };
            let name = match c.what { What::Smaller => &many, w if w.item() => match node { Some(n) => &*n.name, None => continue }, w => word(w, t) };
            let seen = alpha(i) * 2.0 - 1.0;
            if seen <= 0.0 {
                continue; // two names one over the other are none
            }
            let ink = paint.of(c).1.gamma_multiply(seen);
            let soft = ink.gamma_multiply(0.74);
            // widths go in steps, so that a block that grows does not need its name laid out again on every frame
            let wide = ((r.width() - 11.0) / 8.0).floor() * 8.0;
            let line = |s: &str, f: FontId, wide: f32| ui::text_in(ui, s, f, Color32::PLACEHOLDER, wide, 1);
            // three letters of a name say nothing
            let tells = |g: &egui::Galley| !g.elided || g.rows.first().is_some_and(|r| r.glyphs.len() > 4);
            let size = line(&t.bytes(c.size as f64), FontId::proportional(11.0), wide);
            if open {
                let font = if c.depth == 0 { theme::semibold(12.0) } else { theme::medium(11.5) };
                let left = wide - (size.size().x / 8.0).ceil() * 8.0 - 8.0;
                let mut g = line(name, font.clone(), wide);
                // the name comes before the size
                let both = !size.elided && (g.size().x <= left || left > 96.0);
                if both && g.size().x > left {
                    g = line(name, font, left);
                }
                let y = r.top() + (HEAD + 1.0) / 2.0;
                if tells(&g) {
                    p.galley(pos2(r.left() + 6.0, y - g.size().y / 2.0), g, ink);
                }
                if both {
                    p.galley(pos2(r.right() - 6.0 - size.size().x, y - size.size().y / 2.0), size, soft);
                }
                continue;
            }
            if r.width() >= 76.0 && r.height() >= 74.0 {
                let icon = match c.what { What::File => ICONS[usize::from(c.kind[1]).min(8)], What::Folder => "Folder", What::Bin => "Trash2", What::Free => "Disc", What::Unread => "Search", What::Unseen => "Lock", What::Smaller => "Layers" };
                let side = (r.width().min(r.height()) * 0.34).min(64.0);
                ui::icon_at(ui, icon, r.right_bottom() - Vec2::splat(side / 2.0 + 9.0), side, ink.gamma_multiply(0.22));
            }
            let g = line(name, theme::medium(11.5), wide);
            if !tells(&g) {
                continue;
            }
            let two = r.height() >= 34.0 && !size.elided;
            // alone it sits in the middle of a low block
            let y = if two { r.top() + 4.0 } else { (r.center().y - g.size().y / 2.0).min(r.top() + 6.0) };
            let below = y + g.size().y - 1.0;
            p.galley(pos2(r.left() + 6.0, y), g, ink);
            if two {
                p.galley(pos2(r.left() + 6.0, below), size, soft);
            }
        }
    }

    /// What is under the mouse.
    fn card(&self, ui: &mut Ui, t: &I18n, plan: &Plan, i: usize, page: &Env) {
        let c = &plan.cells[i];
        ui.set_max_width(300.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        let line = |ui: &mut Ui, s: &str| _ = ui.add(Label::new(RichText::new(s).size(12.0).color(P.muted)).wrap());
        let size = t.bytes(c.size as f64);
        let Some(n) = plan.node(i) else {
            let name = if c.what == What::Smaller { smaller(c.at, t) } else { word(c.what, t).into() };
            ui.label(RichText::new(name).font(theme::medium(13.0)).color(P.strong));
            ui.label(RichText::new(size).font(theme::semibold(13.0)).color(P.text));
            return match c.what {
                What::Unread => line(ui, t.tx("Está em uso no disco, e a leitura ainda chega lá.", "It is in use on the drive, and the reading will get there.")),
                What::Unseen => {
                    let denied = self.scan.denied.load(Relaxed);
                    let more = if denied > 0 { format!(" {} {} {}", t.tx("e", "and"), t.num(f64::from(denied), 0), t.tx("pastas que o Windows não deixou ler", "folders that Windows did not let be read")) } else { String::new() };
                    line(ui, &format!("{}{more}.", t.tx("Em uso, mas sem um arquivo que mostre: pontos de restauração, o índice do disco", "In use, but no file shows it: restore points, the index of the drive")));
                }
                What::Bin => line(ui, t.tx("O que você tirou daqui ainda ocupa espaço. Clique para abrir a Limpeza e esvaziar a Lixeira.", "What you took out of here still takes space. Click to open the Cleaner and empty the Recycle Bin.")),
                What::Smaller => line(ui, t.tx("Clique para ver de perto.", "Click for a closer look.")),
                _ => {}
            };
        };
        let up = plan.cells.get(c.up as usize);
        let whole = up.map_or_else(|| plan.root.follow(&plan.place).map_or(0, Node::size), |u| u.size).max(1);
        let folder = if c.up == NONE { self.here() } else { plan.node(c.up as usize).map(|n| n.name.to_string()).unwrap_or_default() };
        ui.add(Label::new(RichText::new(&*n.name).font(theme::medium(13.0)).color(P.strong)).wrap());
        ui.horizontal(|ui| {
            ui.label(RichText::new(size).font(theme::semibold(13.0)).color(P.text));
            ui.label(RichText::new(share(t, c.size, whole, &cut(&folder, 26))).size(12.0).color(P.muted));
        });
        ui::bar(ui, (c.size as f64 / whole as f64) as f32, page.looks.kind(page.saved.by, usize::from(c.kind[page.saved.by])).lerp_to_gamma(P.strong, 0.12), 180.0);
        ui.add_space(1.0);
        line(ui, &if n.dir() { format!("{}, {}", about(n, t), count(t, n.files(), false)) } else { about(n, t) });
        if n.times[0] > 0 {
            line(ui, &format!("{} {}", t.t("diskmap.modified"), when(n.times[0], t)));
        }
    }

    /// What can be done with the chosen item.
    fn menu(&self, ui: &mut Ui, t: &I18n, acts: &mut Acts) {
        let Some((c, n)) = self.chosen.as_ref().and_then(|c| Some((c, self.node(c)?))) else { return };
        ui.spacing_mut().item_spacing.y = 2.0;
        if n.dir() && item(ui, "Expand", t.tx("Entrar", "Enter"), "Enter", false) {
            acts.push(Act::Go(c.clone()));
        }
        actions(ui, t, n.dir(), acts);
        if n.dir() {
            if item(ui, "Treemap", t.tx("Ler só esta pasta", "Read only this folder"), "", false) {
                acts.push(Act::Open(real(&self.scan.root, c)));
            }
        } else if let Some((_, ext)) = n.name.rsplit_once('.').filter(|e| !e.1.is_empty() && !e.1.contains([' ', ';'])) && item(ui, "Filter", &format!("{} .{ext}", t.tx("Mostrar só arquivos", "Show only files")), "", false) {
            acts.push(Act::Text(format!("*.{}", ext.to_lowercase())));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            self.colours(ui, t, c, acts);
        });
        ui.add_space(4.0);
        if item(ui, "Trash2", t.tx("Mover para a Lixeira", "Move to the Recycle Bin"), "Del", false) {
            acts.push(Act::Bin);
        }
    }
    fn colours(&self, ui: &mut Ui, t: &I18n, c: &[String], acts: &mut Acts) {
        let now = self.tags.get(&key_of(c)).copied().unwrap_or(0);
        for (i, (name, color)) in TAGS.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let (name, on) = (t.t(&format!("diskmap.tagColor.{name}")).to_string(), usize::from(now) == i + 1);
            resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, &name));
            let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            ui.painter().circle_filled(r.center(), 6.5 + hot, *color);
            if on || resp.has_focus() {
                ui.painter().circle_stroke(r.center(), 9.5, Stroke::new(1.5, P.strong));
            }
            if resp.on_hover_text(format!("{name} (Ctrl+{})", i + 1)).clicked() {
                acts.push(Act::Tag(i as u8 + 1));
            }
        }
    }

    /// The chosen item, or the folder on screen: what it is and what to do with it.
    fn side(&mut self, ui: &mut Ui, t: &I18n, rect: Rect, acts: &mut Acts) {
        let c = self.chosen.clone().unwrap_or_else(|| self.path.clone());
        let place = real(&self.scan.root, &c);
        // an item of the bin: where it was before
        if self.came.is_none() && !self.origin.running() && matches!(diskbin::bin_place(&place), Some(Bin::Item { .. })) {
            self.came = Some((c.clone(), None));
            let p = place.clone();
            self.origin.start(ui.ctx(), move || diskbin::deleted_from(&p));
        }
        ui.painter().add(ui::plate(rect, P.card, P.line));
        let mut inside = ui.new_child(UiBuilder::new().id_salt("side").max_rect(rect.shrink2(vec2(16.0, 14.0))));
        let mut bin = false;
        let Some(n) = self.node(&c) else { return };
        egui::ScrollArea::vertical().id_salt("side").auto_shrink([false, false]).show(&mut inside, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let wide = ui.available_width();
            ui.horizontal_top(|ui| {
                ui::glyph(ui, if c.is_empty() && self.label.is_some() { "HardDrive" } else if n.dir() { "Folder" } else { ICONS[n.class().min(8)] }, part::disk(), 42.0);
                ui.add_space(2.0);
                let name = if c.is_empty() { self.short() } else { n.name.to_string() };
                let g = ui::text_in(ui, &name, theme::semibold(14.0), P.strong, wide - 42.0 - 50.0, 2);
                ui.vertical(|ui| {
                    ui.set_width(wide - 42.0 - 50.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let elided = g.elided;
                    let r = ui.add(Label::new(g).selectable(false));
                    if elided {
                        r.on_hover_text(&name);
                    }
                    ui.add(Label::new(RichText::new(about(n, t)).size(12.0).color(P.muted)).wrap());
                });
                if ui::icon_button(ui, "X", t.tx("Fechar", "Close")).clicked() {
                    acts.push(Act::Pick(None));
                }
            });
            ui.add_space(4.0);
            let above = c.split_last().and_then(|(_, up)| Some((self.node(up)?.size().max(1), up.last().cloned().unwrap_or_else(|| self.short()))));
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.bytes(n.size() as f64)).font(theme::display(23.0)).color(P.strong));
                if let Some((whole, name)) = &above {
                    ui.add(Label::new(RichText::new(share(t, n.size(), *whole, name)).size(12.0).color(P.muted)).truncate());
                }
            });
            if let Some((whole, _)) = &above {
                ui::bar(ui, (n.size() as f64 / *whole as f64) as f32, part::disk(), wide);
            }
            let mut facts = vec![];
            if n.dir() {
                let files = count(t, n.files(), false);
                facts.push(if n.dirs() > 0 { format!("{files} {} {}", t.tx("em", "in"), count(t, n.dirs(), true)) } else { files });
            }
            if n.times[0] > 0 {
                facts.push(format!("{} {}", t.t("diskmap.modified"), when(n.times[0], t)));
            }
            for f in facts {
                ui.add(Label::new(RichText::new(f).size(12.0).color(P.soft)).wrap());
            }
            // what one should know before touching it
            let from = self.came.as_ref().filter(|x| x.0 == c).and_then(|x| x.1.as_ref());
            for (on, color, text) in [
                (n.category() == SYSTEM && !c.is_empty(), P.warn, t.t("diskmap.cat.systemHint")),
                (n.category() == JUNK && !c.is_empty() && from.is_none(), P.ok, t.t("diskmap.cat.junkHint")),
                (n.denied(), P.warn, t.tx("O Windows não deixou ler esta pasta inteira.", "Windows did not let all of this folder be read.")),
                (n.twin(), P.soft, t.tx("É outro nome de um arquivo que já foi contado: não ocupa mais espaço.", "It is another name of a file that was already counted: it takes no more space.")),
                (n.cloud(), P.soft, t.tx("Há conteúdo só na nuvem: ele não ocupa espaço aqui.", "Some of it is only in the cloud: that takes no space here.")),
                (from == Some(&None), P.soft, t.tx("O Windows perdeu o registro deste item, e por isso ele não aparece na Lixeira. A Limpeza também esvazia estes.", "Windows lost the record of this item, so it does not show in the Recycle Bin. The Cleaner empties these too.")),
            ] {
                if on {
                    ui::notice(ui, color, text);
                }
            }
            if let Some(Some(o)) = from {
                ui::notice(ui, P.soft, &format!("{} {}", t.t("diskmap.bin.from"), o.display()));
            }
            ui.add_space(2.0);
            if n.dir() && c != self.path {
                let text = t.tx("Entrar", "Enter");
                // one thing at a time calls for the eye: a paused reading does it first
                let r = ui.vertical_centered_justified(|ui| if self.paused() { ui::act(ui, "Expand", text, true) } else { ui::go(ui, "Expand", text, true) }).inner;
                if r.clicked() {
                    acts.push(Act::Go(c.clone()));
                }
            }
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                actions(ui, t, n.dir(), acts);
            });
            if !c.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui::icon(ui, "Tag", 15.0, P.soft);
                    ui.add_space(2.0);
                    self.colours(ui, t, &c, acts);
                });
                ui.add_space(2.0);
                let r = ui.vertical_centered_justified(|ui| ui::risk(ui, "Trash2", t.tx("Mover para a Lixeira", "Move to the Recycle Bin"), !self.work.running())).inner;
                bin = r.on_disabled_hover_text(t.tx("Outro item ainda está indo para a Lixeira.", "Another item is still on its way to the Recycle Bin.")).clicked();
            }
            ui::fold(t.t("diskmap.details")).show(ui, |ui| {
                let attrs: Vec<&str> = [(2, "diskmap.attr.hidden"), (4, "diskmap.attr.system"), (1, "diskmap.attr.readonly"), (0x800, "diskmap.attr.compressed"), (0x4000, "diskmap.attr.encrypted"), (0x40_1000, "diskmap.attr.offline"), (0x400, "diskmap.attr.link")].iter().filter(|a| n.attr & a.0 != 0).map(|a| t.t(a.1)).collect();
                let mut rows = vec![(t.t("diskmap.created"), when(n.times[1], t)), (t.tx("Acessado", "Accessed"), when(n.times[2], t))];
                if !attrs.is_empty() {
                    rows.push((t.t("diskmap.attrs"), attrs.join(", ")));
                }
                for (k, v) in rows {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(k).size(12.0).color(P.muted));
                        ui.label(RichText::new(v).size(12.0).color(P.text));
                    });
                }
                ui.add(Label::new(RichText::new(place.to_string_lossy()).font(theme::mono(11.0)).color(P.soft)).wrap());
            });
        });
        if bin {
            self.chosen = Some(c);
            acts.push(Act::Bin);
        }
    }

    /// The largest things in two lists: what is in this folder, and files at any depth.
    fn lists(&mut self, ui: &mut Ui, t: &I18n, rect: Rect, page: &Env, acts: &mut Acts) {
        let Some(both) = self.sum.clone() else { return };
        let (path, s) = &*both;
        let by = page.saved.by;
        let which = self.lit.map_or(0, |k| 1 + k + if by == 0 { 0 } else { CATEGORIES.len() });
        let half = (rect.width() - 10.0) / 2.0;
        let titles = [t.tx("Nesta pasta", "In this folder").to_string(), self.lit.map_or_else(|| t.tx("Maiores arquivos", "Largest files").into(), |k| format!("{}: {}", t.tx("Maiores", "Largest"), kind_name(by, k, t)))];
        for (n, title) in titles.iter().enumerate() {
            let r = Rect::from_min_size(rect.min + vec2(n as f32 * (half + 10.0), 0.0), vec2(half, rect.height()));
            ui.painter().add(ui::plate(r, P.card, P.line));
            let mut c = ui.new_child(UiBuilder::new().id_salt(("list", n)).max_rect(r.shrink2(vec2(10.0, 12.0))));
            c.horizontal(|ui| {
                ui.add_space(8.0);
                ui::section(ui, title);
            });
            let list = if n == 0 { &s.here } else { &s.top[which] };
            if list.is_empty() {
                c.horizontal(|ui| {
                    ui.add_space(8.0);
                    let known = self.tree().at(path).is_some_and(Node::done);
                    ui::help(ui, if n == 1 && self.lit.is_some() { t.t("diskmap.cat.none") } else if known { t.t("diskmap.empty") } else { word(What::Unread, t) });
                });
            }
            let most = list.first().map_or(1, |b| b.size.max(1));
            egui::ScrollArea::vertical().id_salt(n).auto_shrink([false, false]).show(&mut c, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (i, b) in list.iter().enumerate() {
                    let on = self.chosen.as_ref().is_some_and(|c| c.len() == path.len() + b.names.len() && c.starts_with(path) && c.ends_with(&b.names));
                    let name = b.names.last().map_or("", String::as_str);
                    let tint = page.looks.kind(by, usize::from(b.kind[by])).lerp_to_gamma(P.strong, 0.16);
                    let r = ui::row(ui, (n, i), &format!("{name}{}", if b.dir { "\\" } else { "" }), on, 40.0, |ui| {
                        // as wide in every line, so that the bars of all of them end in the same place
                        ui::at_right(ui, |ui| ui.allocate_ui_with_layout(vec2(62.0, 20.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.set_min_width(62.0);
                            ui.add(Label::new(RichText::new(t.bytes(b.size as f64)).font(theme::mono(12.0)).color(P.text)).selectable(false));
                        }));
                        ui::icon(ui, if b.dir { "Folder" } else { ICONS[usize::from(b.kind[1]).min(8)] }, 17.0, if b.dir { P.soft } else { tint });
                        ui.add_space(2.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let above = b.names[..b.names.len().saturating_sub(1)].join("\\");
                            ui.add_space(if n == 0 { 6.0 } else { 1.0 });
                            ui::lines(ui, name, if n == 0 { "" } else if above.is_empty() { t.tx("nesta pasta", "in this folder") } else { &above });
                            if n == 0 {
                                let wide = ui.available_width();
                                ui::bar(ui, (b.size as f64 / most as f64) as f32, tint, wide);
                            }
                        });
                    });
                    let full = || [&path[..], &b.names[..]].concat();
                    if r.double_clicked() {
                        let mut to = full();
                        if !b.dir {
                            to.pop();
                        }
                        acts.push(Act::Go(to));
                    } else if r.clicked() {
                        acts.push(Act::Pick(Some(full())));
                    }
                }
                if n == 0 && s.more > 0 {
                    ui::help(ui, &format!("+ {}", smaller(s.more as u32, t)));
                }
            });
        }
    }

    /// The kinds of file: how much of each there is, and a click lights only one.
    fn legend(&self, ui: &mut Ui, t: &I18n, page: &Env, acts: &mut Acts) {
        let by = page.saved.by;
        let none = vec![];
        let total = self.sum.as_ref().map_or(&none, |s| &s.1.total[by]);
        let all = total.iter().sum::<u64>().max(1) as f64;
        let color = |i: usize, off: bool| page.looks.kind(by, i).lerp_to_gamma(P.strong, 0.08).lerp_to_gamma(P.panel, if off { 0.68 } else { 0.0 });
        ui.spacing_mut().item_spacing.y = 5.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        ui.painter().rect_filled(r, 3.0, P.raised);
        let mut x = r.left();
        for (i, size) in total.iter().enumerate().filter(|s| *s.1 > 0) {
            let w = (*size as f64 / all) as f32 * r.width();
            ui.painter().rect_filled(Rect::from_min_size(pos2(x, r.top()), vec2((w - 1.5).max(0.8), 6.0)), 2.0, color(i, self.lit.is_some_and(|l| l != i)));
            x += w;
        }
        let line = |ui: &Ui| (vec2(ui.available_width(), 38.0), egui::Layout::left_to_right(egui::Align::Center));
        let (size, row) = line(ui);
        ui.allocate_ui_with_layout(size, row, |ui| {
            ui::at_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (n, name) in [(1, t.tx("Tipo", "Type")), (0, t.t("diskmap.colorByCategory"))] {
                    if ui::pick(ui, by == n, RichText::new(name).size(12.0)).on_hover_text(if n == 0 { t.tx("Cores pelo lugar em que cada coisa está", "Colours by where each thing is") } else { t.tx("Cores pelo tipo de cada arquivo", "Colours by the type of each file") }).clicked() {
                        acts.push(Act::By(n));
                    }
                }
            });
            let (size, row) = line(ui);
            ui.allocate_ui_with_layout(size, row.with_main_wrap(true), |ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                // closer together in a small window: a second line would take its room from the map
                let (edge, text, wide) = if r.width() < 900.0 { (6.0, 15.0, 24.0) } else { (9.0, 20.0, 30.0) };
                // less than a thousandth is not to be seen on the map either
                for (i, size) in total.iter().enumerate().filter(|s| *s.1 as f64 > all / 1000.0 || self.lit == Some(s.0)) {
                    let (name, on) = (kind_name(by, i, t), self.lit == Some(i));
                    let dim = self.lit.is_some() && !on;
                    let a = ui::text_in(ui, name, theme::medium(12.0), Color32::PLACEHOLDER, 200.0, 1);
                    let b = ui::text_in(ui, &t.bytes(*size as f64), FontId::proportional(11.0), Color32::PLACEHOLDER, 200.0, 1);
                    let (r, resp) = ui.allocate_exact_size(vec2(a.size().x.max(b.size().x) + wide, 38.0), Sense::click());
                    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
                    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
                    let p = ui.painter();
                    p.rect(r, 8.0, P.raised.gamma_multiply(if on { 1.0 } else { hot }), Stroke::new(1.0, if on { P.corona.gamma_multiply(0.65) } else { P.line_strong.gamma_multiply(hot) }), StrokeKind::Inside);
                    p.rect_filled(Rect::from_min_size(r.min + vec2(edge, 8.0), vec2(4.0, 22.0)), 2.0, color(i, dim));
                    let left = r.left() + text;
                    p.galley(pos2(left, r.center().y + 1.0 - a.size().y), a, if dim { P.muted } else { P.text });
                    p.galley(pos2(left, r.center().y + 1.0), b, P.muted);
                    let resp = resp.on_hover_text(format!("{}\n{}", share(t, *size, all as u64, &cut(&self.here(), 26)), match (by, i) { (0, JUNK) => t.t("diskmap.cat.junkHintLong"), (0, SYSTEM) => t.t("diskmap.cat.systemHintLong"), _ => t.tx("Clique para ver só este tipo no mapa.", "Click to see only this kind on the map.") }));
                    if resp.clicked() {
                        acts.push(Act::Lit((!on).then_some(i)));
                    }
                }
            });
        });
    }

    fn keys(&mut self, ui: &Ui, map: &Response, acts: &mut Acts) {
        let ctx = ui.ctx();
        let focused = ui.memory(|m| m.focused());
        if focused == Some(map.id) {
            ui.memory_mut(|m| m.set_focus_lock_filter(map.id, egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        }
        if self.ask || egui::Popup::is_any_open(ctx) || ui.memory(|m| m.top_modal_layer()).is_some() {
            return;
        }
        let hit = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::CTRL, Key::F) {
            self.find = true;
            ctx.request_repaint();
        }
        if hit(Modifiers::NONE, Key::F5) {
            acts.push(Act::Again);
        }
        // in a text field the rest belongs to the text, and what one came to by Tab keeps its keys
        if focused.is_some_and(|f| f != map.id) {
            return;
        }
        for (b, k, forward) in [(PointerButton::Extra1, Key::ArrowLeft, false), (PointerButton::Extra2, Key::ArrowRight, true)] {
            if hit(Modifiers::ALT, k) || ui.input(|i| i.pointer.button_pressed(b)) {
                ui::back_taken(ctx);
                acts.push(Act::Step(forward));
            }
        }
        if hit(Modifiers::ALT, Key::ArrowUp) || hit(Modifiers::NONE, Key::Backspace) {
            acts.push(if self.path.is_empty() { Act::Places } else { Act::Up });
        }
        for (k, more) in [(Key::Plus, true), (Key::Equals, true), (Key::Minus, false)] {
            if hit(Modifiers::NONE, k) {
                acts.push(Act::Detail(more));
            }
        }
        for (i, k) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4].into_iter().enumerate() {
            if hit(Modifiers::CTRL, k) {
                acts.push(Act::Tag(i as u8 + 1));
            }
        }
        if hit(Modifiers::NONE, Key::Escape) {
            if self.hints {
                self.hints = false;
            } else if self.chosen.is_some() || self.panel {
                acts.push(Act::Pick(None));
            } else if self.lit.is_some() {
                self.lit = None;
            } else {
                self.text.clear();
            }
        }
        if let Some(c) = &self.chosen {
            if self.node(c).is_some_and(Node::dir) && hit(Modifiers::NONE, Key::Enter) {
                acts.push(Act::Go(c.clone()));
            } else if hit(Modifiers::NONE, Key::Delete) {
                acts.push(Act::Bin);
            }
        }
        for (k, to) in [(Key::ArrowLeft, vec2(-1.0, 0.0)), (Key::ArrowRight, vec2(1.0, 0.0)), (Key::ArrowUp, vec2(0.0, -1.0)), (Key::ArrowDown, vec2(0.0, 1.0))] {
            if hit(Modifiers::NONE, k) && let Some(n) = self.beside(to) {
                acts.push(Act::Pick(Some(n)));
            }
        }
    }
    /// The item that an arrow key goes to: on the map the next block on that side, in the lists the next line.
    fn beside(&self, to: Vec2) -> Option<Names> {
        if self.list {
            let (path, list) = self.sum.as_ref().map(|s| (&s.0, &s.1.here))?;
            let at = self.chosen.as_ref().and_then(|c| list.iter().position(|b| c.split_last().is_some_and(|(last, up)| up == &path[..] && Some(last) == b.names.last())));
            let i = at.map_or(0, |i| i.saturating_add_signed(to.y as isize).min(list.len() - 1));
            return Some([&path[..], &list.get(i)?.names[..]].concat());
        }
        let plan = self.plan.as_ref()?;
        let at = self.chosen.as_ref().and_then(|c| plan.find(key_of(c)));
        plan.names(at.map_or_else(|| plan.cells.iter().position(|c| c.what.item()), |i| plan.beside(i, to))?)
    }

    fn confirm(&mut self, ui: &Ui, t: &I18n) {
        if !self.ask {
            return;
        }
        let Some((c, x)) = self.chosen.clone().and_then(|c| Some((self.scan.root.at(&c)?, c))).map(|(x, c)| (c, x)) else { return self.ask = false };
        if !x.done() {
            self.said = Some(Said::Bad(t.tx("Espere a leitura desta pasta acabar: ainda não se sabe tudo que ela tem.", "Wait until this folder is read: what it has is not all known yet.").into()));
            return self.ask = false;
        }
        let p = real(&self.scan.root, &c);
        let mut s = format!("{}\n\n{}", p.display(), t.bytes(x.size() as f64));
        if x.dir() {
            s += &format!(", {}", count(t, x.files(), false));
        }
        if x.cloud() {
            s += &format!("\n\n{}", t.tx("Há arquivos que estão só na nuvem: eles não ocupam espaço aqui, e apagar daqui também os tira da nuvem.", "Some files are only in the cloud: they take no space here, and deleting them here also removes them from the cloud."));
        }
        if self.kept.is_some() && x.dir() {
            s += &format!("\n\n{}", t.tx("A pasta vai inteira, não só o que o filtro mostra.", "The whole folder goes, not only what the filter shows."));
        }
        if x.category() == SYSTEM {
            s += &format!("\n\n{}", t.t("diskmap.cat.systemTrashWarn"));
        }
        let size = x.size();
        if let Some(yes) = ui::confirm(ui.ctx(), t, "disk-trash", t.t("diskmap.trashConfirm"), &s, t.t("diskmap.trashYes")) {
            self.ask = false;
            if yes {
                let (t, root) = (t.clone(), self.scan.root.clone());
                self.leaving = Some(key_of(&c));
                self.work.start(ui.ctx(), move || {
                    let _cut = proc::Busy::new("um envio para a Lixeira", "a move to the Recycle Bin");
                    let r = diskbin::recycle(&p, size, &t).map(|()| root.forget(&c).unwrap_or(0));
                    (c, r)
                });
            }
        }
    }
}

/// Whatever happens to a map, nobody goes on reading for it.
impl Drop for Map {
    fn drop(&mut self) {
        self.scan.pause();
    }
}

// ---- words and pieces ----

fn secs() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}
fn when(secs: u32, t: &I18n) -> String {
    let d = chrono::DateTime::from_timestamp(i64::from(secs), 0).filter(|_| secs > 0);
    d.map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string())
}
/// How many maps to keep, counting the one on screen. `others`: how many items each one before it has.
fn kept(others: impl Iterator<Item = u32>) -> usize {
    let mut all = 0u32;
    1 + others.take(KEPT.0 - 1).take_while(|n| { all = all.saturating_add(*n); all <= KEPT.1 }).count()
}
/// Frees something large on a thread of its own: a million names take a moment, and the window would wait for it.
fn free(x: impl Send + 'static) {
    std::thread::spawn(move || drop(x));
}
/// As much of a line as there is room for: the first piece always, and the ones after it until one does not fit.
fn fitting(pieces: Vec<String>, fits: impl Fn(&str) -> bool) -> String {
    let mut line = String::new();
    for p in pieces {
        let more = line.clone() + &p;
        if !line.is_empty() && !fits(&more) {
            break;
        }
        line = more;
    }
    line
}
/// Why a place cannot be read, and what can be done about it.
fn refused<'a>(e: &std::io::Error, place: &Path, t: &'a I18n) -> (&'a str, String) {
    if e.kind() == std::io::ErrorKind::NotFound {
        return if place.parent().is_none() {
            (t.tx("Este disco não está mais aqui", "This drive is no longer here"), t.tx("Ligue o disco de novo e tente outra vez.", "Plug it in again and try once more.").into())
        } else {
            (t.tx("Esta pasta não está mais aqui", "This folder is no longer here"), t.tx("Ela foi apagada, mudou de lugar ou está em um disco desligado.", "It was deleted, moved, or is on a drive that is not plugged in.").into())
        };
    }
    // Windows says it in the language of the person; the number that comes after it is for programs
    let why = e.to_string();
    (t.tx("O Windows não deixou ler este local", "Windows did not let this place be read"), why.split(" (os error").next().unwrap_or_default().into())
}
/// A folder that was read and takes no room on the drive: icon, title and why.
fn weightless<'a>(n: &Node, t: &'a I18n) -> (&'static str, &'a str, String) {
    if n.files() == 0 {
        return ("FolderOpen", t.t("diskmap.empty"), if n.dirs() > 0 { format!("{} {}.", t.tx("Só há pastas vazias dentro:", "There are only empty folders inside:"), count(t, n.dirs(), true)) } else { String::new() });
    }
    let files = count(t, n.files(), false);
    if n.cloud() {
        ("Cloud", t.tx("Tudo aqui está só na nuvem", "Everything here is only in the cloud"), format!("{files}. {}", t.tx("O conteúdo não está neste PC, e por isso não ocupa espaço nele.", "The content is not on this PC, so it takes no space on it.")))
    } else {
        ("FolderOpen", t.tx("Nada aqui ocupa espaço", "Nothing here takes space"), format!("{files}. {}", t.tx("São arquivos vazios, ou outros nomes de arquivos já contados em outra pasta.", "They are empty files, or other names of files already counted in another folder.")))
    }
}
/// The same place, however it was written.
fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    plain(a) == plain(b)
}
fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().trim_end_matches('\\').into(), |n| n.to_string_lossy().into_owned())
}
fn cut(s: &str, most: usize) -> String {
    if s.chars().count() <= most { s.into() } else { s.chars().take(most - 1).chain(['…']).collect() }
}
fn lock(m: &Mutex<Vec<Map>>) -> MutexGuard<'_, Vec<Map>> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
/// Name of a kind in the legend, short enough for all of them to fit on a line.
fn kind_name<'a>(by: usize, i: usize, t: &I18n) -> &'a str {
    const NAMES: [&[(&str, &str)]; 2] = [
        &[("Sistema", "System"), ("Programas", "Programs"), ("Jogos", "Games"), ("Pessoal", "Personal"), ("Compactados", "Archives"), ("Desenvolvimento", "Development"), ("Lixo", "Junk"), ("Outros", "Other")],
        &[("Vídeo", "Video"), ("Áudio", "Audio"), ("Imagem", "Image"), ("Compactado", "Archive"), ("Programa", "Program"), ("Código", "Code"), ("Documento", "Document"), ("Dados", "Data"), ("Outros", "Other")],
    ];
    let (pt, en) = NAMES[by][i.min(NAMES[by].len() - 1)];
    t.tx(pt, en)
}
fn word(w: What, t: &I18n) -> &str {
    match w {
        What::Unread => t.tx("Ainda não lido", "Not read yet"),
        What::Unseen => t.tx("Não visível", "Not visible"),
        What::Bin => t.tx("Na Lixeira", "In the Recycle Bin"),
        What::Free => t.t("diskmap.free"),
        _ => "",
    }
}
/// "1 arquivo", "3 pastas"
fn count(t: &I18n, n: u32, dirs: bool) -> String {
    let (one, more) = if dirs { (t.tx("pasta", "folder"), t.t("diskmap.folders")) } else { (t.tx("arquivo", "file"), t.t("diskmap.files")) };
    format!("{} {}", t.num(f64::from(n), 0), if n == 1 { one } else { more })
}
fn smaller(n: u32, t: &I18n) -> String {
    if n == 1 { t.tx("1 item menor", "1 smaller item").into() } else { format!("{} {}", t.num(f64::from(n), 0), t.t("diskmap.smaller")) }
}
/// "Vídeo, Pessoal"
fn about(n: &Node, t: &I18n) -> String {
    let what = if n.dir() { t.tx("Pasta", "Folder") } else if n.class() + 1 == CLASSES.len() { t.tx("Arquivo", "File") } else { kind_name(1, n.class(), t) };
    let place = kind_name(0, n.category(), t);
    // "Compactado, Compactados" says it twice
    if n.category() + 1 == CATEGORIES.len() || place.starts_with(what) { what.into() } else { format!("{what}, {place}") }
}
/// "33% de Jogos"
fn share(t: &I18n, size: u64, whole: u64, of: &str) -> String {
    let v = size as f64 / whole as f64 * 100.0;
    let less = if v < 0.05 && size > 0 { t.tx("menos de ", "less than ") } else { "" };
    format!("{less}{}% {} {of}", t.num(if less.is_empty() { v } else { 0.1 }, usize::from(v < 9.95)), t.tx("de", "of"))
}
/// One line of a menu or of the actions of an item. `on`: it is a switch, and it is on.
fn item(ui: &mut Ui, icon: &'static str, text: &str, keys: &str, on: bool) -> bool {
    ui::row(ui, (icon, text), text, false, 31.0, |ui| {
        ui::at_right(ui, |ui| {
            if on {
                ui::icon(ui, "Check", 14.0, P.corona);
            } else if !keys.is_empty() {
                ui.add(Label::new(RichText::new(keys).font(theme::mono(10.5)).color(P.muted)).selectable(false));
            }
        });
        ui::icon(ui, icon, 15.0, P.soft);
        ui.add_space(2.0);
        ui.add(Label::new(RichText::new(text).size(13.0).color(P.text)).truncate().selectable(false));
    }).clicked()
}
fn actions(ui: &mut Ui, t: &I18n, dir: bool, acts: &mut Acts) {
    for (d, icon, text) in [(Do::Open, if dir { "FolderOpen" } else { "ExternalLink" }, t.t(if dir { "diskmap.openFolder" } else { "diskmap.openFile" })), (Do::Show, "Search", t.t("diskmap.reveal")), (Do::Copy, "Copy", t.t("diskmap.copy")), (Do::About, "Info", t.tx("Propriedades", "Properties"))] {
        if item(ui, icon, text, "", false) {
            acts.push(Act::Do(d));
        }
    }
}

// ---- the page ----

/// What the page knows and its views need.
struct Env<'a> {
    saved: &'a Saved,
    looks: &'a Looks,
    drives: &'a [Drive],
    folders: &'a [(usize, PathBuf)],
    /// Which drives there are is being asked.
    asking: bool,
}
impl Env<'_> {
    /// Width of a drive in the strip: the title keeps its room, and a few drives are not stretched.
    fn chip(&self, ui: &Ui) -> f32 {
        ((ui.ctx().content_rect().width() * 0.42 - 96.0) / self.drives.len().max(1) as f32 - 8.0).clamp(112.0, 176.0)
    }
    fn strip_width(&self, ui: &Ui) -> f32 {
        self.drives.len() as f32 * (self.chip(ui) + 8.0) + 94.0
    }
    /// The drives over an open map, with the one on screen lit, and the folders.
    fn strip(&self, ui: &mut Ui, t: &I18n, open: &Path, acts: &mut Acts) {
        ui.spacing_mut().item_spacing.x = 8.0;
        let turned = ui.layout().prefer_right_to_left();
        let (n, wide) = (self.drives.len(), self.chip(ui));
        for i in 0..=n {
            let i = if turned { n - i } else { i };
            if let Some(d) = self.drives.get(i) {
                if d.chip(ui, t, same(&d.root, open), wide).clicked() {
                    acts.push(Act::Open(d.root.clone()));
                }
                continue;
            }
            let (on, name) = (open.parent().is_some(), t.tx("Pastas", "Folders"));
            let (r, resp) = ui.allocate_exact_size(vec2(94.0, 46.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
            ui::surface(ui, r, &resp, part::disk(), on);
            let c = if on { P.strong } else { P.soft };
            ui::icon_at(ui, "FolderOpen", pos2(r.left() + 20.0, r.center().y), 16.0, c);
            ui.painter().text(pos2(r.left() + 35.0, r.center().y), egui::Align2::LEFT_CENTER, name, theme::medium(12.0), c);
            egui::Popup::menu(&resp).width(290.0).show(|ui| self.places(ui, t, acts));
        }
    }
    fn places(&self, ui: &mut Ui, t: &I18n, acts: &mut Acts) {
        ui.spacing_mut().item_spacing.y = 2.0;
        if item(ui, "FolderPlus", t.tx("Escolher pasta...", "Choose a folder..."), "", false) {
            acts.push(Act::Browse);
        }
        let known = self.folders.iter().map(|(n, p)| (FOLDERS[*n].0, t.tx(FOLDERS[*n].1[0], FOLDERS[*n].1[1]).to_string(), p));
        for (icon, name, p) in known.chain(self.saved.folders.iter().map(|p| ("Clock", p.to_string_lossy().into_owned(), p))) {
            if item(ui, icon, &name, "", false) {
                acts.push(Act::Open(p.clone()));
            }
        }
    }

    /// The drives and folders to choose from: one click and the map begins.
    fn start(&self, ui: &mut Ui, t: &I18n, ready: bool, maps: &[Map], acts: &mut Acts) {
        ui::page(ui, t.t("diskmap.title"), t.tx("Escolha um disco: os blocos aparecem e se dividem enquanto ele é lido.", "Choose a drive: the blocks appear and split while it is read."), |ui| if ui::again(ui, t, self.asking) {
            acts.push(Act::Ask);
        });
        if !ready {
            ui::grid(ui, 320.0, 2, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 150.0)));
        }
        ui::grid(ui, 320.0, self.drives.len(), |ui, n| {
            let d = &self.drives[n];
            let state = maps.iter().find(|m| same(&m.root, &d.root)).map_or("", |m| if m.scan.reading() { t.tx("Lendo", "Reading") } else if m.paused() { t.tx("Pausado", "Paused") } else { t.tx("Mapa pronto", "Map ready") });
            if d.tile(ui, t, state).clicked() {
                acts.push(Act::Open(d.root.clone()));
            }
        });
        ui.add_space(8.0);
        ui::section(ui, t.tx("Ou só uma pasta", "Or just a folder"));
        ui.add_space(2.0);
        ui::grid(ui, 236.0, self.folders.len() + 1, |ui, n| {
            let tint = part::disk();
            if let Some((f, p)) = self.folders.get(n) {
                let (icon, name, line) = FOLDERS[*f];
                if ui::tile(ui, icon, tint, t.tx(name[0], name[1]), t.tx(line[0], line[1]), None).clicked() {
                    acts.push(Act::Open(p.clone()));
                }
            } else if ui::tile(ui, "FolderPlus", tint, t.t("diskmap.pickFolder"), t.tx("Ou solte uma pasta aqui", "Or drop a folder here"), None).clicked() {
                acts.push(Act::Browse);
            }
        });
        if !self.saved.folders.is_empty() {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t.tx("Últimas:", "Recent:")).size(12.0).color(P.muted));
                for p in &self.saved.folders {
                    if ui::small(ui, name_of(p)).on_hover_text(p.to_string_lossy()).clicked() {
                        acts.push(Act::Open(p.clone()));
                    }
                }
            });
        }
    }
}

#[derive(Default)]
pub struct Page {
    /// The one on screen first. A thread frees them when nobody looks at them for a while.
    maps: Arc<Mutex<Vec<Map>>>,
    /// One of them is on screen, and not the places to choose from.
    open: bool,
    /// Another page is on screen.
    away: Arc<AtomicBool>,
    watched: bool,
    wanted: Option<PathBuf>,
    browse: Ask<PathBuf>,
    /// None until they were read.
    saved: Option<Saved>,
    loading: Job<Saved>,
    /// The place whose map was freed while nobody looked at it: it opens again with the page.
    freed: Arc<Mutex<Option<PathBuf>>>,
    more: More,
    /// The drives there were when `more` was asked.
    asked: Option<Vec<String>>,
    asking: Job<More>,
    network: Vec<Drive>,
    calling: Job<Vec<Drive>>,
    looks: Option<Looks>,
    said: Option<(Said, f64)>,
}

impl Page {
    /// What is not known yet is asked on other threads.
    fn learn(&mut self, ctx: &Context, s: &sensors::Snapshot) {
        // on its own: a drive that sleeps, or a folder in the network, may keep the others waiting
        if let Some(saved) = self.loading.poll() {
            self.saved = Some(saved.unwrap_or_default());
        } else if self.saved.is_none() && !self.loading.running() {
            self.loading.start(ctx, || if cfg!(test) { Saved::default() } else { settings::load("diskmap") });
        }
        if let Some(Ok(more)) = self.asking.poll() {
            self.more = more;
        }
        if let Some(Ok(n)) = self.calling.poll() {
            self.network = n;
        }
        let mounts: Vec<String> = s.volumes.iter().map(|v| v.mount.clone()).collect();
        if self.asked.as_ref() != Some(&mounts) && !self.asking.running() {
            if self.asked.is_none() && !self.calling.running() {
                self.calling.start(ctx, diskdrives::network);
            }
            self.asked = Some(mounts.clone());
            self.asking.start(ctx, move || More::ask(&mounts));
        }
    }
    fn save(&mut self, f: impl FnOnce(&mut Saved)) {
        if let Some(s) = &mut self.saved {
            f(s);
            if !cfg!(test) {
                settings::save_later("diskmap", s);
            }
        }
    }

    fn read(&mut self, ctx: &Context, root: PathBuf) {
        self.open = true;
        let mut maps = lock(&self.maps);
        if let Some(i) = maps.iter().position(|m| same(&m.root, &root)) {
            maps[..=i].rotate_right(1);
            if !maps[0].held {
                maps[0].scan.go();
            }
        } else {
            let mut m = Map::new(ctx, root.clone());
            m.tags = self.saved.as_ref().map(|s| s.tags_of(&root)).unwrap_or_default();
            maps.insert(0, m);
        }
        // one at a time: two readings of the same disk are slower than one after the other
        maps[1..].iter().for_each(|m| m.scan.pause());
        let kept = kept(maps[1..].iter().map(|m| m.scan.root.files() + m.scan.root.dirs()));
        free(maps.split_off(kept));
        drop(maps);
        if root.parent().is_some() {
            self.save(|s| {
                s.folders.retain(|f| !same(f, &root));
                s.folders.insert(0, root);
                s.folders.truncate(4);
            });
        }
        if std::mem::replace(&mut self.watched, true) {
            return;
        }
        let (maps, away, freed) = (Arc::downgrade(&self.maps), self.away.clone(), self.freed.clone());
        std::thread::spawn(move || {
            let mut since = 0;
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let Some(maps) = maps.upgrade() else { return };
                since = if away.load(Relaxed) || !visible() { since + 1 } else { 0 };
                if since >= 10 && !lock(&maps).iter().any(|m| m.scan.reading()) {
                    let old = std::mem::take(&mut *lock(&maps));
                    if let Some(m) = old.first() {
                        *freed.lock().unwrap_or_else(PoisonError::into_inner) = Some(m.root.clone());
                    }
                    drop(old); // without the lock: a million names take a moment
                }
            }
        });
    }

    /// What was just done, or did not work, over the bottom of the page.
    fn message(&mut self, ui: &Ui, t: &I18n, acts: &mut Acts) {
        let time = ui.input(|i| i.time);
        let Some((said, at)) = &self.said else { return };
        let (icon, color, text, lasts) = match said { Said::Good(s) => ("Check", P.ok, s, 3.0), Said::Part(s) => ("AlertTriangle", P.warn, s, 9.0), Said::Bad(s) => ("AlertTriangle", P.bad, s, 12.0), Said::Binned(s) => ("Trash2", P.ok, s, 9.0) };
        let left = at + lasts - time;
        if left <= 0.0 {
            return self.said = None;
        }
        ui.ctx().request_repaint_after(Duration::from_secs_f64(left));
        let r = ui.clip_rect();
        let mut close = false;
        egui::Area::new(Id::unique("diskmap-said")).order(egui::Order::Foreground).pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(pos2(r.center().x, r.bottom() - 84.0)).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(P.raised).stroke(Stroke::new(1.0, P.line_strong)).corner_radius(12).inner_margin(egui::Margin::symmetric(14, 9)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::icon(ui, icon, 16.0, color);
                    ui.add(Label::new(ui::text_in(ui, text, FontId::proportional(13.0), P.text, 560.0, 4)).selectable(false));
                    if matches!(said, Said::Binned(_)) && ui::small(ui, t.tx("Abrir a Limpeza", "Open the Cleaner")).clicked() {
                        acts.push(Act::Clean);
                    }
                    close = ui::icon_button(ui, "X", t.tx("Fechar", "Close")).clicked();
                });
            });
        });
        if close {
            self.said = None;
        }
    }
}
/// The window of DarkHub is there, and not only its icon near the clock.
fn visible() -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsWindowVisible};
    // SAFETY: only a question; a window that is gone answers no.
    unsafe { IsWindowVisible(HWND(sys::window() as *mut _)) }.as_bool()
}

impl dh_core::Page for Page {
    /// A drive or folder to read.
    fn open_tab(&mut self, tab: &str) {
        // "C:" alone would be the folder that this program is in on that drive
        let p = PathBuf::from(if tab.len() == 2 && tab.ends_with(':') { format!("{tab}\\") } else { tab.replace('/', "\\") });
        if p.is_absolute() {
            self.wanted = Some(p);
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (ctx, t) = (ui.ctx().clone(), cx.t);
        // the bin may have been emptied on another page, or in Explorer
        let back = self.away.swap(false, Relaxed) || ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true))));
        let s = cx.sensors.snapshot();
        self.learn(&ctx, &s);
        if let Some(p) = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            // on that thread: a place in the network may take long to say what it is
            self.browse.open(&ctx, move |_| if p.is_dir() { Some(p) } else { p.parent().map(Into::into) });
        }
        let freed = self.freed.lock().unwrap_or_else(PoisonError::into_inner).take().filter(|_| self.open);
        self.wanted = self.browse.poll().or(self.wanted.take()).or(freed);
        if self.saved.is_some() && let Some(p) = self.wanted.take() {
            self.read(&ctx, p);
        }

        let drives = diskdrives::drives(&s, &self.more, &self.network, t);
        let (saved, looks) = (self.saved.clone().unwrap_or_default(), self.looks.take().unwrap_or_else(Looks::new));
        let page = Env { saved: &saved, looks: &looks, drives: &drives, folders: &self.more.folders, asking: self.asking.running() || self.calling.running() };
        let mut acts = vec![];
        // out of the lock while they are drawn
        let mut maps = std::mem::take(&mut *lock(&self.maps));
        maps.iter_mut().for_each(|m| m.look |= back);
        if let Some(m) = maps.first_mut().filter(|_| self.open) {
            m.show(ui, t, &page, &mut acts);
            if let Some(s) = m.said.take() {
                self.said = Some((s, ui.input(|i| i.time)));
            }
            // a folder that is gone is not offered again
            if m.scan.fail.get().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) && saved.folders.contains(&m.root) {
                let gone = m.root.clone();
                self.save(|s| s.folders.retain(|f| *f != gone));
            }
        } else if self.wanted.is_none() {
            page.start(ui, t, s.ready || !drives.is_empty(), &maps, &mut acts);
        }
        self.message(ui, t, &mut acts);
        if !acts.is_empty() {
            ctx.request_repaint();
        }
        let mut open = None;
        for a in acts {
            match a {
                Act::Open(p) => open = Some(p),
                Act::Places => self.open = false,
                Act::Ask => self.asked = None,
                Act::Browse => self.browse.open(&ctx, |d| d.pick_folder()),
                Act::Clean => nav::go_to(cx, "cleaner", ""),
                Act::By(by) => {
                    maps.iter_mut().for_each(|m| m.lit = None);
                    self.save(|s| s.by = by);
                }
                Act::Detail(more) => self.save(|s| s.detail = if more { (s.detail + 1).min(DETAIL.len() - 1) } else { s.detail.saturating_sub(1) }),
                Act::Free(on) => self.save(|s| s.free = on),
                a => if let Some(m) = maps.first_mut() {
                    let tag = matches!(a, Act::Tag(_));
                    m.act(&ctx, t, a);
                    if tag {
                        self.save(|s| s.tagged(&m.root, &m.tags));
                    }
                }
            }
        }
        self.looks = Some(looks);
        *lock(&self.maps) = maps;
        if let Some(p) = open {
            self.read(&ctx, p);
        }
    }

    fn hidden(&mut self, _: &mut Cx) {
        self.away.store(true, Relaxed);
        self.asked = None; // the drives may be others when it comes back
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        lock(&self.maps).iter().find(|m| m.scan.reading()).map(|m| (format!("{} {}", t.tx("lendo", "reading"), m.short()), P.corona))
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        lock(&self.maps).iter().for_each(|m| m.scan.pause());
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diskscan::tests::{file, folder};
    use crate::vault::tests::Dir;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn totals_and_reports() {
        let n = folder("E:\\", vec![folder("Movies", vec![file("a.mkv", 90_000), folder("old", vec![file("b.zip", 40_000)])]), file("say, hi.txt", 20_000), file("nothing", 0)]);
        let s = sum(&n);
        assert_eq!((s.total[1][0], s.total[1][3], s.total[1][6], s.total[1].iter().sum::<u64>()), (90_000, 40_000, 20_000, 150_000));
        assert_eq!((s.here.iter().map(|b| (b.size, b.names[0].as_str(), b.dir)).collect::<Vec<_>>(), s.more), (vec![(130_000, "Movies", true), (20_000, "say, hi.txt", false), (0, "nothing", false)], 0));
        assert_eq!((s.top[0].len(), s.top[1 + CATEGORIES.len() + 3][0].names.join("\\")), (3, "Movies\\old\\b.zip".into()));
        let t = I18n::new(Lang::En);
        let mut out = vec![];
        csv(&n, Path::new("E:\\"), &t, &mut out).unwrap();
        let c = String::from_utf8(out).unwrap();
        assert!(c.starts_with('\u{feff}') && c.lines().count() == 5 && c.contains("\"E:\\say, hi.txt\",\"say, hi.txt\",20000,"), "{c}");
        let mut out = vec![];
        csv(&n, Path::new("E:\\"), &I18n::new(Lang::Pt), &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("\"E:\\say, hi.txt\";\"say, hi.txt\";20000;"), "Excel in Portuguese splits at ;");
        // the name of a file is not a formula, and its path stays as it is
        let mut out = vec![];
        csv(&folder("E:\\", vec![file("=1+1.txt", 5)]), Path::new("E:\\"), &t, &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("\"E:\\=1+1.txt\",\"'=1+1.txt\",5,"));
        let mut out = vec![];
        report(&n, Path::new("E:\\"), "", true, &t, &mut out).unwrap();
        let r = String::from_utf8(out).unwrap();
        assert!(r.contains("Movies\\\r\n") && r.contains("E:\\Movies\\old\\b.zip") && r.find("Movies\\\r\n") < r.find("say, hi.txt\r\n") && !r.contains("missing"), "{r}");
        let mut out = vec![];
        report(&n, Path::new("E:\\"), "", false, &t, &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("some items are missing"));
    }
    #[test]
    fn colours_stay_with_the_place() {
        let mut s: Saved = serde_json::from_str("{\"by\":1}").unwrap(); // of a version without them
        let red = HashMap::from([(key_of(&["Jogos".into()]), 1u8)]);
        s.tagged(Path::new("D:\\"), &red);
        s.tagged(Path::new("E:\\"), &HashMap::from([(1, 2)]));
        let mut s: Saved = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!((s.by, s.tags_of(Path::new("d:\\")), s.tags_of(Path::new("C:\\")).len()), (1, red, 0));
        s.tagged(Path::new("d:\\"), &HashMap::new());
        assert!(s.tags.len() == 1 && s.tags_of(Path::new("D:\\")).is_empty());
    }
    #[test]
    fn places_and_words() {
        assert!(same(Path::new("d:\\"), Path::new("D:")) && same(Path::new("D:/A b/c"), Path::new("D:\\a b\\c\\")) && same(Path::new("C:\\A b\\"), Path::new("c:\\a B")) && !same(Path::new("C:\\a"), Path::new("C:\\ab")));
        assert_eq!((name_of(Path::new("D:\\")), name_of(Path::new("D:\\a\\b.c")), name_of(Path::new(r"\\nas\films\"))), ("D:".into(), "b.c".into(), r"\\nas\films".into()));
        assert_eq!((cut("abc", 3), cut("açúcar", 4)), ("abc".into(), "açú…".into()));
        let t = I18n::new(Lang::Pt);
        assert_eq!((share(&t, 1, 3, "X"), share(&t, 1, 300, "X"), share(&t, 1, 9_999, "X"), share(&t, 0, 9, "X")), ("33% de X".into(), "0,3% de X".into(), "menos de 0,1% de X".into(), "0,0% de X".into()));
        assert_eq!((smaller(1, &t), smaller(1_200, &t), when(0, &t)), ("1 item menor".into(), "1.200 itens menores".into(), "--".into()));
        assert_eq!((count(&t, 1, false), count(&t, 1, true), count(&t, 1_200, false), count(&t, 0, true)), ("1 arquivo".into(), "1 pasta".into(), "1.200 arquivos".into(), "0 pastas".into()));
        assert_eq!((about(&file("a.zip", 1), &t), about(&folder("a", vec![]), &t)), ("Compactado".into(), "Pasta".into()));
        for by in 0..2 {
            assert!((0..[CATEGORIES.len(), CLASSES.len()][by]).all(|i| !kind_name(by, i, &t).is_empty()));
        }
        assert_eq!([&[][..], &[9], &[9, 9, 9], &[2_400_000, 1_500_000], &[2_400_000, 2_400_000], &[5_000_000, 9]].map(|l| kept(l.iter().copied())), [1, 2, 3, 3, 2, 1]);
        let line = |most: usize| fitting(["12 GB", " em 3 arquivos", ". Lido em 2 s."].map(String::from).into(), |s| s.len() <= most);
        assert_eq!([line(0), line(20), line(99)], ["12 GB", "12 GB em 3 arquivos", "12 GB em 3 arquivos. Lido em 2 s."]);
        let e = |n| std::io::Error::from_raw_os_error(n);
        let no = |n, p: &str| refused(&e(n), Path::new(p), &t);
        assert_eq!([no(2, "E:\\x").0, no(3, "E:\\").0, no(5, "E:\\x").0], ["Esta pasta não está mais aqui", "Este disco não está mais aqui", "O Windows não deixou ler este local"]);
        assert!(!no(5, "E:\\x").1.is_empty() && !no(5, "E:\\x").1.contains("os error"), "{}", no(5, "E:\\x").1);
        let void = folder("a", vec![folder("b", vec![])]);
        assert_eq!((weightless(&folder("a", vec![]), &t).2, weightless(&void, &t).2, weightless(&folder("a", vec![file("x", 0)]), &t).1), (String::new(), "Só há pastas vazias dentro: 1 pasta.".into(), "Nada aqui ocupa espaço"));
        assert!(ICONS.len() == CLASSES.len() && ICONS.iter().chain(&["Folder", "Trash2", "Disc", "Search", "Lock", "Layers", "Expand", "Treemap", "Filter", "HardDrive", "FolderPlus", "FolderOpen", "Clock", "Tag", "MoreHorizontal", "HelpCircle", "Pause", "PlayFill", "RefreshCw", "List", "Plus", "Minus", "Home", "AlertTriangle", "Check", "Info", "Copy", "ExternalLink", "FileText", "X", "Cloud"]).all(|i| ui::has_icon(i)));
    }

    type H = Harness<'static, Page>;
    thread_local! { static SPENT: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(vec![]) }; }
    fn open(d: &Path) -> H {
        let mut page = Page::default();
        dh_core::Page::open_tab(&mut page, &d.to_string_lossy());
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut first = true;
        Harness::builder().with_size(vec2(1300.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            let t = Instant::now();
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(Lang::En), sensors: &sensors, go: &mut None });
            SPENT.with_borrow_mut(|l| l.push(t.elapsed().as_secs_f32() * 1000.0));
        }, page)
    }
    fn map<R>(h: &H, f: impl FnOnce(&Map) -> R) -> R {
        f(&lock(&h.state().maps)[0])
    }
    fn wait(h: &mut H, what: &str, f: impl Fn(&Map) -> bool) {
        for _ in 0..600 {
            h.step();
            if lock(&h.state().maps).first().is_some_and(&f) {
                return h.run_steps(3);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("waited too long for {what}");
    }
    /// Everything that is worked out on other threads is there.
    fn settle(h: &mut H) {
        // the reading may end between a frame and this question: what was worked out while it went on does not count
        let last = |m: &Map| m.plans.from.as_ref().is_some_and(|f| (f.edition, f.turn, f.key, f.live) == (m.edition, m.turn, key_of(&m.path), false)) && m.sums.from.as_ref().is_some_and(|f| !f.3);
        wait(h, "the plan", |m| m.scan.root.done() && last(m) && !m.plans.job.running() && !m.sums.job.running() && !m.sift.job.running() && m.plan.is_some() && m.sum.is_some() && m.hold.is_none());
    }
    /// A click in the middle of a block, or `times` of them.
    fn click(h: &mut H, names: &[&str], button: PointerButton, times: usize) {
        let corner = h.get_by_label_contains("Click to select").rect().min;
        let at = map(h, |m| {
            let p = m.plan.as_ref().unwrap();
            let i = p.find(key_of(&names.iter().map(|n| n.to_string()).collect::<Names>())).unwrap_or_else(|| panic!("{names:?} is not drawn"));
            corner + if p.cells[i].what == What::Folder && !p.cells[i].closed { m.shown[i].min + vec2(12.0, 6.0) - Pos2::ZERO } else { m.shown[i].center() - Pos2::ZERO }
        });
        h.event(egui::Event::PointerMoved(at));
        h.step();
        for _ in 0..times {
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
                h.step();
            }
        }
        h.run_steps(2);
    }
    fn names(l: &[&str]) -> Option<Names> {
        Some(l.iter().map(|s| s.to_string()).collect())
    }

    /// Read, choose, enter, go back, colour, read again and filter; asking to delete and cancelling leaves the file alone.
    #[test]
    fn walks_the_map() {
        let d = Dir::new("mapui");
        std::fs::create_dir_all(d.0.join("Movies\\old")).unwrap();
        for (f, size) in [("Movies\\a.mkv", 900_000), ("Movies\\old\\b.zip", 400_000), ("say, hi.txt", 200_000)] {
            std::fs::write(d.0.join(f), vec![7; size]).unwrap();
        }
        let mut h = open(&d.0);
        settle(&mut h);
        click(&mut h, &["Movies", "a.mkv"], PointerButton::Primary, 1);
        assert_eq!(map(&h, |m| (m.chosen.clone(), m.panel)), (names(&["Movies", "a.mkv"]), false));
        h.run_steps(30); // the panel waits for the time of a second click
        assert!(map(&h, |m| m.panel));
        h.get_by_role_and_label(Role::Button, "Properties");
        settle(&mut h);
        click(&mut h, &["Movies"], PointerButton::Primary, 2);
        assert_eq!(map(&h, |m| (m.path.clone(), m.chosen.clone())), (names(&["Movies"]).unwrap(), None));
        // over the map, beside the path: how much there is in the folder, or passes the filter
        let much = |h: &H| {
            let size = I18n::new(Lang::En).bytes(map(h, |m| m.tree().at(&m.path).unwrap().size()) as f64);
            let top = h.get_by_label_contains("Click to select").rect().top();
            h.query_all_by_label(&size).any(|n| n.rect().bottom() <= top)
        };
        assert!(much(&h));
        h.key_press(Key::Backspace);
        settle(&mut h);
        assert_eq!(map(&h, |m| (m.path.len(), m.chosen.clone())), (0, names(&["Movies"])));
        h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
        settle(&mut h);
        assert_eq!(map(&h, |m| m.path.clone()), ["Movies"]);
        h.key_press(Key::Backspace);
        settle(&mut h);
        h.key_press(Key::Escape);
        // the keyboard alone: the first block, the one beside it and into the folder
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
        assert_eq!(map(&h, |m| m.chosen.clone()), names(&["Movies"]));
        h.key_press_modifiers(Modifiers::CTRL, Key::Num3);
        settle(&mut h);
        h.key_press(Key::F5);
        h.run_steps(2);
        settle(&mut h);
        assert!(map(&h, |m| m.plan.as_ref().unwrap().cells.iter().any(|c| c.tag == 3)), "the colour stays when it is read again");

        click(&mut h, &["Movies", "a.mkv"], PointerButton::Primary, 1);
        h.key_press(Key::Delete);
        h.run_steps(3);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(d.0.join("Movies\\a.mkv").exists() && map(&h, |m| !m.ask && !m.work.running()));

        for (text, size) in [(":green;:class:archive", Some(400_000)), ("|", None)] {
            h.state_mut().maps.lock().unwrap()[0].text = text.into();
            wait(&mut h, text, |m| m.read == text && m.kept.as_ref().map(|k| k.size() / 100_000 * 100_000) == size);
            assert!(size.is_none() || much(&h), "{text}");
        }
        lock(&h.state().maps)[0].text = ">oops".into();
        wait(&mut h, "the error", |m| m.bad.is_some());
        lock(&h.state().maps)[0].text = "nosuchfile".into();
        wait(&mut h, "nothing", |m| m.kept.as_ref().is_some_and(|k| k.files() == 0));
        h.get_by_label("Clear the filter").click();
        h.run_steps(2);
        settle(&mut h);
        h.get_by_label("List of the largest").click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::Button, "b.zip").click();
        h.run_steps(3);
        assert_eq!(map(&h, |m| m.chosen.clone()), names(&["Movies", "old", "b.zip"]));
        h.get_by_label("Drives and folders").click();
        h.run_steps(3);
        h.get_by_label_contains("Choose a folder");
        assert!(!h.state().open && !lock(&h.state().maps).is_empty());
    }

    /// Every plan of a map that grows has more blocks. They go on coming behind the lists, where nobody sees the blocks move.
    #[test]
    fn the_lists_can_be_open_while_the_map_grows() {
        let d = Dir::new("maplists");
        let mut h = open(&d.0);
        motion::set(&h.ctx, motion::Level::Full);
        let more = |h: &mut H, files: std::ops::Range<usize>| {
            files.for_each(|i| std::fs::write(d.0.join(format!("{i}.zip")), vec![7; 30_000]).unwrap());
            h.key_press(Key::F5);
            h.run_steps(2);
            settle(h);
        };
        more(&mut h, 0..2);
        h.get_by_label("List of the largest").click();
        h.run_steps(3);
        more(&mut h, 2..12);
        more(&mut h, 12..60);
        h.get_by_label("Map").click();
        h.run_steps(3);
        assert_eq!(map(&h, |m| (m.shown.len(), m.plan.as_ref().unwrap().cells.len(), m.way.is_none())), (60, 60, true));
    }
    /// In a small window the folders above go into a menu, and a long name is cut before the buttons.
    #[test]
    fn the_path_ends_before_the_buttons() {
        let d = Dir::new("mappath");
        let way = ["A folder with a rather long name", "Another one with a long name too"];
        let deep = d.0.join(way[0]).join(way[1]);
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("a.zip"), vec![7; 30_000]).unwrap();
        let mut h = open(&d.0);
        settle(&mut h);
        lock(&h.state().maps)[0].path = names(&way).unwrap();
        settle(&mut h);
        for (wide, parents) in [(1300.0, true), (826.0, false)] { // the second is the page in the smallest window
            h.set_size(vec2(wide, 700.0));
            h.run_steps(4);
            let (name, buttons) = (h.get_by_label(way[1]).rect(), h.get_by_label("Refresh").rect());
            assert!(name.width() > 60.0 && name.right() <= buttons.left(), "{wide}: {name} {buttons}");
            assert_eq!(h.query_by_label(way[0]).is_some(), parents);
        }
        h.get_by_label("...").click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::Button, way[0]).click();
        h.run_steps(3);
        assert_eq!(map(&h, |m| m.path.clone()), &way[..1]);
    }
    /// The panel squeezes the map, and a plan has the size of the map without it: the blocks still leave from where they are.
    #[test]
    fn a_new_plan_does_not_shake_a_squeezed_map() {
        let d = Dir::new("mapsqueeze");
        for (f, size) in [("a", 900_000), ("b", 600_000), ("c", 300_000)] {
            std::fs::write(d.0.join(f), vec![7; size]).unwrap();
        }
        let mut h = open(&d.0);
        settle(&mut h);
        motion::set(&h.ctx, motion::Level::Full);
        click(&mut h, &["a"], PointerButton::Primary, 1);
        h.run_steps(60);
        let right = |m: &Map| m.shown.iter().map(|r| r.right()).fold(0.0, f32::max);
        let (squeezed, whole) = map(&h, |m| (right(m), m.plan.as_ref().unwrap().size.x));
        assert!(squeezed < whole - 200.0, "{squeezed} {whole}");
        {
            let m = &mut lock(&h.state().maps)[0];
            m.scan.root.forget(&["c"]).unwrap();
            m.turn += 1;
        }
        wait(&mut h, "the way to the new plan", |m| m.way.is_some());
        let now = map(&h, |m| (m.way.is_some(), right(m)));
        assert!(now.0 && (now.1 - squeezed).abs() < 2.0, "{now:?} {squeezed}");
    }
    #[test]
    fn a_folder_without_size_says_why_and_a_freed_map_comes_back() {
        let d = Dir::new("mapzero");
        std::fs::create_dir_all(d.0.join("zero")).unwrap();
        std::fs::write(d.0.join("zero\\nothing.txt"), b"").unwrap();
        std::fs::write(d.0.join("some.zip"), vec![7; 90_000]).unwrap();
        let mut h = open(&d.0);
        settle(&mut h);
        // the panel does not stay without an item when that is gone after a new reading
        click(&mut h, &["some.zip"], PointerButton::Primary, 1);
        h.run_steps(30);
        h.get_by_label("Move to the Recycle Bin");
        std::fs::rename(d.0.join("some.zip"), d.0.join("other.zip")).unwrap();
        h.key_press(Key::F5);
        h.run_steps(2);
        wait(&mut h, "the end of the choice", |m| m.chosen.is_none() && !m.panel && m.scan.root.done());
        settle(&mut h);
        lock(&h.state().maps)[0].go(names(&["zero"]).unwrap());
        settle(&mut h);
        h.get_by_label("Nothing here takes space");
        h.get_by_label("See the list").click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::Button, "nothing.txt");
        // nobody looked at it for a while
        let root = lock(&h.state().maps).remove(0).root.clone();
        *h.state().freed.lock().unwrap() = Some(root.clone());
        wait(&mut h, "the same place", |m| m.root == root && m.scan.root.done());
        assert!(h.state().open);
    }

    /// What goes to the bin leaves the map, and its room stays as a block of its own. The move itself is not tried: it would use the
    /// real bin.
    #[test]
    fn what_is_moved_stays_as_space_of_the_bin() {
        let d = Dir::new("mapbin");
        std::fs::write(d.0.join("a.bin"), vec![7; 300_000]).unwrap();
        std::fs::write(d.0.join("b.bin"), vec![7; 200_000]).unwrap();
        let mut h = open(&d.0);
        settle(&mut h);
        {
            let m = &mut lock(&h.state().maps)[0];
            let bytes = m.scan.root.forget(&["b.bin"]).unwrap();
            let ctx = h.ctx.clone();
            m.leaving = Some(key_of(&["b.bin".into()]));
            m.work.start(&ctx, move || (vec!["b.bin".into()], Ok(bytes)));
        }
        wait(&mut h, "the bin", |m| m.binned >= 200_000 && !m.plans.job.running());
        settle(&mut h);
        assert!(map(&h, |m| m.plan.as_ref().unwrap().cells.iter().map(|c| c.what).collect::<Vec<_>>()) == [What::File, What::Bin]);
        h.get_by_label("Open the Cleaner");
        // and then the bin was emptied
        {
            let m = &mut lock(&h.state().maps)[0];
            let (ctx, all) = (h.ctx.clone(), m.binned);
            m.bin.start(&ctx, move || all);
        }
        wait(&mut h, "the empty bin", |m| m.binned == 0 && m.emptied >= 200_000 && !m.plans.job.running());
        settle(&mut h);
        assert!(map(&h, |m| m.plan.as_ref().unwrap().cells.iter().map(|c| c.what).collect::<Vec<_>>()) == [What::File]);
    }

    /// Read again while an item was still on its way to the bin: it is not counted twice, and does not stay on a map that read it
    /// just before it left.
    #[test]
    fn reading_again_while_something_moves_ends_right() {
        let d = Dir::new("maplate");
        std::fs::write(d.0.join("a.bin"), vec![7; 300_000]).unwrap();
        std::fs::write(d.0.join("b.bin"), vec![7; 200_000]).unwrap();
        let mut h = open(&d.0);
        settle(&mut h);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        {
            let m = &mut lock(&h.state().maps)[0];
            let (ctx, b) = (h.ctx.clone(), d.0.join("b.bin"));
            m.leaving = Some(key_of(&["b.bin".into()]));
            m.work.start(&ctx, move || {
                rx.recv().unwrap();
                std::fs::remove_file(b).unwrap(); // in the place of the bin
                (vec!["b.bin".into()], Ok(200_000))
            });
        }
        h.key_press(Key::F5);
        h.run_steps(2);
        wait(&mut h, "the second reading", |m| m.scan.root.done() && m.leaving.is_none());
        assert_eq!(map(&h, |m| m.scan.root.files()), 2);
        tx.send(()).unwrap();
        wait(&mut h, "the third reading", |m| !m.work.running() && m.scan.root.done() && m.scan.root.files() == 1);
        assert_eq!(map(&h, |m| m.binned), 0);
    }
    /// A report that cannot be written whole leaves the one that was there, and no half of another.
    #[test]
    fn a_report_that_fails_costs_nothing() {
        let d = Dir::new("mapsave");
        let to = d.0.join("relatório.csv");
        save(&to, |w| w.write_all(b"one")).unwrap();
        assert!(save(&to, |w| { w.write_all(b"half")?; Err(std::io::ErrorKind::StorageFull.into()) }).is_err());
        assert_eq!((std::fs::read(&to).unwrap(), std::fs::read_dir(&d.0).unwrap().count()), (b"one".to_vec(), 1));
        // open in a spreadsheet, which does not let go of it
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(&to).unwrap();
        assert!(save(&to, |w| w.write_all(b"two")).is_err());
        drop(held);
        assert_eq!((std::fs::read(&to).unwrap(), std::fs::read_dir(&d.0).unwrap().count()), (b"one".to_vec(), 1));
        assert!(save(&d.0.join("no/x.csv"), |w| w.write_all(b"x")).is_err());
    }

    /// Time of the page in each frame, while a real place is read with everything moving, and at rest after it. `DARKHUB_DISK`: which.
    #[test]
    #[ignore = "reads a whole folder, and only measures"]
    fn how_long_a_frame_takes() {
        let say = |what: &str| SPENT.with_borrow_mut(|l| {
            l.sort_by(f32::total_cmp);
            let at = |q: f32| l[((l.len() - 1) as f32 * q) as usize];
            eprintln!("{what}: {} frames, half of them under {:.1} ms, 95 % under {:.1}, the worst {:.1}", l.len(), at(0.5), at(0.95), at(1.0));
            l.clear();
        });
        let mut h = open(Path::new(&std::env::var("DARKHUB_DISK").unwrap_or(r"D:\Workspace".into())));
        motion::set(&h.ctx, motion::Level::Full);
        while !lock(&h.state().maps).first().is_some_and(|m| m.scan.root.done()) {
            h.step();
            std::thread::sleep(Duration::from_millis(12));
        }
        say("while it is read");
        settle(&mut h);
        h.run_steps(60);
        SPENT.with_borrow_mut(Vec::clear);
        h.run_steps(60);
        say("at rest");
        let (files, blocks) = map(&h, |m| (m.scan.root.files(), m.plan.as_ref().unwrap().cells.len()));
        eprintln!("{files} files, {blocks} blocks");
    }

    #[test]
    fn a_place_that_is_not_there_says_so() {
        let d = Dir::new("mapnone");
        let mut h = open(&d.0.join("no"));
        wait(&mut h, "the reason", |m| m.scan.fail.get().is_some());
        h.get_by_label("Try again");
        h.get_by_label("This folder is no longer here");
        assert!(h.state().saved.as_ref().unwrap().folders.is_empty(), "it is not offered again");
        let mut h = open(&d.0);
        wait(&mut h, "nothing", |m| m.scan.root.done());
        h.get_by_label("Empty folder.");
    }
}
