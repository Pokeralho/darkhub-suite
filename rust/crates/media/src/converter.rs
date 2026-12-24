//! File converter screen, its queue, and the archives.
use crate::{docs, img, media, tool};
use dh_core::{Cx, i18n::I18n, settings, sys, theme::{self, P}, ui::{self, Job}};
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type R<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Image,
    Audio,
    Video,
    Document,
    Archive,
}
use Kind::*;

const ARCHIVE: &[&str] = &["zip", "tar", "gz", "tgz", "bz2", "xz", "rar", "7z"];
const TAGS: &[(&str, &str)] = &[("dds", "Games"), ("exr", "HDR"), ("hdr", "HDR")];

fn kind(f: &Path) -> Kind {
    let e = tool::ext(f);
    let e = e.as_str();
    if f.is_dir() || ARCHIVE.contains(&e) {
        Archive
    } else if [img::NATIVE, img::RAW, img::OTHER].iter().any(|l| l.contains(&e)) {
        Image
    } else if media::AUDIO.contains(&e) {
        Audio
    } else if media::VIDEO.contains(&e) {
        Video
    } else {
        Document
    }
}

/// Image and Video would take a file of the other kind and give a single frame of it.
fn fits(k: Kind, f: &Path) -> bool {
    match k {
        Image => !matches!(kind(f), Audio | Video),
        Video => kind(f) != Image || tool::ext(f) == "gif",
        _ => true,
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
struct Made {
    files: Vec<PathBuf>,
    how: String,
    gpu: bool,
    /// Subtitles that the format does not take.
    lost: bool,
}
#[derive(Clone, Debug, PartialEq)]
enum State {
    Waiting,
    Working { how: String, gpu: bool, part: Option<f32>, speed: f64 },
    Done { made: Made, bytes: u64, seconds: f64 },
    Failed(String),
    Cancelled,
}
#[derive(Clone)]
struct Order {
    kind: Kind,
    files: Vec<PathBuf>,
    dir: PathBuf,
    to: String,
    image: img::Options,
    media: media::Options,
    home: PathBuf,
}

/// Does the whole queue. A file that fails does not stop the others, and no file that exists is replaced.
fn work(o: &Order, states: &Mutex<Vec<State>>, cancel: &AtomicBool) {
    let set = |i: usize, s: State| states.lock().unwrap_or_else(|e| e.into_inner())[i] = s;
    let began = Mutex::new(vec![None; o.files.len()]);
    let start = |i: usize| {
        began.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(Instant::now());
        set(i, State::Working { how: String::new(), gpu: false, part: None, speed: 0.0 });
    };
    let end = |i: usize, r: R<Made>| {
        let seconds = began.lock().unwrap_or_else(|e| e.into_inner())[i].map_or(0.0, |t: Instant| t.elapsed().as_secs_f64());
        set(i, match r {
            Ok(made) => State::Done { bytes: made.files.iter().filter_map(|f| f.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum(), made, seconds },
            Err(_) if cancel.load(Relaxed) => State::Cancelled,
            Err(e) => State::Failed(e),
        });
    };
    let all = |e: String| (0..o.files.len()).for_each(|i| end(i, Err(e.clone())));
    if let Err(e) = std::fs::create_dir_all(&o.dir) {
        return all(e.to_string());
    }
    let files = |files| Made { files, ..Default::default() };
    let mut taken = vec![];
    match o.kind {
        Image => {
            let names: Vec<PathBuf> = o.files.iter().map(|f| tool::free_name(&o.dir, &tool::stem(f), &o.to, &mut taken)).collect();
            let tmp = match tool::Temp::beside(&o.dir) {
                Ok(t) => t,
                Err(e) => return all(e),
            };
            let next = AtomicUsize::new(0);
            let n = (std::thread::available_parallelism().map_or(1, |n| n.get()) / 4).clamp(1, 4);
            std::thread::scope(|s| {
                for _ in 0..n {
                    s.spawn(|| {
                        while let Some(f) = (!cancel.load(Relaxed)).then(|| next.fetch_add(1, Relaxed)).filter(|i| *i < o.files.len()) {
                            start(f);
                            if !fits(Image, &o.files[f]) {
                                end(f, Err("kind".into()));
                                continue;
                            }
                            // a strange picture that breaks a decoder must not take the queue with it
                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| img::convert(&o.files[f], &tmp.0.join(format!("{f}.{}", o.to)), &o.image, cancel))).unwrap_or_else(|_| Err("panic".into()));
                            let r = r.and_then(|()| tool::place(&tmp.0.join(format!("{f}.{}", o.to)), &names[f]));
                            end(f, r.map(|()| files(vec![names[f].clone()])));
                        }
                    });
                }
            });
        }
        Audio | Video => {
            let hw = if o.media.encoder == "cpu" || o.kind == Audio { &[][..] } else { media::hardware() };
            for (i, f) in o.files.iter().enumerate() {
                if cancel.load(Relaxed) {
                    break;
                }
                start(i);
                let one = || -> R<Made> {
                    if !fits(o.kind, f) {
                        return Err("kind".into());
                    }
                    let p = media::probe(f, cancel)?;
                    let plan = media::plan(f, &p, &o.to, &o.media, hw)?;
                    let tmp = tool::Temp::beside(&o.dir)?;
                    let out = tmp.0.join(format!("out.{}", plan.ext));
                    let how = media::run(&plan, p.seconds, &out, o.media.gentle, cancel, |a, part, speed| set(i, State::Working { how: a.how.clone(), gpu: a.gpu, part, speed }))?;
                    let name = tool::free_name(&o.dir, &tool::stem(f), &plan.ext, &mut vec![]);
                    tool::place(&out, &name)?;
                    Ok(Made { files: vec![name], how: how.how, gpu: how.gpu, lost: plan.lost })
                };
                end(i, one());
            }
        }
        Document => {
            let names: Vec<PathBuf> = o.files.iter().map(|f| tool::free_name(&o.dir, &tool::stem(f), &o.to, &mut taken)).collect();
            let r = docs::convert(&o.files, &o.to, &names, &o.home, cancel, &|i, e| match e {
                docs::Event::Working => start(i),
                docs::Event::Done(v) => end(i, Ok(files(v))),
                docs::Event::Failed(e) => end(i, Err(e)),
            });
            if let (Err(e), false) = (r, cancel.load(Relaxed)) {
                all(e);
            }
        }
        Archive if o.to == "extract" => {
            for (i, f) in o.files.iter().enumerate() {
                if cancel.load(Relaxed) {
                    break;
                }
                start(i);
                end(i, extract(f, &o.dir, cancel).map(|d| files(vec![d])));
            }
        }
        Archive => {
            (0..o.files.len()).for_each(start);
            let r = compress(&o.files, &o.dir, &o.to, cancel);
            (0..o.files.len()).for_each(|i| end(i, r.clone().map(|p| files(vec![p]))));
        }
    }
    if cancel.load(Relaxed) {
        for s in states.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter(|s| matches!(s, State::Waiting | State::Working { .. })) {
            *s = State::Cancelled;
        }
    }
}

// ---- archives, with the bsdtar that comes with Windows

fn bsdtar(args: &[String], cancel: &AtomicBool) -> R<()> {
    let mut c = tool::gentle(&PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot")?).join(r"System32\tar.exe"));
    c.args(args);
    let o = tool::run(c, vec![], Duration::from_secs(6 * 3600), cancel)?;
    if o.ok() { Ok(()) } else { Err(o.why()) }
}
/// "-C folder name...". Files with the same name keep their folders: flat, one would replace the other when extracted.
fn operands(files: &[PathBuf]) -> R<Vec<String>> {
    // "-x" and "@y" would be read as options
    let plain = |s: String| if s.starts_with(['-', '@']) { format!("./{s}") } else { s };
    let mut names: Vec<String> = files.iter().map(|f| tool::name(f).to_lowercase()).collect();
    names.sort();
    if let Some(same) = names.windows(2).find(|w| w[0] == w[1]) {
        let mut base = files[0].parent().ok_or("path")?;
        while !files.iter().all(|f| f.starts_with(base)) {
            base = base.parent().ok_or_else(|| format!("same-name: {}", same[0]))?;
        }
        let mut v = vec!["-C".into(), base.display().to_string()];
        v.extend(files.iter().filter_map(|f| f.strip_prefix(base).ok()).map(|f| plain(f.display().to_string().replace('\\', "/"))));
        return Ok(v);
    }
    let mut v = vec![];
    let mut dir = None;
    for f in files {
        let d = f.parent().ok_or("path")?;
        if dir != Some(d) {
            v.extend(["-C".into(), d.display().to_string()]);
            dir = Some(d);
        }
        v.push(plain(tool::name(f)));
    }
    Ok(v)
}
fn compress(files: &[PathBuf], dir: &Path, to: &str, cancel: &AtomicBool) -> R<PathBuf> {
    let tmp = tool::Temp::beside(dir)?;
    let out = tmp.0.join(format!("a.{to}"));
    let mut a = vec!["-a".to_string(), "-c".into(), "-f".into(), out.display().to_string(), "--".into()];
    a.extend(operands(files)?);
    bsdtar(&a, cancel)?;
    let base = if files.len() == 1 { tool::stem(&files[0]) } else { files[0].parent().map(tool::name).filter(|n| !n.contains(['\\', '/', ':'])).unwrap_or_else(|| "DarkHub".into()) };
    let name = tool::free_name(dir, &base, to, &mut vec![]);
    tool::place(&out, &name)?;
    Ok(name)
}
/// Each archive in a new folder with its name, so nothing that exists is replaced.
fn extract(f: &Path, dir: &Path, cancel: &AtomicBool) -> R<PathBuf> {
    let mut base = tool::stem(f);
    if let Some(b) = base.to_lowercase().strip_suffix(".tar") {
        base.truncate(b.len());
    }
    let tmp = tool::Temp::beside(dir)?;
    let at = tmp.0.join("x");
    std::fs::create_dir(&at).map_err(|e| e.to_string())?;
    let r = bsdtar(&["-x".into(), "-f".into(), f.display().to_string(), "-C".into(), at.display().to_string()], cancel);
    if let Err(e) = r {
        // a .gz with one plain file inside is not an archive for tar
        if tool::ext(f) != "gz" || cancel.load(Relaxed) {
            return Err(e);
        }
        let mut i = flate2::read::MultiGzDecoder::new(std::fs::File::open(f).map_err(|e| e.to_string())?);
        let mut o = std::fs::File::create(at.join(tool::stem(f))).map_err(|e| e.to_string())?;
        std::io::copy(&mut i, &mut o).map_err(|_| e)?;
    }
    if let Ok(mark) = std::fs::read(format!("{}:Zone.Identifier", f.display())) {
        from_internet(&at, &mark);
    }
    let to = tool::free_name(dir, &base, "", &mut vec![]);
    tool::place(&at, &to)?;
    Ok(to)
}

/// What comes out of an archive of the internet is from the internet too: Windows warns before opening it.
fn from_internet(dir: &Path, mark: &[u8]) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, Ok(kind)) = (e.path(), e.file_type()) else { continue };
        if kind.is_dir() {
            from_internet(&p, mark);
        } else if let (true, Ok(m)) = (kind.is_file(), e.metadata()) {
            let mut free = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)] // Windows: only the attribute
            free.set_readonly(false);
            let _ = std::fs::set_permissions(&p, free);
            let _ = std::fs::write(format!("{}:Zone.Identifier", p.display()), mark); // drives without NTFS have nowhere to keep it
            if let (Ok(f), Ok(at)) = (std::fs::File::options().write(true).open(&p), m.modified()) {
                let _ = f.set_modified(at);
            }
            let _ = std::fs::set_permissions(&p, m.permissions());
        }
    }
}

