//! Metadata screen: what a file tells about the person, taken out with one button; and every field, tag and date for who wants to edit.
use crate::converter::{self, thumb};
use crate::kind::{self, Family};
use crate::meta::{self, Cover, Disk, Edit, Fail, Info, Saved, Shape, Writer};
use crate::tool;
use dh_core::{Cx, i18n::I18n, sys, theme::{self, P}, ui::{self, Ask, Job}};
use eframe::egui::{self, Color32, ColorImage, FontId, Rect, RichText, Sense, TextureHandle, Ui, pos2, vec2};
use dh_core::proc::Busy;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Fields,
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
    /// Size and length, and what it looks like.
    line: String,
    picture: Option<TextureHandle>,
    values: Vec<String>,
    edit: Edit,
    disk: OnDisk,
}
impl Open {
    fn new(info: Info) -> Self {
        Self { values: info.values.clone(), edit: Edit::default(), disk: OnDisk::of(&info.disk), info, line: String::new(), picture: None }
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

/// What a file tells about who made it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum About {
    Place,
    Person,
    Serial,
    Device,
    When,
    Program,
}
use About::*;
fn personal(family: Family, key: &str) -> Option<About> {
    let k = key.rsplit(':').next().unwrap_or(key);
    let any = |l: &[&str]| l.contains(&k);
    if k.starts_with("GPS") || any(&["City", "Sub-location", "Province-State", "State", "Location", "LocationName", "LocationInformation", "LocationShownCity", "LocationCreatedCity"]) {
        Some(Place)
    } else if k.ends_with("SerialNumber") || k == "ImageUniqueID" {
        Some(Serial)
    } else if matches!(family, Family::Audio | Family::Pe | Family::Other) {
        None // the artist of a song and the maker of a program are what these files are about
    } else if any(&["Artist", "Creator", "Author", "By-line", "OwnerName", "CameraOwnerName", "LastModifiedBy", "Company", "Manager", "artist", "author", "lastModifiedBy", "company", "manager", "Copyright", "Rights", "copyright"]) {
        Some(Person)
    } else if any(&["Model", "Make", "HostComputer", "LensModel", "AndroidModel", "AndroidManufacturer"]) {
        Some(Device)
    } else if any(&["DateTimeOriginal", "CreateDate", "CreationDate", "creationDate"]) {
        Some(When)
    } else if any(&["Software", "CreatorTool", "Producer", "Application", "AndroidVersion", "software", "creator", "producer"]) {
        Some(Program)
    } else {
        None
    }
}
/// The first value of each, in the order that matters.
fn tells(i: &Info) -> Vec<(About, String)> {
    let family = i.kind.ty.family;
    let mut v: Vec<(About, String)> = vec![];
    let fields = i.plan.fields.iter().map(|f| f.key).zip(&i.values);
    let tags = i.groups.iter().filter(|g| !["File", "Composite"].contains(&g.0.as_str())).flat_map(|g| &g.1).map(|x| (x.key.as_str(), &x.value));
    let first = [":GPSPosition", ":Model"].into_iter().filter_map(|k| i.groups.iter().flat_map(|g| &g.1).find(|x| x.key.ends_with(k))).map(|x| (x.key.as_str(), &x.value));
    for (k, value) in first.chain(tags).chain(fields).chain(i.extra.iter().map(|x| (x.0.as_str(), &x.1))) {
        if let Some(a) = personal(family, k).filter(|a| !value.trim().is_empty() && !v.iter().any(|x| x.0 == *a)) {
            v.push((a, match a {
                Place => value.trim().replace(" deg", "°"),
                When => meta::when(value).map_or_else(|| value.trim().into(), meta::show_date),
                _ => value.trim().into(),
            }));
        }
    }
    // a track with one place per second, or a place under a name of its own
    if i.gps > 0 && !v.iter().any(|x| x.0 == Place) {
        v.push((Place, "GPS".into()));
    }
    v.sort_by_key(|x| x.0 as u8);
    v
}
fn about(t: &I18n, a: About) -> (&'static str, &str) {
    match a {
        Place => ("Pin", t.tx("Lugar", "Place")),
        Person => ("User", t.tx("Pessoa", "Person")),
        Serial => ("Fingerprint", t.tx("Número de série", "Serial number")),
        Device => ("Camera", t.tx("Aparelho", "Device")),
        When => ("Clock", t.tx("Quando foi feito", "When it was made")),
        Program => ("AppWindow", t.tx("Programa", "Program")),
    }
}

type Batch = Vec<(PathBuf, Option<Fail>)>;
/// What was asked of the disk: a word about it when it worked, and how the file is now.
type OnDiskNow = (Result<&'static str, String>, Result<Disk, String>, PathBuf);
pub struct Page {
    open: Option<Open>,
    read: Job<Result<(Info, String, Option<ColorImage>), String>>,
    /// Opening it would lose what was typed: waiting for the answer.
    next: Option<Next>,
    /// Several files, only to be cleaned.
    many: Vec<PathBuf>,
    tab: Tab,
    filter: String,
    copy: bool,
    backup: bool,
    keep_dates: bool,
    save: Job<Result<Saved, Fail>>,
    saved: Option<Result<Saved, Fail>>,
    batch: Job<Batch>,
    batched: Batch,
    /// Files of the batch already done, and how many there are.
    count: (Arc<AtomicUsize>, usize),
    stop: Arc<AtomicBool>,
    disk: Job<OnDiskNow>,
    error: Option<String>,
    done: Option<String>,
    remove: Option<String>,
    ask: Ask<Vec<PathBuf>>,
    ask_cover: Ask<PathBuf>,
    ask_as: Ask<PathBuf>,
    ask_others: Ask<Vec<PathBuf>>,
}
impl Default for Page {
    fn default() -> Self {
        Self { open: None, read: Job::default(), next: None, many: vec![], tab: Tab::Fields, filter: String::new(), copy: true, backup: true, keep_dates: false, save: Job::default(), saved: None, batch: Job::default(), batched: vec![], count: Default::default(), stop: Arc::default(), disk: Job::default(), error: None, done: None, remove: None, ask: Ask::default(), ask_cover: Ask::default(), ask_as: Ask::default(), ask_others: Ask::default() }
    }
}

fn why(t: &I18n, f: &Fail) -> String {
    match f {
        Fail::Cancelled => t.tx("Cancelado.", "Cancelled.").into(),
        Fail::Dates(e) => format!("{} {e}", t.tx("Gravado, mas as datas do arquivo não puderam ser mantidas:", "Saved, but the file dates could not be kept:")),
        Fail::Folder => t.tx("Isto é uma pasta. Solte os arquivos que estão dentro dela.", "This is a folder. Drop the files that are in it.").into(),
        Fail::Lost(l) => format!("{} {}", t.tx("Gravado, mas este formato não guardou:", "Saved, but this format did not keep:"), l.join(", ")),
        Fail::ReadOnly => t.t("metax.readOnlyFormat").into(),
        Fail::Date(v) => format!("{}: {v}", t.tx("Data inválida. Use AAAA-MM-DD HH:MM:SS", "Invalid date. Use YYYY-MM-DD HH:MM:SS")),
        Fail::Track(v) => format!("{}: {v}", t.tx("A faixa precisa ser um número, como 3 ou 3/12", "The track must be a number, such as 3 or 3/12")),
        Fail::CoverType => t.tx("A capa precisa ser JPEG ou PNG.", "The cover must be a JPEG or a PNG.").into(),
        Fail::Differs(c) => t.t("metax.verifyFailed").replace("{n}", &c.iter().filter(|c| !c.ok).count().to_string()),
        Fail::Other(e) if tool::denied(e) => t.tx("O Windows não deixou gravar nesta pasta. Use Salvar como e escolha outra.", "Windows did not allow writing in this folder. Use Save as and choose another.").into(),
        Fail::Other(e) if tool::busy(e) => t.tx("Outro programa está usando este arquivo. Feche-o e salve de novo. O arquivo não mudou.", "Another program is using this file. Close it and save again. The file did not change.").into(),
        Fail::Other(e) if tool::full(e) => t.tx("O disco está cheio. Libere espaço e salve de novo. O arquivo não mudou.", "The disk is full. Free some space and save again. The file did not change.").into(),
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
/// The new file is there, even when something about it has to be told.
fn written(f: &Option<Fail>) -> bool {
    matches!(f, None | Some(Fail::Dates(_) | Fail::Lost(_)))
}
fn saving() -> Busy {
    Busy::new("a gravação de metadados", "saving metadata")
}
fn beside(f: &Path, tail: &str, taken: &mut Vec<PathBuf>) -> PathBuf {
    tool::free_name(f.parent().unwrap_or(Path::new("")), &format!("{}{tail}", tool::stem(f)), &tool::ext(f), taken)
}
/// The same changes in many files, each as a copy with `tail` in its name or over itself. A tag of one file means nothing in another: only the fields go.
fn apply(files: Vec<PathBuf>, e: &Edit, copy: Option<&str>, done: &AtomicUsize, stop: &AtomicBool) -> Batch {
    let mut taken = vec![];
    files.into_iter().map(|f| {
        if stop.load(Relaxed) {
            return (f, Some(Fail::Cancelled));
        }
        let mut e = e.clone();
        e.raw.clear();
        e.out = copy.map(|tail| beside(&f, tail, &mut taken));
        let r = meta::write(&f, &e, stop);
        let fail = match r {
            Ok(s) if s.checks.is_empty() => Some(Fail::Other(String::new())),
            Ok(s) => s.dates.map(Fail::Dates).or((!s.lost.is_empty()).then_some(Fail::Lost(s.lost))),
            Err(e) => Some(e),
        };
        done.fetch_add(1, Relaxed);
        (f, fail)
    }).collect()
}
fn picture_of(f: &Family) -> &'static str {
    match f { Family::Image => "Image", Family::Audio => "Music", Family::Video => "Film", Family::Pdf | Family::Office => "FileText", Family::Pe => "AppWindow", Family::Other => "File" }
}
/// One thing the file tells: icon, what it is and the value. True: the button at the right was clicked.
fn told(ui: &mut Ui, icon: &'static str, name: &str, value: &str, action: Option<(&'static str, &str)>) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {value}")));
    ui.painter().add(ui::plate(r, P.card, P.line));
    ui::glyph_at(ui, icon, ui::here(ui.ctx()).tint, Rect::from_center_size(pos2(r.left() + 30.0, r.center().y), vec2(36.0, 36.0)), 0.0);
    let (x, w) = (r.left() + 58.0, r.width() - 70.0 - if action.is_some() { 32.0 } else { 0.0 });
    let a = ui::text_in(ui, name, FontId::proportional(12.0), P.muted, w, 1);
    let b = ui::text_in(ui, value, theme::medium(13.0), P.strong, w, 1);
    let cut = b.elided;
    let y = r.center().y - (a.size().y + b.size().y + 2.0) / 2.0;
    let second = y + a.size().y + 2.0;
    ui.painter().galley(pos2(x, y), a, P.muted);
    ui.painter().galley(pos2(x, second), b, P.strong);
    if cut {
        resp.on_hover_text(value);
    }
    action.is_some_and(|(icon, name)| {
        let at = Rect::from_center_size(pos2(r.right() - 24.0, r.center().y), vec2(30.0, 28.0));
        ui::icon_button(&mut ui.new_child(egui::UiBuilder::new().id_salt("act").max_rect(at)), icon, name).clicked()
    })
}

/// Where to go from the open file.
#[derive(Clone)]
enum Next {
    File(PathBuf),
    List,
}
impl Page {
    /// Asks first when there are changes that were not saved.
    fn ask(&mut self, n: Next, ctx: &egui::Context) {
        if self.open.as_ref().is_some_and(|o| o.pending().changes() > 0) {
            self.next = Some(n);
        } else {
            self.go(n, ctx);
        }
    }
    fn go(&mut self, n: Next, ctx: &egui::Context) {
        match n {
            Next::File(p) => self.load(p, ctx),
            Next::List => {
                self.open = None;
                (self.saved, self.error, self.done, self.remove) = (None, None, None, None);
            }
        }
    }
    fn load(&mut self, p: PathBuf, ctx: &egui::Context) {
        (self.error, self.done, self.saved, self.remove) = (None, None, None, None); // a question about the other file is over
        self.batched.clear();
        self.reload(p, ctx);
    }
    fn reload(&mut self, p: PathBuf, ctx: &egui::Context) {
        self.read.start(ctx, move || {
            if p.is_dir() {
                return Err("folder".into());
            }
            let i = meta::read(&p)?;
            let kind = match i.kind.ty.family { Family::Image => Some(converter::Kind::Image), Family::Video => Some(converter::Kind::Video), Family::Audio => Some(converter::Kind::Audio), _ => None };
            let (line, picture) = kind.map(|k| converter::look(&p, k, 320, &AtomicBool::new(false))).unwrap_or_default();
            Ok((i, line, picture))
        });
    }
    /// Several files are only cleaned, all in the same way; one is opened.
    fn take(&mut self, l: Vec<PathBuf>, ctx: &egui::Context) {
        match l.len() {
            0 => {}
            1 => self.ask(Next::File(l[0].clone()), ctx),
            _ => {
                self.many = l;
                self.batched.clear();
                (self.saved, self.error, self.done) = (None, None, None);
                if self.open.as_ref().is_none_or(|o| o.pending().changes() == 0) {
                    self.open = None;
                }
            }
        }
    }
    fn write(&mut self, ctx: &egui::Context, t: &I18n, mut e: Edit) {
        let Some(o) = &self.open else { return };
        let src = o.info.path.clone();
        let tail = (self.copy && e.out.is_none()).then(|| tail(t, e.strip).to_string());
        (e.backup, e.keep_dates) = (self.backup && !self.copy, self.keep_dates);
        (self.saved, self.error, self.done) = (None, None, None);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        self.save.start(ctx, move || {
            let _busy = saving();
            if let Some(tail) = tail {
                e.out = Some(beside(&src, &tail, &mut vec![]));
            } else if e.out.as_ref().is_some_and(|p| std::fs::canonicalize(p).ok().zip(std::fs::canonicalize(&src).ok()).is_some_and(|(a, b)| a == b)) {
                // the file itself was chosen in the dialog
                e.out = None;
                e.backup = true;
            }
            meta::write(&src, &e, &stop)
        });
    }
    fn start_batch(&mut self, ctx: &egui::Context, t: &I18n, files: Vec<PathBuf>, mut e: Edit) {
        let tail = self.copy.then(|| tail(t, e.strip).to_string());
        (e.backup, e.keep_dates) = (self.backup && !self.copy, self.keep_dates);
        self.batched.clear();
        self.count = (Arc::default(), files.len());
        self.stop = Arc::default();
        let (done, stop) = (self.count.0.clone(), self.stop.clone());
        self.batch.start(ctx, move || {
            let _busy = saving();
            apply(files, &e, tail.as_deref(), &done, &stop)
        });
    }
    /// Something done to the file on the disk, and then how it is.
    fn on_disk(&mut self, ctx: &egui::Context, work: impl FnOnce(&Path) -> Result<&'static str, String> + Send + 'static) {
        let Some(p) = self.open.as_ref().map(|o| o.info.path.clone()) else { return };
        (self.error, self.done) = (None, None);
        self.disk.start(ctx, move || {
            let did = work(&p);
            let now = meta::disk(&p).map_err(|e| e.to_string());
            (did, now, p)
        });
    }
    fn pick(&mut self, ctx: &egui::Context, t: &I18n, name: &str, l: &'static [&'static str]) {
        let (title, name) = (t.t("metax.pickTitle").to_string(), name.to_string());
        self.ask.open(ctx, move |d| {
            let d = d.set_title(title);
            if l.is_empty() { d } else { d.add_filter(name, l).add_filter("*", &["*"]) }.pick_files()
        });
    }

