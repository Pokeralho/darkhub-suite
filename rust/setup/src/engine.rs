//! What really installs is the setup made by `installer.nsi`: it swaps the versions, goes back when something fails and
//! registers DarkHub in Windows. `package.ps1` puts it at the end of this program, and it runs without a window of its own.
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};
use std::time::Duration;
use windows::core::{HSTRING, w};

const MAGIC: &[u8; 8] = b"DHSETUP1";
const FOOTER: u64 = 8 + 8 + 8 + 32;

/// The last bytes of this program: MAGIC, size of the setup before them, size of DarkHub once unpacked, SHA-256 of the setup.
// shortcut: a digital signature goes after them, and then they are no longer the last ones; when the installer is signed,
// read them from before the signature
pub struct Payload {
    file: File,
    size: u64,
    pub unpacked: u64,
    sha256: [u8; 32],
}
pub fn payload(exe: &Path) -> io::Result<Payload> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let mut file = File::open(exe)?;
    let all = file.metadata()?.len();
    file.seek(SeekFrom::Start(all.checked_sub(FOOTER).ok_or_else(bad)?))?;
    let mut f = [0u8; FOOTER as usize];
    file.read_exact(&mut f)?;
    let n = |at: usize| u64::from_le_bytes(f[at..at + 8].try_into().unwrap());
    let size = n(8);
    let start = (all - FOOTER).checked_sub(size).filter(|_| &f[..8] == MAGIC).ok_or_else(bad)?;
    file.seek(SeekFrom::Start(start))?;
    Ok(Payload { file, size, unpacked: n(16), sha256: f[24..].try_into().unwrap() })
}
impl Payload {
    /// Checked while it is copied. `Ok(false)`: it is not what was published.
    fn save(mut self, to: &Path, mut seen: impl FnMut(f32)) -> io::Result<bool> {
        let (mut out, mut sha, mut left, mut buf) = (File::create(to)?, Sha256::new(), self.size, vec![0u8; 1 << 20]);
        while left > 0 {
            let part = left.min(buf.len() as u64) as usize;
            self.file.read_exact(&mut buf[..part])?;
            sha.update(&buf[..part]);
            out.write_all(&buf[..part])?;
            left -= part as u64;
            seen(1.0 - left as f32 / self.size as f32);
        }
        out.sync_all()?;
        Ok(sha.finalize()[..] == self.sha256)
    }
}

pub fn folder() -> PathBuf {
    std::env::var_os("ProgramFiles").map_or(PathBuf::from(r"C:\Program Files"), PathBuf::from).join("DarkHub")
}

/// The version in this PC. The Electron edition is found by the entry that electron-builder made for it.
pub fn installed() -> Option<String> {
    use winreg::{RegKey, enums::*};
    ["DarkHubNative", "3eea02c0-2d23-57c5-afc2-9067f1c4c03c"].iter().find_map(|k| {
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{k}"), KEY_READ | KEY_WOW64_64KEY).ok()?.get_value("DisplayVersion").ok()
    })
}

/// Whether DarkHub starts with Windows in the account of who is at the PC. None: this runs as another account.
pub fn starts() -> Option<bool> {
    let now = dh_core::autostart::is_on(&folder().join("DarkHub.exe"))?;
    // the task of the Electron edition
    Some(now || dh_core::autostart::task("DarkHub Suite Autostart").is_some_and(|t| dh_core::autostart::enabled(&t)))
}

