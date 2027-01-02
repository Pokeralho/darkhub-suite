//! Opens a game, by its program or through its store, counts its time, applies the profile while it runs and undoes it
//! when it closes. What was changed is written to disk before changing, so an interrupted session is undone the next time
//! DarkHub opens. The time is noted in a small file while the game is open; the library is only written when it closes.
use crate::fsx::{self, Fail, Handle, Res, fail};
use crate::library::{self, Game, Profile, Session};
use crate::optiscaler::{self, Choice, Gpu};
use crate::playtime::{self, Count};
use crate::{covers, discover, saves, steam};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::GUID;
use winreg::RegKey;
use winreg::enums::*;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Undo {
    Plan(u128),
    /// A value of HKCU: what it was, None when it did not exist.
    Reg {
        path: String,
        name: String,
        was: Option<String>,
        /// What it was changed to. None in a record of an earlier version.
        #[serde(default)]
        to: Option<String>,
    },
    Mouse([i32; 3]),
}

const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const GPU_PREF: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
const NO_SUBGROUP: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
const PERSONALITY: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);

/// Compatibility flags of a program with "disable fullscreen optimizations" added; the other flags stay.
pub fn with_fso_off(was: Option<&str>) -> String {
    let w = was.unwrap_or("").trim();
    let mut v: Vec<&str> = w.split_whitespace().filter(|x| *x != "~").collect();
    if !v.contains(&"DISABLEDXMAXIMIZEDWINDOWEDMODE") {
        v.push("DISABLEDXMAXIMIZEDWINDOWEDMODE");
    }
    format!("~ {}", v.join(" "))
}

/// Graphics preference with the high-performance GPU chosen; the other settings stay.
pub fn with_fast_gpu(was: Option<&str>) -> String {
    let rest: String = was.unwrap_or("").split(';').filter(|x| !x.is_empty() && !x.to_lowercase().starts_with("gpupreference=")).map(|x| format!("{x};")).collect();
    format!("{rest}GpuPreference=2;")
}

