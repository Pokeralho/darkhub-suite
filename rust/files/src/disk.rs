//! What is on the disks: folders, drives, search and git. Nothing here changes anything.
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
            "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "bmp" | "ico" | "svg" | "tif" | "tiff" | "heic" | "avif" | "psd" | "dds" | "tga" | "raw" | "cr2" | "nef" => Self::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "flv" | "mpg" | "mpeg" => Self::Video,
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "mid" => Self::Music,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "tbz2" | "zst" | "lzma" | "lzh" | "arj" | "cab" | "001" => Self::Archive,
            "rs" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "py" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "go" | "java" | "kt" | "swift" | "php" | "rb" | "lua" | "sh" | "ps1" | "psm1" | "bat" | "cmd" | "sql" | "html" | "css" | "scss" | "vue" | "svelte" | "json" | "toml" | "yaml" | "yml" | "xml" | "wgsl" | "hlsl" | "glsl" | "dart" | "zig" => Self::Code,
            "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "csv" | "pdf" | "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "ppt" | "pptx" | "epub" | "srt" => Self::Text,
            "exe" | "msi" | "lnk" | "url" | "appref-ms" => Self::App,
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
    pub kind: Kind,
    /// Of a search: the folder it is in, from where the search began.
    pub inside: String,
    pub on: bool,
}
impl Entry {
    fn new(e: &std::fs::DirEntry) -> Option<Self> {
        let m = e.metadata().ok()?; // comes with the listing: the disk is not asked again
        let (name, a) = (e.file_name().to_string_lossy().into_owned(), m.file_attributes());
        let dir = a & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        Some(Self {
            path: e.path(),
            dir,
            size: if dir { 0 } else { m.file_size() },
            time: m.last_write_time(),
            hidden: a & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0,
            away: a & (FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0) != 0,
            kind: if dir { Kind::Folder } else { Kind::of(&name) },
            name,
            inside: String::new(),
            on: false,
        })
    }
    pub fn ext(&self) -> &str {
        if self.dir { "" } else { self.name.rsplit_once('.').map_or("", |(_, e)| e) }
    }
    pub fn when(&self) -> String {
        self.at().map_or(String::new(), |t| t.format("%d/%m/%Y %H:%M").to_string())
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
/// A program that wants to be taken for something else: `foto.jpg.exe`, or signs that turn the letters around.
pub fn trick(name: &str) -> bool {
    let (a, end) = split(name);
    let runs = [".exe", ".scr", ".com", ".pif", ".bat", ".cmd", ".vbs", ".vbe", ".jse", ".wsf", ".hta", ".msi", ".cpl", ".lnk"].contains(&end.to_lowercase().as_str());
    let turned = name.chars().any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'));
    runs && (turned || matches!(Kind::of(a.trim_end()), Kind::Image | Kind::Video | Kind::Music | Kind::Text) && a.contains('.'))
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
                let name = unsafe { StrCmpLogicalW(PCWSTR(self.3.as_ptr()), PCWSTR(o.3.as_ptr())) }.cmp(&0);
                let c = self.1.cmp(&o.1).then_with(|| self.2.cmp(&o.2));
                // the same kind or size: the names still go from A to Z
                let c = if c.is_eq() && (self.1 != 0 || !self.2.is_empty()) { return self.0.cmp(&o.0).then(name) } else { c.then(name) };
                self.0.cmp(&o.0).then(if self.4 { c.reverse() } else { c })
            }
        }
        let n = match by { By::Time => e.time, By::Size => e.size, _ => 0 };
        K(!e.dir, n, if by == By::Kind { e.ext().to_lowercase() } else { String::new() }, wide(&e.name), down, o.group.map_or(0, |g| part(e, g, today)) ^ if turn { 255 } else { 0 })
    });
}

