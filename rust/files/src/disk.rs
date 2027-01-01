//! What is on the disks: folders, drives, search and git. Nothing here changes anything.
use crate::inner;
use dh_core::theme::P;
use eframe::egui::Color32;
use std::cmp::Ordering;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Music,
    Archive,
    Code,
    Text,
    App,
    Disc,
    Other,
}
impl Kind {
    pub fn of(name: &str) -> Self {
        let ext = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
        match &*ext {
            "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "bmp" | "ico" | "svg" | "tif" | "tiff" | "heic" | "avif" | "psd" | "dds" | "tga" | "heif" | "jxl" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "orf" | "rw2" | "raf" => Self::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "flv" | "mpg" | "mpeg" | "m2ts" | "3gp" | "vob" | "ogv" => Self::Video,
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "mid" | "aif" | "aiff" => Self::Music,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "tbz2" | "zst" | "lzma" | "lzh" | "arj" | "cab" | "001" => Self::Archive,
            "rs" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "py" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "go" | "java" | "kt" | "swift" | "php" | "rb" | "lua" | "sh" | "ps1" | "psm1" | "bat" | "cmd" | "vbs" | "vbe" | "jse" | "wsf" | "reg" | "sql" | "htm" | "html" | "css" | "scss" | "vue" | "svelte" | "json" | "toml" | "yaml" | "yml" | "xml" | "wgsl" | "hlsl" | "glsl" | "dart" | "zig" => Self::Code,
            "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "csv" | "pdf" | "doc" | "docx" | "odt" | "ods" | "odp" | "rtf" | "xls" | "xlsx" | "xlsm" | "docm" | "ppt" | "pps" | "pptx" | "eml" | "msg" | "epub" | "srt" => Self::Text,
            "exe" | "msi" | "msix" | "appx" | "scr" | "com" | "pif" | "cpl" | "hta" | "jar" | "lnk" | "url" | "appref-ms" => Self::App,
            "iso" | "img" | "vhd" | "vhdx" => Self::Disc,
            _ => Self::Other,
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Image => "FileImage",
            Self::Video => "Film",
            Self::Music => "Music",
            Self::Archive => "FileArchive",
            Self::Code => "FileCode",
            Self::Text => "FileText",
            Self::App => "AppWindow",
            Self::Disc => "Disc",
            Self::Other => "File",
        }
    }
    pub fn tint(self) -> Color32 {
        match self {
            Self::Folder => P.corona,
            Self::Image => P.teal,
            Self::Video => P.violet,
            Self::Music => P.rose,
            Self::Archive => P.peach,
            Self::Code => P.sky,
            Self::Text => P.soft,
            Self::App => P.lime,
            Self::Disc | Self::Other => P.muted,
        }
    }
    /// Windows makes a picture of what is inside, or the program brings one.
    pub fn pictured(self) -> bool {
        matches!(self, Self::Image | Self::Video | Self::App)
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    /// Of the last change, as Windows counts: tenths of a microsecond since 1601.
    pub time: u64,
    pub hidden: bool,
    /// Only in the cloud: reading it would download it.
    pub away: bool,
    /// It leads somewhere else: what is seen in it is not in it.
    pub link: bool,
    pub kind: Kind,
    /// Of a search: the folder it is in, from where the search began.
    pub inside: String,
    pub on: bool,
}
impl Entry {
    fn new(e: &std::fs::DirEntry) -> Option<Self> {
        Some(Self::of(e.path(), &e.metadata().ok()?)) // comes with the listing: the disk is not asked again
    }
    /// One that a search from `root` found before, as it is now. None: it is not there any more.
    pub fn again(p: &Path, root: &Path) -> Option<Self> {
        let mut e = match inner::at(root) {
            Some((file, _)) => inner::read(&file, p.parent()?.strip_prefix(&file).ok()?).ok()?.into_iter().find(|e| e.path == p)?,
            None => Self::of(p.into(), &std::fs::symlink_metadata(p).ok()?),
        };
        e.inside = p.parent()?.strip_prefix(root).ok()?.display().to_string();
        Some(e)
    }
    /// One of an archive.
    pub fn packed(path: PathBuf, dir: bool, size: u64, time: u64, hidden: bool) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Self { path, dir, size: if dir { 0 } else { size }, time, hidden, away: false, link: false, kind: if dir { Kind::Folder } else { Kind::of(&name) }, name, inside: String::new(), on: false }
    }
    pub fn now(p: &Path) -> Option<Self> {
        Some(Self::of(p.into(), &std::fs::symlink_metadata(p).ok()?))
    }
    fn of(path: PathBuf, m: &std::fs::Metadata) -> Self {
        let (name, a) = (path.file_name().unwrap_or_default().to_string_lossy().into_owned(), m.file_attributes());
        let dir = a & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        Self {
            path,
            dir,
            size: if dir { 0 } else { m.file_size() },
            time: m.last_write_time(),
            hidden: a & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0,
            away: a & (FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0) != 0,
            link: m.file_type().is_symlink(),
            kind: if dir { Kind::Folder } else { Kind::of(&name) },
            name,
            inside: String::new(),
            on: false,
        }
    }
    pub fn ext(&self) -> &str {
        if self.dir { "" } else { self.name.rsplit_once('.').map_or("", |(_, e)| e) }
    }
    pub fn when(&self, t: &dh_core::i18n::I18n) -> String {
        self.at().map_or(String::new(), |d| d.format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string())
    }
    fn at(&self) -> Option<chrono::DateTime<chrono::Local>> {
        chrono::DateTime::from_timestamp((self.time / 10_000_000) as i64 - 11_644_473_600, 0).filter(|_| self.time > 0).map(|t| t.with_timezone(&chrono::Local))
    }
    fn day(&self) -> Option<chrono::NaiveDate> {
        self.at().map(|t| t.date_naive())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum By {
    #[default]
    Name,
    Time,
    Kind,
    Size,
}
/// How a folder shows what it has, as in the explorer of Windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum View {
    Huge,
    Large,
    Medium,
    List,
    Tiles,
    #[default]
    Details,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Order {
    pub view: View,
    pub by: By,
    pub down: bool,
    pub group: Option<By>,
}

/// The name, and the end that tells what it is, with its dot.
pub fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(n) if n > 0 => name.split_at(n),
        _ => (name, ""),
    }
}
/// What runs with a double click.
const RUNS: [&str; 27] = [".exe", ".scr", ".com", ".pif", ".bat", ".cmd", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh", ".ps1", ".hta", ".msi", ".msix", ".appx", ".msc", ".cpl", ".reg", ".chm", ".jar", ".scf", ".url", ".appref-ms", ".application", ".lnk"];
/// A program that wants to be taken for something else: `foto.jpg.exe`, or signs that turn the letters around.
pub fn trick(name: &str) -> bool {
    let (a, end) = split(name);
    if !RUNS.contains(&end.to_lowercase().as_str()) {
        return false;
    }
    let a = a.trim_end();
    let page = split(a).1.to_lowercase();
    name.chars().any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')) || matches!(Kind::of(a), Kind::Image | Kind::Video | Kind::Music | Kind::Text | Kind::Archive | Kind::Disc) || page == ".html" || page == ".htm"
}

/// Which part of the list it is in, when they are together by this. The names of the parts are in `view::part_name`.
fn part(e: &Entry, by: By, today: chrono::NaiveDate) -> u8 {
    use chrono::Datelike;
    match by {
        By::Name => match plain(&e.name).chars().next() {
            Some('0'..='9') => 0,
            Some('a'..='h') => 1,
            Some('i'..='p') => 2,
            Some('q'..='z') => 3,
            _ => 4,
        },
        By::Kind => e.kind as u8,
        By::Size if e.dir => 0,
        By::Size => 1 + [0, 16 << 10, 1 << 20, 128 << 20, 1 << 30, 4 << 30].iter().filter(|n| e.size > **n).count() as u8,
        By::Time => {
            let Some(d) = e.day() else { return 7 };
            let week = today - chrono::Days::new(u64::from(today.weekday().num_days_from_sunday()));
            let month = today.with_day(1).unwrap_or(today);
            let before = (month - chrono::Days::new(1)).with_day(1).unwrap_or(month);
            match d {
                d if d >= today => 0,
                d if d.succ_opt() == Some(today) => 1,
                d if d >= week => 2,
                d if d >= week - chrono::Days::new(7) => 3,
                d if d >= month => 4,
                d if d >= before => 5,
                d if d.year() == today.year() => 6,
                _ => 7,
            }
        }
    }
}
/// Where each part begins in what is shown.
pub fn parts(l: &[Entry], shown: &[usize], o: Order) -> Vec<(u8, usize)> {
    let Some(by) = o.group else { return vec![] };
    let (today, mut out) = (chrono::Local::now().date_naive(), Vec::<(u8, usize)>::new());
    for (n, i) in shown.iter().enumerate() {
        let p = part(&l[*i], by, today);
        if out.last().is_none_or(|x| x.0 != p) {
            out.push((p, n));
        }
    }
    out
}
/// Folders first, and names as Windows counts them: `file 2` before `file 10`. In parts, that is so inside each one.
pub fn sort(l: &mut [Entry], o: Order) {
    let (by, down, today) = (o.by, o.down, chrono::Local::now().date_naive());
    // the last days come first, unless the oldest were asked for
    let turn = o.group.is_some_and(|g| if g == By::Time { by == By::Time && !down } else { by == g && down });
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    l.sort_by_cached_key(|e| {
        struct K(bool, u64, String, Vec<u16>, bool, u8);
        impl PartialEq for K { fn eq(&self, o: &Self) -> bool { self.cmp(o).is_eq() } }
        impl Eq for K {}
        impl PartialOrd for K { fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) } }
        impl Ord for K {
            fn cmp(&self, o: &Self) -> Ordering {
                if self.5 != o.5 {
                    return self.5.cmp(&o.5);
                }
                let name = || unsafe { StrCmpLogicalW(PCWSTR(self.3.as_ptr()), PCWSTR(o.3.as_ptr())) }.cmp(&0);
                let c = self.1.cmp(&o.1).then_with(|| self.2.cmp(&o.2));
                // the same kind or size: the names still go from A to Z
                let c = if c.is_eq() && (self.1 != 0 || !self.2.is_empty()) { return self.0.cmp(&o.0).then_with(name) } else { c.then_with(name) };
                self.0.cmp(&o.0).then(if self.4 { c.reverse() } else { c })
            }
        }
        let n = match by { By::Time => e.time, By::Size => e.size, _ => 0 };
        K(!e.dir, n, if by == By::Kind { e.ext().to_lowercase() } else { String::new() }, wide(&e.name), down, o.group.map_or(0, |g| part(e, g, today)) ^ if turn { 255 } else { 0 })
    });
}