fn active_plan() -> Res<GUID> {
    unsafe {
        let mut p = std::ptr::null_mut();
        let r = PowerGetActiveScheme(None, &mut p);
        if r != ERROR_SUCCESS || p.is_null() {
            return Err(fail("O Windows não informou o plano de energia.", "Windows did not report the power plan."));
        }
        let g = *p;
        LocalFree(Some(HLOCAL(p.cast())));
        Ok(g)
    }
}
pub fn plan_name() -> Option<String> {
    let g = active_plan().ok()?;
    let mut b = vec![0u8; 1024];
    let mut n = b.len() as u32;
    let r = unsafe { PowerReadFriendlyName(None, Some(&g), None, None, Some(b.as_mut_ptr()), &mut n) };
    (r == ERROR_SUCCESS).then(|| fsx::wide(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
}
/// The active plan already belongs to the high-performance family (Ultimate and custom ones too).
fn plan_is_fast(g: &GUID) -> bool {
    let mut v = 0u32;
    unsafe { PowerReadACValueIndex(None, Some(g), Some(&NO_SUBGROUP), Some(&PERSONALITY), &mut v) == ERROR_SUCCESS && v == 1 }
}
fn set_plan(g: &GUID) -> Res<()> {
    if unsafe { PowerSetActiveScheme(None, Some(g)) } == ERROR_SUCCESS { Ok(()) } else { Err(fail("O plano de alto desempenho não existe neste Windows.", "The high performance plan does not exist on this Windows.")) }
}
fn mouse() -> Option<[i32; 3]> {
    let mut m = [0i32; 3];
    unsafe { SystemParametersInfoW(SPI_GETMOUSE, 0, Some(m.as_mut_ptr().cast()), Default::default()).ok()? };
    Some(m)
}
/// Only for this Windows session: nothing goes to the registry.
fn set_mouse(mut m: [i32; 3]) -> Res<()> {
    Ok(unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, Some(m.as_mut_ptr().cast()), Default::default())? })
}
fn reg_get(path: &str, name: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(path).ok()?.get_value(name).ok()
}
fn reg_put(path: &str, name: &str, v: Option<&str>) -> std::io::Result<()> {
    let k = RegKey::predef(HKEY_CURRENT_USER).create_subkey(path)?.0;
    match v {
        Some(v) => k.set_value(name, &v),
        None => match k.delete_value(name) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// What the profile needs changed before the game opens, with how to undo each part. Reads only.
pub fn plan(p: &Profile, exe: &str) -> Vec<(Undo, Option<String>)> {
    let mut v = vec![];
    if p.power_plan_high {
        if let Ok(g) = active_plan() {
            if !plan_is_fast(&g) {
                v.push((Undo::Plan(g.to_u128()), None));
            }
        }
    }
    for (on, path, f) in [(p.disable_fullscreen_optimizations, LAYERS, with_fso_off as fn(Option<&str>) -> String), (p.gpu_high_performance, GPU_PREF, with_fast_gpu)] {
        if on {
            let was = reg_get(path, exe);
            let to = f(was.as_deref());
            if was.as_deref() != Some(&to) {
                v.push((Undo::Reg { path: path.into(), name: exe.into(), was, to: Some(to.clone()) }, Some(to)));
            }
        }
    }
    if p.disable_mouse_acceleration {
        if let Some(m) = mouse().filter(|m| m[2] != 0) {
            v.push((Undo::Mouse(m), None));
        }
    }
    v
}

fn apply(step: &(Undo, Option<String>)) -> Res<()> {
    match step {
        (Undo::Plan(_), _) => set_plan(&HIGH),
        (Undo::Reg { path, name, .. }, to) => Ok(reg_put(path, name, to.as_deref())?),
        (Undo::Mouse(_), _) => set_mouse([0, 0, 0]),
    }
}
/// Is it still as the game's profile left it? What the person, or another program, changed since then is not to be undone.
fn is_ours(u: &Undo) -> bool {
    match u {
        Undo::Plan(_) => active_plan().is_ok_and(|g| g == HIGH),
        Undo::Reg { path, name, to, .. } => to.is_none() || reg_get(path, name) == *to,
        Undo::Mouse(_) => mouse() == Some([0; 3]),
    }
}
fn undo(u: &Undo) -> Res<()> {
    if !is_ours(u) {
        return Ok(());
    }
    match u {
        Undo::Plan(g) => set_plan(&GUID::from_u128(*g)),
        Undo::Reg { path, name, was, .. } => Ok(reg_put(path, name, was.as_deref())?),
        Undo::Mouse(m) => set_mouse(*m),
    }
}

fn record() -> PathBuf {
    settings::data_dir().join("launch-undo.json")
}
/// What is to be undone, after what an earlier game could not undo yet.
fn write_down(file: &Path, new: impl Iterator<Item = Undo>) -> Res<()> {
    let mut all: Vec<Undo> = match std::fs::read(file) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        // held by another program: writing over it would lose what an earlier game still has to undo
        Err(e) => return Err(fail("Não foi possível ler o registro do que falta desfazer, então nada foi mudado.", "The record of what is still to be undone could not be read, so nothing was changed.").with(format!("{}: {e}", file.display()))),
    };
    all.extend(new);
    Ok(settings::write_atomic(file, &serde_json::to_vec(&all).map_err(|e| e.to_string())?)?)
}
/// Undoes everything in the record; what fails stays there for the next time.
pub fn revert(file: &Path, undo: impl Fn(&Undo) -> Res<()>) -> Vec<fsx::Fail> {
    let Some(list) = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Vec<Undo>>(&b).ok()) else { return vec![] };
    let (mut left, mut errors) = (vec![], vec![]);
    for u in list.into_iter().rev() {
        if let Err(e) = undo(&u) {
            errors.push(e);
            left.insert(0, u);
        }
    }
    if left.is_empty() {
        let _ = std::fs::remove_file(file);
    } else {
        let _ = settings::write_atomic(file, &serde_json::to_vec(&left).unwrap_or_default());
    }
    errors
}
/// What a session that did not end normally left: the changes to Windows and the time that was not counted yet.
pub fn leftovers() {
    if now().is_none() {
        revert(&record(), undo);
        count(&session_file(), |s| library::change(|l| { l.count(s); Ok(()) }));
    }
}

