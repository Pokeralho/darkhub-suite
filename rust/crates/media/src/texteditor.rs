//! Text editor with tabs that keeps each file's encoding and line endings, and runs small programs.
use crate::coderun::{self, End, LANGUAGES};
use crate::examples;
use crate::textfile::{self, ENCODINGS, EOLS, Encoding, Eol, Text};
use crate::tool::{Live, name};
use crate::{colours, desk};
use dh_core::i18n::{I18n, Lang};
use dh_core::proc::Busy;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, motion, settings};
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Align, Color32, Id, Key, Layout, Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

// shortcut: the whole text is laid out at once, when bigger files matter it needs a layout by line
const MAX: u64 = 5 << 20;
const TEXT: &[&str] = &["txt", "md", "json", "log", "csv", "xml", "yaml", "yml", "ini", "cfg", "html", "css", "ts", "tsx", "toml", "srt", "reg"];
/// Height of a line of code.
const LINE: f32 = 20.0;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Doc {
    path: Option<PathBuf>,
    text: String,
    saved: String,
    encoding: Encoding,
    eol: Eol,
    /// What the file on the disk has.
    disk: (Encoding, Eol),
    lang: Option<String>,
    modified: Option<SystemTime>,
    /// What another program did to the file, when the person was already told and it is not in the text.
    #[serde(skip)]
    told: Option<Option<SystemTime>>,
    #[serde(skip)]
    id: u64,
    /// What `look` found: a large text is not gone over in every frame.
    #[serde(skip)]
    dirty: bool,
    #[serde(skip)]
    lines: usize,
    #[serde(skip)]
    chars: usize,
    /// It has a line too long to be drawn whole.
    #[serde(skip)]
    folds: bool,
}
impl Doc {
    fn look(&mut self) {
        self.dirty = self.gone() || self.text != self.saved || (self.path.is_some() && (self.encoding, self.eol) != self.disk);
        (self.lines, self.chars) = (self.text.matches('\n').count() + 1, self.text.chars().count());
        self.folds = self.text.split('\n').any(|l| l.len() > 10_000);
    }
    /// The file is not there any more: this is the only copy of the text.
    fn gone(&self) -> bool {
        self.told == Some(None)
    }
    fn title(&self, t: &I18n) -> String {
        self.path.as_deref().map_or_else(|| t.t("text.untitled").to_string(), name)
    }
    fn lang(&self) -> Option<usize> {
        LANGUAGES.iter().position(|l| Some(l.id) == self.lang.as_deref())
    }
}

#[derive(Default)]
struct Find {
    open: bool,
    focus: bool,
    what: String,
    with: String,
    case: bool,
    regex: bool,
    /// For which tab, change and words `hits` was looked for.
    key: (u64, u64, String, bool, bool),
    hits: Vec<Range<usize>>,
    /// Which of `hits` the search is at.
    here: Option<usize>,
    bad: bool,
}
fn pattern(what: &str, case: bool, regex: bool) -> Option<regex::Regex> {
    let p = if regex { what.to_string() } else { regex::escape(what) };
    regex::RegexBuilder::new(&p).case_insensitive(!case).multi_line(true).size_limit(1 << 20).build().ok()
}
fn replace(r: &regex::Regex, text: &str, with: &str, regex: bool) -> String {
    if regex { r.replace_all(text, with) } else { r.replace_all(text, regex::NoExpand(with)) }.into_owned()
}

enum Ask {
    Close(usize),
    /// The program, and the tab (`Doc::id`) it was asked for.
    Example(usize, u64),
    /// The file changed on the disk after it was opened: the tab, by its `Doc::id`, and where it goes.
    Overwrite(u64, PathBuf),
}

