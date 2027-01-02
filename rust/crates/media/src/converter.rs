//! File converter: what each file can become, the queue, the archives and the screen.
use crate::{docs, img, kind::{self, Family}, media::{self, Lost}, tool};
use dh_core::work::{self, Stream};
use dh_core::{Cx, i18n::I18n, proc, settings, sys, theme::{self, P}, ui::{self, Job}};
use eframe::egui::{self, Color32, ColorImage, Context, FontId, Rect, Response, RichText, Role, Sense, TextureHandle, Ui, WidgetInfo, pos2, vec2};
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type R<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Document,
    Archive,
    /// Folders and what nobody knows: they can go into an archive.
    Other,
}
use Kind::*;
const KINDS: [Kind; 6] = [Image, Video, Audio, Document, Archive, Other];

const ARCHIVE: &[&str] = &["zip", "tar", "gz", "tgz", "bz2", "xz", "rar", "7z"];
const PACK: [&str; 2] = ["zip", "tar.gz"];

/// By the name; `None` when it says nothing.
pub fn kind(ext: &str) -> Option<Kind> {
    let of = |l: &[&str]| l.contains(&ext);
    Some(if of(ARCHIVE) {
        Archive
    } else if of(img::NATIVE) || of(img::RAW) || of(img::OTHER) {
        Image
    } else if of(media::AUDIO) {
        Audio
    } else if of(media::VIDEO) {
        Video
    } else if docs::inputs().contains(&ext) {
        Document
    } else {
        return None;
    })
}

/// A program written in TypeScript, and not a video: both end in .ts and .mts. A video has a G in its first bytes.
fn code(f: &Path) -> bool {
    let mut b = [0; 5];
    ["ts", "mts"].contains(&tool::ext(f).as_str()) && File::open(f).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b[0] != 0x47 && b[4] != 0x47
}
/// What a file can become, in the order of the lists. `office`: LibreOffice is here.
fn formats(k: Kind, ext: &str, office: bool) -> Vec<&'static str> {
    let mut l = match k {
        Image if ext == "gif" => [img::OUTPUTS, &["mp4", "webm"]].concat(),
        Image => img::OUTPUTS.to_vec(),
        Video => media::VIDEO_OUT.iter().chain(media::AUDIO_OUT.iter().filter(|f| !media::VIDEO_OUT.contains(f))).copied().collect(),
        Audio => media::AUDIO_OUT.to_vec(),
        Document => docs::targets([ext].into_iter()).into_iter().filter(|to| office || !docs::by_office(ext, to)).collect(),
        Archive => vec!["extract"],
        Other => vec![],
    };
    l.extend(PACK);
    l
}

#[derive(Clone, Debug, PartialEq, Default)]
struct Made {
    files: Vec<PathBuf>,
    how: String,
    gpu: bool,
    lost: Option<Lost>,
}
#[derive(Clone, Debug, PartialEq)]
enum State {
    Waiting,
    Working { how: String, gpu: bool, part: Option<f32>, speed: f64 },
    Done { made: Made, bytes: u64, seconds: f64 },
    Failed(String),
    Cancelled,
}
/// Files that go to the same format and place. `kind`: who does it.
struct Order {
    kind: Kind,
    ids: Vec<u32>,
    files: Vec<PathBuf>,
    dir: PathBuf,
    to: String,
    image: img::Options,
    media: media::Options,
    home: PathBuf,
}

/// A file that fails does not stop the others, and no file that exists is replaced. `set`: how each one is going.
fn work(o: &Order, cancel: &AtomicBool, set: &(dyn Fn(usize, State) + Sync)) {
    let began = Mutex::new(vec![None; o.files.len()]);
    let over = Mutex::new(vec![false; o.files.len()]);
    let start = |i: usize| {
        began.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(Instant::now());
        set(i, State::Working { how: String::new(), gpu: false, part: None, speed: 0.0 });
    };
    let end = |i: usize, r: R<Made>| {
        let seconds = began.lock().unwrap_or_else(|e| e.into_inner())[i].map_or(0.0, |t: Instant| t.elapsed().as_secs_f64());
        over.lock().unwrap_or_else(|e| e.into_inner())[i] = true;
        set(i, match r {
            Ok(made) => State::Done { bytes: made.files.iter().filter_map(|f| f.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum(), made, seconds },
            Err(_) if cancel.load(Relaxed) => State::Cancelled,
            Err(e) => State::Failed(e),
        });
    };
    // what stops them all does not undo the ones that already ended
    let all = |e: String| {
        let left: Vec<usize> = over.lock().unwrap_or_else(|e| e.into_inner()).iter().enumerate().filter(|o| !o.1).map(|o| o.0).collect();
        left.into_iter().for_each(|i| end(i, Err(e.clone())));
    };
    if let Err(e) = std::fs::create_dir_all(&o.dir) {
        return all(e.to_string());
    }
    let files = |files| Made { files, ..Default::default() };
    let part = |i: usize, p: f32| set(i, State::Working { how: String::new(), gpu: false, part: Some(p), speed: 0.0 });
    let mut taken = vec![];
    match o.kind {
        Image => {
            let names: Vec<PathBuf> = o.files.iter().map(|f| tool::free_name(&o.dir, &tool::stem(f), &o.to, &mut taken)).collect();
            let tmp = match tool::Temp::beside(&o.dir) {
                Ok(t) => t,
                Err(e) => return all(e),
            };
            let taken = Mutex::new(taken);
            let next = AtomicUsize::new(0);
            let n = (std::thread::available_parallelism().map_or(1, |n| n.get()) / 4).clamp(1, 4);
            std::thread::scope(|s| {
                for _ in 0..n {
                    s.spawn(|| {
                        while let Some(f) = (!cancel.load(Relaxed)).then(|| next.fetch_add(1, Relaxed)).filter(|i| *i < o.files.len()) {
                            start(f);
                            // a strange picture that breaks a decoder must not take the queue with it
                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| img::convert(&o.files[f], &tmp.0.join(format!("{f}.{}", o.to)), &o.image, cancel))).unwrap_or_else(|_| Err("panic".into()));
                            let still = r.is_ok() && !["gif", "webp"].contains(&o.to.as_str()) && img::moves(&o.files[f]);
                            let lost = if r.is_ok() && img::cut(&o.files[f], cancel) { Some(Lost::Cut) } else { still.then_some(Lost::Frames) };
                            end(f, r.and_then(|made| put(&made, &names[f], &taken)).map(|v| Made { lost, ..files(v) }));
                        }
                    });
                }
            });
        }
        Audio | Video => {
            // none of these is made by the graphics card
            let hw = if o.media.encoder == "cpu" || ["discord", "gif"].contains(&o.to.as_str()) || media::AUDIO_OUT.contains(&o.to.as_str()) { &[][..] } else { media::hardware() };
            for (i, f) in o.files.iter().enumerate() {
                if cancel.load(Relaxed) {
                    break;
                }
                start(i);
                let one = || -> R<Made> {
                    let tmp = tool::Temp::beside(&o.dir)?;
                    let (out, how, lost) = media::convert(f, &o.to, &o.media, hw, &tmp.0, cancel, |a, part, speed| set(i, State::Working { how: a.how.clone(), gpu: a.gpu, part, speed }))?;
                    let name = tool::free_name(&o.dir, &tool::stem(f), &tool::ext(&out), &mut vec![]);
                    tool::place(&out, &name)?;
                    Ok(Made { files: vec![name], how: how.how, gpu: how.gpu, lost })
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
        _ if o.to == "extract" => {
            for (i, f) in o.files.iter().enumerate() {
                if cancel.load(Relaxed) {
                    break;
                }
                start(i);
                end(i, extract(f, &o.dir, cancel, &|p| part(i, p)).map(|(d, links)| Made { lost: links.then_some(Lost::Links), ..files(vec![d]) }));
            }
        }
        Archive | Other => {
            (0..o.files.len()).for_each(start);
            let r = compress(&o.files, &o.dir, &o.to, cancel, &|p| (0..o.files.len()).for_each(|i| part(i, p)));
            (0..o.files.len()).for_each(|i| end(i, r.clone().map(|p| files(vec![p]))));
        }
    }
}

/// The finished files of one picture in their place: `name`, or `name-p001` and on for a document of several pages.
fn put(made: &[PathBuf], name: &Path, taken: &Mutex<Vec<PathBuf>>) -> R<Vec<PathBuf>> {
    let (dir, ext, mut v) = (name.parent().ok_or("path")?, tool::ext(name), vec![]);
    for (n, f) in made.iter().enumerate() {
        let to = if made.len() == 1 { name.to_path_buf() } else { tool::free_name(dir, &format!("{}-p{:03}", tool::stem(name), n + 1), &ext, &mut taken.lock().unwrap_or_else(|e| e.into_inner())) };
        if let Err(e) = tool::place(f, &to) {
            // half a document is not a result
            v.iter().for_each(|p| drop(std::fs::remove_file(p)));
            return Err(e);
        }
        v.push(to);
    }
    Ok(v)
}

// ---- archives: written here, opened by 7-Zip

/// The last "43%" of what 7-Zip writes over and over.
fn percent(b: &[u8]) -> Option<f32> {
    let end = b.iter().rposition(|c| *c == b'%')?;
    let n = b[..end].iter().rev().take_while(|c| c.is_ascii_digit()).count();
    std::str::from_utf8(&b[end - n..end]).ok()?.parse::<f32>().ok().map(|n| (n / 100.0).min(0.99))
}
/// What is in `f`, into the folder `at`. `tell`: how much of it. True when links of Linux stayed out: only administrators make them.
fn seven(f: &Path, at: &Path, cancel: &AtomicBool, tell: &(dyn Fn(f32) + Sync)) -> R<bool> {
    let run = |links: bool| {
        let mut c = tool::gentle(&tool::seven().ok_or("7zip?")?);
        // "Makefile" and "makefile" are two files in Linux and one name in Windows: the second gets another name (-aou)
        c.args(["x", "-aou", "-bso0", "-bse2", "-bsp1", "-sccUTF-8"]);
        if !links {
            c.arg("-snl-");
        }
        let mut o = std::ffi::OsString::from("-o");
        o.push(at);
        c.arg(o).arg("--").arg(f);
        let (live, stop) = (tool::Live::default(), AtomicBool::new(false));
        let r = std::thread::scope(|s| {
            s.spawn(|| while !stop.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                let mut b = live[0].lock().unwrap_or_else(|e| e.into_inner());
                let part = percent(&b);
                b.clear();
                drop(b);
                part.into_iter().for_each(tell);
            });
            let r = tool::run_live(c, vec![], Duration::from_secs(6 * 3600), cancel, 1 << 20, &live);
            stop.store(true, Relaxed);
            r
        });
        let said = String::from_utf8_lossy(&live[1].lock().unwrap_or_else(|e| e.into_inner())).into_owned();
        Ok::<_, String>((r?, said))
    };
    let (mut code, mut said) = run(true)?;
    let links = code != Some(0) && said.contains(" link");
    if links {
        std::fs::remove_dir_all(at).and_then(|()| std::fs::create_dir(at)).map_err(|e| e.to_string())?;
        (code, said) = run(false)?;
    }
    // what comes after the end of a .gz is not part of it, and all that is came out
    let errors: Vec<&str> = said.lines().filter(|l| l.starts_with("ERROR")).collect();
    if code == Some(0) || !errors.is_empty() && errors.iter().all(|l| l.contains("data after the end of the payload")) {
        return Ok(links);
    }
    let low = said.to_lowercase();
    Err(if ["wrong password", "encrypted archive", "break signaled"].iter().any(|w| low.contains(w)) {
        "locked".into()
    } else if ["is not archive", "cannot open the file as", "unexpected end of", "headers error", "data error", "crc failed"].iter().any(|w| low.contains(w)) {
        "archive".into()
    } else {
        tool::last_lines(errors.first().unwrap_or(&said.as_str()), 1)
    })
}
/// The name of each one in the archive. Files with the same name keep their folders: flat, one would replace the other when extracted.
fn names_inside(files: &[PathBuf]) -> R<Vec<String>> {
    let mut names: Vec<String> = files.iter().map(|f| tool::name(f).to_lowercase()).collect();
    names.sort();
    let Some(same) = names.windows(2).find(|w| w[0] == w[1]) else {
        return files.iter().map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| format!("path: {}", f.display()))).collect();
    };
    let mut base = files[0].parent().ok_or("path")?;
    while !files.iter().all(|f| f.starts_with(base)) {
        base = base.parent().ok_or_else(|| format!("same-name: {}", same[0]))?;
    }
    Ok(files.iter().filter_map(|f| f.strip_prefix(base).ok()).map(|f| f.display().to_string().replace('\\', "/")).collect())
}

