//! `DarkHubDesk.exe` from outside: starting it as the person, telling it that something changed, and how it is.
use desk_model::files::{self, Config, State};
use dh_core::{autostart, proc, settings, sys, user};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::{GetPwrCapabilities, POWER_PLATFORM_ROLE_V2, PowerDeterminePlatformRoleEx, SYSTEM_POWER_CAPABILITIES};
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, IsHungAppWindow, PostMessageW, WM_APP};
use windows::core::HSTRING;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What the Task Manager writes when the person turns a program off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// The name of the settings, without `.json`.
const NAME: &str = "desk";

/// One that reads the settings and writes them at a time.
static KEEP: Mutex<()> = Mutex::new(());
/// One that opens it, closes it or gives Windows back at a time.
static TURN: Mutex<()> = Mutex::new(());
/// The desktop is being opened because DarkHub opened.
pub static WAKING: AtomicBool = AtomicBool::new(false);
/// How long a program that opens or closes may take before something is wrong.
const PATIENCE: Duration = Duration::from_millis(if cfg!(test) { 900 } else { 15_000 });

pub fn exe() -> Result<PathBuf, String> {
    #[cfg(test)]
    if fake::HERE {
        return if fake::now().there { Ok(r"C:\nowhere\DarkHubDesk.exe".into()) } else { Err("missing".into()) };
    }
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
/// How the file of the choices was found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum File {
    #[default]
    Good,
    /// It was put aside as `desk.broken`.
    Broken,
    /// Another program holds it: what is there is kept, and nothing is written over it.
    Locked,
}
pub fn load() -> (Config, File) {
    let _one = KEEP.lock().unwrap_or_else(|e| e.into_inner());
    // a value that only a newer DarkHub knows does not make the file a damaged one
    let known = files::load::<Config>(&settings::data_dir().join(files::CONFIG));
    let how = match settings::read(&settings::data_dir().join(files::CONFIG)) {
        Err(_) => File::Locked,
        Ok(Some(_)) if known.is_none() => File::Broken,
        _ => File::Good,
    };
    // it puts a broken one aside, and remembers not to write over one that it could not read
    let mut c: Config = known.unwrap_or_else(|| settings::load(NAME));
    if how != File::Good && guard().is_some() {
        // it is on the desktop whatever the file says, and the button must be the one that turns it off
        (c.on, c.startup) = (true, with_windows());
    }
    (c, how)
}
/// The window of the guard: it is there exactly while the desktop is on.
fn guard() -> Option<HWND> {
    #[cfg(test)]
    if fake::HERE {
        return fake::now().alive.then(|| HWND(1 as _));
    }
    unsafe { FindWindowW(&HSTRING::from(files::GUARD), None) }.ok().filter(|h| !h.is_invalid())
}
/// Not of another data folder: a development build does not end the desktop of the installed one.
fn ours(h: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    data().is_dir() && [0, pid].contains(&state().guard)
}
fn tell(h: HWND, what: u32) -> Result<(), String> {
    #[cfg(test)]
    if fake::HERE {
        return fake::told(h, what);
    }
    unsafe { PostMessageW(Some(h), WM_APP + what, WPARAM(0), LPARAM(0)) }.map_err(|e| e.to_string())
}
/// Opens it and waits until it is really there: a program that opened and closed is not a desktop.
fn start() -> Result<(), String> {
    let until = Instant::now() + PATIENCE;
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
    #[cfg(test)]
    if fake::HERE {
        return fake::open();
    }
    let e = exe()?;
    let mut c = std::process::Command::new(&e);
    c.arg("--data").arg(settings::data_dir()).current_dir(e.parent().unwrap_or(Path::new(r"C:\")));
    user::launch(&mut c).map_err(|e| e.to_string())
}
/// Keeps what was chosen and makes it so. `from`: what the page had read when the person began to change it.
pub fn apply(from: &Config, to: &Config) -> Result<(), String> {
    // the desktop is of who signed in, and so are its settings
    if !(cfg!(test) || user::is_at_desktop()) {
        return Err("account".into());
    }
    if to.on {
        exe()?;
    }
    keep(from, to)?;
    let _one = TURN.lock().unwrap_or_else(|e| e.into_inner());
    match guard() {
        Some(h) => {
            tell(h, files::RELOAD)?;
            if to.on { Ok(()) } else { left() }
        }
        None if to.on => start(),
        None => give_back(),
    }
}
fn keep(from: &Config, to: &Config) -> Result<(), String> {
    let _one = KEEP.lock().unwrap_or_else(|e| e.into_inner());
    let dir = settings::data_dir();
    // another program holds it: what cannot be read is not written over
    settings::read(&dir.join(files::CONFIG)).map_err(|e| e.to_string())?;
    // only what changed goes over what is there, and what this version does not know stays
    files::change(&dir, from, to).map_err(|e| e.to_string())
}
/// Off is when it left: until then Windows is not back, and turning it on again would find the old one going away.
fn left() -> Result<(), String> {
    let until = Instant::now() + PATIENCE;
    while guard().is_some() {
        if Instant::now() > until {
            give_back()?; // it does not listen: another program gives back what it owes
            return if guard().is_some() { Err("stuck".into()) } else { Ok(()) };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}
/// The window of the bars and widgets: who begins to edit.
fn shell() -> Option<HWND> {
    #[cfg(test)]
    if fake::HERE {
        let p = fake::now();
        return (p.alive && p.shell).then(|| HWND(2 as _));
    }
    unsafe { FindWindowW(&HSTRING::from(files::SHELL), None) }.ok().filter(|h| !h.is_invalid())
}
/// Asks the desktop to let the person edit it. An answer means that the message was delivered.
pub fn edit() -> Result<(), String> {
    let h = shell().ok_or("no-shell")?;
    if !cfg!(test) {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid); // it hears the keys of the editor
        }
    }
    tell(h, files::EDIT)
}
pub fn test_again() -> Result<(), String> {
    guard().map_or(Ok(()), |h| tell(h, files::TEST))
}
fn owed() -> bool {
    ["undo.json", "bar.json"].iter().any(|f| data().join(f).exists())
}
/// Its programs keep Windows whole when one of them ends. When all of them are ended at once, in the Task Manager, only
/// DarkHub is left to give back the bar and the rest.
fn watch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if cfg!(test) {
        return;
    }
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            let mut gone = 0;
            loop {
                std::thread::sleep(Duration::from_secs(3));
                // a new one may be about to open: twice is not by chance
                gone = if guard().is_some() || !owed() { 0 } else { gone + 1 };
                if gone % 20 == 2 {
                    let _one = TURN.lock().unwrap_or_else(|e| e.into_inner());
                    if guard().is_none() {
                        let _ = give_back();
                    }
                }
            }
        });
    });
}
pub fn give_back() -> Result<(), String> {
    if !guard().is_some_and(ours) && !owed() {
        return Ok(());
    }
    if cfg!(test) {
        return Ok(());
    }
    let mut c = proc::for_user(exe()?);
    c.arg("give-back").arg("--data").arg(settings::data_dir());
    proc::output(c, Duration::from_secs(40)).map(|_| ())
}
/// DarkHub opened: after an update, or a fall of the PC, the engine may not be there.
pub fn wake(c: &Config, how: File) {
    // a picture of a page (`--shot`) only looks: it has data of its own, and the task and the desktop are of who uses the PC
    if std::env::args().nth(1).is_some_and(|a| a == "--shot") {
        return;
    }
    watch();
    if !cfg!(test) {
        crate::keys::listen();
    }
    if how != File::Good {
        return; // what is chosen is not known: nothing is taken from the desktop
    }
    let one = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if !c.on {
        let _ = give_back(); // something may still be owed since a fall of the PC
    }
    if !c.on || !(cfg!(test) || user::is_at_desktop()) {
        return;
    }
    match guard() {
        // the choices may have come from another PC since it read them
        Some(h) => _ = tell(h, files::RELOAD),
        None => _ = start(),
    }
    drop(one);
    // DarkHub may be in another folder now, and the first versions were in the slow list of Windows
    if with_windows() && exe().is_ok_and(|e| !(c.startup && in_tasks(&e))) {
        // opening took its time: the person may have changed something since
        let _ = keep(&Config { startup: false, ..Config::default() }, &Config { startup: true, ..Config::default() });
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
    #[cfg(test)]
    if fake::HERE {
        return fake::now().with_windows;
    }
    let k = RegKey::predef(HKEY_CURRENT_USER);
    let off = k.open_subkey(APPROVED).and_then(|k| k.get_raw_value(files::RUN)).is_ok_and(|v| v.bytes.first().is_some_and(|b| b % 2 == 1));
    my_task().is_some() || !off && k.open_subkey(RUN).and_then(|k| k.get_value::<String, _>(files::RUN)).is_ok()
}
pub fn set_with_windows(on: bool) -> Result<(), String> {
    #[cfg(test)]
    if fake::HERE {
        fake::change(|p| p.with_windows = on);
        return Ok(());
    }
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
    /// The window of the bars and widgets is there.
    pub shell: bool,
    /// The desktop that "go back" would bring.
    pub previous: Option<Config>,
    /// Something of Windows is still to be given back.
    pub owes: bool,
    /// It is there and does not answer, now and the last time.
    pub hung: bool,
    pub stuck: bool,
    /// The chosen video is not where it was.
    pub lost: bool,
    pub with_windows: bool,
    /// Processor in percent of the whole PC, and memory in bytes, of all its programs.
    pub cost: Option<(f32, u64)>,
    pub busy: Option<(Instant, u64)>,
    /// The set of widgets on the desktop, and the ones of it that have no place on the monitor.
    pub out: (String, Vec<String>),
    /// Another program that also draws on the desktop.
    pub rival: Option<&'static str>,
}
const RIVALS: [(&str, &str); 4] = [("WPEContentClass", "Wallpaper Engine"), ("WPEDesktopWindow", "Wallpaper Engine"), ("WPELiveWallpaper", "Wallpaper Engine"), ("RainmeterMeterWindow", "Rainmeter")];

pub fn look(before: Option<&Seen>) -> Seen {
    let guard = guard();
    let (alive, hung) = (guard.is_some(), !cfg!(test) && guard.is_some_and(|h| unsafe { IsHungAppWindow(h) }.as_bool()));
    let state = state();
    let config: Option<Config> = files::load(&settings::data_dir().join(files::CONFIG));
    let lost = config.as_ref().and_then(|c| c.video.as_ref()).is_some_and(|v| !v.is_file());
    let mut s = Seen { alive, shell: alive && shell().is_some(), previous: files::previous(&settings::data_dir()), owes: owed(), hung, stuck: hung && before.is_some_and(|b| b.hung), lost, config, with_windows: with_windows(), rival: RIVALS.iter().find(|(c, _)| !cfg!(test) && unsafe { FindWindowW(&HSTRING::from(*c), None) }.is_ok()).map(|r| r.1), ..Default::default() };
    if alive {
        s.out = files::load(&data().join(files::OUT)).unwrap_or_default();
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
/// What does not change while the page is open.
#[derive(Clone, Debug, Default)]
pub struct Pc {
    pub build: u32,
    pub battery: bool,
    /// The pictures of Eclipse: with red, and without.
    pub pictures: [Option<PathBuf>; 2],
}
/// As `fps::laptop` of the hardware pages: a laptop with its battery out still is one, and a desktop on a UPS (a battery "of
/// short term") is not.
fn portable(role: i32, battery: bool, short: bool) -> bool {
    matches!(role, 2 | 8) || battery && !short
}
pub fn pc() -> Pc {
    let mut s = SYSTEM_POWER_CAPABILITIES::default();
    let told = unsafe { GetPwrCapabilities(&mut s) };
    let battery = portable(unsafe { PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2) }.0, told && s.SystemBatteriesPresent, s.BatteriesAreShortTerm);
    Pc { build: build(), battery, pictures: ["", IVORY].map(|t| preview(ECLIPSE, t)) }
}
pub const ECLIPSE: &str = "pokeralho.eclipse";
/// The tone of it without red.
pub const IVORY: &str = "ivory";
pub fn build() -> u32 {
    RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").and_then(|k| k.get_value::<String, _>("CurrentBuildNumber")).ok().and_then(|b| b.parse().ok()).unwrap_or(0)
}
/// The picture that comes with a theme, in one of its tones.
pub fn preview(theme: &str, tone: &str) -> Option<PathBuf> {
    let good = desk_model::theme::good_id(theme) && tone.bytes().all(|b| b.is_ascii_lowercase());
    good.then(|| sys::bundled(&format!("{}/{theme}/preview{}{tone}.jpg", files::THEMES, if tone.is_empty() { "" } else { "-" })))?
}

/// The desktop of a test: the real one, with its windows, its tasks and its registry, is of who runs the tests.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::sync::MutexGuard;
    /// What is after it is only for the real one.
    pub const HERE: bool = true;
    #[derive(Clone, Debug)]
    pub struct Pc {
        /// `DarkHubDesk.exe` is in the folder.
        pub there: bool,
        /// Its window, and whether it opens and answers when it is asked to.
        pub alive: bool,
        pub opens: bool,
        pub answers: bool,
        /// The window of the bars is there while it is on.
        pub shell: bool,
        /// How long it takes to open.
        pub slow: Duration,
        pub with_windows: bool,
        pub told: Vec<u32>,
        pub opened: u32,
    }
    static PC: Mutex<Pc> = Mutex::new(Pc { there: true, alive: false, opens: true, answers: true, shell: true, slow: Duration::ZERO, with_windows: false, told: vec![], opened: 0 });
    static ONE: Mutex<()> = Mutex::new(());
    fn pc() -> MutexGuard<'static, Pc> {
        PC.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn now() -> Pc {
        pc().clone()
    }
    pub fn change(f: impl FnOnce(&mut Pc)) {
        f(&mut pc());
    }
    /// What the pages are still saving: a test that ends must not write in the one that comes after.
    pub static WORK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    /// One test at a time, with the desktop off and an empty folder.
    pub fn clean() -> MutexGuard<'static, ()> {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        while WORK.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        *pc() = Pc { there: true, alive: false, opens: true, answers: true, shell: true, slow: Duration::ZERO, with_windows: false, told: vec![], opened: 0 };
        // the folder of a person is never emptied, whatever the name of the program is
        let dir = settings::data_dir();
        assert!(dir.starts_with(std::env::temp_dir().join("DarkHub-tests")), "not a folder of tests: {}", dir.display());
        let _ = std::fs::remove_dir_all(dir);
        one
    }
    pub fn file() -> PathBuf {
        settings::data_dir().join(files::CONFIG)
    }
    pub fn told(_: HWND, what: u32) -> Result<(), String> {
        let on = files::load::<Config>(&file()).is_some_and(|c| c.on);
        change(|p| {
            p.told.push(what);
            p.alive &= on || !p.answers;
        });
        Ok(())
    }
    pub fn open() -> Result<Option<user::Kid>, String> {
        std::thread::sleep(now().slow);
        change(|p| (p.opened, p.alive) = (p.opened + 1, p.opens));
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_damaged_file_does_not_take_the_desktop_away() {
        let _one = fake::clean();
        let f = fake::file();
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{\"on\":tr").unwrap();
        fake::change(|p| (p.alive, p.with_windows) = (true, true));
        let (c, how) = load();
        assert!(c.on && c.startup && how == File::Broken && f.with_extension("broken").is_file());
        wake(&c, how);
        assert!(fake::now().alive && fake::now().opened == 0);
        // what a newer one wrote is not damage
        std::fs::write(&f, r#"{"on":true,"tone":"ivory","mode":"hologram","custom":{"ring":1.2,"clock":"moon"},"later":1}"#).unwrap();
        let (c, how) = load();
        assert_eq!((how, c.tone.as_str(), c.mode, c.custom.ring), (File::Good, IVORY, Default::default(), 1.2));
        std::fs::remove_file(&f).unwrap();
        // the desktop off and no file is somebody who never used it
        fake::change(|p| p.alive = false);
        assert_eq!((load().0.on, load().1), (false, File::Good));
    }
    #[test]
    fn opening_with_darkhub_keeps_what_changed_meanwhile() {
        let _one = fake::clean();
        let was = Config { on: true, ..Default::default() };
        settings::save(NAME, &was).unwrap();
        fake::change(|p| (p.with_windows, p.slow) = (true, Duration::from_millis(400)));
        let t = std::thread::spawn({
            let was = was.clone();
            move || wake(&was, File::Good)
        });
        std::thread::sleep(Duration::from_millis(100));
        apply(&was, &Config { tone: IVORY.into(), ..was.clone() }).unwrap();
        t.join().unwrap();
        let c = load().0;
        assert_eq!((c.on, c.startup, c.tone.as_str()), (true, true, IVORY));
    }
    #[test]
    fn what_is_not_known_stays_in_the_file_and_the_old_one_is_kept() {
        let _one = fake::clean();
        let f = fake::file();
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let old = r#"{"on":false,"later":{"x":1},"custom":{"soon":2}}"#;
        std::fs::write(&f, old).unwrap();
        let was = load().0;
        keep(&was, &Config { tone: IVORY.into(), ..was.clone() }).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!((&v["later"]["x"], &v["custom"]["soon"], &v["tone"], &v["version"]), (&1.into(), &2.into(), &IVORY.into(), &files::VERSION.into()));
        assert_eq!(std::fs::read_to_string(data().join(files::OLD)).unwrap(), old);
    }
    #[test]
    fn a_desktop_on_a_ups_is_not_a_laptop() {
        // 1: desktop, 2: laptop, 8: tablet
        assert_eq!([(1, true, true), (1, false, false), (2, false, false), (2, true, false), (8, true, false), (0, true, false)].map(|(r, b, s)| portable(r, b, s)), [false, false, true, true, true, true]);
    }
    #[test]
    fn off_is_when_it_left() {
        let _one = fake::clean();
        let (off, on) = (Config::default(), Config { on: true, ..Default::default() });
        apply(&off, &on).unwrap();
        assert!(fake::now().alive);
        apply(&on, &off).unwrap();
        assert!(!fake::now().alive && !load().0.on);
        // one that does not listen is told so, and the choice is kept
        apply(&off, &on).unwrap();
        fake::change(|p| p.answers = false);
        assert_eq!(apply(&on, &off), Err("stuck".into()));
        assert!(!load().0.on);
        // one that closes as soon as it opens, and one that is not there
        fake::change(|p| (p.alive, p.opens) = (false, false));
        assert_eq!(apply(&off, &on), Err("closed".into()));
        fake::change(|p| p.there = false);
        apply(&on, &off).unwrap();
        assert_eq!((apply(&off, &on), load().0.on), (Err("missing".into()), false));
    }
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
