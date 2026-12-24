//! Metadata editor screen: every tag, the fields that can be written safely, the file on the disk and its first bytes.
use crate::kind::{self, Family};
use crate::meta::{self, Cover, Disk, Edit, Fail, Info, Saved, Shape, Writer};
use crate::tool;
use dh_core::{Cx, i18n::I18n, theme::{self, P}, ui::{self, Job}};
use eframe::egui::{self, RichText, Ui};
use dh_core::proc::Busy;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Tags,
    File,
    Hex,
}
#[derive(Clone, PartialEq)]
struct OnDisk {
    dates: [String; 3],
    read_only: bool,
    hidden: bool,
}
impl OnDisk {
    fn of(d: &Disk) -> Self {
        Self { dates: [d.created, d.modified, d.accessed].map(meta::show_date), read_only: d.read_only, hidden: d.hidden }
    }
}
struct Open {
    info: Info,
    values: Vec<String>,
    edit: Edit,
    disk: OnDisk,
}
impl Open {
    fn new(info: Info) -> Self {
        Self { values: info.values.clone(), edit: Edit::default(), disk: OnDisk::of(&info.disk), info }
    }
    /// What the user changed, ready to be written.
    fn pending(&self) -> Edit {
        let mut e = self.edit.clone();
        for ((f, now), was) in self.info.plan.fields.iter().zip(&self.values).zip(&self.info.values) {
            if now.trim() != was.trim() {
                e.fields.insert(f.key.into(), now.clone());
            }
        }
        e
    }
}

pub struct Page {
    open: Option<Open>,
    read: Job<Result<Info, String>>,
    /// Opening it would lose what was typed: waiting for the answer.
    next: Option<PathBuf>,
    tab: Tab,
    filter: String,
    copy: bool,
    backup: bool,
    keep_dates: bool,
    save: Job<Result<Saved, Fail>>,
    saved: Option<Result<Saved, Fail>>,
    batch: Job<Vec<(PathBuf, Option<Fail>)>>,
    batched: Vec<(PathBuf, Option<Fail>)>,
    /// Files of the batch already done, and how many there are.
    count: (Arc<AtomicUsize>, usize),
    stop: Arc<AtomicBool>,
    error: Option<String>,
    done: Option<String>,
    remove: Option<String>,
}
impl Default for Page {
    fn default() -> Self {
        Self { open: None, read: Job::default(), next: None, tab: Tab::Tags, filter: String::new(), copy: true, backup: true, keep_dates: false, save: Job::default(), saved: None, batch: Job::default(), batched: vec![], count: Default::default(), stop: Arc::default(), error: None, done: None, remove: None }
    }
}