/// How much there is to pack, how much of it went, and who wants to know.
struct Load<'a> {
    all: u64,
    done: u64,
    told: Instant,
    cancel: &'a AtomicBool,
    tell: &'a dyn Fn(f32),
}
/// A file that is read until the button is pressed, and how much of it came.
struct Watched<'a, 'b, T>(T, &'a mut Load<'b>, u64);
impl<T: Read> Read for Watched<'_, '_, T> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if self.1.cancel.load(Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.0.read(b)?;
        self.2 += n as u64;
        self.1.done += n as u64;
        if self.1.told.elapsed() > Duration::from_millis(200) {
            self.1.told = Instant::now();
            (self.1.tell)((self.1.done as f64 / self.1.all.max(1) as f64).min(0.99) as f32);
        }
        Ok(n)
    }
}
/// Bytes of a file or of all that a folder has.
fn weight(at: &Path, cancel: &AtomicBool) -> u64 {
    match at.symlink_metadata() {
        Ok(m) if m.is_dir() && !cancel.load(Relaxed) => std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| weight(&e.path(), cancel)).sum(),
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    }
}
/// An archive being written. The tar.exe of Windows crashes on names outside the code page of the system, Japanese or an emoji.
enum Pack {
    Zip(Box<zip::ZipWriter<File>>),
    Tar(tar::Builder<flate2::write::GzEncoder<std::io::BufWriter<File>>>),
}
impl Pack {
    fn new(f: File, to: &str) -> Self {
        if to == "zip" { Self::Zip(Box::new(zip::ZipWriter::new(f))) } else { Self::Tar(tar::Builder::new(flate2::write::GzEncoder::new(std::io::BufWriter::new(f), flate2::Compression::default()))) }
    }
    /// `at`: a file, a folder with all it has, or a link, which goes as a link (`top`: the one that was chosen goes as what it is).
    /// `skip`: where the archive itself is being written, when that is inside the folder.
    fn add(&mut self, at: &Path, name: &str, top: bool, skip: &Path, load: &mut Load) -> R<()> {
        let e = |e: &dyn std::fmt::Display| format!("{}: {e}", at.display());
        if load.cancel.load(Relaxed) {
            return Err("cancelled".into());
        }
        let m = if top { at.metadata() } else { at.symlink_metadata() }.map_err(|x| e(&x))?;
        let link = if m.is_symlink() { Some(std::fs::read_link(at).map_err(|x| e(&x))?.display().to_string()) } else { None };
        let when = m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let size = if m.is_file() { m.len() } else { 0 };
        let open = |load| File::open(at).map(|f| Watched(f.take(size), load, 0)).map_err(|x| e(&x));
        match self {
            Self::Zip(z) => {
                use chrono::{Datelike, Timelike};
                let d = chrono::DateTime::<chrono::Local>::from(when);
                let d = zip::DateTime::from_date_and_time(d.year() as u16, d.month() as u8, d.day() as u8, d.hour() as u8, d.minute() as u8, d.second() as u8).unwrap_or_default();
                let o = zip::write::SimpleFileOptions::default().last_modified_time(d).large_file(size > 0xf000_0000);
                if let Some(to) = link {
                    z.add_symlink(name, to, o).map_err(|x| e(&x))?;
                } else if m.is_dir() {
                    z.add_directory(name, o).map_err(|x| e(&x))?;
                } else {
                    let mut f = open(&mut *load)?;
                    z.start_file(name, o).map_err(|x| e(&x))?;
                    std::io::copy(&mut f, z).map_err(|x| e(&x))?;
                }
            }
            Self::Tar(t) => {
                let mut h = tar::Header::new_ustar();
                h.set_entry_type(if link.is_some() { tar::EntryType::Symlink } else if m.is_dir() { tar::EntryType::Directory } else { tar::EntryType::Regular });
                h.set_mode(if m.is_dir() { 0o755 } else { 0o644 });
                h.set_mtime(when.duration_since(std::time::SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
                h.set_size(size);
                // the old header holds 100 letters without accents; the true name goes before it, as every program of today reads it
                let short = |s: &str| s.chars().take(90).map(|c| if c.is_ascii() && c != '\\' && c != ':' { c } else { '_' }).collect::<String>();
                h.set_path(short(name)).map_err(|x| e(&x))?;
                let mut more = vec![("path", name.as_bytes())];
                if let Some(to) = &link {
                    h.set_link_name(short(to)).map_err(|x| e(&x))?;
                    more.push(("linkpath", to.as_bytes()));
                }
                h.set_cksum();
                t.append_pax_extensions(more).map_err(|x| e(&x))?;
                if size > 0 {
                    let mut f = open(&mut *load)?;
                    t.append(&h, &mut f).map_err(|x| e(&x))?;
                    if f.2 != size {
                        return Err(e(&"changed while it was read"));
                    }
                } else {
                    t.append(&h, std::io::empty()).map_err(|x| e(&x))?;
                }
            }
        }
        if m.is_dir() {
            for x in std::fs::read_dir(at).map_err(|x| e(&x))? {
                let x = x.map_err(|x| e(&x))?;
                if x.file_name() != skip.file_name().unwrap_or_default() {
                    self.add(&x.path(), &format!("{name}/{}", x.file_name().to_string_lossy()), false, skip, load)?;
                }
            }
        }
        Ok(())
    }
    fn end(self) -> R<()> {
        let s = |e: std::io::Error| e.to_string();
        match self {
            Self::Zip(z) => z.finish().map_err(|e| e.to_string())?,
            Self::Tar(t) => t.into_inner().and_then(|g| g.finish()).and_then(|b| b.into_inner().map_err(|e| e.into_error())).map_err(s)?,
        }
        .sync_all()
        .map_err(s)
    }
}
fn compress(files: &[PathBuf], dir: &Path, to: &str, cancel: &AtomicBool, tell: &dyn Fn(f32)) -> R<PathBuf> {
    work::quiet();
    let mut load = Load { all: files.iter().map(|f| weight(f, cancel)).sum(), done: 0, told: Instant::now(), cancel, tell };
    let tmp = tool::Temp::beside(dir)?;
    let out = tmp.0.join(format!("a.{to}"));
    let mut pack = Pack::new(File::create_new(&out).map_err(|e| e.to_string())?, to);
    let names = names_inside(files)?;
    let whole = names.iter().any(|n| n.contains('/'));
    for (f, name) in files.iter().zip(&names) {
        // chosen together with the folder it is in: it already goes there, under this very name
        if !whole || !files.iter().any(|x| f != x && f.starts_with(x)) {
            pack.add(f, name, true, &tmp.0, &mut load)?;
        }
    }
    pack.end()?;
    // "Projeto 1.2" is the whole name of a folder
    let base = if let [one] = files { if one.is_dir() { tool::name(one) } else { tool::stem(one) } } else { files[0].parent().map(tool::name).filter(|n| !n.contains(['\\', '/', ':'])).unwrap_or_else(|| "DarkHub".into()) };
    let name = tool::free_name(dir, &base, to, &mut vec![]);
    tool::place(&out, &name)?;
    Ok(name)
}
/// Each archive in a new folder with its name, so nothing that exists is replaced. True: links stayed out.
fn extract(f: &Path, dir: &Path, cancel: &AtomicBool, tell: &(dyn Fn(f32) + Sync)) -> R<(PathBuf, bool)> {
    let mut base = tool::stem(f);
    let packed = base.to_lowercase().strip_suffix(".tar").map(str::len);
    if let Some(n) = packed {
        base.truncate(n);
    }
    let tmp = tool::Temp::beside(dir)?;
    let at = tmp.0.join("x");
    std::fs::create_dir(&at).map_err(|e| e.to_string())?;
    let mut links = seven(f, &at, cancel, tell)?;
    let one = |d: &Path| std::fs::read_dir(d).ok().map(|l| l.flatten().map(|e| e.path()).collect::<Vec<_>>()).filter(|l| l.len() == 1).map(|mut l| l.remove(0));
    // "x.tar.gz" has only a tar inside, and that is what nobody wants
    if let Some(tar) = one(&at).filter(|p| p.is_file() && tool::ext(p) == "tar" && (packed.is_some() || !["zip", "7z", "rar"].contains(&tool::ext(f).as_str()))) {
        let inner = tmp.0.join("in.tar");
        tool::place(&tar, &inner)?;
        links |= seven(&inner, &at, cancel, tell)?;
    }
    if let Ok(mark) = std::fs::read(format!("{}:Zone.Identifier", f.display())) {
        from_internet(&at, &mark);
    }
    let to = tool::free_name(dir, &base, "", &mut vec![]);
    tool::place(&at, &to)?;
    Ok((to, links))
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

/// Files that can become the same things, and what they will become. `key`: how the choice is remembered.
struct Group {
    key: String,
    kind: Kind,
    items: Vec<usize>,
    formats: Vec<&'static str>,
}
struct Item {
    id: u32,
    file: PathBuf,
    /// `None` while the first bytes are being read.
    kind: Option<Kind>,
    bytes: u64,
    /// Length and size of the picture.
    info: String,
    picture: Option<TextureHandle>,
    /// What it became, the last time.
    made: String,
}
enum Fact {
    Office(bool),
    Kind { id: u32, kind: Option<Kind>, bytes: u64 },
}
#[derive(Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Prefs {
    image: img::Options,
    media: media::Options,
}
type States = BTreeMap<u32, State>;
#[derive(Default)]
pub struct Page {
    prefs: Prefs,
    saved: Option<Prefs>,
    items: Vec<Item>,
    last: u32,
    /// Files whose kind and picture were not asked for yet.
    new: VecDeque<(u32, PathBuf)>,
    unseen: VecDeque<(u32, PathBuf, Kind)>,
    facts: Stream<Fact>,
    looks: Stream<(u32, String, Option<ColorImage>)>,
    no_office: bool,
    group: String,
    to: BTreeMap<String, String>,
    /// `None`: each result beside its file.
    dir: Option<PathBuf>,
    ask: ui::Ask<Vec<PathBuf>>,
    ask_dir: ui::Ask<PathBuf>,
    states: Arc<Mutex<States>>,
    cancel: Arc<AtomicBool>,
    job: Job<()>,
    hardware: Job<Vec<&'static str>>,
    cards: Option<Vec<&'static str>>,
}

/// The orders one after the other. In the end no file is left waiting.
fn run(orders: &[Order], states: &Mutex<States>, cancel: &AtomicBool) {
    let put = |id: u32, s: State| drop(states.lock().unwrap_or_else(|e| e.into_inner()).insert(id, s));
    for o in orders {
        if !cancel.load(Relaxed) {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(o, cancel, &|i, s| put(o.ids[i], s))));
            if r.is_err() {
                o.ids.iter().filter(|id| !matches!(states.lock().unwrap_or_else(|e| e.into_inner()).get(id), Some(State::Done { .. } | State::Failed(_)))).copied().collect::<Vec<_>>().into_iter().for_each(|id| put(id, State::Failed("panic".into())));
            }
        }
    }
    for s in states.lock().unwrap_or_else(|e| e.into_inner()).values_mut().filter(|s| matches!(s, State::Waiting | State::Working { .. })) {
        *s = State::Cancelled;
    }
}

/// The kind of a file whose name does not tell.
fn inside(f: &Path) -> Kind {
    match kind::probe(f).map(|k| (k.ty.family, k.ty.id)) {
        Ok((Family::Image, _)) => Image,
        Ok((Family::Audio, _)) => Audio,
        Ok((Family::Video, _)) => Video,
        Ok((_, "zip" | "rar" | "7z" | "gzip")) => Archive,
        _ => Other,
    }
}
fn clock(seconds: f64) -> String {
    let s = seconds.round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
/// The line and the picture of a file in the list.
pub fn look(f: &Path, k: Kind, side: u32, cancel: &AtomicBool) -> (String, Option<ColorImage>) {
    let (size, seconds, i) = match k {
        Image => img::small(f, side, cancel).map(|(i, size)| (size, 0.0, Some(i))),
        Video | Audio => media::look(f, side, cancel).map(|(p, i)| (p.size(), p.seconds, i)),
        _ => return Default::default(),
    }
    .unwrap_or_default();
    let line = [size.map(|(w, h)| format!("{w} × {h}")), (seconds > 0.0).then(|| clock(seconds))];
    let i = i.map(|i| i.to_rgba8()).map(|i| ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i));
    (line.into_iter().flatten().collect::<Vec<_>>().join(" · "), i)
}