// ---- screen

#[derive(Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Prefs {
    image: img::Options,
    media: media::Options,
}
#[derive(Default)]
pub struct Page {
    prefs: Prefs,
    saved: Option<Prefs>,
    files: Vec<PathBuf>,
    kind: Option<Kind>,
    to: String,
    dir: Option<PathBuf>,
    /// Chosen by the user, and not the folder of the first file.
    dir_picked: bool,
    office: bool,
    /// The documents' formats depend on the queue.
    formats: Vec<&'static str>,
    states: Arc<Mutex<Vec<State>>>,
    cancel: Arc<AtomicBool>,
    job: Job<()>,
    crashed: bool,
    hardware: Job<Vec<&'static str>>,
    cards: Option<Vec<&'static str>>,
}

fn why(t: &I18n, e: &str) -> String {
    match e.split(':').next().unwrap_or("") {
        "no-video" => t.tx("Este arquivo não tem vídeo.", "This file has no video.").into(),
        "no-audio" => t.tx("Este arquivo não tem som.", "This file has no sound.").into(),
        "no-text" => t.tx("Este PDF não tem texto, só imagens. Converta para PNG e use o OCR de Imagem.", "This PDF has no text, only pictures. Convert it to PNG and use Image OCR.").into(),
        "kind" => t.tx("Este arquivo é de outro tipo. Converta-o separado, na aba dele.", "This is a file of another kind. Convert it apart, on its own tab.").into(),
        "password" => t.tx("Este PDF pede senha.", "This PDF asks for a password.").into(),
        "office-missing" | "LibreOffice?" => t.t("conv.engine.loMissing").into(),
        "office" => t.tx("O LibreOffice não conseguiu abrir ou salvar este arquivo.", "LibreOffice could not open or save this file.").into(),
        "same-name" => format!("{} {}", t.tx("Há dois arquivos com o mesmo nome em unidades diferentes. Compacte-os separadamente:", "Two files on different drives have the same name. Compress them separately:"), e.split_once(':').map_or("", |x| x.1)),
        "timeout" => t.tx("Demorou demais e foi interrompido.", "It took too long and was stopped.").into(),
        "text?" => t.tx("Este arquivo não é de texto.", "This is not a text file.").into(),
        x @ ("ffmpeg?" | "texconv?" | "dcraw_emu?" | "exiftool?") => format!("{} ({})", t.tx("Falta um componente do DarkHub. Reinstale o aplicativo.", "A DarkHub component is missing. Reinstall the app."), x.trim_end_matches('?')),
        "WebView2" => t.tx("O WebView2 do Windows não respondeu. Tente de novo.", "Windows' WebView2 did not answer. Try again.").into(),
        "metadata" => t.tx("Os metadados não puderam ser copiados. Desmarque essa opção e tente de novo.", "The metadata could not be copied. Turn that option off and try again.").into(),
        x if x.starts_with("> ") => format!("{} ({})", t.tx("A imagem é grande demais para este formato.", "The picture is too large for this format."), x.trim_start_matches("> ")),
        "panic" | "PDF?" | "PDF" | "EPUB" | "bitmap" | "page" | "size" => t.tx("Este arquivo está danificado ou usa um recurso que não é lido aqui.", "This file is damaged or uses something that cannot be read here.").into(),
        _ => e.into(),
    }
}

