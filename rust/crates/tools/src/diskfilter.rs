//! What a file is (type by extension, category by path) and the filter language of the disk map.
//! Clauses joined by ";" must all match: `*.iso`, `\folder`, `>100mb`, `m<1week`, `:class:video`, `:attr:h-r`, `:red`; a leading "|" inverts.
use crate::diskplan::{TOP, key};
use crate::diskscan::Node;
use dh_core::i18n::I18n;
use std::collections::HashMap;

pub const CLASSES: [(&str, &[&str]); 9] = [
    ("video", &["mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "m2ts", "mts", "mpg", "mpeg"]),
    ("audio", &["mp3", "wav", "flac", "aac", "ogg", "wma", "m4a", "opus"]),
    ("image", &["jpg", "jpeg", "png", "gif", "bmp", "webp", "svg", "psd", "tif", "tiff", "heic", "raw", "cr2", "nef", "dds"]),
    ("archive", &["zip", "rar", "7z", "tar", "gz", "xz", "zst", "iso", "img", "cab", "pak", "vpk", "bsa", "ba2", "wim", "esd", "swm"]),
    ("program", &["exe", "dll", "msi", "msix", "appx", "bat", "cmd", "ps1", "sys", "ocx", "so"]),
    ("code", &["js", "ts", "tsx", "jsx", "json", "py", "rs", "cpp", "c", "h", "cs", "java", "go", "html", "css", "xml", "yml", "yaml", "map", "pdb", "obj", "lib", "rlib", "rmeta", "o", "a", "class", "jar", "wasm"]),
    ("document", &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "txt", "md", "csv", "rtf", "epub"]),
    ("data", &["vhd", "vhdx", "vmdk", "vdi", "qcow2", "db", "sqlite", "mdf", "ldf", "bak", "dmp", "log", "etl", "evtx", "tmp", "cache", "bin", "dat"]),
    ("other", &[]),
];
/// Index in `CLASSES`; the last is "other".
pub fn class_of(name: &str) -> usize {
    let ext = extension(name);
    CLASSES.iter().position(|c| c.1.iter().any(|e| e.eq_ignore_ascii_case(ext))).unwrap_or(CLASSES.len() - 1)
}
fn extension(name: &str) -> &str {
    name.rsplit_once('.').filter(|x| !x.0.is_empty()).map_or("", |x| x.1)
}

// ---- category ----

pub const CATEGORIES: [&str; 8] = ["system", "programs", "games", "personal", "archives", "dev", "junk", "other"];
pub const SYSTEM: usize = 0;
pub const JUNK: usize = 6;
const OTHER: usize = 7;

/// Lower-case names of a path without the drive or the server and share.
pub fn segments(path: &str) -> Vec<String> {
    let p = path.replace('/', "\\").to_lowercase();
    let skip = if p.starts_with("\\\\") { 2 } else { usize::from(p.as_bytes().get(1) == Some(&b':')) };
    p.split('\\').filter(|s| !s.is_empty()).skip(skip).map(Into::into).collect()
}

/// Index in `CATEGORIES`. The order of the rules matters: what Windows recreates, Windows, development, other caches, games, programs, archives, personal.
pub fn category<S: AsRef<str>>(segs: &[S], dir: bool) -> usize {
    let s: Vec<&str> = segs.iter().map(AsRef::as_ref).collect();
    let (Some(top), Some(name)) = (s.first().copied(), s.last().copied()) else { return OTHER };
    let ext = if dir { "" } else { extension(name) };
    let has = |list: &[&str]| s.iter().any(|x| list.contains(x));
    if s.len() == 1 && !dir && ["pagefile.sys", "hiberfil.sys", "swapfile.sys", "bootmgr", "bootnxt", "dumpstack.log", "dumpstack.log.tmp"].contains(&name) {
        return SYSTEM;
    }
    if ["windows.old", "$recycle.bin", "recycler", "temp", "tmp"].contains(&top) {
        return JUNK;
    }
    if top == "windows" {
        let regenerated = matches!(s.get(1), Some(&("temp" | "prefetch" | "minidump" | "livekernelreports" | "logs" | "panther" | "downloaded program files"))) || matches!(s.get(1..3), Some(["softwaredistribution", "download" | "deliveryoptimization"]));
        return if regenerated || has(&["deliveryoptimization"]) || ["dmp", "log", "tmp", "etl"].contains(&ext) { JUNK } else { SYSTEM };
    }
    if ["system volume information", "recovery", "boot", "efi", "$windows.~bt", "$windows.~ws", "$winreagent", "$sysreset", "$getcurrent", "config.msi", "msocache", "perflogs", "documents and settings", "$extend"].contains(&top) {
        return SYSTEM;
    }
    if top == "programdata" && s.len() > 1 {
        if s[1] == "microsoft" && has(&["wer", "deliveryoptimization"]) {
            return JUNK;
        }
        if ["microsoft", "package cache", "packages", "usoshared", "usoprivate", "regid.1991-06.com.microsoft", "ssh", "windowsholographicdevices", "darkos"].contains(&s[1]) {
            return SYSTEM;
        }
    }
    // before the caches, so node_modules\.cache stays here; what cargo builds is in target\debug or target\<system>\release
    if s.iter().position(|x| *x == "target").is_some_and(|i| s[i..].iter().take(3).any(|x| ["debug", "release"].contains(x))) || has(&["node_modules", ".git", ".svn", ".hg", "__pycache__", ".venv", "venv", ".gradle", ".m2", ".nuget", ".cargo", ".rustup", ".next", ".nuxt", ".turbo", ".parcel-cache", ".pytest_cache", ".mypy_cache", ".tox", "bower_components", ".vs", ".idea", ".angular", ".expo", ".cache", "npm-cache", ".pnpm-store", ".yarn", ".android", ".dotnet", "vcpkg"]) || ["pdb", "obj", "ilk", "pch", "ipch", "tlog", "rlib", "rmeta", "o", "a", "bc", "dwo", "class", "jar", "wasm"].contains(&ext) {
        return 5;
    }
    let folders = if dir { &s[..] } else { &s[..s.len() - 1] };
    if folders.iter().any(|x| ["$recycle.bin", "recycler", "temp", "tmp", "deliveryoptimization", "crashdumps", "crash reports", "crashpad", "reportarchive", "reportqueue", "cache", "cache2", "caches", "cache_data", "code cache", "gpucache", "shadercache", "dawncache", "grshadercache", "graphitedawncache", "inetcache", "temporary internet files", "webcache", "d3dscache", "dxcache", "glcache", "nv_cache", "service worker"].contains(x))
        || ["dmp", "mdmp", "hdmp", "log", "tmp", "temp", "old", "etl"].contains(&ext)
        || ext == "db" && (name.starts_with("thumbcache_") || name.starts_with("iconcache_"))
    {
        return JUNK;
    }
    if has(&["steamapps", "steamlibrary", "epic games", "gog games", "xboxgames", "modifiablewindowsapps", "riot games", "rockstar games", "ea games", "origin games", "ubisoft game launcher", "games", "my games", "battlestate games", "emulators"]) {
        return 2;
    }
    if ["program files", "program files (x86)", "programdata"].contains(&top) || has(&["windowsapps"]) || s.iter().position(|x| *x == "appdata").is_some_and(|i| s.len() > i + 1) {
        return 1;
    }
    if ["zip", "7z", "rar", "iso", "img", "msi", "msix", "msixbundle", "appx", "appxbundle", "cab", "tar", "gz", "tgz", "bz2", "xz", "zst", "dmg", "wim", "esd", "swm", "msu", "vhd", "vhdx", "vmdk", "vdi", "qcow2"].contains(&ext) || ext == "exe" && (has(&["downloads"]) || ["setup", "install", "update"].iter().any(|x| name.contains(x))) {
        return 4;
    }
    let personal = ["documents", "pictures", "videos", "music", "desktop", "downloads", "onedrive", "my documents", "saved pictures", "camera roll", "screenshots"];
    let media = matches!(class_of(name), 0..=2) || ["3gp", "heif", "arw", "dng", "avif", "aiff", "alac", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "epub", "mobi", "csv", "pst", "ost"].contains(&ext);
    if !dir && media || top == "users" && s.len() > 2 && personal.contains(&s[2]) || top != "users" && dir && personal.contains(&name) {
        return 3;
    }
    OTHER
}

// ---- filter ----

#[derive(Debug, Clone, PartialEq)]
enum What {
    Name(String),
    Folder(String),
    /// '<', '=' or '>'.
    Size(char, f64),
    /// Which of the three times, comparison, seconds.
    Age(usize, char, f64),
    Tag(Vec<u8>),
    Class(usize),
    /// Must have, must not have.
    Attr(u32, u32),
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter(Vec<(bool, What)>);

struct On<'a> {
    now: u32,
    tags: &'a HashMap<u64, u8>,
}

/// `*` and `?`, both already in lower case.
fn mask(m: &str, s: &str) -> bool {
    let (m, s): (Vec<char>, Vec<char>) = (m.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut back) = (0, 0, None);
    while j < s.len() {
        if m.get(i) == Some(&'*') {
            back = Some((i, j));
            i += 1;
        } else if m.get(i).is_some_and(|c| *c == '?' || *c == s[j]) {
            i += 1;
            j += 1;
        } else if let Some((a, b)) = back {
            back = Some((a, b + 1));
            i = a + 1;
            j = b + 1;
        } else {
            return false;
        }
    }
    m[i..].iter().all(|c| *c == '*')
}

impl Filter {
    pub fn parse(q: &str, t: &I18n) -> Result<Self, String> {
        let mut out = vec![];
        for raw in q.split(';').map(str::trim).filter(|c| !c.is_empty()) {
            let (not, c) = raw.strip_prefix('|').map_or((false, raw), |c| (true, c.trim()));
            if !c.is_empty() {
                out.push((not, Self::clause(&c.to_lowercase()).ok_or_else(|| format!("{} {c}", t.tx("Não entendi o filtro:", "Filter not understood:")))?));
            }
        }
        Ok(Self(out))
    }

    fn clause(c: &str) -> Option<What> {
        if let Some(c) = c.strip_prefix(':') {
            if let Some(c) = c.strip_prefix("class:") {
                return CLASSES.iter().position(|x| x.0 == c.trim()).map(What::Class);
            }
            if let Some(c) = c.strip_prefix("attr:") {
                let (mut need, mut without, mut minus) = (0, 0, false);
                for ch in c.chars().filter(|c| !c.is_whitespace()) {
                    let bit = match ch { '-' => { minus = true; continue } '+' => { minus = false; continue } 'r' => 1, 'h' => 2, 's' => 4, 'a' => 0x20, 'c' => 0x800, 'e' => 0x4000, 'o' => 0x1000, 'p' => 0x200, _ => return None };
                    *if minus { &mut without } else { &mut need } |= bit;
                    minus = false;
                }
                return (need | without != 0).then_some(What::Attr(need, without));
            }
            let tag = |s: &str| Some(match s.trim() { "r" | "red" => 1, "y" | "yellow" => 2, "g" | "green" => 3, "b" | "blue" => 4, _ => return None });
            return c.strip_prefix("tag:").unwrap_or(c).split(['+', ',']).map(tag).collect::<Option<_>>().map(What::Tag);
        }
        if let Some(f) = c.strip_prefix('\\') {
            let f = f.trim_end_matches('\\').trim();
            return (!f.is_empty()).then(|| What::Folder(if f.contains(['*', '?']) { f.into() } else { format!("*{f}*") }));
        }
        // ">100mb", or "m<1week" with the letter of the date in front
        let which = c.chars().next().and_then(|x| "mca".find(x)).filter(|_| c[1..].trim_start().starts_with(['<', '>', '=']));
        let r = if which.is_some() { c[1..].trim_start() } else { c };
        if !r.starts_with(['<', '>', '=']) {
            return Some(What::Name(if c.contains(['*', '?']) { c.into() } else { format!("*{c}*") })); // a word is part of the name
        }
        let op = r.chars().next()?;
        let r = &r[1..].trim().replace(',', "."); // 1,5gb
        let at = r.find(|x: char| !x.is_ascii_digit() && x != '.').unwrap_or(r.len());
        let (n, unit) = (r[..at].parse::<f64>().ok()?, r[at..].trim());
        let size = match unit { "" | "b" => 0, "k" | "kb" => 1, "m" | "mb" => 2, "g" | "gb" => 3, "t" | "tb" => 4, _ => -1 };
        if which.is_none() && size >= 0 {
            return Some(What::Size(op, n * 1024f64.powi(size)));
        }
        let by = match unit { "s" | "sec" | "second" | "seconds" | "segundo" | "segundos" => 1.0, "min" | "mins" | "minute" | "minutes" | "minuto" | "minutos" => 60.0, "h" | "hour" | "hours" | "hora" | "horas" => 3600.0, "d" | "day" | "days" | "dia" | "dias" => 86400.0, "w" | "week" | "weeks" | "semana" | "semanas" => 604_800.0, "mo" | "month" | "months" | "mes" | "mês" | "meses" => 2_592_000.0, "y" | "year" | "years" | "ano" | "anos" => 31_536_000.0, _ => return None };
        Some(What::Age(which.unwrap_or(0), op, n * by))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// A tree with only the files that match, and the folders that still have one. `now` in seconds since 1970; `tags` are the
    /// colours of the person by `diskplan::key`, and what is inside a coloured folder has its colour.
    pub fn apply(&self, root: &Node, now: u32, tags: &HashMap<u64, u8>) -> Node {
        let inside = segments(&root.name).iter().fold(0, |m, s| m | self.folders(s));
        self.keep(root, &On { now, tags }, inside, TOP, 0).unwrap_or_else(|| root.bare().with(vec![]))
    }
    /// Which folder clauses this name answers, one bit each.
    fn folders(&self, name: &str) -> u64 {
        self.0.iter().take(64).enumerate().filter(|(_, (_, w))| matches!(w, What::Folder(m) if mask(m, name))).map(|(i, _)| 1 << i).sum()
    }
    fn keep(&self, n: &Node, on: &On, inside: u64, id: u64, tag: u8) -> Option<Node> {
        if !n.dir() {
            return self.file(n, on.now, inside, tag).then(|| n.bare());
        }
        let list: Vec<Node> = n.here().filter_map(|(_, c)| {
            // without colours nobody needs the keys
            let id = if on.tags.is_empty() { 0 } else { key(id, &c.name) };
            self.keep(c, on, if c.dir() { inside | self.folders(&c.name.to_lowercase()) } else { inside }, id, on.tags.get(&id).copied().unwrap_or(tag))
        }).collect();
        (!list.is_empty()).then(|| n.bare().with(list))
    }
    fn file(&self, f: &Node, now: u32, inside: u64, tag: u8) -> bool {
        let cmp = |op, a: f64, b: f64, near: f64| match op { '>' => a > b, '<' => a < b, _ => (a - b).abs() <= near };
        self.0.iter().enumerate().all(|(i, (not, w))| {
            not ^ match w {
                What::Name(m) => mask(m, &f.name.to_lowercase()),
                What::Folder(_) => i < 64 && inside >> i & 1 == 1,
                What::Size(op, n) => cmp(*op, f.size() as f64, *n, 0.0),
                What::Age(k, op, s) => cmp(*op, f64::from(now) - f64::from(if f.times[*k] > 0 { f.times[*k] } else { f.times[0] }), *s, 86400.0),
                What::Tag(t) => t.contains(&tag),
                What::Class(c) => f.class() == *c,
                What::Attr(need, without) => f.attr & need == *need && f.attr & without == 0,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diskscan::tests::{file, folder};
    use dh_core::i18n::Lang;

    #[test]
    fn categories() {
        for (p, dir, want) in [
            ("C:\\Windows\\System32\\a.dll", false, "system"), ("C:\\Windows\\Temp\\x", true, "junk"), ("C:\\Windows\\SoftwareDistribution\\Download", true, "junk"), ("C:\\pagefile.sys", false, "system"), ("C:\\Windows", true, "system"),
            ("D:\\SteamLibrary\\steamapps\\common\\a.pak", false, "games"), ("C:\\Program Files\\A\\a.exe", false, "programs"), ("C:\\Users\\me\\AppData\\Local\\A\\Cache\\f", false, "junk"), ("C:\\Users\\me\\AppData\\Local\\A\\f", false, "programs"),
            ("C:\\p\\node_modules\\.cache\\x", false, "dev"), ("C:\\Users\\me\\Downloads\\a.zip", false, "archives"), ("C:\\Users\\me\\Downloads\\a.exe", false, "archives"), ("C:\\Users\\me\\Videos", true, "personal"), ("E:\\a.mkv", false, "personal"),
            ("C:\\ProgramData\\Microsoft\\Windows\\WER\\x", true, "junk"), ("C:\\ProgramData\\Microsoft", true, "system"), ("E:\\cache", false, "other"), ("\\\\nas\\share\\Temp\\a", false, "junk"), ("C:\\", true, "other"),
            ("D:\\a\\target\\debug\\deps\\x.exe", false, "dev"), ("D:\\a\\target\\x86_64-pc-windows-msvc\\release", true, "dev"), ("D:\\a\\target\\x.dat", false, "other"), ("D:\\vm\\os.qcow2", false, "archives"),
        ] {
            assert_eq!(CATEGORIES[category(&segments(p), dir)], want, "{p}");
        }
        assert_eq!(["A.MKV", "x.ts", "x.m2ts", ".gitignore", "é"].map(|n| CLASSES[class_of(n)].0), ["video", "code", "video", "other", "other"]);
    }

    #[test]
    fn clauses() {
        let t = I18n::new(Lang::En);
        let now = 2_000_000_000;
        let f = |name: &str, size, age: u32, attr| {
            let mut n = file(name, size);
            (n.attr, n.times) = (attr, [now - age, now - age * 2, 0]);
            n
        };
        let sub = folder("Old Temp", vec![f("a.iso", 2 << 30, 90 * 86400, 0x20), f("b.txt", 10, 3600, 0x22)]);
        let root = folder("D:\\Stuff", vec![sub, f("Movie.MKV", 5 << 30, 86400 * 400, 1)]);
        let tags = HashMap::from([(key(TOP, "Old Temp"), 1)]);
        let got = |q: &str| {
            let mut v = vec![];
            Filter::parse(q, &t).unwrap().apply(&root, now, &tags).each("".as_ref(), &mut |_, n| v.push(n.name.to_string()));
            v.sort();
            v.join(" ")
        };
        for (q, want) in [
            ("", "Movie.MKV a.iso b.txt"), ("*.ISO", "a.iso"), ("?.*", "a.iso b.txt"), ("|*.iso", "Movie.MKV b.txt"), (">1gb", "Movie.MKV a.iso"), (">1gb;<3gb", "a.iso"), (">2,5gb", "Movie.MKV"), (">1.5gb;<2,5gb", "a.iso"), ("=10", "b.txt"), ("m<1day", "b.txt"), ("c<3h", "b.txt"), ("a > 1year", "Movie.MKV"), (">1week;<3gb", "a.iso"),
            ("\\temp", "a.iso b.txt"), ("\\old temp", "a.iso b.txt"), ("\\temp*", ""), ("\\stuff", "Movie.MKV a.iso b.txt"), ("|\\temp", "Movie.MKV"), (":red", "a.iso b.txt"), (":tag:b+y", ""), (":class:video", "Movie.MKV"), (":class:other", ""), (":attr:h", "b.txt"), (":attr:-h+a", "a.iso"), (":attr:r", "Movie.MKV"), ("mask", ""), ("a.iso", "a.iso"), ("iso", "a.iso"), ("movie", "Movie.MKV"), ("m<1dia", "b.txt"), ("m > 2 meses", "Movie.MKV a.iso"), ("é", ""),
        ] {
            assert_eq!(got(q), want, "{q}");
        }
        for q in [">x", ":class:nope", ":attr:z", ":purple", "\\", "m<5", "<<5mb", ">5parsecs", ">1,2,3gb"] {
            assert!(Filter::parse(q, &t).is_err(), "{q}");
        }
        let v = Filter::parse(">1gb;<3gb", &t).unwrap().apply(&root, now, &tags);
        assert_eq!((v.size(), v.files(), v.list().len(), v.done()), (2 << 30, 1, 1, true));
        assert!(mask("*a*b", "xxaxxbxb") && !mask("*a*b", "xxaxxbxc") && mask("**", ""));
    }
}
