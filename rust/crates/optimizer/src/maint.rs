//! What runs once: temporary files, RAM, DNS cache, audio priority, OneDrive, restore point.
use crate::win;
use dh_core::proc;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::*;

/// A process handle that closes itself.
pub struct Process(pub HANDLE);
impl Process {
    pub fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self, String> {
        unsafe { OpenProcess(rights, false, pid) }.map(Self).map_err(|e| e.message())
    }
    pub fn path(&self) -> Option<String> {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n) }.ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]))
    }
    /// Lower-case file name, asked again right before acting: a number can already belong to another program.
    pub fn name(&self) -> Option<String> {
        self.path()?.rsplit('\\').next().map(str::to_lowercase)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

const CRITICAL: &str = "system|registry|memory compression|secure system|smss|csrss|wininit|winlogon|services|lsass|lsaiso|dwm|fontdrvhost|svchost|audiodg|msmpeng|securityhealthservice|sihost|ctfmon|taskhostw|system idle process|idle";
/// Processes of Windows that are never touched.
pub fn critical(name: &str) -> bool {
    let n = name.to_lowercase();
    CRITICAL.split('|').any(|c| c == n.trim_end_matches(".exe"))
}

pub fn free_ram() -> u64 {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { m.ullAvailPhys } else { 0 }
}

pub struct Trim {
    pub done: usize,
    pub refused: usize,
    pub before: u64,
    pub after: u64,
}

/// The programs that must keep their memory (the padlocks of Real time, games, anti-cheat): `dh_system` knows them.
pub static SPARED: std::sync::OnceLock<fn(&str) -> bool> = std::sync::OnceLock::new();
/// The programs with a window of the size of the screen: a game waits behind DarkHub, or minimized. Also from `dh_system`.
pub static COVERING: std::sync::OnceLock<fn() -> HashSet<u32>> = std::sync::OnceLock::new();
/// These, the program in use and the ones that fill a screen.
fn in_use(keep: &[u32]) -> HashSet<u32> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut front = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front)) };
    let mut all = COVERING.get().map(|f| f()).unwrap_or_default();
    all.extend(keep.iter().copied().chain([front]));
    all
}
/// Asks Windows to take back idle pages of ordinary programs using at least `min` bytes. They come back when used.
pub fn trim_ram(min: u64, keep: &[u32]) -> Trim {
    let spared = |n: &str| SPARED.get().is_some_and(|f| f(n));
    let keep = in_use(keep);
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().with_memory());
    let mut t = Trim { done: 0, refused: 0, before: free_ram(), after: 0 };
    for (pid, p) in s.processes() {
        let pid = pid.as_u32();
        if pid <= 4 || pid == std::process::id() || keep.contains(&pid) || p.memory() < min || critical(&p.name().to_string_lossy()) || spared(&p.name().to_string_lossy()) {
            continue;
        }
        let ok = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA).is_ok_and(|h| unsafe { EmptyWorkingSet(h.0) }.is_ok());
        if ok { t.done += 1 } else { t.refused += 1 }
    }
    std::thread::sleep(Duration::from_millis(800)); // the counter follows a moment later
    t.after = free_ram();
    t
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Cleaned {
    pub files: usize,
    pub bytes: u64,
    /// In use, protected by Windows or too new.
    pub kept: usize,
}

/// Caches that games and drivers rebuild slowly.
fn protected(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("amd") && !n.starts_with("amd64") || n.starts_with("nvidia") || ["d3dscache", "directxshadercache", "nv_shader_cache", "nvcache", "dxcache", "glcache", "vkcache", "overwatch", "blizzard", "battle.net"].iter().any(|p| n.contains(p))
}

/// Empties a folder. Links are left alone (they can point anywhere), and so is what was made or changed after `newest`:
/// an installer may be using it, and what it unpacks keeps old dates of change.
pub fn clean_dir(dir: &Path, newest: SystemTime, out: &mut Cleaned) {
    sweep(dir, newest, protected, out);
}
fn sweep(dir: &Path, newest: SystemTime, spare: fn(&str) -> bool, out: &mut Cleaned) {
    use std::os::windows::fs::MetadataExt;
    let old = |m: &std::fs::Metadata| [m.modified(), m.created()].into_iter().all(|t| t.is_ok_and(|t| t < newest));
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let Ok(m) = p.symlink_metadata() else { continue };
        const REPARSE: u32 = 0x400;
        if m.file_attributes() & REPARSE != 0 || spare(&e.file_name().to_string_lossy()) {
            out.kept += 1;
        } else if m.is_dir() {
            sweep(&p, newest, spare, out);
            // fails while something is left in it; a folder just made by a running program stays
            if old(&m) {
                let _ = std::fs::remove_dir(&p);
            }
        } else if old(&m) && std::fs::remove_file(&p).is_ok() {
            out.files += 1;
            out.bytes += m.len();
        } else {
            out.kept += 1;
        }
    }
}

