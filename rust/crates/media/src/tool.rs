//! Bundled programs, bounded runs with binary output, and output names that never replace a file.
use dh_core::{proc, sys};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Something shipped with the app: next to it, in the repository, or in the installed Electron edition (Program Files: only administrators write there).
pub fn shipped(packed: &str, repo: &str) -> Option<PathBuf> {
    let old = || Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"DarkHub\resources").join(packed)).filter(|p| p.is_file());
    sys::bundled(packed).or_else(|| sys::bundled(repo)).or_else(old)
}
pub fn ffmpeg() -> Option<PathBuf> {
    crate::ytdlp::ffmpeg()
}
/// Opens the archives.
pub fn seven() -> Option<PathBuf> {
    sys::bundled("7zip/7z.exe").or_else(|| sys::bundled("vendor/7zip/7z.exe"))
}
/// DirectXTex: DDS with BC1 to BC7 and mipmaps.
pub fn texconv() -> Option<PathBuf> {
    shipped("imagetools/texconv.exe", "vendor/imagetools/texconv.exe")
}
/// LibRaw: camera RAW.
pub fn dcraw() -> Option<PathBuf> {
    shipped("imagetools/dcraw_emu.exe", "vendor/imagetools/dcraw_emu.exe")
}
pub fn exiftool() -> Option<PathBuf> {
    let p = "node_modules/exiftool-vendored.exe/bin/exiftool.exe";
    shipped(&format!("app.asar.unpacked/{p}"), p)
}
pub fn soffice() -> Option<PathBuf> {
    let installed = || Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"LibreOffice\program\soffice.com")).filter(|p| p.is_file());
    shipped("libreoffice/program/soffice.com", "vendor/libreoffice/program/soffice.com").or_else(installed)
}

pub struct Out {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}
impl Out {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
    /// The last lines of what the program complained about.
    pub fn why(&self) -> String {
        let all = if self.stderr.trim().is_empty() { String::from_utf8_lossy(&self.stdout).into_owned() } else { self.stderr.clone() };
        last_lines(&all, 2)
    }
}
pub fn last_lines(s: &str, n: usize) -> String {
    let l: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    l[l.len().saturating_sub(n)..].join(" | ").chars().take(500).collect()
}

/// stdout and stderr while the program runs, each kept up to a limit.
pub type Live = Arc<[Mutex<Vec<u8>>; 2]>;

/// Runs to the end or stops everything it started. `Err` is "cancelled", "timeout" or why it did not start.
pub fn run_live(mut cmd: Command, input: Vec<u8>, limit: Duration, cancel: &AtomicBool, cap: usize, live: &Live) -> Result<Option<i32>, String> {
    let mut child = proc::start(&mut cmd).map_err(|e| e.to_string())?;
    let group = proc::Group::new(&child);
    let mut i = child.stdin.take().expect("piped");
    std::thread::spawn(move || i.write_all(&input)); // a program that exits early closes the pipe: not an error here
    let (o, e): (Box<dyn Read + Send>, Box<dyn Read + Send>) = (Box::new(child.stdout.take().expect("piped")), Box::new(child.stderr.take().expect("piped")));
    let readers = [(o, 0), (e, 1)].map(|(mut r, n)| {
        let live = live.clone();
        std::thread::spawn(move || {
            let mut b = [0; 1 << 16];
            while let Ok(k @ 1..) = r.read(&mut b) {
                let mut v = live[n].lock().unwrap_or_else(|e| e.into_inner());
                let room = cap.saturating_sub(v.len()).min(k);
                v.extend_from_slice(&b[..room]);
            }
        })
    });
    let t = Instant::now();
    let r = loop {
        match child.try_wait() {
            Ok(Some(c)) => break Ok(Some(c)),
            Err(e) => break Err(e.to_string()),
            Ok(None) if cancel.load(Relaxed) => break Err("cancelled".into()),
            Ok(None) if t.elapsed() > limit => break Err("timeout".into()),
            Ok(None) => std::thread::sleep(Duration::from_millis(if t.elapsed().as_secs() < 1 { 5 } else { 50 })),
        }
    };
    // ends what is left of the tree, so the pipes close
    drop(group);
    child.kill();
    let _ = child.wait();
    for x in readers {
        let _ = x.join();
    }
    r
}