impl Page {
    fn choose(&mut self, k: Kind) {
        self.kind = Some(k);
        self.refresh();
        let want = match k { Image => "png", Audio => "mp3", Video => "mp4", Document => "pdf", Archive => if self.files.iter().all(|f| ARCHIVE.contains(&tool::ext(f).as_str())) && !self.files.is_empty() { "extract" } else { "zip" } };
        self.to = if self.formats.contains(&want) { want } else { self.formats.first().copied().unwrap_or("") }.into();
    }
    fn refresh(&mut self) {
        self.office = tool::soffice().is_some();
        if self.files.is_empty() && !self.dir_picked {
            self.dir = None;
        }
        self.formats = match self.kind {
            Some(Image) => img::OUTPUTS.to_vec(),
            Some(Audio) => media::AUDIO_OUT.to_vec(),
            Some(Video) => media::VIDEO_OUT.to_vec(),
            Some(Document) => {
                let e: Vec<String> = self.files.iter().map(|f| tool::ext(f)).collect();
                docs::targets(e.iter().map(String::as_str))
            }
            Some(Archive) => vec!["zip", "tar.gz", "extract"],
            None => vec![],
        };
        if !self.formats.contains(&self.to.as_str()) {
            self.to = self.formats.first().copied().unwrap_or("").into();
        }
    }
    fn add(&mut self, v: Vec<PathBuf>) {
        let first = self.files.is_empty();
        for f in v {
            if !self.files.contains(&f) && f.exists() {
                self.files.push(f);
            }
        }
        let Some(f) = self.files.first() else { return };
        if self.dir.is_none() {
            self.dir = f.parent().map(Into::into);
        }
        if first {
            self.choose(kind(&self.files[0].clone()));
        }
        self.refresh();
        self.states.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    fn start(&mut self, ctx: &egui::Context) {
        let (Some(kind), Some(dir)) = (self.kind, self.dir.clone()) else { return };
        let o = Order { kind, files: self.files.clone(), dir, to: self.to.clone(), image: self.prefs.image.clone(), media: self.prefs.media.clone(), home: settings::data_dir().join("converter") };
        *self.states.lock().unwrap_or_else(|e| e.into_inner()) = vec![State::Waiting; o.files.len()];
        self.cancel = Arc::default();
        self.crashed = false;
        let (s, c) = (self.states.clone(), self.cancel.clone());
        self.job.start(ctx, move || {
            let _busy = dh_core::proc::Busy::new("a conversão de arquivos", "the file conversion");
            work(&o, &s, &c)
        });
    }

    fn queue(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.job.running();
        ui.horizontal(|ui| {
            ui::section(ui, &format!("{} ({})", t.t("conv.queue"), self.files.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.files.is_empty() && ui::button(ui, t.t("conv.clear"), !busy).clicked() {
                    self.files.clear();
                    self.states.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    self.refresh();
                }
                if ui::button(ui, t.t("conv.pick"), !busy).clicked() {
                    let all: Vec<&str> = [img::NATIVE, img::RAW, img::OTHER, media::AUDIO, media::VIDEO, ARCHIVE].concat().into_iter().chain(docs::inputs()).collect();
                    if let Some(v) = rfd::FileDialog::new().set_title(t.t("conv.pickTitle")).add_filter(t.t("conv.filterAll"), &all).add_filter("*", &["*"]).pick_files() {
                        self.add(v);
                    }
                }
                if matches!(self.kind, Some(Archive)) && ui::button(ui, t.tx("Selecionar pasta", "Select folder"), !busy).clicked() {
                    if let Some(v) = rfd::FileDialog::new().pick_folders() {
                        self.add(v);
                    }
                }
            });
        });
        if self.files.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| ui::help(ui, t.t("conv.drop")));
            ui.add_space(24.0);
        }
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut gone = None;
        egui::ScrollArea::vertical().id_salt("conv-queue").max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, f) in self.files.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        if !busy {
                            let r = ui.add(egui::Button::image(ui::icon_image("X", 12.0, P.muted)).frame(false)).on_hover_text(t.t("conv.remove"));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {}", t.t("conv.remove"), tool::name(f))));
                            if r.clicked() {
                                gone = Some(i);
                            }
                        }
                        ui.add(egui::Label::new(RichText::new(tool::name(f)).color(P.strong)).truncate()).on_hover_text(f.display().to_string());
                    });
                    let badge = |how: &str, gpu: bool| match how {
                        "" | "gif" => String::new(),
                        "copy" => t.t("conv.copyBadge").into(),
                        h => format!("{} {h}", t.t(if gpu { "conv.gpuBadge" } else { "conv.cpuBadge" })),
                    };
                    let line = |v: Vec<String>| v.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                    match states.get(i) {
                        None | Some(State::Waiting) => {}
                        Some(State::Cancelled) => drop(ui::help(ui, t.t("conv.cancelled"))),
                        Some(State::Failed(e)) => drop(ui.colored_label(P.bad, why(t, e))),
                        Some(State::Working { how, gpu, part, speed }) => {
                            if let Some(p) = part {
                                ui::bar(ui, *p, P.corona, ui.available_width());
                            }
                            ui::help(ui, &line(vec![
                                part.map_or_else(|| t.t("conv.progress.encode").into(), |p| format!("{}%", t.num(f64::from(p) * 100.0, 0))),
                                if *speed > 0.0 { t.t("conv.progress.speed").replace("{x}", &t.num(*speed, 1)) } else { String::new() },
                                badge(how, *gpu),
                            ]));
                        }
                        Some(State::Done { made: Made { files, how, gpu, lost }, bytes, seconds }) => {
                            ui.horizontal(|ui| {
                                ui.colored_label(P.ok, t.t("conv.ok"));
                                let more = if files.len() > 1 { format!(" (+{})", files.len() - 1) } else { String::new() };
                                if ui.link(format!("{}{more}", files.first().map(|f| tool::name(f)).unwrap_or_default())).on_hover_text(t.t("youtube.showInFolder")).clicked() {
                                    if let Some(f) = files.first() {
                                        sys::show_in_folder(f);
                                    }
                                }
                            });
                            ui::help(ui, &line(vec![badge(how, *gpu), format!("{} s", t.num(*seconds, 1)), if *bytes > 0 { t.bytes(*bytes as f64) } else { String::new() }]));
                            if *lost {
                                ui.colored_label(P.warn, t.tx("Parte das legendas não cabe neste formato e ficou de fora. O MKV guarda todas.", "Some subtitles do not fit this format and were left out. MKV keeps them all."));
                            }
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });
        if let Some(i) = gone {
            self.files.remove(i);
            self.states.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.refresh();
        }
        ui.add_space(8.0);
        ui.label(RichText::new(t.t("conv.outDir")).size(12.0).color(P.muted));
        ui.horizontal(|ui| {
            if ui::button(ui, t.t("conv.outDirPick"), !busy).clicked() {
                let mut d = rfd::FileDialog::new().set_title(t.t("conv.outDirTitle"));
                if let Some(p) = &self.dir {
                    d = d.set_directory(p);
                }
                if let Some(d) = d.pick_folder() {
                    (self.dir, self.dir_picked) = (Some(d), true);
                }
            }
            ui.add(egui::Label::new(RichText::new(self.dir.as_ref().map_or_else(|| "--".into(), |d| d.display().to_string())).font(theme::mono(12.0)).color(P.soft)).truncate());
        });
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n) {
        let to = self.to.clone();
        let choice = |ui: &mut Ui, label: &str, now: &mut u32, list: &[(u32, String)]| {
            ui.horizontal_wrapped(|ui| {
                ui.label(label);
                for (v, name) in list {
                    dh_core::ui::choice(ui, now, *v, name);
                }
            });
        };
        let (i, m) = (&mut self.prefs.image, &mut self.prefs.media);
        match self.kind {
            Some(Image) => {
                if ["jpg", "webp", "avif"].contains(&to.as_str()) {
                    if to != "jpg" {
                        dh_core::ui::check(ui, &mut i.lossless, t.t("conv.opt.lossless"));
                    }
                    ui.add_enabled_ui(to == "jpg" || !i.lossless, |ui| ui.horizontal(|ui| {
                        let l = ui.label(t.t("conv.opt.quality"));
                        ui.add(egui::Slider::new(&mut i.quality, 20..=100)).labelled_by(l.id);
                    }));
                }
                if to == "jxl" {
                    ui::help(ui, t.tx("Gravado sem perdas.", "Saved without loss."));
                }
                if to == "dds" {
                    ui.horizontal(|ui| {
                        let l = ui.label(t.t("conv.opt.ddsFormat"));
                        dh_core::ui::combo("conv-dds").selected_text(t.t(&format!("conv.opt.dds.{}", i.dds))).width(230.0).show_ui(ui, |ui| {
                            for d in img::DDS {
                                dh_core::ui::choice(ui, &mut i.dds, d.to_string(), t.t(&format!("conv.opt.dds.{d}")));
                            }
                        }).response.labelled_by(l.id);
                    });
                    dh_core::ui::check(ui, &mut i.srgb, t.t("conv.opt.srgb"));
                    dh_core::ui::check(ui, &mut i.mipmaps, t.t("conv.opt.mipmaps"));
                }
                if to != "ico" && to != "cur" {
                    ui.label(t.t("conv.opt.resize"));
                    ui.horizontal(|ui| {
                        for (k, v) in [("conv.opt.width", &mut i.width), ("conv.opt.height", &mut i.height)] {
                            let l = ui.label(t.t(k));
                            ui.add(egui::DragValue::new(v).range(0..=30000).custom_formatter(|v, _| if v == 0.0 { "auto".into() } else { format!("{v}") }).custom_parser(|s| s.parse().ok().or(Some(0.0)))).labelled_by(l.id);
                        }
                    });
                }
                dh_core::ui::check(ui, &mut i.keep_metadata, t.t("conv.opt.keepMeta"));
            }
            Some(Video) if to == "gif" => {
                let n = |l: &[u32]| l.iter().map(|v| (*v, v.to_string())).collect::<Vec<_>>();
                choice(ui, t.t("conv.opt.gifFps"), &mut m.gif_fps, &n(&[10, 15, 20, 24]));
                choice(ui, t.t("conv.opt.gifWidth"), &mut m.gif_width, &n(&[320, 480, 640, 800]));
            }
            Some(Video) if to != "mp3" => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t.t("conv.opt.preset"));
                    for p in ["fast", "balanced", "high"] {
                        dh_core::ui::choice(ui, &mut m.preset, p.into(), t.t(&format!("conv.opt.preset.{p}")));
                    }
                });
                let list = |l: &[u32], s: &str| std::iter::once((0, t.t("conv.opt.source").to_string())).chain(l.iter().map(|v| (*v, format!("{v}{s}")))).collect::<Vec<_>>();
                choice(ui, t.t("conv.opt.resolution"), &mut m.height, &list(&[2160, 1440, 1080, 720, 480], "p"));
                choice(ui, t.t("conv.opt.fps"), &mut m.fps, &list(&[60, 30, 24], ""));
                dh_core::ui::check(ui, &mut m.copy, t.t("conv.opt.copy"));
                dh_core::ui::fold(t.tx("Avançado", "Advanced")).id_salt("conv-adv").show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t.t("conv.opt.codec"));
                        let l = media::codecs(&to);
                        if !l.contains(&m.codec.as_str()) {
                            m.codec = "auto".into();
                        }
                        dh_core::ui::choice(ui, &mut m.codec, "auto".into(), t.t("conv.opt.codecAuto"));
                        if l.len() > 1 {
                            for c in l {
                                dh_core::ui::choice(ui, &mut m.codec, c.to_string(), c.to_uppercase());
                            }
                        }
                    });
                    ui.label(t.t("conv.opt.encoder"));
                    for e in ["auto", "gpu", "cpu"] {
                        ui.add_enabled_ui(e != "gpu" || self.cards.as_ref().is_none_or(|c| !c.is_empty()), |ui| dh_core::ui::radio(ui, &mut m.encoder, e.into(), t.t(&format!("conv.opt.encoder.{e}"))));
                    }
                    dh_core::ui::check(ui, &mut m.gentle, t.t("conv.opt.responsive"));
                });
            }
            Some(Audio | Video) => {
                if ["mp3", "aac", "m4a", "opus", "ogg", "wma", "ac3"].contains(&to.as_str()) {
                    choice(ui, t.t("conv.opt.bitrate"), &mut m.bitrate, &[128, 192, 256, 320].map(|v| (v, format!("{v}k"))));
                }
                dh_core::ui::check(ui, &mut m.copy, t.t("conv.opt.copy"));
            }
            _ => {}
        }
    }

    fn output(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.job.running();
        ui::section(ui, t.t("conv.output"));
        match (self.kind, &self.cards) {
            (Some(Video), Some(c)) if c.is_empty() => drop(ui::help(ui, t.t("conv.engine.gpuNone"))),
            (Some(Video), Some(c)) => drop(ui::help(ui, &t.t("conv.engine.gpuFound").replace("{list}", &c.join(", ")))),
            (Some(Document), _) if !self.office => ui::notice(ui, P.warn, t.t("conv.engine.loMissing")),
            _ => {}
        }
        if self.formats.is_empty() {
            ui::help(ui, t.t(if self.files.is_empty() { "conv.docPickFirst" } else { "conv.errNoTarget" }));
            return;
        }
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                for f in &self.formats {
                    let name = match *f {
                        "extract" => t.t("conv.arc.extract").into(),
                        f => TAGS.iter().find(|x| x.0 == f).map_or_else(|| f.to_uppercase(), |x| format!("{} ({})", f.to_uppercase(), x.1)),
                    };
                    dh_core::ui::choice(ui, &mut self.to, f.to_string(), name);
                }
            });
            let key = match (self.kind, self.to.as_str()) {
                (Some(Document), f) => format!("conv.doc.{f}"),
                (Some(Archive), "zip") => "conv.arc.zipDesc".into(),
                (Some(Archive), "extract") => "conv.arc.extractDesc".into(),
                (Some(Archive), _) => "conv.arc.targzDesc".into(),
                (Some(Video), "gif") => "conv.fmt.vgif".into(),
                (Some(Video), "mp3") => "conv.fmt.vmp3".into(),
                (_, f) => format!("conv.fmt.{f}"),
            };
            ui::help(ui, t.t(&key));
            ui.add_space(8.0);
            self.options(ui, t);
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if busy {
                dh_core::ui::spinner(ui);
                let n = self.states.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|s| !matches!(s, State::Waiting | State::Working { .. })).count();
                ui.label(format!("{} {n}/{}", t.t("conv.converting").replace("{n}", &self.files.len().to_string()), self.files.len()));
                let stopping = self.cancel.load(Relaxed);
                if ui::button(ui, t.t(if stopping { "conv.cancelling" } else { "conv.cancel" }), !stopping).clicked() {
                    self.cancel.store(true, Relaxed);
                }
            } else if ui::primary(ui, t.t("conv.convert"), !self.files.is_empty() && self.dir.is_some() && !self.to.is_empty()).clicked() {
                self.start(&ui.ctx().clone());
            }
        });
        let s = self.states.lock().unwrap_or_else(|e| e.into_inner());
        if !busy && !s.is_empty() {
            let ok = s.iter().filter(|s| matches!(s, State::Done { .. })).count();
            ui::notice(ui, if ok == s.len() { P.ok } else { P.warn }, &t.t("conv.resultsCount").replace("{ok}", &ok.to_string()).replace("{total}", &s.len().to_string()));
        }
        if self.crashed {
            ui::notice(ui, P.bad, t.tx("A conversão parou por um erro interno.", "The conversion stopped on an internal error."));
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        std::thread::spawn(tool::sweep);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        ui::title(ui, t.t("conv.title"), t.t("conv.subtitle"));
        if self.saved.is_none() {
            self.prefs = settings::load("converter");
            self.saved = Some(self.prefs.clone());
        }
        if let Some(r) = self.job.poll() {
            self.crashed = r.is_err();
        }
        if let Some(Ok(v)) = self.hardware.poll() {
            self.cards = Some(v);
        }
        if self.kind == Some(Video) && self.cards.is_none() && !self.hardware.running() {
            self.hardware.start(&ctx, || media::hardware().to_vec());
        }
        let busy = self.job.running();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        } else {
            let v: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
            if !v.is_empty() {
                self.add(v);
            }
        }
        let mut k = self.kind.unwrap_or(Image);
        ui.add_enabled_ui(!busy, |ui| ui::tabs(ui, &mut k, &[(Image, t.t("conv.cat.image")), (Audio, t.t("conv.cat.audio")), (Video, t.t("conv.cat.video")), (Document, t.t("conv.cat.document")), (Archive, t.t("conv.cat.archive"))]));
        if self.kind != Some(k) {
            self.choose(k);
        }
        ui.add_space(6.0);
        ui.columns(2, |c| {
            ui::card(&mut c[0], |ui| self.queue(ui, t));
            ui::card(&mut c[1], |ui| self.output(ui, t));
        });
        if self.saved.as_ref() != Some(&self.prefs) && !ctx.input(|i| i.pointer.any_down()) {
            let _ = settings::save("converter", &self.prefs);
            self.saved = Some(self.prefs.clone());
        }
    }
    /// Paths separated by "|" fill the queue.
    fn open_tab(&mut self, tab: &str) {
        self.add(tab.split('|').map(PathBuf::from).filter(|p| p.is_absolute()).collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn order(kind: Kind, files: Vec<PathBuf>, dir: &Path, to: &str) -> Order {
        Order { kind, files, dir: dir.into(), to: to.into(), image: Default::default(), media: Default::default(), home: dir.join("home") }
    }
    fn go(o: &Order) -> Vec<State> {
        let s = Mutex::new(vec![State::Waiting; o.files.len()]);
        work(o, &s, &AtomicBool::new(false));
        s.into_inner().unwrap()
    }
    fn first(s: &State) -> &Path {
        match s {
            State::Done { made, .. } => &made.files[0],
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn kinds() {
        for (f, k) in [("a.NEF", Image), ("a.tar.gz", Archive), ("a.flac", Audio), ("a.TS", Video), ("a.docx", Document), ("a", Document)] {
            assert_eq!(kind(Path::new(f)), k, "{f}");
        }
    }
    #[test]
    fn a_queue_never_replaces_and_survives_a_bad_file() {
        let t = tool::Temp::new().unwrap();
        let (a, sub) = (t.0.join("foto é.png"), t.0.join("sub"));
        std::fs::create_dir(&sub).unwrap();
        image::RgbImage::new(20, 10).save(&a).unwrap();
        std::fs::copy(&a, sub.join("foto é.png")).unwrap();
        std::fs::write(t.0.join("bad.png"), b"no").unwrap();
        let before = std::fs::read(&a).unwrap();
        let s = go(&order(Image, vec![a.clone(), t.0.join("bad.png"), sub.join("foto é.png")], &t.0, "png"));
        assert!(matches!(s[1], State::Failed(_)), "{s:?}");
        let mut n = [tool::name(first(&s[0])), tool::name(first(&s[2]))];
        n.sort();
        assert_eq!(n, ["foto é (2).png", "foto é (3).png"]);
        assert_eq!(std::fs::read(&a).unwrap(), before);
        let c = Mutex::new(vec![State::Waiting; 1]);
        work(&order(Image, vec![a], &t.0, "jpg"), &c, &AtomicBool::new(true));
        assert_eq!(c.into_inner().unwrap(), [State::Cancelled]);
    }
    #[test]
    fn another_kind_is_refused_and_the_folder_follows_the_queue() {
        let t = tool::Temp::new().unwrap();
        let (a, sub) = (t.0.join("a.mp4"), t.0.join("sub"));
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(&a, "x").unwrap();
        std::fs::write(sub.join("b.png"), "x").unwrap();
        assert_eq!(go(&order(Image, vec![a.clone()], &t.0, "png")), [State::Failed("kind".into())]);
        assert_eq!(go(&order(Video, vec![sub.join("b.png")], &t.0, "mp4")), [State::Failed("kind".into())]);
        assert!(fits(Video, Path::new("a.gif")) && fits(Audio, &a) && fits(Image, Path::new("no name")));
        let mut p = Page::default();
        for picked in [false, true] {
            p.dir_picked = picked;
            p.add(vec![a.clone()]);
            assert_eq!(p.dir.as_deref(), Some(t.0.as_path()));
            p.files.clear();
            p.refresh();
        }
        assert_eq!(p.dir.as_deref(), Some(t.0.as_path()), "the chosen one stays");
        (p.dir_picked, p.dir) = (false, None);
        p.add(vec![sub.join("b.png")]);
        assert_eq!(p.dir, Some(sub));
    }
    #[test]
    fn the_mark_of_the_internet_goes_along() {
        let t = tool::Temp::new().unwrap();
        let (a, out) = (t.0.join("a"), t.0.join("out"));
        std::fs::create_dir_all(a.join("b")).unwrap();
        std::fs::write(a.join("b/x.exe"), "1").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(a.join("b/x.exe")).unwrap().set_modified(old).unwrap();
        let z = first(&go(&order(Archive, vec![a], &out, "zip"))[0]).to_path_buf();
        let mark = |p: &Path| std::fs::read_to_string(format!("{}:Zone.Identifier", p.display())).ok();
        let x = go(&order(Archive, vec![z.clone()], &out, "extract"));
        assert_eq!(mark(&first(&x[0]).join("a/b/x.exe")), None);
        std::fs::write(format!("{}:Zone.Identifier", z.display()), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        let x = go(&order(Archive, vec![z], &out, "extract"));
        let f = first(&x[0]).join("a/b/x.exe");
        assert!(mark(&f).unwrap().contains("ZoneId=3"));
        assert_eq!(std::fs::read(&f).unwrap(), b"1");
        assert!(f.metadata().unwrap().modified().unwrap().duration_since(old).is_ok_and(|d| d.as_secs() < 3), "keeps its date");
    }
    #[test]
    fn archives_go_and_come_back() {
        let t = tool::Temp::new().unwrap();
        let (a, b, out) = (t.0.join("a"), t.0.join("b"), t.0.join("saída"));
        for d in [&a, &b, &out] {
            std::fs::create_dir(d).unwrap();
        }
        std::fs::write(a.join("-olá ação.txt"), "1").unwrap();
        std::fs::write(a.join("same.txt"), "2").unwrap();
        std::fs::write(b.join("same.txt"), "3").unwrap();
        for to in ["zip", "tar.gz"] {
            let s = go(&order(Archive, vec![a.join("-olá ação.txt"), a.join("same.txt"), b.join("same.txt")], &out, to));
            let z = first(&s[0]).to_path_buf();
            let x = go(&order(Archive, vec![z.clone(), z], &out, "extract"));
            let (d, e) = (first(&x[0]), first(&x[1]));
            assert_ne!(d, e, "each in its own folder");
            for d in [d, e] {
                assert_eq!(std::fs::read_to_string(d.join("a/-olá ação.txt")).unwrap(), "1", "{to}");
                assert_eq!(std::fs::read_to_string(d.join("b/same.txt")).unwrap(), "3");
            }
        }
        // a folder, a lone .gz and something that is not an archive
        let s = go(&order(Archive, vec![a.clone()], &out, "zip"));
        let x = go(&order(Archive, vec![first(&s[0]).into()], &out, "extract"));
        assert!(first(&x[0]).join("a/same.txt").is_file());
        let mut g = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        std::io::Write::write_all(&mut g, b"plain").unwrap();
        std::fs::write(t.0.join("n.log.gz"), g.finish().unwrap()).unwrap();
        std::fs::write(t.0.join("bad.zip"), b"nothing").unwrap();
        let x = go(&order(Archive, vec![t.0.join("n.log.gz"), t.0.join("bad.zip")], &out, "extract"));
        assert_eq!(std::fs::read(first(&x[0]).join("n.log")).unwrap(), b"plain");
        assert!(matches!(x[1], State::Failed(_)));
        assert!(std::fs::read_dir(&out).unwrap().flatten().all(|e| !tool::name(&e.path()).starts_with('.')), "no leftovers");
        assert_eq!(operands(&[r"C:\x\a.txt".into(), r"D:\x\a.txt".into()]).unwrap_err(), "same-name: a.txt");
    }
    /// The whole screen: a file goes in, the format is chosen, the button is pressed and the result appears.
    #[test]
    fn screen_converts() {
        use egui_kittest::kittest::Queryable;
        let t = tool::Temp::new().unwrap();
        let a = t.0.join("a.png");
        image::RgbImage::new(20, 10).save(&a).unwrap();
        let mut p = Page { saved: Some(Prefs::default()), ..Default::default() };
        dh_core::Page::open_tab(&mut p, &a.display().to_string());
        let i = I18n::new(dh_core::i18n::Lang::Pt);
        let mut h = crate::harness(p, i);
        h.run_steps(3);
        h.get_by_label("WEBP").click();
        h.run_steps(2);
        h.get_by_label("Converter agora").click();
        for _ in 0..1500 { // up to 30 s: a busy PC starts the converter late
            h.step();
            if h.query_by_label("Concluído").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        h.get_by_label("a.webp");
        assert!(t.0.join("a.webp").is_file());
    }
}