impl Drop for Page {
    /// Closing in the middle: the program that writes ends and the unfinished file goes, instead of staying beside the user's.
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        for _ in 0..150 {
            let _ = (self.save.poll(), self.batch.poll());
            if !self.save.running() && !self.batch.running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn why(t: &I18n, f: &Fail) -> String {
    match f {
        Fail::Cancelled => t.tx("Cancelado.", "Cancelled.").into(),
        Fail::Dates(e) => format!("{} {e}", t.tx("Gravado, mas as datas do arquivo não puderam ser mantidas:", "Saved, but the file dates could not be kept:")),
        Fail::ReadOnly => t.t("metax.readOnlyFormat").into(),
        Fail::Date(v) => format!("{}: {v}", t.tx("Data inválida. Use AAAA-MM-DD HH:MM:SS", "Invalid date. Use YYYY-MM-DD HH:MM:SS")),
        Fail::Track(v) => format!("{}: {v}", t.tx("A faixa precisa ser um número, como 3 ou 3/12", "The track must be a number, such as 3 or 3/12")),
        Fail::CoverType => t.tx("A capa precisa ser JPEG ou PNG.", "The cover must be a JPEG or a PNG.").into(),
        Fail::Differs(c) => t.t("metax.verifyFailed").replace("{n}", &c.iter().filter(|c| !c.ok).count().to_string()),
        Fail::Other(e) => e.clone(),
    }
}
fn label(t: &I18n, key: &str) -> String {
    let k = format!("metax.field.{key}");
    let v = t.t(&k);
    if v == k { key.into() } else { v.into() }
}
fn checks(ui: &mut Ui, t: &I18n, c: &[meta::Check]) {
    for c in c {
        ui.horizontal(|ui| {
            ui::icon(ui, if c.ok { "Check" } else { "X" }, 13.0, if c.ok { P.ok } else { P.bad });
            ui.label(RichText::new(label(t, &c.field)).color(P.soft));
            let short = |s: &str| if s.is_empty() { t.t("metax.removed").to_string() } else { s.chars().take(90).collect() };
            ui.label(if c.ok { short(&c.want) } else { format!("{} / {}", short(&c.want), short(&c.got)) });
        });
    }
}
fn saving() -> Busy {
    Busy::new("a gravação de metadados", "saving metadata")
}
/// The same changes in many files, each as a copy or over itself as chosen. A tag of one file means nothing in another: only the fields go.
fn apply(files: Vec<PathBuf>, e: &Edit, copy: bool, done: &AtomicUsize, stop: &AtomicBool) -> Vec<(PathBuf, Option<Fail>)> {
    let mut taken = vec![];
    files.into_iter().map(|f| {
        if stop.load(Relaxed) {
            return (f, Some(Fail::Cancelled));
        }
        let mut e = e.clone();
        e.raw.clear();
        if copy {
            e.out = Some(tool::free_name(f.parent().unwrap_or(Path::new("")), &format!("{}_edited", tool::stem(&f)), &tool::ext(&f), &mut taken));
        }
        let r = meta::write(&f, &e, stop);
        let fail = match r {
            Ok(s) if s.checks.is_empty() => Some(Fail::Other(String::new())),
            Ok(s) => s.dates.map(Fail::Dates),
            Err(e) => Some(e),
        };
        done.fetch_add(1, Relaxed);
        (f, fail)
    }).collect()
}

impl Page {
    fn ask(&mut self, p: PathBuf, ctx: &egui::Context) {
        if self.open.as_ref().is_some_and(|o| o.pending().changes() > 0) {
            self.next = Some(p);
        } else {
            self.load(p, ctx);
        }
    }
    fn load(&mut self, p: PathBuf, ctx: &egui::Context) {
        (self.error, self.done, self.saved) = (None, None, None);
        self.batched.clear();
        self.read.start(ctx, move || meta::read(&p));
    }

    fn fields(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(o) = &mut self.open else { return };
        let plan = o.info.plan;
        let wide = ui.available_width() - 4.0;
        for (f, v) in plan.fields.iter().zip(&mut o.values) {
            let hint = match f.shape {
                Shape::List => t.t("metax.listHint"),
                Shape::Date => t.tx("AAAA-MM-DD HH:MM:SS", "YYYY-MM-DD HH:MM:SS"),
                _ => "",
            };
            let l = ui.label(RichText::new(label(t, f.key)).size(12.0).color(P.soft));
            let e = if f.shape == Shape::Long { egui::TextEdit::multiline(v).desired_rows(2) } else { egui::TextEdit::singleline(v) };
            ui.add_enabled(!o.edit.strip, e.hint_text(hint).desired_width(wide).margin(6)).labelled_by(l.id);
        }
        if plan.cover {
            ui.add_space(4.0);
            ui.label(RichText::new(t.t("metax.cover")).size(12.0).color(P.soft));
            ui.horizontal(|ui| {
                match (&o.edit.cover, &o.info.cover) {
                    (Cover::Remove, _) => drop(ui.label(t.t("metax.coverWillRemove"))),
                    (Cover::New(p), _) => drop(ui.label(tool::name(p))),
                    (_, Some((b, true))) => drop(ui.add(egui::Image::from_bytes(format!("bytes://cover-{}", o.info.path.display()), b.clone()).max_size(egui::vec2(96.0, 96.0)).corner_radius(6))),
                    (_, Some((b, false))) => drop(ui.label(t.bytes(b.len() as f64))),
                    _ => drop(ui.label(RichText::new(t.t("metax.coverNone")).color(P.muted))),
                }
                if ui::button(ui, t.t("metax.coverReplace"), !o.edit.strip).clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title(t.t("metax.coverPick")).add_filter("JPEG / PNG", &["jpg", "jpeg", "png"]).pick_file() {
                        o.edit.cover = Cover::New(p);
                    }
                }
                if o.edit.cover != Cover::Keep {
                    if ui::button(ui, t.t("metax.undo"), true).clicked() {
                        o.edit.cover = Cover::Keep;
                    }
                } else if o.info.cover.is_some() && ui::button(ui, t.t("metax.coverRemove"), true).clicked() {
                    o.edit.cover = Cover::Remove;
                }
            });
        }
        if !o.info.extra.is_empty() {
            ui.add_space(6.0);
            ui::facts(ui, "meta-extra", &o.info.extra);
        }
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(o) = &mut self.open else { return };
        dh_core::ui::check(ui, &mut o.edit.strip, t.t("metax.strip"));
        if o.edit.strip && o.info.kind.ty.family == Family::Pdf {
            ui::notice(ui, P.warn, t.t("metax.stripPdfNote"));
        }
        if o.edit.strip && o.info.kind.ty.family == Family::Image {
            ui::notice(ui, P.warn, t.tx("Em imagens, a rotação e o perfil de cor ficam. Em RAW, a marca e o modelo da câmera também: sem eles os programas não abrem a foto. Em TIFF, podem sobrar dados técnicos da imagem.", "In images, the rotation and the colour profile stay. In RAW, so do the camera make and model: without them programs cannot open the photo. In TIFF, technical data of the image may remain."));
        }
        if o.info.plan.gps && o.info.gps > 0 {
            ui.add_enabled(!o.edit.strip, dh_core::ui::Check::new(&mut o.edit.no_gps, format!("{} ({})", t.t("metax.removeGps"), o.info.gps)));
        }
        dh_core::ui::check(ui, &mut self.copy, t.t("metax.saveAsCopy"));
        ui.add_enabled(!self.copy, dh_core::ui::Check::new(&mut self.backup, t.t("metax.keepBak")));
        dh_core::ui::check(ui, &mut self.keep_dates, t.t("metax.preserveDates"));
        let mut e = o.pending();
        let n = e.changes();
        (e.backup, e.keep_dates) = (self.backup && !self.copy, self.keep_dates);
        let src = o.info.path.clone();
        let strip = o.edit.strip;
        let busy = self.save.running() || self.batch.running();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let text = format!("{}{}", t.t(if strip { "metax.saveStrip" } else { "metax.save" }), if n > 0 { format!(" ({n})") } else { String::new() });
            if ui::primary(ui, &text, n > 0 && !busy).clicked() {
                let mut go = true;
                if self.copy {
                    let ext = tool::ext(&src);
                    let mut d = rfd::FileDialog::new().set_title(t.t("metax.saveCopyTitle")).set_file_name(format!("{}_edited.{ext}", tool::stem(&src)));
                    if let Some(p) = src.parent() {
                        d = d.set_directory(p);
                    }
                    e.out = d.save_file();
                    // choosing the same file is what the other option is for
                    if e.out.as_ref().is_some_and(|p| std::fs::canonicalize(p).ok().zip(std::fs::canonicalize(&src).ok()).is_some_and(|(a, b)| a == b)) {
                        e.out = None;
                        e.backup = true;
                    } else {
                        go = e.out.is_some();
                    }
                }
                if go {
                    (self.saved, self.error, self.done) = (None, None, None);
                    self.stop = Arc::default();
                    let stop = self.stop.clone();
                    self.save.start(ui.ctx(), move || {
                        let _busy = saving();
                        meta::write(&src, &e, &stop)
                    });
                }
            } else if ui::button(ui, t.t("metax.batch"), n > o.edit.raw.len() && !busy).clicked() {
                if let Some(f) = rfd::FileDialog::new().set_title(t.t("metax.batchTitle")).pick_files() {
                    let copy = self.copy;
                    self.batched.clear();
                    self.count = (Arc::default(), f.len());
                    self.stop = Arc::default();
                    let (done, stop) = (self.count.0.clone(), self.stop.clone());
                    self.batch.start(ui.ctx(), move || {
                        let _busy = saving();
                        apply(f, &e, copy, &done, &stop)
                    });
                }
            }
            if busy {
                dh_core::ui::spinner(ui);
                let stopping = self.stop.load(Relaxed);
                if ui::button(ui, t.tx("Cancelar", "Cancel"), !stopping).clicked() {
                    self.stop.store(true, Relaxed);
                }
                if self.batch.running() {
                    ui::help(ui, &format!("{} / {}", self.count.0.load(Relaxed), self.count.1));
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
            }
        });
    }