pub fn run(cmd: Command, input: Vec<u8>, limit: Duration, cancel: &AtomicBool) -> Result<Out, String> {
    let live = Live::default();
    let code = run_live(cmd, input, limit, cancel, 1 << 30, &live)?;
    let take = |i: usize| std::mem::take(&mut *live[i].lock().unwrap_or_else(|e| e.into_inner()));
    Ok(Out { code, stdout: take(0), stderr: String::from_utf8_lossy(&take(1)).into_owned() })
}

/// A hidden command that leaves the PC usable (below-normal priority). It opens files that came from anywhere, so it does not have
/// the administrator rights of DarkHub.
pub fn gentle(exe: &Path) -> Command {
    let mut c = proc::for_user(exe);
    proc::gentle(&mut c);
    c
}
/// Whether `e` has an error of Windows, by its number or in the words of this Windows: 7-Zip and texconv only pass the words on.
fn told(e: &str, numbers: &[i32]) -> bool {
    static WORDS: Mutex<Vec<(i32, String)>> = Mutex::new(vec![]);
    let mut w = WORDS.lock().unwrap_or_else(|e| e.into_inner());
    numbers.iter().any(|n| {
        let tail = format!(" (os error {n})");
        if !w.iter().any(|x| x.0 == *n) {
            w.push((*n, std::io::Error::from_raw_os_error(*n).to_string().replace(&tail, "").trim_end_matches('.').into()));
        }
        e.contains(tail.trim_start()) || w.iter().any(|x| x.0 == *n && !x.1.is_empty() && e.contains(&x.1))
    })
}
/// Windows refused, in the words of any of the programs.
pub fn denied(e: &str) -> bool {
    told(e, &[5]) || ["ermission denied", "Access is denied"].iter().any(|d| e.contains(d))
}
/// Does `f` with the rights of the person at the desktop and not with the ones of DarkHub. `None`: nobody is there to ask.
fn as_person<T>(f: impl FnOnce() -> T) -> Option<T> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{ImpersonateLoggedOnUser, RevertToSelf, TOKEN_DUPLICATE, TOKEN_QUERY};
    use windows::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            // a thread that stays somebody else would do everything after this with the wrong rights
            unsafe { RevertToSelf() }.expect("the thread is DarkHub's again");
        }
    }
    unsafe {
        let own = |h: HANDLE| OwnedHandle::from_raw_handle(h.0);
        let (mut pid, mut token) = (0, HANDLE::default());
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let desktop = own(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        OpenProcessToken(HANDLE(desktop.as_raw_handle()), TOKEN_DUPLICATE | TOKEN_QUERY, &mut token).ok()?;
        let token = own(token);
        ImpersonateLoggedOnUser(HANDLE(token.as_raw_handle())).ok()?;
    }
    let _back = Back;
    Some(f())
}

pub fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}
pub fn stem(p: &Path) -> String {
    p.file_stem().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
}
pub fn name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |e| e.to_string_lossy().into_owned())
}

/// "name.ext", else "name (2).ext"...: never a file that exists nor one already promised to another item.
pub fn free_name(dir: &Path, base: &str, ext: &str, taken: &mut Vec<PathBuf>) -> PathBuf {
    let dot = if ext.is_empty() { "" } else { "." };
    // "É" and "é" are the same for Windows too
    let same = |a: &Path, b: &Path| {
        let (x, y) = (a.file_name().unwrap_or_default(), b.file_name().unwrap_or_default());
        (x.eq_ignore_ascii_case(y) || (x.len() == y.len() && !x.is_ascii() && x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase())) && a.parent() == b.parent()
    };
    // Windows takes 255 letters: a longer extension, or the number, takes the place of the last ones
    let fit = |tail: String| {
        let mut room = 255usize.saturating_sub(tail.encode_utf16().count());
        let end = base.char_indices().find(|(_, c)| room.checked_sub(c.len_utf16()).map(|r| room = r).is_none()).map_or(base.len(), |(i, _)| i);
        dir.join(format!("{}{tail}", if end < base.len() { base[..end].trim_end() } else { base }))
    };
    let p = (1u64..).map(|i| fit(if i == 1 { format!("{dot}{ext}") } else { format!(" ({i}){dot}{ext}") })).find(|p| !p.exists() && !taken.iter().any(|t| same(t, p))).expect("endless names");
    taken.push(p.clone());
    p
}

