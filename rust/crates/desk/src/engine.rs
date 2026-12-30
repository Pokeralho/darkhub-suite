//! `DarkHubDesk.exe` from outside: starting it as the person, telling it that something changed, and how it is.
use desk_model::files::{self, Config, State};
use dh_core::{autostart, proc, settings, sys, user};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};
use windows::core::HSTRING;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What the Task Manager writes when the person turns a program off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// The name of the settings, without `.json`.
const NAME: &str = "desk";

pub fn exe() -> Result<PathBuf, String> {
    let e = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(files::EXE);
    if e.is_file() { Ok(e) } else { Err("missing".into()) }
}
/// The explorer of DarkHub, with the rights of the person.
pub fn folders() -> Result<(), String> {
    let e = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("DarkHubFiles.exe");
    if !e.is_file() {
        return Err("missing-files".into());
    }
    dh_core::user::open(&e.to_string_lossy(), "", e.parent()).map_err(|e| e.message())
}
pub fn data() -> PathBuf {
    settings::data_dir().join(files::DIR)
}
pub fn load() -> Config {
    settings::load(NAME)
}
/// The window of the guard: it is there exactly while the desktop is on.
fn guard() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from(files::GUARD), None) }.ok().filter(|h| !h.is_invalid())
}
fn tell(h: HWND, what: u32) -> Result<(), String> {
    unsafe { PostMessageW(Some(h), WM_APP + what, WPARAM(0), LPARAM(0)) }.map_err(|e| e.to_string())
}
/// Opens it and waits until it is really there: a program that opened and closed is not a desktop.
fn start() -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(15);
    let mut kid = open()?;
    while guard().is_none() {
        if Instant::now() > until {
            return Err("closed".into());
        }
        std::thread::sleep(Duration::from_millis(100));
        match kid.as_ref().and_then(|k| k.try_wait().ok().flatten()) {
            // the one before was still giving Windows back, and there is only one at a time
            Some(0) => {
                std::thread::sleep(Duration::from_millis(400));
                if guard().is_none() {
                    kid = open()?;
                }
            }
            Some(_) => return Err("closed".into()),
            None => {}
        }
    }
    Ok(())
}
fn open() -> Result<Option<user::Kid>, String> {
    let e = exe()?;
    let mut c = std::process::Command::new(&e);
    c.arg("--data").arg(settings::data_dir()).current_dir(e.parent().unwrap_or(Path::new(r"C:\")));
    user::launch(&mut c).map_err(|e| e.to_string())
}
/// Keeps what was chosen and makes it so.
pub fn apply(c: &Config) -> Result<(), String> {
    // the desktop is of who signed in, and so are its settings
    if !user::is_at_desktop() {
        return Err("account".into());
    }
    if c.on {
        exe()?;
    }
    settings::save(NAME, c).map_err(|e| e.to_string())?;
    match guard() {
        Some(h) => tell(h, files::RELOAD),
        None if c.on => start(),
        None => give_back(),
    }
}
pub fn test_again() -> Result<(), String> {
    guard().map_or(Ok(()), |h| tell(h, files::TEST))
}
pub fn give_back() -> Result<(), String> {
    if guard().is_none() && !["undo.json", "bar.json"].iter().any(|f| data().join(f).exists()) {
        return Ok(());
    }
    let mut c = proc::for_user(exe()?);
    c.arg("give-back").arg("--data").arg(settings::data_dir());
    proc::output(c, Duration::from_secs(40)).map(|_| ())
}
/// DarkHub opened: after an update, or a fall of the PC, the engine may not be there.
pub fn wake() {
    let mut c = load();
    if !c.on || state().fell {
        let _ = give_back(); // something may still be owed since a fall of the PC
    }
    if !c.on || !user::is_at_desktop() {
        return;
    }
    if guard().is_none() && !state().fell {
        let _ = start();
    }
    // DarkHub may be in another folder now, and the first versions were in the slow list of Windows
    if with_windows() && exe().is_ok_and(|e| !(c.startup && in_tasks(&e))) {
        c.startup = true;
        let _ = settings::save(NAME, &c);
        let _ = set_with_windows(true);
    }
}

/// A task of who signed in, without administrator. Windows starts it together with the session; the ones of the list `Run`
/// wait until Explorer has its bar and its desktop on the screen, and then some seconds more.
/// The uninstaller takes away every task that begins with these words.
fn task_name() -> Option<String> {
    Some(format!("DarkHub Autostart Desk {}", user::me()?))
}
fn my_task() -> Option<String> {
    autostart::task(&task_name()?).filter(|t| autostart::enabled(t))
}
fn in_tasks(exe: &Path) -> bool {
    my_task().is_some_and(|t| t.contains(&format!("<command>{}</command>", exe.display().to_string().to_lowercase())))
}
fn register(name: &str, exe: &Path) -> String {
    // the defaults of a task would stop it on battery and after three days, and give it a low priority
    format!("$ErrorActionPreference='Stop';$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name;Register-ScheduledTask -Force -TaskName {} -Action (New-ScheduledTaskAction -Execute {} -Argument '--start') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Limited) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4)|Out-Null", proc::ps_quote(name), proc::ps_quote(&exe.display().to_string()))
}
fn line(exe: &Path) -> String {
    format!("\"{}\" --start", exe.display())
}
pub fn with_windows() -> bool {
    let k = RegKey::predef(HKEY_CURRENT_USER);
    let off = k.open_subkey(APPROVED).and_then(|k| k.get_raw_value(files::RUN)).is_ok_and(|v| v.bytes.first().is_some_and(|b| b % 2 == 1));
    my_task().is_some() || !off && k.open_subkey(RUN).and_then(|k| k.get_value::<String, _>(files::RUN)).is_ok()
}
pub fn set_with_windows(on: bool) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let limit = Duration::from_secs(60);
    let k = RegKey::predef(HKEY_CURRENT_USER);
    let run = k.create_subkey(RUN).map_err(e)?.0;
    let name = task_name().ok_or("SID")?;
    if on {
        let exe = exe()?;
        if in_tasks(&exe) || sys::elevated() && proc::ps(&register(&name, &exe), limit).is_ok() && in_tasks(&exe) {
            let _ = run.delete_value(files::RUN); // or it would open twice
            return Ok(());
        }
        // the Task Scheduler is off or did not want it: later, but it comes
        if let Ok(a) = k.open_subkey_with_flags(APPROVED, winreg::enums::KEY_SET_VALUE) {
            let _ = a.delete_value(files::RUN);
        }
        return run.set_value(files::RUN, &line(&exe)).map_err(e);
    }
    if autostart::task(&name).is_some() {
        proc::ps(&format!("Unregister-ScheduledTask -Confirm:$false -ErrorAction Stop -TaskName {}", proc::ps_quote(&name)), limit)?;
    }
    match run.delete_value(files::RUN) {
        Err(x) if x.kind() != std::io::ErrorKind::NotFound => Err(e(x)),
        _ => Ok(()),
    }
}

fn state() -> State {
    files::load(&data().join(files::STATE)).unwrap_or_default()
}
/// The engine as it is now, read about once a second while the page is on the screen.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub state: State,
    /// What is chosen, when the file is there.
    pub config: Option<Config>,
    pub alive: bool,
    pub with_windows: bool,
    /// Processor in percent of the whole PC, and memory in bytes, of all its programs.
    pub cost: Option<(f32, u64)>,
    pub busy: Option<(Instant, u64)>,
    /// Another program that also draws on the desktop.
    pub rival: Option<&'static str>,
}
const RIVALS: [(&str, &str); 4] = [("WPEContentClass", "Wallpaper Engine"), ("WPEDesktopWindow", "Wallpaper Engine"), ("WPELiveWallpaper", "Wallpaper Engine"), ("RainmeterMeterWindow", "Rainmeter")];

pub fn look(before: Option<&Seen>) -> Seen {
    let alive = guard().is_some();
    let state = state();
    let mut s = Seen { alive, config: files::load(&settings::data_dir().join(files::CONFIG)), with_windows: with_windows(), rival: RIVALS.iter().find(|(c, _)| unsafe { FindWindowW(&HSTRING::from(*c), None) }.is_ok()).map(|r| r.1), ..Default::default() };
    if alive {
        let all: Vec<(u64, u64)> = [state.guard, state.scene, state.shell].into_iter().filter(|p| *p != 0).filter_map(used).collect();
        let (busy, bytes) = all.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        s.busy = Some((Instant::now(), busy));
        // the same programs as the last time, or the difference says nothing
        if let Some(b) = before.filter(|b| (b.state.guard, b.state.scene, b.state.shell) == (state.guard, state.scene, state.shell)) && let Some((t, was)) = b.busy {
            let cores = std::thread::available_parallelism().map_or(1, usize::from) as f64;
            let now = (busy.saturating_sub(was) as f64 / 1e7 / t.elapsed().as_secs_f64().max(0.1) / cores * 100.0) as f32;
            // a second is short for something this small: it settles
            s.cost = Some((b.cost.map_or(now, |c| c.0 * 0.8 + now * 0.2), bytes));
        }
    }
    s.state = state;
    s
}
/// Processor time in tenths of a microsecond, and the memory that only this program has.
fn used(pid: u32) -> Option<(u64, u64)> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut a, mut b, mut k, mut u) = Default::default();
        let times = GetProcessTimes(p, &mut a, &mut b, &mut k, &mut u);
        // the number of the Task Manager; before Windows 10 22H2 only the larger one exists
        let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
        let bytes = match GetProcessMemoryInfo(p, (&raw mut m).cast(), size_of_val(&m) as u32) {
            Ok(()) => m.PrivateWorkingSetSize as u64,
            Err(_) => {
                let mut m = PROCESS_MEMORY_COUNTERS::default();
                let _ = GetProcessMemoryInfo(p, &mut m, size_of_val(&m) as u32);
                m.WorkingSetSize as u64
            }
        };
        let _ = CloseHandle(p);
        times.ok()?;
        let n = |f: FILETIME| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
        Some((n(k) + n(u), bytes))
    }
}
pub fn build() -> u32 {
    RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").and_then(|k| k.get_value::<String, _>("CurrentBuildNumber")).ok().and_then(|b| b.parse().ok()).unwrap_or(0)
}
/// The picture that comes with a theme, in one of its tones.
pub fn preview(theme: &str, tone: &str) -> Option<PathBuf> {
    let good = desk_model::theme::good_id(theme) && tone.bytes().all(|b| b.is_ascii_lowercase());
    good.then(|| sys::bundled(&format!("{}/{theme}/preview{}{tone}.jpg", files::THEMES, if tone.is_empty() { "" } else { "-" })))?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eclipse_has_the_colours_of_darkhub() {
        let t = desk_model::theme::Theme::read(include_str!("../../../desk/themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        let p = &dh_core::theme::P;
        for (name, c) in [("ground", p.bg), ("panel", p.panel), ("raised", p.raised), ("line", p.line), ("muted", p.muted), ("text", p.text), ("strong", p.strong), ("corona", p.corona), ("iris", p.iris), ("ok", p.ok), ("warn", p.warn), ("bad", p.bad)] {
            assert_eq!(t.colour(name).unwrap().srgb(), [c.r(), c.g(), c.b()], "{name}");
        }
    }
    #[test]
    fn this_program_uses_something() {
        // the clock of Windows goes in steps of 16 ms
        let from = Instant::now();
        while from.elapsed().as_millis() < 60 {}
        let (busy, bytes) = used(std::process::id()).unwrap();
        assert!(busy > 0 && bytes > 1 << 20 && used(0).is_none() && build() > 10000);
        assert!(preview("pokeralho.eclipse", "").is_some_and(|p| p.is_file()) && preview("pokeralho.eclipse", "ivory").is_some_and(|p| p.is_file()) && preview("../x", "").is_none() && preview("pokeralho.eclipse", "../x").is_none());
        let r = register("DarkHub Autostart Desk S-1", Path::new(r"C:\It's\DarkHubDesk.exe"));
        assert!(r.contains(r"-Execute 'C:\It''s\DarkHubDesk.exe'") && r.contains("RunLevel Limited"));
    }
}