    fn results(&mut self, ui: &mut Ui, t: &I18n) {
        match &self.saved {
            Some(Ok(s)) if s.checks.is_empty() => ui::notice(ui, P.warn, t.t("metax.nothingChanged")),
            Some(Ok(s)) => {
                ui::notice(ui, P.ok, &format!("{}: {}. {}", t.t("metax.saved"), s.path.display(), t.t("metax.verifyOk").replace("{n}", &s.checks.len().to_string())));
                if let Some(e) = &s.dates {
                    ui::notice(ui, P.warn, &why(t, &Fail::Dates(e.clone())));
                }
                if let Some(b) = &s.backup {
                    ui::help(ui, &format!("{}: {}", t.t("metax.backupAt"), b.display()));
                }
                ui.horizontal(|ui| {
                    if ui::button(ui, t.t("youtube.showInFolder"), true).clicked() {
                        dh_core::sys::show_in_folder(&s.path);
                    }
                });
                dh_core::ui::fold(t.t("metax.verification")).id_salt("meta-ok").show(ui, |ui| checks(ui, t, &s.checks));
            }
            Some(Err(f)) => {
                ui::notice(ui, P.bad, &format!("{}. {}", t.t("metax.saveFailed"), why(t, f)));
                if let Fail::Differs(c) = f {
                    checks(ui, t, c);
                }
            }
            None => {}
        }
        if let Some(Ok(Saved { skipped, .. })) = &self.saved {
            if !skipped.is_empty() {
                ui::help(ui, &format!("{}: {}", t.t("metax.skipped"), skipped.iter().map(|s| label(t, s)).collect::<Vec<_>>().join(", ")));
            }
        }
        if !self.batched.is_empty() {
            let cancelled = self.batched.iter().filter(|x| x.1 == Some(Fail::Cancelled)).count();
            let bad: Vec<_> = self.batched.iter().filter_map(|(p, f)| Some((p, f.as_ref().filter(|f| **f != Fail::Cancelled)?))).collect();
            let written = self.batched.iter().filter(|x| matches!(x.1, None | Some(Fail::Dates(_)))).count();
            let n = self.batched.len();
            ui::notice(ui, if bad.is_empty() && cancelled == 0 { P.ok } else { P.warn }, &t.t("metax.batchDone").replace("{ok}", &written.to_string()).replace("{n}", &n.to_string()));
            if cancelled > 0 {
                ui::help(ui, &format!("{cancelled} {}", t.tx("não alterados: cancelado.", "not changed: cancelled.")));
            }
            for (p, f) in bad {
                let w = why(t, f);
                ui::help(ui, &format!("{}: {}", tool::name(p), if w.is_empty() { t.t("metax.nothingChanged") } else { &w }));
            }
        }
    }