    fn first(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        if ui::drop_zone(ui, "Tag", t.tx("Solte uma foto, música, vídeo ou documento", "Drop a photo, song, video or document"), t.tx("Veja o que ele conta sobre você. Vários de uma vez também servem.", "See what it tells about you. Several at once work too.")).clicked() {
            self.pick(&ctx, t, "", &[]);
        }
        ui.add_space(6.0);
        let tint = ui::here(&ctx).tint;
        let l: [(_, _, _, &'static [&'static str]); 4] = [
            ("Camera", t.tx("Fotos", "Photos"), t.tx("Lugar, celular ou câmera, data e número de série", "Place, phone or camera, date and serial number"), &["jpg", "jpeg", "png", "webp", "tif", "tiff", "heic", "avif", "jxl", "gif", "dng", "cr2", "nef", "arw"]),
            ("FileText", t.tx("Documentos", "Documents"), t.tx("Nome de quem escreveu, empresa e programa", "Name of who wrote it, company and program"), &["pdf", "docx", "xlsx", "pptx"]),
            ("Music", t.tx("Músicas e vídeos", "Music and videos"), t.tx("Título, artista, álbum e capa para arrumar", "Title, artist, album and cover to put right"), &["mp3", "flac", "m4a", "ogg", "opus", "wav", "mp4", "mkv", "webm", "mov", "avi"]),
            ("FileSearch", t.tx("Qualquer arquivo", "Any file"), t.tx("Tipo de verdade, datas e de onde foi baixado", "Real type, dates and where it was downloaded from"), &[]),
        ];
        ui::grid(ui, 340.0, l.len(), |ui, n| {
            let (icon, name, line, exts) = l[n];
            if ui::tile(ui, icon, tint, name, line, None).clicked() {
                self.pick(&ctx, t, name, exts);
            }
        });
    }

    fn several(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.batch.running();
        let mut open = None;
        ui::card(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("meta-many").max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (n, f) in self.many.iter().enumerate() {
                    let name = tool::name(f);
                    let how = self.batched.get(n).filter(|b| b.0 == *f).map(|b| &b.1);
                    let (word, color, line) = match how {
                        None => ("", P.muted, String::new()),
                        Some(None) => (t.tx("Limpo", "Clean"), P.ok, String::new()),
                        Some(Some(f @ (Fail::Dates(_) | Fail::Lost(_)))) => (t.tx("Limpo", "Clean"), P.warn, why(t, f)),
                        Some(Some(Fail::Cancelled)) => (t.tx("Cancelado", "Cancelled"), P.muted, String::new()),
                        Some(Some(Fail::Other(e))) if e.is_empty() => (t.tx("Nada a tirar", "Nothing to remove"), P.muted, String::new()),
                        Some(Some(f)) => (t.tx("Não mudou", "Not changed"), P.bad, why(t, f)),
                    };
                    if ui::row(ui, n, &format!("{name} {word}"), false, 44.0, |ui| {
                        ui::at_right(ui, |ui| if !word.is_empty() { ui::badge(ui, word, color); });
                        ui::glyph(ui, converter::icon(converter::kind(&tool::ext(f))), ui::here(ui.ctx()).tint, 30.0);
                        ui.add_space(4.0);
                        ui::lines(ui, &name, &line);
                    }).clicked() {
                        open = Some(f.clone());
                    }
                }
            });
        });
        ui.add_space(4.0);
        ui.add_enabled_ui(!busy, |ui| where_to(ui, t, &mut self.copy, &mut self.backup, &mut self.keep_dates));
        ui::dock(ui, "meta-many", |ui| {
            if busy {
                return self.progress(ui, t);
            }
            let ended = !self.batched.is_empty();
            ui::at_right(ui, |ui| {
                if ended {
                    if ui::go(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() && let Some(f) = self.many.first() {
                        sys::show_in_folder(f);
                    }
                    if ui::act(ui, "Plus", t.tx("Outros arquivos", "Other files"), true).clicked() {
                        self.pick(&ctx, t, "", &[]);
                    }
                } else {
                    if ui::go(ui, "Eraser", t.tx("Remover dados pessoais", "Remove personal data"), true).clicked() {
                        self.start_batch(&ctx, t, self.many.clone(), Edit { strip: true, ..Default::default() });
                    }
                    if self.many.iter().any(|f| converter::kind(&tool::ext(f)) == Some(converter::Kind::Audio)) {
                        ui::badge(ui, t.tx("Músicas ficam sem título e capa", "Songs lose title and cover"), P.warn).on_hover_text(t.tx("Tira todos os campos das músicas, também o título, o artista e a capa. Para mudar só alguns, abra uma por vez.", "Takes every field out of the songs, the title, artist and cover too. To change only some, open one at a time."));
                    }
                }
            });
            let n = self.many.len();
            if ended {
                let ok = self.batched.iter().filter(|b| written(&b.1)).count();
                ui::badge(ui, &t.t("metax.batchDone").replace("{ok}", &ok.to_string()).replace("{n}", &n.to_string()), if ok == n { P.ok } else { P.warn });
            } else {
                ui.label(RichText::new(format!("{n} {}", t.tx("arquivos", "files"))).color(P.text));
                ui.label(RichText::new(t.tx("Clique em um para ver o que ele conta", "Click one to see what it tells")).size(12.0).color(P.muted));
            }
        });
        if let Some(f) = open {
            self.ask(Next::File(f), &ctx);
        }
    }
    fn progress(&mut self, ui: &mut Ui, t: &I18n) {
        if self.batch.running() {
            let (n, all) = (self.count.0.load(Relaxed), self.count.1.max(1));
            ui::ring(ui, 40.0, Some(n as f32 / all as f32), ui::here(ui.ctx()).tint, t.tx("Gravando", "Saving"), &format!("{n}/{all}"));
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        } else {
            ui::spinner(ui);
        }
        ui.label(RichText::new(t.tx("Gravando e lendo de novo para conferir", "Saving and reading again to check")).color(P.text));
        let stopping = self.stop.load(Relaxed);
        ui::at_right(ui, |ui| if ui::act(ui, "X", t.tx("Cancelar", "Cancel"), !stopping).clicked() { self.stop.store(true, Relaxed) });
    }

    /// The file, what it tells, and the button that takes it out.
    fn hero(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.save.running() || self.batch.running();
        let Some(o) = &mut self.open else { return };
        let i = &o.info;
        let (family, writes) = (i.kind.ty.family, i.plan.writer != Writer::None);
        let tells = tells(i);
        let typed = o.pending().changes() > 0;
        let mut strip = false;
        ui::card(ui, |ui| ui.horizontal_top(|ui| {
            thumb(ui, o.picture.as_ref(), picture_of(&family), vec2(116.0, 116.0));
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(tool::name(&i.path)).font(theme::display(18.0)).color(P.strong)).truncate()).on_hover_text(i.path.display().to_string());
                let line = [i.kind.ty.label.to_string(), o.line.clone(), t.bytes(i.kind.size as f64)];
                ui::help(ui, &line.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if !writes {
                        ui::badge(ui, t.tx("Só leitura", "Read only"), P.muted);
                        ui::tip(ui, t.t("metax.readOnlyFormat"));
                    } else {
                        let text = t.tx("Remover dados pessoais", "Remove personal data");
                        // what is typed below has its own main button
                        strip = if typed || tells.is_empty() { ui::act(ui, "Eraser", text, !busy) } else { ui::go(ui, "Eraser", text, !busy) }.clicked();
                        ui::tip(ui, match family {
                            Family::Pdf => t.t("metax.stripPdfNote"),
                            Family::Image => t.tx("Tira todos os metadados. A rotação e o perfil de cor ficam. Em RAW ficam também a marca e o modelo da câmera: sem eles os programas não abrem a foto. Em TIFF podem sobrar dados técnicos.", "Takes out all metadata. The rotation and the colour profile stay. In RAW so do the camera make and model: without them programs cannot open the photo. In TIFF technical data may remain."),
                            Family::Audio => t.tx("Tira todos os campos, também o título, o artista e a capa.", "Takes out all fields, the title, artist and cover too."),
                            Family::Video => t.tx("Tira todos os campos, os nomes dos capítulos e das faixas e o que a câmera gravou ao lado da imagem, como o lugar. O vídeo, o som, as legendas e os idiomas ficam.", "Takes out all fields, the names of chapters and tracks, and what the camera recorded beside the picture, such as the place. The video, the sound, the subtitles and the languages stay."),
                            _ => t.tx("Tira todos os campos, e não muda o conteúdo.", "Takes out all fields, and does not change the content."),
                        });
                        if tells.is_empty() {
                            ui::badge(ui, t.tx("Nada pessoal encontrado", "Nothing personal found"), P.ok);
                        }
                    }
                });
                if writes {
                    ui.add_space(4.0);
                    ui.add_enabled_ui(!busy, |ui| where_to(ui, t, &mut self.copy, &mut self.backup, &mut self.keep_dates));
                }
            });
        }));
        if writes && family == Family::Pdf && !tells.is_empty() {
            ui::notice(ui, P.warn, t.tx("Em PDF, os dados antigos ficam escondidos no arquivo e um programa especial ainda os acha.", "In a PDF the old data stays hidden in the file, and a special program can still find it."));
        }
        if i.kind.wrong_ext() {
            ui::notice(ui, P.warn, &t.t("metax.extMismatch").replace("{ext}", &i.kind.ext).replace("{type}", i.kind.ty.label));
        }
        if let Some(w) = &i.warning {
            ui::notice(ui, P.warn, w);
        }
        if !tells.is_empty() {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("O que ele conta sobre você", "What it tells about you"));
                ui::badge(ui, &tells.len().to_string(), P.warn);
            });
            let gps = i.plan.gps && i.gps > 0;
            let mut no_gps = o.edit.no_gps;
            ui::grid(ui, 280.0, tells.len(), |ui, n| {
                let (a, value) = &tells[n];
                let (icon, name) = about(t, *a);
                let only = (*a == Place && gps).then(|| if no_gps { ("Undo2", t.t("metax.undo")) } else { ("Eraser", t.tx("Remover só o lugar", "Remove only the place")) });
                let value = if *a == Place && no_gps { t.tx("Sai quando você salvar", "Goes when you save") } else { value.as_str() };
                if told(ui, icon, name, value, only) {
                    no_gps = !no_gps;
                }
            });
            o.edit.no_gps = no_gps;
        }
        if strip && let Some(o) = &self.open {
            self.write(&ctx, t, Edit { strip: true, ..o.pending() });
        }
    }

    fn fields(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let Some(o) = &mut self.open else { return };
        let (plan, family) = (o.info.plan, o.info.kind.ty.family);
        ui::grid(ui, 320.0, plan.fields.len(), |ui, n| {
            let (f, v) = (&plan.fields[n], &mut o.values[n]);
            let hint = match f.shape {
                Shape::List => t.t("metax.listHint"),
                Shape::Date => t.tx("AAAA-MM-DD HH:MM:SS", "YYYY-MM-DD HH:MM:SS"),
                _ => "",
            };
            ui.horizontal(|ui| {
                ui.set_height(20.0);
                ui.label(RichText::new(label(t, f.key)).size(12.0).color(P.soft));
                if !v.trim().is_empty() && personal(family, f.key).is_some() {
                    ui::badge(ui, t.tx("pessoal", "personal"), P.warn);
                }
            });
            let e = if f.shape == Shape::Long { egui::TextEdit::multiline(v).desired_rows(2) } else { egui::TextEdit::singleline(v) };
            let r = ui.add(e.hint_text(hint).desired_width(ui.available_width() - 14.0).margin(7));
            r.ctx.accesskit_node_builder(r.id, |x| x.set_label(label(t, f.key)));
            ui.add_space(2.0);
        });
        if plan.cover {
            ui.add_space(4.0);
            ui::card(ui, |ui| ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    if o.edit.cover != Cover::Keep {
                        if ui::act(ui, "Undo2", t.t("metax.undo"), true).clicked() {
                            o.edit.cover = Cover::Keep;
                        }
                    } else if o.info.cover.is_some() && ui::act(ui, "Trash2", t.t("metax.coverRemove"), true).clicked() {
                        o.edit.cover = Cover::Remove;
                    }
                    if ui::act(ui, "FileImage", t.t("metax.coverReplace"), true).clicked() {
                        let title = t.t("metax.coverPick").to_string();
                        self.ask_cover.open(&ctx, move |d| d.set_title(title).add_filter("JPEG / PNG", &["jpg", "jpeg", "png"]).pick_file());
                    }
                });
                let shown = o.edit.cover == Cover::Keep && o.info.cover.is_some();
                thumb(ui, o.picture.as_ref().filter(|_| shown), "Disc", vec2(64.0, 64.0));
                ui.add_space(6.0);
                let line = match (&o.edit.cover, &o.info.cover) {
                    (Cover::Remove, _) => t.t("metax.coverWillRemove").into(),
                    (Cover::New(p), _) => tool::name(p),
                    (_, Some((b, _))) => t.bytes(b.len() as f64),
                    _ => t.t("metax.coverNone").into(),
                };
                ui::lines(ui, t.t("metax.cover"), &line);
            }));
        }
        if !o.info.extra.is_empty() {
            ui.add_space(4.0);
            ui::card(ui, |ui| ui::facts(ui, "meta-extra", &o.info.extra));
        }
        if plan.fields.is_empty() && o.info.extra.is_empty() {
            ui::empty(ui, "Tag", t.tx("Este tipo de arquivo não tem campos para editar", "This kind of file has no fields to edit"), t.tx("As datas e a marca de download estão em Arquivo.", "The dates and the download mark are in File."), |_| {});
        }
    }

    /// What is waiting to be written, always in sight.
    fn foot(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.save.running() || self.batch.running();
        let Some(o) = &self.open else { return };
        let e = o.pending();
        let n = e.changes();
        if n == 0 && !busy {
            return;
        }
        let (src, others) = (o.info.path.clone(), n > e.raw.len());
        ui::dock(ui, "meta", |ui| {
            if busy {
                return self.progress(ui, t);
            }
            ui::at_right(ui, |ui| {
                if ui::go(ui, "Save", if self.copy { t.tx("Salvar cópia", "Save copy") } else { t.tx("Salvar", "Save") }, true).clicked() {
                    self.write(&ctx, t, e.clone());
                }
                if ui::act(ui, "FileOutput", t.tx("Salvar como", "Save as"), true).clicked() {
                    let (title, name) = (t.t("metax.saveCopyTitle").to_string(), format!("{}{}.{}", tool::stem(&src), tail(t, false), tool::ext(&src)));
                    self.ask_as.open(&ctx, move |d| src.parent().map_or(d.clone(), |p| d.set_directory(p)).set_title(title).set_file_name(name).save_file());
                }
                if ui::act(ui, "Layers", t.tx("Em outros arquivos", "In other files"), others).on_hover_text(t.t("metax.batchTitle")).clicked() {
                    let title = t.t("metax.batchTitle").to_string();
                    self.ask_others.open(&ctx, move |d| d.set_title(title).pick_files());
                }
            });
            if ui::icon_button(ui, "Undo2", t.tx("Desfazer tudo", "Undo all")).clicked() && let Some(o) = &mut self.open {
                (o.values, o.edit) = (o.info.values.clone(), Edit::default());
            }
            ui.label(RichText::new(format!("{n} {}", if n == 1 { t.tx("alteração", "change") } else { t.tx("alterações", "changes") })).color(P.text));
        });
    }

    fn results(&mut self, ui: &mut Ui, t: &I18n) {
        match &self.saved {
            Some(Ok(s)) if s.checks.is_empty() => ui::notice(ui, P.warn, t.t("metax.nothingChanged")),
            Some(Ok(s)) => {
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui::at_right(ui, |ui| if ui::act(ui, "FolderOpen", t.t("youtube.showInFolder"), true).clicked() { sys::show_in_folder(&s.path) });
                        ui::glyph(ui, "CheckCheck", P.ok, 38.0);
                        ui.add_space(4.0);
                        let back = s.backup.as_ref().map(|b| format!(" · {}: {}", t.t("metax.backupAt"), tool::name(b))).unwrap_or_default();
                        ui::lines(ui, &format!("{}: {}", t.t("metax.saved"), tool::name(&s.path)), &format!("{}{back}", t.t("metax.verifyOk").replace("{n}", &s.checks.len().to_string())));
                    });
                    if !s.skipped.is_empty() {
                        ui::help(ui, &format!("{}: {}", t.t("metax.skipped"), s.skipped.iter().map(|s| label(t, s)).collect::<Vec<_>>().join(", ")));
                    }
                    ui::fold(t.t("metax.verification")).id_salt("meta-ok").show(ui, |ui| checks(ui, t, &s.checks));
                });
                if !s.lost.is_empty() {
                    ui::notice(ui, P.warn, &why(t, &Fail::Lost(s.lost.clone())));
                }
                if let Some(e) = &s.dates {
                    ui::notice(ui, P.warn, &why(t, &Fail::Dates(e.clone())));
                }
            }
            Some(Err(Fail::Cancelled)) => ui::notice(ui, P.warn, t.tx("Cancelado. O arquivo não mudou.", "Cancelled. The file did not change.")),
            Some(Err(f)) => {
                ui::notice(ui, P.bad, &format!("{}. {}", t.t("metax.saveFailed"), why(t, f)));
                if let Fail::Differs(c) = f {
                    checks(ui, t, c);
                }
            }
            None => {}
        }
        if !self.batched.is_empty() && self.open.is_some() {
            let cancelled = self.batched.iter().filter(|x| x.1 == Some(Fail::Cancelled)).count();
            let bad: Vec<_> = self.batched.iter().filter_map(|(p, f)| Some((p, f.as_ref().filter(|f| **f != Fail::Cancelled)?))).collect();
            let written = self.batched.iter().filter(|b| written(&b.1)).count();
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
        let family = o.info.kind.ty.family;
        ui::search(ui, &mut self.filter, t.t("metax.filterTags"), 360.0);
        ui.add_space(4.0);
        let mut any = false;
        egui::ScrollArea::vertical().id_salt("meta-tags").min_scrolled_height(420.0).max_height(520.0).auto_shrink([false, true]).show(ui, |ui| {
            let mut groups: Vec<_> = o.info.groups.iter().collect();
            // what is about the file itself matters least
            groups.sort_by_key(|g| ["Composite", "File"].contains(&g.0.as_str()));
            for (g, tags) in groups {
                let list: Vec<_> = tags.iter().filter(|x| q.is_empty() || x.key.to_lowercase().contains(&q) || x.value.to_lowercase().contains(&q)).collect();
                if list.is_empty() {
                    continue;
                }
                any = true;
                ui::fold(format!("{g} ({})", list.len())).id_salt(g).default_open(true).show(ui, |ui| {
                    for x in list {
                        ui.horizontal(|ui| {
                            let name = x.key.rsplit(':').next().unwrap_or("");
                            ui.allocate_ui_with_layout(vec2(250.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_min_width(250.0);
                                ui.add(egui::Label::new(RichText::new(name).size(12.0).color(P.muted)).truncate());
                                if personal(family, &x.key).is_some() && !["File", "Composite"].contains(&g.as_str()) {
                                    ui::badge(ui, t.tx("pessoal", "personal"), P.warn);
                                }
                            });
                            if x.writable {
                                let mut v = o.edit.raw.get(&x.key).unwrap_or(&x.value).clone();
                                let r = ui.add(egui::TextEdit::singleline(&mut v).font(theme::mono(12.0)).desired_width(ui.available_width() - 24.0).margin(4));
                                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
                                if r.changed() {
                                    if v == x.value { o.edit.raw.remove(&x.key) } else { o.edit.raw.insert(x.key.clone(), v) };
                                }
                            } else {
                                ui.add(egui::Label::new(RichText::new(&x.value).font(theme::mono(12.0)).color(P.text)).wrap());
                            }
                        });
                    }
                });
            }
        });
        if !any {
            ui::help(ui, t.t("metax.noTagMatch"));
        }
    }

    fn file(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.disk.running();
        let Some(o) = &mut self.open else { return };
        let was = OnDisk::of(&o.info.disk);
        let mut change = false;
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::section(ui, t.t("metax.fsTimes"));
                ui::tip(ui, t.t("metax.fsHint"));
            });
            let mut valid = true;
            let names = ["metax.created", "metax.modified", "metax.accessed"];
            ui::grid(ui, 200.0, 3, |ui, n| {
                let v = &mut o.disk.dates[n];
                let l = ui.label(RichText::new(t.t(names[n])).size(12.0).color(P.soft));
                let ok = meta::disk_date(v).is_some();
                valid &= ok;
                ui.add(egui::TextEdit::singleline(v).desired_width(ui.available_width() - 14.0).margin(7).text_color(if ok { P.text } else { P.bad })).labelled_by(l.id);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| change = ui::act(ui, "Check", t.t("metax.applyFsProps"), valid && !busy && o.disk != was).clicked());
                ui::check(ui, &mut o.disk.read_only, t.t("metax.attrReadOnly"));
                ui::check(ui, &mut o.disk.hidden, t.t("metax.attrHidden"));
                if o.info.disk.system {
                    ui::badge(ui, t.t("metax.attrSystem"), P.muted);
                }
            });
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("De onde veio", "Where it came from"));
            match &o.info.disk.zone {
                None => drop(ui::help(ui, t.t("metax.zoneNone"))),
                Some((z, host, page)) => {
                    let zone = if *z < 5 { t.t(&format!("metax.zone{z}")).to_string() } else { "--".into() };
                    let mut rows = vec![(t.t("metax.zoneLabel").to_string(), zone)];
                    rows.extend([("metax.zoneHost", host), ("metax.zoneReferrer", page)].into_iter().filter(|x| !x.1.is_empty()).map(|(k, v)| (t.t(k).to_string(), v.clone())));
                    ui::facts(ui, "meta-zone", &rows);
                    ui.add_space(4.0);
                    if ui::act(ui, "Eraser", t.t("metax.zoneRemove"), !busy).on_hover_text(t.tx("O Windows deixa de avisar antes de abrir este arquivo", "Windows no longer warns before opening this file")).clicked() {
                        self.remove = Some("Zone.Identifier".into());
                    }
                }
            }
            match &o.info.disk.streams {
                None => drop(ui::help(ui, t.t("metax.streamsUnsupported"))),
                Some(s) if s.is_empty() => {}
                Some(s) => {
                    ui.add_space(8.0);
                    ui::section(ui, t.t("metax.streamsTitle"));
                    for (n, size) in s {
                        ui::row(ui, n, n, false, 36.0, |ui| {
                            ui::at_right(ui, |ui| if ui::icon_button(ui, "Trash2", &format!("{}: {n}", t.t("metax.streamRemove"))).clicked() { self.remove = Some(n.clone()) });
                            ui.label(RichText::new(format!(":{n}")).font(theme::mono(12.0)).color(P.text));
                            ui::help(ui, &t.bytes(*size as f64));
                        });
                    }
                }
            }
        });
        if change {
            let now = o.disk.clone();
            self.on_disk(&ctx, move |p| {
                let date = |i: usize| (now.dates[i] != was.dates[i]).then(|| meta::disk_date(&now.dates[i])).flatten();
                meta::set_disk(p, date(0), date(1), date(2), (now.read_only != was.read_only).then_some(now.read_only), (now.hidden != was.hidden).then_some(now.hidden)).map(|()| "metax.fsApplied")
            });
        }
    }
    fn answers(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(r) = self.read.poll() {
            match r {
                Ok(Ok((i, line, picture))) => {
                    let mut o = Open::new(i);
                    o.line = line;
                    o.picture = picture.map(|p| ctx.load_texture("meta-picture", p, Default::default()));
                    self.open = Some(o);
                }
                Ok(Err(e)) if e == "folder" => self.error = Some(why(t, &Fail::Folder)),
                Ok(Err(e)) => self.error = Some(if tool::denied(&e) { t.tx("O Windows não deixou ler este arquivo.", "Windows did not allow reading this file.").into() } else { e }),
                Err(()) => self.error = Some(t.tx("A leitura parou por um erro interno.", "Reading stopped on an internal error.").into()),
            }
        }
        if let Some(r) = self.save.poll() {
            let r = r.unwrap_or_else(|()| Err(Fail::Other(t.tx("A gravação parou por um erro interno.", "Saving stopped on an internal error.").into())));
            if let Ok(s) = &r && !s.checks.is_empty() {
                // the file as it is now
                self.reload(s.path.clone(), ctx);
            }
            self.saved = Some(r);
        }
        if let Some(r) = self.batch.poll() {
            match r {
                Ok(l) => self.batched = l,
                Err(()) => self.error = Some(t.tx("A gravação em lote parou por um erro interno. Parte dos arquivos pode já ter sido alterada.", "Saving the batch stopped on an internal error. Some of the files may already be changed.").into()),
            }
        }
        if let Some(r) = self.disk.poll() {
            let broke = || t.tx("A gravação parou por um erro interno.", "Saving stopped on an internal error.").to_string();
            let (did, now, of) = r.unwrap_or_else(|()| (Err(broke()), Err(broke()), PathBuf::new()));
            match did {
                Ok(k) => self.done = Some(t.t(k).into()),
                Err(e) => self.error = Some(e),
            }
            // what was typed in the fields stays, and another file opened meanwhile keeps its own dates
            match (&mut self.open, now) {
                (Some(o), Ok(_)) if o.info.path != of => {}
                (Some(o), Ok(d)) => (o.disk, o.info.disk) = (OnDisk::of(&d), d),
                (_, Err(e)) => self.error = Some(e),
                _ => {}
            }
        }
        if let (Some(p), Some(o)) = (self.ask_cover.poll(), &mut self.open) {
            o.edit.cover = Cover::New(p);
        }
        if let (Some(p), Some(o)) = (self.ask_as.poll(), &self.open) {
            self.write(ctx, t, Edit { out: Some(p), ..o.pending() });
        }
        if let (Some(l), Some(o)) = (self.ask_others.poll(), &self.open) {
            self.start_batch(ctx, t, l, o.pending());
        }
        let l = self.ask.poll().unwrap_or_else(|| ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect()));
        if !self.save.running() && !self.batch.running() {
            self.take(l, ctx);
        }
    }
    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(n) = self.next.take_if(|_| self.open.as_ref().is_none_or(|o| o.pending().changes() == 0)) {
            self.go(n, ctx);
        }
        if let Some(n) = self.next.clone() {
            match ui::confirm(ctx, t, "meta-next", t.tx("Descartar as alterações?", "Discard the changes?"), t.tx("Há alterações que ainda não foram gravadas neste arquivo.", "There are changes not yet saved to this file."), t.tx("Descartar", "Discard")) {
                Some(true) => {
                    self.next = None;
                    self.go(n, ctx);
                }
                Some(false) => self.next = None,
                None => {}
            }
        }
        if let Some(n) = self.remove.clone() {
            match ui::confirm(ctx, t, "meta-stream", t.t("metax.streamRemove"), &t.t("metax.streamConfirm").replace("{name}", &n), t.t("metax.streamRemove")) {
                Some(true) => {
                    self.remove = None;
                    self.on_disk(ctx, move |p| meta::remove_stream(p, &n).map(|()| "metax.streamRemoved"));
                }
                Some(false) => self.remove = None,
                None => {}
            }
        }
    }
}
/// Where the result goes, for every way of saving.
fn where_to(ui: &mut Ui, t: &I18n, copy: &mut bool, backup: &mut bool, keep_dates: &mut bool) {
    ui.horizontal_wrapped(|ui| {
        ui::choice(ui, copy, true, t.tx("Em uma cópia", "In a copy"));
        ui::choice(ui, copy, false, t.tx("No próprio arquivo", "In the file itself"));
        ui.add_space(6.0);
        if !*copy {
            ui::check(ui, backup, t.tx("Guardar o original como .bak", "Keep the original as .bak"));
            ui.add_space(6.0);
        }
        ui::check(ui, keep_dates, t.tx("Manter as datas do arquivo", "Keep the file dates"));
    });
}
/// What a copy has at the end of its name.
fn tail(t: &I18n, strip: bool) -> &str {
    if strip { t.tx(" (sem dados)", " (clean)") } else { t.tx(" (editado)", " (edited)") }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        self.answers(&ctx, t);
        self.questions(&ctx, t);
        let busy = self.read.running() || self.save.running() || self.batch.running();
        let mut list = false;
        ui::head(ui, t, |ui| {
            if self.open.is_some() || !self.many.is_empty() {
                if ui::act(ui, "FolderOpen", t.tx("Abrir outro", "Open another"), !busy).clicked() {
                    self.pick(&ctx, t, "", &[]);
                }
                list = self.open.is_some() && !self.many.is_empty() && ui::act(ui, "ArrowLeft", t.tx("Lista", "List"), !busy).clicked();
            }
            if self.read.running() && self.open.is_some() {
                ui::spinner(ui);
            }
        });
        if list {
            self.ask(Next::List, &ctx);
        }
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        if let Some(d) = &self.done {
            ui::notice(ui, P.ok, d);
        }
        if self.open.is_none() {
            if self.read.running() {
                ui::skeleton(ui, vec2(ui.available_width(), 150.0));
                ui::grid(ui, 280.0, 6, |ui, _| drop(ui::skeleton(ui, vec2(ui.available_width(), 58.0))));
            } else if self.many.is_empty() {
                self.first(ui, t);
            } else {
                self.several(ui, t);
            }
            return;
        }
        self.results(ui, t);
        self.hero(ui, t);
        ui.add_space(8.0);
        let Some(o) = &self.open else { return };
        let tags: usize = o.info.groups.iter().map(|g| g.1.len()).sum();
        let all = format!("{} {tags}", t.tx("Todos os dados", "All data"));
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Fields, "Edit3", t.tx("Campos", "Fields")), (Tab::Tags, "List", &all), (Tab::File, "HardDrive", t.tx("Arquivo", "File")), (Tab::Hex, "Hash", t.tx("Primeiros bytes", "First bytes"))]);
        ui.add_space(4.0);
        match self.tab {
            Tab::Fields => self.fields(ui, t),
            Tab::Tags => ui::card(ui, |ui| self.tags(ui, t)),
            Tab::File => self.file(ui, t),
            Tab::Hex => ui::card(ui, |ui| {
                ui::help(ui, &format!("{}: {} ({})", t.t("metax.hexDetected"), o.info.kind.ty.label, o.info.kind.ty.mime));
                egui::ScrollArea::horizontal().id_salt("meta-hex").show(ui, |ui| ui.add(egui::Label::new(RichText::new(kind::hex(&o.info.kind.head)).font(theme::mono(12.0))).extend()));
            }),
        }
        self.foot(ui, t);
    }
    /// "file:" and paths separated by "|"; also the name of a part of the page.
    fn open_tab(&mut self, tab: &str) {
        match tab {
            "fields" => self.tab = Tab::Fields,
            "tags" => self.tab = Tab::Tags,
            "disk" => self.tab = Tab::File,
            "bytes" => self.tab = Tab::Hex,
            f => {
                let l: Vec<PathBuf> = f.strip_prefix("file:").unwrap_or(f).split('|').map(PathBuf::from).filter(|p| p.is_absolute()).collect();
                if l.len() > 1 {
                    self.many = l;
                    self.batched.clear();
                    if self.open.as_ref().is_none_or(|o| o.pending().changes() == 0) {
                        self.open = None;
                    }
                } else { self.next = l.into_iter().next().map(Next::File) }
            }
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        (self.save.running() || self.batch.running()).then(|| (t.tx("Gravando", "Saving").into(), P.ok))
    }
    /// Closing in the middle: the program that writes ends and the unfinished file goes, instead of staying beside the user's.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.stop.store(true, Relaxed);
        let (mut a, mut b) = (std::mem::take(&mut self.save), std::mem::take(&mut self.batch));
        (a.running() || b.running()).then(|| Box::new(move || {
            for _ in 0..400 {
                let _ = (a.poll(), b.poll());
                if !a.running() && !b.running() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }) as Box<dyn FnOnce() + Send>)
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
        let r = apply(vec![f[0].clone(), f[1].clone(), t.0.join("c.bin")], &e, Some("_edited"), &AtomicUsize::new(0), &AtomicBool::new(false));
        assert_eq!(r.iter().map(|x| x.1.is_none()).collect::<Vec<_>>(), [true, true, false]);
        assert_eq!(std::fs::read(t.0.join("a_edited.png")).unwrap(), b"mine");
        let i = meta::read(&t.0.join("a_edited (2).png")).unwrap();
        assert_eq!(i.values[0], "Olá");
        // cancelled: no file, not even an unfinished one
        let before = std::fs::read_dir(&t.0).unwrap().count();
        assert_eq!(apply(vec![f[0].clone()], &e, Some("_edited"), &AtomicUsize::new(0), &AtomicBool::new(true))[0].1, Some(Fail::Cancelled));
        assert_eq!(meta::write(&f[0], &e, &AtomicBool::new(true)).unwrap_err(), Fail::Cancelled);
        assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), before);
        let mut o = Open::new(i);
        assert_eq!(o.pending().changes(), 0);
        o.values[0].clear();
        assert_eq!(o.pending().fields["title"], "");
    }
    /// What is personal depends on what the file is: the artist of a photo is somebody, the one of a song is the song.
    #[test]
    fn what_a_file_tells() {
        assert_eq!((personal(Family::Image, "IFD0:Artist"), personal(Family::Audio, "ID3v2_3:Artist")), (Some(Person), None));
        assert_eq!((personal(Family::Office, "lastModifiedBy"), personal(Family::Image, "MakerNotes:LensSerialNumber"), personal(Family::Audio, "GPSLatitude")), (Some(Person), Some(Serial), Some(Place)));
        assert_eq!((personal(Family::Image, "File:ImageWidth"), personal(Family::Image, "title")), (None, None));
        let t = tool::Temp::new().unwrap();
        let f = t.0.join("a.jpg");
        image::RgbImage::new(8, 8).save(&f).unwrap();
        let mut e = Edit { fields: [("artist".to_string(), "Kaneko".to_string()), ("creationDate".into(), "2026-01-02 03:04:05".into())].into(), ..Default::default() };
        e.out = Some(t.0.join("b.jpg"));
        meta::write(&f, &e, &AtomicBool::new(false)).unwrap();
        let i = meta::read(&t.0.join("b.jpg")).unwrap();
        let l = tells(&i);
        assert_eq!(l.iter().map(|x| x.0).collect::<Vec<_>>(), [Person, When]);
        assert_eq!(l[0].1, "Kaneko");
        // and all of it goes with one button
        assert_eq!(apply(vec![i.path], &Edit { strip: true, ..Default::default() }, Some(" (clean)"), &AtomicUsize::new(0), &AtomicBool::new(false))[0].1, None);
        assert!(tells(&meta::read(&t.0.join("b (clean).jpg")).unwrap()).is_empty());
    }
    /// The whole screen: the file opens, the button cleans it, and what is shown is the clean copy.
    #[test]
    fn screen_cleans_a_photo() {
        use egui_kittest::kittest::Queryable;
        let t = tool::Temp::new().unwrap();
        let (a, b) = (t.0.join("x.jpg"), t.0.join("foto.jpg"));
        image::RgbImage::new(30, 20).save(&a).unwrap();
        let e = Edit { fields: [("artist".to_string(), "Kaneko".to_string())].into(), out: Some(b.clone()), ..Default::default() };
        meta::write(&a, &e, &AtomicBool::new(false)).unwrap();
        let mut p = Page::default();
        dh_core::Page::open_tab(&mut p, &format!("file:{}", b.display()));
        let mut h = crate::harness(p, I18n::new(dh_core::i18n::Lang::Pt));
        let until = |h: &mut egui_kittest::Harness<Page>, what: &str| {
            for _ in 0..1500 {
                h.step();
                if h.query_by_label_contains(what).is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("{what}");
        };
        until(&mut h, "Pessoa: Kaneko");
        h.get_by_label("Remover dados pessoais").click();
        until(&mut h, "Nada pessoal encontrado");
        assert!(t.0.join("foto (sem dados).jpg").is_file());
        assert_eq!(meta::read(&b).unwrap().values[2], "Kaneko", "the original stays");
        // what was typed is not lost by going back to the list of the others
        h.state_mut().many = vec![a, b];
        h.state_mut().open.as_mut().unwrap().values[0] = "typed".into();
        until(&mut h, "Lista");
        h.get_by_label("Lista").click();
        until(&mut h, "Descartar as alterações?");
        assert!(h.state().open.is_some());
        h.get_by_label("Descartar").click();
        until(&mut h, "Clique em um para ver o que ele conta");
        assert!(h.state().open.is_none());
    }
}
