//! The overlay over a real window, seen from outside: what Windows says is in front, under the mouse and on the screen.
//! Only in the test VM, and one at a time: the shortcuts and the trace belong to the whole computer.
use super::*;
use crate::testing::test_game;
use std::process::Command;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const HUD: &str = "DarkHub Overlay";
const PANEL: &str = "DarkHub Overlay Panel";

/// The window with this title, also when nobody can see it.
fn window(title: &str) -> Option<HWND> {
    unsafe { FindWindowW(w!("DarkHubGlass"), &HSTRING::from(title)) }.ok()
}
fn seen(title: &str) -> Option<HWND> {
    window(title).filter(|w| unsafe { IsWindowVisible(*w) }.as_bool())
}
fn rect(w: HWND) -> [i32; 4] {
    let mut r = RECT::default();
    unsafe { GetWindowRect(w, &mut r) }.unwrap();
    [r.left, r.top, r.right, r.bottom]
}
fn front() -> HWND {
    unsafe { GetForegroundWindow() }
}
/// Waits for it, and says how long it took.
fn soon(what: &str, most: f64, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed().as_secs_f64() < most, "NOT in {most} s: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("{:5.2} s  {what}", t.elapsed().as_secs_f64());
}
/// It is so all this time.
fn always(what: &str, secs: f64, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed().as_secs_f64() < secs {
        assert!(ok(), "not any more after {:.2} s: {what}", t.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("{secs:5.2} s  all the time: {what}");
}
fn click(at: [i32; 2]) {
    unsafe {
        SetCursorPos(at[0], at[1]).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        std::thread::sleep(Duration::from_millis(40));
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
}
fn press(keys: &[VIRTUAL_KEY]) {
    let key = |k: &VIRTUAL_KEY, up| {
        unsafe { keybd_event(k.0 as u8, 0, up, 0) };
        std::thread::sleep(Duration::from_millis(15));
    };
    keys.iter().for_each(|k| key(k, KEYBD_EVENT_FLAGS(0)));
    keys.iter().rev().for_each(|k| key(k, KEYEVENTF_KEYUP));
}
const SHOW: [VIRTUAL_KEY; 3] = [VK_CONTROL, VK_SHIFT, VK_F9];
const ADJUST: [VIRTUAL_KEY; 3] = [VK_CONTROL, VK_SHIFT, VK_F10];

/// A DarkHub with nothing but the overlay. It ends with the test, also with one that fails.
struct Lab(Arc<Engine>);
impl Lab {
    fn new(f: impl FnOnce(&mut Config)) -> Self {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let (e, mut c) = (Arc::new(Engine::default()), Config::default().checked());
        c.settings.on = true;
        f(&mut c);
        e.reading.store(true, Relaxed);
        *held(&e.config) = Some(Arc::new(c));
        e.start(&egui::Context::default());
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(e.view().keys[0], None, "another program has the shortcut: close DarkHub in the VM first");
        Self(e)
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        self.0.quit();
    }
}
/// The lab's game, in front. It also ends with the test.
struct Game(Child, HWND);
impl Game {
    fn new(exe: &Path, args: &[&str]) -> Self {
        let mut g = Self(Command::new(exe).args(args).spawn().unwrap(), HWND::default());
        soon("the program is in front", 15.0, || {
            g.1 = front();
            owner(g.1) == g.0.id()
        });
        g
    }
    fn middle(&self) -> [i32; 2] {
        let r = rect(self.1);
        [(r[0] + r[2]) / 2, (r[1] + r[3]) / 2]
    }
    /// Back in front, as somebody who plays does it.
    fn play(&self) {
        if unsafe { IsIconic(self.1) }.as_bool() {
            let _ = unsafe { ShowWindow(self.1, SW_RESTORE) };
        }
        click(self.middle());
        soon("the game is in front again", 3.0, || front() == self.1);
    }
}
impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
/// The whole screen of another desktop, as when it is locked or when Windows asks for permission.
struct Elsewhere([isize; 2]);
#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(name: windows::core::PCWSTR, device: *const u16, mode: *const u8, flags: u32, access: u32, security: *const u8) -> isize;
    fn OpenInputDesktop(flags: u32, inherit: BOOL, access: u32) -> isize;
    fn SwitchDesktop(d: isize) -> BOOL;
    fn CloseDesktop(d: isize) -> BOOL;
}
impl Elsewhere {
    fn new() -> Self {
        unsafe {
            let all = 0x1000_0000;
            let s = Self([OpenInputDesktop(0, false.into(), 0x100), CreateDesktopW(w!("DarkHubTest"), std::ptr::null(), std::ptr::null(), 0, all, std::ptr::null())]);
            assert!(s.0.iter().all(|d| *d != 0) && SwitchDesktop(s.0[1]).as_bool());
            s
        }
    }
}
impl Drop for Elsewhere {
    fn drop(&mut self) {
        unsafe {
            let _ = SwitchDesktop(self.0[0]);
            self.0.iter().for_each(|d| _ = CloseDesktop(*d));
        }
    }
}
/// Clicks that the lab's game got: it writes them once per second.
fn clicks() -> u32 {
    let s = std::fs::read_to_string(r"C:\dh\game.txt").unwrap_or_default();
    s.lines().last().and_then(|l| l.split("clicks=").nth(1)?.trim().parse().ok()).unwrap_or(0)
}
fn measuring() -> bool {
    fsx::processes().iter().any(|p| p.2.starts_with("PresentMon"))
}
fn trace() -> bool {
    dh_core::proc::ps("logman query -ets", Duration::from_secs(30)).unwrap().contains(TRACE)
}

/// Everything that takes it off the screen, one after the other; and while it is there, the game does not know.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_never_in_the_way() {
    dh_core::sys::only_in_vm();
    let (lab, exe) = (Lab::new(|_| {}), test_game("dhover"));
    let e = &lab.0;
    always("nothing over the desktop with no game", 2.0, || window(HUD).is_none());
    let game = Game::new(&exe, &["600"]);
    soon("the overlay is over the game", 30.0, || seen(HUD).is_some());
    soon("with its numbers", 120.0, || e.view().now.frames.is_some());

    let hud = seen(HUD).unwrap();
    always("the game stays in front, with the keyboard", 7.0, || front() == game.1 && seen(HUD) == Some(hud));
    let (r, g) = (rect(hud), rect(game.1));
    assert!(r[0] >= g[0] && r[1] >= g[1] && r[2] <= g[2] && r[3] <= g[3], "{r:?} in {g:?}");
    let on_it = [(r[0] + r[2]) / 2, (r[1] + r[3]) / 2];
    assert_eq!(unsafe { WindowFromPoint(POINT { x: on_it[0], y: on_it[1] }) }, game.1, "the mouse goes through it");
    let before = clicks();
    click(on_it);
    soon("a click on the overlay is a click on the game", 4.0, || clicks() == before + 1);
    assert!(front() == game.1 && seen(HUD).is_some());

    let gone = |why: &str, most: f64| soon(&format!("gone: {why}"), most, || seen(HUD).is_none());
    let back = |why: &str| soon(&format!("back: {why}"), 3.0, || seen(HUD).is_some());
    press(&SHOW);
    gone("the shortcut", 1.0);
    always("it stays away", 2.0, || seen(HUD).is_none() && e.view().phase == Phase::Hidden);
    press(&SHOW);
    back("the shortcut");
    e.send(Order::Hide(true));
    gone("the button", 1.0);
    e.send(Order::Hide(false));
    back("the button");

    let _ = unsafe { ShowWindow(game.1, SW_MINIMIZE) };
    gone("the game was minimised", 1.0);
    game.play();
    back("the game was restored");
    let other = Game::new(Path::new(r"C:\dh\testgame.exe"), &["600", r"C:\dh\other.txt"]);
    gone("another program is over the game", 1.0);
    always("it stays away", 2.0, || seen(HUD).is_none());
    drop(other);
    game.play();
    back("the other program closed");
    press(&[VK_LWIN, VK_D]);
    gone("the desktop was asked for", 1.5);
    always("the desktop is clean", 2.0, || seen(HUD).is_none());
    press(&[VK_LWIN, VK_D]);
    std::thread::sleep(Duration::from_secs(1));
    game.play();
    back("the game is there again");
    let away = Elsewhere::new();
    gone("the screen was locked, or Windows asks something", 1.5);
    drop(away);
    game.play();
    back("the screen is there again");

    press(&ADJUST);
    soon("the panel is there, with the keyboard", 2.0, || seen(PANEL).is_some_and(|p| p == front()));
    assert!(seen(HUD).is_some(), "what it changes can be seen");
    press(&[VK_ESCAPE]);
    soon("Esc closes it, and the game has the keyboard", 1.5, || window(PANEL).is_none() && front() == game.1);
    std::thread::sleep(Duration::from_millis(400)); // no person is faster than the end of its thread
    press(&ADJUST);
    soon("the panel is there again", 2.0, || seen(PANEL).is_some_and(|p| p == front()));
    let g = rect(game.1);
    // beside the panel, which is over the middle of the game
    click([g[0] + 40, g[3] - 40]);
    soon("a click on the game closes it", 1.5, || window(PANEL).is_none() && front() == game.1);
    assert!(seen(HUD).is_some());

    e.send(Order::Break);
    gone("an error inside of the overlay", 1.0);
    soon("back: it starts again by itself", 30.0, || seen(HUD).is_some() && e.view().now.frames.is_some());
    e.change(|c| c.settings.on = false);
    gone("the switch", 1.0);
    soon("its window and its meter do not stay", 4.0, || window(HUD).is_none() && !measuring());
    e.change(|c| c.settings.on = true);
    soon("back: the switch", 15.0, || seen(HUD).is_some());

    drop(game);
    gone("the game closed", 1.5);
    soon("its window does not stay", 3.0, || window(HUD).is_none());
    let game = Game::new(&exe, &["600"]);
    soon("back: another game", 30.0, || seen(HUD).is_some() && e.view().now.frames.is_some());
    let t = Instant::now();
    drop(lab);
    println!("{:5.2} s  DarkHub closed", t.elapsed().as_secs_f64());
    assert!(window(HUD).is_none() && !measuring() && !trace() && front() == game.1);
}
/// The sample ends by itself, and before that with its shortcut and with its X.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_the_sample_ends() {
    dh_core::sys::only_in_vm();
    let lab = Lab::new(|c| c.settings.on = false);
    let e = &lab.0;
    unsafe { SetCursorPos(1000, 700) }.unwrap();
    let before = front();
    let t = Instant::now();
    e.send(Order::Preview(6.0));
    soon("the sample is there", 2.0, || seen(HUD).is_some());
    always("it takes no keyboard", 4.0, || front() == before && seen(HUD).is_some());
    soon("it ends by itself", 5.0, || window(HUD).is_none());
    assert!(t.elapsed().as_secs_f64() > 5.5 && e.view().phase == Phase::Off);
    for how in ["the shortcut", "its X"] {
        e.send(Order::Preview(60.0));
        soon("the sample is there again", 2.0, || seen(HUD).is_some());
        std::thread::sleep(Duration::from_millis(600));
        if how == "its X" {
            // at the end of the line under the numbers
            let r = rect(seen(HUD).unwrap());
            click([r[2] - 25, r[3] - 15]);
        } else {
            press(&SHOW);
        }
        soon(&format!("gone: {how}"), 1.0, || seen(HUD).is_none());
    }
    // with DarkHub closing in the middle of it
    e.send(Order::Preview(60.0));
    soon("the sample is there again", 2.0, || seen(HUD).is_some());
    drop(lab);
    assert!(window(HUD).is_none());
}
/// What the thread of DarkHub's window asks in every frame, with the overlay working and its settings changing.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_nobody_waits_for_it() {
    dh_core::sys::only_in_vm();
    let (lab, exe) = (Lab::new(|c| c.settings.log_folder = r"C:\dh\ovl-log".into()), test_game("dhover"));
    let e = &lab.0;
    let _game = Game::new(&exe, &["600"]);
    soon("measuring", 120.0, || seen(HUD).is_some() && e.view().now.frames.is_some());
    let (t, words, mut waits) = (Instant::now(), I18n::new(dh_core::i18n::Lang::Pt), vec![]);
    while t.elapsed() < Duration::from_secs(20) {
        let at = Instant::now();
        e.watch(&words);
        let _ = (e.view(), e.config(), e.past(), e.on());
        if waits.len() % 40 == 0 {
            e.change(|c| c.settings.hint = !c.settings.hint);
        }
        waits.push(at.elapsed().as_micros());
        std::thread::sleep(Duration::from_millis(4));
    }
    waits.sort_unstable();
    let at = |of: usize| waits[(waits.len() - 1) * of / 1000];
    println!("{} times, in millionths of a second: half under {}, 99 % under {}, the longest {}", waits.len(), at(500), at(990), at(1000));
    // a frame of a monitor of 60 Hz is 16700; the longest may be another program that had the processor
    assert!(at(990) < 2000);
}
/// The screen gets another size while the overlay is in its last corner.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_another_resolution() {
    dh_core::sys::only_in_vm();
    let size = |m: &DEVMODEW| [m.dmPelsWidth as i32, m.dmPelsHeight as i32];
    let new = || DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    let mut now = new();
    unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut now) }.unwrap();
    let modes = (0..).map_while(|i| {
        let mut m = new();
        unsafe { EnumDisplaySettingsW(None, ENUM_DISPLAY_SETTINGS_MODE(i), &mut m) }.as_bool().then_some(m)
    });
    // a smaller one: what was in the corner would be outside
    let Some(small) = modes.filter(|m| size(m)[0] < size(&now)[0] && size(m)[1] <= size(&now)[1] && size(m)[1] >= 600 && m.dmBitsPerPel == now.dmBitsPerPel).max_by_key(|m| size(m)) else {
        return println!("NOT TESTED: this screen only has {:?}", size(&now));
    };
    /// The screen as it was, also after a failure.
    struct Before;
    impl Drop for Before {
        fn drop(&mut self) {
            unsafe { ChangeDisplaySettingsW(None, CDS_TYPE(0)) };
        }
    }
    let lab = Lab::new(|c| {
        c.settings.monitor = "primary".into();
        c.set_corner("br");
    });
    let game = Game::new(&test_game("dhover"), &["600"]);
    let corner = |m: &DEVMODEW| seen(HUD).map(rect).is_some_and(|r| (0..2).all(|a| (size(m)[a] - 40..=size(m)[a]).contains(&r[a + 2])));
    soon("in its corner", 120.0, || lab.0.view().now.frames.is_some() && corner(&now));
    let before = Before;
    assert_eq!(unsafe { ChangeDisplaySettingsW(Some(&small), CDS_TYPE(0)) }, DISP_CHANGE_SUCCESSFUL);
    game.play();
    soon(&format!("in the corner of {:?}", size(&small)), 1.5, || corner(&small));
    drop(before);
    game.play();
    soon(&format!("in the corner of {:?}", size(&now)), 1.5, || corner(&now));
}
/// Windows stops DarkHub in the middle of a game: nothing of it stays, and the next one works.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_a_killed_darkhub_leaves_nothing() {
    dh_core::sys::only_in_vm();
    let game = Game::new(&test_game("dhover"), &["600"]);
    let first = Command::new(std::env::current_exe().unwrap()).args(["--exact", "overlay::vm::vm_child", "--ignored"]).env("DH_CHILD", "1").stdout(Stdio::null()).spawn().unwrap();
    let mut first = Game(first, HWND::default());
    soon("the overlay of the first DarkHub", 60.0, || seen(HUD).is_some());
    soon("its meter", 120.0, measuring);
    std::thread::sleep(Duration::from_secs(3));
    first.0.kill().unwrap();
    soon("nothing of it is on the screen", 1.0, || window(HUD).is_none());
    soon("its meter is gone too", 3.0, || !measuring());
    println!("the trace that Windows kept: {}", trace());
    game.play();
    let lab = Lab::new(|_| {});
    soon("the next DarkHub measures", 60.0, || seen(HUD).is_some() && lab.0.view().now.frames.is_some());
    drop(lab);
    assert!(window(HUD).is_none() && !trace());
}
/// The DarkHub that the test above stops. By itself it does nothing.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_child() {
    dh_core::sys::only_in_vm();
    if std::env::var_os("DH_CHILD").is_some() {
        let _lab = Lab::new(|_| {});
        std::thread::sleep(Duration::from_secs(300));
    }
}