fn session_file() -> PathBuf {
    settings::data_dir().join("session.json")
}
/// Best effort: without it a crash costs the time since the game opened.
fn note(s: &Session) {
    let _ = settings::write_atomic(&session_file(), &serde_json::to_vec(s).unwrap_or_default());
}
/// Adds the session in the file to the library. The file goes away only when that worked.
fn count(file: &Path, add: impl FnOnce(&Session) -> Res<()>) {
    let Ok(b) = std::fs::read(file) else { return };
    // an unreadable one has nothing to count
    if serde_json::from_slice::<Session>(&b).map_or(true, |s| add(&s).is_ok()) {
        let _ = std::fs::remove_file(file);
    }
}

/// Command line as Windows programs read it: quotes group words.
pub fn split_args(s: &str) -> Vec<String> {
    let (mut v, mut cur, mut quoted, mut any) = (vec![], String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    v.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        v.push(cur);
    }
    v
}

#[derive(Clone)]
pub struct Playing {
    /// In the library.
    pub id: String,
    pub name: String,
    /// Where its programs are: the overlay measures only those.
    pub dir: PathBuf,
    /// How long it has been open, without the time the PC slept.
    pub count: Count,
    /// The store was asked to open it and it did not appear yet.
    pub waiting: bool,
}
static PLAYING: Mutex<Option<Playing>> = Mutex::new(None);
fn playing() -> MutexGuard<'static, Option<Playing>> {
    PLAYING.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn now() -> Option<Playing> {
    playing().clone()
}