/// The files of the tabs as they were last seen, and the thread that waits for another program to change one.
#[derive(Default)]
struct Look {
    list: Vec<Seen>,
    stop: Arc<AtomicBool>,
    job: Job<Vec<Seen>>,
}
type Seen = (PathBuf, Option<SystemTime>);
impl Look {
    /// Answers with what is different, and only then: waiting costs no frame.
    fn wait(&mut self, ctx: &egui::Context, list: Vec<Seen>) {
        self.stop.store(true, Relaxed);
        (self.stop, self.list) = (Arc::default(), list.clone());
        let stop = self.stop.clone();
        self.job.start(ctx, move || loop {
            let other = |l: &[Seen]| l.iter().map(|(f, _)| (f.clone(), modified(f))).zip(l).filter(|(now, was)| now.1 != was.1).map(|x| x.0).collect::<Vec<_>>();
            let mut new = other(&list);
            // many programs take the old file away and then put the new one in its place
            if new.iter().any(|x| x.1.is_none()) {
                std::thread::sleep(Duration::from_millis(400));
                new = other(&list);
            }
            if !new.is_empty() || stop.load(Relaxed) {
                return new;
            }
            for _ in 0..10 {
                if !stop.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
    }
}
impl Drop for Look {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// A file that was read.
struct Opened {
    path: PathBuf,
    modified: Option<SystemTime>,
    got: Result<Option<Text>, String>,
}
/// A tab that was written, or not.
struct Saved {
    id: u64,
    path: PathBuf,
    /// What is in the file now: the person may have gone on writing.
    text: String,
    form: (Encoding, Eol),
    end: Wrote,
}
enum Wrote {
    Done(Option<SystemTime>),
    /// Another program wrote in it since it was opened.
    Changed,
    /// The encoding has no place for some character.
    Lost,
    Failed(String),
}

pub struct Page {
    docs: Vec<Doc>,
    now: usize,
    next: u64,
    /// The tab that was brought into sight.
    shown: u64,
    find: Find,
    ask: Option<Ask>,
    said: Option<(Color32, String)>,
    /// A few words in the line at the bottom, and since when.
    note: Option<(String, f64)>,
    go_to: Option<Range<usize>>,
    cursor: usize,
    /// The colours of the code on the screen: for which text and language.
    paint: (String, String, Vec<(Range<usize>, Color32)>),
    stdin: String,
    limit: u64,
    /// The input of the program is on the screen.
    feeding: bool,
    exes: Option<[Option<PathBuf>; 10]>,
    looking: Job<[Option<PathBuf>; 10]>,
    running: Job<(End, Duration)>,
    ran: Option<(usize, End, Duration)>,
    live: Live,
    /// The tab (`Doc::id`) whose program ran last: its output is only shown there.
    of: u64,
    cancel: Arc<AtomicBool>,
    choose: ui::Ask<Vec<PathBuf>>,
    /// To open as soon as what is being opened has arrived.
    to_open: Vec<PathBuf>,
    look: Look,
    /// The tab whose text goes away for the one of the file.
    reread: Option<u64>,
    opening: Job<Vec<Opened>>,
    /// Where to save the tab with this id.
    place: (u64, ui::Ask<PathBuf>),
    saving: Job<Saved>,
    /// Asked for while another save was running: tab, file, and whether it may replace what changed there.
    again: Vec<(u64, PathBuf, bool)>,
    /// Counts the changes, in any tab; `kept` is the one that is on the disk.
    edits: u64,
    kept: u64,
    changed: Option<(u64, f64)>,
    keeping: Job<(u64, bool, Result<(), String>)>,
    /// Unsaved text could not be written: why, and closing asks first.
    unkept: Option<(String, Busy)>,
    /// The unsaved text of the last time.
    first: Job<Vec<Doc>>,
    loaded: bool,
    /// Nothing of the person is read or written: for tests.
    apart: bool,
}
impl Default for Page {
    fn default() -> Self {
        Self { docs: vec![Doc { lines: 1, ..Default::default() }], now: 0, next: 1, shown: 0, find: Find::default(), ask: None, said: None, note: None, go_to: None, cursor: 0, paint: Default::default(), stdin: String::new(), limit: 10, feeding: false, exes: None, looking: Job::default(), running: Job::default(), ran: None, live: Live::default(), of: u64::MAX, cancel: Arc::default(), choose: Default::default(), to_open: vec![], look: Look::default(), reread: None, opening: Job::default(), place: Default::default(), saving: Job::default(), again: vec![], edits: 0, kept: 0, changed: None, keeping: Job::default(), unkept: None, first: Job::default(), loaded: false, apart: false }
    }
}

fn char_at(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}
fn byte_at(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}
/// Save, and save as. The second goes first: egui also sees Ctrl+S in Ctrl+Shift+S.
fn save_keys(i: &mut egui::InputState) -> (bool, bool) {
    let new = i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::S);
    (i.consume_key(egui::Modifiers::CTRL, Key::S), new)
}
/// For what changes the text without typing: the box only takes note of the text while it has the keyboard, and Ctrl+Z
/// would find nothing before the change.
fn undo_point(ctx: &egui::Context, d: &Doc) {
    let id = field(d.id);
    let mut s = TextEditState::load(ctx, id).unwrap_or_default();
    let mut u = s.undoer();
    u.add_undo(&(s.cursor.char_range().unwrap_or_default(), d.text.clone()));
    s.set_undoer(u);
    s.store(ctx, id);
}
/// The box where the text of a tab is written.
fn field(doc: u64) -> Id {
    Id::unique(("texteditor", doc))
}
fn modified(f: &Path) -> Option<SystemTime> {
    std::fs::metadata(f).and_then(|m| m.modified()).ok()
}
/// The drawing of a language, by its place in `LANGUAGES`.
const ICONS: [&str; 10] = ["Brackets", "Code", "Terminal", "Chip", "Chip", "FileCode", "Coffee", "Rocket", "Settings", "AppWindow"];
const IDEAS: [(&str, &str); 3] = [("Send", "textx.ex.hello"), ("Keyboard", "textx.ex.input"), ("RefreshCw", "textx.ex.loop")];

impl Page {
    /// Something of a tab changed.
    fn touch(&mut self, i: usize) {
        self.docs[i].look();
        self.edits += 1;
    }
    fn add(&mut self, mut d: Doc) {
        d.id = self.next;
        self.next += 1;
        d.look();
        // the first empty tab gives its place
        if self.docs.len() == 1 && self.docs[0].path.is_none() && self.docs[0].text.is_empty() {
            self.docs[0] = d;
        } else {
            self.docs.push(d);
        }
        self.now = self.docs.len() - 1;
    }
    /// The tabs of a file: one, or two after a "save as" over what another tab has. Windows does not mind capitals.
    fn tabs_of(&self, f: &Path) -> Vec<usize> {
        let low = |f: &Path| f.to_string_lossy().to_lowercase();
        let f = low(f);
        (0..self.docs.len()).filter(|i| self.docs[*i].path.as_deref().is_some_and(|p| low(p) == f)).collect()
    }
    /// Another program changed, removed or brought back files that are open here.
    fn changed_outside(&mut self, l: Vec<Seen>, t: &I18n) {
        for (f, when) in l {
            for i in self.tabs_of(&f) {
                let d = &mut self.docs[i];
                d.told = (when != d.modified).then_some(when);
                self.touch(i);
                if when.is_none() {
                    self.said = Some((P.warn, t.tx("{f} não está mais no disco. O texto continua aqui: salve para gravar de novo.", "{f} is not on the disk any more. The text is still here: save to write it again.").replace("{f}", &name(&f))));
                } else if self.docs[i].told.is_some() && !self.docs[i].dirty {
                    self.to_open.push(f.clone()); // nothing written here is lost
                }
            }
        }
    }
    fn reread_now(&mut self) {
        self.reread = Some(self.docs[self.now].id);
        self.to_open.extend(self.docs[self.now].path.clone());
    }
    fn open(&mut self, files: Vec<PathBuf>) {
        self.said = None;
        for f in files {
            match self.tabs_of(&f).first().copied() {
                Some(i) => self.now = i,
                None => self.to_open.push(f),
            }
        }
    }
    fn opened(&mut self, ctx: &egui::Context, o: Opened, t: &I18n) {
        let f = &o.path;
        let tabs = self.tabs_of(f);
        if let Some(first) = tabs.first() {
            let new = |d: &Doc| d.told.is_some_and(|w| w.is_some());
            if !tabs.iter().any(|i| new(&self.docs[*i])) {
                self.now = *first; // it was asked for twice
                return;
            }
            for i in tabs {
                let d = &mut self.docs[i];
                if !new(d) || d.dirty && self.reread != Some(d.id) {
                    continue;
                }
                let Ok(Some(x)) = &o.got else {
                    self.said = Some((P.warn, t.tx("{f} mudou no disco e não pôde ser lido de novo. O texto daqui é o de antes.", "{f} changed on the disk and could not be read again. The text here is the one from before.").replace("{f}", &name(f))));
                    continue;
                };
                undo_point(ctx, d);
                (d.text, d.saved, d.encoding, d.eol, d.disk) = (x.text.clone(), x.text.clone(), x.encoding, x.eol, (x.encoding, x.eol));
                (d.modified, d.told) = (o.modified, None);
                self.touch(i);
                self.note = Some((t.tx("{f} mudou no disco e foi lido de novo", "{f} changed on the disk and was read again").replace("{f}", &name(f)), ctx.input(|i| i.time)));
            }
            self.reread = None;
            return;
        }
        self.said = match o.got {
            Ok(Some(x)) => {
                let said = x.mixed.then(|| {
                    let eol = EOLS.iter().find(|e| e.0 == x.eol).map_or("", |e| e.1);
                    (P.warn, t.tx("Este arquivo mistura finais de linha. Ao salvar, todos ficam {eol}.", "This file mixes line endings. Saving makes them all {eol}.").replace("{eol}", eol))
                });
                self.add(Doc { path: Some(f.clone()), saved: x.text.clone(), text: x.text, encoding: x.encoding, eol: x.eol, disk: (x.encoding, x.eol), lang: coderun::for_file(f).map(|i| LANGUAGES[i].id.into()), modified: o.modified, ..Default::default() });
                said
            }
            Ok(None) => Some((P.bad, format!("{}: {}", name(f), t.t("textx.notText")))),
            Err(e) if e == "folder" => Some((P.bad, format!("{}: {}", name(f), t.tx("é uma pasta. Solte os arquivos que estão dentro dela.", "it is a folder. Drop the files that are in it.")))),
            Err(e) => Some((P.bad, format!("{}: {e}", name(f)))),
        };
    }
    fn save(&mut self, ctx: &egui::Context, t: &I18n, as_new: bool) {
        let d = &self.docs[self.now];
        match d.path.clone() {
            Some(p) if !as_new => self.write(ctx, d.id, p, false),
            path if !self.place.1.running() => {
                let (title, kind, exts) = (t.t("text.saveAsTitle").to_string(), d.lang().map_or(t.t("textx.plain"), |i| LANGUAGES[i].label).to_string(), d.lang().map_or(TEXT, |i| LANGUAGES[i].exts));
                self.place.0 = d.id;
                self.place.1.open(ctx, move |mut w| {
                    if let Some(f) = &path {
                        w = w.set_file_name(name(f));
                        if let Some(d) = f.parent() {
                            w = w.set_directory(d);
                        }
                    }
                    w.set_title(title).add_filter(kind, exts).add_filter("*", &["*"]).save_file()
                });
            }
            _ => {}
        }
    }
    fn write(&mut self, ctx: &egui::Context, id: u64, path: PathBuf, force: bool) {
        if self.saving.running() {
            self.again.retain(|a| a.0 != id);
            return self.again.push((id, path, force));
        }
        let Some(d) = self.docs.iter().find(|d| d.id == id) else { return };
        let (text, form, known) = (d.text.clone(), (d.encoding, d.eol), d.modified.filter(|_| !force && d.path.as_ref() == Some(&path)));
        self.saving.start(ctx, move || {
            let end = if known.is_some() && modified(&path).is_some_and(|m| Some(m) != known) {
                Wrote::Changed
            } else if let Some(b) = textfile::encode(&text, form.0, form.1) {
                match write(&path, &b) {
                    Ok(()) => Wrote::Done(modified(&path)),
                    Err(e) => Wrote::Failed(e),
                }
            } else {
                Wrote::Lost
            };
            Saved { id, path, text, form, end }
        });
    }
    fn saved(&mut self, s: Saved, now: f64, t: &I18n) {
        let i = self.docs.iter().position(|d| d.id == s.id);
        if !matches!(s.end, Wrote::Done(_)) {
            self.again.retain(|a| a.0 != s.id); // what went wrong is on the screen
        }
        self.said = match s.end {
            Wrote::Done(when) => {
                if let Some(i) = i {
                    let d = &mut self.docs[i];
                    (d.saved, d.disk, d.modified, d.told) = (s.text, s.form, when, None);
                    if d.lang.is_none() {
                        d.lang = coderun::for_file(&s.path).map(|i| LANGUAGES[i].id.into());
                    }
                    d.path = Some(s.path);
                    self.touch(i);
                }
                self.note = Some((t.tx("Salvo", "Saved").into(), now));
                None
            }
            Wrote::Changed => {
                self.ask = i.map(|_| Ask::Overwrite(s.id, s.path));
                None
            }
            Wrote::Lost => Some((P.bad, t.tx("O texto tem caracteres que não existem em Windows-1252. Troque a codificação para UTF-8 no rodapé e salve de novo.", "The text has characters that Windows-1252 lacks. Change the encoding to UTF-8 below and save again.").into())),
            Wrote::Failed(e) if denied(&e) => Some((P.bad, format!("{}: {}", name(&s.path), t.tx("o Windows não deixou gravar. O arquivo é só leitura, está em uso ou a pasta é protegida. Use Salvar como e escolha outro lugar.", "Windows did not allow writing. The file is read-only, in use, or the folder is protected. Use Save as and choose another place.")))),
            Wrote::Failed(e) => Some((P.bad, format!("{}: {e}", name(&s.path)))),
        };
    }
    fn close_tab(&mut self, i: usize) {
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.add(Doc::default());
        }
        self.now = if self.now > i { self.now - 1 } else { self.now }.min(self.docs.len() - 1);
        self.said = None;
        self.edits += 1;
    }
    fn run(&mut self, ctx: &egui::Context) {
        let d = &self.docs[self.now];
        let Some(i) = d.lang() else { return };
        let Some(exe) = self.exes.as_ref().and_then(|e| e[i].clone()) else { return };
        if self.running.running() || d.text.trim().is_empty() {
            return;
        }
        (self.ran, self.live, self.cancel, self.of) = (None, Live::default(), Arc::default(), d.id);
        let (code, input, limit, cancel, live) = (d.text.clone(), self.stdin.clone(), Duration::from_secs(coderun::allowed(i, self.limit)), self.cancel.clone(), self.live.clone());
        self.running.start(ctx, move || coderun::run(i, &exe, &code, input, limit, &cancel, &live));
    }
    fn example(&mut self, n: usize, english: bool) {
        let d = &mut self.docs[self.now];
        let Some(i) = d.lang() else { return };
        d.text = examples::text(i, n, english);
        if n == 1 {
            self.feeding = true;
            if self.stdin.is_empty() {
                self.stdin = if LANGUAGES[i].id == "c" { "2 3".into() } else { "Maria".into() };
            }
        }
        if self.of == d.id {
            self.ran = None;
        }
        self.touch(self.now);
    }
    /// Only what is on the disk counts as kept.
    fn stored(&mut self, edit: u64, any: bool, r: Result<(), String>) {
        match r {
            Ok(()) => (self.kept, self.unkept) = (edit, None),
            Err(e) if any => {
                let busy = self.unkept.take().map_or_else(|| Busy::new("o texto não salvo do Editor de Texto, que não pôde ser guardado", "the unsaved text of the Text Editor, which could not be kept"), |x| x.1);
                self.unkept = Some((e, busy));
            }
            Err(_) => self.unkept = None,
        }
    }
    fn unsaved(&self) -> Vec<&Doc> {
        self.docs.iter().filter(|d| d.dirty).collect()
    }
    fn keep_now(&mut self) {
        // before the first text was read there is nothing here that is not on the disk
        if !self.loaded || self.apart {
            return;
        }
        while self.keeping.running() {
            let _ = self.keeping.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.edits != self.kept {
            let list = self.unsaved();
            let (any, r) = (!list.is_empty(), settings::save("texteditor", &list).map_err(|e| e.to_string()));
            self.stored(self.edits, any, r);
        }
    }
    /// Unsaved text survives the app closing: it is written two seconds after the last change, or at once when the
    /// window closes, because in the tray no more frames are drawn.
    fn keep(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.keeping.poll() {
            let (edit, any, r) = r.unwrap_or((0, true, Err("--".into())));
            self.stored(edit, any, r);
        }
        if self.edits == self.kept || self.apart || !self.loaded {
            (self.changed, self.unkept) = (None, None);
            return;
        }
        let (time, closing) = ctx.input(|i| (i.time, i.viewport().close_requested()));
        if closing {
            let asked = self.unkept.is_some();
            self.keep_now();
            // the app asks when it knows of the failure; this is the first time, so it does not close yet
            if self.unkept.is_some() && !asked {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            return;
        }
        if self.keeping.running() {
            return;
        }
        let since = match self.changed {
            Some((k, at)) if k == self.edits => at,
            _ => {
                self.changed = Some((self.edits, time));
                time
            }
        };
        // after a failure, less often
        if time - since > if self.unkept.is_some() { 10.0 } else { 2.0 } {
            let (edit, list): (u64, Vec<Doc>) = (self.edits, self.unsaved().into_iter().cloned().collect());
            self.changed = None;
            self.keeping.start(ctx, move || (edit, !list.is_empty(), settings::save("texteditor", &list).map_err(|e| e.to_string())));
        } else {
            ctx.request_repaint_after(Duration::from_millis(2100));
        }
    }
    /// Everything that other threads found or finished.
    fn arrive(&mut self, ctx: &egui::Context, t: &I18n) {
        if !self.loaded && !self.first.running() {
            if self.apart {
                self.loaded = true;
            } else {
                self.first.start(ctx, || settings::load::<Vec<Doc>>("texteditor"));
            }
            self.looking.start(ctx, coderun::runtimes);
        }
        if let Some(r) = self.first.poll() {
            r.unwrap_or_default().into_iter().for_each(|d| self.add(d));
            self.loaded = true;
        }
        if let Some(Ok(r)) = self.looking.poll() {
            self.exes = Some(r);
        }
        if let Some(r) = self.running.poll() {
            let (e, d) = r.unwrap_or((End::Error("?".into()), Duration::ZERO));
            self.ran = self.docs.iter().find(|x| x.id == self.of).and_then(Doc::lang).map(|i| (i, e, d));
        }
        if self.running.running() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let new: Vec<PathBuf> = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)).iter().map(|f| f.path().to_path_buf()).chain(self.choose.poll().unwrap_or_default()).collect();
        if !new.is_empty() {
            self.open(new);
        }
        match self.opening.poll() {
            Some(Ok(l)) => l.into_iter().for_each(|o| self.opened(ctx, o, t)),
            Some(Err(())) => self.said = Some((P.bad, t.tx("A leitura do arquivo parou por um erro interno.", "Reading the file stopped on an internal error.").into())),
            None => {}
        }
        if self.loaded && !self.to_open.is_empty() && !self.opening.running() {
            let list = std::mem::take(&mut self.to_open);
            self.opening.start(ctx, move || list.into_iter().map(|path| Opened { modified: modified(&path), got: if path.is_dir() { Err("folder".into()) } else { textfile::read(&path, MAX) }, path }).collect());
        }
        // while another file is being written the answer waits: `write` would drop it
        if !self.saving.running() && let Some(p) = self.place.1.poll() {
            self.write(ctx, self.place.0, p, true); // Windows has already asked about a file that is there
        }
        match self.saving.poll() {
            Some(Ok(s)) => self.saved(s, ctx.input(|i| i.time), t),
            Some(Err(())) => self.said = Some((P.bad, t.tx("O arquivo não foi salvo por um erro interno.", "The file was not saved: internal error.").into())),
            None => {}
        }
        if !self.saving.running() && !self.opening.running() {
            if let Some(Ok(l)) = self.look.job.poll() {
                self.changed_outside(l, t);
                self.look.list.clear();
            }
            let list: Vec<Seen> = self.docs.iter().filter_map(|d| Some((d.path.clone()?, d.told.unwrap_or(d.modified)))).collect();
            if self.loaded && list != self.look.list {
                self.look.wait(ctx, list);
            }
        }
        while !self.saving.running() && let Some((id, p, force)) = self.again.pop() {
            if self.docs.iter().any(|d| d.id == id && (d.dirty || d.path.as_ref() != Some(&p))) {
                self.write(ctx, id, p, force);
            }
        }
    }
    /// What is searched for, in the text as it is now. The text and the tab may have changed since the last frame.
    fn look_for(&mut self) {
        let d = &self.docs[self.now];
        if !self.find.open || self.find.what.is_empty() {
            self.find.hits.clear();
            (self.find.key, self.find.bad) = (Default::default(), false);
        } else if (self.find.key.0, self.find.key.1, self.find.key.2.as_str(), self.find.key.3, self.find.key.4) != (d.id + 1, self.edits, &self.find.what, self.find.case, self.find.regex) {
            let r = pattern(&self.find.what, self.find.case, self.find.regex);
            self.find.bad = r.is_none();
            self.find.hits = r.map(|r| r.find_iter(&d.text).map(|m| m.range()).filter(|r| !r.is_empty()).collect()).unwrap_or_default();
            self.find.key = (d.id + 1, self.edits, self.find.what.clone(), self.find.case, self.find.regex);
        }
    }
    fn step(&mut self, back: bool) {
        self.look_for();
        let d = &self.docs[self.now];
        let at = byte_at(&d.text, self.cursor);
        let h = &self.find.hits;
        let hit = if back { h.iter().rev().find(|r| r.end < at).or(h.last()) } else { h.iter().find(|r| r.start >= at).or(h.first()) };
        self.go_to = hit.map(|r| char_at(&d.text, r.start)..char_at(&d.text, r.end));
    }

    /// The tabs in the first line of the panel.
    fn tabs(&mut self, ui: &mut Ui, t: &I18n) {
        let mut find = false;
        ui::at_right(ui, |ui| find = ui::icon_button(ui, "Search", t.tx("Localizar (Ctrl+F)", "Find (Ctrl+F)")).clicked());
        if find {
            (self.find.open, self.find.focus) = (!self.find.open, !self.find.open);
        }
        let (mut close, mut new) = (None, false);
        ScrollArea::horizontal().id_salt("tabs").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for i in 0..self.docs.len() {
                let d = &self.docs[i];
                let (r, x) = tab(ui, &d.title(t), d.path.as_deref(), i == self.now, d.dirty, t);
                if i == self.now && self.shown != d.id {
                    self.shown = d.id;
                    r.scroll_to_me(None);
                }
                if r.clicked() && i != self.now {
                    (self.now, self.said) = (i, None);
                }
                if x || r.middle_clicked() {
                    close = Some(i);
                }
            }
            new = ui::icon_button(ui, "Plus", t.tx("Nova aba (Ctrl+N)", "New tab (Ctrl+N)")).clicked();
            if self.opening.running() {
                ui::spinner(ui);
            }
        }));
        if let Some(i) = close {
            self.ask = Some(Ask::Close(i));
        }
        if new {
            self.add(Doc::default());
        }
    }

    fn find_bar(&mut self, ui: &mut Ui, t: &I18n) {
        let (mut one, mut all, mut step) = (false, false, None);
        let n = self.find.hits.len();
        ui.add_space(8.0);
        let wide = (ui.available_width() - 250.0).clamp(90.0, 330.0);
        ui.horizontal(|ui| {
            let r = ui::search(ui, &mut self.find.what, t.tx("Localizar", "Find"), wide - 42.0);
            if std::mem::take(&mut self.find.focus) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                step = Some(ui.input(|i| i.modifiers.shift));
                r.request_focus();
            }
            for (icon, back, hint) in [("ChevronUp", true, t.tx("Anterior (Shift+F3)", "Previous (Shift+F3)")), ("ChevronDown", false, t.tx("Próximo (F3)", "Next (F3)"))] {
                if ui.add_enabled_ui(n > 0, |ui| ui::icon_button(ui, icon, hint)).inner.clicked() {
                    step = Some(back);
                }
            }
            if !self.find.what.is_empty() {
                let (c, s) = if self.find.bad { (P.bad, t.tx("Expressão inválida", "Invalid expression").to_string()) } else if let Some(i) = self.find.here.filter(|i| *i < n) { (P.muted, t.tx("{i} de {n}", "{i} of {n}").replace("{i}", &(i + 1).to_string()).replace("{n}", &n.to_string())) } else { (P.muted, t.tx("{n} encontrados", "{n} found").replace("{n}", &n.to_string())) };
                ui.label(RichText::new(s).size(12.0).color(c));
            }
            ui::at_right(ui, |ui| if ui::icon_button(ui, "X", t.tx("Fechar a busca (Esc)", "Close the search (Esc)")).clicked() {
                self.find.open = false;
            });
        });
        ui.horizontal(|ui| {
            let name = t.tx("Substituir por", "Replace with");
            let r = ui.add(egui::TextEdit::singleline(&mut self.find.with).hint_text(name).desired_width(wide - 20.0).margin(egui::Margin { left: 12, right: 8, top: 7, bottom: 7 }));
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
            one = ui::small(ui, t.tx("Trocar", "Replace")).clicked() && n > 0;
            all = ui::small(ui, t.tx("Todos", "All")).clicked() && n > 0;
            ui::pick(ui, self.find.case, "Aa").on_hover_text(t.tx("Diferenciar maiúsculas", "Match case")).clicked().then(|| self.find.case = !self.find.case);
            ui::pick(ui, self.find.regex, ".*").on_hover_text(t.tx("Expressão regular", "Regular expression")).clicked().then(|| self.find.regex = !self.find.regex);
        });
        ui.add_space(4.0);
        if let Some(b) = step {
            self.step(b);
        }
        if let (true, Some(r)) = (one || all, pattern(&self.find.what, self.find.case, self.find.regex)) {
            self.look_for();
            let n = self.find.hits.len();
            let d = &mut self.docs[self.now];
            undo_point(ui.ctx(), d);
            if all {
                d.text = replace(&r, &d.text, &self.find.with, self.find.regex);
                self.note = Some((t.tx("{n} trocados. Ctrl+Z desfaz", "{n} replaced. Ctrl+Z undoes it").replace("{n}", &n.to_string()), ui.input(|i| i.time)));
            } else {
                // the selected occurrence, else the next one
                let at = byte_at(&d.text, self.cursor);
                let hit = self.find.hits.iter().find(|r| r.end >= at).or(self.find.hits.first()).cloned();
                if let Some(h) = hit {
                    let new = r.captures_at(&d.text, h.start).map_or_else(|| self.find.with.clone(), |c| {
                        let mut s = String::new();
                        if self.find.regex { c.expand(&self.find.with, &mut s) } else { s += &self.find.with }
                        s
                    });
                    let at = char_at(&d.text, h.start);
                    d.text.replace_range(h, &new);
                    self.go_to = Some(at..at + new.chars().count());
                }
            }
            self.touch(self.now);
        }
    }

    fn editor(&mut self, ui: &mut Ui, t: &I18n) {
        self.look_for();
        let d = &mut self.docs[self.now];
        let hits = &self.find.hits;
        // the one the search is at
        let here = (!hits.is_empty()).then(|| byte_at(&d.text, self.cursor)).and_then(|b| hits.iter().position(|h| h.end == b));
        self.find.here = here;
        let here = here.map(|i| hits[i].start);
        let id = field(d.id);
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                for e in &mut i.events {
                    if matches!(e, egui::Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if modifiers.is_none()) {
                        // a Makefile, or a Python file with tabs, breaks with both kinds
                        *e = egui::Event::Text(if d.text.starts_with('\t') || d.text.contains("\n\t") { "\t" } else { "  " }.into());
                    }
                }
            });
        }
        let font = theme::mono(13.5);
        let tint = ui::here(ui.ctx()).tint;
        let (lang, paint) = (d.lang.clone().unwrap_or_default(), &mut self.paint);
        let side = 8.5 * d.lines.to_string().len().max(2) as f32 + 4.0;
        // a file with everything in one line is folded, and only for the eyes: every letter of a line on the screen is drawn, also
        // the ones far to the side
        let wrap = if d.folds { (ui.available_width() - side - 48.0).max(80.0) } else { f32::INFINITY };
        let mut layout = |ui: &Ui, s: &dyn egui::TextBuffer, _: f32| {
            let s = s.as_str();
            if paint.0 != s || paint.1 != lang {
                *paint = (s.into(), lang.clone(), colours::of(s, &lang, tint));
            }
            let mut j = LayoutJob::default();
            (j.wrap.max_width, j.wrap.break_anywhere) = (wrap, wrap.is_finite());
            let mut add = |r: Range<usize>, color, back| if !r.is_empty() {
                j.append(&s[r], 0.0, TextFormat { font_id: font.clone(), color, background: back, line_height: Some(LINE), ..Default::default() });
            };
            // the text may have changed since the search
            let mut found = hits.iter().take(3000).filter(|h| s.is_char_boundary(h.start) && s.is_char_boundary(h.end)).peekable();
            let mut put = |r: Range<usize>, color: Color32| {
                let mut at = r.start;
                while let Some(h) = found.peek().filter(|h| h.start < r.end) {
                    let (a, b) = (h.start.max(at), h.end.min(r.end));
                    add(at..a, color, Color32::TRANSPARENT);
                    add(a..b, P.strong, P.corona.gamma_multiply(if here == Some(h.start) { 0.7 } else { 0.28 }));
                    at = b;
                    if h.end > r.end {
                        break;
                    }
                    found.next();
                }
                add(at..r.end, color, Color32::TRANSPARENT);
            };
            let mut at = 0;
            for (r, c) in &paint.2 {
                put(at..r.start, P.text);
                put(r.clone(), *c);
                at = r.end;
            }
            put(at..s.len(), P.text);
            if s.is_empty() {
                add(0..0, P.text, Color32::TRANSPARENT);
            }
            ui.painter().layout_job(j)
        };
        let tall = ui.available_height();
        let mut changed = false;
        ScrollArea::both().id_salt(("scroll", d.id)).max_height(tall).min_scrolled_height(tall).auto_shrink(false).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (gutter, _) = ui.allocate_exact_size(vec2(side, 1.0), Sense::hover());
                let light = ui.painter().add(egui::Shape::Noop);
                let hint = RichText::new(t.tx("Escreva ou cole aqui", "Write or paste here")).font(font.clone()).color(P.muted);
                let frame = egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 12, top: 10, bottom: 12 });
                let o = egui::TextEdit::multiline(&mut d.text).id(id).font(font.clone()).hint_text(hint).lock_focus(true).frame(frame).desired_width(f32::INFINITY).min_size(vec2(ui.available_width(), tall)).layouter(&mut layout).show(ui);
                o.response.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, t.t("text.title")));
                changed = o.response.changed();
                if let Some(c) = o.cursor_range {
                    self.cursor = c.primary.index.max(c.secondary.index).into();
                }
                // only the numbers on screen, and a light on the line that is being written
                let clip = ui.clip_rect();
                let mine = o.response.has_focus().then(|| (o.galley.pos_from_cursor(CCursor::new(self.cursor)).top() / LINE).round() as usize);
                let first = ((clip.top() - o.galley_pos.y) / LINE).floor().max(0.0) as usize;
                let last = (((clip.bottom() - o.galley_pos.y) / LINE).ceil().max(0.0) as usize).min(o.galley.rows.len().max(1));
                let rows = &o.galley.rows;
                let begins = |n: usize| !d.folds || n == 0 || rows.get(n - 1).is_none_or(|r| r.ends_with_newline);
                let mut number = if d.folds { (0..first).filter(|n| begins(*n)).count() } else { first };
                for n in first..last {
                    let begins = begins(n);
                    number += usize::from(begins);
                    let y = o.galley_pos.y + LINE * n as f32;
                    let on = mine == Some(n);
                    if on {
                        ui.painter().set(light, egui::Shape::rect_filled(Rect::from_min_max(pos2(gutter.left() - 14.0, y), pos2(clip.right(), y + LINE)), 0.0, P.raised.gamma_multiply(0.45)));
                    }
                    if begins {
                        ui.painter().text(pos2(gutter.right(), y + LINE / 2.0), egui::Align2::RIGHT_CENTER, number, theme::mono(11.5), if on { P.text } else { P.faint });
                    }
                }
                if let Some(r) = self.go_to.take() {
                    let mut s = o.state;
                    self.cursor = r.end;
                    s.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end))));
                    s.store(ui.ctx(), id);
                    let at = o.galley.pos_from_cursor(CCursor::new(r.start)).translate(o.galley_pos.to_vec2());
                    ui.scroll_to_rect(at.expand(40.0), None);
                    ui.ctx().request_repaint();
                }
            });
        });
        if changed {
            self.said = None;
            self.touch(self.now);
        }
    }

    /// An empty tab: programs to begin with, over the place where one also just writes.
    fn begin(&mut self, ui: &mut Ui, t: &I18n) {
        let all = ui.max_rect();
        let lang = self.docs[self.now].lang();
        let count = if lang.is_some() { 3 } else { LANGUAGES.len() };
        let cols = if lang.is_some() { (all.width() / 190.0) as usize } else { (all.width() / 172.0) as usize }.clamp(1, if lang.is_some() { 3 } else { 5 });
        let rows = count.div_ceil(cols);
        let tall = 44.0 + rows as f32 * 66.0;
        let top = (all.center().y - tall / 2.0).max(all.top() + 44.0);
        if top + tall > all.bottom() {
            return; // no room: the lists have the same
        }
        let r = Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), tall));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("begin").max_rect(r).layout(Layout::top_down(Align::Min)));
        ui.vertical_centered(|ui| ui.label(RichText::new(if lang.is_some() { t.tx("Ou comece por um exemplo", "Or start from an example") } else { t.tx("Ou comece um programa", "Or start a program") }).font(theme::display(15.0)).color(P.strong)));
        ui.add_space(8.0);
        let (from, w) = (ui.cursor().top(), ((r.width() - 8.0 * (cols as f32 - 1.0)) / cols as f32).min(230.0));
        let left = r.center().x - (w * cols as f32 + 8.0 * (cols as f32 - 1.0)) / 2.0;
        for n in 0..count {
            let at = Rect::from_min_size(pos2(left + (w + 8.0) * (n % cols) as f32, from + 66.0 * (n / cols) as f32), vec2(w, 58.0));
            let (icon, title, line) = if lang.is_some() {
                (IDEAS[n].0, t.t(IDEAS[n].1), "")
            } else {
                (ICONS[n], LANGUAGES[n].label, match &self.exes {
                    Some(e) if e[n].is_none() => t.t("textx.notInstalled"),
                    Some(_) => t.tx("pronto para rodar", "ready to run"),
                    None => "",
                })
            };
            let resp = ui.interact(at, ui.scope_id().with(title), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {line}")));
            let tint = ui::here(ui.ctx()).tint;
            let hot = ui::surface(&ui, at, &resp, tint, false);
            ui::glyph_at(&ui, icon, tint, Rect::from_center_size(pos2(at.left() + 29.0, at.center().y), Vec2::splat(34.0)), hot);
            let a = ui::text_in(&ui, title, theme::medium(13.0), P.strong, w - 64.0, 1);
            let b = ui::text_in(&ui, line, egui::FontId::proportional(11.5), ui::quiet(hot), w - 64.0, 1);
            let y = at.center().y - if line.is_empty() { a.size().y / 2.0 } else { (a.size().y + b.size().y + 1.0) / 2.0 };
            let under = pos2(at.left() + 54.0, y + a.size().y + 1.0);
            ui.painter().galley(pos2(at.left() + 54.0, y), a, P.strong);
            ui.painter().galley(under, b, P.muted);
            if resp.clicked() {
                if lang.is_none() {
                    self.docs[self.now].lang = Some(LANGUAGES[n].id.into());
                }
                self.example(if lang.is_some() { n } else { 0 }, t.lang == Lang::En);
            }
        }
    }

    /// The line at the bottom of the panel: what it is, how it is saved, how big.
    fn status(&mut self, ui: &mut Ui, t: &I18n) {
        let d = &mut self.docs[self.now];
        let was = (d.encoding, d.eol, d.lang.clone());
        let named = |ui: &mut Ui, name: &str, wide: f32, now: &str, add: &mut dyn FnMut(&mut Ui)| {
            let r = ui.name_inputs(name, |ui| ui::combo(name.to_string()).selected_text(RichText::new(now).size(12.0)).width(wide).truncate().show_ui(ui, |ui| add(ui)));
            r.response.on_hover_text(name);
        };
        ui::at_right(ui, |ui| {
            named(ui, t.tx("Final de linha usado ao salvar", "Line ending used when saving"), 58.0, EOLS.iter().find(|x| x.0 == d.eol).map_or("", |x| x.1), &mut |ui| for (e, s) in EOLS {
                ui::choice(ui, &mut d.eol, e, s);
            });
            named(ui, t.tx("Codificação usada ao salvar", "Encoding used when saving"), 96.0, ENCODINGS.iter().find(|x| x.0 == d.encoding).map_or("", |x| x.1), &mut |ui| for (e, s) in ENCODINGS {
                ui::choice(ui, &mut d.encoding, e, s);
            });
        });
        let now = d.lang();
        named(ui, t.t("textx.language"), 142.0, now.map_or(t.t("textx.plain"), |i| LANGUAGES[i].label), &mut |ui| {
            ui.set_min_width(210.0);
            ui::choice(ui, &mut d.lang, None, t.t("textx.plain"));
            for (i, l) in LANGUAGES.iter().enumerate() {
                let missing = self.exes.as_ref().is_some_and(|e| e[i].is_none());
                ui::choice(ui, &mut d.lang, Some(l.id.into()), if missing { format!("{} ({})", l.label, t.t("textx.notInstalled")) } else { l.label.into() });
            }
        });
        let time = ui.input(|i| i.time);
        let line = match &self.note {
            Some((s, at)) if time - at < 4.0 => {
                ui.ctx().request_repaint_after_secs((4.0 - (time - at)) as f32);
                ui::icon(ui, "Check", 13.0, P.ok);
                s.clone()
            }
            _ => format!("{} {}, {} {}", t.num(if d.chars == 0 { 0.0 } else { d.lines as f64 }, 0), t.t("text.lines"), t.num(d.chars as f64, 0), t.t("text.chars")),
        };
        ui.add(egui::Label::new(RichText::new(line).size(12.0).color(P.muted)).truncate());
        if was != (d.encoding, d.eol, d.lang.clone()) {
            self.touch(self.now);
        }
    }

    /// What the program says, and what it reads.
    fn runner(&mut self, ui: &mut Ui, t: &I18n, i: usize) {
        let mine = self.of == self.docs[self.now].id;
        let running = self.running.running();
        if self.exes.as_ref().is_some_and(|e| e[i].is_none()) {
            let l = &LANGUAGES[i];
            ui.add_space(((ui.available_height() - 290.0) / 2.0).max(0.0));
            ui::empty(ui, "Download", &t.t("textx.missing").replace("{lang}", l.label), "", |ui| {
                desk::copy(ui, t, t.tx("Copiar o comando", "Copy the command"), true, true, || l.install.into());
                if ui::act(ui, "RefreshCw", t.t("textx.recheck"), !self.looking.running()).clicked() {
                    self.looking.start(ui.ctx(), coderun::runtimes);
                }
            });
            ui.vertical_centered(|ui| {
                ui::help(ui, t.tx("Cole este comando no Terminal do Windows:", "Paste this command in the Windows Terminal:"));
                ui.add(egui::Label::new(RichText::new(l.install).font(theme::mono(12.0)).color(P.text)).selectable(true).wrap());
            });
            return;
        }
        // from the bottom: the line of options, the input, and the output in the rest
        let r = ui.max_rect();
        let foot = r.with_min_y(r.bottom() - 30.0);
        let feed = Rect::from_min_max(pos2(r.left(), foot.top() - if self.feeding { 104.0 } else { 0.0 }), pos2(r.right(), foot.top() - 6.0));
        ui.painter().hline(r.x_range().expand(13.0), foot.top() - 6.0, Stroke::new(1.0, P.line));
        let mut line = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(foot).layout(Layout::left_to_right(Align::Center)));
        let help = t.t("textx.stdinPh");
        ui::pick(&mut line, self.feeding, t.tx("Entrada", "Input")).on_hover_text(help).clicked().then(|| self.feeding = !self.feeding);
        let r2 = line.name_inputs(t.t("textx.examples"), |ui| ui::combo("ex").selected_text(t.t("textx.examples")).width(96.0).show_ui(ui, |ui| for (n, (_, k)) in IDEAS.iter().enumerate() {
            if ui::pick(ui, false, t.t(k)).clicked() {
                self.ask = Some(Ask::Example(n, self.docs[self.now].id));
            }
        }));
        r2.response.on_hover_text(t.tx("A mesma ideia em cada linguagem", "The same idea in every language"));
        ui::at_right(&mut line, |ui| {
            let s = if coderun::allowed(i, 0) > 0 {
                t.tx("Tempo máximo do programa, em segundos. O C# ganha mais 60 s, porque compila antes de rodar.", "How long the program may take, in seconds. C# gets 60 s more, because it compiles before it runs.")
            } else {
                t.tx("Tempo máximo do programa, em segundos", "How long the program may take, in seconds")
            };
            ui.add(egui::DragValue::new(&mut self.limit).range(1..=120).suffix(" s")).on_hover_text(s).widget_info(|| WidgetInfo::labeled(Role::SpinButton, true, s));
            ui::icon(ui, "Timer", 14.0, P.muted);
        });
        if self.feeding {
            ui.painter().hline(r.x_range().expand(13.0), feed.top(), Stroke::new(1.0, P.line));
            let mut c = ui.new_child(UiBuilder::new().id_salt("feed").max_rect(feed).layout(Layout::top_down(Align::Min)));
            ScrollArea::vertical().id_salt("stdin").auto_shrink(false).show(&mut c, |ui| {
                let e = egui::TextEdit::multiline(&mut self.stdin).font(theme::mono(12.5)).hint_text(help).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 8))).desired_width(f32::INFINITY).min_size(vec2(0.0, feed.height() - 2.0));
                let e = ui.add(e);
                e.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, t.t("textx.stdin")));
            });
        }
        let out = Rect::from_min_max(r.min, pos2(r.right(), feed.top() - 1.0));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("output").max_rect(out).layout(Layout::top_down(Align::Min)));
        ScrollArea::vertical().id_salt("out").auto_shrink(false).stick_to_bottom(true).show(&mut ui, |ui| {
            ui.add_space(10.0);
            let mut none = true;
            for (n, c) in [(0, P.text), (1, P.bad)].into_iter().filter(|_| mine) {
                let s = String::from_utf8_lossy(&self.live[n].lock().unwrap_or_else(|e| e.into_inner())).into_owned();
                if !s.is_empty() {
                    none = false;
                    ui.add(egui::Label::new(RichText::new(s).font(theme::mono(12.5)).color(c)).selectable(true).wrap());
                }
            }
            if let Some((_, end, _)) = self.ran.as_ref().filter(|r| mine && r.0 == i) {
                let s = match end {
                    End::Compile => t.t("textx.compileError").to_string(),
                    End::Timeout => t.t("textx.timeout").replace("{n}", &coderun::allowed(i, self.limit).to_string()),
                    End::Error(e) => e.clone(),
                    End::Exit(0) if none => t.tx("O programa terminou e não escreveu nada.", "The program ended and wrote nothing.").into(),
                    _ => return,
                };
                ui.add_space(if none { 0.0 } else { 8.0 });
                ui.add(egui::Label::new(RichText::new(s).size(12.0).color(P.muted)).wrap());
            } else if none && mine && running && coderun::allowed(i, 0) > 0 {
                ui::help(ui, t.tx("O C# compila antes de rodar. Na primeira vez isso pode levar um minuto.", "C# compiles before it runs. The first time may take a minute."));
            } else if none && !(mine && running) {
                ui::help(ui, if running { t.tx("O programa de outra aba está rodando.", "The program of another tab is running.") } else { t.tx("O que o programa escrever aparece aqui.", "What the program writes appears here.") });
            }
        });
    }
    fn runner_head(&mut self, ui: &mut Ui, t: &I18n, i: usize) -> bool {
        let mine = self.of == self.docs[self.now].id;
        let mut go = false;
        let ready = self.exes.as_ref().is_none_or(|e| e[i].is_some());
        ui::at_right(ui, |ui| if self.running.running() {
            if ui::risk(ui, "StopFill", t.t("textx.stop"), true).clicked() {
                self.cancel.store(true, Relaxed);
            }
        } else if ready {
            go = ui::go(ui, "PlayFill", t.tx("Rodar", "Run"), self.exes.is_some() && !self.docs[self.now].text.trim().is_empty()).on_hover_text("Ctrl+Enter, F5").clicked();
        });
        ui::section(ui, t.t("textx.output"));
        if self.running.running() && mine {
            ui::spinner(ui);
        }
        if let Some((_, end, took)) = self.ran.as_ref().filter(|r| mine && r.0 == i) {
            let ms = took.as_millis().to_string();
            let (c, s, more) = match end {
                End::Exit(0) => (P.ok, format!("{ms} ms"), t.t("textx.ok").replace("{ms}", &ms)),
                End::Exit(c) => (P.bad, t.tx("Erro {c}", "Error {c}").replace("{c}", &c.to_string()), t.t("textx.exit").replace("{c}", &c.to_string()).replace("{ms}", &ms)),
                End::Compile => (P.bad, t.tx("Não compilou", "Not compiled").into(), t.t("textx.compileError").into()),
                End::Cancelled => (P.muted, t.tx("Parado", "Stopped").into(), t.t("textx.cancelled").into()),
                End::Timeout => (P.warn, t.tx("Tempo esgotado", "Out of time").into(), t.t("textx.timeout").replace("{n}", &coderun::allowed(i, self.limit).to_string())),
                End::Error(e) => (P.bad, t.tx("Não abriu", "Did not start").into(), e.clone()),
            };
            ui::badge(ui, &s, c).on_hover_text(more);
        }
        go
    }
    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        let d = &self.docs[self.now];
        let answer = match &self.ask {
            None => None,
            Some(Ask::Close(i)) if !self.docs[*i].dirty => Some(true),
            // a file that finished opening came to the front: the question was about the other tab
            Some(Ask::Example(_, id)) if *id != d.id => Some(false),
            Some(Ask::Example(..)) if d.text.trim().is_empty() || d.lang().is_some_and(|i| examples::untouched(i, &d.text)) => Some(true),
            Some(Ask::Close(i)) => ui::confirm(ctx, t, "te-close", t.tx("Fechar sem salvar?", "Close without saving?"), &t.tx("As alterações de {f} se perdem.", "The changes in {f} are lost.").replace("{f}", &self.docs[*i].title(t)), t.tx("Descartar", "Discard")),
            Some(Ask::Example(..)) => ui::confirm(ctx, t, "te-ex", t.t("textx.replaceConfirm"), t.tx("Ctrl+Z no texto traz o anterior de volta.", "Ctrl+Z in the text brings the previous one back."), t.tx("Substituir", "Replace")),
            Some(Ask::Overwrite(..)) => ui::confirm(ctx, t, "te-over", t.tx("O arquivo mudou no disco", "The file changed on disk"), t.tx("Outro programa alterou este arquivo depois que ele foi aberto aqui. Salvar agora apaga essa alteração.", "Another program changed this file after it was opened here. Saving now erases that change."), t.tx("Salvar mesmo assim", "Save anyway")),
        };
        if let Some(yes) = answer {
            match (self.ask.take(), yes) {
                (Some(Ask::Close(i)), true) => self.close_tab(i),
                (Some(Ask::Example(n, id)), true) if self.docs[self.now].id == id => {
                    undo_point(ctx, &self.docs[self.now]);
                    self.example(n, t.lang == Lang::En);
                }
                (Some(Ask::Overwrite(id, p)), true) => self.write(ctx, id, p, true),
                _ => {}
            }
        }
    }
}