/// Everything in a folder, in no order.
pub fn read(dir: &Path, hidden: bool) -> std::io::Result<Vec<Entry>> {
    Ok(std::fs::read_dir(dir)?.flatten().filter_map(|e| Entry::new(&e)).filter(|e| hidden || !e.hidden).collect())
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

/// Without accents and capitals.
pub use dh_core::nav::plain;

/// Every file and folder under `root` with these words in the name, some at a time. Links are not followed.
pub fn search(root: &Path, words: &str, hidden: bool, stop: &AtomicBool, mut found: impl FnMut(Vec<Entry>)) {
    const MOST: usize = 5000;
    let want: Vec<String> = plain(words).split_whitespace().map(Into::into).collect();
    if want.is_empty() {
        return;
    }
    // the nearest folders first
    let (mut next, mut n, mut l, mut told) = (std::collections::VecDeque::from([root.to_path_buf()]), 0, vec![], std::time::Instant::now());
    while let Some(d) = next.pop_front() {
        if stop.load(Relaxed) || n >= MOST {
            break;
        }
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Some(mut e2) = Entry::new(&e).filter(|e| hidden || !e.hidden) else { continue };
            if e2.dir && !e.file_type().is_ok_and(|t| t.is_symlink()) {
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
}

/// Files, folders and bytes inside.
pub fn weigh(dir: &Path, stop: &AtomicBool) -> Option<(u64, u64, u64)> {
    let (mut next, mut n) = (vec![dir.to_path_buf()], (0, 0, 0));
    while let Some(d) = next.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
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
}
/// Of the ones with something in them. It may wait for another computer.
pub fn drives() -> Vec<Drive> {
    let on = unsafe { GetLogicalDrives() };
    (0..26).filter(|n| on >> n & 1 == 1).filter_map(|n| {
        let letter = (b'A' + n) as char;
        let root = HSTRING::from(format!("{letter}:\\"));
        let icon = match unsafe { GetDriveTypeW(&root) } {
            2 => "Usb",
            4 => "Network",
            5 => "Disc",
            _ => "HardDrive",
        };
        let (mut name, mut all, mut free) = ([0u16; 64], 0, 0);
        unsafe {
            GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut all), None).ok()?;
            let _ = GetVolumeInformationW(&root, Some(&mut name), None, None, None, None);
        }
        let name = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
        Some(Drive { root: PathBuf::from(format!("{letter}:\\")), name, icon, all, free })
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

/// What a person writes or another program sends: `%APPDATA%`, `shell:Downloads`, quotes. Relative ones start at `from`.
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
    let mut p = PathBuf::from(out.replace('/', "\\"));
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
        git.parent()?.join(t.strip_prefix("gitdir:")?.trim())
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
    let b = dh_core::settings::no_bom(&b);
    if b.is_empty() || b.contains(&0) {
        return None;
    }
    let s = String::from_utf8_lossy(b);
    (s.chars().filter(|c| *c == '\u{FFFD}').count() * 50 < s.len()).then(|| s.lines().take(160).map(|l| l.chars().take(240).collect::<String>().replace('\t', "    ")).collect::<Vec<_>>().join("\n"))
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
        for bad in ["foto.jpg.exe", "nota.pdf      .scr", "video.MP4.lnk", "fatura\u{202E}fdp.exe"] {
            assert!(trick(bad), "{bad}");
        }
        for good in ["foto.jpg", "setup.exe", "app 1.2.3.exe", "x.tar.gz", "main.min.js", ".gitignore", "txt.exe"] {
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
        assert!(places().len() > 3 && drives().iter().any(|d| d.all > d.free));
    }
    #[test]
    fn the_branch_of_a_project() {
        let t = Temp::new("git").with(&[".git/", "src/deep/"]);
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        assert_eq!(branch(&t.0.join("src/deep")).as_deref(), Some("feat/x"));
    }
    #[test]
    fn a_text_is_read_and_a_program_is_not() {
        let t = Temp::new("text").with(&["a.txt"]);
        std::fs::write(t.0.join("b.bin"), [1, 0, 2]).unwrap();
        assert_eq!(text(&t.0.join("a.txt")).as_deref(), Some("a.txt"));
        assert_eq!(text(&t.0.join("b.bin")), None);
    }
}