/// A TEMP that points to a drive, or to a folder that holds the profile or Windows, must never be emptied.
fn safe_temp(p: &Path, holds: &[PathBuf]) -> bool {
    let n = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let me = n(p);
    p.is_absolute() && p.components().count() > 2 && !me.contains("..") && !holds.iter().map(|h| n(h)).any(|h| h == me || h.starts_with(&format!("{me}\\")))
}

/// Only the temporary folders. Crash dumps explain blue screens, and what Windows Update downloaded may be waiting for a restart.
pub fn clean_temp() -> Cleaned {
    let var = |v: &str| std::env::var_os(v).map(PathBuf::from);
    let holds: Vec<PathBuf> = ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "ProgramData", "SystemRoot", "ProgramFiles"].iter().filter_map(|v| var(v)).collect();
    let mut dirs: Vec<PathBuf> = ["TEMP", "TMP"].iter().filter_map(|v| var(v)).filter(|p| safe_temp(p, &holds)).collect();
    if let Some(w) = var("SystemRoot") {
        dirs.push(w.join("Temp"));
    }
    dirs.sort_by_key(|d| d.to_string_lossy().to_lowercase());
    dirs.dedup_by_key(|d| d.to_string_lossy().to_lowercase());
    let newest = SystemTime::now() - Duration::from_secs(24 * 3600);
    let mut out = Cleaned::default();
    for d in dirs {
        clean_dir(&d, newest, &mut out);
    }
    out
}

/// Where Windows and the drivers keep compiled shaders, below `Local` and `LocalLow` of the user.
const SHADERS: [&str; 11] = [
    r"Local\D3DSCache", r"Local\NVIDIA\DXCache", r"Local\NVIDIA\GLCache", r"LocalLow\NVIDIA\DXCache", r"LocalLow\NVIDIA\PerDriverVersion\DXCache", r"LocalLow\NVIDIA\PerDriverVersion\GLCache",
    r"Local\AMD\DxCache", r"Local\AMD\DxcCache", r"Local\AMD\VkCache", r"Local\AMD\GLCache", r"LocalLow\Intel\ShaderCache",
];

/// Empties the shader caches; games and drivers fill them again. What a running program holds stays.
pub fn clean_shaders() -> Result<Cleaned, String> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("LOCALAPPDATA")?;
    shaders_in(local.parent().ok_or("LOCALAPPDATA")?)
}
fn shaders_in(app_data: &Path) -> Result<Cleaned, String> {
    use std::os::windows::fs::MetadataExt;
    let newest = SystemTime::now() + Duration::from_secs(24 * 3600); // all of it
    let mut out = Cleaned::default();
    for s in SHADERS {
        let mut d = app_data.to_path_buf();
        // a folder moved to another drive by a link is somebody's choice: left alone
        let real = s.split('\\').all(|part| {
            d.push(part);
            d.symlink_metadata().is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
        });
        if real {
            sweep(&d, newest, |_| false, &mut out);
        }
    }
    if out.files == 0 && out.kept > 0 { Err("the shader cache is in use".into()) } else { Ok(out) }
}

pub fn flush_dns() -> Result<(), String> {
    win::tool("ipconfig.exe", &["/flushdns"]).map(drop)
}

/// High priority and every core for the Windows audio engine. True when something had to change.
pub fn audio() -> Result<bool, String> {
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    let pid = s.processes().iter().find(|p| p.1.name().eq_ignore_ascii_case("audiodg.exe")).map(|p| p.0.as_u32()).ok_or("audiodg.exe is not running")?;
    let h = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION)?;
    unsafe {
        let (mut mask, mut all) = (0, 0);
        GetProcessAffinityMask(h.0, &mut mask, &mut all).map_err(|e| e.message())?;
        let low = !matches!(PROCESS_CREATION_FLAGS(GetPriorityClass(h.0)), HIGH_PRIORITY_CLASS | REALTIME_PRIORITY_CLASS);
        if low {
            SetPriorityClass(h.0, HIGH_PRIORITY_CLASS).map_err(|e| e.message())?;
        }
        if mask != all {
            SetProcessAffinityMask(h.0, all).map_err(|e| e.message())?;
        }
        Ok(low || mask != all)
    }
}