/// Everything in a folder, in no order.
pub fn read(dir: &Path, hidden: bool) -> std::io::Result<Vec<Entry>> {
    if let Some((file, rest)) = inner::at(dir) {
        return inner::read(&file, &rest).map(|l| l.into_iter().filter(|e| hidden || !e.hidden).collect());
    }
    let mut l = vec![];
    for e in std::fs::read_dir(dir)? {
        // a disk that was taken out in the middle: a part of the list is not the list
        l.extend(Entry::new(&e?).filter(|e| hidden || !e.hidden));
    }
    Ok(l)
}
/// What is in a folder, until its end or the first error: Windows tells the one of a disk that was taken out for ever.
pub fn inside(dir: &Path) -> impl Iterator<Item = std::fs::DirEntry> {
    until(std::fs::read_dir(dir).into_iter().flatten())
}
fn until<T>(l: impl Iterator<Item = std::io::Result<T>>) -> impl Iterator<Item = T> {
    l.map_while(Result::ok)
}
/// Changes when a folder does.
pub fn print(l: &[Entry]) -> u64 {
    // each on its own and then together: the order does not count
    l.iter().fold(l.len() as u64, |n, e| {
        let mut h = DefaultHasher::new();
        (&e.path, e.size, e.time, e.hidden, e.away).hash(&mut h);
        n.wrapping_add(h.finish())
    })
}

