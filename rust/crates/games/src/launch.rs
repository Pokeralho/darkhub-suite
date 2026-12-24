//! Opens a game, counts its time, applies the profile while it runs and undoes it when it closes. What was changed is
//! written to disk before changing, so an interrupted session is undone the next time DarkHub opens.
use crate::fsx::{self, Handle, Res, fail};
use crate::library::{self, Game, Profile};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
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
    Reg { path: String, name: String, was: Option<String> },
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
                v.push((Undo::Reg { path: path.into(), name: exe.into(), was }, Some(to)));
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
fn undo(u: &Undo) -> Res<()> {
    match u {
        Undo::Plan(g) => set_plan(&GUID::from_u128(*g)),
        Undo::Reg { path, name, was } => Ok(reg_put(path, name, was.as_deref())?),
        Undo::Mouse(m) => set_mouse(*m),
    }
}

fn record() -> PathBuf {
    settings::data_dir().join("launch-undo.json")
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
/// Changes left by a session that did not end normally.
pub fn revert_leftovers() {
    if now().is_none() {
        revert(&record(), undo);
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
    pub name: String,
    pub since: Instant,
}
static PLAYING: Mutex<Option<Playing>> = Mutex::new(None);
pub fn now() -> Option<Playing> {
    PLAYING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn set_playing(p: Option<Playing>) {
    *PLAYING.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

static LEAVE: AtomicBool = AtomicBool::new(false);
/// Stops following the open game: its time so far counts and the profile is undone. The game stays open.
pub fn leave() {
    LEAVE.store(true, Relaxed);
}
/// The last game was left open by `leave`.
pub fn left() -> bool {
    LEAVE.load(Relaxed)
}

/// Game processes: the one opened and what it opened, inside the game's folder (launch stubs close right away).
fn alive(root: u32, dir: &Path) -> Option<u32> {
    let all = fsx::processes();
    if all.iter().any(|p| p.0 == root) {
        return Some(root);
    }
    all.iter().find(|p| fsx::process_path(p.0).is_some_and(|x| fsx::inside(&x, dir))).map(|p| p.0)
}

/// Opens the game and stays until it closes. `opened` runs once it is open, with what of the profile did not work.
/// Runs in its own thread.
pub fn play(g: &Game, opened: impl FnOnce(Vec<fsx::Fail>)) -> Res<Duration> {
    let exe = Path::new(&g.exe_path);
    if !exe.is_file() {
        return Err(fail("O executável não existe mais:", "The program no longer exists:").with(&g.exe_path));
    }
    {
        let mut p = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = &*p {
            return Err(fail("Já há um jogo aberto pela biblioteca:", "A game opened from the library is still running:").with(&p.name));
        }
        LEAVE.store(false, Relaxed);
        *p = Some(Playing { name: g.name.clone(), since: Instant::now() });
    }
    let r = session(g, exe, opened);
    set_playing(None);
    r
}

fn session(g: &Game, exe: &Path, opened: impl FnOnce(Vec<fsx::Fail>)) -> Res<Duration> {
    revert(&record(), undo);
    let mut failed = vec![];
    let steps = g.profile().map(|p| plan(p, &g.exe_path)).unwrap_or_default();
    if !steps.is_empty() {
        settings::write_atomic(&record(), &serde_json::to_vec(&steps.iter().map(|s| &s.0).collect::<Vec<_>>()).map_err(|e| e.to_string())?)?;
        failed.extend(steps.iter().filter_map(|s| apply(s).err()));
    }
    let r = run(g, exe, failed, opened);
    if !steps.is_empty() {
        revert(&record(), undo);
    }
    r
}

fn run(g: &Game, exe: &Path, mut failed: Vec<fsx::Fail>, opened: impl FnOnce(Vec<fsx::Fail>)) -> Res<Duration> {
    let dir = Some(g.dir()).filter(|d| d.is_dir()).unwrap_or_else(|| exe.parent().map(PathBuf::from).unwrap_or_default());
    let mut child = match std::process::Command::new(exe).args(split_args(&g.args)).current_dir(&dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        Ok(c) => c,
        Err(e) if e.raw_os_error() == Some(740) => return Err(fail("Este jogo pede administrador. Reabra o DarkHub como administrador ou abra o jogo pelo launcher.", "This game asks for administrator. Reopen DarkHub as administrator or open the game from its launcher.")),
        Err(e) => return Err(e.into()),
    };
    let pid = child.id();
    let since = Instant::now();
    let high = g.profile().is_some_and(|p| p.process_priority_high);
    if high {
        failed.extend(raise(pid).err());
    }
    let started = fsx::now_ms();
    // the game is already open: not writing this is no reason to undo its profile
    failed.extend(library::change(|l| {
        if let Some(x) = l.games.iter_mut().find(|x| x.id == g.id) {
            x.play_count += 1;
            x.last_played_at = started;
        }
        Ok(())
    }).err());
    opened(failed);
    while !left() && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(500));
    }
    // stubs and launchers close early and leave the real game running in the same folder
    let (mut at, mut quiet, mut last) = (pid, 0, Instant::now());
    let mut most = patience(since.elapsed());
    while quiet < most && !left() {
        std::thread::sleep(Duration::from_secs(2));
        match alive(pid, &dir) {
            Some(p) => {
                (quiet, last, most) = (0, Instant::now(), patience(Duration::MAX));
                if p != at && high {
                    let _ = raise(p); // the first process already told whether this works
                }
                at = p;
            }
            None => quiet += 1,
        }
    }
    let played = last - since;
    library::change(|l| {
        if let Some(x) = l.games.iter_mut().find(|x| x.id == g.id) {
            x.playtime_seconds += played.as_secs();
        }
        Ok(())
    })?;
    Ok(played)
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
        assert!(revert(&f, |_| Ok(())).is_empty() && !f.exists());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn registry_round_trip_in_a_test_key() {
        let k = format!(r"Software\DarkHubNativeTest{}", std::process::id());
        let u = Undo::Reg { path: k.clone(), name: r"C:\a b\g.exe".into(), was: None };
        apply(&(u.clone(), Some("~ X".into()))).unwrap();
        assert_eq!(reg_get(&k, r"C:\a b\g.exe").as_deref(), Some("~ X"));
        undo(&u).unwrap();
        assert_eq!(reg_get(&k, r"C:\a b\g.exe"), None);
        undo(&u).unwrap(); // already gone is fine
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&k).unwrap();
    }
    #[test]
    fn a_stub_gets_time_for_its_launcher() {
        assert!(patience(Duration::from_secs(2)) * 2 >= 60);
        assert_eq!(patience(Duration::from_secs(3600)), 3);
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
        let h = std::thread::spawn(move || play(&g2, |f| *f2.lock().unwrap() = Some(f)));
        std::thread::sleep(Duration::from_secs(3));
        let during = look();
        assert!(now().is_some() && play(&g, |_| {}).is_err(), "a second game must be refused");
        let took = h.join().unwrap().unwrap();
        let after = look();
        println!("before {before:#?}\nduring {during:#?}\nplayed {took:?}\nfailed {:?}", failed.lock().unwrap().as_ref().map(Vec::len));
        assert_eq!(before, after);
        assert!(before.iter().zip(&during).all(|(a, b)| a != b) && during[3] == "High");
        let s = library::all().get(&id).unwrap().clone();
        assert!(s.play_count == g.play_count + 1 && s.playtime_seconds - g.playtime_seconds == took.as_secs());
        // the game writes its arguments when it opens and a line per second until it closes
        let at = |f: &str| std::fs::metadata(f).unwrap().modified().unwrap();
        let real = at(r"C:\dh\game a.txt").duration_since(at(r"C:\dh\game-args.txt")).unwrap();
        println!("the game itself says {real:?}");
        assert!(took.abs_diff(real) < Duration::from_secs(4));
        assert!(std::path::Path::new(r"C:\dh\game a.txt").is_file() && !record().exists() && now().is_none());
        reg_put(LAYERS, &e, None).unwrap();
        library::change(|l| { l.games.retain(|x| x.id != id); Ok(()) }).unwrap();
    }
}