static LEAVE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
fn leaving() -> MutexGuard<'static, bool> {
    LEAVE.0.lock().unwrap_or_else(|e| e.into_inner())
}
/// Stops following the open game, or waiting for it: its time so far counts and the profile is undone. The game stays open.
pub fn leave() {
    *leaving() = true;
    LEAVE.1.notify_all();
}
/// DarkHub is closing: nothing long starts now.
static CLOSING: AtomicBool = AtomicBool::new(false);
fn left() -> bool {
    *leaving()
}
/// Between two looks at the game: over at once when the person leaves it.
fn rest(ms: u64) {
    drop(LEAVE.1.wait_timeout_while(leaving(), Duration::from_millis(ms), |left| !*left));
}
/// DarkHub closes: leaves the game and waits until Windows is as it was and the time is written.
pub fn end() {
    CLOSING.store(true, Relaxed);
    leave();
    let asked = Instant::now();
    while now().is_some() && asked.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How a game opens.
#[derive(Debug, PartialEq)]
enum Way {
    Program,
    Address(String),
    /// Program of the store and what to tell it.
    Client(PathBuf, Vec<String>),
}
/// `steam`, `riot`, `bnet`: their programs, when they are on this PC. Without them the game's own program is opened.
fn way(g: &Game, steam: Option<PathBuf>, riot: Option<PathBuf>, bnet: Option<PathBuf>) -> Way {
    let args = split_args(&g.args);
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (g.store.as_str(), steam, riot) {
        _ if !g.by_store || g.store_id.is_empty() => Way::Program,
        ("Steam", Some(_), _) if args.is_empty() && number(&g.store_id) => Way::Address(format!("steam://rungameid/{}", g.store_id)),
        // the address has no room for arguments
        ("Steam", Some(exe), _) if number(&g.store_id) => Way::Client(exe, [vec!["-applaunch".into(), g.store_id.clone()], args].concat()),
        ("Epic", ..) => Way::Address(format!("com.epicgames.launcher://apps/{}?action=launch&silent=true", g.store_id.split(':').map(covers::enc).collect::<Vec<_>>().join("%3A"))),
        ("Riot", _, Some(exe)) => {
            let (product, line) = g.store_id.split_once('.').unwrap_or((&g.store_id, "live"));
            Way::Client(exe, vec![format!("--launch-product={product}"), format!("--launch-patchline={line}")])
        }
        ("Ubisoft", ..) if number(&g.store_id) => Way::Address(format!("uplay://launch/{}/0", g.store_id)),
        ("Battle.net", ..) => match (bnet, discover::battlenet_code(&g.store_id)) {
            (Some(exe), Some(code)) => Way::Client(exe, vec![format!("--exec=launch {code}")]),
            _ => Way::Program,
        },
        _ => Way::Program,
    }
}

/// Processes of the Battle.net app that are open: it is ready when it has its five.
fn blizzards() -> usize {
    fsx::processes().iter().filter(|p| p.2.eq_ignore_ascii_case("Battle.net.exe")).count()
}

/// Game processes: the one opened and what it opened, inside the game's folder (launch stubs close right away).
fn alive(root: Option<u32>, dir: &Path) -> Option<u32> {
    let all = fsx::processes();
    if let Some(r) = root.filter(|r| all.iter().any(|p| p.0 == *r)) {
        return Some(r);
    }
    all.iter().find(|p| fsx::process_path(p.0).is_some_and(|x| fsx::inside(&x, dir))).map(|p| p.0)
}

/// The place of the open game, which only one has. Free again when this goes.
pub struct Place(());
impl Drop for Place {
    fn drop(&mut self) {
        *playing() = None;
    }
}
/// Takes the place for a game: on the screen it opens from now on, what comes before its program may take seconds.
pub fn claim(g: &Game) -> Res<Place> {
    let mut p = playing();
    if let Some(p) = &*p {
        return Err(fail("Já há um jogo aberto pela biblioteca:", "A game opened from the library is still running:").with(&p.name));
    }
    *leaving() = false;
    *p = Some(Playing { id: g.id.clone(), name: g.name.clone(), dir: g.root(), count: Count::default(), waiting: true });
    Ok(Place(()))
}

/// Opens the game and stays until it closes; answers with the time played, none when it never appeared. `opened` runs once
/// it was opened, with what of the profile did not work. Runs in its own thread.
fn play(g: &Game, _place: Place, opened: impl FnOnce(Vec<Fail>)) -> Res<Duration> {
    if left() {
        return Ok(Duration::ZERO); // while OptiScaler was brought to it
    }
    let exe = Path::new(&g.exe_path);
    let bnet = (g.store == "Battle.net").then(discover::battlenet_client).flatten();
    let way = way(g, steam::exe(), discover::riot_client(Path::new(&g.install_dir)), bnet);
    if way == Way::Program && !exe.is_file() {
        return Err(fail("O programa do jogo não está mais aqui:", "The game's program is not here any more:").with(&g.exe_path));
    }
    if let Some(p) = &mut *playing() {
        p.dir = folder(g, exe);
    }
    session(g, exe, way, opened)
}

fn session(g: &Game, exe: &Path, way: Way, opened: impl FnOnce(Vec<Fail>)) -> Res<Duration> {
    revert(&record(), undo);
    let mut failed = vec![];
    let steps = g.profile().map(|p| plan(p, &g.exe_path)).unwrap_or_default();
    if !steps.is_empty() {
        write_down(&record(), steps.iter().map(|s| s.0.clone()))?;
        failed.extend(steps.iter().filter_map(|s| apply(s).err()));
    }
    let r = run(g, exe, way, failed, opened);
    if !steps.is_empty() {
        revert(&record(), undo);
    }
    r
}

/// Where its programs run from: all that the store installed, or the folder of the program.
fn folder(g: &Game, exe: &Path) -> PathBuf {
    [g.root(), g.dir()].into_iter().find(|d| d.is_dir()).unwrap_or_else(|| exe.parent().map(PathBuf::from).unwrap_or_default())
}

fn run(g: &Game, exe: &Path, way: Way, mut failed: Vec<Fail>, opened: impl FnOnce(Vec<Fail>)) -> Res<Duration> {
    let dir = folder(g, exe);
    let asked = way != Way::Program;
    let child = match way {
        Way::Program => {
            let from = Some(g.dir()).filter(|d| d.is_dir()).unwrap_or_else(|| exe.parent().map(PathBuf::from).unwrap_or_default());
            // none when the game asks for administrator: Windows asks the person, and it is found by its folder below
            dh_core::user::launch(std::process::Command::new(exe).args(split_args(&g.args)).current_dir(from))?
        }
        Way::Client(p, args) => {
            if g.store == "Battle.net" && blizzards() == 0 {
                // closed, it does not take the order: it is opened first and given the time to be ready
                dh_core::user::launch(&mut std::process::Command::new(&p))?;
                let started = Instant::now();
                while blizzards() < 5 && started.elapsed() < Duration::from_secs(30) && !left() {
                    rest(1000);
                }
                rest(5000);
                if left() {
                    return Ok(Duration::ZERO);
                }
            }
            dh_core::user::launch(std::process::Command::new(p).args(args))?;
            None
        }
        Way::Address(a) => {
            if !dh_core::sys::open_and_wait(&a) {
                return Err(fail("O Windows não abriu a loja deste jogo:", "Windows did not open the store of this game:").with(&g.store));
            }
            None
        }
    };
    let pid = child.as_ref().map(|c| c.id);
    // an anti-cheat may take a changed priority for tampering
    let high = g.profile().is_some_and(|p| p.process_priority_high) && fsx::anticheat_near(&dir).is_none();
    if let Some(pid) = pid.filter(|_| high) {
        failed.extend(raise(pid).err());
    }
    opened(failed);
    // Steam knows better than the list of processes: also while the launcher of the game, which may live elsewhere, is open
    let told = || asked && g.store == "Steam" && steam::running(&g.store_id);
    if asked {
        while !told() && alive(None, &dir).is_none() {
            if left() {
                return Ok(Duration::ZERO);
            }
            rest(1000);
        }
    }
    let since = Instant::now();
    let mut count = Count::default();
    // `Instant` goes on while the PC sleeps
    let look = |count: &mut Count| {
        count.look(playtime::awake(), since.elapsed(), fsx::now_ms());
        if let Some(p) = &mut *playing() {
            (p.count, p.waiting) = (count.clone(), false);
        }
    };
    look(&mut count);
    let session = |c: &Count| Session { game: g.id.clone(), start: c.parts[0].0, seconds: c.seconds(), parts: if c.parts.len() > 1 { c.parts.clone() } else { vec![] } };
    note(&session(&count));
    // stubs and launchers close early and leave the real game running in the same folder
    let (mut at, mut quiet, mut most, mut noted, mut pauses) = (pid, 0, patience(Duration::ZERO), since, 0);
    // Windows gives a program that is still starting its usual priority back, so it is raised once more when it is up
    let up = || Instant::now() + Duration::from_secs(3);
    let mut again = pid.filter(|_| high).map(|_| up());
    while quiet < most && !left() {
        let own = child.as_ref().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        let there = own || told() && (at.is_some() || !high);
        match if there { at } else { alive(pid, &dir).or(told().then_some(0)) } {
            None if !there => quiet += 1,
            p => {
                quiet = 0;
                look(&mut count);
                most = patience(if own { since.elapsed() } else { Duration::MAX });
                if let Some(p) = p.filter(|p| *p > 0 && at != Some(*p)) {
                    if high {
                        let _ = raise(p); // the first process already told whether this works
                        again = Some(up());
                    }
                    at = Some(p);
                }
            }
        }
        if again.is_some_and(|t| Instant::now() >= t) {
            again = None;
            let _ = at.map(raise);
        }
        if noted.elapsed() >= Duration::from_secs(60) {
            noted = Instant::now();
            note(&session(&count));
            playtime::rest(&g.name, &count, &mut pauses);
        }
        rest(if own { 500 } else { 2000 });
    }
    let s = session(&count);
    note(&s);
    if library::change(|l| { l.count(&s); Ok(()) }).is_ok() {
        let _ = std::fs::remove_file(session_file()); // otherwise the next start adds it
    }
    // zero is only for a game that never appeared
    Ok(Duration::from_secs(s.seconds).max(Duration::from_millis(1)))
}

/// How a session went, for the page that shows it.
pub enum Event {
    /// The game was opened; what of its preparation did not work.
    Opened(String, Vec<Fail>),
    /// Name, time played (none: it never appeared), and the automatic backup of its save.
    Closed(String, Res<Duration>, Res<Option<saves::Done>>),
}
/// Everything around a game that was asked to open: what DarkHub adds to it, its session and the backup of its save.
/// Returns when it closed: run in a thread.
pub fn follow(g: Game, place: Place, gpu: Gpu, tell: impl Fn(Event)) {
    let _busy = dh_core::proc::Busy::new("o acompanhamento do jogo aberto (horas, perfil e backup do save)", "following the open game (playtime, profile and save backup)");
    let mut early = vec![];
    if g.optiscaler.enabled && g.optiscaler.apply_on_launch {
        let dir = Some(PathBuf::from(g.optiscaler.target_dir.trim())).filter(|d| d.is_dir()); // it may be of before the game was moved
        let exe = Path::new(&g.exe_path);
        let r = match fsx::anticheat_near(dir.as_deref().or(exe.parent()).unwrap_or(exe)) {
            Some(a) => Err(fail("Este jogo tem anti-cheat, então o OptiScaler não é instalado sozinho:", "This game has an anti-cheat, so OptiScaler is not installed on its own:").with(a)),
            None => optiscaler::apply(exe, dir.as_deref(), &Choice::from(&g.optiscaler), gpu, true, false).map(|_| ()),
        };
        early.extend(r.err());
    }
    let r = play(&g, place, |failed| {
        early.extend(failed);
        tell(Event::Opened(g.name.clone(), early));
    });
    let s = if matches!(&r, Ok(d) if !d.is_zero()) && !CLOSING.load(Relaxed) { saves::after_game(&g.name, Path::new(&g.exe_path)) } else { Ok(None) };
    tell(Event::Closed(g.name, r, s));
}

/// Checks, 2 s apart, without any game process before the session is over. A program that closed right away only asked its
/// launcher for the game, and Steam takes a while to open.
fn patience(ran: Duration) -> u32 {
    if ran < Duration::from_secs(30) { 45 } else { 3 }
}

fn raise(pid: u32) -> Res<()> {
    unsafe {
        let h = Handle(OpenProcess(PROCESS_SET_INFORMATION, false, pid)?);
        Ok(SetPriorityClass(h.0, HIGH_PRIORITY_CLASS)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    #[test]
    fn arguments() {
        assert_eq!(split_args(r#" -w "C:\My Dir\a" -x="b c" "" "#), ["-w", r"C:\My Dir\a", "-x=b c", ""]);
        assert!(split_args("  ").is_empty());
    }
    #[test]
    fn registry_values_keep_what_was_there() {
        assert_eq!(with_fso_off(None), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE");
        assert_eq!(with_fso_off(Some("~ RUNASADMIN HIGHDPIAWARE")), "~ RUNASADMIN HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE");
        assert_eq!(with_fso_off(Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE")), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE");
        assert_eq!(with_fast_gpu(Some("AutoHDREnable=2097;GpuPreference=1;")), "AutoHDREnable=2097;GpuPreference=2;");
    }
    #[test]
    fn undo_is_kept_until_it_works() {
        let d = temp("undo");
        let f = d.join("u.json");
        let l = vec![Undo::Plan(5), Undo::Mouse([6, 10, 1])];
        std::fs::write(&f, serde_json::to_vec(&l).unwrap()).unwrap();
        assert_eq!(revert(&f, |u| if matches!(u, Undo::Plan(_)) { Err(fail("a", "b")) } else { Ok(()) }).len(), 1);
        assert_eq!(serde_json::from_slice::<Vec<Undo>>(&std::fs::read(&f).unwrap()).unwrap(), [Undo::Plan(5)]);
        // held by another program, it is not taken for empty
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _hold = std::fs::OpenOptions::new().read(true).share_mode(4).open(&f).unwrap();
            assert!(write_down(&f, [Undo::Plan(9)].into_iter()).is_err());
        }
        // the next game adds its own, and the old one is undone last
        write_down(&f, [Undo::Plan(7)].into_iter()).unwrap();
        let order = std::cell::RefCell::new(vec![]);
        assert!(revert(&f, |u| { order.borrow_mut().push(u.clone()); Ok(()) }).is_empty() && !f.exists());
        assert_eq!(*order.borrow(), [Undo::Plan(7), Undo::Plan(5)]);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn registry_round_trip_in_a_test_key() {
        let k = format!(r"Software\DarkHubNativeTest{}", std::process::id());
        let u = Undo::Reg { path: k.clone(), name: r"C:\a b\g.exe".into(), was: None, to: Some("~ X".into()) };
        apply(&(u.clone(), Some("~ X".into()))).unwrap();
        assert_eq!(reg_get(&k, r"C:\a b\g.exe").as_deref(), Some("~ X"));
        undo(&u).unwrap();
        assert_eq!(reg_get(&k, r"C:\a b\g.exe"), None);
        undo(&u).unwrap(); // already gone is fine
        // changed by the person while the game was open: it stays as they left it
        reg_put(&k, r"C:\a b\g.exe", Some("~ RUNASADMIN")).unwrap();
        undo(&u).unwrap();
        assert_eq!(reg_get(&k, r"C:\a b\g.exe").as_deref(), Some("~ RUNASADMIN"));
        // a record of an earlier version does not say what it was changed to
        undo(&serde_json::from_str(&format!(r#"{{"Reg":{{"path":{},"name":"C:\\a b\\g.exe","was":null}}}}"#, serde_json::to_string(&k).unwrap())).unwrap()).unwrap();
        assert_eq!(reg_get(&k, r"C:\a b\g.exe"), None);
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&k).unwrap();
    }
    #[test]
    fn a_stub_gets_time_for_its_launcher() {
        assert!(patience(Duration::from_secs(2)) * 2 >= 60);
        assert_eq!(patience(Duration::from_secs(3600)), 3);
    }
    #[test]
    fn a_game_that_was_left_is_not_waited_for() {
        let _one = crate::testing::ONE_GAME.lock().unwrap_or_else(|e| e.into_inner());
        let g = Game::from_exe("G", Path::new(r"C:\none\g.exe"));
        let place = claim(&g).unwrap();
        assert!(!left() && claim(&g).is_err());
        let t = Instant::now();
        let other = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            leave();
        });
        rest(20_000);
        assert!(left() && t.elapsed() < Duration::from_secs(10));
        // it was not opened yet: it does not open, and its place is free
        assert!(play(&g, place, |_| panic!("opened")).unwrap().is_zero() && now().is_none());
        other.join().unwrap();
        end();
        drop(claim(&g).unwrap());
        assert!(!left() && now().is_none());
    }
    #[test]
    fn each_store_opens_its_games() {
        let g = |store: &str, id: &str, args: &str| Game { store: store.into(), store_id: id.into(), by_store: true, args: args.into(), ..Game::from_exe("G", Path::new(r"C:\g.exe")) };
        let to = |g: &Game| way(g, Some(r"C:\Steam\steam.exe".into()), Some(r"C:\Riot\RiotClientServices.exe".into()), Some(r"C:\Bnet\Battle.net.exe".into()));
        assert_eq!(to(&g("Steam", "620", " ")), Way::Address("steam://rungameid/620".into()));
        assert_eq!(to(&g("Steam", "620", r#"-w "a b""#)), Way::Client(r"C:\Steam\steam.exe".into(), ["-applaunch", "620", "-w", "a b"].map(String::from).to_vec()));
        assert_eq!(to(&g("Epic", "ns:item:App Name", "")), Way::Address("com.epicgames.launcher://apps/ns%3Aitem%3AApp%20Name?action=launch&silent=true".into()));
        assert_eq!(to(&g("Riot", "valorant.live", "")), Way::Client(r"C:\Riot\RiotClientServices.exe".into(), ["--launch-product=valorant", "--launch-patchline=live"].map(String::from).to_vec()));
        assert_eq!(to(&g("Ubisoft", "1803", "-w")), Way::Address("uplay://launch/1803/0".into()));
        assert_eq!(to(&g("Battle.net", "fenris", "-w")), Way::Client(r"C:\Bnet\Battle.net.exe".into(), vec!["--exec=launch Fen".into()]));
        for x in [g("EA", "Origin.OFR.50.1", ""), g("Ubisoft", "1/../x", ""), g("Battle.net", "wow_classic", "")] {
            assert_eq!(to(&x), Way::Program);
        }
        assert_eq!(way(&g("Battle.net", "fenris", ""), None, None, None), Way::Program);
        // as they always opened: games of before, GOG and Xbox, a strange id, and a store that is not here any more
        for x in [Game { by_store: false, ..g("Steam", "620", "") }, g("GOG", "1", ""), g("", "", ""), g("Steam", "620&x", "")] {
            assert_eq!(to(&x), Way::Program);
        }
        assert_eq!([way(&g("Steam", "620", ""), None, None, None), way(&g("Riot", "valorant.live", ""), None, None, None)], [Way::Program, Way::Program]);
    }
    #[test]
    fn the_time_of_a_session_that_was_cut() {
        let d = temp("session");
        let f = d.join("session.json");
        let s = Session { game: "g1".into(), start: 5, seconds: 60, ..Default::default() };
        let write = || std::fs::write(&f, serde_json::to_vec(&s).unwrap()).unwrap();
        write();
        count(&f, |_| Err(fail("a", "b")));
        assert!(f.is_file(), "the library could not be written: tried again at the next start");
        let mut got = None;
        count(&f, |s| { got = Some(s.clone()); Ok(()) });
        assert!(got.as_ref() == Some(&s) && !f.exists());
        // cut in the middle of writing
        std::fs::write(&f, b"{\"game\":").unwrap();
        count(&f, |_| panic!("nothing to count"));
        assert!(!f.exists());
        count(&f, |_| panic!("no file"));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_plan_only_reads() {
        assert!(active_plan().is_ok() && mouse().is_some());
        assert!(plan(&Profile::default(), "x").is_empty());
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_profile_and_playing_time() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("dhplay");
        let e = exe.display().to_string();
        set_plan(&GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e)).unwrap(); // Balanced
        set_mouse([6, 10, 1]).unwrap();
        reg_put(LAYERS, &e, Some("~ HIGHDPIAWARE")).unwrap();
        // the same values, read by other programs
        let look = || {
            let q = dh_core::proc::ps_quote(&e);
            let s = dh_core::proc::ps(&format!(r"$p = (Get-Process dhplay -EA 0).PriorityClass
((powercfg /getactivescheme), (Get-ItemProperty 'HKCU:\{LAYERS}' -EA 0).{q}, (Get-ItemProperty 'HKCU:\{GPU_PREF}' -EA 0).{q}, $p) -join '|'"), Duration::from_secs(60)).unwrap();
            s.trim().split('|').map(String::from).chain([format!("{:?}", mouse())]).collect::<Vec<_>>()
        };
        let p = Profile { id: "p".into(), name: "p".into(), power_plan_high: true, process_priority_high: true, disable_fullscreen_optimizations: true, gpu_high_performance: true, disable_mouse_acceleration: true };
        let g = Game { args: r#"40 "C:\dh\game a.txt""#.into(), profiles: vec![p], default_profile_id: "p".into(), ..Game::from_exe("DH Play", &exe) };
        let id = library::change(|l| l.upsert(g)).unwrap();
        let g = library::all().get(&id).unwrap().clone();
        revert(&record(), undo); // what a run cut in the middle left
        let before = look();
        let (g2, failed) = (g.clone(), std::sync::Arc::new(Mutex::new(None)));
        let f2 = failed.clone();
        let place = claim(&g).unwrap();
        let h = std::thread::spawn(move || play(&g2, place, |f| *f2.lock().unwrap() = Some(f)));
        std::thread::sleep(Duration::from_secs(3));
        let during = look();
        assert!(now().is_some_and(|p| !p.waiting) && claim(&g).is_err(), "a second game must be refused");
        let took = h.join().unwrap().unwrap();
        let after = look();
        println!("before {before:#?}\nduring {during:#?}\nplayed {took:?}\nfailed {:?}", failed.lock().unwrap().as_ref().map(Vec::len));
        assert_eq!(before, after);
        assert!(before.iter().zip(&during).all(|(a, b)| a != b) && during[3] == "High");
        let s = library::all().get(&id).unwrap().clone();
        assert!(s.play_count == g.play_count + 1 && s.playtime_seconds - g.playtime_seconds == took.as_secs());
        // and the day of the "Playing time" view has it too
        let kept: Vec<_> = library::all().sessions.iter().filter(|x| x.game == id).cloned().collect();
        assert!(kept.iter().map(|x| x.seconds).sum::<u64>() == took.as_secs() && !kept.is_empty(), "{kept:?}");
        // the game writes its arguments when it opens and a line per second until it closes
        let at = |f: &str| std::fs::metadata(f).unwrap().modified().unwrap();
        let real = at(r"C:\dh\game a.txt").duration_since(at(r"C:\dh\game-args.txt")).unwrap();
        println!("the game itself says {real:?}");
        assert!(took.abs_diff(real) < Duration::from_secs(4));
        assert!(std::path::Path::new(r"C:\dh\game a.txt").is_file() && !record().exists() && now().is_none());
        reg_put(LAYERS, &e, None).unwrap();
        library::change(|l| { l.games.retain(|x| x.id != id); l.sessions.retain(|x| x.game != id); Ok(()) }).unwrap();
    }
}