/// Without accents and capitals. A Mac writes the accent after the letter.
pub fn plain(s: &str) -> String {
    let s = dh_core::nav::plain(s);
    if s.is_ascii() { s } else { s.chars().filter(|c| !('\u{300}'..='\u{36F}').contains(c)).collect() }
}

/// Every file and folder under `root` with these words in the name, some at a time. Links are not followed.
/// True: there were too many, and it did not look at everything.
pub fn search(root: &Path, words: &str, hidden: bool, stop: &AtomicBool, mut found: impl FnMut(Vec<Entry>)) -> bool {
    const MOST: usize = 5000;
    let want: Vec<String> = plain(words).split_whitespace().map(Into::into).collect();
    if want.is_empty() {
        return false;
    }
    if let Some((file, rest)) = inner::at(root) {
        let mut l: Vec<Entry> = inner::below(&file, &rest).into_iter().filter(|e| (hidden || !e.hidden) && { let n = plain(&e.name); want.iter().all(|w| n.contains(w.as_str())) }).collect();
        l.iter_mut().for_each(|e| e.inside = e.path.parent().and_then(|p| p.strip_prefix(root).ok()).map_or(String::new(), |p| p.display().to_string()));
        let more = l.len() > MOST;
        l.truncate(MOST);
        if !stop.load(Relaxed) {
            found(l);
        }
        return more;
    }
    // the nearest folders first
    let (mut next, mut n, mut l, mut told) = (std::collections::VecDeque::from([root.to_path_buf()]), 0, vec![], std::time::Instant::now());
    while let Some(d) = next.pop_front() {
        if stop.load(Relaxed) || n >= MOST {
            break;
        }
        for e in inside(&d) {
            let Some(mut e2) = Entry::new(&e).filter(|e| hidden || !e.hidden) else { continue };
            if e2.dir && !e2.link {
                next.push_back(e2.path.clone());
            }
            let name = plain(&e2.name);
            if want.iter().all(|w| name.contains(w.as_str())) {
                e2.inside = d.strip_prefix(root).map_or(String::new(), |p| p.display().to_string());
                l.push(e2);
                n += 1;
            }
        }
        if !l.is_empty() && told.elapsed().as_millis() > 120 {
            found(std::mem::take(&mut l));
            told = std::time::Instant::now();
        }
    }
    if !stop.load(Relaxed) {
        found(l);
    }
    !next.is_empty() && n >= MOST
}

