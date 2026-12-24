//! Temporary files: how much there is, and deleting it. Links are never followed and what is in use stays.
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Found {
    pub files: u64,
    pub bytes: u64,
    /// In use, too new, or Windows did not allow it.
    pub kept: u64,
    /// Time ran out: the real numbers are at least these.
    pub partial: bool,
}

const LINK: u32 = 0x400;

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

/// Windows is installing something: the files it downloaded are in use, even when nothing holds them open.
fn updating() -> bool {
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    s.processes().values().any(|p| p.name().eq_ignore_ascii_case("TiWorker.exe"))
}

/// Is an update waiting to be installed, or for a restart? Its files are still needed. Asks Windows without going online.
/// Without an answer it counts as waiting.
fn update_waiting() -> bool {
    let k = |p| winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(p);
    if updating() || k(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired").is_ok() || k(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending").is_ok() {
        return true;
    }
    // Windows Update switched off installs nothing
    if k(r"SYSTEM\CurrentControlSet\Services\wuauserv").and_then(|k| k.get_value::<u32, _>("Start")).is_ok_and(|s| s == 4) {
        return false;
    }
    const ASK: &str = "$s=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher();$s.Online=$false;'DH|'+@($s.Search('IsInstalled=0').Updates|Where-Object{$_.IsDownloaded}).Count";
    dh_core::proc::ps(ASK, Duration::from_secs(60)).map_or(true, |o| !o.lines().any(|l| l.trim() == "DH|0"))
}

/// The folder of Windows Update, only while nothing there is waiting.
fn update_dir(newest: SystemTime) -> Option<PathBuf> {
    let d = var("SystemRoot")?.join(r"SoftwareDistribution\Download");
    let mut f = Found::default();
    walk(&d, false, newest, 0, Some(Instant::now() + Duration::from_secs(2)), &mut f);
    // asking takes seconds: only when there is something to delete
    (f.files > 0 && !update_waiting()).then_some(d)
}

pub fn dirs() -> Vec<PathBuf> {
    let precious: Vec<_> = ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "ProgramData", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|k| var(k)).collect();
    let mut l: Vec<PathBuf> = ["TEMP", "TMP"].iter().filter_map(|k| var(k)).collect();
    if let Some(w) = var("SystemRoot") {
        // without administrator Windows keeps them: counting them would promise space that never comes
        if dh_core::sys::elevated() {
            // crash dumps stay: they are what explains a blue screen
            l.push(w.join("Temp"));
            l.extend(update_dir(day_ago()));
        }
    }
    let mut out: Vec<PathBuf> = vec![];
    for d in l {
        // the long form: TEMP often comes as C:\Users\DARKOS~1\...
        let Ok(d) = std::fs::canonicalize(&d).map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))) else { continue };
        if usable(&d, &precious) && !out.iter().any(|o| below(&d, o)) {
            out.push(d);
        }
    }
    out
}

/// What was made or changed after `newest` stays: an installer may be using it, and what it unpacks keeps old dates of change.
fn walk(dir: &Path, apply: bool, newest: SystemTime, depth: u32, end: Option<Instant>, f: &mut Found) {
    let Ok(list) = std::fs::read_dir(dir) else {
        f.kept += 1;
        return;
    };
    for e in list.flatten() {
        if end.is_some_and(|t| Instant::now() > t) {
            f.partial = true;
            return;
        }
        let p = e.path();
        if protected(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(m) = p.symlink_metadata() else { continue };
        let old = [m.modified(), m.created()].into_iter().all(|t| t.is_ok_and(|t| t < newest));
        let folder = m.is_dir() || m.file_attributes() & 0x10 != 0;
        if folder && m.file_attributes() & LINK == 0 {
            if depth < 64 {
                walk(&p, apply, newest, depth + 1, end, f);
                if apply && old {
                    let _ = std::fs::remove_dir(&p); // only goes when empty
                }
            }
            continue;
        }
        if !old {
            f.kept += 1;
            continue;
        }
        if apply {
            // removes the link itself, never what it points to
            let r = if folder { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) };
            if r.is_err() {
                f.kept += 1;
                continue;
            }
        }
        if !folder {
            f.files += 1;
            f.bytes += m.len();
        }
    }
}

fn day_ago() -> SystemTime {
    SystemTime::now() - Duration::from_secs(24 * 3600)
}

pub fn estimate() -> Found {
    let mut f = Found::default();
    let dirs = dirs();
    let end = Instant::now() + Duration::from_secs(8);
    dirs.iter().for_each(|d| walk(d, false, day_ago(), 0, Some(end), &mut f));
    f
}

pub fn clean() -> Found {
    let mut f = Found::default();
    dirs().iter().for_each(|d| walk(d, true, day_ago(), 0, None, &mut f));
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dumps_are_never_cleaned() {
        assert!(!dirs().iter().any(|d| d.ends_with("Minidump") || d.ends_with("CrashDumps")));
        println!("update waiting: {}", update_waiting());
    }
    #[test]
    fn refuses_folders_with_the_users_things() {
        let p = [PathBuf::from(r"C:\Users\a"), PathBuf::from(r"C:\Windows")];
        assert!(usable(Path::new(r"C:\Users\a\AppData\Local\Temp"), &p));
        assert!(!usable(Path::new(r"C:\"), &p) && !usable(Path::new(r"c:\users"), &p) && !usable(Path::new(r"C:\USERS\A"), &p));
    }
    #[test]
    fn deletes_files_keeps_open_ones_and_never_follows_links() {
        let base = std::env::temp_dir().join(format!("dh-temp-{}", std::process::id()));
        let (inside, outside) = (base.join("in"), base.join("out"));
        std::fs::create_dir_all(inside.join("sub")).unwrap();
        std::fs::create_dir_all(inside.join("NVIDIA Corporation")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("precious"), "x").unwrap();
        std::fs::write(inside.join("sub/a"), "12345").unwrap();
        std::fs::write(inside.join("NVIDIA Corporation/cache"), "x").unwrap();
        std::fs::write(inside.join("busy"), "xy").unwrap();
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(inside.join("link")).arg(&outside).output().unwrap();
        assert!(ok.status.success());
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(inside.join("busy")).unwrap();
        // unpacked today from an old package: old date of change, new file
        std::fs::File::options().write(true).open(inside.join("sub/a")).unwrap().set_modified(SystemTime::now() - Duration::from_secs(30 * 86400)).unwrap();
        let mut f = Found::default();
        walk(&inside, true, day_ago(), 0, None, &mut f);
        assert_eq!((f.files, f.kept), (0, 3), "just written: left alone");
        let (mut f, later) = (Found::default(), SystemTime::now() + Duration::from_secs(60));
        walk(&inside, false, later, 0, None, &mut f);
        assert_eq!((f.files, f.bytes), (2, 7));
        let mut f = Found::default();
        walk(&inside, true, later, 0, None, &mut f);
        assert_eq!((f.files, f.bytes, f.kept), (1, 5, 1));
        assert!(outside.join("precious").exists() && inside.join("NVIDIA Corporation/cache").exists() && !inside.join("link").exists() && !inside.join("sub").exists());
        drop(held);
        std::fs::remove_dir_all(base).unwrap();
    }
}
