//! The guard: a program without a window that anybody sees, always there while the desktop is on. It looks at the PC once
//! a second, decides (`desk_model::rules`), keeps the scene alive or away, and gives Windows back when it is turned off.
use crate::look::{self, Root};
use crate::scene::DESK_GONE;
use crate::win::{self, Games, Monitor};
use crate::{Home, R, Theme, bake, dress, picture, shell, taskbar};
use desk_model::files::{self, Check, Config, Mode, Pace, Power, Report, Show, State, Why};
use desk_model::rules::{self, Falls, Now, Steady};
use desk_model::shell::Layout;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::JobObjects::AssignProcessToJobObject;
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CreateMutexW, NORMAL_PRIORITY_CLASS, ResetEvent, SetEvent, WaitForSingleObject};
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_SHIFT, RegisterHotKey, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Short work of another program: what was asked, and what it says.
struct Work {
    args: Vec<String>,
    kid: Child,
    said: Receiver<(bool, String)>,
    last: String,
    error: String,
}
/// The scene or the shell, and the last thing it said. That is heard all the time and never waited for: what it opened keeps
/// the same way out, and a guard that waits for its end stands still for as long as that lives, with no bar on the PC.
struct Kid(Child, Arc<Mutex<String>>);
impl Kid {
    fn new(mut c: Child) -> Self {
        let last = Arc::new(Mutex::new(String::new()));
        if let Some(e) = c.stderr.take() {
            let last = last.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(e).split(b'\n').map_while(std::result::Result::ok) {
                    let l = String::from_utf8_lossy(&l).trim().chars().take(400).collect::<String>();
                    if !l.is_empty() && let Ok(mut s) = last.lock() {
                        *s = l;
                    }
                }
            });
        }
        Self(c, last)
    }
    fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
    /// Why it ended.
    fn why(&self, code: ExitStatus) -> String {
        for _ in 0..10 {
            if let Some(s) = self.1.lock().ok().filter(|s| !s.is_empty()) {
                return s.clone();
            }
            std::thread::sleep(Duration::from_millis(5)); // it may still be on the way
        }
        format!("{:#x}", code.code().unwrap_or(-1))
    }
}
/// The last falls of the scene and of the shell, with their hour: the notice on the page goes away, and who helps later still
/// has something to read. Each start adds nothing; only a fall does.
const FELL: &str = "fell.log";
fn note(home: &Home, what: &str) {
    const MOST: usize = 200;
    let f = home.dir().join(FELL);
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let old = std::fs::read_to_string(&f).unwrap_or_default();
    let what: String = what.chars().filter(|c| !c.is_control()).take(400).collect();
    let mut l: Vec<&str> = old.lines().collect();
    let new = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} {} {what}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, env!("CARGO_PKG_VERSION"));
    l.push(&new);
    let _ = std::fs::create_dir_all(home.dir());
    let _ = std::fs::write(f, l[l.len().saturating_sub(MOST)..].join("\n") + "\n");
}
struct Guard {
    window: HWND,
    home: Home,
    config: Config,
    theme: R<Theme>,
    state: State,
    written: State,
    games: Games,
    steady: Steady,
    falls: Falls,
    /// The desktop was made again: once is Explorer starting, many times is something to go slow with.
    gone: Falls,
    born: Instant,
    scene: Option<(Kid, String)>,
    /// The one before, until the new one is over it.
    past: Option<(Kid, Instant)>,
    /// Bars, dock and widgets, what they were opened with, whether they know of the game, and what they look like.
    shell: Option<(Kid, String, bool, String)>,
    shell_falls: Falls,
    shell_wait: Option<Instant>,
    /// Since when its window does not answer.
    hung: Option<Instant>,
    dress: dress::Dress,
    work: Option<Work>,
    /// Work that failed: not again until the person changes something.
    bad: HashSet<Vec<String>>,
    /// When to ask what the card is: at once the first time, a little later when it is known from the last one.
    card_at: Option<Instant>,
    locked: bool,
    dark: bool,
    /// The pictures that Windows has now, when to look if they are still there, and how many times that was done.
    put: Vec<PathBuf>,
    look_at: Option<Instant>,
    looked: u32,
    /// The monitors, and since when they are so: a game changes them for itself.
    screens: (Vec<[u32; 2]>, Instant),
    /// Closed while the scene sleeps.
    awake: HANDLE,
    /// Nothing starts before this: the desktop is being made again.
    wait: Option<Instant>,
    /// Everything started here ends with the guard, however it ends.
    group: HANDLE,
    /// It is ending, and nothing calls it back.
    ending: bool,
}
thread_local! {
    static GUARD: RefCell<Option<Guard>> = const { RefCell::new(None) };
    /// The person changed something while the guard was busy: the next look sees it.
    static LATE: Cell<bool> = const { Cell::new(false) };
}

