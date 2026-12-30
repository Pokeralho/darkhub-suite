//! Temporary files: how much there is, and deleting it. Links are never followed and what is in use stays.
//! Both go on behind any page, one at a time; the last count is kept on the disk and is what a page shows first.
use dh_core::{proc, settings, work};
use eframe::egui::{Context, ViewportId};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub files: u64,
    pub bytes: u64,
    /// In use, too new, or Windows did not allow it.
    pub kept: u64,
    /// It ended before the end: the real numbers are at least these.
    pub partial: bool,
}

/// A count or a cleaning, and how far it is: a page reads the sum on every frame while the threads add to it.
pub struct Run {
    pub cleaning: bool,
    /// What was made or changed after this stays: an installer may be using it, and what it unpacks keeps old dates of change.
    newest: SystemTime,
    end: Option<Instant>,
    stop: AtomicBool,
    files: AtomicU64,
    bytes: AtomicU64,
    kept: AtomicU64,
}
impl Run {
    fn new(cleaning: bool, newest: SystemTime, seconds: Option<u64>) -> Self {
        Self { cleaning, newest, end: seconds.map(|s| Instant::now() + Duration::from_secs(s)), stop: AtomicBool::new(false), files: AtomicU64::new(0), bytes: AtomicU64::new(0), kept: AtomicU64::new(0) }
    }
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
    pub fn sum(&self) -> Found {
        Found { files: self.files.load(Relaxed), bytes: self.bytes.load(Relaxed), kept: self.kept.load(Relaxed), partial: self.stop.load(Relaxed) }
    }
    /// Somebody stopped it, or its time is over.
    fn over(&self) -> bool {
        if self.end.is_some_and(|t| Instant::now() > t) {
            self.stop();
        }
        self.stop.load(Relaxed)
    }
    fn keep(&self) {
        self.kept.fetch_add(1, Relaxed);
    }
}

/// The last count, as it is on the disk.
#[derive(Serialize, Deserialize, Default, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct Last {
    /// Milliseconds since 1970.
    pub at: i64,
    pub found: Found,
    /// Bytes in the Recycle Bin. `None`: Windows did not say.
    pub bin: Option<u64>,
}

#[derive(Default, Clone)]
pub struct State {
    /// The disk was read: without it `last` means nothing yet.
    pub read: bool,
    pub last: Option<Last>,
    pub run: Option<Arc<Run>>,
}
static STATE: Mutex<State> = Mutex::new(State { read: false, last: None, run: None });
const SAVED: &str = "cache/junk";

fn lock(s: &Mutex<State>) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now() -> State {
    lock(&STATE).clone()
}

/// The count of the last time. Reads the disk: not from `show`.
pub fn load() {
    let last = settings::load(SAVED);
    let mut s = lock(&STATE);
    if !s.read {
        (s.read, s.last) = (true, last);
    }
}

/// One at a time, but a cleaning does not wait for a count: it stops it, and that count is thrown away.
fn begin(state: &Mutex<State>, run: Run) -> Option<Running<'_>> {
    let mut s = lock(state);
    if let Some(old) = &s.run {
        if old.cleaning || !run.cleaning {
            return None;
        }
        old.stop();
    }
    let run = Arc::new(run);
    s.run = Some(run.clone());
    Some(Running(run, state))
}

/// Takes it out of sight when the work ends, also when it ends badly.
struct Running<'a>(Arc<Run>, &'a Mutex<State>);
impl Running<'_> {
    fn current(&self, s: &State) -> bool {
        s.run.as_ref().is_some_and(|r| Arc::ptr_eq(r, &self.0))
    }
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut s = lock(self.1);
        if self.current(&s) {
            s.run = None;
        }
    }
}

const LINK: u32 = 0x400;
const FOLDER: u32 = 0x10;

