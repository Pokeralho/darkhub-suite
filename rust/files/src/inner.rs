//! An archive seen as a folder: `C:\x\a.7z\docs\b.txt` is a place as any other, where things are looked at, opened and taken out.
//! Nothing in it is changed. Only threads read it: the first time, 7-Zip has to go through all of it.
use crate::disk::{Entry, Kind};
use crate::loose;
use crate::pack::{self, Fail};
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

/// What is in one: each with the name that 7-Zip knows it by.
type All = Arc<Vec<(Entry, String)>>;
#[derive(Default)]
struct Known {
    /// The last ones read, as they were then.
    read: Vec<(PathBuf, (u64, u64), Result<All, Fail>)>,
    /// The passwords that the person wrote, until the window closes.
    words: HashMap<PathBuf, String>,
}
fn known() -> MutexGuard<'static, Known> {
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The archive that this place is in, and where in it. None: it is on the disk. Only names that look like one ask the disk.
pub fn at(p: &Path) -> Option<(PathBuf, PathBuf)> {
    let a = p.ancestors().filter(|a| a.file_name().is_some_and(|n| Kind::of(&n.to_string_lossy()) == Kind::Archive)).find(|a| a.is_file())?;
    pack::seven().then(|| (a.into(), p.strip_prefix(a).unwrap_or(Path::new("")).into()))
}
/// An archive itself, which opens as a folder.
pub fn is(p: &Path) -> bool {
    at(p).is_some_and(|x| x.1.as_os_str().is_empty())
}
pub fn word(file: &Path) -> Option<String> {
    known().words.get(file).cloned()
}
pub fn keep(file: &Path, word: &str) {
    let mut k = known();
    k.read.retain(|r| r.0 != file);
    k.words.insert(file.into(), word.into());
}
/// It was wrong. False: there was none.
pub fn forget(file: &Path) -> bool {
    let mut k = known();
    k.read.retain(|r| r.0 != file);
    k.words.remove(file).is_some()
}

fn all(file: &Path) -> Result<All, Fail> {
    // one at a time: the window and who watches the folder ask for the same
    static TURN: Mutex<()> = Mutex::new(());
    let _one = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let m = std::fs::metadata(file).map_err(|e| Fail::Say(e.to_string()))?;
    let now = (m.last_write_time(), m.file_size());
    if let Some(r) = known().read.iter().find(|r| r.0 == file && r.1 == now) {
        return r.2.clone();
    }
    let r = pack::listed(file, word(file).as_deref()).map(|s| Arc::new(parse(file, &s)));
    if !matches!(r, Err(Fail::Say(_))) {
        let mut k = known();
        k.read.retain(|r| r.0 != file);
        k.read.push((file.into(), now, r.clone()));
        if k.read.len() > 4 {
            _ = k.read.remove(0);
        }
    }
    r
}
/// `Path = …` and what follows, one after the other. Some only have files: the folders are in their names.
fn parse(file: &Path, s: &str) -> Vec<(Entry, String)> {
    let (mut l, mut there) = (Vec::<(Entry, String)>::new(), HashSet::new());
    for one in s.replace('\r', "").split("\n\n") {
        let of = |k: &str| one.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(" = "));
        let Some(raw) = of("Path") else { continue };
        // whoever made it wrote the name: it stays inside the archive
        let Some(name) = loose::safe(raw) else { continue };
        let a = of("Attributes").unwrap_or_default().split([' ', '_']).next().unwrap_or_default();
        let dir = of("Folder") == Some("+") || a.contains('D');
        let time = of("Modified").and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f").ok()).and_then(|t| t.and_local_timezone(chrono::Local).earliest());
        let time = time.map_or(0, |t| (t.timestamp().saturating_add(11_644_473_600).max(0) as u64).saturating_mul(10_000_000));
        let path = file.join(&name);
        if there.insert(path.clone()) {
            l.push((Entry::packed(path, dir, of("Size").and_then(|n| n.parse().ok()).unwrap_or(0), time, a.contains(['H', 'S'])), raw.into()));
        }
    }
    for n in 0..l.len() {
        let (mut up, mut raw) = (l[n].0.path.clone(), l[n].1.clone());
        while up.pop() && up != file && there.insert(up.clone()) {
            raw = raw.rsplit_once(['\\', '/']).map_or(String::new(), |x| x.0.into());
            l.push((Entry::packed(up.clone(), true, 0, 0, false), raw.clone()));
        }
    }
    l
}

/// Everything in this place, in no order.
pub fn read(file: &Path, rest: &Path) -> std::io::Result<Vec<Entry>> {
    let (l, here) = (all(file).map_err(std::io::Error::other)?, if rest.as_os_str().is_empty() { file.into() } else { file.join(rest) });
    if here != file && !l.iter().any(|e| e.0.dir && e.0.path == here) {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    Ok(l.iter().filter(|e| e.0.path.parent() == Some(&here)).map(|e| e.0.clone()).collect())
}
/// Everything below this place.
pub fn below(file: &Path, rest: &Path) -> Vec<Entry> {
    let here = file.join(rest);
    all(file).map_or(vec![], |l| l.iter().filter(|e| e.0.path != here && e.0.path.starts_with(&here)).map(|e| e.0.clone()).collect())
}
/// How 7-Zip calls these.
pub fn names(file: &Path, l: &[PathBuf]) -> Result<Vec<String>, Fail> {
    let want: HashSet<&PathBuf> = l.iter().collect();
    Ok(all(file)?.iter().filter(|e| want.contains(&e.0.path)).map(|e| e.1.clone()).collect())
}

/// Where what is opened or copied goes: programs still read it after this window closes, so it only leaves a day later.
const MARK: &str = "DarkHubFiles-inner-";
pub fn aside() -> std::io::Result<PathBuf> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    loop {
        let d = std::env::temp_dir().join(format!("{MARK}{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        match std::fs::create_dir(&d) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            r => return r.map(|()| d),
        }
    }
}
pub fn sweep() {
    for e in crate::disk::inside(&std::env::temp_dir()) {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t.as_secs() > 86_400));
        if old && e.file_name().to_string_lossy().starts_with(MARK) && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_list_is_read_as_folders() {
        let f = Path::new(r"C:\a.zip");
        let l = parse(f, "Path = x\\y\\b.txt\r\nFolder = -\r\nSize = 12\r\nModified = 2027-01-01 12:50:23.7\r\nAttributes = A\r\n\r\nPath = d\nSize = 0\nAttributes = D\n\nPath = ..\\..\\C:\\w.exe\nSize = 1\nAttributes = HA\n\nPath = d\nAttributes = D\n");
        let all: Vec<_> = l.iter().map(|e| (e.0.path.strip_prefix(f).unwrap().display().to_string(), e.0.dir, e.0.size, e.1.as_str())).collect();
        assert_eq!(all, [(r"x\y\b.txt".into(), false, 12, r"x\y\b.txt"), ("d".into(), true, 0, "d"), (r"C_\w.exe".into(), false, 1, r"..\..\C:\w.exe"), (r"x\y".into(), true, 0, r"x\y"), ("x".into(), true, 0, "x"), ("C_".into(), true, 0, r"..\..\C:")]);
        assert!(l[2].0.hidden && l[0].0.time > 0 && l[0].0.kind == Kind::Text);
    }
}