/// For the calls of Windows, which stop at 260 letters without this.
pub fn long(p: &Path) -> windows::core::HSTRING {
    let s = p.as_os_str();
    if s.len() < 240 || !p.is_absolute() || s.to_string_lossy().starts_with(r"\\?\") {
        return s.into();
    }
    let whole = std::path::absolute(p).unwrap_or_else(|_| p.into()).display().to_string();
    match whole.strip_prefix(r"\\") {
        Some(net) => format!(r"\\?\UNC\{net}"),
        None => format!(r"\\?\{whole}"),
    }
    .into()
}
/// Moves a finished file into place; copies when it is on another drive. Fails instead of replacing.
pub fn place(from: &Path, to: &Path) -> Result<(), String> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_COPY_ALLOWED, MoveFileExW};
    unsafe { MoveFileExW(&long(from), &long(to), MOVEFILE_COPY_ALLOWED) }.map_err(said)
}
/// With the number, as the errors of Rust: it is by it that the pages know a full disk or a file in use, in any language of Windows.
pub fn said(e: windows::core::Error) -> String {
    let n = e.code().0 as u32;
    if n >> 16 == 0x8007 { std::io::Error::from_raw_os_error((n & 0xFFFF) as i32).to_string() } else { e.message() }
}
/// Another program has the file open. The last three are of the replacing of a file.
pub fn busy(e: &str) -> bool {
    told(e, &[32, 33, 1175, 1176, 1177])
}
/// The disk is full.
pub fn full(e: &str) -> bool {
    told(e, &[112]) || e.contains("o space left")
}

/// Where each folder or file made in a place of the user is written down, for the next start when the app dies before removing it.
fn notes() -> PathBuf {
    if cfg!(test) { std::env::temp_dir().join("dh-temp-notes-test") } else { dh_core::settings::data_dir().join("temp-folders") }
}
/// The note of `at`, kept open while it is in use. `more`: a second line.
fn note(at: &Path, more: Option<&Path>) -> Option<(std::fs::File, PathBuf)> {
    use std::os::windows::fs::OpenOptionsExt;
    let n = notes().join(name(at));
    let mut s = std::path::absolute(at).ok()?.to_str()?.to_string();
    if let Some(m) = more {
        s = format!("{s}\n{}", std::path::absolute(m).ok()?.to_str()?);
    }
    std::fs::create_dir_all(notes()).ok()?;
    let mut f = std::fs::File::options().write(true).create_new(true).share_mode(0).open(&n).ok()?;
    f.write_all(s.as_bytes()).ok()?;
    Some((f, n))
}
fn hex(s: &str, long: usize) -> bool {
    s.len() == long && s.bytes().all(|b| b.is_ascii_hexdigit())
}
/// Removes what a crash or a closed app left behind: only what is written down here, and nothing in use by another copy.
pub fn sweep() {
    use std::os::windows::fs::OpenOptionsExt;
    for note in std::fs::read_dir(notes()).into_iter().flatten().flatten().map(|e| e.path()) {
        // the owner keeps its note open
        let Ok(mut f) = std::fs::File::options().read(true).share_mode(0).open(&note) else { continue };
        let mut s = String::new();
        let read = f.read_to_string(&mut s);
        drop(f);
        let (d, last) = s.split_once('\n').map_or((s.as_str(), None), |(d, l)| (d, Some(Path::new(l))));
        let d = PathBuf::from(d);
        let folder = name(&d).strip_prefix(".darkhub-").is_some_and(|h| hex(h, 16));
        let file = last.is_some() && name(&d).strip_prefix(FRESH).is_some_and(|n| hex(n.split('.').next().unwrap_or(""), 12));
        let ours = read.is_ok() && name(&d) == name(&note) && d.is_absolute() && (folder || file);
        let gone = match d.symlink_metadata() {
            Ok(m) if ours && folder && m.is_dir() => std::fs::remove_dir_all(&d).is_ok(),
            // when the file whose place it was taking is not there, this may be the only copy left
            Ok(m) if ours && file && m.is_file() => last.is_some_and(Path::is_file) && std::fs::remove_file(&d).is_ok(),
            _ => true,
        };
        if !gone {
            continue;
        }
        // a drive that is not here today may come back
        if !ours || d.parent().is_some_and(Path::is_dir) {
            let _ = std::fs::remove_file(note);
        }
    }
}