/// DarkHub is in the middle of something that closing would cut (core/src/proc.rs). The first alpha said it as Local.
pub fn working() -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED};
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    [w!("Global\\DarkHubNative.Busy"), w!("Local\\DarkHubNative.Busy")].into_iter().any(|n| match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, n) } {
        Ok(h) => unsafe { CloseHandle(h) }.is_ok(),
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(), // of another person who is signed in
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Phase {
    Checking,
    Copying,
    /// Everything is on the disk: the old version leaves and the new one takes its place.
    Swapping,
}
#[derive(Default)]
pub struct Progress {
    phase: AtomicU8,
    /// Of the phase, in thousandths.
    part: AtomicU32,
}
impl Progress {
    pub fn set(&self, p: Phase, part: f32) {
        self.part.store((part.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
        self.phase.store(p as u8, Relaxed);
    }
    pub fn phase(&self) -> Phase {
        [Phase::Checking, Phase::Copying, Phase::Swapping][self.phase.load(Relaxed).min(2) as usize]
    }
    /// Of everything, 0..1. The copy is nearly all of the time.
    pub fn all(&self) -> f32 {
        let part = self.part.load(Relaxed) as f32 / 1000.0;
        match self.phase() {
            Phase::Checking => 0.06 * part,
            Phase::Copying => 0.06 + 0.88 * part,
            Phase::Swapping => 0.94,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The download was cut or changed.
    Damaged,
    /// Bytes that are missing on the disk of Windows.
    Space(u64),
    /// DarkHub started some work meanwhile. Nothing was changed.
    Working,
    /// The files are in use. The version that was there stays.
    Files,
    Other(String),
}

pub fn free(dir: &Path) -> Option<u64> {
    let mut n = 0;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&HSTRING::from(dir), Some(&mut n), None, None) }.ok().map(|()| n)
}

fn size_of_folder(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.metadata() {
        Ok(m) if m.is_dir() => size_of_folder(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    }).sum()
}

/// Puts the setup in a folder where only administrators write, and gives where it is.
fn unpack(p: &Progress) -> Result<(PathBuf, u64), Failure> {
    let other = |e: &dyn std::fmt::Display| Failure::Other(e.to_string());
    let from = std::env::current_exe().and_then(|e| payload(&e)).map_err(|_| Failure::Damaged)?;
    let unpacked = from.unpacked;
    // the new version is written whole before the old one leaves
    let need = from.size + unpacked + (100 << 20);
    if let Some(short) = std::env::var_os("ProgramFiles").and_then(|d| free(Path::new(&d))).and_then(|f| need.checked_sub(f)).filter(|s| *s > 0) {
        return Err(Failure::Space(short));
    }
    let engine = dh_core::sys::admin_dir("Setup").map_err(|e| other(&e))?.join("engine.exe");
    if !from.save(&engine, |part| p.set(Phase::Checking, part)).map_err(|e| other(&e))? {
        let _ = std::fs::remove_file(&engine);
        return Err(Failure::Damaged);
    }
    Ok((engine, unpacked))
}
fn clean(engine: &Path) {
    let _ = std::fs::remove_file(engine);
    let _ = engine.parent().map(std::fs::remove_dir);
}

pub fn install(p: &Progress) -> Result<(), Failure> {
    p.set(Phase::Checking, 0.0);
    if working() {
        return Err(Failure::Working);
    }
    let (engine, unpacked) = unpack(p)?;
    let r = run(&engine, unpacked, p);
    clean(&engine);
    r
}
fn run(engine: &Path, unpacked: u64, p: &Progress) -> Result<(), Failure> {
    let new = folder().with_extension("new");
    let mut child = Command::new(engine).arg("/S").spawn().map_err(|e| Failure::Other(e.to_string()))?;
    p.set(Phase::Copying, 0.0);
    let mut most = 0.0f32;
    let code = loop {
        if let Some(s) = child.try_wait().map_err(|e| Failure::Other(e.to_string()))? {
            break s.code();
        }
        if p.phase() == Phase::Copying {
            let there = size_of_folder(&new) as f32 / unpacked.max(1) as f32;
            if most >= 0.999 || most > 0.9 && there == 0.0 {
                p.set(Phase::Swapping, 0.0);
            } else {
                most = most.max(there);
                p.set(Phase::Copying, most);
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    };
    match code {
        Some(0) => Ok(()),
        _ if working() => Err(Failure::Working),
        Some(2) => Err(Failure::Files),
        c => Err(Failure::Other(c.map_or("--".into(), |c| c.to_string()))),
    }
}

/// With no window: the arguments go on to the setup (`/S`, `--updated`, `--force-run`), and its answer comes back.
pub fn pass_on(args: &[String]) -> i32 {
    let p = Progress::default();
    let Ok((engine, _)) = unpack(&p) else { return 2 };
    let code = Command::new(&engine).args(args).status().ok().and_then(|s| s.code()).unwrap_or(2);
    clean(&engine);
    code
}

/// Opens DarkHub where this window is. True when its window is on the screen.
pub fn open(at: Option<[i32; 4]>) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, FindWindowExW};
    const DETACHED_PROCESS: u32 = 8;
    let mut c = Command::new(folder().join("DarkHub.exe"));
    if let Some(at) = at {
        c.args([dh_core::window::AT, &at.map(|n| n.to_string()).join(",")]);
    }
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if c.env_remove(dh_core::window::SOFTWARE).creation_flags(DETACHED_PROCESS).spawn().is_err() {
        return false;
    }
    // it may open twice: the first time it finds out that Windows has no OpenGL
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(100));
        let mut last = None;
        while let Ok(h) = unsafe { FindWindowExW(None, last, w!("Window Class"), w!("DarkHub")) } {
            if dh_core::window::seen(h) {
                return true;
            }
            last = Some(h);
        }
    }
    false
}

/// One installer at a time. False: there is another one, which comes to the front.
pub fn alone() -> bool {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
    // never closed: it lasts as long as the program
    let made = unsafe { windows::Win32::System::Threading::CreateMutexW(None, false, w!("Global\\DarkHubSetup")) };
    let first = match made {
        Ok(_) => (unsafe { GetLastError() }) != ERROR_ALREADY_EXISTS,
        Err(e) => e.code() != ERROR_ACCESS_DENIED.to_hresult(),
    };
    if !first && let Ok(h) = unsafe { FindWindowW(w!("Window Class"), w!("DarkHub Setup")) } {
        let _ = unsafe { SetForegroundWindow(h) };
    }
    first
}

/// Where Windows has no OpenGL the window is drawn by ANGLE. It is loaded from a folder of administrators, and from then on
/// who asks for it by name gets this one.
pub fn software() -> bool {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let Ok(dir) = dh_core::sys::admin_dir("Setup-window") else { return false };
    let gl: [(&str, &[u8]); 2] = [("libGLESv2.dll", include_bytes!("../../angle/libGLESv2.dll")), ("libEGL.dll", include_bytes!("../../angle/libEGL.dll"))];
    gl.iter().all(|(name, bytes)| {
        let f = dir.join(name);
        // the one of another time may still be in use; only administrators could have written it
        let there = std::fs::write(&f, bytes).is_ok() || std::fs::read(&f).is_ok_and(|b| b == *bytes);
        there && unsafe { LoadLibraryExW(&HSTRING::from(f.as_path()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok()
    })
}
/// Leaves nothing behind. The libraries of a window that is still open stay until the next time.
pub fn tidy() {
    if let Some(d) = std::env::var_os("ProgramData") {
        let d = Path::new(&d).join("DarkHub-Setup-window");
        if d.is_dir() && std::env::var_os(dh_core::window::SOFTWARE).is_none() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn made(engine: &[u8], sha256: [u8; 32], cut: usize) -> PathBuf {
        let mut b = b"MZ the window".to_vec();
        b.extend_from_slice(engine);
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&(engine.len() as u64).to_le_bytes());
        b.extend_from_slice(&780u64.to_le_bytes());
        b.extend_from_slice(&sha256);
        b.truncate(b.len() - cut);
        let f = std::env::temp_dir().join(format!("dh-setup-{}-{cut}-{}.bin", std::process::id(), sha256[0]));
        std::fs::write(&f, b).unwrap();
        f
    }
    #[test]
    fn only_the_whole_setup_comes_out() {
        let engine = vec![7u8; (1 << 20) + 9];
        let sha: [u8; 32] = Sha256::digest(&engine).into();
        let (good, cut, other) = (made(&engine, sha, 0), made(&engine, sha, 5), made(&engine, [sha[0].wrapping_add(1); 32], 0));
        let out = good.with_extension("out");
        let p = payload(&good).unwrap();
        assert_eq!(p.unpacked, 780);
        let mut last = 0.0;
        assert!(p.save(&out, |x| last = x).unwrap());
        assert!(last == 1.0 && std::fs::read(&out).unwrap() == engine);
        assert!(payload(&cut).is_err(), "a download that was cut");
        assert!(!payload(&other).unwrap().save(&out, |_| ()).unwrap(), "changed on the way");
        for f in [good, cut, other, out] {
            std::fs::remove_file(f).unwrap();
        }
    }
    #[test]
    fn the_ring_never_goes_back() {
        let p = Progress::default();
        let mut last = -1.0;
        for (phase, part) in [(Phase::Checking, 0.0), (Phase::Checking, 1.0), (Phase::Copying, 0.0), (Phase::Copying, 0.5), (Phase::Copying, 1.0), (Phase::Swapping, 0.0)] {
            p.set(phase, part);
            assert!(p.all() >= last && p.all() < 1.0, "{phase:?}");
            last = p.all();
        }
    }
}