fn protected(name: &str) -> bool {
    let n = name.to_lowercase();
    // shader caches: games stutter while they rebuild
    n.starts_with("amd") || n.starts_with("nvidia") || ["d3dscache", "directxshadercache", "nv_shader_cache", "nvcache", "dxcache", "glcache", "vkcache", "overwatch", "blizzard", "battle.net"].iter().any(|p| n.contains(p))
}

fn var(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn below(child: &Path, parent: &Path) -> bool {
    let (c, p) = (child.to_string_lossy().to_lowercase(), parent.to_string_lossy().to_lowercase());
    Path::new(&c).starts_with(Path::new(&p))
}

/// TEMP can point anywhere: a drive root, or a folder that holds the user's things, is not a temporary folder.
fn usable(dir: &Path, precious: &[PathBuf]) -> bool {
    dir.parent().is_some() && !precious.iter().any(|p| below(p, dir))
}

fn precious() -> Vec<PathBuf> {
    let mut precious: Vec<_> = ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "ProgramData", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|k| var(k)).collect();
    precious.extend(crate::realtime::personal());
    precious
}

/// Crash dumps are not in them: they are what explains a blue screen.
fn folders() -> Vec<PathBuf> {
    let precious = precious();
    let mut out: Vec<PathBuf> = vec![];
    for d in [var("TEMP"), var("TMP"), var("SystemRoot").map(|w| w.join("Temp"))].into_iter().flatten() {
        // the long form: TEMP often comes as C:\Users\DARKOS~1\...
        let Ok(d) = std::fs::canonicalize(&d).map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))) else { continue };
        if usable(&d, &precious) && !out.iter().any(|o| below(&d, o)) {
            out.push(d);
        }
    }
    out
}

/// DarkHub is administrator and anybody may write in a temporary folder: while this is held, the folder cannot be taken away and
/// a link put in its place, which would send the deleting somewhere else. `None`: it is a link already, or it is in use.
fn hold(dir: &Path) -> Option<File> {
    const SHARE_READ_WRITE: u32 = 3;
    const FOLDER_ITSELF: u32 = 0x0200_0000 | 0x0020_0000; // FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT
    let f = OpenOptions::new().read(true).share_mode(SHARE_READ_WRITE).custom_flags(FOLDER_ITSELF).open(dir).ok()?;
    (f.metadata().ok()?.file_attributes() & LINK == 0).then_some(f)
}

/// The files of one folder. Gives back the folders in it, each with whether it is old enough to go when it ends up empty.
fn files(dir: &Path, run: &Run) -> Vec<(PathBuf, bool)> {
    let mut folders = vec![];
    let Ok(list) = std::fs::read_dir(dir) else {
        run.keep();
        return folders;
    };
    for e in list.flatten() {
        if run.over() {
            break;
        }
        if protected(&e.file_name().to_string_lossy()) {
            continue;
        }
        // size and dates come with the listing itself: opening every file to ask for them took most of the time
        let Ok(m) = e.metadata() else { continue };
        let [changed, made] = [m.modified(), m.created()].map(|t| t.is_ok_and(|t| t < run.newest));
        let (folder, link) = (m.file_attributes() & FOLDER != 0, m.file_attributes() & LINK != 0);
        if folder && !link && made {
            folders.push((e.path(), changed));
            continue;
        }
        // of a link, the link itself goes, never what it points to. A folder made today stays whole: somebody just unpacked it
        let goes = made && changed && (!run.cleaning || if folder { std::fs::remove_dir(e.path()) } else { std::fs::remove_file(e.path()) }.is_ok());
        if !goes {
            run.keep();
        } else if !folder {
            run.files.fetch_add(1, Relaxed);
            run.bytes.fetch_add(m.len(), Relaxed);
        }
    }
    folders
}

/// A folder on its way. What is below holds on to it, so it ends last; and it goes too, when the run cleans and nothing stayed in it.
struct Folder<'a> {
    path: PathBuf,
    old: bool,
    run: &'a Run,
    held: Option<File>,
    _above: Option<Arc<Folder<'a>>>,
}
impl Drop for Folder<'_> {
    fn drop(&mut self) {
        self.held = None;
        if self.run.cleaning && self.old && !self.run.over() {
            let _ = std::fs::remove_dir(&self.path); // only goes when empty
        }
    }
}