pub fn run(home: Home, logon: bool) -> R<()> {
    let one = unsafe { CreateMutexW(None, true, w!("Local\\DarkHubDesk"))? };
    unsafe {
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // the one that is there may be giving Windows back: then it does not answer, and this one takes its place
            let from = Instant::now();
            loop {
                let mut said = 0;
                let there = guard().is_some_and(|h| SendMessageTimeoutW(h, WM_APP + files::RELOAD, WPARAM(0), LPARAM(0), SMTO_BLOCK, 2000, Some(&mut said)).0 != 0);
                if there && said == 1 || from.elapsed() > Duration::from_secs(60) {
                    let _ = CloseHandle(one);
                    return Ok(());
                }
                if [WAIT_OBJECT_0, WAIT_ABANDONED].contains(&WaitForSingleObject(one, 500)) {
                    break;
                }
            }
        }
    }
    let config = home.config();
    let mut state: State = files::load(&home.state()).unwrap_or_default();
    // Shift held while Windows starts: the way out when something here makes the desktop unusable
    if logon && unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } < 0 {
        // the bar of Windows may have been left out of the way for us
        if taskbar::owes(&home) && taskbar::wait(Duration::from_secs(90)) {
            taskbar::give(&home);
        }
        return Ok(());
    }
    if !config.on {
        return undo(&home);
    }
    state = State { guard: std::process::id(), report: state.report, power: state.power, scene_fell: state.scene_fell, ..Default::default() };
    let theme = home.themed(&config);
    let group = win::group()?;
    let h = win::window(w!("DarkHubDeskGuard"), WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, [0; 4], Some(heard))?;
    debug_assert_eq!(win::class_of(h), files::GUARD);
    let g = Guard {
        window: h, card_at: Some(Instant::now() + Duration::from_secs(if state.power.is_some() { 30 } else { 0 })), gone: Falls::default(), home, config, theme, written: State::default(), state, games: Games::default(), steady: Steady::default(), falls: Falls::default(), born: Instant::now(), scene: None, past: None, work: None, shell: None, shell_falls: Falls::default(), shell_wait: None, hung: None, dress: Default::default(),
        bad: HashSet::new(), locked: false, dark: false, put: vec![], look_at: None, looked: 0, screens: (vec![], Instant::now()), awake: crate::scene::awake()?, wait: None, group, ending: false,
    };
    GUARD.set(Some(g));
    win::light(true);
    unsafe {
        let _ = WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(HANDLE(h.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        // the way back when a bar of ours does something wrong: Ctrl+Alt+Shift+D
        let _ = RegisterHotKey(Some(h), 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT, u32::from(b'D'));
        // what is seen first: the settings of Windows are told to every program, and some take their time to answer
        with(Guard::tick);
        with(Guard::changed);
        with(Guard::tick);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
    if let Some(mut g) = GUARD.take() {
        g.stop_shell(false);
        g.stop_scene();
        g.dress.end();
        g.state.guard = 0;
        g.state.show = Show::Off;
        g.write();
        if !g.config.on {
            undo(&g.home)?;
        }
        // turned off and on again before the end of it: the page found this one still here and opened no other
        if !g.config.on && g.home.read().is_some_and(|c| c.on) {
            let _ = unsafe { CloseHandle(one) };
            Command::new(std::env::current_exe()?).arg("--data").arg(&g.home.data).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        }
    }
    Ok(())
}
/// Windows as it was: the settings and the picture. Each one is tried, whatever happens to the other.
fn undo(home: &Home) -> R<()> {
    taskbar::give(home);
    let _ = dress::back(home);
    let a = look::back(home, &Root(String::new()));
    let spotlight = picture::back(home)?;
    if spotlight {
        let mut s: State = files::load(&home.state()).unwrap_or_default();
        s.spotlight = true;
        files::save(&home.state(), &s)?;
    }
    a
}
fn guard() -> Option<HWND> {
    win::find(None, None, w!("DarkHubDeskGuard"))
}
/// `give-back`: for the uninstaller, and for the page when the guard is not there.
pub fn give_back(home: &Home) -> R<()> {
    for n in 0..100 {
        let Some(h) = guard() else { break };
        if n == 0 {
            unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0))? };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    undo(home)
}

/// Windows may call back while it is being asked for something: that call finds the guard busy, and the next second comes soon.
fn with(f: impl FnOnce(&mut Guard)) {
    GUARD.with(|g| {
        if let Ok(mut g) = g.try_borrow_mut() && let Some(g) = g.as_mut() {
            f(g);
        }
    });
}
unsafe extern "system" fn window(_: HWINEVENTHOOK, e: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    // most of what shows up is a part of a window
    if object == OBJID_WINDOW.0 {
        with(|g| g.dress.heard(e, h, object));
    }
}
unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_TIMER => with(Guard::tick),
        WM_WTSSESSION_CHANGE => with(|g| {
            match w.0 as u32 {
                WTS_SESSION_LOCK => g.locked = true,
                WTS_SESSION_UNLOCK => g.locked = false,
                _ => {}
            }
            g.tick();
        }),
        WM_POWERBROADCAST if w.0 as u32 == PBT_POWERSETTINGCHANGE => {
            let s = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
            if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                with(|g| {
                    g.dark = s.Data[0] == 0;
                    g.tick();
                });
            }
        }
        WM_CLOSE | WM_ENDSESSION if m == WM_CLOSE || w.0 != 0 => {
            with(|g| g.ending = true);
            unsafe { PostQuitMessage(0) }
        }
        _ if m == WM_APP + files::RELOAD => {
            let busy = GUARD.with(|g| g.try_borrow_mut().is_err());
            LATE.set(busy);
            let mut stays = busy;
            with(|g| {
                g.changed();
                stays = !g.ending;
                g.tick();
            });
            return LRESULT(isize::from(stays));
        }
        _ if m == WM_APP + files::TEST => with(|g| {
            (g.state.report, g.state.scene_fell) = (Report::default(), None);
            g.bad.clear();
            g.tick();
        }),
        _ if m == WM_APP + files::LOOK => with(Guard::tick),
        WM_HOTKEY => with(Guard::no_bars),
        _ if m == WM_APP + files::BARS => with(Guard::no_bars),
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(1)
}