pub fn icon(k: Option<Kind>) -> &'static str {
    match k { Some(Image) => "Image", Some(Video) => "Film", Some(Audio) => "Music", Some(Document) => "FileText", Some(Archive) => "FileArchive", Some(Other) => "Folder", None => "File" }
}
fn kind_name(t: &I18n, k: Kind) -> &str {
    match k {
        Image => t.tx("Imagens", "Pictures"),
        Video => t.tx("Vídeos", "Videos"),
        Audio => t.tx("Músicas e áudio", "Music and audio"),
        Document => t.tx("Documentos", "Documents"),
        Archive => t.tx("Compactados", "Archives"),
        Other => t.tx("Pastas e outros", "Folders and others"),
    }
}
/// What people want when they convert: format, icon, name of the purpose, and a few words.
fn ideas(t: &I18n, k: Kind) -> Vec<(&'static str, &'static str, &str, &str)> {
    match k {
        Image => vec![
            ("jpg", "FileImage", t.tx("Foto para tudo", "Photo for anything"), t.tx("Abre em qualquer lugar", "Opens anywhere")),
            ("png", "Layers", t.tx("Sem perda", "Lossless"), t.tx("Guarda a transparência", "Keeps transparency")),
            ("mp4", "Film", t.tx("Vídeo leve", "Light video"), t.tx("Bem menor que o GIF", "Much smaller than the GIF")),
            ("webp", "Globe", t.tx("Para a web", "For the web"), t.tx("Leve em sites e chats", "Light in sites and chats")),
            ("avif", "Package", t.tx("O menor arquivo", "The smallest file"), t.tx("Com boa qualidade", "With good quality")),
            ("ico", "AppWindow", t.tx("Ícone do Windows", "Windows icon"), t.tx("16 a 256 pontos em um arquivo", "16 to 256 points in one file")),
            ("dds", "Gamepad2", t.tx("Textura de jogo", "Game texture"), t.tx("BC1 a BC7, com mipmaps", "BC1 to BC7, with mipmaps")),
        ],
        Video => vec![
            ("mp4", "PlayCircle", t.tx("Vídeo para tudo", "Video for anything"), t.tx("Celular, TV e navegador", "Phone, TV and browser")),
            ("discord", "Send", t.tx("Pequeno para o Discord", "Small for Discord"), ""),
            ("gif", "Image", t.tx("GIF animado", "Animated GIF"), t.tx("Para trechos curtos", "For short clips")),
            ("mp3", "Music", t.tx("Só o som", "Only the sound"), t.tx("Tira a música do vídeo", "Takes the music out")),
            ("mkv", "Layers", t.tx("Guardar tudo", "Keep everything"), t.tx("Todas as faixas e legendas", "All tracks and subtitles")),
            ("webm", "Globe", t.tx("Para a web", "For the web"), t.tx("Leve em sites", "Light in sites")),
        ],
        Audio => vec![
            ("mp3", "Music", t.tx("Toca em tudo", "Plays anywhere"), t.tx("Celular, carro e TV", "Phone, car and TV")),
            ("flac", "Disc", t.tx("Sem perda", "Lossless"), t.tx("Igual ao original, comprimido", "Same as the original, compressed")),
            ("opus", "Package", t.tx("O menor arquivo", "The smallest file"), t.tx("Ótimo para voz e chats", "Great for voice and chats")),
            ("wav", "Sliders", t.tx("Para editar", "For editing"), t.tx("Sem compressão", "Uncompressed")),
            ("m4a", "Headphones", t.tx("iPhone e Mac", "iPhone and Mac"), "AAC"),
            ("ogg", "Gamepad2", t.tx("Jogos e mods", "Games and mods"), "Vorbis"),
        ],
        Document => vec![
            ("pdf", "Printer", t.tx("Enviar ou imprimir", "Send or print"), t.tx("Fica igual em todo lugar", "Looks the same anywhere")),
            ("docx", "Edit3", t.tx("Editar no Word", "Edit in Word"), t.tx("Também no Google Docs", "In Google Docs too")),
            ("xlsx", "Edit3", t.tx("Editar no Excel", "Edit in Excel"), t.tx("Também no Google Planilhas", "In Google Sheets too")),
            ("pptx", "Edit3", t.tx("Editar no PowerPoint", "Edit in PowerPoint"), t.tx("Também no Google Slides", "In Google Slides too")),
            ("txt", "Type", t.tx("Só o texto", "Only the text"), t.tx("Sem formatação", "No formatting")),
            ("png", "FileImage", t.tx("Em imagens", "As pictures"), t.tx("Uma por página", "One for each page")),
            ("html", "Globe", t.tx("Página web", "Web page"), t.tx("Abre no navegador", "Opens in the browser")),
            ("epub", "LibraryBig", t.tx("Livro digital", "E-book"), t.tx("Kindle e celular", "Kindle and phone")),
            ("csv", "LayoutGrid", t.tx("Tabela simples", "Plain table"), t.tx("Para outros programas", "For other programs")),
            ("json", "Brackets", t.tx("Dados JSON", "JSON data"), t.tx("Para programas", "For programs")),
            ("odt", "FileText", "LibreOffice", t.tx("Texto OpenDocument", "OpenDocument text")),
        ],
        Archive => vec![("extract", "FolderOpen", t.tx("Extrair", "Extract"), t.tx("Cada um em uma pasta nova", "Each one in a new folder"))],
        Other => vec![
            ("zip", "FileArchive", t.tx("Compactar em ZIP", "Compress to ZIP"), t.tx("Abre em todo Windows", "Opens on any Windows")),
            ("tar.gz", "Terminal", t.tx("Compactar em TAR.GZ", "Compress to TAR.GZ"), t.tx("Para Linux e servidores", "For Linux and servers")),
        ],
    }
}
fn label(t: &I18n, to: &str) -> String {
    match to {
        "discord" => "MP4".into(),
        "extract" => t.tx("Pasta", "Folder").into(),
        "alac" => "ALAC (M4A)".into(),
        f => f.to_uppercase(),
    }
}
/// A choice with an icon, what it is for and, at the right, its short name. The chosen one keeps its light.
pub fn option(ui: &mut Ui, icon: &'static str, title: &str, line: &str, mark: &str, on: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, format!("{title}. {line} {mark}")));
    if ui.is_rect_visible(r) {
        let tint = ui::here(ui.ctx()).tint;
        let hot = ui::surface(ui, r, &resp, tint, on);
        ui::glyph_at(ui, icon, tint, Rect::from_center_size(pos2(r.left() + 32.0, r.center().y), vec2(38.0, 38.0)), if on { 1.0 } else { hot });
        let m = ui::text_in(ui, mark, theme::mono(11.5), if on { P.strong } else { ui::quiet(hot) }, 90.0, 1);
        let right = r.right() - 16.0 - m.size().x;
        ui.painter().galley(pos2(right, r.center().y - m.size().y / 2.0), m, P.text);
        let (x, w) = (r.left() + 62.0, right - 10.0 - r.left() - 62.0);
        let a = ui::text_in(ui, title, theme::semibold(13.0), P.strong, w, 1);
        let b = ui::text_in(ui, line, FontId::proportional(12.0), ui::quiet(hot), w, 1);
        let y = r.center().y - (a.size().y + b.size().y + 2.0) / 2.0;
        let second = y + a.size().y + 2.0;
        ui.painter().galley(pos2(x, y), a, P.strong);
        ui.painter().galley(pos2(x, second), b, P.muted);
    }
    resp
}
/// A picture cut to a square with round corners, or the icon while there is none.
pub fn thumb(ui: &mut Ui, picture: Option<&TextureHandle>, icon: &'static str, size: egui::Vec2) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    match picture {
        Some(p) => {
            let s = p.resolution_vec2();
            let part = (size / s).max_elem().recip() * size / s;
            let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
            egui::Image::new(p).uv(uv).corner_radius(8).paint_at(ui, r);
        }
        None => ui::glyph_at(ui, icon, ui::here(ui.ctx()).tint, Rect::from_center_size(r.center(), egui::Vec2::splat(size.min_elem().min(46.0))), 0.0),
    }
}

/// Ready, but not all of it.
fn lost(t: &I18n, l: Lost) -> String {
    match l {
        Lost::Subtitles => t.tx("Algumas legendas não cabem neste formato. O MKV guarda todas.", "Some subtitles do not fit this format. MKV keeps them all.").into(),
        Lost::Cover => t.tx("A capa ficou de fora: este formato não tem lugar para ela. MP3, M4A e FLAC guardam a capa.", "The cover stayed out: this format has no place for it. MP3, M4A and FLAC keep it.").into(),
        Lost::Frames => t.tx("Só a primeira imagem da animação. GIF e WebP guardam todas.", "Only the first picture of the animation. GIF and WebP keep them all.").into(),
        Lost::End(at, all) => t.tx("O arquivo original está incompleto: vieram {a} de {b}.", "The original file is incomplete: {a} of {b} came out.").replace("{a}", &clock(at)).replace("{b}", &clock(all)),
        Lost::Cut => t.tx("O arquivo original está incompleto: falta o fim dele.", "The original file is incomplete: its end is missing.").into(),
        Lost::Links => t.tx("Os atalhos do Linux (links) ficaram de fora.", "The links of Linux stayed out.").into(),
    }
}
fn why(t: &I18n, e: &str) -> String {
    match e.split(':').next().unwrap_or("") {
        "no-video" => t.tx("Este arquivo não tem vídeo.", "This file has no video.").into(),
        "no-audio" => t.tx("Este arquivo não tem som.", "This file has no sound.").into(),
        "too-long" => t.tx("O vídeo é longo demais para esse tamanho. Aumente o limite ou corte o vídeo.", "The video is too long for this size. Raise the limit or cut the video.").into(),
        "no-text" => t.tx("Este PDF só tem imagens. Converta para PNG e use o Texto de imagem.", "This PDF has only pictures. Convert it to PNG and use Text from pictures.").into(),
        "password-office" => t.tx("Este documento pede senha. Abra no Office ou no LibreOffice, tire a senha e tente de novo.", "This document asks for a password. Open it in Office or LibreOffice, remove the password and try again.").into(),
        "password" => t.tx("Este PDF pede senha.", "This PDF asks for a password.").into(),
        "office-missing" | "LibreOffice?" => t.t("conv.engine.loMissing").into(),
        "columns" => t.tx("Esta tabela tem colunas de códigos demais para virar planilha sem perder zeros. Divida o arquivo em partes.", "This table has too many columns of codes to become a spreadsheet without losing zeros. Split the file into parts.").into(),
        "office" => t.tx("O LibreOffice não conseguiu abrir ou salvar este arquivo.", "LibreOffice could not open or save this file.").into(),
        "same-name" => format!("{} {}", t.tx("Há dois arquivos com o mesmo nome em unidades diferentes. Compacte separado:", "Two files on different drives have the same name. Compress them apart:"), e.split_once(':').map_or("", |x| x.1)),
        "timeout" => t.tx("Demorou demais e foi interrompido.", "It took too long and was stopped.").into(),
        "text?" => t.tx("Este arquivo não é de texto.", "This is not a text file.").into(),
        "locked" => t.tx("Este arquivo compactado pede senha. Abra no explorador do DarkHub ou no 7-Zip.", "This archive asks for a password. Open it in the file explorer of DarkHub or in 7-Zip.").into(),
        "archive" => t.tx("Este arquivo compactado está danificado ou incompleto.", "This archive is damaged or incomplete.").into(),
        x @ ("ffmpeg?" | "7zip?" | "texconv?" | "dcraw_emu?" | "exiftool?") => format!("{} ({})", t.tx("Falta um componente do DarkHub. Reinstale o aplicativo.", "A DarkHub component is missing. Reinstall the app."), x.trim_end_matches('?')),
        "WebView2" => t.tx("O WebView2 do Windows não respondeu. Tente de novo.", "Windows' WebView2 did not answer. Try again.").into(),
        "metadata" => t.tx("Não deu para copiar os metadados. Desligue essa opção e tente de novo.", "The metadata could not be copied. Turn that option off and try again.").into(),
        _ if tool::full(e) => t.tx("O disco está cheio. Libere espaço ou escolha outra pasta embaixo.", "The disk is full. Free some space or choose another folder below.").into(),
        _ if tool::busy(e) => t.tx("Outro programa está usando este arquivo. Feche-o e tente de novo.", "Another program is using this file. Close it and try again.").into(),
        _ if e.contains("Picture size is too large") => t.tx("A imagem é grande demais para este formato. Escolha outro ou diminua em \"Caber em\".", "The picture is too large for this format. Choose another one or make it smaller in \"Fit in\".").into(),
        x if x.starts_with("PDF: ") => crate::recognize::why(x.into(), t),
        x if x.starts_with("> ") => format!("{} ({})", t.tx("A imagem é grande demais para este formato.", "The picture is too large for this format."), x.trim_start_matches("> ")),
        _ if tool::denied(e) => t.tx("O Windows não deixou ler o arquivo ou gravar nesta pasta. Escolha outra pasta embaixo.", "Windows did not allow reading the file or writing in this folder. Choose another folder below.").into(),
        x if ["panic", "PDF?", "PDF", "EPUB", "bitmap", "page", "size"].contains(&x) || ["could not be determined", "Invalid data found", "ormat error", "Error opening input files", "Nothing was written into output", "whole buffer", "end of file", "file could not be loaded"].iter().any(|w| e.contains(w)) => t.tx("Este arquivo está danificado ou usa um recurso que não é lido aqui.", "This file is damaged or uses something that cannot be read here.").into(),
        // JSON and YAML
        _ => match regex::Regex::new(r"at line (\d+) column (\d+)").ok().and_then(|r| r.captures(e)) {
            Some(c) => t.tx("O arquivo tem um erro na linha {l}, coluna {c}.", "The file has an error in line {l}, column {c}.").replace("{l}", &c[1]).replace("{c}", &c[2]),
            None => e.into(),
        },
    }
}

