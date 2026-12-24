//! Text editor with tabs that keeps each file's encoding and line endings, and runs small programs.
use crate::coderun::{self, End, LANGUAGES};
use crate::examples;
use crate::textfile::{self, ENCODINGS, EOLS, Encoding, Eol};
use crate::tool::{Live, name};
use dh_core::Cx;
use dh_core::i18n::{I18n, Lang};
use dh_core::proc::Busy;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::{self, Color32, Key, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

// shortcut: the whole text is laid out at once, when bigger files matter it needs a layout by line
const MAX: u64 = 5 << 20;
const TEXT: &[&str] = &["txt", "md", "json", "log", "csv", "xml", "yaml", "yml", "ini", "cfg", "html", "css", "ts", "tsx", "toml", "srt", "reg"];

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
    #[serde(skip)]
    id: u64,
}
impl Doc {
    fn dirty(&self) -> bool {
        self.text != self.saved || (self.path.is_some() && (self.encoding, self.eol) != self.disk)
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
    /// For which text and options `hits` was computed.
    key: (u64, u64),
    hits: Vec<Range<usize>>,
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
    Example(usize),
    /// The file changed on the disk after it was opened.
    Overwrite,
}

pub struct Page {
    docs: Vec<Doc>,
    now: usize,
    next: u64,
    find: Find,
    ask: Option<Ask>,
    said: Option<(Color32, String)>,
    go_to: Option<Range<usize>>,
    cursor: usize,
    stdin: String,
    limit: u64,
    exes: Option<[Option<PathBuf>; 10]>,
    looking: Job<[Option<PathBuf>; 10]>,
    running: Job<(End, Duration)>,
    ran: Option<(usize, End, Duration)>,
    live: Live,
    /// The tab (`Doc::id`) whose program ran last: its output is only shown there.
    of: u64,
    cancel: Arc<AtomicBool>,
    /// Unsaved text on the disk: what was written and when it last changed.
    kept: u64,
    changed: Option<(u64, f64)>,
    keeping: Job<(u64, bool, Result<(), String>)>,
    /// Unsaved text could not be written: why, and closing asks first.
    unkept: Option<(String, Busy)>,
    loaded: bool,
    /// Opened by `--shot`: nothing of the user is read or written.
    demo: bool,
}
impl Default for Page {
    fn default() -> Self {
        Self { docs: vec![Doc::default()], now: 0, next: 1, find: Find::default(), ask: None, said: None, go_to: None, cursor: 0, stdin: String::new(), limit: 10, exes: None, looking: Job::default(), running: Job::default(), ran: None, live: Live::default(), of: 0, cancel: Arc::default(), kept: 0, changed: None, keeping: Job::default(), unkept: None, loaded: false, demo: false }
    }
}

fn hash(x: impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}
fn char_at(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

/// The unsaved tabs, and what tells one state of them from another.
fn unsaved(docs: &[Doc]) -> (Vec<&Doc>, u64) {
    let list: Vec<&Doc> = docs.iter().filter(|d| d.dirty()).collect();
    let h = hash(list.iter().map(|d| (&d.text, &d.path, d.encoding as u8, d.eol as u8)).collect::<Vec<_>>());
    (list, h)
}
/// Save, and save as. The second goes first: egui also sees Ctrl+S in Ctrl+Shift+S.
fn save_keys(i: &mut egui::InputState) -> (bool, bool) {
    let new = i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::S);
    (i.consume_key(egui::Modifiers::CTRL, Key::S), new)
}

impl Page {
    fn add(&mut self, mut d: Doc) {
        d.id = self.next;
        self.next += 1;
        // the first empty tab gives its place
        if self.docs.len() == 1 && self.docs[0].path.is_none() && self.docs[0].text.is_empty() {
            self.docs[0] = d;
        } else {
            self.docs.push(d);
        }
        self.now = self.docs.len() - 1;
    }
    fn open(&mut self, f: &Path, t: &I18n) {
        self.said = None;
        if let Some(i) = self.docs.iter().position(|d| d.path.as_deref() == Some(f)) {
            self.now = i;
            return;
        }
        match textfile::read(f, MAX) {
            Ok(Some(x)) => {
                if x.mixed {
                    let eol = EOLS.iter().find(|e| e.0 == x.eol).map_or("", |e| e.1);
                    self.said = Some((P.warn, t.tx("Este arquivo mistura finais de linha. Ao salvar, todos ficam {eol}.", "This file mixes line endings. Saving makes them all {eol}.").replace("{eol}", eol)));
                }
                self.add(Doc { path: Some(f.into()), saved: x.text.clone(), text: x.text, encoding: x.encoding, eol: x.eol, disk: (x.encoding, x.eol), lang: coderun::for_file(f).map(|i| LANGUAGES[i].id.into()), modified: std::fs::metadata(f).and_then(|m| m.modified()).ok(), id: 0 });
            }
            Ok(None) => self.said = Some((P.bad, format!("{}: {}", name(f), t.t("textx.notText")))),
            Err(e) => self.said = Some((P.bad, format!("{}: {e}", name(f)))),
        }
    }
    fn save(&mut self, t: &I18n, as_new: bool, force: bool) {
        let d = &mut self.docs[self.now];
        let mut path = d.path.clone();
        if as_new || path.is_none() {
            let exts = d.lang().map_or(TEXT, |i| LANGUAGES[i].exts);
            let mut p = rfd::FileDialog::new().set_title(t.t("text.saveAsTitle")).add_filter(d.lang().map_or("Text", |i| LANGUAGES[i].label), exts).add_filter("*", &["*"]);
            if let Some(f) = &path {
                p = p.set_file_name(name(f));
                if let Some(d) = f.parent() {
                    p = p.set_directory(d);
                }
            }
            path = p.save_file();
        } else if !force && path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok()).is_some_and(|m| d.modified.is_some_and(|o| o != m)) {
            self.ask = Some(Ask::Overwrite);
            return;
        }
        let Some(path) = path else { return };
        let Some(b) = textfile::encode(&d.text, d.encoding, d.eol) else {
            self.said = Some((P.bad, t.tx("O texto tem caracteres que não existem em Windows-1252. Troque a codificação para UTF-8 no rodapé e salve de novo.", "The text has characters that Windows-1252 lacks. Change the encoding to UTF-8 below and save again.").into()));
            return;
        };
        self.said = Some(match write(&path, &b) {
            Ok(()) => {
                d.modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                (d.saved, d.disk) = (d.text.clone(), (d.encoding, d.eol));
                if d.lang.is_none() {
                    d.lang = coderun::for_file(&path).map(|i| LANGUAGES[i].id.into());
                }
                d.path = Some(path);
                (P.ok, t.t("text.saved").into())
            }
            Err(e) => (P.bad, format!("{}: {e}", name(&path))),
        });
    }
    fn close(&mut self, i: usize) {
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.add(Doc::default());
        }
        self.now = if self.now > i { self.now - 1 } else { self.now }.min(self.docs.len() - 1);
        self.said = None;
    }
    fn run(&mut self, ctx: &egui::Context) {
        let d = &self.docs[self.now];
        let Some(i) = d.lang() else { return };
        let Some(exe) = self.exes.as_ref().and_then(|e| e[i].clone()) else { return };
        if self.running.running() || d.text.trim().is_empty() {
            return;
        }
        (self.ran, self.live, self.cancel, self.of) = (None, Live::default(), Arc::default(), d.id);
        let (code, input, limit, cancel, live) = (d.text.clone(), self.stdin.clone(), Duration::from_secs(self.limit), self.cancel.clone(), self.live.clone());
        self.running.start(ctx, move || coderun::run(i, &exe, &code, input, limit, &cancel, &live));
    }
    fn example(&mut self, n: usize, english: bool) {
        let d = &mut self.docs[self.now];
        let Some(i) = d.lang() else { return };
        d.text = examples::text(i, n, english);
        if n == 1 && self.stdin.is_empty() {
            self.stdin = if LANGUAGES[i].id == "c" { "2 3".into() } else { "Maria".into() };
        }
        if self.of == d.id {
            self.ran = None;
        }
    }
    /// Only what is on the disk counts as kept.
    fn stored(&mut self, h: u64, any: bool, r: Result<(), String>) {
        match r {
            Ok(()) => (self.kept, self.unkept) = (h, None),
            Err(e) if any => {
                let busy = self.unkept.take().map_or_else(|| Busy::new("o texto não salvo do Editor de Texto, que não pôde ser guardado", "the unsaved text of the Text Editor, which could not be kept"), |x| x.1);
                self.unkept = Some((e, busy));
            }
            Err(_) => self.unkept = None,
        }
    }
    fn keep_now(&mut self) {
        if !self.loaded || self.demo {
            return;
        }
        while self.keeping.running() {
            let _ = self.keeping.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let (list, h) = unsaved(&self.docs);
        if h != self.kept {
            let (any, r) = (!list.is_empty(), dh_core::settings::save("texteditor", &list).map_err(|e| e.to_string()));
            self.stored(h, any, r);
        }
    }
    /// Unsaved text survives the app closing: it is written two seconds after the last change, or at once when the
    /// window closes, because in the tray no more frames are drawn.
    fn keep(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.keeping.poll() {
            let (h, any, r) = r.unwrap_or((0, true, Err("--".into())));
            self.stored(h, any, r);
        }
        let (list, h) = unsaved(&self.docs);
        if h == self.kept || self.demo {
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
            Some((k, at)) if k == h => at,
            _ => {
                self.changed = Some((h, time));
                time
            }
        };
        // after a failure, less often
        if time - since > if self.unkept.is_some() { 10.0 } else { 2.0 } {
            let list: Vec<Doc> = list.into_iter().cloned().collect();
            self.changed = None;
            self.keeping.start(ctx, move || (h, !list.is_empty(), dh_core::settings::save("texteditor", &list).map_err(|e| e.to_string())));
        } else {
            ctx.request_repaint_after(Duration::from_millis(2100));
        }
    }
    fn step(&mut self, back: bool) {
        let d = &self.docs[self.now];
        let at = self.cursor;
        let h = &self.find.hits;
        let hit = if back { h.iter().rev().find(|r| char_at(&d.text, r.end) < at).or(h.last()) } else { h.iter().find(|r| char_at(&d.text, r.start) >= at).or(h.first()) };
        self.go_to = hit.map(|r| char_at(&d.text, r.start)..char_at(&d.text, r.end));
    }

    fn find_bar(&mut self, ui: &mut Ui, t: &I18n) {
        let mut all = false;
        let mut one = false;
        let mut step = None;
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.find.what).hint_text(t.tx("Localizar", "Find")).desired_width(210.0).margin(7));
            if std::mem::take(&mut self.find.focus) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                step = Some(ui.input(|i| i.modifiers.shift));
                r.request_focus();
            }
            let n = self.find.hits.len();
            for (icon, back, hint) in [("ChevronUp", true, t.tx("Anterior (Shift+F3)", "Previous (Shift+F3)")), ("ChevronDown", false, t.tx("Próximo (F3)", "Next (F3)"))] {
                let b = ui.add_enabled(n > 0, egui::Button::image(ui::icon_image(icon, 14.0, P.text))).on_hover_text(hint);
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, n > 0, hint));
                if b.clicked() {
                    step = Some(back);
                }
            }
            ui.add(egui::TextEdit::singleline(&mut self.find.with).hint_text(t.tx("Substituir por", "Replace with")).desired_width(180.0).margin(7));
            one = ui::button(ui, t.tx("Substituir", "Replace"), n > 0).clicked();
            all = ui::button(ui, t.tx("Todos", "All"), n > 0).clicked();
            dh_core::ui::check(ui, &mut self.find.case, t.tx("Maiúsculas", "Case"));
            dh_core::ui::check(ui, &mut self.find.regex, "Regex");
            let (c, s) = if self.find.bad { (P.bad, t.tx("Expressão inválida", "Invalid expression").to_string()) } else { (P.muted, t.tx("{n} encontrados", "{n} found").replace("{n}", &n.to_string())) };
            if !self.find.what.is_empty() {
                ui.label(RichText::new(s).size(12.0).color(c));
            }
        });
        if let Some(b) = step {
            self.step(b);
        }
        if let (true, Some(r)) = (one || all, pattern(&self.find.what, self.find.case, self.find.regex)) {
            let d = &mut self.docs[self.now];
            if all {
                let n = self.find.hits.len();
                d.text = replace(&r, &d.text, &self.find.with, self.find.regex);
                self.said = Some((P.ok, t.tx("{n} substituições. Ctrl+Z desfaz.", "{n} replaced. Ctrl+Z undoes it.").replace("{n}", &n.to_string())));
            } else {
                // the selected occurrence, else the next one
                let hit = self.find.hits.iter().find(|r| char_at(&d.text, r.end) >= self.cursor).or(self.find.hits.first()).cloned();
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
        }
    }

    fn editor(&mut self, ui: &mut Ui, t: &I18n) {
        let running = self.docs[self.now].lang.is_some();
        let d = &mut self.docs[self.now];
        let key = (hash(&d.text), hash((&self.find.what, self.find.case, self.find.regex)));
        if !self.find.open || self.find.what.is_empty() {
            self.find.hits.clear();
            self.find.key = (0, 0);
            self.find.bad = false;
        } else if self.find.key != key {
            let r = pattern(&self.find.what, self.find.case, self.find.regex);
            self.find.bad = r.is_none();
            self.find.hits = r.map(|r| r.find_iter(&d.text).map(|m| m.range()).filter(|r| !r.is_empty()).collect()).unwrap_or_default();
            self.find.key = key;
        }
        let hits = self.find.hits.clone();
        let id = egui::Id::unique(("texteditor", d.id));
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                for e in &mut i.events {
                    if matches!(e, egui::Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if modifiers.is_none()) {
                        *e = egui::Event::Text("  ".into());
                    }
                }
            });
        }
        let font = theme::mono(13.0);
        let mut layout = |ui: &Ui, s: &dyn egui::TextBuffer, _: f32| {
            let s = s.as_str();
            let f = |bg| TextFormat { font_id: font.clone(), color: P.text, background: bg, line_height: Some(19.0), ..Default::default() };
            let mut j = LayoutJob::default();
            j.wrap.max_width = f32::INFINITY;
            let mut at = 0;
            // the text may have changed since the search
            for h in hits.iter().take(3000).filter(|h| s.is_char_boundary(h.start.min(s.len())) && s.is_char_boundary(h.end.min(s.len())) && h.end <= s.len()) {
                j.append(&s[at..h.start], 0.0, f(Color32::TRANSPARENT));
                j.append(&s[h.clone()], 0.0, f(P.corona.gamma_multiply(0.35)));
                at = h.end;
            }
            j.append(&s[at..], 0.0, f(Color32::TRANSPARENT));
            ui.fonts_mut(|f| f.layout_job(j))
        };
        let height = if running { 330.0 } else { 520.0 };
        egui::Frame::new().fill(P.bg).stroke(egui::Stroke::new(1.0, P.line)).corner_radius(10).inner_margin(8).show(ui, |ui| {
            egui::ScrollArea::both().id_salt(("scroll", d.id)).max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let lines = d.text.matches('\n').count() + 1;
                    let digits = lines.to_string().len();
                    let w = 9.0 * digits as f32 + 6.0;
                    let (gutter, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover());
                    let o = egui::TextEdit::multiline(&mut d.text).id(id).font(font.clone()).lock_focus(true).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(f32::INFINITY).min_size(egui::vec2(ui.available_width(), height - 8.0)).layouter(&mut layout).show(ui);
                    o.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t.t("text.title")));
                    // only the numbers on screen
                    let clip = ui.clip_rect();
                    let first = ((clip.top() - o.galley_pos.y) / 19.0).floor().max(0.0) as usize;
                    let last = (((clip.bottom() - o.galley_pos.y) / 19.0).ceil().max(0.0) as usize).min(lines);
                    for n in first..last {
                        ui.painter().text(egui::pos2(gutter.right(), o.galley_pos.y + 19.0 * n as f32 + 2.0), egui::Align2::RIGHT_TOP, n + 1, theme::mono(12.0), P.faint);
                    }
                    if let Some(c) = o.cursor_range {
                        self.cursor = c.primary.index.max(c.secondary.index).into();
                    }
                    if let Some(r) = self.go_to.take() {
                        let mut s = o.state;
                        let range = CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end));
                        self.cursor = r.end;
                        s.cursor.set_char_range(Some(range));
                        s.store(ui.ctx(), id);
                        let at = o.galley.pos_from_cursor(CCursor::new(r.start)).translate(o.galley_pos.to_vec2());
                        ui.scroll_to_rect(at.expand(40.0), None);
                        ui.ctx().request_repaint();
                    }
                });
            });
        });
    }

    fn runner(&mut self, ui: &mut Ui, t: &I18n, i: usize) {
        let mine = self.of == self.docs[self.now].id;
        ui.horizontal_top(|ui| {
            let w = ui.available_width();
            ui.vertical(|ui| {
                ui.set_width(w * 0.32);
                let l = ui.label(RichText::new(t.t("textx.stdin")).size(12.0).color(P.muted));
                egui::ScrollArea::vertical().id_salt("stdin").max_height(120.0).show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.stdin).font(theme::mono(12.5)).hint_text(t.t("textx.stdinPh")).desired_rows(6).desired_width(f32::INFINITY)).labelled_by(l.id));
            });
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.t("textx.output")).size(12.0).color(P.muted));
                    if self.running.running() && mine {
                        dh_core::ui::spinner(ui);
                    } else if self.running.running() {
                        ui.label(RichText::new(t.tx("O programa de outra aba está rodando.", "The program of another tab is running.")).size(12.0).color(P.muted));
                    }
                    if let Some((lang, end, took)) = self.ran.as_ref().filter(|_| mine) {
                        let ms = took.as_millis().to_string();
                        let (c, s) = match end {
                            End::Exit(0) => (P.ok, t.t("textx.ok").replace("{ms}", &ms)),
                            End::Exit(c) => (P.bad, t.t("textx.exit").replace("{c}", &c.to_string()).replace("{ms}", &ms)),
                            End::Compile => (P.bad, t.t("textx.compileError").into()),
                            End::Cancelled => (P.muted, t.t("textx.cancelled").into()),
                            End::Timeout => (P.warn, t.t("textx.timeout").replace("{n}", &self.limit.to_string())),
                            End::Error(e) => (P.bad, e.clone()),
                        };
                        if *lang == i {
                            ui.label(RichText::new(s).size(12.0).color(c));
                        }
                    }
                });
                egui::Frame::new().fill(P.bg).stroke(egui::Stroke::new(1.0, P.line)).corner_radius(8).inner_margin(8).show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), 104.0));
                    egui::ScrollArea::vertical().id_salt("out").max_height(180.0).stick_to_bottom(true).show(ui, |ui| {
                        let mut none = true;
                        for (n, c) in [(0, P.text), (1, P.bad)].into_iter().filter(|_| mine) {
                            let s = String::from_utf8_lossy(&self.live[n].lock().unwrap_or_else(|e| e.into_inner())).into_owned();
                            if !s.is_empty() {
                                none = false;
                                ui.add(egui::Label::new(RichText::new(s).font(theme::mono(12.5)).color(c)).selectable(true).wrap());
                            }
                        }
                        if none && !(mine && (self.running.running() || self.ran.is_some())) {
                            ui::help(ui, t.t("textx.outputPh"));
                        }
                    });
                });
            });
        });
    }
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
        if !std::mem::replace(&mut self.loaded, true) {
            for mut d in if self.demo { vec![] } else { dh_core::settings::load::<Vec<Doc>>("texteditor") } {
                d.id = 0;
                self.add(d);
            }
            self.looking.start(ui.ctx(), coderun::runtimes);
        }
        if let Some(Ok(r)) = self.looking.poll() {
            self.exes = Some(r);
        }
        if let Some(r) = self.running.poll() {
            let (e, d) = r.unwrap_or((End::Error("?".into()), Duration::ZERO));
            self.ran = self.docs.iter().find(|x| x.id == self.of).and_then(Doc::lang).map(|i| (i, e, d));
        }
        if self.running.running() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        for f in ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)) {
            self.open(f.path(), t);
        }
        let (mut save, mut save_as) = ui.input_mut(save_keys);
        let ctrl = |ui: &mut Ui, k| ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, k));
        let (mut open, mut new) = (ctrl(ui, Key::O), ctrl(ui, Key::N));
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

        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 460.0);
                ui::title(ui, t.t("text.title"), t.t("textx.subtitle"));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                save |= ui::primary(ui, t.t("text.save"), self.docs[self.now].dirty() || self.docs[self.now].path.is_none()).on_hover_text("Ctrl+S").clicked();
                save_as |= ui::button(ui, t.tx("Salvar como", "Save as"), true).on_hover_text("Ctrl+Shift+S").clicked();
                open |= ui::button(ui, t.t("text.open"), true).on_hover_text("Ctrl+O").clicked();
                new |= ui::button(ui, t.t("text.new"), true).on_hover_text("Ctrl+N").clicked();
                let on = self.find.open;
                if ui.add(egui::Button::new(t.tx("Localizar", "Find")).selected(on).min_size(egui::vec2(0.0, 30.0))).on_hover_text("Ctrl+F").clicked() {
                    (self.find.open, self.find.focus) = (!on, !on);
                }
            });
        });
        if new {
            self.add(Doc::default());
        }
        if open {
            let all: Vec<&str> = TEXT.iter().chain(LANGUAGES.iter().flat_map(|l| l.exts)).copied().collect();
            for f in rfd::FileDialog::new().set_title(t.t("text.openTitle")).add_filter(t.t("textx.filter.all"), &all).add_filter(t.t("textx.filter.any"), &["*"]).pick_files().unwrap_or_default() {
                self.open(&f, t);
            }
        }
        let of = self.docs[self.now].id;

        // tabs
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for i in 0..self.docs.len() {
                let d = &self.docs[i];
                let label = format!("{}{}", if d.dirty() { "● " } else { "" }, d.title(t));
                let on = i == self.now;
                let r = ui.add(egui::Button::new(RichText::new(label).color(if on { P.strong } else { P.soft })).fill(if on { P.raised } else { Color32::TRANSPARENT }));
                let r = if let Some(p) = &d.path { r.on_hover_text(p.display().to_string()) } else { r };
                if r.clicked() && !on {
                    self.now = i;
                }
                let close = t.tx("Fechar aba", "Close tab");
                let x = ui.add(egui::Button::image(ui::icon_image("X", 11.0, P.muted)).frame(false)).on_hover_text(close);
                x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, close));
                if x.clicked() || r.middle_clicked() {
                    self.ask = Some(Ask::Close(i));
                }
                ui.add_space(6.0);
            }
        });
        if let Some((e, _)) = &self.unkept {
            ui::notice(ui, P.bad, &format!("{} {e}", t.tx("O texto não salvo não pôde ser guardado e se perde se o DarkHub fechar. Salve-o em um arquivo.", "The unsaved text could not be kept and is lost if DarkHub closes. Save it to a file.")));
        }
        if let Some((c, s)) = &self.said {
            ui::notice(ui, *c, s);
        }

        // language and run
        ui.horizontal_wrapped(|ui| {
            let d = &mut self.docs[self.now];
            let now = d.lang();
            let missing = |i: usize| self.exes.as_ref().is_some_and(|e| e[i].is_none());
            dh_core::ui::combo("lang").selected_text(now.map_or(t.t("textx.plain"), |i| LANGUAGES[i].label)).width(170.0).show_ui(ui, |ui| {
                dh_core::ui::choice(ui, &mut d.lang, None, t.t("textx.plain"));
                for (i, l) in LANGUAGES.iter().enumerate() {
                    let s = if missing(i) { format!("{} ({})", l.label, t.t("textx.notInstalled")) } else { l.label.into() };
                    dh_core::ui::choice(ui, &mut d.lang, Some(l.id.into()), s);
                }
            }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t.t("textx.language")));
            let Some(i) = d.lang() else { return };
            let empty = d.text.trim().is_empty();
            dh_core::ui::combo("ex").selected_text(t.t("textx.examples")).show_ui(ui, |ui| {
                for (n, k) in ["textx.ex.hello", "textx.ex.input", "textx.ex.loop"].into_iter().enumerate() {
                    if dh_core::ui::pick(ui, false, t.t(k)).clicked() {
                        self.ask = Some(Ask::Example(n));
                    }
                }
            }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t.t("textx.examples")));
            if self.running.running() {
                if ui::danger(ui, t.t("textx.stop"), true).clicked() {
                    self.cancel.store(true, Relaxed);
                }
            } else if ui::button(ui, t.t("textx.run"), !empty && self.exes.is_some() && !missing(i)).on_hover_text("Ctrl+Enter / F5").clicked() {
                go = true;
            }
            let l = ui.label(t.t("textx.limit"));
            ui.add(egui::DragValue::new(&mut self.limit).range(1..=120).suffix(" s")).labelled_by(l.id);
            if missing(i) {
                if dh_core::sys::elevated() {
                    ui.label(RichText::new(t.tx("Como administrador, o DarkHub não roda programas do PATH. Abra sem administrador para executar.", "As administrator, DarkHub does not run programs from PATH. Open it without administrator to run code.")).size(12.0).color(P.warn));
                } else {
                    ui.label(RichText::new(t.t("textx.install")).size(12.0).color(P.warn));
                    ui.add(egui::Label::new(RichText::new(LANGUAGES[i].install).font(theme::mono(12.0))).selectable(true));
                }
                if ui.add_enabled(!self.looking.running(), egui::Button::new(t.t("textx.recheck"))).clicked() {
                    self.looking.start(ui.ctx(), coderun::runtimes);
                }
            }
        });
        if self.find.open {
            self.find_bar(ui, t);
        }
        self.editor(ui, t);
        // after the editor: the last letters may arrive in the same frame as the shortcut
        if (save || save_as) && self.docs[self.now].id == of {
            self.save(t, save_as, false);
        }
        if go {
            self.run(ui.ctx());
        }

        // footer: where, how it is saved, how big
        ui.horizontal_wrapped(|ui| {
            let d = &mut self.docs[self.now];
            let label = |e: &[(Encoding, &'static str)], v: Encoding| e.iter().find(|x| x.0 == v).map_or("", |x| x.1);
            dh_core::ui::combo("enc").selected_text(label(&ENCODINGS, d.encoding)).width(110.0).show_ui(ui, |ui| {
                for (e, s) in ENCODINGS {
                    dh_core::ui::choice(ui, &mut d.encoding, e, s);
                }
            }).response.on_hover_text(t.tx("Codificação usada ao salvar", "Encoding used when saving")).widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t.tx("Codificação usada ao salvar", "Encoding used when saving")));
            dh_core::ui::combo("eol").selected_text(EOLS.iter().find(|x| x.0 == d.eol).map_or("", |x| x.1)).width(60.0).show_ui(ui, |ui| {
                for (e, s) in EOLS {
                    dh_core::ui::choice(ui, &mut d.eol, e, s);
                }
            }).response.on_hover_text(t.tx("Final de linha usado ao salvar", "Line ending used when saving")).widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t.tx("Final de linha usado ao salvar", "Line ending used when saving")));
            let lines = if d.text.is_empty() { 0 } else { d.text.matches('\n').count() + 1 };
            ui::help(ui, &format!("{} {}, {} {}", t.num(lines as f64, 0), t.t("text.lines"), t.num(d.text.chars().count() as f64, 0), t.t("text.chars")));
            if let Some(p) = &d.path {
                ui.label(RichText::new(p.display().to_string()).font(theme::mono(11.5)).color(P.faint));
            }
        });
        if let Some(i) = self.docs[self.now].lang() {
            self.runner(ui, t, i);
        }

        let answer = match &self.ask {
            None => None,
            Some(Ask::Close(i)) if !self.docs[*i].dirty() => Some(true),
            Some(Ask::Example(_)) if self.docs[self.now].text.trim().is_empty() || self.docs[self.now].lang().is_some_and(|i| examples::untouched(i, &self.docs[self.now].text)) => Some(true),
            Some(Ask::Close(i)) => ui::confirm(ui.ctx(), t, "te-close", t.t("textx.discardConfirm"), &self.docs[*i].title(t), t.tx("Descartar", "Discard")),
            Some(Ask::Example(_)) => ui::confirm(ui.ctx(), t, "te-ex", t.t("textx.replaceConfirm"), t.tx("Ctrl+Z no texto traz o anterior de volta.", "Ctrl+Z in the text brings the previous one back."), t.tx("Substituir", "Replace")),
            Some(Ask::Overwrite) => ui::confirm(ui.ctx(), t, "te-over", t.tx("O arquivo mudou no disco", "The file changed on disk"), t.tx("Outro programa alterou este arquivo depois que ele foi aberto aqui. Salvar agora apaga essa alteração.", "Another program changed this file after it was opened here. Saving now erases that change."), t.tx("Salvar mesmo assim", "Save anyway")),
        };
        if let Some(yes) = answer {
            match (self.ask.take(), yes) {
                (Some(Ask::Close(i)), true) => self.close(i),
                (Some(Ask::Example(n)), true) => self.example(n, t.lang == Lang::En),
                (Some(Ask::Overwrite), true) => self.save(t, false, true),
                _ => {}
            }
        }
        self.keep(&ui.ctx().clone());
    }
    fn hidden(&mut self, _cx: &mut Cx) {
        self.keep_now();
    }
    fn open_tab(&mut self, tab: &str) {
        self.demo = true;
        self.docs[0].lang = LANGUAGES.iter().find(|l| l.id == tab).map(|l| l.id.into());
        self.example(1, false);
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

    #[test]
    fn open_edit_save_keeps_the_bytes() {
        let t = I18n::new(Lang::Pt);
        let d = Temp::new().unwrap();
        let f = d.0.join("a.bat");
        std::fs::write(&f, b"echo a\xe7\xe3o\r\n").unwrap();
        let mut p = Page::default();
        p.open(&f, &t);
        p.open(&f, &t);
        assert_eq!((p.docs.len(), p.docs[0].lang(), p.docs[0].dirty()), (1, Some(9), false));
        p.docs[0].text.push_str("pause\n");
        assert!(p.docs[0].dirty());
        p.save(&t, false, false);
        assert_eq!(std::fs::read(&f).unwrap(), b"echo a\xe7\xe3o\r\npause\r\n");
        assert!(!p.docs[0].dirty());
        // not representable: refused, the file stays
        p.docs[0].text.push('日');
        p.save(&t, false, false);
        assert!(p.docs[0].dirty() && std::fs::read(&f).unwrap().len() == 18);
        // changed by another program: asks
        p.docs[0].text.pop();
        p.docs[0].text.push('x');
        p.docs[0].modified = Some(SystemTime::UNIX_EPOCH);
        p.save(&t, false, false);
        assert!(matches!(p.ask, Some(Ask::Overwrite)));
        p.save(&t, false, true);
        assert!(std::fs::read(&f).unwrap().ends_with(b"\r\nx"));
        p.close(0);
        assert!(p.docs.len() == 1 && p.docs[0].text.is_empty());
    }
    #[test]
    fn save_takes_letters_typed_in_the_same_frame() {
        let d = Temp::new().unwrap();
        let f = d.0.join("a.txt");
        std::fs::write(&f, "abc").unwrap();
        let mut p = Page::default();
        p.demo = true;
        p.open(&f, &I18n::new(Lang::Pt));
        let id = egui::Id::unique(("texteditor", p.docs[p.now].id));
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(2);
        h.ctx.memory_mut(|m| m.request_focus(id));
        h.run_steps(2);
        let ctrl = egui::Modifiers::CTRL;
        h.input_mut().events.extend([
            egui::Event::Text("x".into()),
            egui::Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl },
        ]);
        h.run_steps(2);
        assert_eq!(std::fs::read_to_string(&f).unwrap().len(), 4);
        assert!(!h.state().docs[h.state().now].dirty());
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
        let mut p = Page::default();
        p.docs[0].text = "a".into();
        let (list, h) = unsaved(&p.docs);
        assert!(list.len() == 1 && h != p.kept);
        let asks = || dh_core::proc::busy().iter().any(|b| b.1.contains("Text Editor"));
        p.stored(h, true, Err("in use".into()));
        assert!(asks() && p.kept != h);
        p.stored(h, true, Ok(()));
        assert!(!asks() && p.kept == h);
        // nothing unsaved is nothing to lose
        p.stored(1, false, Err("in use".into()));
        assert!(!asks());
    }
    /// Pictures' mode: nothing of the user is read or written, and no dialog opens.
    #[test]
    fn output_stays_in_its_tab() {
        use egui_kittest::kittest::Queryable;
        let mut p = Page::default();
        p.demo = true;
        p.docs[0].lang = Some("python".into());
        p.add(Doc { lang: Some("python".into()), text: "x".into(), ..Default::default() });
        p.add(Doc { lang: Some("python".into()), text: "y".into(), ..Default::default() });
        p.of = p.docs[p.now].id;
        p.ran = Some((1, End::Exit(0), Duration::from_millis(5)));
        p.live[0].lock().unwrap().extend(b"saida da aba y");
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
        p.find.hits = vec![0..4, 8..12];
        p.step(false);
        assert_eq!(p.go_to, Some(0..2));
        p.cursor = 2;
        p.step(false);
        assert_eq!(p.go_to, Some(6..8));
        p.step(true);
        assert_eq!(p.go_to, Some(6..8));
    }
}