/// Files, folders and bytes inside.
pub fn weigh(dir: &Path, stop: &AtomicBool) -> Option<(u64, u64, u64)> {
    if let Some((file, rest)) = inner::at(dir) {
        return Some(inner::below(&file, &rest).iter().fold((0, 0, 0), |n, e| if e.dir { (n.0, n.1 + 1, n.2) } else { (n.0 + 1, n.1, n.2 + e.size) }));
    }
    let (mut next, mut n) = (vec![dir.to_path_buf()], (0, 0, 0));
    while let Some(d) = next.pop() {
        for e in inside(&d) {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                n.1 += 1;
                next.push(e.path());
            } else if !m.file_type().is_symlink() {
                (n.0, n.2) = (n.0 + 1, n.2 + m.file_size());
            }
        }
        if stop.load(Relaxed) {
            return None;
        }
    }
    Some(n)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub root: PathBuf,
    pub name: String,
    pub icon: &'static str,
    pub all: u64,
    pub free: u64,
    /// It is there and cannot be read: locked, or another computer that does not answer.
    pub shut: bool,
}
/// Which letters are taken, without asking any disk.
pub fn letters() -> u32 {
    unsafe { GetLogicalDrives() }
}
/// The disks of this PC with something in them, or (`net`) the ones of other computers, which may take half a minute to answer.
pub fn drives(net: bool) -> Vec<Drive> {
    let on = letters();
    (0..26).filter(|n| on >> n & 1 == 1).filter_map(|n| {
        let letter = (b'A' + n) as char;
        let root = HSTRING::from(format!("{letter}:\\"));
        let icon = match unsafe { GetDriveTypeW(&root) } {
            2 => "Usb",
            4 => "Network",
            5 => "Disc",
            _ => "HardDrive",
        };
        if net != (icon == "Network") {
            return None;
        }
        let (mut name, mut all, mut free) = ([0u16; 64], 0, 0);
        let shut = match unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut all), None) } {
            Ok(()) => false,
            Err(e) if net || e.code() == windows::Win32::Foundation::FVE_E_LOCKED_VOLUME => true,
            Err(_) => return None, // a reader without a card
        };
        if !shut {
            let _ = unsafe { GetVolumeInformationW(&root, Some(&mut name), None, None, None, None) };
        }
        let name = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
        Some(Drive { root: PathBuf::from(format!("{letter}:\\")), name, icon, all, free, shut })
    }).collect()
}