impl Page {
    fn add(&mut self, v: Vec<PathBuf>) {
        for f in v {
            if !self.items.iter().any(|i| i.file == f) {
                self.last += 1;
                self.new.push_back((self.last, f.clone()));
                self.items.push(Item { id: self.last, kind: None, bytes: 0, info: String::new(), picture: None, made: String::new(), file: f });
            }
        }
    }
    /// The kinds of what is new, and then the pictures, each on its own thread.
    fn learn(&mut self, ctx: &Context) {
        for f in self.facts.poll() {
            match f {
                Fact::Office(there) => self.no_office = !there,
                Fact::Kind { id, kind: None, .. } => self.items.retain(|i| i.id != id), // it is not there any more
                Fact::Kind { id, kind: Some(k), bytes } => {
                    if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
                        (i.kind, i.bytes) = (Some(k), bytes);
                        self.unseen.push_back((id, i.file.clone(), k));
                    }
                }
            }
        }
        for (id, info, picture) in self.looks.poll() {
            if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
                i.info = info;
                i.picture = picture.map(|p| ctx.load_texture(format!("conv-{id}"), p, Default::default()));
            }
        }
        if !self.new.is_empty() && !self.facts.running() {
            let l = std::mem::take(&mut self.new);
            self.facts.start(ctx, move |out| {
                for (id, f) in l {
                    let m = f.metadata().ok();
                    let k = m.as_ref().map(|m| if m.is_dir() || code(&f) { Other } else { kind(&tool::ext(&f)).unwrap_or_else(|| inside(&f)) });
                    if !out.send(Fact::Kind { id, kind: k, bytes: m.filter(|m| m.is_file()).map_or(0, |m| m.len()) }) {
                        return;
                    }
                }
                out.send(Fact::Office(tool::soffice().is_some()));
            });
        }
        if !self.unseen.is_empty() && !self.looks.running() {
            let l = std::mem::take(&mut self.unseen).into();
            self.looks.start(ctx, move |out| work::each(l, 2, |(id, f, k): (u32, PathBuf, Kind)| {
                let (info, picture) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look(&f, k, 96, out.flag()))).unwrap_or_default();
                out.send((id, info, picture))
            }));
        }
    }
    fn groups(&self) -> Vec<Group> {
        let mut v = vec![];
        for k in KINDS {
            let items: Vec<usize> = (0..self.items.len()).filter(|n| self.items[*n].kind == Some(k)).collect();
            let ext = |n: &usize| tool::ext(&self.items[*n].file);
            let common = |items: &[usize]| {
                let mut all = items.iter().map(|n| formats(k, &ext(n), !self.no_office));
                let first = all.next().unwrap_or_default();
                all.fold(first, |mut a, b| { a.retain(|f| b.contains(f)); a })
            };
            let f = common(&items);
            if items.is_empty() {
            } else if k == Document && f.len() == PACK.len() {
                // a table and a letter have nothing in common: one group for each extension
                let by: BTreeMap<String, Vec<usize>> = items.iter().fold(BTreeMap::new(), |mut m, n| { m.entry(ext(n)).or_insert_with(Vec::new).push(*n); m });
                v.extend(by.into_iter().map(|(key, items)| Group { formats: common(&items), key, kind: k, items }));
            } else {
                v.push(Group { key: format!("{k:?}"), kind: k, items, formats: f });
            }
        }
        v
    }
    /// The chosen format, or the first idea that is not what the files already are.
    fn goal(&self, t: &I18n, g: &Group) -> String {
        if let Some(to) = self.to.get(&g.key).filter(|to| g.formats.contains(&to.as_str())) {
            return to.clone();
        }
        let same = |to: &str| g.items.iter().all(|n| matches!((tool::ext(&self.items[*n].file).as_str(), to), (a, b) if a == b || (a, b) == ("jpeg", "jpg")));
        let ideas = ideas(t, g.kind);
        let all = || ideas.iter().map(|i| i.0).chain(g.formats.iter().copied()).filter(|f| g.formats.contains(f));
        all().find(|f| !same(f)).or_else(|| all().next()).unwrap_or("zip").into()
    }
    /// What the button does: the files that are not yet what was chosen, or all of them again.
    fn orders(&self, t: &I18n, again: bool) -> Vec<Order> {
        let mut m: BTreeMap<(Kind, String, PathBuf), Vec<usize>> = BTreeMap::new();
        for g in self.groups() {
            let to = self.goal(t, &g);
            let pack = PACK.contains(&to.as_str());
            let kind = if pack { Other } else if g.kind == Image && ["mp4", "webm"].contains(&to.as_str()) { Video } else { g.kind };
            let left: Vec<usize> = g.items.iter().copied().filter(|n| again || self.items[*n].made != to).collect();
            for n in left {
                let beside = |n: usize| self.items[n].file.parent().map(Path::to_path_buf).unwrap_or_default();
                // one archive for all of them, beside the first
                let dir = self.dir.clone().unwrap_or_else(|| if pack { m.keys().find(|k| (k.0, &k.1) == (Other, &to)).map_or_else(|| beside(n), |k| k.2.clone()) } else { beside(n) });
                m.entry((kind, to.clone(), dir)).or_default().push(n);
            }
        }
        m.into_iter().map(|((kind, to, dir), l)| Order {
            kind, to, dir,
            ids: l.iter().map(|n| self.items[*n].id).collect(),
            files: l.iter().map(|n| self.items[*n].file.clone()).collect(),
            image: self.prefs.image.clone(),
            media: self.prefs.media.clone(),
            home: settings::data_dir().join("converter"),
        }).collect()
    }
    /// These are still to be converted: what is ready is not done twice.
    fn undone(&mut self, of: impl Fn(&State) -> bool) {
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        self.items.iter_mut().filter(|i| states.get(&i.id).is_some_and(&of)).for_each(|i| i.made.clear());
    }
    fn start(&mut self, ctx: &Context, t: &I18n, again: bool) {
        let orders = self.orders(t, again);
        {
            let mut s = self.states.lock().unwrap_or_else(|e| e.into_inner());
            for o in &orders {
                for id in &o.ids {
                    s.insert(*id, State::Waiting);
                    if let Some(i) = self.items.iter_mut().find(|i| i.id == *id) {
                        // the archive of folders and the light video of a GIF belong to other kinds of work
                        i.made = o.to.clone();
                    }
                }
            }
        }
        self.cancel = Arc::default();
        let (s, c) = (self.states.clone(), self.cancel.clone());
        self.job.start(ctx, move || {
            let _busy = proc::Busy::long("a conversão de arquivos", "the file conversion");
            run(&orders, &s, &c)
        });
    }
    fn pick(&mut self, ctx: &Context, t: &I18n, k: Option<Kind>) {
        let every = |k: Kind| match k {
            Image => [img::NATIVE, img::RAW, img::OTHER].concat(),
            Video => media::VIDEO.to_vec(),
            Audio => media::AUDIO.to_vec(),
            Document => docs::inputs(),
            Archive => ARCHIVE.to_vec(),
            Other => vec![],
        };
        let (name, l) = (k.map_or(t.t("conv.filterAll"), |k| kind_name(t, k)).to_string(), k.map_or_else(|| KINDS.into_iter().flat_map(every).collect(), every));
        let title = t.t("conv.pickTitle").to_string();
        self.ask.open(ctx, move |d| if l.is_empty() { d.pick_folders() } else { d.set_title(title).add_filter(name, &l).add_filter("*", &["*"]).pick_files() });
    }

    fn first(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        if ui::drop_zone(ui, "ArrowRightLeft", t.tx("Solte aqui o que você quer converter", "Drop here what you want to convert"), t.tx("Ou clique para escolher. Pode misturar tipos: nada sai do seu PC.", "Or click to choose. Kinds can be mixed: nothing leaves your PC.")).clicked() {
            self.pick(&ctx, t, None);
        }
        ui.add_space(6.0);
        let tint = ui::here(&ctx).tint;
        let l = [
            (Image, t.tx("Foto do iPhone, RAW, PSD e DDS para JPG, PNG, WebP e outros", "iPhone photo, RAW, PSD and DDS to JPG, PNG, WebP and others")),
            (Video, t.tx("MP4, MKV, GIF ou pequeno para o Discord", "MP4, MKV, GIF or small for Discord")),
            (Audio, t.tx("MP3, FLAC, WAV, Opus, M4A", "MP3, FLAC, WAV, Opus, M4A")),
            (Document, t.tx("Word, Excel, PowerPoint, PDF, livros e tabelas", "Word, Excel, PowerPoint, PDF, books and tables")),
            (Archive, t.tx("Extrair ZIP, RAR, 7Z e TAR", "Extract ZIP, RAR, 7Z and TAR")),
            (Other, t.tx("Compactar em ZIP ou TAR.GZ", "Compress to ZIP or TAR.GZ")),
        ];
        ui::grid(ui, 270.0, l.len(), |ui, n| {
            let (k, line) = l[n];
            if ui::tile(ui, icon(Some(k)), tint, if k == Other { t.tx("Pastas", "Folders") } else { kind_name(t, k) }, line, None).clicked() {
                self.pick(&ctx, t, Some(k));
            }
        });
    }

    fn queue(&mut self, ui: &mut Ui, t: &I18n, groups: &[Group]) {
        const TALL: f32 = 58.0;
        let busy = self.job.running();
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut goals = vec![String::new(); self.items.len()];
        for g in groups {
            let to = self.goal(t, g);
            g.items.iter().for_each(|n| goals[*n] = to.clone());
        }
        let (mut gone, mut go) = (None, None);
        let ctx = ui.ctx().clone();
        let fresh = ui::card(ui, |ui| {
            // half a line more than fits says that there is more below
            egui::ScrollArea::vertical().id_salt("conv-queue").max_height(TALL * if busy { 9.5 } else { 5.5 }).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (n, i) in self.items.iter().enumerate() {
                    let state = states.get(&i.id).filter(|s| busy || i.made == goals[n] || **s == State::Cancelled);
                    let how = |how: &str, gpu: bool| match how {
                        "" | "gif" => String::new(),
                        "copy" => t.t("conv.copyBadge").into(),
                        h => format!("{} {h}", t.t(if gpu { "conv.gpuBadge" } else { "conv.cpuBadge" })),
                    };
                    let line = |v: Vec<String>| v.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                    let size = |b: u64| if b > 0 { t.bytes(b as f64) } else { String::new() };
                    let (text, color) = match state {
                        Some(State::Failed(e)) => (why(t, e), P.bad),
                        Some(State::Done { made: Made { lost: Some(l), .. }, bytes, seconds }) => (line(vec![lost(t, *l), size(*bytes), format!("{} s", t.num(*seconds, 1))]), P.warn),
                        Some(State::Done { made, bytes, seconds }) => {
                            let more = if made.files.len() > 1 { format!(" (+{})", made.files.len() - 1) } else { String::new() };
                            (line(vec![format!("{}{more}", made.files.first().map(|f| tool::name(f)).unwrap_or_default()), if i.bytes > 0 && *bytes > 0 { format!("{} → {}", size(i.bytes), size(*bytes)) } else { size(*bytes) }, how(&made.how, made.gpu), format!("{} s", t.num(*seconds, 1))]), P.muted)
                        }
                        Some(State::Working { how: h, gpu, speed, .. }) => (line(vec![t.t("conv.progress.encode").into(), if *speed > 0.0 { t.t("conv.progress.speed").replace("{x}", &t.num(*speed, 1)) } else { String::new() }, how(h, *gpu)]), P.muted),
                        _ => (line(vec![size(i.bytes), i.info.clone()]), P.muted),
                    };
                    let name = tool::name(&i.file);
                    let r = ui::row(ui, i.id, &format!("{name}. {text}"), false, TALL, |ui| {
                        ui::at_right(ui, |ui| match state {
                            Some(State::Done { made, .. }) => {
                                if let Some(f) = made.files.first() && ui::icon_button(ui, "FolderOpen", t.tx("Mostrar na pasta", "Show in folder")).clicked() {
                                    sys::show_in_folder(f);
                                }
                                ui::badge(ui, t.tx("Pronto", "Done"), if made.lost.is_some() { P.warn } else { P.ok });
                            }
                            Some(State::Working { part, .. }) => drop(match part {
                                Some(p) => ui::ring(ui, 42.0, Some(*p), ui::here(ui.ctx()).tint, &name, &format!("{:.0}%", p * 100.0)),
                                None => ui::spinner(ui),
                            }),
                            Some(State::Waiting) => drop(ui::badge(ui, t.tx("Na fila", "Waiting"), P.muted)),
                            s => {
                                if !busy && ui::icon_button(ui, "X", t.t("conv.remove")).clicked() {
                                    gone = Some(n);
                                }
                                match s {
                                    Some(State::Failed(_)) => drop(ui::badge(ui, t.t("conv.error"), P.bad)),
                                    Some(State::Cancelled) => drop(ui::badge(ui, t.t("conv.cancelled"), P.muted)),
                                    _ if i.kind.is_none() => drop(ui::spinner(ui)),
                                    _ => {
                                        ui.label(RichText::new(label(t, &goals[n])).font(theme::mono(12.0)).color(P.text));
                                        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                        ui::icon_at(ui, "ArrowRight", r.center(), 13.0, P.muted);
                                    }
                                }
                            }
                        });
                        thumb(ui, i.picture.as_ref(), icon(i.kind), vec2(44.0, 44.0));
                        ui.add_space(4.0);
                        let wide = ui.available_width();
                        let (a, b) = (ui::text_in(ui, &name, theme::medium(13.0), P.text, wide, 1), ui::text_in(ui, &text, FontId::proportional(12.0), color, wide, 1));
                        let cut = a.elided || b.elided;
                        let (r, resp) = ui.allocate_exact_size(vec2(wide, a.size().y + b.size().y + 3.0), Sense::hover());
                        let y = r.top() + a.size().y + 3.0;
                        ui.painter().galley(r.min, a, P.text);
                        ui.painter().galley(pos2(r.left(), y), b, color);
                        if cut {
                            resp.on_hover_text(format!("{}\n{text}", i.file.display()));
                        }
                    });
                    if r.clicked() {
                        go = Some(n);
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let more = ui::act(ui, "Plus", t.tx("Adicionar", "Add"), true).on_hover_text(t.tx("Ou solte mais arquivos aqui", "Or drop more files here")).clicked();
                let folder = ui::act(ui, "FolderPlus", t.tx("Pasta", "Folder"), true).on_hover_text(t.tx("Uma pasta vira um arquivo ZIP", "A folder becomes a ZIP file")).clicked();
                ui::at_right(ui, |ui| ui.label(RichText::new(format!("{} · {}", count(t, self.items.len()), t.bytes(self.items.iter().map(|i| i.bytes).sum::<u64>() as f64))).size(12.0).color(P.muted)));
                (more, folder)
            }).inner
        });
        if fresh.0 {
            self.pick(&ctx, t, None);
        }
        if fresh.1 {
            self.pick(&ctx, t, Some(Other));
        }
        if let Some(n) = go {
            match states.get(&self.items[n].id) {
                Some(State::Done { made: Made { files, .. }, .. }) if self.items[n].made == goals[n] => if let Some(f) = files.first() { sys::open_path(f); },
                _ => if let Some(g) = groups.iter().find(|g| g.items.contains(&n)) { self.group = g.key.clone() },
            }
        }
        if let Some(n) = gone {
            let i = self.items.remove(n);
            self.states.lock().unwrap_or_else(|e| e.into_inner()).remove(&i.id);
        }
    }

    fn output(&mut self, ui: &mut Ui, t: &I18n, groups: &[Group]) {
        let Some(at) = groups.iter().position(|g| g.key == self.group).or_else(|| (!groups.is_empty()).then_some(0)) else {
            ui::grid(ui, 250.0, 6, |ui, _| drop(ui::skeleton(ui, vec2(ui.available_width(), 62.0))));
            return;
        };
        if groups.len() > 1 {
            let names: Vec<String> = groups.iter().map(|g| format!("{} {}", if g.key == format!("{:?}", g.kind) { kind_name(t, g.kind).to_string() } else { g.key.to_uppercase() }, g.items.len())).collect();
            let mut now = at;
            ui::tabs_with(ui, &mut now, &groups.iter().zip(&names).enumerate().map(|(n, (g, s))| (n, icon(Some(g.kind)), s.as_str())).collect::<Vec<_>>());
            self.group = groups[now].key.clone();
            ui.add_space(4.0);
        }
        let g = groups.iter().find(|g| g.key == self.group).unwrap_or(&groups[at]);
        let now = self.goal(t, g);
        let mut to = now.clone();
        let best: Vec<_> = ideas(t, g.kind).into_iter().filter(|i| g.formats.contains(&i.0)).take(6).collect();
        ui::grid(ui, 250.0, best.len(), |ui, n| {
            let (f, icon, title, line) = best[n];
            let line = if f == "discord" { t.tx("Cabe em {n} MB", "Fits in {n} MB").replace("{n}", &t.num(self.prefs.media.limit, 0)) } else { line.into() };
            if option(ui, icon, title, &line, &label(t, f), now == f).clicked() {
                to = f.into();
            }
        });
        if g.kind == Document && self.no_office {
            ui::notice(ui, P.warn, t.t("conv.engine.loMissing"));
        }
        let rare = !best.iter().any(|i| i.0 == now);
        let title = if rare { format!("{}: {}", t.tx("Todos os formatos", "All formats"), label(t, &now)) } else { t.tx("Todos os formatos", "All formats").into() };
        ui::fold(title).id_salt("conv-all").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for f in &g.formats {
                    if ui::pick(ui, now == *f, if *f == "discord" { "Discord".into() } else { label(t, f) }).on_hover_text(about(t, g.kind, f)).clicked() {
                        to = (*f).into();
                    }
                }
            });
            ui::help(ui, &about(t, g.kind, &now));
        });
        self.options(ui, t, g.kind, &now);
        if to != now || rare {
            self.to.insert(g.key.clone(), to);
        }
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n, k: Kind, to: &str) {
        // the control of a line is laid out from the right
        fn pills(ui: &mut Ui, now: &mut u32, list: &[(u32, String)]) {
            for (v, name) in list.iter().rev() {
                ui::choice(ui, now, *v, name);
            }
        }
        fn list<T: PartialEq + Clone>(ui: &mut Ui, id: &str, now: &mut T, all: &[(T, String)]) {
            let text = all.iter().find(|x| x.0 == *now).map_or("--", |x| &x.1);
            ui::combo(id).selected_text(text).width(190.0).show_ui(ui, |ui| {
                for (v, name) in all {
                    ui::choice(ui, now, v.clone(), name);
                }
            });
        }
        let numbers = |l: &[u32], s: &str| l.iter().map(|v| (*v, format!("{v}{s}"))).collect::<Vec<_>>();
        let (i, m) = (&mut self.prefs.image, &mut self.prefs.media);
        let more = ui::fold(t.tx("Mais opções", "More options")).id_salt("conv-more");
        let gif = to == "gif" && k == Video;
        let sound = media::AUDIO_OUT.contains(&to);
        if PACK.contains(&to) || ["extract"].contains(&to) || k == Document {
        } else if k == Image && !["mp4", "webm"].contains(&to) {
            if to == "jpg" || ["webp", "avif"].contains(&to) && !i.lossless {
                ui::card(ui, |ui| ui::setting(ui, "Sliders", t.t("conv.opt.quality"), t.tx("Menos qualidade, menor o arquivo", "Less quality, smaller file"), |ui| {
                    ui.add(egui::Slider::new(&mut i.quality, 20..=100));
                }));
            }
            more.show(ui, |ui| {
                if ["webp", "avif"].contains(&to) {
                    ui::setting(ui, "Layers", t.t("conv.opt.lossless"), t.tx("Igual ao original, e maior", "Same as the original, and larger"), |ui| ui::switch(ui, &mut i.lossless, t.t("conv.opt.lossless")));
                }
                if to == "dds" {
                    let all: Vec<_> = img::DDS.iter().map(|d| (d.to_string(), t.t(&format!("conv.opt.dds.{d}")).to_string())).collect();
                    ui::setting(ui, "Gamepad2", t.t("conv.opt.ddsFormat"), "", |ui| list(ui, "conv-dds", &mut i.dds, &all));
                    ui::setting(ui, "Palette", t.t("conv.opt.srgb"), "", |ui| ui::switch(ui, &mut i.srgb, t.t("conv.opt.srgb")));
                    ui::setting(ui, "Layers", t.t("conv.opt.mipmaps"), "", |ui| ui::switch(ui, &mut i.mipmaps, t.t("conv.opt.mipmaps")));
                }
                if to != "ico" && to != "cur" {
                    ui::setting(ui, "Expand", t.tx("Caber em", "Fit in"), t.tx("Largura e altura máximas. A proporção fica, e o que é menor não aumenta.", "Largest width and height. The proportion stays, and what is smaller does not grow."), |ui| {
                        for (n, v) in [&mut i.height, &mut i.width].into_iter().enumerate() {
                            if n == 1 {
                                ui.label("×");
                            }
                            ui.add(egui::DragValue::new(v).range(0..=30000).custom_formatter(|v, _| if v == 0.0 { "auto".into() } else { format!("{v}") }).custom_parser(|s| s.parse().ok().or(Some(0.0))));
                        }
                    });
                }
                if img::TAGGED.contains(&to) {
                    ui::setting(ui, "Tag", t.t("conv.opt.keepMeta"), t.tx("Desligado, o lugar e a data da foto não vão junto", "Off, the place and date of the photo stay out"), |ui| ui::switch(ui, &mut i.keep_metadata, t.t("conv.opt.keepMeta")));
                }
            });
        } else if to == "discord" {
            ui::card(ui, |ui| ui::setting(ui, "Send", t.tx("Tamanho máximo", "Largest size"), t.tx("O Discord grátis aceita 10 MB; com Nitro, 500 MB", "Free Discord takes 10 MB; with Nitro, 500 MB"), |ui| {
                let mut n = m.limit as u32;
                pills(ui, &mut n, &numbers(&[10, 25, 50, 100, 500], " MB"));
                m.limit = f64::from(n);
            }));
        } else if gif {
            ui::card(ui, |ui| {
                ui::setting(ui, "Expand", t.t("conv.opt.gifWidth"), "", |ui| pills(ui, &mut m.gif_width, &numbers(&[320, 480, 640, 800], " px")));
                ui::setting(ui, "Film", t.t("conv.opt.gifFps"), "", |ui| pills(ui, &mut m.gif_fps, &numbers(&[10, 15, 20, 24], "")));
            });
        } else {
            let lossy = ["mp3", "aac", "m4a", "opus", "ogg", "wma", "ac3"].contains(&to);
            if lossy {
                ui::card(ui, |ui| ui::setting(ui, "Headphones", t.t("conv.opt.quality"), t.tx("Em kbit/s. 192 já soa como o original para quase todos", "In kbit/s. 192 already sounds like the original to most"), |ui| pills(ui, &mut m.bitrate, &numbers(&[128, 192, 256, 320], ""))));
            } else if !sound {
                ui::card(ui, |ui| ui::setting(ui, "Gauge", t.t("conv.opt.preset"), "", |ui| {
                    for p in ["high", "balanced", "fast"] {
                        ui::choice(ui, &mut m.preset, p.into(), t.t(&format!("conv.opt.preset.{p}")));
                    }
                }));
            }
            let cards = self.cards.as_ref();
            more.show(ui, |ui| {
                if !sound {
                    let list_of = |l: &[u32], s: &str| std::iter::once((0, t.t("conv.opt.source").to_string())).chain(numbers(l, s)).collect::<Vec<_>>();
                    ui::setting(ui, "Expand", t.t("conv.opt.resolution"), "", |ui| list(ui, "conv-res", &mut m.height, &list_of(&[2160, 1440, 1080, 720, 480], "p")));
                    ui::setting(ui, "Film", t.t("conv.opt.fps"), "", |ui| list(ui, "conv-fps", &mut m.fps, &list_of(&[60, 30, 24], "")));
                    let codecs = media::codecs(to);
                    if !codecs.contains(&m.codec.as_str()) {
                        m.codec = "auto".into();
                    }
                    if codecs.len() > 1 {
                        let all: Vec<_> = std::iter::once(("auto".to_string(), t.t("conv.opt.codecAuto").to_string())).chain(codecs.iter().map(|c| (c.to_string(), c.to_uppercase()))).collect();
                        ui::setting(ui, "Cpu", t.t("conv.opt.codec"), "", |ui| list(ui, "conv-codec", &mut m.codec, &all));
                    }
                    let found = match cards {
                        Some(c) if c.is_empty() => t.t("conv.engine.gpuNone").to_string(),
                        Some(c) => t.t("conv.engine.gpuFound").replace("{list}", &c.join(", ")),
                        None => String::new(),
                    };
                    let all: Vec<_> = ["auto", "gpu", "cpu"].into_iter().filter(|e| *e != "gpu" || cards.is_none_or(|c| !c.is_empty())).map(|e| (e.to_string(), t.t(&format!("conv.opt.encoder.{e}")).to_string())).collect();
                    ui::setting(ui, "Gpu", t.t("conv.opt.encoder"), &found, |ui| list(ui, "conv-enc", &mut m.encoder, &all));
                    ui::setting(ui, "Coffee", t.tx("Deixar o PC livre", "Keep the PC free"), t.tx("Converte com prioridade baixa", "Converts at low priority"), |ui| ui::switch(ui, &mut m.gentle, t.tx("Deixar o PC livre", "Keep the PC free")));
                }
                ui::setting(ui, "Copy", t.t("conv.opt.copy"), t.tx("Leva segundos e não perde qualidade", "Takes seconds and loses no quality"), |ui| ui::switch(ui, &mut m.copy, t.t("conv.opt.copy")));
            });
        }
    }

    fn foot(&mut self, ui: &mut Ui, t: &I18n, groups: &[Group]) {
        let busy = self.job.running();
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let left = groups.iter().map(|g| { let to = self.goal(t, g); g.items.iter().filter(|n| self.items[**n].made != to).count() }).sum::<usize>();
        let (mut done, mut bad, mut part) = (0, 0, 0.0);
        let mine: Vec<&State> = self.items.iter().filter_map(|i| states.get(&i.id)).collect();
        for s in &mine {
            match s {
                State::Done { .. } => done += 1,
                State::Failed(_) | State::Cancelled => bad += 1,
                State::Working { part: p, .. } => part += p.unwrap_or(0.0),
                State::Waiting => {}
            }
        }
        let ctx = ui.ctx().clone();
        let ready = !groups.is_empty() && !self.items.iter().any(|i| i.kind.is_none());
        ui::dock(ui, "conv", |ui| {
            if busy {
                let all = mine.len().max(1) as f32;
                ui::ring(ui, 40.0, Some(((done + bad) as f32 + part) / all), ui::here(&ctx).tint, t.t("conv.progress.encode"), &format!("{}/{}", done + bad, mine.len()));
                ui.add_space(4.0);
                let stopping = self.cancel.load(Relaxed);
                ui.label(RichText::new(if stopping { t.t("conv.cancelling") } else { t.tx("Convertendo. Pode usar o PC normalmente.", "Converting. You can go on using the PC.") }).color(P.text));
                ui::at_right(ui, |ui| if ui::act(ui, "X", t.t("conv.cancel"), !stopping).clicked() { self.cancel.store(true, Relaxed) });
                return;
            }
            let ended = left == 0 && !mine.is_empty();
            ui::at_right(ui, |ui| {
                if ended {
                    let first = self.items.iter().find_map(|i| match states.get(&i.id) { Some(State::Done { made, .. }) => made.files.first(), _ => None });
                    if let Some(f) = first && ui::go(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
                        sys::show_in_folder(f);
                    }
                    if bad > 0 {
                        if ui::act(ui, "RotateCcw", t.tx("Tentar de novo", "Try again"), true).on_hover_text(t.tx("Só o que falhou", "Only what failed")).clicked() {
                            self.undone(|s| matches!(s, State::Failed(_)));
                            self.start(&ctx, t, false);
                        }
                    } else if ui::act(ui, "RotateCcw", t.tx("Converter de novo", "Convert again"), true).clicked() {
                        self.start(&ctx, t, true);
                    }
                    if ui::act(ui, "Plus", t.tx("Novos arquivos", "New files"), true).clicked() {
                        self.clear();
                    }
                } else {
                    let kinds: Vec<String> = groups.iter().map(|g| self.goal(t, g)).collect();
                    let text = match (kinds.iter().all(|k| k == "extract"), kinds.iter().all(|k| PACK.contains(&k.as_str())), left) {
                        (true, ..) => t.tx("Extrair", "Extract").to_string(),
                        (_, true, _) => t.tx("Compactar", "Compress").to_string(),
                        (.., 1) => t.tx("Converter", "Convert").to_string(),
                        (.., n) => format!("{} {}", t.tx("Converter", "Convert"), count(t, n)),
                    };
                    if ui::go(ui, "ArrowRightLeft", &text, ready).clicked() {
                        self.start(&ctx, t, false);
                    }
                }
            });
            if ended {
                ui::badge(ui, &format!("{done} {}", t.tx(if done == 1 { "pronto" } else { "prontos" }, "done")), P.ok);
                if bad > 0 {
                    ui::badge(ui, &format!("{bad} {}", t.tx("sem converter", "not converted")), P.warn);
                }
                return;
            }
            if ui::act(ui, "Folder", t.tx("Salvar em", "Save in"), true).clicked() {
                let at = self.dir.clone().or_else(|| self.items.first().and_then(|i| i.file.parent().map(Path::to_path_buf)));
                let title = t.t("conv.outDirTitle").to_string();
                self.ask_dir.open(&ctx, move |d| at.map_or(d.clone(), |p| d.set_directory(p)).set_title(title).pick_folder());
            }
            if self.dir.is_some() && ui::icon_button(ui, "X", t.tx("Voltar para a pasta de cada arquivo", "Back to the folder of each file")).clicked() {
                self.dir = None;
            }
            let text = self.dir.as_ref().map_or_else(|| t.tx("Na pasta de cada arquivo", "In the folder of each file").into(), |d| d.display().to_string());
            ui.add(egui::Label::new(RichText::new(&text).size(12.5).color(P.soft)).truncate());
        });
    }
    fn clear(&mut self) {
        self.items.clear();
        self.states.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.new.clear();
        self.unseen.clear();
        self.looks.stop();
        self.to.clear();
    }
}
fn count(t: &I18n, n: usize) -> String {
    format!("{n} {}", if n == 1 { t.tx("arquivo", "file") } else { t.tx("arquivos", "files") })
}
fn about(t: &I18n, k: Kind, to: &str) -> String {
    let key = match (k, to) {
        (_, "discord") => return t.tx("MP4 que cabe no limite de envio do Discord", "MP4 that fits the upload limit of Discord").into(),
        (_, "zip") => "conv.arc.zipDesc".into(),
        (_, "extract") => "conv.arc.extractDesc".into(),
        (_, "tar.gz") => "conv.arc.targzDesc".into(),
        (Document, f) => format!("conv.doc.{f}"),
        (Video, "gif") => "conv.fmt.vgif".into(),
        (Video, "mp3") => "conv.fmt.vmp3".into(),
        (_, f) => format!("conv.fmt.{f}"),
    };
    t.t(&key).into()
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &Context) {
        std::thread::spawn(tool::sweep);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        if self.saved.is_none() {
            self.prefs = settings::load("converter");
            self.saved = Some(self.prefs.clone());
        }
        if self.job.poll().is_some() {
            self.undone(|s| matches!(s, State::Cancelled)); // the button goes on with the rest
        }
        if let Some(Ok(v)) = self.hardware.poll() {
            self.cards = Some(v);
        }
        if self.cards.is_none() && !self.hardware.running() && self.items.iter().any(|i| i.kind == Some(Video)) {
            self.hardware.start(&ctx, || media::hardware().to_vec());
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let picked = self.ask.poll().unwrap_or_default();
        self.add([dropped, picked].concat());
        if let Some(d) = self.ask_dir.poll() {
            self.dir = Some(d);
        }
        self.learn(&ctx);
        let busy = self.job.running();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        ui::head(ui, t, |ui| {
            if !self.items.is_empty() && !busy && ui::act(ui, "Trash2", t.t("conv.clear"), true).clicked() {
                self.clear();
            }
        });
        if self.items.is_empty() {
            return self.first(ui, t);
        }
        let groups = self.groups();
        self.queue(ui, t, &groups);
        ui.add_space(8.0);
        if !busy {
            // a file could have left the list on this frame
            let groups = self.groups();
            if self.items.is_empty() {
                return;
            }
            self.output(ui, t, &groups);
        }
        let groups = self.groups();
        self.foot(ui, t, &groups);
        if self.saved.as_ref() != Some(&self.prefs) && !ctx.input(|i| i.pointer.any_down()) {
            if !cfg!(test) {
                settings::save_later("converter", &self.prefs);
            }
            self.saved = Some(self.prefs.clone());
        }
    }
    /// "file:" and paths separated by "|" fill the queue.
    fn open_tab(&mut self, tab: &str) {
        self.add(tab.strip_prefix("file:").unwrap_or(tab).split('|').map(PathBuf::from).filter(|p| p.is_absolute()).collect());
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.job.running().then(|| (t.tx("Convertendo", "Converting").into(), P.ok))
    }
    /// What is half done does not stay in the folder of the person.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.cancel.store(true, Relaxed);
        let mut job = std::mem::take(&mut self.job);
        job.running().then(|| Box::new(move || {
            for _ in 0..400 {
                if job.poll().is_some() {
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
    fn order(kind: Kind, files: Vec<PathBuf>, dir: &Path, to: &str) -> Order {
        Order { kind, ids: (0..files.len() as u32).collect(), files, dir: dir.into(), to: to.into(), image: Default::default(), media: Default::default(), home: dir.join("home") }
    }
    fn go(o: &Order) -> Vec<State> {
        let s = Mutex::new(o.ids.iter().map(|id| (*id, State::Waiting)).collect());
        run(std::slice::from_ref(o), &s, &AtomicBool::new(false));
        s.into_inner().unwrap().into_values().collect()
    }
    fn first(s: &State) -> &Path {
        match s {
            State::Done { made, .. } => &made.files[0],
            s => panic!("{s:?}"),
        }
    }
    fn with(files: &[(&str, Kind)]) -> Page {
        let mut p = Page::default();
        p.add(files.iter().map(|f| f.0.into()).collect());
        p.items.iter_mut().zip(files).for_each(|(i, f)| i.kind = Some(f.1));
        p
    }

    #[test]
    fn kinds() {
        for (e, k) in [("nef", Some(Image)), ("gz", Some(Archive)), ("flac", Some(Audio)), ("ts", Some(Video)), ("docx", Some(Document)), ("", None), ("dat", None)] {
            assert_eq!(kind(e), k, "{e}");
        }
        let t = tool::Temp::new().unwrap();
        image::RgbImage::new(2, 2).save(t.0.join("a.png")).unwrap();
        std::fs::rename(t.0.join("a.png"), t.0.join("a")).unwrap();
        std::fs::write(t.0.join("b"), "nothing").unwrap();
        assert_eq!((inside(&t.0.join("a")), inside(&t.0.join("b"))), (Image, Other), "by what is inside");
        assert_eq!((clock(84.2), clock(3725.0)), ("1:24".into(), "1:02:05".into()));
    }
    /// Every page of a scan gets its place, and none takes the one of a file that is there.
    #[test]
    fn a_document_of_pictures_becomes_one_file_for_each_page() {
        let t = tool::Temp::new().unwrap();
        let (f, out) = (t.0.join("scan.tif"), t.0.join("out"));
        std::fs::write(&f, img::tests::scan(&[(10, 40, 0), (200, 40, 0)], true)).unwrap();
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("scan-p002.png"), "mine").unwrap();
        let s = go(&order(Image, vec![f.clone(), f], &out, "png"));
        assert!(s.iter().all(|s| matches!(s, State::Done { made, .. } if made.files.len() == 2 && made.files.iter().all(|f| f.is_file()))), "{s:?}");
        assert_eq!(std::fs::read(out.join("scan-p002.png")).unwrap(), b"mine");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 5, "and nothing unfinished stays");
    }
    /// Which formats are offered, which one is proposed, and what each file is sent to do.
    #[test]
    fn a_mixed_queue_is_sorted_by_itself() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        for l in [dh_core::i18n::Lang::Pt, dh_core::i18n::Lang::En] {
            for (_, icon, ..) in KINDS.iter().flat_map(|k| ideas(&I18n::new(l), *k).into_iter().map(|i| (i.0, i.1)).collect::<Vec<_>>()).map(|i| (i.0, i.1)) {
                assert!(ui::has_icon(icon), "{icon}");
            }
        }
        let mut p = with(&[(r"C:\a\x.jpeg", Image), (r"C:\b\y.mp4", Video), (r"C:\a\z.gif", Image), (r"C:\b\n.json", Document), (r"C:\b\l.docx", Document)]);
        let g = p.groups();
        assert_eq!(g.iter().map(|g| (g.key.as_str(), g.items.len(), p.goal(&t, g))).collect::<Vec<_>>(), [("Image", 2, "jpg".to_string()), ("Video", 1, "discord".into()), ("docx", 1, "pdf".into()), ("json", 1, "csv".into())]);
        assert!(!g[0].formats.contains(&"mp4") && g[0].formats.ends_with(&PACK));
        // documents that share something stay together
        assert_eq!(with(&[(r"C:\a.docx", Document), (r"C:\b.xlsx", Document)]).groups().len(), 1);
        p.no_office = true;
        assert!(!p.groups()[2].formats.contains(&"pdf"));
        p.no_office = false;
        // each beside its file, and what goes in an archive in only one, whatever its kind
        for k in ["Image", "Video"] {
            p.to.insert(k.into(), "zip".into());
        }
        let o = p.orders(&t, false);
        let zip: Vec<_> = o.iter().filter(|o| o.to == "zip").collect();
        assert!(zip.len() == 1 && zip[0].files.len() == 3 && zip[0].dir == Path::new(r"C:\a") && zip[0].kind == Other);
        p.dir = Some(r"D:\out".into());
        assert!(p.orders(&t, false).iter().all(|o| o.dir == Path::new(r"D:\out")));
        // a GIF becomes a video with ffmpeg, and what was made is not made again
        let mut p = with(&[(r"C:\a\z.gif", Image)]);
        p.to.insert("Image".into(), "mp4".into());
        assert_eq!(p.orders(&t, false)[0].kind, Video);
        p.items[0].made = "mp4".into();
        assert!(p.orders(&t, false).is_empty() && p.orders(&t, true).len() == 1);
        // stopped half way: only the rest is still to be done
        let mut p = with(&[(r"C:\a\1.png", Image), (r"C:\a\2.png", Image), (r"C:\a\3.png", Image)]);
        p.to.insert("Image".into(), "webp".into());
        for (i, s) in p.items.iter_mut().zip([State::Done { made: Made::default(), bytes: 1, seconds: 0.0 }, State::Failed("x".into()), State::Cancelled]) {
            i.made = "webp".into();
            p.states.lock().unwrap().insert(i.id, s);
        }
        p.undone(|s| matches!(s, State::Cancelled));
        assert_eq!(p.orders(&t, false)[0].files, [Path::new(r"C:\a\3.png")]);
        p.undone(|s| matches!(s, State::Failed(_)));
        assert_eq!(p.orders(&t, false)[0].files.len(), 2);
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
        let c = Mutex::new(BTreeMap::from([(0, State::Waiting)]));
        run(&[order(Image, vec![a], &t.0, "jpg")], &c, &AtomicBool::new(true));
        assert_eq!(c.into_inner().unwrap()[&0], State::Cancelled);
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
        assert_eq!(x[1], State::Failed("archive".into()));
        // a folder with a dot in its name keeps the whole name
        let v = t.0.join("Projeto 1.2");
        std::fs::create_dir(&v).unwrap();
        std::fs::write(v.join("x"), "1").unwrap();
        assert_eq!(tool::name(first(&go(&order(Archive, vec![v], &out, "zip"))[0])), "Projeto 1.2.zip");
        assert!(std::fs::read_dir(&out).unwrap().flatten().all(|e| !tool::name(&e.path()).starts_with('.')), "no leftovers");
        assert_eq!(names_inside(&[r"C:\x\a.txt".into(), r"D:\x\a.txt".into()]).unwrap_err(), "same-name: a.txt");
        // names that the tar.exe of Windows cannot take, more files than a command line holds, a folder with one of its own files,
        // and the archive written inside the folder that is packed
        let many = t.0.join("muitos");
        std::fs::create_dir(&many).unwrap();
        for i in 0..500 {
            std::fs::write(many.join(format!("{}{i}", "comprido ".repeat(9))), "").unwrap();
        }
        std::fs::create_dir(many.join("日本 😀")).unwrap();
        std::fs::write(many.join("日本 😀/Привет.txt"), "4").unwrap();
        std::fs::write(many.join("muitos"), "5").unwrap();
        for to in ["zip", "tar.gz"] {
            let mut l: Vec<PathBuf> = std::fs::read_dir(&many).unwrap().flatten().map(|e| e.path()).collect();
            let s = go(&order(Archive, l.clone(), &out, to));
            let x = go(&order(Archive, vec![first(&s[0]).into()], &out, "extract"));
            assert_eq!(std::fs::read_to_string(first(&x[0]).join("日本 😀/Привет.txt")).unwrap(), "4", "{to}");
            assert_eq!(std::fs::read_dir(first(&x[0])).unwrap().count(), l.len());
            l = vec![many.clone(), many.join("muitos")];
            let s = go(&order(Archive, l, &many, to));
            let z = first(&s[0]).to_path_buf();
            let x = go(&order(Archive, vec![z.clone()], &out, "extract"));
            assert_eq!(std::fs::read_to_string(first(&x[0]).join("muitos/muitos")).unwrap(), "5");
            assert_eq!(std::fs::read_dir(first(&x[0]).join("muitos")).unwrap().count(), 502, "all of them and not the archive");
            std::fs::remove_file(z).unwrap();
        }
    }
    /// What people download: made by other programs, with any name, a password, cut short, with links of Linux.
    #[test]
    fn archives_of_other_programs() {
        let t = tool::Temp::new().unwrap();
        let (from, out) = (t.0.join("de"), t.0.join("saída 日本"));
        std::fs::create_dir_all(from.join("日本 😀")).unwrap();
        std::fs::write(from.join("日本 😀/Привет.txt"), "4").unwrap();
        std::fs::write(from.join("ação.txt"), "1").unwrap();
        let make = |name: &str, more: &[&str], what: &str| {
            let mut c = proc::hidden(tool::seven().unwrap());
            c.arg("a").args(more).arg(t.0.join(name)).arg(what).current_dir(&t.0);
            assert!(tool::run(c, vec![], Duration::from_secs(60), &AtomicBool::new(false)).unwrap().ok(), "{name}");
            t.0.join(name)
        };
        make("x.tar", &[], "./de/*");
        let good = [make("Привет 😀.7z", &[], "./de/*"), make("x.tar.xz", &[], "x.tar"), make("y.tbz2", &["-tbzip2"], "x.tar"), t.0.join("x.tar")];
        for f in &good {
            let d = first(&go(&order(Archive, vec![f.clone()], &out, "extract"))[0]).to_path_buf();
            assert_eq!((std::fs::read_to_string(d.join("日本 😀/Привет.txt")).unwrap(), std::fs::read_to_string(d.join("ação.txt")).unwrap()), ("4".into(), "1".into()), "{f:?}");
        }
        assert!(out.join("Привет 😀").is_dir() && out.join("x (2)").is_dir());
        // one file alone, packed as Linux does
        let d = first(&go(&order(Archive, vec![make("n.log.xz", &[], "./de/ação.txt")], &out, "extract"))[0]).to_path_buf();
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 1);
        let whole = std::fs::read(&good[0]).unwrap();
        std::fs::write(t.0.join("cut.7z"), &whole[..whole.len() / 2]).unwrap();
        for (f, e) in [(make("p.zip", &["-pabc"], "./de/*"), "locked"), (make("p.7z", &["-pabc", "-mhe=on"], "./de/*"), "locked"), (t.0.join("cut.7z"), "archive")] {
            assert_eq!(go(&order(Archive, vec![f], &out, "extract")), [State::Failed(e.into())]);
        }
        let mut b = tar::Builder::new(File::create(t.0.join("linux.tar")).unwrap());
        let mut h = tar::Header::new_ustar();
        h.set_size(1);
        h.set_mode(0o644);
        b.append_data(&mut h.clone(), "p/a.txt", &b"x"[..]).unwrap();
        h.set_size(0);
        h.set_entry_type(tar::EntryType::Symlink);
        b.append_link(&mut h, "p/out", "../../../x").unwrap();
        b.into_inner().unwrap();
        let s = go(&order(Archive, vec![t.0.join("linux.tar")], &out, "extract"));
        assert!(matches!(&s[0], State::Done { made: Made { lost: Some(Lost::Links), .. }, .. }), "{s:?}");
        assert!(first(&s[0]).join("p/a.txt").is_file() && !first(&s[0]).join("p/out").exists());
        assert!(std::fs::read_dir(&out).unwrap().flatten().all(|e| !tool::name(&e.path()).starts_with('.')), "no leftovers");
        // two names that are one for Windows, and a .gz with something after its end
        let mut z = zip::ZipWriter::new(File::create(t.0.join("caso.zip")).unwrap());
        for (n, b) in [("Makefile", "1"), ("makefile", "2")] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let d = first(&go(&order(Archive, vec![t.0.join("caso.zip")], &out, "extract"))[0]).to_path_buf();
        let mut both: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        both.sort();
        assert_eq!(both, ["1", "2"]);
        let gz = make("fim.tar.gz", &["-tgzip"], "x.tar");
        let whole = std::fs::read(&gz).unwrap();
        std::fs::write(&gz, [&whole[..], b"something else at the end"].concat()).unwrap();
        let d = first(&go(&order(Archive, vec![gz.clone()], &out, "extract"))[0]).to_path_buf();
        assert_eq!(std::fs::read_to_string(d.join("ação.txt")).unwrap(), "1");
        std::fs::write(&gz, &whole[..whole.len() / 2]).unwrap();
        assert_eq!(go(&order(Archive, vec![gz], &out, "extract")), [State::Failed("archive".into())]);
        assert_eq!((percent(b"  0%\x08\x08 43% 5 - x"), percent(b"100%"), percent(b"x")), (Some(0.43), Some(0.99), None));
    }
    /// The same button with documents and archives: what was made before it stays, the rest leaves nothing.
    #[test]
    fn a_stopped_queue_of_documents_and_archives() {
        let t = tool::Temp::new().unwrap();
        let (big, zip, out) = (t.0.join("grande.bin"), t.0.join("grande.zip"), t.0.join("saída"));
        std::fs::create_dir(&out).unwrap();
        let mut x = 1u64;
        let b: Vec<u8> = (0..150 << 17).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_le_bytes() }).collect();
        std::fs::write(&big, b).unwrap();
        let made = first(&go(&order(Other, vec![big.clone()], &t.0, "zip"))[0]).to_path_buf();
        assert_eq!(made, zip);
        std::fs::write(t.0.join("a.txt"), "Olá").unwrap();
        std::fs::write(t.0.join("b.rtf"), r"{\rtf1 Ol\'e1}").unwrap();
        let docs = vec![t.0.join("a.txt"), t.0.join("b.rtf")];
        for (mut o, at) in [(order(Other, vec![big.clone()], &out, "zip"), 0), (order(Other, vec![big], &out, "tar.gz"), 0), (order(Archive, vec![zip], &out, "extract"), 0), (order(Document, docs.clone(), &out, "docx"), 0), (order(Document, docs, &out, "pdf"), 1)] {
            o.home = t.0.join("home");
            let (cancel, last) = (AtomicBool::new(false), Mutex::new(vec![State::Waiting; o.files.len()]));
            // counted from the button: on a slow PC LibreOffice takes half a minute for the document before it
            let asked = std::sync::OnceLock::new();
            work(&o, &cancel, &|i, s| {
                if i == at && matches!(s, State::Working { .. }) {
                    asked.get_or_init(Instant::now);
                    cancel.store(true, Relaxed);
                }
                last.lock().unwrap()[i] = s;
            });
            let last = last.into_inner().unwrap();
            let took = asked.get().map(Instant::elapsed);
            assert!(took.is_some_and(|d| d < Duration::from_secs(30)), "{} {took:?}", o.to);
            assert!(!last.iter().any(|s| matches!(s, State::Failed(_))), "{}: {last:?}", o.to); // `run` calls the rest cancelled
            let whole = last.iter().filter(|s| matches!(s, State::Done { .. })).count();
            let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.path()).collect();
            assert_eq!(left.len(), whole, "{}: {left:?} {last:?}", o.to);
            left.iter().for_each(|p| std::fs::remove_file(p).unwrap());
        }
    }
    /// Stopped in the middle: it says so, nothing stays beside, and no program holds the files any more.
    #[test]
    fn a_stopped_video_leaves_nothing() {
        let t = tool::Temp::new().unwrap();
        let (src, out) = (t.0.join("um filme.mkv"), t.0.join("saída"));
        std::fs::create_dir(&out).unwrap();
        let mut c = tool::gentle(&tool::ffmpeg().unwrap());
        c.args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=120", "-f", "lavfi", "-i", "sine=d=120", "-c:v", "mpeg4", "-c:a", "flac"]).arg(&src);
        assert!(tool::run(c, vec![], Duration::from_secs(120), &AtomicBool::new(false)).is_ok());
        let kept = std::fs::read(&src).unwrap();
        let mut o = order(Video, vec![src.clone(), src.clone()], &out, "mp4");
        (o.media.encoder, o.media.preset, o.media.copy) = ("cpu".into(), "high".into(), false);
        let (cancel, last) = (AtomicBool::new(false), Mutex::new(vec![State::Waiting, State::Waiting]));
        let began = Instant::now();
        work(&o, &cancel, &|i, s| {
            if matches!(s, State::Working { part: Some(p), .. } if p > 0.01) {
                cancel.store(true, Relaxed);
            }
            last.lock().unwrap()[i] = s;
        });
        assert!(began.elapsed() < Duration::from_secs(60) && cancel.load(Relaxed));
        assert!(matches!(&last.lock().unwrap()[..], [State::Cancelled, State::Waiting]), "{last:?}");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        assert!(std::fs::read(&src).unwrap() == kept);
        std::fs::rename(&src, t.0.join("b.mkv")).unwrap(); // nobody has it open
        // a place that is a file, and a file that another program has for itself
        let bad = go(&order(Video, vec![t.0.join("b.mkv")], &t.0.join("b.mkv"), "mp4"));
        assert!(matches!(&bad[0], State::Failed(_)), "{bad:?}");
        use std::os::windows::fs::OpenOptionsExt;
        let held = File::options().read(true).share_mode(0).open(t.0.join("b.mkv")).unwrap();
        let busy = go(&order(Video, vec![t.0.join("b.mkv")], &out, "mp4"));
        assert!(matches!(&busy[0], State::Failed(e) if why(&I18n::new(dh_core::i18n::Lang::En), e).contains("did not allow")), "{busy:?}");
        drop(held);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    }
    #[test]
    fn typescript_is_not_a_video() {
        let t = tool::Temp::new().unwrap();
        let f = t.0.join("a.ts");
        for (b, is) in [(&b"import x from 'y';"[..], true), (&[0x47, 0x40, 0, 0x10, 0, 0], false), (&[0, 0, 0, 1, 0x47, 0], false), (b"", false)] {
            std::fs::write(&f, b).unwrap();
            assert_eq!(code(&f), is);
        }
    }
    /// The place of the file is deeper than the 260 letters of the old Windows.
    #[test]
    fn a_very_long_place() {
        let t = tool::Temp::new().unwrap();
        let mut deep = t.0.clone();
        while deep.as_os_str().len() < 330 {
            deep.push("uma pasta de nome comprido");
        }
        std::fs::create_dir_all(&deep).unwrap();
        let a = deep.join("foto.png");
        image::RgbImage::new(20, 10).save(&a).unwrap();
        for to in ["webp", "png", "jpg", "zip"] {
            let kind = if to == "zip" { Archive } else { Image };
            assert!(first(&go(&order(kind, vec![a.clone()], &deep, to))[0]).is_file(), "{to}");
        }
        assert!(first(&go(&order(Archive, vec![deep.join("foto.zip")], &deep, "extract"))[0]).join("foto.png").is_file());
        // the same place for the other programs, and a name as long as Windows lets it be
        let long = "n".repeat(251);
        for (kind, input, from, to) in [(Audio, "sine=d=1", "wav", "flac"), (Video, "testsrc=d=1:s=64x48", "mkv", "webm"), (Document, "", "txt", "html")] {
            for name in ["curto", &long] {
                let f = deep.join(format!("{name}.{from}"));
                if input.is_empty() {
                    std::fs::write(&f, "ação").unwrap();
                } else {
                    let mut c = proc::hidden(tool::ffmpeg().unwrap());
                    c.args(["-loglevel", "error", "-f", "lavfi", "-i", input]).arg(t.0.join("x").with_extension(from));
                    assert!(tool::run(c, vec![], Duration::from_secs(60), &AtomicBool::new(false)).unwrap().ok());
                    std::fs::rename(t.0.join("x").with_extension(from), &f).unwrap();
                }
                let s = go(&order(kind, vec![f], &deep, to)).remove(0);
                println!("{to} {}: {s:?}", name.len());
                assert!(matches!(&s, State::Done { .. }), "{to} {}: {s:?}", name.len());
            }
        }
    }
    /// What a picture loses is said, and a limit never makes it grow.
    #[test]
    fn what_a_picture_loses_is_said() {
        let t = tool::Temp::new().unwrap();
        let gif = t.0.join("a.gif");
        let mut c = proc::hidden(tool::ffmpeg().unwrap());
        c.args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=d=1:s=64x48:r=5"]).arg(&gif);
        assert!(tool::run(c, vec![], Duration::from_secs(60), &AtomicBool::new(false)).unwrap().ok());
        for (to, said) in [("png", Some(Lost::Frames)), ("webp", None)] {
            let mut o = order(Image, vec![gif.clone()], &t.0, to);
            (o.image.width, o.image.height) = (1920, 1080);
            let s = go(&o);
            assert!(matches!(&s[0], State::Done { made, .. } if made.lost == said), "{to}: {s:?}");
            assert_eq!(image::image_dimensions(first(&s[0])).unwrap(), (64, 48), "{to}");
        }
        // half a download: the rest of the picture comes out gray, and it is told
        for e in ["jpg", "jxl", "qoi"] {
            let f = t.0.join(format!("noise.{e}"));
            image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([(x * y) as u8, (x ^ y) as u8, x as u8])).save(t.0.join("noise.png")).unwrap();
            go(&order(Image, vec![t.0.join("noise.png")], &t.0, e));
            let b = std::fs::read(&f).unwrap();
            for (n, said) in [(b.len(), None), (b.len() / 2, Some(Lost::Cut))] {
                std::fs::write(&f, &b[..n]).unwrap();
                let s = go(&order(Image, vec![f.clone()], &t.0, "png"));
                assert!(matches!(&s[0], State::Done { made, .. } if made.lost == said), "{e} {n}: {s:?}");
            }
            if e == "jpg" {
                std::fs::write(&f, &b[..b.len() - 2]).unwrap();
                assert!(!img::cut(&f, &AtomicBool::new(false)), "whole, and only without the mark of the end");
            }
        }
        // names that ffmpeg takes for a series of files
        let f = t.0.join("foto%03d.tga");
        let mut tga = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 20, 0, 10, 0, 24, 0];
        tga.resize(18 + 20 * 10 * 3, 90);
        std::fs::write(&f, tga).unwrap();
        assert_eq!(tool::name(first(&go(&order(Image, vec![f], &t.0, "tga"))[0])), "foto%03d (2).tga");
        let wide = t.0.join("wide.png");
        image::RgbImage::new(17000, 10).save(&wide).unwrap();
        let State::Failed(e) = &go(&order(Image, vec![wide], &t.0, "webp"))[0] else { panic!() };
        assert!(why(&I18n::new(dh_core::i18n::Lang::En), e).contains("too large"), "{e}");
    }
    /// Files that are empty, cut, full of something else, or of another kind than their name says.
    #[test]
    fn strange_files() {
        let t = tool::Temp::new().unwrap();
        let (src, out) = (t.0.join("ação 日本 😀 100% #1 & 'x'"), t.0.join("saída"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir(&out).unwrap();
        let ff = |args: &[&str], name: &str| {
            let mut c = proc::hidden(tool::ffmpeg().unwrap());
            c.args(["-loglevel", "error", "-y"]).args(args).arg(src.join(name));
            let o = tool::run(c, vec![], Duration::from_secs(60), &AtomicBool::new(false)).unwrap();
            assert!(o.ok(), "{name}: {}", o.stderr);
        };
        let picture = ["-f", "lavfi", "-i", "testsrc2=s=320x200:d=1", "-frames:v", "1"];
        for e in ["png", "jpg", "webp", "bmp", "tiff", "tga", "exr", "hdr", "jp2", "ppm", "pcx", "avif", "qoi", "dpx"] {
            ff(&picture, &format!("a.{e}"));
        }
        ff(&["-f", "lavfi", "-i", "testsrc2=s=64x48:d=1:r=5"], "a.gif");
        go(&order(Image, vec![src.join("a.png")], &src, "jxl"));
        let film = ["-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=4", "-f", "lavfi", "-i", "sine=d=4", "-shortest"];
        for e in ["mp4", "mkv", "webm", "mov", "avi", "wmv", "flv", "ts", "mpg", "3gp", "ogv"] {
            ff(&[&film[..], if e == "3gp" { &["-ar", "8000", "-ac", "1", "-s", "352x288"] } else { &[] }].concat(), &format!("v.{e}"));
        }
        for e in ["mp3", "wav", "flac", "m4a", "ogg", "opus", "wma", "aiff", "ac3", "wv"] {
            ff(&["-f", "lavfi", "-i", "sine=d=4"], &format!("s.{e}"));
        }
        std::fs::write(src.join("d.txt"), "Olá ação\r\n".repeat(50)).unwrap();
        std::fs::write(src.join("d.md"), "# Olá\n\nação\n").unwrap();
        std::fs::write(src.join("d.html"), "<h1>Olá</h1><p>ação").unwrap();
        std::fs::write(src.join("d.csv"), "a;b\n1,5;2\n").unwrap();
        std::fs::write(src.join("d.json"), "[{\"a\": 1,\n \"b\": 2}]").unwrap();
        std::fs::write(src.join("d.yaml"), "a: 1\nb: [1, 2]\n").unwrap();
        for to in ["docx", "odt", "rtf", "pdf"] {
            go(&order(Document, vec![src.join("d.txt")], &src, to));
        }
        go(&order(Document, vec![src.join("d.csv")], &src, "xlsx"));
        go(&order(Other, vec![src.join("d.txt"), src.join("a.png")], &src, "zip"));
        go(&order(Other, vec![src.join("d.txt"), src.join("a.png")], &src, "tar.gz"));
        let i18n = I18n::new(dh_core::i18n::Lang::Pt);
        let noise: Vec<u8> = (0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        // LibreOffice keeps its profile there
        for f in std::fs::read_dir(&src).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect::<Vec<_>>() {
            let (e, b) = (tool::ext(&f), std::fs::read(&f).unwrap());
            for (how, b) in [("empty", &b[..0]), ("half", &b[..b.len() / 2]), ("noise", &noise)] {
                let f = src.join(format!("{how}.{e}"));
                std::fs::write(&f, b).unwrap();
                let k = kind(&e).unwrap();
                let to = match k { Image => if e == "png" { "jpg" } else { "png" }, Video => "mp4", Audio => if e == "mp3" { "flac" } else { "mp3" }, Document => match e.as_str() { "json" => "csv", "yaml" => "json", "csv" => "xlsx", "pdf" => "txt", _ => "pdf" }, _ => "extract" };
                match go(&order(k, vec![f.clone()], &out, to)).remove(0) {
                    // a browser shows anything
                    State::Done { .. } => assert!(how != "noise" || e == "html", "{how}.{e}"),
                    State::Failed(x) => {
                        let said = why(&i18n, &x);
                        assert!(["danificado", "tem um erro na linha", "não é de texto", "não conseguiu abrir", "não tem", "Falta um componente"].iter().any(|w| said.contains(w)), "{how}.{e}: {said}");
                    }
                    s => panic!("{how}.{e}: {s:?}"),
                }
            }
        }
        assert!(std::fs::read_dir(&out).unwrap().flatten().all(|e| !tool::name(&e.path()).starts_with('.')), "no leftovers");
    }
    /// The whole screen: a file goes in, the format is chosen, the button is pressed and the result appears.
    #[test]
    fn screen_converts() {
        use egui_kittest::kittest::Queryable;
        let t = tool::Temp::new().unwrap();
        let a = t.0.join("a.png");
        image::RgbImage::new(20, 10).save(&a).unwrap();
        let mut p = Page { saved: Some(Prefs::default()), ..Default::default() };
        dh_core::Page::open_tab(&mut p, &format!("file:{}", a.display()));
        let mut h = crate::harness(p, I18n::new(dh_core::i18n::Lang::Pt));
        // up to 30 s: a busy PC starts the converter late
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
        until(&mut h, "20 × 10");
        h.get_by_label_contains("Para a web").click();
        h.run_steps(2);
        h.get_by_label("Converter").click();
        until(&mut h, "1 pronto");
        h.get_by_label_contains("a.webp");
        assert!(t.0.join("a.webp").is_file());
        // another format: the button is back
        h.get_by_label_contains("O menor arquivo").click();
        h.run_steps(2);
        h.get_by_label("Converter");
    }
}