/// One tab: its name, and at its end a dot while it is not saved, or what closes it.
fn tab(ui: &mut Ui, title: &str, path: Option<&Path>, on: bool, dirty: bool, t: &I18n) -> (egui::Response, bool) {
    let g = ui::text_in(ui, title, theme::medium(12.5), Color32::PLACEHOLDER, 170.0, 1);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 46.0, 34.0), Sense::click());
    let words = if dirty { format!("{title}, {}", t.tx("não salvo", "not saved")) } else { title.to_string() };
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, &words));
    let x = ui.interact(Rect::from_center_size(pos2(r.right() - 17.0, r.center().y), Vec2::splat(22.0)), resp.id.with("x"), Sense::click());
    let close = t.tx("Fechar aba", "Close tab");
    x.widget_info(|| WidgetInfo::labeled(Role::Button, true, close));
    let over = resp.contains_pointer() || x.has_focus();
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), over || resp.has_focus(), motion::FAST);
    let p = ui.painter();
    if on {
        p.rect(r, 8.0, P.raised.lerp_to_gamma(P.line_strong, 0.5 * hot), Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
        p.hline(r.x_range().shrink(12.0), r.bottom() - 1.5, Stroke::new(2.0, ui::here(ui.ctx()).tint));
    } else {
        p.rect_filled(r, 8.0, P.raised.gamma_multiply(0.7 * hot));
    }
    if resp.has_focus() {
        p.rect_stroke(r, 8.0, Stroke::new(1.0, P.corona), StrokeKind::Inside);
    }
    let c = if on { P.strong } else { P.soft.lerp_to_gamma(P.strong, hot) };
    p.galley_with_override_text_color(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, c);
    if x.hovered() || x.has_focus() {
        p.rect_filled(x.rect, 6.0, P.line_strong);
    }
    if dirty && !over {
        p.circle_filled(x.rect.center(), 3.5, P.corona);
    } else if on || over {
        ui::icon_at(ui, "X", x.rect.center(), 11.0, if x.hovered() || x.has_focus() { P.strong } else { P.soft });
    }
    let shut = x.on_hover_text(close).clicked();
    let resp = match path {
        Some(f) => resp.on_hover_text(f.display().to_string()),
        None => resp,
    };
    (resp, shut)
}