/// Everything below `dirs`, on a few threads that give way. One level after the other: often a single folder has nearly everything,
/// and a thread for each of the first ones would leave all the work to one.
fn walk(dirs: &[PathBuf], threads: usize, run: &Run) {
    let mut level: Vec<(PathBuf, bool, Option<Arc<Folder>>)> = dirs.iter().map(|d| (d.clone(), false, None)).collect();
    for _ in 0..64 {
        let next = Mutex::new(vec![]);
        work::each(level, threads, |(path, old, above)| {
            let held = if run.cleaning { hold(&path) } else { None };
            if run.cleaning && held.is_none() {
                run.keep();
                return true;
            }
            let here = Arc::new(Folder { path, old, run, held, _above: above });
            let below = files(&here.path, run).into_iter().map(|(p, old)| (p, old, Some(here.clone())));
            next.lock().unwrap_or_else(|e| e.into_inner()).extend(below);
            !run.over()
        });
        level = next.into_inner().unwrap_or_else(|e| e.into_inner());
        if level.is_empty() || run.over() {
            break;
        }
    }
}

fn day_ago() -> SystemTime {
    SystemTime::now() - Duration::from_secs(24 * 3600)
}

/// Counts and keeps the number, unless something is running. It takes about a second; `threads`: fewer when nobody waits for it.
pub fn count(threads: usize) {
    if let Some(run) = begin(&STATE, Run::new(false, day_ago(), Some(20))) {
        finish(run, threads);
    }
}
fn finish(run: Running, threads: usize) {
    walk(&folders(), threads, &run.0);
    let last = Last { at: crate::now(), found: run.0.sum(), bin: bin() };
    {
        let mut s = lock(&STATE);
        if !run.current(&s) {
            return; // a cleaning came in between
        }
        (s.read, s.last) = (true, Some(last));
    }
    let _ = settings::save(SAVED, &last); // without it the next start counts again
}

/// The same behind the page, which sees it running from now on.
pub fn count_behind(ctx: &Context, threads: usize) {
    let Some(run) = begin(&STATE, Run::new(false, day_ago(), Some(20))) else { return };
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        work::quiet();
        finish(run, threads);
        ctx.request_repaint_of(ViewportId::ROOT);
    });
}

/// Deletes what `count` counts; with `updates` also what Windows Update left, which `updates()` found free a moment ago.
/// `None`: another cleaning is running.
pub fn clean(updates: bool) -> Option<Found> {
    let _busy = proc::Busy::new("a limpeza de arquivos temporários", "the cleaning of temporary files");
    let run = begin(&STATE, Run::new(true, day_ago(), None))?;
    let mut dirs = folders();
    if updates && !installing() {
        dirs.extend(update_folder());
    }
    walk(&dirs, 4, &run.0);
    Some(run.0.sum())
}

// ---- Windows Update

fn update_folder() -> Option<PathBuf> {
    Some(var("SystemRoot")?.join(r"SoftwareDistribution\Download"))
}

fn local_machine(key: &str) -> std::io::Result<winreg::RegKey> {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(key)
}