/// The folders that Windows gives to a person, wherever they were moved to: icon and place.
pub fn places() -> Vec<(&'static str, PathBuf)> {
    [("Home", FOLDERID_Profile), ("Monitor", FOLDERID_Desktop), ("Download", FOLDERID_Downloads), ("FileText", FOLDERID_Documents), ("Image", FOLDERID_Pictures), ("Film", FOLDERID_Videos), ("Music", FOLDERID_Music)]
        .into_iter().filter_map(|(icon, id)| Some((icon, known(&id)?))).collect()
}
fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from).filter(|p| p.is_dir())
    }
}

/// With the letters as they are on the disk: the `d:\fotos` that somebody writes is the same folder as `D:\Fotos`.
pub fn real(p: PathBuf) -> PathBuf {
    let mut b = vec![0u16; 33_000];
    let n = unsafe { GetLongPathNameW(&HSTRING::from(p.as_os_str()), Some(&mut b)) } as usize;
    if n == 0 || n >= b.len() {
        return p;
    }
    if b[1] == u16::from(b':') && let Ok(c) = u8::try_from(b[0]) {
        b[0] = c.to_ascii_uppercase().into();
    }
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(&b[..n]).into()
}
/// What a person writes or another program sends: `~`, `%APPDATA%`, `shell:Downloads`, quotes. Relative ones start at `from`.
pub fn place(s: &str, from: Option<&Path>) -> Option<PathBuf> {
    let s = s.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    if s.len() > 6 && s.is_char_boundary(6) && s[..6].eq_ignore_ascii_case("shell:") {
        unsafe {
            let i: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(s), None).ok()?;
            let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
            return s.map(PathBuf::from);
        }
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some((a, b)) = rest.split_once('%') {
        out += a;
        match b.split_once('%').and_then(|(n, after)| Some((std::env::var(n).ok()?, after))) {
            Some((v, after)) => (out += &v, rest = after).1,
            None => (out.push('%'), rest = b).1,
        }
    }
    out += rest;
    let out = out.replace('/', "\\");
    // as this window itself writes the folder of the person
    let mut p = match out.strip_prefix('~').filter(|r| r.is_empty() || r.starts_with('\\')) {
        Some(r) => PathBuf::from(std::env::var("USERPROFILE").ok()? + r),
        None => PathBuf::from(out),
    };
    if p.as_os_str().encode_wide().count() == 2 && p.to_string_lossy().ends_with(':') {
        p.push("\\"); // `D:` alone is where the program is on that drive
    }
    if p.is_relative() {
        p = from?.join(p);
    }
    std::path::absolute(p).ok()
}

/// The branch of the git project that a folder is in.
pub fn branch(dir: &Path) -> Option<String> {
    // another computer is slow to answer, once for each folder up
    if dir.to_string_lossy().starts_with(r"\\") {
        return None;
    }
    let git = dir.ancestors().map(|d| d.join(".git")).find(|g| g.exists())?;
    let git = if git.is_dir() { git } else {
        let t = std::fs::read_to_string(&git).ok()?;
        let to = t.strip_prefix("gitdir:")?.trim().replace('/', "\\");
        // a folder that came from somebody does not send this PC, and who is using it, to another computer
        if to.starts_with(r"\\") {
            return None;
        }
        git.parent()?.join(to)
    };
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    Some(head.strip_prefix("ref: refs/heads/").map_or_else(|| head.chars().take(7).collect(), Into::into))
}