/// Not allowed (5), or in use by another program (32, 33).
fn denied(e: &str) -> bool {
    crate::tool::denied(e) || crate::tool::busy(e)
}
/// The new content is complete on the disk before it takes the place of the old one.
fn write(f: &Path, b: &[u8]) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    if !f.exists() {
        return dh_core::settings::write_atomic(f, b).map_err(e);
    }
    let f = std::fs::canonicalize(f).map_err(e)?; // a link stays a link
    crate::meta::replace(&f, b)
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        self.arrive(&ctx, t);
        let (mut save, mut save_as) = ui.input_mut(save_keys);
        let ctrl = |ui: &mut Ui, k| ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, k));
        let mut open = ctrl(ui, Key::O);
        if ctrl(ui, Key::N) {
            self.add(Doc::default());
        }
        if ctrl(ui, Key::W) {
            self.ask = Some(Ask::Close(self.now));
        }
        if ctrl(ui, Key::F) || ctrl(ui, Key::H) {
            (self.find.open, self.find.focus) = (true, true);
        }
        if self.find.open && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.find.open = false;
        }
        if ui.input(|i| i.key_pressed(Key::F3)) {
            self.step(ui.input(|i| i.modifiers.shift));
        }
        let mut go = ctrl(ui, Key::Enter) || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F5));

        ui::head(ui, t, |ui| {
            let d = &self.docs[self.now];
            // where a program can run, running it is what the page is for
            let can = !self.saving.running() && (d.dirty || d.path.is_none() && d.chars > 0);
            let r = if d.lang.is_some() { ui::act(ui, "Save", t.t("text.save"), can) } else { ui::go(ui, "Save", t.t("text.save"), can) };
            save |= r.on_hover_text("Ctrl+S").clicked();
            save_as |= ui::act(ui, "FileOutput", t.tx("Salvar como", "Save as"), d.path.is_some() || d.chars > 0).on_hover_text("Ctrl+Shift+S").clicked();
            open |= ui::act(ui, "FolderOpen", t.t("text.open"), true).on_hover_text("Ctrl+O").clicked();
        });
        if open {
            let all: Vec<&str> = TEXT.iter().chain(LANGUAGES.iter().flat_map(|l| l.exts)).copied().collect();
            let (title, kind, any) = (t.t("text.openTitle").to_string(), t.t("textx.filter.all").to_string(), t.t("textx.filter.any").to_string());
            self.choose.open(&ctx, move |d| d.set_title(title).add_filter(kind, &all).add_filter(any, &["*"]).pick_files());
        }
        if let Some((e, _)) = &self.unkept {
            ui::notice(ui, P.bad, &format!("{} {e}", t.tx("O texto não salvo não pôde ser guardado e se perde se o DarkHub fechar. Salve-o em um arquivo.", "The unsaved text could not be kept and is lost if DarkHub closes. Save it to a file.")));
        }
        if let Some((c, s)) = &self.said {
            ui::notice(ui, *c, s);
        }
        let d = &self.docs[self.now];
        if d.dirty && d.told.is_some_and(|w| w.is_some()) {
            ui::notice(ui, P.warn, t.tx("Outro programa mudou este arquivo, e aqui há alterações não salvas.", "Another program changed this file, and there are unsaved changes here."));
            if ui::act(ui, "RefreshCw", t.tx("Ler de novo", "Read again"), true).on_hover_text(t.tx("O que você escreveu aqui sai. Ctrl+Z traz de volta.", "What you wrote here goes away. Ctrl+Z brings it back.")).clicked() {
                self.reread_now();
            }
        }

        let all = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), desk::room(ui, 0.0)));
        let lang = self.docs[self.now].lang();
        let (code, out) = match lang {
            None => (all, None),
            Some(_) if all.width() > 820.0 => {
                let (a, b) = desk::split(all, 0.64);
                (a, Some(b))
            }
            Some(_) => {
                let y = all.bottom() - (all.height() * 0.4).max(190.0);
                (all.with_max_y(y - 10.0), Some(all.with_min_y(y)))
            }
        };
        let of = self.docs[self.now].id;
        let me = RefCell::new(&mut *self);
        desk::panel(ui, "code", code, |ui| me.borrow_mut().tabs(ui, t), |ui| {
            let mut p = me.borrow_mut();
            if p.find.open {
                p.find_bar(ui, t);
            }
            let r = ui.available_rect_before_wrap();
            let foot = Rect::from_min_max(pos2(r.left(), r.bottom() - 30.0), r.max);
            ui.painter().hline(r.x_range().expand(13.0), foot.top() - 6.0, Stroke::new(1.0, P.line));
            let body = r.with_max_y(foot.top() - 7.0);
            p.editor(&mut ui.new_child(UiBuilder::new().id_salt("editor").max_rect(body).layout(Layout::top_down(Align::Min))), t);
            if p.docs[p.now].text.is_empty() && p.docs[p.now].path.is_none() && !p.find.open {
                p.begin(&mut ui.new_child(UiBuilder::new().id_salt("begin").max_rect(body)), t);
            }
            p.status(&mut ui.new_child(UiBuilder::new().id_salt("status").max_rect(foot).layout(Layout::left_to_right(Align::Center))), t);
        });
        if let (Some(r), Some(i)) = (out, lang) {
            desk::panel(ui, "run", r, |ui| go |= me.borrow_mut().runner_head(ui, t, i), |ui| me.borrow_mut().runner(ui, t, i));
        }
        ui.allocate_rect(all, Sense::hover());
        // after the editor: the last letters may arrive in the same frame as the shortcut
        if (save || save_as) && self.docs[self.now].id == of {
            self.save(&ctx, t, save_as);
        }
        if go {
            self.run(&ctx);
        }
        self.questions(&ctx, t);
        self.keep(&ctx);
    }
    fn hidden(&mut self, _cx: &mut Cx) {
        self.look = Look::default();
        self.keep_now();
    }
    /// A path, alone or as `file:<path>`, opens in a tab.
    fn open_tab(&mut self, tab: &str) {
        self.open(desk::handed(tab).into_iter().collect());
    }
}