pub fn onedrive_installed() -> bool {
    [("LOCALAPPDATA", r"Microsoft\OneDrive\OneDrive.exe"), ("ProgramFiles", r"Microsoft OneDrive\OneDrive.exe"), ("ProgramFiles(x86)", r"Microsoft OneDrive\OneDrive.exe")]
        .iter().any(|(v, p)| std::env::var_os(v).is_some_and(|d| Path::new(&d).join(p).is_file()))
}

/// Microsoft's own uninstaller; the files in the OneDrive folder stay. False when it was not installed.
pub fn remove_onedrive() -> Result<bool, String> {
    if !onedrive_installed() {
        return Ok(false);
    }
    // the one for the whole PC, that Office brings, has an uninstaller of its own
    let all = [r"HKLM\SOFTWARE", r"HKLM\SOFTWARE\WOW6432Node"].into_iter().find_map(|k| win::text(&format!(r"{k}\Microsoft\Windows\CurrentVersion\Uninstall\OneDriveSetup.exe"), "UninstallString")).and_then(|s| onedrive_of_all(&s));
    let own = ["SysWOW64", "System32"].map(|d| win::system32("").join("..").join(d).join("OneDriveSetup.exe")).into_iter().find(|p| p.is_file());
    let mut setups: Vec<(PathBuf, &[&str])> = vec![];
    setups.extend(all.filter(|p| p.is_file()).map(|p| (p, &["/uninstall", "/allusers"][..])));
    setups.extend(own.map(|p| (p, &["/uninstall"][..])));
    if setups.is_empty() {
        return Err("OneDriveSetup.exe not found".into());
    }
    let _ = win::tool("taskkill.exe", &["/F", "/IM", "OneDrive.exe"]); // fails when it is not open
    let mut r = Ok(String::new());
    for (setup, args) in setups {
        let mut c = proc::hidden(setup);
        c.args(args);
        r = proc::output(c, Duration::from_secs(180));
        if !onedrive_installed() {
            return Ok(true);
        }
    }
    for _ in 0..20 {
        if !onedrive_installed() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(r.err().unwrap_or_else(|| "OneDrive is still installed".into()))
}

/// The uninstaller in the entry that Windows keeps for the whole PC. Only from the folder of OneDrive where only
/// administrators write: it runs with the rights of DarkHub.
fn onedrive_of_all(command: &str) -> Option<PathBuf> {
    let s = command.trim().trim_start_matches('"');
    let end = s.to_ascii_lowercase().find("onedrivesetup.exe")? + "OneDriveSetup.exe".len();
    let p = win::expand(&s[..end]).to_lowercase();
    let mine = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|v| std::env::var(v).ok()).any(|d| p.starts_with(&format!(r"{}\microsoft onedrive\", d.to_lowercase())));
    (mine && !p.contains("..") && !p.contains('/')).then(|| p.into())
}

/// Creates a restore point and returns its number. The limit of one per day is lifted only meanwhile.
pub fn restore_point() -> Result<u32, String> {
    const PLACE: (&str, &str) = (r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore", "SystemRestorePointCreationFrequency");
    let had = win::dword(PLACE.0, PLACE.1);
    let out = proc::ps(r"$ErrorActionPreference='Stop'
$k='HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'
$had=(Get-ItemProperty -Path $k -ErrorAction SilentlyContinue).SystemRestorePointCreationFrequency
Enable-ComputerRestore -Drive ($env:SystemDrive+'\') -ErrorAction SilentlyContinue
function Last { $p=Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Sort-Object SequenceNumber | Select-Object -Last 1; if($p){[int]$p.SequenceNumber}else{0} }
$before=Last
try { Set-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value 0 -Type DWord -Force
  Checkpoint-Computer -Description 'DarkHub Optimizer Checkpoint' -RestorePointType MODIFY_SETTINGS }
finally { if($null -eq $had){Remove-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue}
  else{Set-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value $had -Type DWord -Force} }
$after=Last
if($after -le $before){throw 'Windows did not create the restore point (System Protection is off or blocked by a policy)'}
'DH|'+$after", Duration::from_secs(240));
    // stopped at its time, PowerShell does not reach its end: the limit goes back from here
    if out.is_err() && win::dword(PLACE.0, PLACE.1) != had {
        let _ = match had {
            Some(v) => win::set_dword(PLACE.0, PLACE.1, v),
            None => win::path(PLACE.0).and_then(|k| sysops_core::reg::delete_value(&k, PLACE.1)),
        };
    }
    out?.lines().find_map(|l| l.strip_prefix("DH|")?.trim().parse().ok()).ok_or_else(|| "no answer from Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game behind DarkHub, or minimized, keeps its memory when nobody named it.
    #[test]
    fn what_fills_the_screen_is_in_use() {
        assert!(COVERING.set(|| [70_001].into()).is_ok());
        assert!(in_use(&[]).contains(&70_001));
        assert!([70_001, 70_002].iter().all(|p| in_use(&[70_002]).contains(p)));
    }

    #[test]
    fn cleans_only_what_it_may() {
        let d = std::env::temp_dir().join(format!("dh-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let outside = d.join("outside");
        let t = d.join("temp");
        for p in [&outside, &t.join("a/b"), &t.join("NVCache")] {
            std::fs::create_dir_all(p).unwrap();
        }
        for (p, n) in [(outside.join("keep"), 10), (t.join("a/b/x"), 100), (t.join("y"), 5), (t.join("NVCache/z"), 7), (t.join("busy"), 3)] {
            std::fs::write(p, vec![0; n]).unwrap();
        }
        // a junction needs no rights
        assert!(proc::hidden("cmd").args(["/c", "mklink", "/J"]).arg(t.join("link")).arg(&outside).output().unwrap().status.success());
        use std::os::windows::fs::OpenOptionsExt;
        let busy = std::fs::OpenOptions::new().read(true).share_mode(0).open(t.join("busy")).unwrap();
        let mut c = Cleaned::default();
        clean_dir(&t, SystemTime::UNIX_EPOCH, &mut c);
        assert_eq!((c.files, c.kept), (0, 5), "all of it is new");
        let mut c = Cleaned::default();
        clean_dir(&t, SystemTime::now() + Duration::from_secs(5), &mut c);
        drop(busy);
        assert_eq!(c, Cleaned { files: 2, bytes: 105, kept: 3 });
        assert!(outside.join("keep").is_file() && t.join("NVCache/z").is_file() && !t.join("a").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_shader_caches_are_emptied() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("dh-shaders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (a, b, other) = (d.join(r"Local\D3DSCache\1f"), d.join(r"LocalLow\NVIDIA\PerDriverVersion\DXCache"), d.join(r"Local\NVIDIA\Other"));
        for p in [&a, &b, &other] {
            std::fs::create_dir_all(p).unwrap();
            std::fs::write(p.join("x"), [0; 9]).unwrap();
        }
        // a cache that a link sends elsewhere
        std::fs::create_dir_all(d.join(r"Local\AMD")).unwrap();
        assert!(proc::hidden("cmd").args(["/c", "mklink", "/J"]).arg(d.join(r"Local\AMD\DxCache")).arg(&other).output().unwrap().status.success());
        let busy = std::fs::OpenOptions::new().read(true).share_mode(0).open(b.join("x")).unwrap();
        assert_eq!(shaders_in(&d), Ok(Cleaned { files: 1, bytes: 9, kept: 1 }));
        assert!(shaders_in(&d).is_err(), "all that is left is in use");
        drop(busy);
        assert_eq!(shaders_in(&d).map(|c| c.files), Ok(1));
        assert_eq!(shaders_in(&d), Ok(Cleaned::default()));
        assert!(other.join("x").is_file());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_onedrive_of_the_whole_pc() {
        let good = onedrive_of_all(r#""C:\Program Files\Microsoft OneDrive\25.1.2\OneDriveSetup.exe"  /uninstall  /allusers "#).unwrap();
        assert!(good.ends_with(r"microsoft onedrive\25.1.2\onedrivesetup.exe"), "{good:?}");
        assert!(onedrive_of_all(r"%ProgramFiles%\Microsoft OneDrive\1\OneDriveSetup.exe /uninstall").is_some());
        for bad in [r"C:\Users\Ana\AppData\Local\Microsoft\OneDrive\1\OneDriveSetup.exe /uninstall", r"C:\Program Files\Microsoft OneDrive\..\..\Temp\OneDriveSetup.exe", r"C:\Program Files\Microsoft OneDrive\x.exe", ""] {
            assert_eq!(onedrive_of_all(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_strange_temp_is_refused() {
        let holds = [PathBuf::from(r"C:\Users\Ana"), PathBuf::from(r"C:\Windows")];
        for bad in [r"C:\", r"C:", r"C:\Users", r"C:\Users\Ana\", r"C:\windows", "temp", r"C:\Users\Ana\x\..\.."] {
            assert!(!safe_temp(Path::new(bad), &holds), "{bad}");
        }
        assert!(safe_temp(Path::new(r"C:\Users\Ana\AppData\Local\Temp"), &holds) && safe_temp(Path::new(r"D:\Temp\x"), &holds));
        assert!(critical("svchost.exe") && critical("Memory Compression") && !critical("chrome.exe"));
        assert!(protected("NVIDIA Corporation") && protected("AMD") && !protected("pkg_amd64_x.log") && !protected("amd64_setup.log"));
    }
}