/// Windows is installing something, or waits for a restart: what it downloaded is in use, even when nothing holds it open.
fn installing() -> bool {
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    s.processes().values().any(|p| p.name().eq_ignore_ascii_case("TiWorker.exe"))
        || [r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending"].iter().any(|k| local_machine(k).is_ok())
}

/// Is an update downloaded and waiting to be installed? Asks Windows without going online. Without an answer it counts as waiting.
fn update_waiting() -> bool {
    if installing() {
        return true;
    }
    // Windows Update switched off installs nothing
    if local_machine(r"SYSTEM\CurrentControlSet\Services\wuauserv").and_then(|k| k.get_value::<u32, _>("Start")).is_ok_and(|s| s == 4) {
        return false;
    }
    const ASK: &str = "$s=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher();$s.Online=$false;'DH|'+@($s.Search('IsInstalled=0').Updates|Where-Object{$_.IsDownloaded}).Count";
    proc::ps(ASK, Duration::from_secs(60)).map_or(true, |o| !o.lines().any(|l| l.trim() == "DH|0"))
}

/// How much Windows Update left behind. `None`: nothing, or an update still needs it. The answer can take seconds.
pub fn updates() -> Option<Found> {
    let run = Run::new(false, day_ago(), Some(5));
    walk(&[update_folder()?], 2, &run);
    let f = run.sum();
    (f.files > 0 && !update_waiting()).then_some(f)
}

// ---- Recycle Bin

fn bin() -> Option<u64> {
    use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: the call fills the structure it gets; no path means every drive
    unsafe { SHQueryRecycleBinW(windows::core::PCWSTR::null(), &mut i) }.ok()?;
    Some(if i.i64NumItems == 0 { 0 } else { i.i64Size.max(0) as u64 })
}

/// How much it freed; `None` when something is still there.
pub fn empty_bin() -> Option<u64> {
    use windows::Win32::UI::Shell::{SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW};
    let before = bin().unwrap_or(0);
    // SAFETY: no window and no path: every drive. It answers with an error when there is nothing in it, so the size decides
    let _ = unsafe { SHEmptyRecycleBinW(None, windows::core::PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    (bin()? == 0).then_some(before)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree(PathBuf);
    impl Tree {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("dh-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn file(&self, name: &str, bytes: usize) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![0; bytes]).unwrap();
            p
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// Everything that is there now is old for it.
    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(60)
    }
    fn junction(link: &Path, to: &Path) {
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(to).output().unwrap().status.success());
    }

    #[test]
    fn dumps_are_never_cleaned() {
        assert!(!folders().iter().any(|d| d.ends_with("Minidump") || d.ends_with("CrashDumps") || d.ends_with("Download")));
        println!("update waiting: {}, bin: {:?}", update_waiting(), bin());
    }

    #[test]
    fn refuses_folders_with_the_users_things() {
        let p = [PathBuf::from(r"C:\Users\a"), PathBuf::from(r"C:\Windows")];
        assert!(usable(Path::new(r"C:\Users\a\AppData\Local\Temp"), &p));
        // the folders of this person, wherever they were moved to
        let mine = precious();
        assert!(crate::realtime::personal().iter().all(|f| !usable(f, &mine)));
        assert!(!usable(Path::new(r"C:\"), &p) && !usable(Path::new(r"c:\users"), &p) && !usable(Path::new(r"C:\USERS\A"), &p));
    }

    #[test]
    fn deletes_files_keeps_open_ones_and_never_follows_links() {
        let t = Tree::new("temp");
        let precious = t.file("out/precious", 1);
        let a = t.file("in/sub/a", 5);
        let cache = t.file("in/NVIDIA Corporation/cache", 1);
        let busy = t.file("in/busy", 2);
        let inside = t.0.join("in");
        junction(&inside.join("link"), &t.0.join("out"));
        let held = OpenOptions::new().read(true).share_mode(1).open(&busy).unwrap();
        // unpacked today from an old package: old date of change, new file
        File::options().write(true).open(&a).unwrap().set_modified(SystemTime::now() - Duration::from_secs(30 * 86400)).unwrap();
        let go = |cleaning, newest| {
            let r = Run::new(cleaning, newest, None);
            walk(std::slice::from_ref(&inside), 3, &r);
            let f = r.sum();
            (f.files, f.bytes, f.kept)
        };
        assert_eq!(go(true, day_ago()), (0, 0, 3), "just made: left alone, the folder whole");
        assert_eq!(go(false, later()), (2, 7, 0));
        assert_eq!(go(true, later()), (1, 5, 1));
        assert!(precious.exists() && cache.exists() && busy.exists() && !inside.join("link").exists() && !inside.join("sub").exists());
        drop(held);
    }

    /// Between looking at a folder and deleting in it, nobody can put a link in its place.
    #[test]
    fn a_folder_being_cleaned_cannot_be_swapped() {
        let t = Tree::new("swap");
        t.file("in/a", 1);
        t.file("out/precious", 1);
        let (inside, other) = (t.0.join("in"), t.0.join("other"));
        let held = hold(&inside).unwrap();
        assert!(std::fs::rename(&inside, &other).is_err());
        // the program that owns the folder goes on working in it
        std::fs::write(inside.join("b.tmp"), "x").unwrap();
        std::fs::rename(inside.join("b.tmp"), inside.join("b")).unwrap();
        drop(held);
        std::fs::rename(&inside, &other).unwrap();
        junction(&inside, &t.0.join("out"));
        assert!(hold(&inside).is_none());
        let r = Run::new(true, later(), None);
        walk(&[inside], 1, &r);
        assert!(t.0.join("out/precious").exists() && r.sum().files == 0);
    }

    #[test]
    fn the_sum_only_grows_up_to_the_end_and_can_be_stopped() {
        let t = Tree::new("sum");
        for i in 0..60 {
            for j in 0..20 {
                t.file(&format!("{i}/{}/{j}", i % 3), i + j);
            }
        }
        let bytes = (0..60).flat_map(|i| (0..20).map(move |j| (i + j) as u64)).sum::<u64>();
        let run = Run::new(false, later(), None);
        let mut seen = vec![];
        std::thread::scope(|s| {
            let w = s.spawn(|| walk(std::slice::from_ref(&t.0), 4, &run));
            while !w.is_finished() {
                seen.push(run.sum().bytes);
                std::thread::sleep(Duration::from_micros(200));
            }
        });
        assert_eq!(run.sum(), Found { files: 1200, bytes, kept: 0, partial: false });
        assert!(seen.is_sorted() && seen.iter().all(|b| *b <= bytes));
        for r in [Run::new(false, later(), None), Run::new(false, later(), Some(0))] {
            if r.end.is_none() {
                r.stop();
            }
            std::thread::sleep(Duration::from_millis(2));
            walk(std::slice::from_ref(&t.0), 4, &r);
            assert!(r.sum().partial && r.sum().files == 0);
        }
    }

    #[test]
    fn a_cleaning_takes_the_place_of_a_count() {
        let (state, new) = (Mutex::default(), |cleaning| Run::new(cleaning, day_ago(), None));
        let count = begin(&state, new(false)).unwrap();
        assert!(begin(&state, new(false)).is_none(), "one count is enough");
        let clean = begin(&state, new(true)).unwrap();
        assert!(count.0.over() && !clean.0.over());
        drop(count); // ends later: it must not hide the cleaning
        assert!(lock(&state).run.as_ref().is_some_and(|r| r.cleaning) && begin(&state, new(true)).is_none());
        drop(clean);
        assert!(lock(&state).run.is_none());
    }

    #[test]
    fn the_saved_number_comes_back() {
        let l = Last { at: 5, found: Found { files: 3, bytes: 7, kept: 1, partial: true }, bin: Some(9) };
        assert_eq!(serde_json::from_str::<Option<Last>>(&serde_json::to_string(&l).unwrap()).unwrap(), Some(l));
        assert_eq!(serde_json::from_str::<Option<Last>>(r#"{"at":5,"other":1}"#).unwrap(), Some(Last { at: 5, ..Default::default() }));
    }

    /// Only reads. 89 thousand files here: 0.8 s with four threads. Opening each file to ask for its size took 47 s.
    #[test]
    #[ignore = "measures this PC"]
    fn how_long_a_count_takes() {
        for threads in [1, 2, 4, 1, 2, 4] {
            let (t, r) = (Instant::now(), Run::new(false, day_ago(), None));
            walk(&[std::env::temp_dir()], threads, &r);
            println!("{threads} threads: {:?} {:?}", t.elapsed(), r.sum());
        }
    }
}
