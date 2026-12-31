//! Installed programs and what they leave behind, Windows apps, process priority and the graphics card of each program.
use crate::about::tx;
use crate::catalog::{GPU_PREFERENCES, Want, catalog};
use crate::engine::{Engine, Setting, Val};
use crate::maint::{Process, critical, onedrive_installed, remove_onedrive};
use crate::win;
use dh_core::{proc, user};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use sysops_core::reg;
use windows::Win32::Foundation::WAIT_TIMEOUT;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub location: String,
    /// File of its icon, and maybe a number after it.
    pub icon: String,
    /// Registry key of the entry: gone once the program is really uninstalled.
    pub key: String,
    command: String,
}

pub fn programs() -> Vec<Program> {
    const ROOTS: [&str; 3] = [r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall"];
    let mut out: Vec<Program> = vec![];
    for root in ROOTS {
        for sub in win::path(root).ok().and_then(|k| reg::subkeys(&k).ok()).unwrap_or_default() {
            let key = format!(r"{root}\{sub}");
            let get = |n: &str| win::text(&key, n).map(|s| win::expand(s.trim())).filter(|s| !s.is_empty());
            let (Some(name), Some(command)) = (get("DisplayName"), get("UninstallString").or_else(|| get("QuietUninstallString"))) else { continue };
            // parts of another program, and updates
            if win::dword(&key, "SystemComponent") == Some(1) || get("ParentKeyName").is_some() {
                continue;
            }
            let icon = get("DisplayIcon").or_else(|| win::text(&format!(r"HKLM\SOFTWARE\Classes\Installer\Products\{}", packed(&sub)?), "ProductIcon"));
            // or the one of its uninstaller, when that is not the installer of Windows
            let icon = icon.or_else(|| parse_command(&command).map(|c| c.0).filter(|f| !f.to_lowercase().starts_with(&win::system32("").to_string_lossy().to_lowercase())));
            let p = Program { name, version: get("DisplayVersion").unwrap_or_default(), publisher: get("Publisher").unwrap_or_default(), location: get("InstallLocation").unwrap_or_default().trim_matches('"').into(), icon: icon.unwrap_or_default(), key, command };
            if !out.iter().any(|o| o.name == p.name && o.version == p.version) {
                out.push(p);
            }
        }
    }
    out.sort_by_cached_key(|p| p.name.to_lowercase());
    out
}

/// The number of a product as Windows Installer writes it in its own list: each part backwards.
fn packed(guid: &str) -> Option<String> {
    let parts: Vec<&str> = guid.strip_prefix('{')?.strip_suffix('}')?.split('-').collect();
    let [a, b, c, d, e] = parts[..] else { return None };
    let rest: Vec<char> = d.chars().chain(e.chars()).collect();
    Some([a, b, c].iter().flat_map(|s| s.chars().rev()).chain(rest.chunks(2).flat_map(|c| c.iter().rev().copied())).collect())
}

/// Program and arguments of an uninstall command. The programs of Windows come with their whole path.
fn parse_command(s: &str) -> Option<(String, String)> {
    let windows = |exe: &str| win::system32(exe).display().to_string();
    let s = s.trim();
    let (file, args) = if let Some(r) = s.strip_prefix('"') {
        r.split_once('"')?
    } else {
        let low = s.to_ascii_lowercase();
        let end = [".exe", ".com", ".bat", ".cmd", ".msi"].iter().filter_map(|e| {
            low.match_indices(e).map(|(i, m)| i + m.len()).find(|i| low[*i..].is_empty() || low[*i..].starts_with(' '))
        }).min();
        // "winget uninstall ...": a command by name
        let end = end.or_else(|| s.find(' ').filter(|i| s[..*i].bytes().all(|b| b.is_ascii_alphanumeric())))?;
        s.split_at(end)
    };
    let args = args.trim();
    if file.is_empty() || file.contains(['<', '>', '|', '\n', '\r', '\0']) {
        return None;
    }
    let low = file.to_ascii_lowercase();
    Some(if low.ends_with(".bat") || low.ends_with(".cmd") {
        (windows("cmd.exe"), format!(r#"/d /c ""{file}" {args}""#))
    } else if low.ends_with(".msi") {
        (windows("msiexec.exe"), format!(r#"/x "{file}" {args}"#))
    } else if low.trim_end_matches(".exe").rsplit('\\').next() == Some("msiexec") {
        // many MSI programs list the "change or repair" wizard here
        let change = args.get(..3).is_some_and(|a| a.eq_ignore_ascii_case("/i{"));
        (windows("msiexec.exe"), if change { format!("/X{}", &args[2..]) } else { args.into() })
    } else if low.trim_end_matches(".exe") == "rundll32" {
        (windows("rundll32.exe"), args.into())
    } else {
        (file.into(), args.into())
    })
}

/// The entry is the person's own, or its program is only a name, and any folder could answer to that: it starts with the
/// rights of the person, as from the desktop. If it needs more, Windows asks them.
fn is_theirs(key: &str, file: &str) -> bool {
    key.get(..5).is_some_and(|h| h.eq_ignore_ascii_case(r"HKCU\")) || !file.contains('\\')
}

/// The person stopped waiting for an uninstaller.
pub static GIVE_UP: AtomicBool = AtomicBool::new(false);

/// Starts an uninstaller of the whole PC and waits for it.
fn run_and_wait(file: &str, args: &str) -> Result<u32, String> {
    let (file, args) = (HSTRING::from(file), HSTRING::from(args));
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS, lpVerb: w!("open"), lpFile: PCWSTR(file.as_ptr()), lpParameters: PCWSTR(args.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    unsafe {
        ShellExecuteExW(&mut i).map_err(|e| e.message())?;
        if i.hProcess.is_invalid() {
            return Ok(0);
        }
        let h = Process(i.hProcess);
        while WaitForSingleObject(h.0, 300) == WAIT_TIMEOUT {
            if GIVE_UP.load(Relaxed) {
                return Err("the uninstaller is still open".into());
            }
        }
        let mut code = 0;
        GetExitCodeProcess(h.0, &mut code).map_err(|e| e.message())?;
        Ok(code)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Left {
    Folder(PathBuf, u64),
    Key(String),
}

pub struct Gone {
    pub restart: bool,
    pub left: Vec<Left>,
}

/// Runs the program's own uninstaller and only believes it when Windows no longer lists the program.
/// Nothing else is deleted: what stayed behind comes back as a list for the user to decide. It takes as long as the person
/// does in its windows, or until `GIVE_UP`.
pub fn uninstall(p: &Program) -> Result<Gone, String> {
    GIVE_UP.store(false, Relaxed);
    // the entry is read again: it can have changed since the list was made
    let now = programs();
    let p = now.iter().find(|x| x.key == p.key && x.name == p.name).ok_or("the program is no longer listed by Windows")?;
    let (file, args) = parse_command(&p.command).ok_or("the uninstall command could not be understood")?;
    let code = if is_theirs(&p.key, &file) {
        user::open(&file, &args, Path::new(&file).parent().filter(|d| d.is_absolute())).map_err(|e| e.message())?;
        0 // how it ends is not known
    } else {
        run_and_wait(&file, &args)?
    };
    let key = win::path(&p.key)?;
    let failed = !matches!(code, 0 | 1641 | 3010);
    let t = Instant::now();
    // without an error, many go on in a second process
    while reg::key_exists(&key)? {
        if GIVE_UP.load(Relaxed) || failed && t.elapsed() > Duration::from_secs(5) {
            return Err(format!("still installed (exit code {code})"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let others: Vec<&Program> = now.iter().filter(|x| x.key != p.key).collect();
    Ok(Gone { restart: matches!(code, 1641 | 3010), left: leftovers(p, &others) })
}

fn safe_name(s: &str) -> bool {
    const NEVER: &str = "microsoft|windows|windows nt|intel|nvidia|nvidia corporation|amd|advanced micro devices|google|apple|adobe|common files|classes|policies|wow6432node|software|system|program files|programdata|users|default|realtek|oracle|valve|steam|java|python|dotnet|packages|temp|cache|local|roaming|programs|drivers|microsoft edge|edge";
    let s = s.trim();
    s.chars().count() >= 4 && !s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) && !s.contains("..") && !s.ends_with('.') && !NEVER.split('|').any(|n| n == s.to_lowercase())
}

/// Strictly below a known root and not a folder that programs share.
fn safe_folder(p: &str, roots: &[String]) -> bool {
    const SHARED: &str = "programs|packages|microsoft|temp|cache|local|roaming|common files|windowsapps|windows|apps|package cache";
    let n = |s: &str| s.trim_matches('"').replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let p = n(p);
    if p.contains(['*', '?', '<', '>', '|', '\n', '\r', '\0']) {
        return false;
    }
    roots.iter().any(|r| p.strip_prefix(&format!("{}\\", n(r))).is_some_and(|rest| {
        let parts: Vec<&str> = rest.split('\\').filter(|x| !x.is_empty()).collect();
        !parts.is_empty() && !parts.contains(&"..") && !parts.contains(&".") && parts[0].len() >= 3 && (parts.len() > 1 || !SHARED.split('|').any(|s| s == parts[0]))
    }))
}

fn folder(name: &str) -> Option<String> {
    Some(win::expand(&format!("%{name}%"))).filter(|p| !p.starts_with('%'))
}
fn roots() -> Vec<String> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA", "APPDATA", "ProgramData"].into_iter().filter_map(folder).collect()
}

fn leftovers(p: &Program, others: &[&Program]) -> Vec<Left> {
    let mut dirs = vec![];
    let mut keys = vec![];
    // another version or edition still uses the same folders
    let shared = others.iter().any(|o| o.name.eq_ignore_ascii_case(&p.name));
    if safe_name(&p.name) && !shared {
        let names = [Some(p.name.clone()), safe_name(&p.publisher).then(|| format!(r"{}\{}", p.publisher, p.name))];
        for n in names.into_iter().flatten() {
            dirs.extend(["APPDATA", "LOCALAPPDATA", "ProgramData"].into_iter().filter_map(folder).map(|b| format!(r"{b}\{n}")));
            keys.extend([r"HKCU\Software", r"HKLM\SOFTWARE", r"HKLM\SOFTWARE\WOW6432Node"].map(|h| format!(r"{h}\{n}")));
        }
    }
    if safe_folder(&p.location, &roots()) {
        dirs.push(p.location.clone());
    }
    let low = |s: &str| s.trim_end_matches('\\').to_lowercase();
    dirs.retain(|d| safe_folder(d, &roots()) && !others.iter().any(|o| !o.location.is_empty() && (low(&o.location) == low(d) || low(&o.location).starts_with(&format!("{}\\", low(d))))));
    dirs.sort_by_key(|d| low(d));
    dirs.dedup_by_key(|d| low(d));
    let mut out: Vec<Left> = dirs.into_iter().map(PathBuf::from).filter(|d| d.symlink_metadata().is_ok_and(|m| m.is_dir())).map(|d| { let n = size(&d); Left::Folder(d, n) }).collect();
    out.extend(keys.into_iter().filter(|k| win::path(k).is_ok_and(|k| reg::key_exists(&k) == Ok(true))).map(Left::Key));
    out
}

fn size(d: &Path) -> u64 {
    std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| match e.path().symlink_metadata() {
        Ok(m) if m.is_dir() => size(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    }).sum()
}

/// Deletes what the user confirmed. Bytes freed and what stayed.
pub fn delete_leftovers(list: &[Left]) -> (u64, Vec<String>) {
    let (mut freed, mut failed) = (0, vec![]);
    for l in list {
        match l {
            Left::Folder(d, n) if safe_folder(&d.to_string_lossy(), &roots()) => match std::fs::remove_dir_all(d) {
                Ok(()) => freed += n,
                Err(e) => failed.push(format!("{}: {e}", d.display())),
            },
            Left::Folder(d, _) => failed.push(d.display().to_string()),
            Left::Key(k) => {
                let r = win::path(k).and_then(|p| reg::delete_key(&p));
                if let Err(e) = r {
                    failed.push(format!("{k}: {e}"));
                }
            }
        }
    }
    (freed, failed)
}

// ---- Windows apps

/// Ids of the list that are installed for this user.
pub fn installed_apps() -> Result<HashSet<&'static str>, String> {
    let who = win::person().map_or(String::new(), |p| format!(" -User {}", proc::ps_quote(p)));
    let out = proc::ps(&format!("$ErrorActionPreference='Stop';Get-AppxPackage{who} | ForEach-Object {{$_.Name}}"), Duration::from_secs(60))?;
    let have: HashSet<String> = out.lines().map(|l| l.trim().to_lowercase()).collect();
    Ok(catalog().bloatware.iter().map(|b| b.0.as_str()).filter(|id| if *id == "Microsoft.OneDrive" { onedrive_installed() } else { have.contains(&id.to_lowercase()) }).collect())
}

/// Removes apps of the list by exact name, for every user. Returns the ones that stayed.
pub fn remove_apps(ids: &[&str]) -> Result<Vec<String>, String> {
    let ids: Vec<&str> = ids.iter().copied().filter(|i| catalog().bloatware.iter().any(|b| b.0 == *i)).collect();
    let mut left = vec![];
    let appx: Vec<String> = ids.iter().filter(|i| **i != "Microsoft.OneDrive").map(|i| proc::ps_quote(i)).collect();
    if !appx.is_empty() {
        let out = proc::ps(&format!("$ErrorActionPreference='Stop'
foreach($id in {}){{
  foreach($p in @(Get-AppxPackage -AllUsers -Name $id)){{try{{Remove-AppxPackage -Package $p.PackageFullName -AllUsers}}catch{{}}}}
  foreach($p in @(Get-AppxProvisionedPackage -Online | Where-Object DisplayName -eq $id)){{try{{Remove-AppxProvisionedPackage -Online -PackageName $p.PackageName | Out-Null}}catch{{}}}}
  $n=@(Get-AppxPackage -AllUsers -Name $id).Count+@(Get-AppxProvisionedPackage -Online | Where-Object DisplayName -eq $id).Count
  \"DH|$id|$n\"}}", appx.join(",")), Duration::from_secs(900))?;
        let gone: HashSet<&str> = out.lines().filter_map(|l| l.trim().strip_prefix("DH|")?.strip_suffix("|0")).collect();
        left.extend(ids.iter().filter(|i| **i != "Microsoft.OneDrive" && !gone.contains(**i)).map(|i| i.to_string()));
    }
    if ids.contains(&"Microsoft.OneDrive") && let Err(e) = remove_onedrive() {
        left.push(format!("Microsoft.OneDrive ({e})"));
    }
    Ok(left)
}

// ---- process priority

pub const PRIORITIES: [([&str; 2], PROCESS_CREATION_FLAGS); 6] = [
    (tx("Só com o PC parado", "Only when idle"), IDLE_PRIORITY_CLASS),
    (tx("Abaixo do normal", "Below normal"), BELOW_NORMAL_PRIORITY_CLASS),
    (tx("Normal", "Normal"), NORMAL_PRIORITY_CLASS),
    (tx("Acima do normal", "Above normal"), ABOVE_NORMAL_PRIORITY_CLASS),
    (tx("Alta", "High"), HIGH_PRIORITY_CLASS),
    (tx("Tempo real", "Real time"), REALTIME_PRIORITY_CLASS),
];

/// The one a process has now. None: it closed, or Windows does not say.
pub fn priority(pid: u32) -> Option<PROCESS_CREATION_FLAGS> {
    let h = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    Some(PROCESS_CREATION_FLAGS(unsafe { GetPriorityClass(h.0) })).filter(|p| p.0 != 0)
}

/// Changes the priority of a running process and reads it back; returns the one it had. Windows forgets it when the process closes.
pub fn set_priority(pid: u32, name: &str, to: PROCESS_CREATION_FLAGS) -> Result<PROCESS_CREATION_FLAGS, String> {
    if pid <= 4 || critical(name) || name.eq_ignore_ascii_case("explorer.exe") {
        return Err("critical".into());
    }
    let h = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION)?;
    if h.name().is_none_or(|n| n != name.to_lowercase()) {
        return Err("the process already closed".into());
    }
    unsafe {
        let was = PROCESS_CREATION_FLAGS(GetPriorityClass(h.0));
        SetPriorityClass(h.0, to).map_err(|e| e.message())?;
        let now = PROCESS_CREATION_FLAGS(GetPriorityClass(h.0));
        if now == to {
            return Ok(was);
        }
        // without administrator, Windows quietly turns real time into high
        SetPriorityClass(h.0, was).map_err(|e| e.message())?;
        Err("administrator".into())
    }
}

// ---- graphics card per program

/// `GpuPreference` inside the value, keeping the other switches in it (Auto HDR, windowed games...).
pub fn merge_gpu(now: &str, preference: u32) -> String {
    let mut f = vec![format!("GpuPreference={preference}")];
    f.extend(now.split(';').map(str::trim).filter(|s| !s.is_empty() && !s.to_ascii_lowercase().starts_with("gpupreference=")).map(String::from));
    f.join(";") + ";"
}

pub fn gpu_owner(exe: &str) -> String {
    format!("gpu:{}", exe.to_lowercase())
}

/// 0 Windows decides, 1 power saving, 2 high performance.
pub fn gpu_list() -> Vec<(String, u32)> {
    use sysops_core::values::Hive;
    use winreg::{RegKey, enums::{HKEY_CURRENT_USER, HKEY_USERS}};
    let Ok(p) = win::path(GPU_PREFERENCES) else { return vec![] };
    let Ok(k) = RegKey::predef(if p.hive == Hive::Hku { HKEY_USERS } else { HKEY_CURRENT_USER }).open_subkey(&p.sub) else { return vec![] };
    let mut v: Vec<(String, u32)> = k.enum_values().flatten().filter(|(n, _)| n.to_lowercase().ends_with(".exe")).map(|(n, _)| {
        let text: String = k.get_value(&n).unwrap_or_default();
        let p = text.split(';').find_map(|f| f.trim().strip_prefix("GpuPreference=")?.parse().ok()).unwrap_or(0);
        (n, p)
    }).collect();
    v.sort();
    v
}

pub fn gpu_want(exe: &str, preference: u32) -> Want {
    let now = win::text(GPU_PREFERENCES, exe).unwrap_or_default();
    let to = Val::Reg { kind: 1, data: (merge_gpu(&now, preference) + "\0").encode_utf16().flat_map(u16::to_le_bytes).collect() };
    Want { on: Setting::Reg { key: GPU_PREFERENCES.into(), name: exe.into() }, to, usual: None }
}

pub fn valid_exe(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() > 7 && b[0].is_ascii_alphabetic() && p[1..].starts_with(r":\") && !p.contains(['"', '<', '>', '|', '*', '?', '\n', '\r', '\0']) && !p.contains("..") && p.to_lowercase().ends_with(".exe") && Path::new(p).is_file()
}

pub fn set_gpu(e: &Engine, exe: &str, preference: u32) -> Result<(), String> {
    if !valid_exe(exe) {
        return Err("not a program".into());
    }
    e.apply_as(&gpu_owner(exe), vec![gpu_want(exe, preference)]).map(drop)
}

/// Back to what was there before DarkHub; without a record, only the preference goes and the other switches stay.
pub fn clear_gpu(e: &Engine, exe: &str) -> Result<(), String> {
    if e.holds(&gpu_owner(exe)) {
        return e.undo(&gpu_owner(exe)).and_then(|o| o.failed.first().map_or(Ok(()), |f| Err(f.1.clone())));
    }
    let key = win::path(GPU_PREFERENCES)?;
    let rest = merge_gpu(&win::text(GPU_PREFERENCES, exe).unwrap_or_default(), 0).trim_start_matches("GpuPreference=0;").to_string();
    if rest.is_empty() {
        return reg::delete_value(&key, exe);
    }
    reg::set_raw(&key, exe, 1, &(rest + "\0").encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_commands() {
        let p = |s: &str| parse_command(s).unwrap();
        assert_eq!(p(r#""C:\A B\un.exe" /S"#), (r"C:\A B\un.exe".into(), "/S".into()));
        assert_eq!(p(r"C:\Program Files\x\unins000.exe /SILENT /a"), (r"C:\Program Files\x\unins000.exe".into(), "/SILENT /a".into()));
        // never by name: a folder of the person could hold another one
        let windows = |exe: &str| win::system32(exe).display().to_string();
        assert_eq!(p("MsiExec.exe /X{1-2}"), (windows("msiexec.exe"), "/X{1-2}".into()));
        assert_eq!(p("MsiExec.exe /I{1-2}"), (windows("msiexec.exe"), "/X{1-2}".into()));
        assert_eq!(p(r"RunDll32 C:\x.dll,Go").0, windows("rundll32.exe"));
        assert_eq!(p(r"C:\x.exe.d\un.exe"), (r"C:\x.exe.d\un.exe".into(), String::new()));
        assert_eq!(packed("{23170F69-40C1-2702-2401-000001000000}").as_deref(), Some("96F071321C0420724210000010000000"));
        assert_eq!(packed("Discord"), None);
        assert_eq!(p(r"C:\a b\r.bat /q"), (windows("cmd.exe"), r#"/d /c ""C:\a b\r.bat" /q""#.into()));
        assert!(parse_command("").is_none() && parse_command(r#""C:\x"#).is_none() && parse_command(r"C:\x y").is_none());
        assert_eq!(p("winget uninstall --id A.B"), ("winget".into(), "uninstall --id A.B".into()));
        let whole = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\x";
        assert!(is_theirs(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\x", r"C:\Users\A\x.exe") && is_theirs(whole, "winget"));
        assert!(!is_theirs(whole, r"C:\Program Files\x\unins000.exe") && !is_theirs(whole, &windows("msiexec.exe")));
    }

    #[test]
    fn leftovers_stay_inside_the_program() {
        for bad in ["Microsoft", "abc", "a\\b", "..", "Google", "x:yz", "name."] {
            assert!(!safe_name(bad), "{bad}");
        }
        assert!(safe_name("Obsidian"));
        let r = [r"C:\Program Files".to_string(), r"C:\Users\A\AppData\Local".to_string()];
        for bad in [r"C:\Program Files", r"C:\Program Files\", r"C:\Users\A\AppData\Local\Programs\", r"C:\Program Files\..\Windows", r"C:\Program Files\Common Files", r"C:\Windows\x", r"D:\Jogos", "", r"C:\Program Files Extra\x"] {
            assert!(!safe_folder(bad, &r), "{bad}");
        }
        assert!(safe_folder(r"C:\program files\Tool\", &r) && safe_folder(r#""C:\Users\A\AppData\Local\Programs\Tool""#, &r));

        // a private folder in %APPDATA% stands for what a program left; another program inside it keeps it
        let name = format!("DarkHubTest{}", std::process::id());
        let dir = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("Temp").join(&name);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/f"), [0; 50]).unwrap();
        let p = Program { name, location: dir.display().to_string(), ..Default::default() };
        let left = leftovers(&p, &[]);
        assert_eq!(left, [Left::Folder(dir.clone(), 50)]);
        let inside = Program { name: "Other".into(), location: dir.join("sub").display().to_string(), ..Default::default() };
        assert_eq!(leftovers(&p, &[&inside]), []);
        assert_eq!(delete_leftovers(&left), (50, vec![]));
        assert!(!dir.exists());
        assert_eq!(delete_leftovers(&[Left::Folder(r"C:\Windows\Temp".into(), 1)]).1.len(), 1, "refused");
    }

    #[test]
    fn graphics_preference_keeps_the_other_switches() {
        assert_eq!(merge_gpu("", 2), "GpuPreference=2;");
        assert_eq!(merge_gpu("AutoHDREnable=2097;GpuPreference=1;", 2), "GpuPreference=2;AutoHDREnable=2097;");
        assert!(!valid_exe(r"C:\nope.exe") && !valid_exe("notepad.exe") && valid_exe(&win::system32("notepad.exe").display().to_string()));
    }

    #[test]
    fn priority_of_our_own_child() {
        let mut c = proc::hidden("cmd").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let _ = set_priority(c.id(), "cmd.exe", NORMAL_PRIORITY_CLASS); // a test run at low priority gives its own to the child
        let was = set_priority(c.id(), "cmd.exe", BELOW_NORMAL_PRIORITY_CLASS);
        let back = set_priority(c.id(), "cmd.exe", NORMAL_PRIORITY_CLASS);
        let wrong = set_priority(c.id(), "other.exe", IDLE_PRIORITY_CLASS);
        c.kill().unwrap();
        c.wait().unwrap();
        assert_eq!((was, back), (Ok(NORMAL_PRIORITY_CLASS), Ok(BELOW_NORMAL_PRIORITY_CLASS)));
        assert!(wrong.is_err() && set_priority(4, "System", HIGH_PRIORITY_CLASS).is_err() && set_priority(999, "lsass.exe", HIGH_PRIORITY_CLASS).is_err());
    }

    #[test]
    fn lists_this_pc() {
        let p = programs();
        println!("{} programs, {:?}", p.len(), p.iter().filter(|p| parse_command(&p.command).is_none()).map(|p| &p.command).collect::<Vec<_>>());
        assert!(!p.is_empty());
        println!("{} apps, {} graphics preferences", installed_apps().unwrap().len(), gpu_list().len());
    }
}