impl Guard {
    /// The person changed something on the page.
    fn changed(&mut self) {
        if self.ending {
            return;
        }
        self.choices();
        if !self.config.on {
            self.ending = true;
            return unsafe { PostQuitMessage(0) };
        }
        self.theme = self.home.themed(&self.config);
        self.bad.clear();
        self.state.error.clear();
        self.falls = Falls::default();
        (self.shell_falls, self.shell_wait, self.state.shell_fell) = (Falls::default(), None, false);
        match &self.theme {
            Ok(t) => {
                if !win::high_contrast() && let Err(e) = look::sync(&self.home, &Root(String::new()), t, &self.config.look) {
                    self.state.error = e.0;
                }
                // on a disk that is not plugged in now: the copy that was made of it is not made again when it comes back
                let own = self.config.video.as_deref().map(|v| bake::own_key(v).unwrap_or_else(|_| "own-".into())).unwrap_or_default();
                bake::tidy(&self.home, &[t.key.as_str(), own.as_str()].into_iter().filter(|k| !k.is_empty()).collect::<Vec<_>>());
            }
            Err(e) => self.state.error = e.0.clone(),
        }
    }
    /// What the person chose, from the disk. Apart from `changed`, which writes in the Windows of who runs it: a test calls only this.
    fn choices(&mut self) {
        if let Some(c) = self.home.read() {
            // only something new: DarkHub calls here each time it opens
            if c != self.config {
                self.state.scene_fell = None;
            }
            self.config = c;
        }
    }
    /// The bar of Windows comes back, and stays until the person chooses ours again.
    fn no_bars(&mut self) {
        let from = self.home.read().unwrap_or_else(|| self.config.clone());
        let c = Config { bars: Layout::Windows, ..from.clone() };
        if files::change(&self.home.data, &from, &c).is_ok() {
            self.config = c;
        }
        self.tick();
    }
    /// `next`: another one opens in its place, and the bar of Windows does not show up in between.
    fn stop_shell(&mut self, next: bool) {
        if let Some((mut k, ..)) = self.shell.take() {
            let w = WPARAM(if next { shell::NEXT } else { 0 });
            let told = win::find(None, None, shell::CLASS).is_some_and(|h| unsafe { PostMessageW(Some(h), WM_CLOSE, w, LPARAM(0)) }.is_ok());
            for _ in 0..if told { 40 } else { 0 } {
                if !matches!(k.0.try_wait(), Ok(None)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            k.end();
        }
        if !next {
            taskbar::give(&self.home);
        }
        (self.state.shell, self.hung) = (0, None);
    }
    /// Bars and widgets are there, or the bar of Windows is. It does not wait for the self-test: the shell tries its own
    /// drawing before it touches the bar of Windows, and if it falls the one of Windows is back.
    fn keep_shell(&mut self, theme: Option<&Theme>, still: bool) {
        let c = &self.config;
        let want = theme.filter(|_| (c.bars != Layout::Windows || c.widgets) && !self.state.shell_fell && !win::high_contrast() && (!self.tested() || self.state.report.passed(Check::Bars)));
        let looks = want.map(|t| format!("{} {:?} {:?}", t.key, (c.bars, c.dock_hides, c.tinted, c.pace, self.state.power.is_some_and(Power::weak)), c.custom)).unwrap_or_default();
        let want = want.map(|t| format!("{:?} {:?} {:?}", t.t.id, (c.bars == Layout::Windows, c.widgets, c.icons, c.start, c.switcher, c.files, c.menu), c.projects));
        if let Some((k, ..)) = &mut self.shell {
            // asked, as `IsHungAppWindow` only knows of who leaves clicks and keys unread
            let stuck = win::find(None, None, shell::CLASS).is_some_and(|h| unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 150, None) }.0 == 0);
            let since = *self.hung.get_or_insert_with(Instant::now);
            if !stuck {
                self.hung = None;
            } else if since.elapsed() > Duration::from_secs(8) {
                k.end();
            }
            if let Ok(Some(code)) = k.0.try_wait() {
                let why = k.why(code);
                note(&self.home, &format!("shell {}, code {:#x}: {why}", if stuck { "ended by the guard, it did not answer for 8 s" } else { "ended by itself" }, code.code().unwrap_or(-1)));
                (self.shell, self.hung, self.state.shell) = (None, None, 0);
                taskbar::give(&self.home); // before anything else: nobody stays without a bar
                self.state.error = why;
                self.shell_wait = Some(Instant::now() + Duration::from_secs(2));
                self.state.shell_fell = self.shell_falls.add(self.born.elapsed().as_secs_f64());
                return;
            }
        }
        // back for a while after a fall: that is not news any more
        if self.shell.is_some() && self.shell_wait.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
            self.shell_wait = None;
            self.state.error.clear();
        }
        if self.shell.as_ref().is_some_and(|s| Some(&s.1) != want.as_ref()) {
            self.stop_shell(want.is_some());
        }
        let Some(want) = want else { return };
        if self.shell.is_none() && self.shell_wait.is_none_or(|t| Instant::now() >= t) {
            match self.start(&["shell".into(), std::process::id().to_string()], false).map(Kid::new) {
                Ok(k) => {
                    self.state.shell = k.0.id();
                    self.shell = Some((k, want, false, looks.clone()));
                }
                Err(e) => {
                    taskbar::give(&self.home);
                    self.state.error = e.0;
                    self.shell_wait = Some(Instant::now() + Duration::from_secs(30));
                }
            }
        }
        if let Some((.., old)) = &mut self.shell && *old != looks && let Some(h) = win::find(None, None, shell::CLASS) && unsafe { PostMessageW(Some(h), WM_APP + shell::LOOKS, WPARAM(0), LPARAM(0)) }.is_ok() {
            *old = looks;
        }
        if let Some((_, _, told, _)) = &mut self.shell && *told != still && let Some(h) = win::find(None, None, shell::CLASS) {
            *told = unsafe { PostMessageW(Some(h), WM_APP + shell::GAME, WPARAM(usize::from(still)), LPARAM(0)) }.map_or(*told, |()| still);
        }
    }
    /// Every part was tried on this Windows.
    fn tested(&self) -> bool {
        self.state.report.build == win::build() && self.state.report.checks.iter().any(|c| matches!(c.0, Check::Bars | Check::Draw) && !c.1 || c.0 == Check::Bars)
    }
    fn kid(&self, args: &[String]) -> R<Child> {
        self.start(args, true)
    }
    /// `with_us`: ends with the guard. The shell does not: it has a bar to give back if the guard falls.
    fn start(&self, args: &[String], with_us: bool) -> R<Child> {
        let mut c = Command::new(std::env::current_exe()?);
        let p = if with_us { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS };
        c.args(args).arg("--data").arg(&self.home.data).creation_flags((CREATE_NO_WINDOW | p).0).stdin(Stdio::null()).stderr(Stdio::piped());
        // nobody listens to what these two say there: a way out that fills up would stop them
        c.stdout(if matches!(args[0].as_str(), "scene" | "shell") { Stdio::null() } else { Stdio::piped() });
        let k = c.spawn()?;
        if with_us {
            let _ = unsafe { AssignProcessToJobObject(self.group, HANDLE(k.as_raw_handle())) };
        }
        Ok(k)
    }
    fn stop_scene(&mut self) {
        for mut k in self.scene.take().map(|s| s.0).into_iter().chain(self.past.take().map(|s| s.0)) {
            k.end();
        }
        self.state.scene = 0;
    }

    fn tick(&mut self) {
        if LATE.take() {
            self.changed();
        }
        if !self.config.on || self.ending {
            return;
        }
        let monitors = win::monitors();
        self.hear_work();
        // back on the desktop the person waits for it; anywhere else a game may only be changing its window
        let wait = if win::is_desktop(unsafe { GetForegroundWindow() }) { 1 } else { 3 };
        let game = self.steady.see(!monitors.is_empty() && self.games.playing(&monitors), wait);
        // at the start of Windows this program may be there before the desktop
        let desk = win::find(None, None, w!("Progman")).is_some();
        let away = self.locked || self.dark || monitors.is_empty() || !desk;
        if let Ok(theme) = std::mem::replace(&mut self.theme, Err("busy".into())) {
            self.keep_shell(Some(&theme), game || away);
            if let Err(e) = self.dress.sync(&self.home, Some(&theme), &self.config.frames, self.config.look.dark, game, window) {
                self.state.error = e.0;
            }
            self.decide(&theme, &monitors, game, away);
            self.theme = Ok(theme);
        } else {
            self.theme = self.home.themed(&self.config);
            if self.theme.is_ok() {
                self.state.error.clear();
            }
            self.keep_shell(None, false);
            self.stop_scene();
            self.state.show = Show::Still(Why::Failed);
        }
        self.write();
        // one short work after the other, without a second of nothing between them
        let quick = !desk || self.state.baking.is_none() && self.work.is_some();
        unsafe { SetTimer(Some(self.window), 1, if quick { 60 } else { 1000 }, None) };
    }
    fn decide(&mut self, theme: &Theme, monitors: &[Monitor], game: bool, away: bool) {
        let files = bake::files(&self.home, theme, &self.config, monitors);
        let live = theme.t.wallpaper.live.clone();
        let live = self.config.pace.of(live.fps, if live.rest > 0 { live.rest } else { live.fps });
        let power = self.state.power.unwrap_or_default();
        let takes = power.takes(live);
        // what the person asked for by hand stays as they asked
        let pace = takes.filter(|_| self.config.mode == Mode::Auto && self.config.pace != Pace::Smooth).unwrap_or(live);
        let sizes: Vec<[u32; 2]> = monitors.iter().map(Monitor::size).collect();
        if !away && self.screens.0 != sizes {
            // the first ones are not news
            let since = if self.screens.0.is_empty() { Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now) } else { Instant::now() };
            self.screens = (sizes, since);
        }
        let settled = !game && !away && self.screens.1.elapsed() > Duration::from_secs(5);
        // the game may have come after it began: it is made again later
        if game && self.work.as_ref().is_some_and(|w| w.args[0] == "make") && let Some(mut w) = self.work.take() {
            let _ = w.kid.kill();
            let _ = w.kid.wait();
            self.state.baking = None;
        }
        // one thing at a time, and nothing while a game is open
        if self.work.is_none() && settled {
            self.start_work(theme, monitors, &files);
        }
        let stills: Vec<PathBuf> = monitors.iter().map(|m| picture::file(&self.home, theme, &self.config, m.size())).collect();
        self.state.picture = monitors.iter().position(|m| m.main).map(|n| stills[n].clone()).filter(|f| f.exists());
        if settled && stills.iter().all(|f| f.exists()) {
            if self.put != stills {
                (self.put, self.look_at, self.looked) = (stills.clone(), Some(Instant::now()), 0);
                if let Err(e) = picture::apply(&self.home, monitors, &stills) {
                    self.state.error = e.0;
                }
            }
            // Windows obeys a moment later, and something else may put its own there: it would be seen with a game
            if self.look_at.is_some_and(|t| t.elapsed() > Duration::from_secs([1, 3, 10].get(self.looked as usize).copied().unwrap_or(60))) {
                (self.look_at, self.looked) = (Some(Instant::now()), self.looked + 1);
                if !picture::holds(&self.home, monitors, &stills) && let Err(e) = picture::apply(&self.home, monitors, &stills) {
                    self.state.error = e.0;
                }
            }
        }
        let now = Now {
            game, away, fits: takes.is_some(), soft: power.soft, battery: win::on_battery(), contrast: win::high_contrast(), remote: win::remote(), calm: win::no_animations(),
            place: self.state.report.passed(Check::Behind), video: files.is_ok(),
        };
        let mut show = rules::show(&self.config, &theme.t, now);
        // before it is known what the card is and whether there is a place, nothing moves
        let testing = self.state.power.is_none() || !self.tested() || self.work.as_ref().is_some_and(|w| w.args[0] == "test");
        if testing && !matches!(show, Show::Still(Why::Game | Why::Away)) {
            show = Show::Still(Why::Baking);
        }
        if show == Show::Still(Why::Baking) && !testing && files.as_ref().err().is_some_and(|a| self.bad.contains(&make(a))) {
            show = Show::Still(Why::Failed);
        }
        let mut want = match (show, files) {
            (Show::Live, _) => format!("live {} {} {:?} {pace:?} {}", theme.key, self.config.music, self.config.pace, self.config.custom.lines),
            (Show::Video, Ok(f)) => f.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        };
        // tried enough: the rest of the desktop goes on without it
        if self.state.scene_fell.as_ref().is_some_and(|f| f.0 == scene_name(&want)) {
            (show, want) = (Show::Still(Why::Failed), String::new());
        }
        self.state.show = show;
        let sleeps = matches!(show, Show::Still(Why::Game | Why::Away)) && !self.config.free;
        self.keep_scene(want, (show != Show::Video).then_some(pace), sleeps);
    }
    /// `sleeps`: the one that is there stays, with its last picture, and none begins.
    fn keep_scene(&mut self, want: String, live: Option<(u32, u32)>, sleeps: bool) {
        let _ = unsafe { if sleeps { ResetEvent(self.awake) } else { SetEvent(self.awake) } };
        if let Some((kid, was)) = &mut self.scene && let Ok(Some(code)) = kid.0.try_wait() {
            let (why, was) = (kid.why(code), scene_name(was));
            self.scene = None;
            self.state.scene = 0;
            let gone = code.code() == Some(DESK_GONE);
            let often = gone && self.gone.add(self.born.elapsed().as_secs_f64());
            self.wait = Some(Instant::now() + Duration::from_millis(if often { 20_000 } else if gone { 400 } else { 2000 }));
            if !gone {
                note(&self.home, &format!("scene ended by itself, code {:#x}: {why}", code.code().unwrap_or(-1)));
                if self.falls.add(self.born.elapsed().as_secs_f64()) {
                    self.state.error.clear();
                    (self.state.scene_fell, self.falls) = (Some((was, why)), Falls::default());
                    return self.stop_scene();
                }
                self.state.error = why;
            }
        }
        if let Some((k, _)) = self.past.as_mut().filter(|p| p.1.elapsed() > Duration::from_millis(900)) {
            k.end();
            self.past = None;
        }
        if sleeps {
            return;
        }
        if self.scene.as_ref().is_some_and(|s| s.1 != want) {
            if want.is_empty() || self.past.is_some() {
                self.stop_scene();
            } else {
                // the new one opens over it
                self.past = self.scene.take().map(|s| (s.0, Instant::now()));
            }
        }
        if want.is_empty() || self.scene.is_some() || self.wait.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let mut args = vec!["scene".to_string()];
        if let Some((fps, rest)) = live {
            args.extend(["live".into(), fps.to_string(), rest.to_string()]);
        } else {
            let list = self.home.dir().join("scene.txt");
            if std::fs::write(&list, &want).is_err() {
                return;
            }
            args.push(list.to_string_lossy().into_owned());
        }
        match self.kid(&args).map(Kid::new) {
            Ok(k) => {
                self.state.scene = k.0.id();
                self.scene = Some((k, want));
            }
            Err(e) => {
                self.state.error = e.0;
                self.wait = Some(Instant::now() + Duration::from_secs(30));
            }
        }
    }
    fn start_work(&mut self, theme: &Theme, monitors: &[Monitor], files: &std::result::Result<Vec<PathBuf>, Vec<String>>) {
        let still = monitors.iter().any(|m| !picture::file(&self.home, theme, &self.config, m.size()).exists());
        let own = self.config.video.is_some();
        let next = [
            self.card_at.is_some_and(|t| Instant::now() >= t).then(|| vec!["card".into()]),
            (!self.tested()).then(|| vec!["test".into()]),
            files.as_ref().err().filter(|_| own).map(|a| make(a)),
            (still && (!own || files.is_ok())).then(|| make(&["stills".into()])),
            files.as_ref().err().filter(|_| !own && rules::wants_video(&self.config)).map(|a| make(a)),
        ];
        let Some(args) = next.into_iter().flatten().find(|a| !self.bad.contains(a)) else { return };
        if args[0] == "test" {
            self.stop_scene();
        }
        let Ok(mut kid) = self.kid(&args) else {
            self.bad.insert(args);
            return;
        };
        let (tx, said) = channel();
        let pipes: [(bool, Option<Box<dyn Read + Send>>); 2] = [(true, kid.stdout.take().map(|p| Box::new(p) as _)), (false, kid.stderr.take().map(|p| Box::new(p) as _))];
        for (good, p) in pipes {
            let (Some(p), tx) = (p, tx.clone()) else { continue };
            std::thread::spawn(move || BufReader::new(p).lines().map_while(std::result::Result::ok).for_each(|l| _ = tx.send((good, l))));
        }
        self.state.baking = (args[0] == "make" && args[1] != "stills").then_some(0.0);
        self.work = Some(Work { args, kid, said, last: String::new(), error: String::new() });
    }
    fn hear_work(&mut self) {
        let Some(w) = &mut self.work else { return };
        let ended = w.kid.try_wait().ok().flatten();
        if ended.is_some() {
            std::thread::sleep(Duration::from_millis(20)); // its last line may still be on the way
        }
        for (good, line) in w.said.try_iter() {
            *(if good { &mut w.last } else { &mut w.error }) = line;
        }
        if self.state.baking.is_some() && let Ok(p) = w.last.parse::<f32>() {
            self.state.baking = Some((p * 100.0).round() / 100.0);
        }
        let Some(code) = ended else { return };
        let w = self.work.take().expect("just looked at");
        self.state.baking = None;
        let ok = code.success();
        match w.args[0].as_str() {
            "card" => {
                self.card_at = None;
                let new = if ok { serde_json::from_str::<Power>(&w.last).ok() } else { None };
                match (self.state.power, new) {
                    (Some(old), Some(n)) if old.like(n) => {}
                    (Some(_), None) => {}
                    // it could not even be measured: the still picture
                    (_, n) => self.state.power = Some(n.unwrap_or(Power { soft: true, ms: 0.0 })),
                }
                self.write(); // the shell reads it there
            }
            // a test that fell says it too: nothing passed
            "test" => self.state.report = Report { build: win::build(), checks: serde_json::from_str(&w.last).unwrap_or_else(|_| vec![(Check::Draw, false, if w.error.is_empty() { code.to_string() } else { w.error.clone() })]) },
            _ if !ok => {
                self.state.error = if w.error.is_empty() { code.to_string() } else { w.error };
                self.bad.insert(w.args);
            }
            _ => {}
        }
    }
    fn write(&mut self) {
        if self.state != self.written && files::save(&self.home.state(), &self.state).is_ok() {
            self.written = self.state.clone();
        }
    }
}
/// Of a scene that fell. Another version may have it right.
fn scene_name(want: &str) -> String {
    format!("{} {} {want}", env!("CARGO_PKG_VERSION"), win::build())
}
fn make(args: &[String]) -> Vec<String> {
    ["make".to_string()].into_iter().chain(args.iter().cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The scene falls three times: the bars stay, and only another choice, or another version, tries it again.
    #[test]
    fn a_scene_that_falls_takes_nothing_along() {
        let home = Home { data: std::env::temp_dir().join(format!("desk-fell-{}", std::process::id())) };
        // an event without a name: the one of the desktop of this PC is not touched
        let awake = unsafe { windows::Win32::System::Threading::CreateEventW(None, true, true, None).unwrap() };
        let mut g = Guard {
            window: HWND::default(), card_at: None, gone: Falls::default(), config: Config { on: true, ..Default::default() }, theme: Err("none".into()), written: State::default(), state: State::default(), games: Games::default(), steady: Steady::default(), falls: Falls::default(), born: Instant::now(), scene: None, past: None, work: None, shell: None, shell_falls: Falls::default(), shell_wait: None, hung: None, dress: Default::default(),
            bad: HashSet::new(), locked: false, dark: false, put: vec![], look_at: None, looked: 0, screens: (vec![], Instant::now()), awake, wait: None, group: win::group().unwrap(), ending: false, home,
        };
        for n in 1..=3 {
            assert!(g.state.scene_fell.is_none() && !g.ending, "{n}");
            let mut c = Command::new("cmd").args(["/d", "/c", "echo device removed>&2 & exit 1"]).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
            c.wait().unwrap();
            g.scene = Some((Kid::new(c), "live a".into()));
            g.keep_scene("live a".into(), Some((60, 30)), false);
            assert!(g.scene.is_none(), "another one waits a little");
        }
        assert!(!g.ending && g.config.on && g.state.error.is_empty());
        assert_eq!(g.state.scene_fell, Some((scene_name("live a"), "device removed".into())));
        assert!(scene_name("live a") != scene_name("live b"));
        // each one is written down, and the oldest ones leave
        let log = || std::fs::read_to_string(g.home.dir().join(FELL)).unwrap();
        assert!(log().lines().count() == 3 && log().lines().all(|l| l.starts_with("20") && l.ends_with("scene ended by itself, code 0x1: device removed")), "{}", log());
        (0..250).for_each(|n| note(&g.home, &format!("shell {n}\nx")));
        assert!(log().lines().count() == 200 && log().ends_with(" shell 249x\n") && !log().contains("removed"));
        // DarkHub opens and asks for a look at the choices: nothing new, nothing is tried
        std::fs::create_dir_all(&g.home.data).unwrap();
        let f = g.home.data.join(files::CONFIG);
        files::save(&f, &g.config).unwrap();
        g.choices();
        assert!(g.state.scene_fell.is_some());
        files::save(&f, &Config { tone: "ivory".into(), ..g.config.clone() }).unwrap();
        g.choices();
        assert!(g.state.scene_fell.is_none());
        // the state of 1.2.1, that had been turned off by itself
        std::fs::write(&f, r#"{"fell":true,"guard":7}"#).unwrap();
        assert_eq!(files::load::<State>(&f).map(|s| (s.guard, s.scene_fell)), Some((7, None)));
        std::fs::remove_dir_all(&g.home.data).unwrap();
    }
    /// What the shell opened (the menu of Windows, a program) goes on after it, with the same way out.
    #[test]
    fn the_end_of_one_is_heard_while_what_it_opened_lives() {
        let run = |line: &str| Command::new("cmd").arg("/d").arg("/c").raw_arg(line).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let from = Instant::now();
        let mut k = Kid::new(run("start /b ping -n 9 127.0.0.1 & echo first>&2 & echo it fell>&2 & exit 3"));
        let code = loop {
            if let Some(c) = k.0.try_wait().unwrap() {
                break c;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!((k.why(code).as_str(), code.code()), ("it fell", Some(3)));
        let mut quiet = Kid::new(run("exit 5"));
        let code = quiet.0.wait().unwrap();
        assert_eq!(quiet.why(code), "0x5");
        assert!(from.elapsed() < Duration::from_secs(6), "{:?}", from.elapsed());
    }
}