/// A private folder removed at the end.
pub struct Temp(pub PathBuf, Option<(std::fs::File, PathBuf)>);
impl Temp {
    pub fn new() -> Result<Self, String> {
        Self::make(&std::env::temp_dir(), false).map_err(|e| e.to_string())
    }
    /// Inside the folder where the result goes: putting it in place is then a rename. Where only administrators write, the programs,
    /// which are not, work in the temporary folder, and DarkHub brings the result.
    pub fn beside(dir: &Path) -> Result<Self, String> {
        match Self::make(dir, true) {
            Err(e) if sys::elevated() && e.kind() == std::io::ErrorKind::PermissionDenied => Self::new(),
            r => r.map_err(|e| e.to_string()),
        }
    }
    fn make(dir: &Path, note: bool) -> std::io::Result<Self> {
        let mut r = [0; 8];
        getrandom::fill(&mut r).map_err(|e| std::io::Error::other(e.to_string()))?;
        let d = dir.join(format!(".darkhub-{:016x}", u64::from_le_bytes(r)));
        // without the note the work still goes on
        let note = note.then(|| self::note(&d, None)).flatten();
        let t = Self(d, note);
        let create = || std::fs::create_dir(&t.0);
        if sys::elevated() { as_person(create).unwrap_or_else(create) } else { create() }?;
        Ok(t)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // a program just stopped may hold a file for a moment
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Some((f, n)) = self.1.take() {
            drop(f);
            if !self.0.exists() {
                let _ = std::fs::remove_file(n);
            }
        }
    }
}