impl Drop for Page {
    /// A minimised window closed from the taskbar draws no last frame.
    fn drop(&mut self) {
        self.keep_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::Temp;
    fn page() -> Page {
        let mut p = Page::default();
        p.apart = true;
        p
    }
    /// Until what was asked is done.
    fn settle(p: &mut Page, t: &I18n) {
        let ctx = egui::Context::default();
        for _ in 0..2000 {
            p.arrive(&ctx, t);
            if p.loaded && !p.opening.running() && p.to_open.is_empty() && !p.saving.running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("it never ended");
    }

    #[test]
    fn open_edit_save_keeps_the_bytes() {
        let (t, ctx) = (I18n::new(Lang::Pt), egui::Context::default());
        let d = Temp::new().unwrap();
        let f = d.0.join("a.bat");
        std::fs::write(&f, b"echo a\xe7\xe3o\r\n").unwrap();
        let mut p = page();
        for _ in 0..2 {
            p.open(vec![f.clone()]);
            settle(&mut p, &t);
        }
        assert_eq!((p.docs.len(), p.docs[0].lang(), p.docs[0].dirty), (1, Some(9), false));
        let edit = |p: &mut Page, s: &str| {
            p.docs[0].text = s.into();
            p.touch(0);
        };
        edit(&mut p, "echo ação\npause\n");
        assert!(p.docs[0].dirty);
        p.save(&ctx, &t, false);
        // what is written meanwhile is not taken as saved
        edit(&mut p, "echo ação\npause\nx");
        settle(&mut p, &t);
        assert_eq!(std::fs::read(&f).unwrap(), b"echo a\xe7\xe3o\r\npause\r\n");
        assert!(p.docs[0].dirty);
        // not representable: refused, the file stays
        edit(&mut p, "日");
        p.save(&ctx, &t, false);
        settle(&mut p, &t);
        assert!(p.docs[0].dirty && p.said.is_some() && std::fs::read(&f).unwrap().len() == 18);
        // changed by another program: asks
        edit(&mut p, "x");
        p.docs[0].modified = Some(SystemTime::UNIX_EPOCH);
        p.save(&ctx, &t, false);
        settle(&mut p, &t);
        let Some(Ask::Overwrite(id, to)) = p.ask.take() else { panic!() };
        p.write(&ctx, id, to, true);
        settle(&mut p, &t);
        assert!(std::fs::read(&f).unwrap() == b"x" && !p.docs[0].dirty);
        // read-only, then in use by another program: said, the file and the text stay
        edit(&mut p, "y");
        let lock = |on: bool| {
            let mut a = std::fs::metadata(&f).unwrap().permissions();
            a.set_readonly(on);
            std::fs::set_permissions(&f, a).unwrap();
        };
        lock(true);
        p.save(&ctx, &t, false);
        settle(&mut p, &t);
        lock(false);
        assert!(p.said.take().is_some_and(|s| s.1.contains("Salvar como")) && p.docs[0].dirty);
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(&f).unwrap();
        p.save(&ctx, &t, false);
        settle(&mut p, &t);
        drop(held);
        assert!(p.said.take().is_some_and(|s| s.1.contains("Salvar como")) && p.docs[0].text == "y" && std::fs::read(&f).unwrap() == b"x");
        p.open(vec![d.0.clone()]);
        settle(&mut p, &t);
        assert!(p.docs.len() == 1 && p.said.take().is_some_and(|s| s.1.contains("é uma pasta")));
        p.close_tab(0);
        assert!(p.docs.len() == 1 && p.docs[0].text.is_empty());
    }
    /// Another program writes in a file that is open here, takes it away and brings it back.
    #[test]
    fn a_file_that_changes_outside() {
        let (t, ctx) = (I18n::new(Lang::Pt), egui::Context::default());
        let d = Temp::new().unwrap();
        let (f, other) = (d.0.join("Ação.txt"), d.0.join("b.txt"));
        std::fs::write(&f, "um").unwrap();
        std::fs::write(&other, "dois").unwrap();
        let mut p = page();
        // twice before it was read, and with other capitals: one tab
        p.open(vec![f.clone(), d.0.join("AÇÃO.TXT"), other.clone()]);
        settle(&mut p, &t);
        assert_eq!((p.docs.len(), p.now), (2, 1));
        let until = |p: &mut Page, what: &dyn Fn(&Page) -> bool| {
            for _ in 0..4000 {
                p.arrive(&ctx, &t);
                if what(p) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("it never came");
        };
        std::fs::write(&f, "um novo").unwrap();
        until(&mut p, &|p| p.docs[0].text == "um novo");
        assert!(!p.docs[0].dirty && p.now == 1 && p.docs[0].told.is_none());
        // with something written here nothing is thrown away until the person says
        p.docs[0].text = "meu".into();
        p.touch(0);
        std::fs::write(&f, "outro").unwrap();
        until(&mut p, &|p| p.docs[0].told.is_some());
        assert_eq!(p.docs[0].text, "meu");
        // also when the letters came while the file was being read again
        let (got, when) = (textfile::read(&f, MAX), modified(&f));
        p.opened(&ctx, Opened { path: f.clone(), modified: when, got }, &t);
        assert!(p.docs[0].text == "meu" && p.docs[0].told.is_some());
        p.now = 0;
        p.save(&ctx, &t, false);
        until(&mut p, &|p| p.ask.is_some());
        assert!(matches!(p.ask.take(), Some(Ask::Overwrite(..))) && std::fs::read(&f).unwrap() == b"outro");
        p.reread_now();
        until(&mut p, &|p| p.docs[0].text == "outro" && !p.docs[0].dirty);
        // gone: the only copy counts as not saved, and saving writes it again
        std::fs::remove_file(&f).unwrap();
        until(&mut p, &|p| p.docs[0].dirty);
        assert!(p.said.as_ref().unwrap().1.contains("Ação.txt") && p.unsaved().len() == 1);
        p.save(&ctx, &t, false);
        until(&mut p, &|p| !p.docs[0].dirty);
        assert_eq!(std::fs::read(&f).unwrap(), b"outro");
        // what DarkHub itself writes is not somebody else's
        p.docs[0].text = "mais".into();
        p.touch(0);
        p.save(&ctx, &t, false);
        until(&mut p, &|p| !p.saving.running() && !p.docs[0].dirty);
        std::thread::sleep(Duration::from_millis(1500));
        p.arrive(&ctx, &t);
        assert!(p.docs[0].told.is_none() && !p.opening.running());
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(2);
        h.state_mut().docs[0].text = "eu".into();
        h.state_mut().touch(0);
        std::fs::write(&f, "eles").unwrap();
        use egui_kittest::kittest::Queryable;
        for _ in 0..4000 {
            h.run_steps(1);
            if h.query_by_label("Ler de novo").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        h.get_by_label("Ler de novo").click();
        for _ in 0..400 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(h.state().docs[0].text, "eles");
    }
    /// Everything in one line of a hundred thousand letters: it is folded for the eyes, the text and the numbers of the lines stay.
    #[test]
    fn a_very_long_line_is_folded() {
        let mut p = page();
        p.docs[0].text = format!("{}\nfim", "x1, ".repeat(25_000));
        p.touch(0);
        assert!(p.docs[0].folds && p.docs[0].lines == 2);
        let text = p.docs[0].text.clone();
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(3);
        let shapes = &h.output().shapes;
        let of = |s: &str| shapes.iter().filter(|x| matches!(&x.shape, egui::Shape::Text(t) if t.galley.text() == s)).count();
        let galley = shapes.iter().find_map(|x| match &x.shape { egui::Shape::Text(t) if t.galley.text().len() > 50_000 => Some(t.galley.clone()), _ => None }).unwrap();
        assert!(galley.rows.len() > 500 && galley.rect.width() < 1100.0, "{} {}", galley.rows.len(), galley.rect.width());
        assert_eq!((of("1"), of("3"), &h.state().docs[0].text), (1, 0, &text));
        h.state_mut().docs[0].text = "curto\nfim".into();
        h.state_mut().touch(0);
        h.run_steps(2);
        assert!(!h.state().docs[0].folds);
    }
    /// Only to measure.
    #[test]
    #[ignore = "prints how long a frame takes"]
    fn how_long_a_large_text_takes() {
        for (name, text) in [("lines", "uma linha de um registro com umas palavras 12345\n".repeat(100_000)), ("one line", "x1, ".repeat(1_200_000)), ("small", "abc\n".repeat(50))] {
            let mut p = page();
            p.docs[0].text = text;
            p.touch(0);
            // without the harness: it asks for the words of a screen reader in every frame
            let (ctx, t, sensors) = (egui::Context::default(), I18n::new(Lang::Pt), dh_core::sensors::Sensors::start(|| {}));
            dh_core::theme::install(&ctx);
            let time = |what: &str, p: &mut Page| {
                let from = std::time::Instant::now();
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 900.0))), ..Default::default() };
                let mut o = ctx.run_ui(raw, |ui| dh_core::Page::show(p, ui, &mut dh_core::Cx { t: &t, sensors: &sensors, go: &mut None }));
                let shown = from.elapsed();
                o.textures_delta.clear();
                let n = ctx.tessellate(o.shapes, o.pixels_per_point).len();
                println!("{name}: {what} {:.0} ms, and {:.0} ms to draw ({n})", shown.as_secs_f64() * 1000.0, (from.elapsed() - shown).as_secs_f64() * 1000.0);
            };
            for what in ["first", "second", "still"] {
                time(what, &mut p);
            }
            p.docs[0].text.insert(4, 'z');
            time("a letter", &mut p);
            time("still", &mut p);
        }
    }
    #[test]
    fn save_takes_letters_typed_in_the_same_frame() {
        let d = Temp::new().unwrap();
        let f = d.0.join("a.txt");
        std::fs::write(&f, "abc").unwrap();
        let mut p = page();
        p.open(vec![f.clone()]);
        settle(&mut p, &I18n::new(Lang::Pt));
        let id = Id::unique(("texteditor", p.docs[p.now].id));
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(2);
        h.ctx.memory_mut(|m| m.request_focus(id));
        h.run_steps(2);
        let ctrl = egui::Modifiers::CTRL;
        h.input_mut().events.extend([
            egui::Event::Text("x".into()),
            egui::Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl },
        ]);
        for _ in 0..400 {
            h.run_steps(1);
            if !h.state().saving.running() && !h.state().docs[0].dirty {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read_to_string(&f).unwrap().len(), 4);
        assert!(!h.state().docs[h.state().now].dirty);
        // typed and saved again before the first save ended: the file gets the last text
        let (t, ctx) = (I18n::new(Lang::Pt), h.ctx.clone());
        let p = h.state_mut();
        for s in ["first", "second", "last"] {
            let n = p.now;
            p.docs[n].text = s.into();
            p.touch(n);
            p.save(&ctx, &t, false);
        }
        assert!(p.saving.running() && p.again.len() == 1);
        for _ in 0..400 {
            h.run_steps(1);
            if !h.state().saving.running() && h.state().again.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "last");
        assert!(!h.state().docs[h.state().now].dirty);
    }
    /// The page promises it, also when nobody clicked in the text before replacing.
    #[test]
    fn a_replacement_is_undone() {
        use egui_kittest::kittest::Queryable;
        let mut p = page();
        p.add(Doc { text: "um dois um".into(), ..Default::default() });
        let id = field(p.docs[0].id);
        (p.find.open, p.find.what, p.find.with) = (true, "um".into(), "x".into());
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(3);
        h.get_by_label("Todos").click();
        h.run_steps(2);
        assert_eq!(h.state().docs[0].text, "x dois x");
        h.ctx.memory_mut(|m| m.request_focus(id));
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_steps(2);
        assert_eq!(h.state().docs[0].text, "um dois um");
    }
    #[test]
    fn save_as_is_not_save() {
        for (shift, want) in [(false, (true, false)), (true, (false, true))] {
            let modifiers = egui::Modifiers { shift, ..egui::Modifiers::CTRL };
            let mut i = egui::InputState::default();
            i.events.push(egui::Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers });
            assert_eq!(save_keys(&mut i), want);
        }
    }
    #[test]
    fn text_that_could_not_be_kept_makes_closing_ask() {
        let mut p = page();
        p.docs[0].text = "a".into();
        p.touch(0);
        let n = p.edits;
        assert!(p.unsaved().len() == 1 && n != p.kept);
        let asks = || dh_core::proc::busy().iter().any(|b| b.1.contains("Text Editor"));
        p.stored(n, true, Err("in use".into()));
        assert!(asks() && p.kept != n);
        p.stored(n, true, Ok(()));
        assert!(!asks() && p.kept == n);
        // nothing unsaved is nothing to lose
        p.stored(1, false, Err("in use".into()));
        assert!(!asks());
    }
    #[test]
    fn tabs_close_and_each_one_keeps_its_output() {
        use egui_kittest::kittest::Queryable;
        let mut p = page();
        p.docs[0].lang = Some("python".into());
        p.add(Doc { lang: Some("python".into()), text: "x".into(), ..Default::default() });
        p.add(Doc { lang: Some("python".into()), text: "y".into(), ..Default::default() });
        p.of = p.docs[p.now].id;
        p.ran = Some((1, End::Exit(0), Duration::from_millis(5)));
        p.live[0].lock().unwrap().extend(b"saida da aba y");
        p.exes = Some(std::array::from_fn(|_| Some(PathBuf::from("x"))));
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(3);
        h.get_by_label("saida da aba y");
        h.get_by_label("Salvar como");
        h.state_mut().now = 0;
        h.run_steps(3);
        assert!(h.query_by_label("saida da aba y").is_none());
        h.state_mut().now = 1;
        h.run_steps(3);
        h.get_by_label("saida da aba y");
        // one that is not saved asks first
        h.get_all_by_label("Fechar aba").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().docs.len(), 2);
        h.get_by_label("Descartar").click();
        h.run_steps(3);
        assert_eq!((h.state().docs.len(), h.state().docs[0].text.as_str()), (1, "y"));
    }
    #[test]
    fn an_empty_tab_offers_programs() {
        use egui_kittest::kittest::Queryable;
        let mut h = crate::harness(page(), I18n::new(Lang::Pt));
        h.run_steps(3);
        h.get_by(|n| n.label().is_some_and(|l| l.starts_with("Python. "))).click();
        h.run_steps(3);
        let d = &h.state().docs[0];
        assert!(d.lang() == Some(1) && d.text.contains("print(") && d.dirty);
    }
    #[test]
    fn find_and_replace() {
        let r = pattern("a.", false, false).unwrap();
        assert_eq!(replace(&r, "A. ab a.", "$1", false), "$1 ab $1");
        let r = pattern(r"(\w+)=(\w+)", true, true).unwrap();
        assert_eq!(replace(&r, "a=b", "$2=$1", true), "b=a");
        assert!(pattern("(", false, true).is_none() && pattern("(", false, false).is_some());
        let mut p = Page::default();
        p.docs[0].text = "çé um\nçé dois".into();
        (p.find.open, p.find.what) = (true, "çé".into());
        p.step(false);
        assert_eq!(p.go_to, Some(0..2));
        p.cursor = 2;
        p.step(false);
        assert_eq!(p.go_to, Some(6..8));
        p.step(true);
        assert_eq!(p.go_to, Some(6..8));
        // the text got shorter and the key came before the next frame
        p.docs[0].text = "ç çé".into();
        p.touch(0);
        p.step(false);
        assert_eq!(p.go_to, Some(2..4));
    }
}
