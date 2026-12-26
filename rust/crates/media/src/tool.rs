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
/// Windows refused, in the words of any of the programs.
pub fn denied(e: &str) -> bool {
    ["(os error 5)", "ermission denied", "Acesso negado", "Access is denied"].iter().any(|d| e.contains(d))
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
    let p = (1u64..).map(|i| dir.join(if i == 1 { format!("{base}{dot}{ext}") } else { format!("{base} ({i}){dot}{ext}") })).find(|p| !p.exists() && !taken.iter().any(|t| t.as_os_str().eq_ignore_ascii_case(p.as_os_str()))).expect("endless names");
    taken.push(p.clone());
    p
}

/// Moves a finished file into place; copies when it is on another drive. Fails instead of replacing.
pub fn place(from: &Path, to: &Path) -> Result<(), String> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_COPY_ALLOWED, MoveFileExW};
    use windows::core::HSTRING;
    unsafe { MoveFileExW(&HSTRING::from(from), &HSTRING::from(to), MOVEFILE_COPY_ALLOWED) }.map_err(|e| e.message())
}

/// Where each folder made in a place of the user is written down, for the next start when the app dies before removing it.
fn notes() -> PathBuf {
    if cfg!(test) { std::env::temp_dir().join("dh-temp-notes-test") } else { dh_core::settings::data_dir().join("temp-folders") }
}
/// Removes what a crash or a closed app left behind: only folders written down here, and none in use by another copy.
pub fn sweep() {
    use std::os::windows::fs::OpenOptionsExt;
    for note in std::fs::read_dir(notes()).into_iter().flatten().flatten().map(|e| e.path()) {
        // the owner keeps its note open
        let Ok(mut f) = std::fs::File::options().read(true).share_mode(0).open(&note) else { continue };
        let mut s = String::new();
        let read = f.read_to_string(&mut s);
        drop(f);
        let d = PathBuf::from(s);
        let ours = read.is_ok() && name(&d) == name(&note) && d.is_absolute() && name(&d).strip_prefix(".darkhub-").is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        if ours && d.symlink_metadata().is_ok_and(|m| m.is_dir()) && std::fs::remove_dir_all(&d).is_err() {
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
        use std::os::windows::fs::OpenOptionsExt;
        let mut r = [0; 8];
        getrandom::fill(&mut r).map_err(|e| std::io::Error::other(e.to_string()))?;
        let d = dir.join(format!(".darkhub-{:016x}", u64::from_le_bytes(r)));
        // without the note the work still goes on
        let note = note.then(|| {
            let n = notes().join(name(&d));
            std::fs::create_dir_all(notes()).ok()?;
            let mut f = std::fs::File::options().write(true).create_new(true).share_mode(0).open(&n).ok()?;
            f.write_all(std::path::absolute(&d).ok()?.to_str()?.as_bytes()).ok()?;
            Some((f, n))
        });
        let t = Self(d, note.flatten());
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

#[cfg(test)]
mod tests {
    use super::*;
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
        let e = as_person(|| std::fs::write(system.join("darkhub-test"), "x")).unwrap().unwrap_err();
        assert!(e.kind() == std::io::ErrorKind::PermissionDenied && denied(&e.to_string()) && !denied("No such file"));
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
        std::fs::write(t.0.join("b"), "y").unwrap();
        assert!(place(&t.0.join("b"), &t.0.join("a.png")).is_err());
        assert_eq!(std::fs::read(t.0.join("a.png")).unwrap(), b"x");
    }
}