const FRESH: &str = ".dhmeta-";
/// New content on its way to the place of the file `last`. It goes away at the end, and at the next start when DarkHub is ended before
/// that, but never when it is the only copy left.
pub struct Fresh {
    pub at: PathBuf,
    last: PathBuf,
    note: Option<(std::fs::File, PathBuf)>,
}
impl Fresh {
    /// In the folder of the result: taking its place is then a rename. Nothing is written yet.
    pub fn beside(dir: &Path, ext: &str, last: &Path) -> Result<Self, String> {
        let mut r = [0; 6];
        getrandom::fill(&mut r).map_err(|e| e.to_string())?;
        let at = dir.join(format!("{FRESH}{}{}{ext}", r.iter().map(|b| format!("{b:02x}")).collect::<String>(), if ext.is_empty() { "" } else { "." }));
        Ok(Self { note: note(&at, Some(last)), at, last: last.into() })
    }
}
impl Drop for Fresh {
    fn drop(&mut self) {
        if self.last.exists() {
            let _ = std::fs::remove_file(&self.at);
        }
        if let Some((f, n)) = self.note.take() {
            drop(f);
            if !self.at.exists() {
                let _ = std::fs::remove_file(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// DarkHub was ended while it wrote beside a file: the next start removes that, but not what may be the only copy.
    #[test]
    fn an_unfinished_file_goes_at_the_next_start() {
        let t = Temp::new().unwrap();
        let last = t.0.join("música 日本.mp3");
        let begin = || {
            let mut f = Fresh::beside(&t.0, "mp3", &last).unwrap();
            std::fs::write(&f.at, "half").unwrap();
            let r = (f.at.clone(), f.note.take().unwrap().1);
            std::mem::forget(f);
            r
        };
        let (at, note) = begin();
        sweep();
        assert!(at.exists() && note.exists(), "the file it was for is not there");
        drop(Fresh { at: at.clone(), last: last.clone(), note: None });
        assert!(at.exists());
        std::fs::write(&last, "whole").unwrap();
        let live = Fresh::beside(&t.0, "", &last).unwrap();
        std::fs::write(&live.at, "now").unwrap();
        sweep();
        assert!(!at.exists() && !note.exists() && live.at.exists() && std::fs::read(&last).unwrap() == b"whole");
        let (at, note) = (live.at.clone(), live.note.as_ref().unwrap().1.clone());
        drop(live);
        assert!(!at.exists() && !note.exists());
        // a note that somebody wrote does not choose what goes
        let bad = notes().join("música 日本.mp3");
        std::fs::write(&bad, format!("{0}\n{0}", last.display())).unwrap();
        sweep();
        assert!(last.exists() && !bad.exists());
    }
    #[test]
    fn errors_in_the_words_of_this_windows() {
        for (n, is) in [(5, denied as fn(&str) -> bool), (32, busy), (112, full)] {
            let all = std::io::Error::from_raw_os_error(n).to_string();
            let words = all.replace(&format!(" (os error {n})"), "");
            assert!(is(&all) && is(&format!("ERROR: {words} : a.txt")) && !is("ERROR: something else"), "{words}");
        }
    }
    #[test]
    fn runs_are_bounded() {
        let no = AtomicBool::new(false);
        let mut c = proc::hidden("cmd.exe");
        c.args(["/c", "more & echo err 1>&2 & exit 3"]);
        let o = run(c, b"hi\r\n".to_vec(), Duration::from_secs(20), &no).unwrap();
        assert!(o.code == Some(3) && o.stdout.starts_with(b"hi") && o.why() == "err");
        let mut c = proc::hidden("ping.exe");
        c.args(["-n", "30", "127.0.0.1"]);
        assert_eq!(run(c, vec![], Duration::from_millis(200), &no).err().unwrap(), "timeout");
    }
    /// The programs of the converters are not administrators: they write where the person may, and nowhere else.
    #[test]
    fn the_person_writes_only_where_they_may() {
        let t = Temp::new().unwrap();
        assert!(as_person(|| std::fs::create_dir(t.0.join("a"))).unwrap().is_ok());
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        if !dh_core::user::desktop_is_admin() {
            let e = as_person(|| std::fs::write(system.join("darkhub-test"), "x")).unwrap().unwrap_err();
            assert!(e.kind() == std::io::ErrorKind::PermissionDenied && denied(&e.to_string()));
        }
        assert!(!denied("No such file"));
        let mut c = gentle(&system.join("cmd.exe"));
        c.args(["/c", "more"]);
        assert!(run(c, b"oi\r\n".to_vec(), Duration::from_secs(20), &AtomicBool::new(false)).unwrap().stdout.starts_with(b"oi"));
    }
    #[test]
    fn leftovers_go_and_the_rest_stays() {
        let t = Temp::new().unwrap();
        let live = Temp::beside(&t.0).unwrap();
        let mut dead = Temp::beside(&t.0).unwrap();
        let (left, note) = (dead.0.clone(), dead.1.take().unwrap().1); // the app died: the note is no longer held
        std::mem::forget(dead);
        std::fs::write(left.join("half.mp4"), "x").unwrap();
        // a note that points at something else
        let (mine, bad) = (t.0.join("mine"), notes().join("mine"));
        std::fs::create_dir(&mine).unwrap();
        std::fs::write(&bad, mine.to_str().unwrap()).unwrap();
        sweep();
        assert!(!left.exists() && !note.exists() && !bad.exists());
        assert!(live.0.is_dir() && mine.is_dir());
        let n = live.1.as_ref().unwrap().1.clone();
        drop(live);
        assert!(!n.exists());
    }
    #[test]
    fn names_never_collide() {
        let t = Temp::new().unwrap();
        std::fs::write(t.0.join("a.png"), "x").unwrap();
        let mut taken = vec![];
        assert_eq!(free_name(&t.0, "a", "png", &mut taken), t.0.join("a (2).png"));
        assert_eq!(free_name(&t.0, "A", "png", &mut taken), t.0.join("A (3).png"));
        // a name as long as Windows lets it be, and one of letters that take two places
        for (base, ext, first, second) in [("n".repeat(251), "flac", 250, 246), ("😀".repeat(125), "flac", 125, 123)] {
            for n in [first, second] {
                let p = free_name(&t.0, &base, ext, &mut taken);
                assert_eq!(p.file_stem().unwrap().to_string_lossy().split(" (").next().unwrap().chars().count(), n, "{p:?}");
                std::fs::write(&p, "x").unwrap();
            }
        }
        std::fs::write(t.0.join("b"), "y").unwrap();
        assert!(place(&t.0.join("b"), &t.0.join("a.png")).is_err());
        assert_eq!(std::fs::read(t.0.join("a.png")).unwrap(), b"x");
    }
}