    fn tags(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(o) = &mut self.open else { return };
        let q = self.filter.to_lowercase();
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t.t("metax.filterTags")).desired_width(f32::INFINITY).margin(6)).widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t.t("metax.filterTags")));
        let count: usize = o.info.groups.iter().map(|g| g.1.len()).sum();
        ui::help(ui, &format!("{count} {} · {} {}", t.t("metax.tagsUnit"), o.info.groups.len(), t.t("metax.groupsUnit")));
        let mut any = false;
        egui::ScrollArea::vertical().id_salt("meta-tags").max_height(520.0).auto_shrink([false, true]).show(ui, |ui| {
            for (g, tags) in &o.info.groups {
                let list: Vec<_> = tags.iter().filter(|x| q.is_empty() || x.key.to_lowercase().contains(&q) || x.value.to_lowercase().contains(&q)).collect();
                if list.is_empty() {
                    continue;
                }
                any = true;
                dh_core::ui::fold(format!("{g} ({})", list.len())).id_salt(g).default_open(true).show(ui, |ui| {
                    egui::Grid::new(g).num_columns(2).min_col_width(130.0).spacing([12.0, 4.0]).show(ui, |ui| {
                        for x in list {
                            let l = ui.label(RichText::new(x.key.rsplit(':').next().unwrap_or("")).size(12.0).color(P.muted));
                            if x.writable {
                                let mut v = o.edit.raw.get(&x.key).unwrap_or(&x.value).clone();
                                if ui.add_enabled(!o.edit.strip, egui::TextEdit::singleline(&mut v).font(theme::mono(12.0)).desired_width(ui.available_width() - 8.0).margin(4)).labelled_by(l.id).changed() {
                                    if v == x.value { o.edit.raw.remove(&x.key) } else { o.edit.raw.insert(x.key.clone(), v) };
                                }
                            } else {
                                ui.add(egui::Label::new(RichText::new(&x.value).font(theme::mono(12.0)).color(P.text)).wrap());
                            }
                            ui.end_row();
                        }
                    });
                });
            }
        });
        if !any {
            ui::help(ui, t.t("metax.noTagMatch"));
        }
    }

    fn file(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(o) = &mut self.open else { return };
        let was = OnDisk::of(&o.info.disk);
        let path = o.info.path.clone();
        ui::section(ui, t.t("metax.fsTimes"));
        ui::help(ui, t.t("metax.fsHint"));
        let mut valid = true;
        egui::Grid::new("meta-fs").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            for (k, v) in ["metax.created", "metax.modified", "metax.accessed"].iter().zip(&mut o.disk.dates) {
                let l = ui.label(t.t(k));
                let ok = meta::disk_date(v).is_some();
                valid &= ok;
                ui.add(egui::TextEdit::singleline(v).desired_width(190.0).margin(6).text_color(if ok { P.text } else { P.bad })).labelled_by(l.id);
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            dh_core::ui::check(ui, &mut o.disk.read_only, t.t("metax.attrReadOnly"));
            dh_core::ui::check(ui, &mut o.disk.hidden, t.t("metax.attrHidden"));
            if o.info.disk.system {
                ui.label(t.t("metax.attrSystem"));
            }
        });
        let mut again = false;
        if ui::button(ui, t.t("metax.applyFsProps"), valid && o.disk != was).clicked() {
            let date = |i: usize| (o.disk.dates[i] != was.dates[i]).then(|| meta::disk_date(&o.disk.dates[i])).flatten();
            match meta::set_disk(&path, date(0), date(1), date(2), (o.disk.read_only != was.read_only).then_some(o.disk.read_only), (o.disk.hidden != was.hidden).then_some(o.disk.hidden)) {
                Ok(()) => self.done = Some(t.t("metax.fsApplied").into()),
                Err(e) => self.error = Some(e),
            }
            again = true;
        }
        ui.add_space(10.0);
        ui::section(ui, t.t("metax.zoneTitle"));
        match &o.info.disk.zone {
            None => drop(ui::help(ui, t.t("metax.zoneNone"))),
            Some((z, host, page)) => {
                let zone = if *z < 5 { t.t(&format!("metax.zone{z}")).to_string() } else { "--".into() };
                let mut rows = vec![(t.t("metax.zoneLabel").to_string(), zone)];
                rows.extend([("metax.zoneHost", host), ("metax.zoneReferrer", page)].into_iter().filter(|x| !x.1.is_empty()).map(|(k, v)| (t.t(k).to_string(), v.clone())));
                ui::facts(ui, "meta-zone", &rows);
                if ui::button(ui, t.t("metax.zoneRemove"), true).clicked() {
                    self.remove = Some("Zone.Identifier".into());
                }
            }
        }
        ui.add_space(10.0);
        ui::section(ui, t.t("metax.streamsTitle"));
        match &o.info.disk.streams {
            None => drop(ui::help(ui, t.t("metax.streamsUnsupported"))),
            Some(s) if s.is_empty() => drop(ui::help(ui, t.t("metax.streamsNone"))),
            Some(s) => {
                for (n, size) in s {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!(":{n}")).font(theme::mono(12.0)));
                        ui::help(ui, &t.bytes(*size as f64));
                        if ui::button(ui, t.t("metax.streamRemove"), true).clicked() {
                            self.remove = Some(n.clone());
                        }
                    });
                }
            }
        }
        if again {
            self.disk_again();
        }
    }
    /// What the disk says now, keeping what was typed in the fields.
    fn disk_again(&mut self) {
        if let Some(o) = &mut self.open {
            match meta::disk(&o.info.path) {
                Ok(d) => (o.disk, o.info.disk) = (OnDisk::of(&d), d),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        ui::title(ui, t.t("metax.title"), t.t("metax.subtitle"));
        if let Some(r) = self.read.poll() {
            match r {
                Ok(Ok(i)) => self.open = Some(Open::new(i)),
                Ok(Err(e)) => self.error = Some(e),
                Err(()) => self.error = Some(t.tx("A leitura parou por um erro interno.", "Reading stopped on an internal error.").into()),
            }
        }
        if let Some(r) = self.save.poll() {
            let r = r.unwrap_or_else(|()| Err(Fail::Other(t.tx("A gravação parou por um erro interno.", "Saving stopped on an internal error.").into())));
            if let Ok(s) = &r {
                // the file as it is now
                let p = s.path.clone();
                self.read.start(&ctx, move || meta::read(&p));
            }
            self.saved = Some(r);
        }
        if let Some(r) = self.batch.poll() {
            match r {
                Ok(l) => self.batched = l,
                Err(()) => self.error = Some(t.tx("A gravação em lote parou por um erro interno. Parte dos arquivos pode já ter sido alterada.", "Saving the batch stopped on an internal error. Some of the files may already be changed.").into()),
            }
        }
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            self.ask(p, &ctx);
        }
        if let Some(p) = self.next.take_if(|_| self.open.as_ref().is_none_or(|o| o.pending().changes() == 0)) {
            self.load(p, &ctx);
        }
        if let Some(p) = self.next.clone() {
            match ui::confirm(&ctx, t, "meta-next", t.tx("Descartar as alterações?", "Discard the changes?"), t.tx("Há alterações que ainda não foram gravadas neste arquivo.", "There are changes not yet saved to this file."), t.tx("Descartar", "Discard")) {
                Some(true) => {
                    self.next = None;
                    self.load(p, &ctx);
                }
                Some(false) => self.next = None,
                None => {}
            }
        }
        if let (Some(n), Some(o)) = (self.remove.clone(), &self.open) {
            match ui::confirm(&ctx, t, "meta-stream", t.t("metax.streamRemove"), &t.t("metax.streamConfirm").replace("{name}", &n), t.t("metax.streamRemove")) {
                Some(true) => {
                    match meta::remove_stream(&o.info.path, &n) {
                        Ok(()) => self.done = Some(t.t("metax.streamRemoved").into()),
                        Err(e) => self.error = Some(e),
                    }
                    self.remove = None;
                    self.disk_again();
                }
                Some(false) => self.remove = None,
                None => {}
            }
        }

        let busy = self.read.running() || self.save.running();
        ui.horizontal(|ui| {
            let pick = if self.open.is_none() { ui::primary(ui, t.t("metax.open"), !busy) } else { ui::button(ui, t.t("metax.open"), !busy) };
            if pick.clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title(t.t("metax.pickTitle")).pick_file() {
                    self.ask(p, &ctx);
                }
            }
            if self.read.running() {
                dh_core::ui::spinner(ui);
                ui::help(ui, t.t("metax.reading"));
            }
        });
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        if let Some(d) = &self.done {
            ui::notice(ui, P.ok, d);
        }
        self.results(ui, t);
        ui.add_space(6.0);
        let Some(o) = &self.open else {
            if !self.read.running() {
                ui::card(ui, |ui| ui::help(ui, t.t("metax.empty")));
            }
            return;
        };
        let i = &o.info;
        let family = match i.kind.ty.family {
            Family::Image => "metax.familyImage",
            Family::Audio => "metax.familyAudio",
            Family::Video => "metax.familyVideo",
            Family::Pdf => "metax.familyPdf",
            Family::Office => "metax.familyOffice",
            Family::Pe => "metax.familyPe",
            Family::Other => "metax.familyOther",
        };
        let writer = match i.plan.writer {
            Writer::None => "metax.backendNone",
            Writer::Exiftool => "metax.backendExiftool",
            Writer::Ffmpeg => "metax.backendFfmpeg",
            Writer::Office => "metax.backendOoxml",
        };
        ui::card(ui, |ui| {
            ui::section(ui, &tool::name(&i.path));
            ui::help(ui, &format!("{} · {} · {} · {}: {}", t.t(family), i.kind.ty.label, t.bytes(i.kind.size as f64), t.t("metax.writer"), t.t(writer)));
            if i.kind.wrong_ext() {
                ui::notice(ui, P.warn, &t.t("metax.extMismatch").replace("{ext}", &i.kind.ext).replace("{type}", i.kind.ty.label));
            }
            if let Some(w) = &i.warning {
                ui::notice(ui, P.warn, w);
            }
        });
        let (none, head, label) = (i.plan.writer == Writer::None, i.kind.head.clone(), i.kind.ty);
        ui.add_space(6.0);
        ui.columns(2, |c| {
            ui::card(&mut c[0], |ui| {
                ui::section(ui, t.t("metax.mainFields"));
                if none {
                    ui::help(ui, t.t("metax.readOnlyFormat"));
                }
                self.fields(ui, t);
                if !none {
                    ui.add_space(10.0);
                    ui::section(ui, t.t("metax.options"));
                    self.options(ui, t);
                }
            });
            ui::card(&mut c[1], |ui| {
                ui::tabs(ui, &mut self.tab, &[(Tab::Tags, t.t("metax.tabTags")), (Tab::File, t.t("metax.tabFile")), (Tab::Hex, t.t("metax.tabHex"))]);
                match self.tab {
                    Tab::Tags => self.tags(ui, t),
                    Tab::File => self.file(ui, t),
                    Tab::Hex => {
                        ui::help(ui, &format!("{}: {} ({})", t.t("metax.hexDetected"), label.label, label.mime));
                        egui::ScrollArea::both().id_salt("meta-hex").max_height(520.0).show(ui, |ui| ui.add(egui::Label::new(RichText::new(kind::hex(&head)).font(theme::mono(11.5))).extend()));
                    }
                }
            });
        });
    }
    /// A path opens that file.
    fn open_tab(&mut self, tab: &str) {
        self.next = Some(PathBuf::from(tab)).filter(|p| p.is_file());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_same_change_in_many_files_never_overwrites() {
        let t = tool::Temp::new().unwrap();
        let f: Vec<PathBuf> = ["a", "b"].iter().map(|n| t.0.join(format!("{n}.png"))).collect();
        for p in &f {
            image::RgbImage::new(4, 4).save(p).unwrap();
        }
        std::fs::write(t.0.join("a_edited.png"), b"mine").unwrap();
        std::fs::write(t.0.join("c.bin"), b"\x01\x02\x03").unwrap();
        let e = Edit { fields: [("title".to_string(), "Olá".to_string())].into(), ..Default::default() };
        let r = apply(vec![f[0].clone(), f[1].clone(), t.0.join("c.bin")], &e, true, &AtomicUsize::new(0), &AtomicBool::new(false));
        assert_eq!(r.iter().map(|x| x.1.is_none()).collect::<Vec<_>>(), [true, true, false]);
        assert_eq!(std::fs::read(t.0.join("a_edited.png")).unwrap(), b"mine");
        let i = meta::read(&t.0.join("a_edited (2).png")).unwrap();
        assert_eq!(i.values[0], "Olá");
        // cancelled: no file, not even an unfinished one
        let before = std::fs::read_dir(&t.0).unwrap().count();
        assert_eq!(apply(vec![f[0].clone()], &e, true, &AtomicUsize::new(0), &AtomicBool::new(true))[0].1, Some(Fail::Cancelled));
        assert_eq!(meta::write(&f[0], &e, &AtomicBool::new(true)).unwrap_err(), Fail::Cancelled);
        assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), before);
        let mut o = Open::new(i);
        assert_eq!(o.pending().changes(), 0);
        o.values[0].clear();
        assert_eq!(o.pending().fields["title"], "");
    }
}