/// The first lines of a text. None: it is not one.
pub fn text(p: &Path) -> Option<String> {
    use std::io::Read;
    let mut b = vec![];
    std::fs::File::open(p).ok()?.take(24_000).read_to_end(&mut b).ok()?;
    let s = letters_of(&b)?;
    Some(s.lines().take(160).map(|l| l.chars().take(240).collect::<String>().replace('\t', "    ")).collect::<Vec<_>>().join("\n"))
}
/// UTF-8, UTF-16 with its mark, or the old letters of Windows, as many subtitles and tables still have. None: not a text.
fn letters_of(b: &[u8]) -> Option<String> {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    if let Some(b) = b.strip_prefix(&[0xFF, 0xFE]) {
        return Some(wide(b, u16::from_le_bytes));
    }
    if let Some(b) = b.strip_prefix(&[0xFE, 0xFF]) {
        return Some(wide(b, u16::from_be_bytes));
    }
    let b = dh_core::settings::no_bom(b);
    if b.is_empty() || b.starts_with(b"%PDF") || b.iter().any(|c| *c < 32 && !matches!(c, b'\t' | b'\n' | b'\r' | 12 | 27)) {
        return None;
    }
    match std::str::from_utf8(b) {
        Ok(s) => Some(s.into()),
        // only cut in the middle of the last letter
        Err(e) if e.error_len().is_none() => Some(String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned()),
        Err(_) => {
            use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
            let mut w = vec![0u16; b.len()];
            let n = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w)) };
            (n > 0).then(|| String::from_utf16_lossy(&w[..n as usize]))
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// A folder of a test, gone at its end.
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("DarkHubFiles-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        pub fn with(self, files: &[&str]) -> Self {
            for f in files {
                let p = self.0.join(f);
                if f.ends_with('/') { std::fs::create_dir_all(p).unwrap() } else { std::fs::write(p, f).unwrap() }
            }
            self
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn names(l: &[Entry]) -> Vec<&str> {
        l.iter().map(|e| &*e.name).collect()
    }

    #[test]
    fn folders_come_first_and_numbers_count() {
        let t = Temp::new("sort").with(&["b/", "a10/", "a2/", "x 10.txt", "x 2.txt", "Foto.png", "main.rs"]);
        std::fs::write(t.0.join("main.rs"), "longer than the others by far").unwrap();
        let mut l = read(&t.0, false).unwrap();
        let sort = |l: &mut Vec<Entry>, by, down| sort(l, Order { by, down, ..Default::default() });
        sort(&mut l, By::Name, false);
        assert_eq!(names(&l), ["a2", "a10", "b", "Foto.png", "main.rs", "x 2.txt", "x 10.txt"]);
        sort(&mut l, By::Name, true);
        assert_eq!(names(&l), ["b", "a10", "a2", "x 10.txt", "x 2.txt", "main.rs", "Foto.png"]);
        sort(&mut l, By::Kind, false);
        assert_eq!(names(&l), ["a2", "a10", "b", "Foto.png", "main.rs", "x 2.txt", "x 10.txt"]);
        sort(&mut l, By::Size, true);
        assert_eq!(names(&l)[3], "main.rs");
    }
    #[test]
    fn together_by_what_they_have_in_common() {
        let t = Temp::new("parts").with(&["b/", "9.txt", "a.png", "z.exe", "old.txt"]);
        let mut l = read(&t.0, true).unwrap();
        l.iter_mut().find(|e| e.name == "old.txt").unwrap().time = 1;
        let mut go = |by, down, group| {
            let o = Order { by, down, group: Some(group), ..Default::default() };
            sort(&mut l, o);
            let p = parts(&l, &(0..l.len()).collect::<Vec<_>>(), o);
            p.iter().enumerate().map(|(n, x)| (x.0, l[x.1..p.get(n + 1).map_or(l.len(), |y| y.1)].iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>()
        };
        let is = |l: &[(u8, &str)]| l.iter().map(|x| (x.0, x.1.to_string())).collect::<Vec<_>>();
        assert_eq!(go(By::Name, false, By::Time), is(&[(0, "b 9.txt a.png z.exe"), (7, "old.txt")]));
        assert_eq!(go(By::Time, false, By::Time)[0].0, 7, "the oldest first");
        assert_eq!(go(By::Name, true, By::Name), is(&[(3, "z.exe"), (2, "old.txt"), (1, "b a.png"), (0, "9.txt")]));
        assert_eq!(go(By::Name, false, By::Kind).iter().map(|x| x.0).collect::<Vec<_>>(), [Kind::Folder as u8, Kind::Image as u8, Kind::Text as u8, Kind::App as u8]);
        assert_eq!(go(By::Name, false, By::Size), is(&[(0, "b"), (2, "9.txt a.png old.txt z.exe")]));
    }
    #[test]
    fn a_program_that_hides_what_it_is() {
        for bad in ["foto.jpg.exe", "nota.pdf      .scr", "video.MP4.lnk", "fatura\u{202E}fdp.exe", "nota.pdf.js", "boleto.pdf.ps1", "fotos.zip.scr", "pagina.html.hta", "a\u{202E}gpj.bat"] {
            assert!(trick(bad), "{bad}");
        }
        for good in ["foto.jpg", "setup.exe", "app 1.2.3.exe", "x.tar.gz", "main.min.js", ".gitignore", "txt.exe", "style.css.js", "Node.js.lnk", "x.zip", "fatura\u{202E}fdp.txt"] {
            assert!(!trick(good), "{good}");
        }
    }
    #[test]
    fn a_change_is_noticed_and_the_order_is_not() {
        let t = Temp::new("print").with(&["a", "b"]);
        let mut l = read(&t.0, false).unwrap();
        let was = print(&l);
        l.reverse();
        assert_eq!(print(&l), was);
        std::fs::write(t.0.join("a"), "more").unwrap();
        assert_ne!(print(&read(&t.0, false).unwrap()), was);
    }
    #[test]
    fn search_goes_down_and_forgets_accents() {
        let t = Temp::new("search").with(&["sub/deep/", "sub/deep/Canção nova.mp3", "nova cancao.txt", "other.txt"]);
        let (mut l, stop) = (vec![], AtomicBool::new(false));
        search(&t.0, "CANCAO nova", false, &stop, |x| l.extend(x));
        assert_eq!(names(&l), ["nova cancao.txt", "Canção nova.mp3"]);
        assert_eq!(l[1].inside, r"sub\deep");
        assert_eq!(weigh(&t.0, &stop).unwrap().0, 3);
        // as a Mac writes them
        std::fs::write(t.0.join("cancao\u{303}o.txt"), "").unwrap();
        l.clear();
        assert!(!search(&t.0, "canção", false, &stop, |x| l.extend(x)));
        assert_eq!(l.len(), 3, "{:?}", names(&l));
        // one of them again, as it is now
        let e = Entry::again(&t.0.join(r"sub\deep\Canção nova.mp3"), &t.0).unwrap();
        assert_eq!((e.inside.as_str(), e.dir, e.size > 0), (r"sub\deep", false, true));
        assert!(Entry::again(&t.0.join("gone"), &t.0).is_none());
    }
    #[test]
    fn a_link_is_told_and_not_followed() {
        let t = Temp::new("link").with(&["real/", "real/in.txt"]);
        assert!(dh_core::proc::hidden("cmd").args(["/c", "mklink", "/J"]).arg(t.0.join("real").join("again")).arg(t.0.join("real")).status().unwrap().success());
        let l = read(&t.0.join("real"), true).unwrap();
        let e = l.iter().find(|e| e.name == "again").unwrap();
        assert!(e.link && e.dir);
        let (stop, mut n) = (AtomicBool::new(false), 0);
        search(&t.0, "in.txt", true, &stop, |x| n += x.len());
        assert_eq!((n, weigh(&t.0, &stop)), (1, Some((1, 1, 11))));
    }
    #[test]
    fn what_is_written_becomes_a_place() {
        let win = std::env::var("SystemRoot").unwrap();
        assert_eq!(place("%SystemRoot%/System32", None), Some(PathBuf::from(&win).join("System32")));
        assert_eq!(place("\"C:\\a b\"", None), Some(r"C:\a b".into()));
        assert_eq!(place("c:", None), Some(r"c:\".into()));
        assert_eq!(place(r"..\x", Some(Path::new(r"C:\a\b"))), Some(r"C:\a\x".into()));
        assert_eq!((place("x", None), place("  ", None)), (None, None));
        assert_eq!(place("100%", Some(Path::new(r"C:\"))), Some(r"C:\100%".into()));
        assert!(places().len() > 3 && drives(false).iter().any(|d| d.all > d.free && !d.shut));
        let home = PathBuf::from(std::env::var("USERPROFILE").unwrap());
        assert_eq!((place("~", None), place("~/Documents", None), place("~x", Some(Path::new(r"C:\a")))), (Some(home.clone()), Some(home.join("Documents")), Some(r"C:\a\~x".into())));
        assert_eq!(real(PathBuf::from(win.to_lowercase()).join("SYSTEM32")).to_string_lossy(), format!(r"{}\System32", real(win.into()).display()));
        assert_eq!(real(r"C:\nao existe".into()), PathBuf::from(r"C:\nao existe"));
    }
    /// A disk taken out in the middle of its list: Windows gives the same error to whoever asks for the next one, for ever.
    #[test]
    fn the_end_of_a_disk_is_the_end_of_its_list() {
        let mut n = 0;
        let l = std::iter::from_fn(|| { n += 1; Some(if n < 3 { Ok(n) } else { Err(std::io::Error::from_raw_os_error(433)) }) });
        assert_eq!(until(l).collect::<Vec<_>>(), [1, 2]);
    }
    #[test]
    fn no_date_is_too_strange() {
        let t = dh_core::i18n::I18n::new(dh_core::i18n::Lang::En);
        let x = Temp::new("dates").with(&["a.txt"]);
        let mut l = read(&x.0, true).unwrap();
        for time in [0, 1, i64::MAX as u64, u64::MAX, 2_650_467_743_990_000_000] {
            l[0].time = time;
            l[0].when(&t);
            sort(&mut l, Order { group: Some(By::Time), ..Default::default() });
            parts(&l, &[0], Order { group: Some(By::Time), ..Default::default() });
        }
        l[0].time = 133_800_000_000_000_000;
        assert!(l[0].when(&t).starts_with("2024-12-"), "{}", l[0].when(&t));
    }
    #[test]
    fn the_branch_of_a_project() {
        let t = Temp::new("git").with(&[".git/", "src/deep/"]);
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        assert_eq!(branch(&t.0.join("src/deep")).as_deref(), Some("feat/x"));
        // one that sends to another computer is not followed
        std::fs::write(t.0.join("src/.git"), "gitdir: //127.0.0.1/none/x").unwrap();
        assert_eq!(branch(&t.0.join("src/deep")), None);
    }
    #[test]
    fn a_text_is_read_and_a_program_is_not() {
        let t = Temp::new("text").with(&["a.txt"]);
        std::fs::write(t.0.join("b.bin"), [1, 0, 2]).unwrap();
        assert_eq!(text(&t.0.join("a.txt")).as_deref(), Some("a.txt"));
        assert_eq!(text(&t.0.join("b.bin")), None);
        let of = |b: &[u8]| letters_of(b);
        assert_eq!(of(b"\xFF\xFEo\0i\0").as_deref(), Some("oi"));
        assert_eq!(of("ação".as_bytes()).as_deref(), Some("ação"));
        assert_eq!(of(&"aç".as_bytes()[..2]).as_deref(), Some("a"), "cut in the middle of a letter");
        if unsafe { windows::Win32::Globalization::GetACP() } == 1252 {
            assert_eq!(of(b"a\xE7\xE3o").as_deref(), Some("ação"));
        }
        assert!(of(b"%PDF-1.7\n\xE2\xE3").is_none() && of(b"MZ\x01\x02").is_none());
    }
}
