//! Bars, dock and widgets of the theme, in place of the bar of Windows. One program, apart from the guard: if it falls, the
//! guard gives the bar of Windows back at once. If the guard falls, this one does it and ends.
mod apps;
mod carry;
mod desktop;
mod edit;
mod feed;
mod key;
pub mod kit;
mod start;
mod swap;
mod switch;
mod tray;
pub mod view;
mod zone;

use crate::draw::{Gpu, Program};
use crate::win::{self, Monitor};
use crate::{Home, R, taskbar};
use apps::{Face, Memory, Open};
pub use desktop::programs;
use desktop::Do;
use desk_model::files;
use desk_model::motion::{self, Spring};
use desk_model::rules::{self, Cover};
use desk_model::sections::{self, Section};
use desk_model::shell::{Edge, Layout, WIDGETS, Widget};
use feed::{Feed, Press};
use kit::{Hit, Kit};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use view::{Item, Part, Pc, Pop, THUMB, Time, View, Wave};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{CreateRectRgn, HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, SetWindowRgn};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{OleInitialize, RevokeDragDrop};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// The class of its hidden window, for the guard.
pub const CLASS: PCWSTR = w!("DarkHubDeskShell"); // files::SHELL
/// The timer that waits for a copy to end.
const COPIED: usize = 1;
/// `WM_APP + n` from the guard. `w`: a game is open.
pub const GAME: u32 = 1;
/// In the `w` of `WM_CLOSE`: another one opens right away, and the bar of Windows does not come back in between.
pub const NEXT: usize = 0xD0;
/// The colours, the sizes or the places are others: from the guard.
pub const LOOKS: u32 = 2;
const NEWS: u32 = 10;
const ICONS: u32 = 11;
const FACES: u32 = 12;
/// The Windows key, alone.
const START: u32 = files::START;
/// With `START`: the Start menu of Windows opened, and closed.
const THEIRS: usize = 2;
const GONE: usize = 3;
const APPS: u32 = 14;
const EDGE: u32 = 90;
/// The right button on the desktop, what is there, and what programs add to its menu.
const DESK: u32 = 15;
const THERE: u32 = 16;
const PROGRAMS: u32 = 17;
/// The cover of a song or of a game was opened.
const ART: u32 = 18;
/// Of the messages of `RegisterShellHookWindow`: a window calls the person.
const FLASH: u32 = 0x8006;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Pt,
    En,
}
pub fn tx<'a>(l: Lang, pt: &'a str, en: &'a str) -> &'a str {
    if l == Lang::Pt { pt } else { en }
}
fn lang(home: &Home) -> Lang {
    let chosen = files::load::<serde_json::Value>(&home.data.join("settings.json")).and_then(|s| Some(s["language"].as_str()?.to_string()));
    let pt = chosen.map_or_else(|| unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF == 0x16, |l| l.starts_with("pt"));
    if pt { Lang::Pt } else { Lang::En }
}

/// What a click does. A program, a game and a project go by what they are and not by their place: lists change while a menu
/// is open, and ending the wrong program loses work.
#[derive(Clone, Debug)]
pub enum Act {
    Start,
    Mark,
    Profile(usize),
    Tray,
    Quick,
    /// The same from the battery, which has other options.
    Charge,
    Bell,
    Volume,
    App(String),
    /// The programs that have no place on the dock.
    More(Vec<String>),
    Bin,
    Press(Press),
    Open(String, String),
    Copy(usize),
    Game(String),
    Words(bool),
    Window(isize),
    Shut(isize),
    Icon(isize, u32),
    Pin(String),
    Again(String),
    ShutAll(String),
    /// A program of the dock: ends it without asking it, shows its file, opens it as administrator, takes its windows down.
    End(String),
    Where(String),
    Raise(String),
    Down(String),
    Bars,
    Power(&'static str),
    Lock,
    Sleep,
    /// A program of the Start menu, by its name for Windows.
    Launch(String),
    Admin(String),
    /// Kept in our Start menu, or no longer.
    Keep(String),
    /// Kept on the dock.
    Dock(String),
    AllApps(bool),
    Energy,
    Hub,
    /// Opens the menu of this name out of its line.
    Sub(String),
    Desk(Do),
    /// The terminal in the folder of the desktop; true: VS Code.
    Here(bool),
    /// Something of DarkHub, as `files::ORDER` says.
    Order(String),
    /// A game with what the person chose to go on with it.
    Boost(String),
    With(With),
    /// A project, in the editor or in its folder.
    Repo(String),
    /// Begins to edit the desktop.
    Edit,
    /// A button of the layer where it is edited.
    Tool(edit::Tool),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum With {
    Windows,
    Latency,
    Overlay,
    Clips,
    Fps(u32),
}

/// A window of ours with its picture.
struct Pane {
    h: HWND,
    part: Part,
    at: [i32; 4],
    scale: f32,
    chain: IDXGISwapChain1,
    _tree: (IDCompositionTarget, IDCompositionVisual),
    hits: Vec<Hit<Act>>,
    hot: Option<usize>,
    /// The light on each of `hits` that has some, on its way.
    lit: Vec<(usize, Spring)>,
    /// When it opened.
    born: Instant,
    /// From where it comes in, in pixels: across and down.
    from: [f32; 2],
    /// A widget on its way to `at`: where its window is now.
    slide: Option<[Spring; 2]>,
    /// The mouse is over it.
    over: bool,
    dirty: bool,
    shown: bool,
    bar: bool,
    thumbs: Vec<isize>,
    /// Of a dock: how it is seen now, the springs that take it there (awake, the mouse that it follows, away) and the mouse.
    wave: Wave,
    wake: [Spring; 3],
    mouse: f32,
}
/// How long a window may have a whole monitor before the bars leave it.
const MOMENT: Duration = Duration::from_millis(250);
/// Seconds that a menu, a preview or a name takes to come and to go.
const COME: f32 = 0.14;
const GO: f32 = 0.12;
impl Pane {
    /// How much of it is seen while it comes. The same as the card draws by itself.
    fn come(&self) -> f32 {
        1.0 - (1.0 - (self.born.elapsed().as_secs_f32() / COME).min(1.0)).powi(3)
    }
    /// Windows draws the window `of`, live, in the middle of a place of this one.
    fn live(&mut self, of: isize, [x, y, w, h]: [f32; 4]) {
        let Ok(t) = (unsafe { DwmRegisterThumbnail(self.h, HWND(of as _)) }) else { return };
        self.thumbs.push(t);
        let size = unsafe { DwmQueryThumbnailSourceSize(t) }.unwrap_or_default();
        let fit = (w / size.cx.max(1) as f32).min(h / size.cy.max(1) as f32).min(1.0);
        let (tw, th) = (size.cx as f32 * fit, size.cy as f32 * fit);
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let r = RECT { left: (cx - tw / 2.0) as i32, top: (cy - th / 2.0) as i32, right: (cx + tw / 2.0) as i32, bottom: (cy + th / 2.0) as i32 };
        let _ = unsafe { DwmUpdateThumbnailProperties(t, &DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE, rcDestination: r, fVisible: true.into(), ..Default::default() }) };
    }
    /// The small pictures are drawn by Windows and do not follow our window.
    fn thumbs(&self, a: f32) {
        for t in &self.thumbs {
            let _ = unsafe { DwmUpdateThumbnailProperties(*t, &DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_OPACITY, opacity: (a * 255.0) as u8, ..Default::default() }) };
        }
    }
    /// The light goes to what is under the mouse. True: still on the way.
    fn light(&mut self, dt: f32) -> bool {
        if let Some(h) = self.hot && self.lit.last().is_none_or(|l| l.0 != h) {
            let was = self.lit.extract_if(.., |l| l.0 == h).next();
            self.lit.push(was.unwrap_or((h, Spring::default())));
        }
        let hot = self.hot;
        let mut moving = false;
        self.lit.retain_mut(|(n, s)| {
            let on = hot == Some(*n);
            let way = s.step(f32::from(u8::from(on)), if on { motion::LIT } else { motion::UNLIT }, dt, 0.01);
            moving |= way || !on;
            way || on
        });
        moving
    }
}
impl Drop for Pane {
    fn drop(&mut self) {
        unsafe {
            for t in &self.thumbs {
                let _ = DwmUnregisterThumbnail(*t);
            }
            if self.bar {
                taskbar::ask(ABM_REMOVE, &mut APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: self.h, ..Default::default() });
            }
            let _ = RevokeDragDrop(self.h);
            let _ = DestroyWindow(self.h);
        }
    }
}
/// The name of a picture and its file or what is in it; then the same of the one that takes its place when it does not open.
type Art = (String, std::result::Result<std::path::PathBuf, Vec<u8>>, Option<(String, std::path::PathBuf)>);
type Pixels = (Vec<u8>, [u32; 2]);
struct Shell {
    home: Home,
    view: View,
    feed: Feed,
    comp: IDCompositionDevice,
    panes: Vec<Pane>,
    /// Closed, and still fading: they hear no mouse and no key. When each began, and how much of it was seen.
    leaving: Vec<(Pane, Instant, f32)>,
    /// The window in use when the menu opened.
    before: HWND,
    /// The last picture of a movement; none at rest.
    beat: Option<Instant>,
    monitors: Vec<(Monitor, f32)>,
    open: Open,
    icons: Option<tray::Icons>,
    ask: Sender<apps::Ask>,
    faces: Receiver<Face>,
    /// Covers to open, on a thread of its own, and the ones that are open: by their names among the pictures.
    art: (Sender<Art>, Receiver<(String, Option<Pixels>)>),
    /// Covers that did not open, and when to try them again.
    lost: (Vec<String>, Instant),
    /// The programs of the PC as they come, and when they were asked for.
    apps: (Sender<Vec<start::App>>, Receiver<Vec<start::App>>),
    listed: Option<Instant>,
    /// If the Windows key opens our menu, with E our explorer, and Alt+Tab is ours.
    key: [Arc<AtomicBool>; 4],
    /// The windows, from the last one used on.
    used: Vec<isize>,
    asked: HashSet<String>,
    volume: Option<IAudioEndpointVolume>,
    heard: Option<Instant>,
    hidden: HWND,
    hook: u32,
    game: bool,
    /// The window in use has a whole monitor: a game, a video, the browser with F11.
    full: bool,
    /// Something is worth a look: windows opened or closed, or a second went by.
    look: bool,
    /// And another one after it: Windows tells before the windows are in their new places.
    again: Option<Instant>,
    /// The window in use, and what tells that it grew or moved.
    grows: (HWND, HWINEVENTHOOK),
    layout: bool,
    /// Something was not made because a game is over it, and what lost its place because of the game.
    skipped: bool,
    stash: Vec<Pane>,
    /// When the bar of Windows was last asked how it is.
    sure: Option<Instant>,
    ticked: Option<Instant>,
    drawn: Instant,
    covers: Vec<Cover>,
    /// When the Start menu of Windows was told to close for ours to open.
    closing: Option<Instant>,
    /// Since when something has the whole of each monitor.
    taken: Vec<Option<Instant>>,
    /// The program of the dock the mouse rests on, and since when.
    rest: Option<(String, Instant)>,
    /// The window of ours with something under the mouse that may say its name.
    pointed: Option<(HWND, Instant)>,
    left: Option<Instant>,
    /// Where the pointer was when a panel opened: until it moves, the choice is of the keyboard.
    still: Option<[i32; 2]>,
    /// Window, first place of the mouse along the dock, the pin and whether it is being carried.
    held: Option<(HWND, i32, usize, bool)>,
    /// Files that the mouse brings from a window.
    carry: carry::Carry,
    /// Where the button went down, `usize::MAX` when on nothing: it only counts when it comes up on the same thing.
    pressed: Option<(HWND, usize)>,
    /// The last program near the clock that was clicked, and when: many open only with two clicks.
    rung: Option<((isize, u32), Instant)>,
    /// What the wheel turned and is not a whole step yet: touchpads tell of small parts of one.
    turned: i32,
    calm: bool,
    /// The card is slow: what moves by itself does it in the light pace.
    weak: bool,
    up: bool,
    next: bool,
    /// Explorer, and what tells that it shows its bar.
    explorer: (u32, HWINEVENTHOOK),
    /// The folders of Windows that open in our explorer, and the message that lets one be.
    swap: Option<swap::Swap>,
    theirs: u32,
    /// Where the menu of the desktop was asked for, and if somebody listens to the button.
    desk: [i32; 2],
    button: Arc<AtomicBool>,
    there: (Sender<desktop::Look>, Receiver<desktop::Look>),
    entries: (Sender<Vec<desktop::Entry>>, Receiver<Vec<desktop::Entry>>),
    programs: Option<desktop::Programs>,
    /// The set of widgets, and which of them have no place on the main monitor: as it was written the last time.
    out: Option<(String, Vec<String>)>,
    /// The lines that the open menus came out of, and since when the mouse is on another line.
    sub_at: Vec<[i32; 4]>,
    turn: Option<(HWND, Instant)>,
    /// The layer of the editor where the button is held.
    grab: Option<HWND>,
    /// The section that was chosen when the editor began.
    was: String,
    /// The windows of the person were taken down for the editor, and come back after it.
    hid: bool,
    /// A layer was made: it takes the keyboard once it is seen.
    focus: bool,
    /// What the editor moves by itself was still on its way.
    stepping: bool,
    /// The widgets of the section of the last places, by `idents`: a window goes on as the same widget in another one.
    ids: Vec<(String, String)>,
    /// The places were made once: from here on what comes, goes and moves is seen to do it.
    settled: bool,
}
thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    /// The folders that open are heard also while the rest is busy.
    static SWAP: RefCell<Option<swap::Swap>> = const { RefCell::new(None) };
    static FULL: Cell<bool> = const { Cell::new(false) };
    /// What came while the shell was busy: heard after it.
    static LATE: RefCell<Vec<(HWND, u32, WPARAM, LPARAM)>> = const { RefCell::new(vec![]) };
}
fn with(f: impl FnOnce(&mut Shell)) {
    SHELL.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() && let Some(s) = s.as_mut() {
            f(s);
        }
    });
}
/// Windows calls back while it is asked for something.
fn busy() -> bool {
    SHELL.with(|s| s.try_borrow_mut().is_err())
}

/// Everything that a bar needs to be drawn, tried once and thrown away.
pub fn check(t: &desk_model::theme::Theme) -> R<()> {
    let k = Kit::new(t)?;
    let c = k.g.canvas([64, 32])?;
    k.on(&c, 1.0, true, |k| k.fill([0.0, 0.0, 64.0, 32.0], 0.0, k.ink(kit::Ink::Corona), 1.0))?;
    let _: IDCompositionDevice = unsafe { DCompositionCreateDevice(&k.g.d.cast::<IDXGIDevice>()?)? };
    if k.g.read(&c, [64, 32])?.iter().all(|x| *x < 60) { Err("the bar came out empty".into()) } else { Ok(()) }
}
fn scale_of(m: &Monitor) -> f32 {
    unsafe {
        let h: HMONITOR = MonitorFromPoint(POINT { x: m.at[0] + 1, y: m.at[1] + 1 }, MONITOR_DEFAULTTONEAREST);
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        x as f32 / 96.0
    }
}
fn clock() -> Time {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Time { year: t.wYear, month: t.wMonth, week: t.wDayOfWeek, day: t.wDay, hour: t.wHour, minute: t.wMinute }
}

fn weak(home: &Home) -> bool {
    files::load::<files::State>(&home.state()).and_then(|s| s.power).is_some_and(files::Power::weak)
}
/// `shell <pid of the guard>`.
pub fn run(home: Home, guard: u32) -> R<()> {
    let config = home.config();
    let theme = home.themed(&config)?;
    let _ = unsafe { OleInitialize(None) }; // files may be carried over the dock
    let bars = config.bars != Layout::Windows;
    // nobody would give the bar of Windows back if both were gone: each of the two waits for the other
    let data = home.data.clone();
    std::thread::spawn(move || unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, guard) {
            WaitForSingleObject(p, INFINITE);
            taskbar::LEAVING.store(true, Relaxed);
            std::thread::sleep(Duration::from_millis(60)); // what was being hidden is hidden by now
            taskbar::give(&Home { data });
            std::process::exit(0);
        }
    });
    // at the start of Windows its bar goes away as soon as it exists, while ours is being made
    let (early, bare) = (Home { data: home.data.clone() }, config.widgets && !config.icons);
    std::thread::spawn(move || {
        if !taskbar::wait(Duration::from_secs(90)) {
            return;
        }
        for n in 0..300 {
            if bars {
                let _ = if n == 0 { taskbar::take(&early) } else { taskbar::hide(); Ok(()) };
            }
            if bare && !taskbar::LEAVING.load(Relaxed) {
                let _ = taskbar::hide_icons(&early);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let kit = Kit::new(&theme.t)?;
    let comp: IDCompositionDevice = unsafe { DCompositionCreateDevice(&kit.g.d.cast::<IDXGIDevice>()?)? };
    let mut memory = Memory::load(&home);
    if memory.pins.is_none() {
        memory.pins = Some(apps::first_pins());
        memory.save(&home);
    }
    // the guard asks it if the shell is alive: only from when somebody answers
    let hidden = win::window(CLASS, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, [0; 4], Some(heard))?;
    let to = hidden.0 as isize;
    let post = move |n: u32| {
        let _ = unsafe { PostMessageW(Some(HWND(to as _)), WM_APP + n, WPARAM(0), LPARAM(0)) };
    };
    let (tx, faces) = channel();
    let ask = apps::faces(move |f| {
        let _ = tx.send(f);
        post(FACES);
    });
    let feed = Feed::start(&home, move || post(NEWS));
    let (art, jobs) = channel::<Art>();
    let (tx, opened) = channel();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }; // the shell gives the icons of programs
        for (key, from, other) in jobs {
            let max = if key == "cover" { 160 } else { 320 };
            let px = match from {
                Ok(f) => of_file(&f, max),
                Err(b) => pixels(&b, max),
            };
            // a cover that does not open leaves the game with its icon
            let other = other.filter(|_| px.is_none());
            let _ = tx.send((key, px));
            if let Some((key, f)) = other {
                let _ = tx.send((key, of_file(&f, max)));
            }
            post(ART);
        }
    });
    // the icons near the clock and the place of the bars are matters of Explorer
    if !taskbar::wait(Duration::from_secs(90)) {
        return Err("Windows has no taskbar".into());
    }
    // the one before may have left things as they were for this one
    if !bars {
        taskbar::give_bar(&home);
    }
    if config.icons || !config.widgets {
        taskbar::show_icons(&home);
    }
    let view = View { kit, theme: theme.t, lang: lang(&home), memory, tiles: vec![], front: None, pc: Pc::default(), time: clock(), clips: vec![], names: HashMap::new(), lost: Default::default(), calls: Default::default(), wave: Wave::default(), pop: None, switch: None, subs: vec![], desk: Default::default(), games: vec![], repos: vec![], icons: vec![], tip: String::new(), aside: 0.0, apps: vec![], typed: Default::default(), user: std::env::var("USERNAME").unwrap_or_default(), screens: vec![], editor: None, second: 0, zone: zone::there, config };
    let key: [Arc<AtomicBool>; 4] = Default::default();
    if bars && (view.config.start || view.config.switcher) || view.config.files && apps::folders().is_some() {
        let tab = key[3].clone();
        key::watch(key.clone(), || true, move |n| {
            tab.fetch_and(n < key::NEXT, Relaxed); // until the shell answers (`switch`)
            _ = unsafe { PostMessageW(Some(HWND(to as _)), WM_APP + START, WPARAM(n), LPARAM(0)) };
        });
    }
    let button = Arc::new(AtomicBool::new(false));
    if view.config.menu {
        desktop::watch(button.clone(), to, WM_APP + DESK);
    }
    let hook = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
    let view_files = view.config.files;
    let s = Shell {
        view, feed, comp, panes: vec![], leaving: vec![], before: HWND::default(), beat: None, monitors: vec![], open: Open::default(), icons: bars.then(|| tray::listen(move || post(ICONS))), ask, faces, art: (art, opened), lost: (vec![], Instant::now()), apps: channel(), listed: None, key, used: vec![], asked: HashSet::new(), volume: None, heard: None, hidden, hook, game: false,
        full: false, carry: Default::default(), look: true, again: None, grows: Default::default(), layout: true, skipped: false, stash: vec![], sure: None, ticked: None, drawn: Instant::now(), covers: vec![], closing: None, taken: vec![], rest: None, pointed: None, left: None, still: None, held: None, pressed: None, rung: None, turned: 0, calm: win::no_animations(), weak: weak(&home), up: false, next: false, explorer: Default::default(), swap: (view_files && apps::folders().is_some()).then(swap::Swap::new), theirs: unsafe { RegisterWindowMessageW(swap::THEIRS) }, desk: [0; 2], button, there: channel(), entries: channel(), programs: None, out: None, sub_at: vec![], turn: None, grab: None, was: String::new(), hid: false, focus: false, stepping: false, ids: vec![], settled: false, home,
    };
    SWAP.set(s.swap.clone());
    SHELL.set(Some(s));
    unsafe {
        let _ = RegisterShellHookWindow(hidden);
        let _ = AddClipboardFormatListener(hidden);
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)] {
            let _ = SetWinEventHook(a, b, None, Some(event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
    }
    let mut failed = None;
    while win::pump() {
        let mut wait = Duration::from_secs(1);
        with(|s| match s.frame() {
            Ok(w) => wait = w,
            Err(e) => failed = Some(e),
        });
        if failed.is_some() {
            break;
        }
        let late = LATE.take();
        if !late.is_empty() {
            with(Shell::see_soon);
            for (h, m, w, l) in late.into_iter().filter(|x| x.1 != WM_NULL) {
                let _ = unsafe { PostMessageW(Some(h), m, w, l) };
            }
        }
        if !wait.is_zero() {
            unsafe { MsgWaitForMultipleObjectsEx(None, wait.as_millis() as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        }
    }
    if let Some(mut s) = SHELL.take() {
        // what was being edited is never lost, and the windows that were taken down for it come back
        if let Err(e) = s.keep_draft() {
            eprintln!("{e}");
        }
        let back = (s.view.editor.is_some() && s.hid && win::clear()).then(desktop::show_desktop);
        s.panes.clear();
        if !s.next {
            taskbar::LEAVING.store(true, Relaxed);
            taskbar::give(&s.home);
        }
        back.map(std::thread::JoinHandle::join);
    }
    failed.map_or(Ok(()), Err)
}

unsafe extern "system" fn event(_: HWINEVENTHOOK, e: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if [EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED].contains(&e) {
        if object == OBJID_WINDOW.0 && win::class_of(h) == "Windows.UI.Core.CoreWindow" && win::program(h).is_some_and(|p| p.to_lowercase().ends_with(r"\startmenuexperiencehost.exe")) {
            let _ = unsafe { PostMessageW(win::find(None, None, CLASS), WM_APP + START, WPARAM(if e == EVENT_OBJECT_UNCLOAKED { THEIRS } else { GONE }), LPARAM(h.0 as isize)) };
        }
        return;
    }
    if object == OBJID_WINDOW.0 && (e == EVENT_OBJECT_SHOW || e == EVENT_SYSTEM_FOREGROUND) {
        // with a full screen in front they wait for its end (`sweep`)
        if !FULL.get() {
            SWAP.with_borrow(|w| if let Some(w) = w { w.seen(h, e == EVENT_SYSTEM_FOREGROUND) });
        }
    }
    if e == EVENT_OBJECT_SHOW {
        // Explorer shows its bar again when it feels like it
        if object == OBJID_WINDOW.0 && ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&win::class_of(h).as_str()) {
            with(|s| {
                if s.bars() {
                    taskbar::hide();
                    s.sure = None;
                }
            });
        }
        return;
    }
    if e == EVENT_OBJECT_LOCATIONCHANGE {
        if object == OBJID_WINDOW.0 {
            // full screen without another window: F11, a video, a game that changes its mode
            with(|s| {
                if h == s.grows.0 && win::fills(h, s.monitors.iter().map(|m| m.0)) != s.full {
                    s.see_soon();
                }
            });
        }
        return;
    }
    with(Shell::see_soon);
    if busy() {
        LATE.with_borrow_mut(|l| l.push((HWND::default(), WM_NULL, WPARAM(0), LPARAM(0))));
    }
}
unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let xy = || [l.0 as i16 as i32, (l.0 >> 16) as i16 as i32];
    if (WM_APP + 1..WM_APP + 100).contains(&m) && m != WM_APP + EDGE && busy() {
        LATE.with_borrow_mut(|late| if late.len() < 64 { late.push((h, m, w, l)) });
        return LRESULT(0);
    }
    match m {
        WM_ERASEBKGND => return LRESULT(1),
        // a click on the layer of the editor on another monitor keeps the keyboard with it
        WM_MOUSEACTIVATE if !takes_keys(h) => return LRESULT(MA_NOACTIVATE as isize),
        // the one of an administrator may end us, and Windows closing too
        WM_CLOSE | WM_ENDSESSION if win::class_of(h) == "DarkHubDeskShell" && (m == WM_CLOSE || w.0 != 0) => {
            with(|s| {
                s.next = m == WM_CLOSE && w.0 == NEXT;
                // at the end of Windows nothing comes after this message
                if m == WM_ENDSESSION {
                    let _ = s.keep_draft();
                }
            });
            unsafe { PostQuitMessage(0) }
        }
        WM_MOUSEMOVE => with(|s| s.moved(h, xy())),
        WM_MOUSELEAVE => with(|s| s.gone(h)),
        WM_LBUTTONDOWN => with(|s| s.down(h, xy())),
        WM_LBUTTONUP => with(|s| s.up(h, xy())),
        WM_RBUTTONUP => with(|s| s.menu(h, xy())),
        WM_MBUTTONUP => with(|s| s.middle(h, xy())),
        WM_CAPTURECHANGED => with(Shell::let_go),
        WM_MOUSEWHEEL => with(|s| s.wheel(h, (w.0 >> 16) as i16, xy())),
        WM_KEYDOWN => with(|s| s.key(VIRTUAL_KEY(w.0 as u16))),
        WM_CHAR => with(|s| s.typed(w.0 as u32)),
        // with Alt held. While the desktop is edited nothing of it goes to Windows: Alt+F4 would end the layer
        WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR => {
            let mut mine = false;
            with(|s| {
                mine = s.view.editor.is_some();
                if mine && m == WM_SYSKEYDOWN {
                    s.edit_key(w.0 as u16);
                }
            });
            if !mine {
                return unsafe { DefWindowProcW(h, m, w, l) };
            }
        }
        WM_ACTIVATE if w.0 & 0xFFFF == 0 => with(|s| s.close_pop()),
        // who copied may still be putting the rest there (`OleFlushClipboard`): opening it now would make the copy fail
        WM_CLIPBOARDUPDATE => with(|s| s.copy_soon()),
        WM_TIMER if w.0 == COPIED => with(Shell::copied),
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => with(|s| (s.layout, s.look) = (true, true)),
        _ if m == WM_APP + GAME => with(|s| s.playing(w.0 != 0)),
        _ if m == WM_APP + LOOKS => with(Shell::reload),
        _ if m == WM_APP + NEWS => with(Shell::told),
        _ if m == WM_APP + ICONS => with(Shell::tray_changed),
        _ if m == WM_APP + FACES => with(Shell::met),
        _ if m == WM_APP + ART => with(Shell::hung),
        _ if m == WM_APP + files::EDIT => with(Shell::begin_edit),
        _ if m == WM_APP + START => with(|s| match w.0 {
            // what would open behind the layer waits for the end of the editing
            n if s.view.editor.is_some() && n != THEIRS => {}
            1 => s.open("explorer.exe", ""),
            k @ key::NEXT..=key::AWAY => s.switch(k),
            k @ 0x30..=0x5A => apps::press(s.hidden, &[VK_LWIN, VIRTUAL_KEY(k as u16)]),
            THEIRS => s.instead(HWND(l.0 as _)),
            GONE => s.in_its_place(),
            _ => s.start(None),
        }),
        _ if m == WM_APP + APPS => with(Shell::listed),
        _ if m == WM_APP + DESK => with(|s| s.on_desktop(xy())),
        _ if m == WM_APP + THERE => with(Shell::desk_menu),
        _ if m == WM_APP + PROGRAMS => with(Shell::programs),
        _ => {
            let mut mine = false;
            with(|s| {
                mine = s.hook == m && h == s.hidden;
                // Windows tells the ones with a place at the edge that something took the whole screen, or left it
                if mine || m == WM_APP + EDGE && w.0 as u32 == ABN_FULLSCREENAPP {
                    s.see_soon();
                }
                if mine && w.0 as u32 == FLASH && s.view.front.as_ref().is_none_or(|f| f.h != l.0) && s.view.calls.insert(l.0) {
                    s.dirty(|p| matches!(p, Part::Bar(_) | Part::Dock(_)));
                }
                if m == s.theirs && let Some(w) = &s.swap {
                    w.asked();
                }
            });
            if !mine {
                return unsafe { DefWindowProcW(h, m, w, l) };
            }
        }
    }
    LRESULT(0)
}

impl Shell {
    fn bars(&self) -> bool {
        self.view.config.bars != Layout::Windows
    }
    fn dirty(&mut self, f: impl Fn(&Part) -> bool) {
        self.panes.iter_mut().filter(|p| f(&p.part)).for_each(|p| p.dirty = true);
    }

    // ---------------------------------------------------------- the round
    /// Does what is due and draws what changed. Answers how long nothing will happen by itself.
    fn frame(&mut self) -> R<Duration> {
        if self.again.is_some_and(|t| Instant::now() >= t) {
            (self.again, self.look) = (None, true);
        }
        // a new minute is told with its first second, and not when the round comes
        if clock() != self.view.time {
            self.ticked = None;
        }
        if std::mem::take(&mut self.look) || self.ticked.is_none_or(|t| t.elapsed() >= self.each()) {
            self.tick()?;
        }
        if std::mem::take(&mut self.layout) {
            self.arrange()?;
        }
        // a picture that took long is not a jump
        let dt = self.beat.map_or(1.0 / 120.0, |t| t.elapsed().as_secs_f32().min(1.0 / 30.0));
        let now = Instant::now();
        let mut moving = self.wave(dt) | self.slide(dt) | self.travel(dt);
        if self.view.editor.is_some() {
            let way = self.view.edit_step(dt);
            // and one more picture, of where it arrived
            if way || self.stepping {
                self.dirty(|p| matches!(p, Part::Edit(_)));
            }
            self.stepping = way;
            moving |= way;
        }
        // seconds are only counted while a clock that shows them is seen
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let ticking = self.ticking();
        if std::mem::replace(&mut self.view.second, t.wSecond) != t.wSecond {
            self.panes.iter_mut().filter(|p| ticking.contains(&p.h)).for_each(|p| p.dirty = true);
        }
        for p in &mut self.panes {
            if (p.hot.is_some() || !p.lit.is_empty()) && p.shown && p.light(dt) {
                (p.dirty, moving) = (true, true);
            }
        }
        self.beat = moving.then_some(now);
        let fading = self.fade();
        let music = self.feed_listens();
        let beat = Duration::from_millis(match self.view.config.pace {
            files::Pace::Light => 66,
            files::Pace::Auto if self.weak => 66,
            files::Pace::Auto => 40,
            files::Pace::Smooth => 33,
        });
        if music && self.drawn.elapsed() >= beat {
            self.drawn = Instant::now();
            let l = self.players();
            self.dirty(|p| matches!(p, Part::Widget(n) if l.contains(n)));
        }
        self.hover();
        let news = self.feed.news();
        // only one waits for the screen, or two of them would take two pictures of it
        let mut paced = false;
        for p in self.panes.iter_mut().filter(|p| p.dirty && p.shown) {
            p.dirty = false;
            self.view.wave = p.wave;
            let (w, h) = ((p.at[2] - p.at[0]) as f32 / p.scale, (p.at[3] - p.at[1]) as f32 / p.scale);
            let (view, part) = (&self.view, p.part.clone());
            // the first picture of a window already knows what is chosen
            let lit: Vec<(usize, f32)> = p.lit.iter().map(|l| (l.0, l.1.x)).collect();
            let back: ID3D11Texture2D = unsafe { p.chain.GetBuffer(0) }?;
            view.kit.on(&back, p.scale, true, |_| p.hits = view.paint(&part, [w, h], &news, &lit))?;
            unsafe { p.chain.Present(u32::from(moving && !paced), DXGI_PRESENT(0)) }.ok()?;
            paced = true;
        }
        drop(news);
        if moving {
            return Ok(if paced { Duration::ZERO } else { Duration::from_millis(8) });
        }
        let mut wait = self.each().saturating_sub(self.ticked.map_or(Duration::ZERO, |t| t.elapsed())).max(Duration::from_millis(5));
        if music {
            wait = wait.min(beat.saturating_sub(self.drawn.elapsed()).max(Duration::from_millis(1)));
        }
        if self.rest.is_some() || self.left.is_some() || self.pointed.is_some() || self.turn.is_some() {
            wait = wait.min(Duration::from_millis(60));
        }
        if let Some(t) = self.again {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        if !ticking.is_empty() {
            wait = wait.min(Duration::from_millis(u64::from(1002 - t.wMilliseconds.min(999))));
        }
        if let Some(n) = fading {
            wait = wait.min(n);
        }
        Ok(wait)
    }
    /// How long between two looks at the PC. With a game open only what Windows tells counts.
    fn each(&self) -> Duration {
        Duration::from_secs(if self.game { 4 } else { 1 })
    }
    fn players(&self) -> Vec<usize> {
        self.view.profile().map(|p| p.widgets.iter().enumerate().filter(|w| view::player(w.1)).map(|w| w.0).collect()).unwrap_or_default()
    }
    /// The windows with a clock that counts seconds, where somebody sees it.
    fn ticking(&self) -> Vec<HWND> {
        let Some(p) = self.view.profile().filter(|_| !self.game) else { return vec![] };
        let editing = self.view.editor.is_some();
        let layer = editing && p.widgets.iter().any(|w| self.view.ticks(w));
        self.panes.iter().filter(|x| x.shown && match x.part {
            Part::Widget(n) => p.widgets.get(n).is_some_and(|w| self.view.ticks(w)) && self.open_at(x.at),
            Part::Edit(_) => layer,
            _ => false,
        }).map(|x| x.h).collect()
    }
    fn monitor_of(&self, at: [i32; 4]) -> Option<usize> {
        self.monitors.iter().position(|(m, _)| at[0] >= m.at[0] && at[0] < m.at[2] && at[1] >= m.at[1] - 1 && at[1] < m.at[3])
    }
    /// Nothing is over the desktop of the monitor where this is.
    fn open_at(&self, at: [i32; 4]) -> bool {
        self.monitor_of(at).and_then(|n| self.covers.get(n)).is_some_and(|c| *c == Cover::Open)
    }
    /// Only while the bars of the player are seen.
    fn feed_listens(&self) -> bool {
        let seen = self.panes.iter().any(|p| p.shown && self.open_at(p.at) && matches!(p.part, Part::Widget(n) if self.view.profile().is_some_and(|x| x.widgets.get(n).is_some_and(|w| w.flag("visualizer")))));
        let on = seen && !self.game && self.feed.news().song.as_ref().is_some_and(|s| s.playing);
        self.feed.listen(on);
        on
    }
    fn main(&self) -> usize {
        self.monitors.iter().position(|m| m.0.main).unwrap_or(0)
    }
    fn tick(&mut self) -> R<()> {
        let second = self.ticked.is_none_or(|t| t.elapsed() >= Duration::from_millis(900));
        if second {
            self.ticked = Some(Instant::now());
        }
        let now: Vec<(Monitor, f32)> = win::monitors().into_iter().map(|m| (m, scale_of(&m))).collect();
        // where the windows may go changes because of us: only the screens themselves count
        if now.iter().map(|m| (m.0.at, m.1.to_bits(), m.0.main, m.0.id)).ne(self.monitors.iter().map(|m| (m.0.at, m.1.to_bits(), m.0.main, m.0.id))) || now.is_empty() {
            // a game that changes the screen has none for a moment, and gives back the one there was
            if now.is_empty() {
                return Ok(());
            }
            self.monitors = now;
            self.layout = true;
            self.covers.clear();
            self.view.screens.clone_from(&self.monitors);
            self.view.edit_screens();
            if self.grab.take().is_some() {
                let _ = unsafe { ReleaseCapture() };
            }
        } else {
            self.monitors = now;
        }
        self.view.screens.clone_from(&self.monitors);
        if self.bars() {
            // asking the bar of Windows how it is moves windows around: hidden is enough to see that it is as we left it
            if self.sure.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                self.sure = Some(Instant::now());
                taskbar::take(&self.home)?;
            } else {
                taskbar::hide();
            }
        }
        if self.bars() || self.swap.is_some() {
            let mut pid = 0;
            if let Some(h) = taskbar::theirs().first() {
                unsafe { GetWindowThreadProcessId(*h, Some(&mut pid)) };
            }
            if pid != 0 && pid != self.explorer.0 {
                unsafe {
                    let _ = UnhookWinEvent(self.explorer.1);
                    self.explorer = (pid, SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(event), pid, 0, WINEVENT_OUTOFCONTEXT));
                }
                self.sure = None;
                self.panes.iter_mut().for_each(|p| p.bar = false); // a new Explorer does not know our bars
            }
        }
        if self.view.config.widgets && !self.view.config.icons {
            taskbar::hide_icons(&self.home)?;
        }
        // the windows
        let open = self.open.look();
        let front = unsafe { GetForegroundWindow() };
        self.used(front, &open);
        self.switch_again(front, &open);
        let was = self.view.front.clone();
        if front != self.hidden && !self.panes.iter().any(|p| p.h == front) && !win::passing(front, win::fills(front, self.monitors.iter().map(|m| m.0))) {
            self.view.front = open.iter().find(|w| w.h == front.0 as isize).cloned();
        }
        let before = self.view.tiles.clone();
        self.view.make_tiles(&open);
        // who called was heard when its window comes to the front or closes
        let calls = self.view.calls.len();
        self.view.calls.retain(|h| *h != front.0 as isize && open.iter().any(|w| w.h == *h));
        if calls != self.view.calls.len() {
            self.dirty(|p| matches!(p, Part::Bar(_) | Part::Dock(_)));
        }
        for t in &self.view.tiles {
            if !t.key.is_empty() && self.asked.insert(t.key.clone()) {
                let _ = self.ask.send((t.key.clone(), if t.target.is_empty() { t.exe.clone() } else { t.target.clone() }, t.exe.clone()));
            }
        }
        if let Some(f) = &self.view.front && self.asked.insert(f.key.clone()) {
            let _ = self.ask.send((f.key.clone(), f.exe.clone(), f.exe.clone()));
        }
        if before != self.view.tiles || was != self.view.front {
            if before.len() != self.view.tiles.len() {
                self.layout = true;
            }
            self.dirty(|p| matches!(p, Part::Bar(_) | Part::Dock(_)));
        }
        // the desktop that was shown for the editor comes a moment after its layer, and takes the keyboard with it
        // (and so does a window that Alt+Tab brought under the layer: what is typed would go where nobody sees)
        if self.view.editor.is_some() && !self.game && (win::is_desktop(front) || self.under_editor(front, &open)) {
            self.focus_editor();
        }
        self.covered(front);
        if !second {
            return Ok(());
        }
        // once everything else is there, so that the first time it opens is as quick as the others
        if self.listed.is_none() && self.view.config.start && self.bars() && !self.panes.is_empty() {
            self.list();
        }
        if let Some(s) = self.swap.as_ref().filter(|_| !self.full) {
            s.sweep(front);
        }
        // the PC
        let (time, pc) = (clock(), self.pc());
        if time != self.view.time {
            self.view.time = time;
            self.dirty(|p| matches!(p, Part::Bar(_)) || live(p));
        }
        if pc != self.view.pc {
            self.view.pc = pc;
            self.dirty(|p| matches!(p, Part::Bar(_) | Part::Dock(_)));
        }
        self.follow(&open);
        if self.feed.news().song.as_ref().is_some_and(|s| s.playing) {
            let l = self.players();
            self.dirty(|p| matches!(p, Part::Words | Part::Edit(_)) || matches!(p, Part::Widget(n) if l.contains(n)));
        }
        if self.view.config.widgets && self.view.config.icons {
            let m = self.monitors[self.main()];
            let aside = taskbar::icons_wide(m.0.work[3] - m.0.work[1]) as f32 / m.1;
            self.layout |= aside != self.view.aside;
            self.view.aside = aside;
        }
        if let Some(i) = &self.icons && tray::tidy(i) {
            self.tray_changed();
        }
        self.calm = win::no_animations();
        self.reserve();
        Ok(())
    }
    /// The monitors that something took whole, for longer than a window needs to find its place: the bars do not leave and come back for
    /// that. A game has it at once.
    fn taken(&mut self, covers: &[Cover]) -> Vec<bool> {
        self.taken.resize(covers.len(), None);
        let mut next = None::<Instant>;
        let l = covers.iter().zip(&mut self.taken).map(|(c, since)| {
            if *c != Cover::Full {
                *since = None;
                return false;
            }
            let until = *since.get_or_insert_with(Instant::now) + MOMENT;
            let yes = self.game || Instant::now() >= until;
            if !yes {
                next = Some(next.map_or(until, |n| n.min(until)));
            }
            yes
        }).collect();
        if let Some(n) = next {
            self.again = Some(self.again.map_or(n, |a| a.min(n)));
        }
        l
    }
    /// Which monitors have something over all of them: there the bars leave, and what nobody sees is not read.
    fn covered(&mut self, front: HWND) {
        let m: Vec<Monitor> = self.monitors.iter().map(|m| m.0).collect();
        let l = win::holders(&m);
        let covers: Vec<Cover> = l.iter().map(|x| x.0).collect();
        if covers != self.covers {
            // the guard has the wallpaper, and decides what a game is
            if let Some(g) = win::find(None, None, w!("DarkHubDeskGuard")) {
                let _ = unsafe { PostMessageW(Some(g), WM_APP + files::LOOK, WPARAM(0), LPARAM(0)) };
            }
            self.covers.clone_from(&covers);
            self.layout |= std::mem::take(&mut self.skipped);
        }
        self.full = l.iter().any(|x| x.1 == Some(front));
        FULL.set(self.full);
        self.watch(front);
        let main = self.main();
        self.button.store(self.view.config.menu && self.covers.contains(&Cover::Open), Relaxed);
        self.key[0].store(self.view.config.start && self.bars(), Relaxed);
        self.key[1].store(self.view.config.files, Relaxed);
        self.key[2].store(self.full, Relaxed);
        // while the desktop is edited Alt+Tab is of Windows: ours would open for what stays behind the layer
        self.key[3].store(self.view.editor.is_none() && self.switches(), Relaxed);
        // DarkHub hears the keys in our place when an administrator is in front
        let keys = self.key.iter().enumerate().fold(0, |k, (n, on)| k | usize::from(on.load(Relaxed)) << n);
        let _ = unsafe { SetPropW(self.hidden, &HSTRING::from(files::KEYS), Some(HANDLE(keys as _))) };
        let taken = self.taken(&covers);
        let (mut back, mut changed) = (vec![], false);
        for p in &mut self.panes {
            if matches!(p.part, Part::Pop | Part::Sub(_) | Part::Tip | Part::Switch) {
                continue;
            }
            let n = m.iter().position(|m| p.at[0] >= m.at[0] && p.at[0] < m.at[2] && p.at[1] >= m.at[1] - 1 && p.at[1] < m.at[3]).unwrap_or(main);
            // the layer of the editor is what has the monitor: only a game takes it away
            let show = if matches!(p.part, Part::Edit(_)) { !self.game } else { !taken[n] };
            if show != p.shown {
                changed = true;
                p.shown = show;
                p.dirty |= show;
                // not the ones just made: a dock with one more program does not blink
                if show && p.born.elapsed().as_secs_f32() > 0.5 {
                    back.push(p.h);
                }
                unsafe {
                    if show && !low(&p.part) {
                        // what had the whole screen may have left others in front
                        let _ = SetWindowPos(p.h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                    let _ = ShowWindow(p.h, if show { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }
        if changed {
            self.raise_layers();
        }
        // widgets of other monitors want news while their monitor is seen
        let seen = self.open_at(m.get(main).map_or([0; 4], |m| m.at)) || self.panes.iter().any(|p| p.shown && low(&p.part) && self.open_at(p.at));
        self.feed.rest(self.game || !seen && self.view.editor.is_none());
        // they leave at once, as a full screen is only theirs, and come back softly
        for p in self.panes.iter().filter(|p| back.contains(&p.h) && !self.calm) {
            let far = if low(&p.part) || matches!(p.part, Part::Edit(_)) { 0.0 } else { 10.0 * p.scale };
            let from = match p.part {
                Part::Dock(n) => match self.view.surfaces()[n].edge {
                    Edge::Left => [-far, 0.0],
                    Edge::Right => [far, 0.0],
                    _ => [0.0, far],
                },
                _ => [0.0, -far],
            };
            self.glide(p, from, [0.0; 2], [0.0, 1.0], COME * 1.6, 0.0);
        }
        // Win+D puts the desktop in front of everything, and of the widgets too, whoever is in front after that
        let Some(desk) = win::desk() else { return };
        let low: Vec<HWND> = self.panes.iter().filter(|p| low(&p.part)).map(|p| p.h).collect();
        let below = |h: &HWND| win::above(desk, *h);
        let put = |h: HWND, after: HWND| _ = unsafe { SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        let hidden = low.iter().any(below);
        let bare = win::clear() && (self.up || hidden);
        if bare {
            if !self.up || hidden {
                // behind what else is ours: an open Start stays in front of the clock
                let ours: Vec<HWND> = self.panes.iter().filter(|p| p.shown && !self::low(&p.part)).map(|p| p.h).collect();
                let last = ours.iter().find(|a| !ours.iter().any(|b| win::above(**a, *b)));
                low.iter().for_each(|h| put(*h, last.copied().unwrap_or(HWND_TOPMOST)));
            }
        } else {
            if self.up {
                low.iter().for_each(|h| put(*h, HWND_NOTOPMOST));
            }
            if win::raised(desk) {
                // a program was opened over that desktop: between the two of them, where the ones already there stay
                let there: Vec<HWND> = std::iter::successors(win::over_it(desk), |h| win::over_it(*h)).take_while(|h| low.contains(h)).collect();
                for h in low.iter().filter(|h| !there.contains(h)) {
                    if let Some(over) = win::over_it(desk) {
                        put(*h, over);
                    }
                }
            } else {
                low.iter().filter(|h| below(h) || win::buried(**h, &low)).for_each(|h| put(*h, HWND_BOTTOM));
            }
        }
        self.up = bare;
    }
    fn see_soon(&mut self) {
        self.look = true;
        self.again.get_or_insert_with(|| Instant::now() + Duration::from_millis(140));
    }
    /// Hears when the window in use grows or moves. Nothing is heard from what already has the whole screen but its end.
    fn watch(&mut self, front: HWND) {
        if self.grows.0 == front {
            return;
        }
        unsafe {
            let _ = UnhookWinEvent(self.grows.1);
            let mut pid = 0;
            let of = GetWindowThreadProcessId(front, Some(&mut pid));
            self.grows = (front, if of == 0 { Default::default() } else { SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(event), pid, of, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) });
        }
    }
    /// What changed on the page is seen at once, without closing anything.
    fn reload(&mut self) {
        // the draft is not thrown away: the end of the editing reads the file again
        if self.view.editor.is_some() {
            return;
        }
        let c = self.home.read().unwrap_or_else(|| self.view.config.clone());
        let Ok(theme) = self.home.themed(&c) else { return };
        self.close_pop();
        self.end_switch();
        if c.tinted != self.view.config.tinted || theme.t.tokens.color != self.view.theme.tokens.color {
            self.asked.clear(); // the icons of the programs have the colour of the theme
        }
        self.weak = weak(&self.home);
        self.view.kit.wear(&theme.t);
        (self.view.theme, self.view.config) = (theme.t, c);
        self.panes.iter_mut().for_each(|p| (p.dirty, p.hits) = (true, vec![]));
        self.look = true;
        // now: the bars that are there are of the ones before
        self.layout = self.arrange().is_err();
    }
    fn playing(&mut self, on: bool) {
        self.game = on;
        self.look = true;
        win::light(on);
        if on {
            self.close_pop();
            self.end_edit(true);
            win::trim();
        }
    }
    fn pc(&mut self) -> Pc {
        let mut p = self.view.pc.clone();
        (p.net, p.bin) = self.feed.news().pc;
        unsafe {
            // the person may change to the headset
            if self.volume.is_none() || self.heard.is_none_or(|t| t.elapsed().as_secs() >= 5) {
                self.heard = Some(Instant::now());
                self.volume = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).and_then(|e| e.GetDefaultAudioEndpoint(eRender, eConsole)).and_then(|d| d.Activate(CLSCTX_ALL, None)).ok();
                let l = lang(&self.home);
                if l != self.view.lang {
                    self.view.lang = l;
                    self.panes.iter_mut().for_each(|p| p.dirty = true);
                }
            }
            p.sound = false;
            if let Some(v) = &self.volume {
                p.sound = true;
                p.volume = (v.GetMasterVolumeLevelScalar().unwrap_or(0.0) * 100.0).round() / 100.0;
                p.mute = v.GetMute().is_ok_and(|m| m.as_bool());
            }
            let mut s = SYSTEM_POWER_STATUS::default();
            p.battery = (GetSystemPowerStatus(&mut s).is_ok() && s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then(|| (f32::from(s.BatteryLifePercent) / 100.0, s.ACLineStatus == 1));
        }
        p
    }

    // ------------------------------------------------------- the windows
    fn pane(&self, part: Part, at: [i32; 4], scale: f32) -> R<Pane> {
        let [w, h] = [(at[2] - at[0]).max(1), (at[3] - at[1]).max(1)];
        let mut ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW;
        if !matches!(part, Part::Pop | Part::Edit(_)) {
            ex |= WS_EX_NOACTIVATE;
        }
        if matches!(part, Part::Clock | Part::Tip) {
            ex |= WS_EX_LAYERED | WS_EX_TRANSPARENT; // the clicks are for what is under it
        }
        if !low(&part) {
            ex |= WS_EX_TOPMOST;
        }
        let window = win::window(w!("DarkHubDeskPane"), ex, WS_POPUP, [at[0], at[1], w, h], Some(heard))?;
        let desc = DXGI_SWAP_CHAIN_DESC1 { Width: w as u32, Height: h as u32, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, Scaling: DXGI_SCALING_STRETCH, ..Default::default() };
        unsafe {
            if matches!(part, Part::Clock | Part::Tip) {
                SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)?;
            }
            // the shade and the animation of opening are of windows, not of the desktop
            let yes = TRUE;
            let _ = DwmSetWindowAttribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, (&raw const yes).cast(), 4);
            let _ = DwmSetWindowAttribute(window, DWMWA_EXCLUDED_FROM_PEEK, (&raw const yes).cast(), 4);
            let f: IDXGIFactory2 = self.view.kit.g.d.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let chain = f.CreateSwapChainForComposition(&self.view.kit.g.d, &desc, None)?;
            let target = self.comp.CreateTargetForHwnd(window, true)?;
            let visual = self.comp.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            self.comp.Commit()?;
            if matches!(part, Part::Dock(_) | Part::Bar(_) | Part::Pop) {
                carry::hear(window);
            }
            Ok(Pane { h: window, part, at, scale, chain, _tree: (target, visual), hits: vec![], hot: None, lit: vec![], born: Instant::now(), from: [0.0; 2], slide: None, over: false, dirty: true, shown: false, bar: false, thumbs: vec![], wave: Wave::default(), wake: [Spring::default(); 3], mouse: 0.0 })
        }
    }
    /// Another size and place for the same window.
    fn resize(&self, p: &mut Pane, at: [i32; 4]) -> Result<()> {
        let [w, h] = [(at[2] - at[0]).max(1), (at[3] - at[1]).max(1)];
        unsafe {
            self.view.kit.g.c.Flush(); // the picture of before is let go
            p.chain.ResizeBuffers(0, w as u32, h as u32, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            SetWindowPos(p.h, None, at[0], at[1], w, h, SWP_NOACTIVATE | SWP_NOZORDER)?;
        }
        // along the dock: down at the side, across at the bottom
        let along = usize::from(p.at[0] == at[0] && p.at[2] == at[2]);
        p.mouse += (p.at[along] - at[along]) as f32 / p.scale;
        (p.at, p.dirty, p.hot) = (at, true, None);
        (p.hits.clear(), p.lit.clear());
        Ok(())
    }
    /// Takes them off the panes: they fade by themselves, out of the way of the mouse and of the keyboard.
    fn leave(&mut self, f: impl Fn(&Part) -> bool) {
        for p in self.panes.extract_if(.., |p| f(&p.part)).collect::<Vec<_>>() {
            self.fade_out(p);
        }
    }
    fn fade_out(&mut self, p: Pane) {
        unsafe {
            // Windows gives the keyboard to the one before when a window ends: this one is still there for a moment
            if GetForegroundWindow() == p.h && !(IsWindowVisible(self.before).as_bool() && !IsIconic(self.before).as_bool() && SetForegroundWindow(self.before).as_bool()) {
                return;
            }
            let ex = GetWindowLongPtrW(p.h, GWL_EXSTYLE) | (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 as isize;
            SetWindowLongPtrW(p.h, GWL_EXSTYLE, ex);
            if self.calm || SetLayeredWindowAttributes(p.h, COLORREF(0), 255, LWA_ALPHA).is_err() {
                return;
            }
        }
        let a = p.come();
        self.glide(&p, [0.0; 2], p.from.map(|x| x * 0.35), [a, 0.0], GO, 0.0);
        self.leaving.push((p, Instant::now(), a));
    }
    /// The small pictures of windows as they come and go. How long until there is something to do; none: nothing moves.
    fn fade(&mut self) -> Option<Duration> {
        self.leaving.retain(|l| l.1.elapsed().as_secs_f32() < GO);
        let mut next = self.leaving.iter().map(|l| Duration::from_secs_f32(GO).saturating_sub(l.1.elapsed())).min();
        for (p, a) in self.leaving.iter().map(|(p, t, a)| (p, a * (1.0 - t.elapsed().as_secs_f32() / GO).max(0.0).powi(3))).chain(self.panes.iter().map(|p| (p, p.come()))) {
            if !p.thumbs.is_empty() && (a < 1.0 || p.born.elapsed().as_secs_f32() < COME * 2.0) {
                p.thumbs(a);
                next = Some(Duration::from_millis(7));
            }
        }
        next
    }
    /// From one place and one light to another in a moment, after `wait`. The card does it by itself: nothing is drawn again.
    fn glide(&self, p: &Pane, from: [f32; 2], to: [f32; 2], light: [f32; 2], time: f32, wait: f32) {
        let go = || -> Result<()> {
            unsafe {
                // 1 - (1 - t)^3, as a cubic
                let curve = |a: f32, b: f32| -> Result<IDCompositionAnimation> {
                    let c = self.comp.CreateAnimation()?;
                    let d = b - a;
                    if wait > 0.0 {
                        c.AddCubic(0.0, a, 0.0, 0.0, 0.0)?;
                    }
                    c.AddCubic(f64::from(wait), a, d * 3.0 / time, -d * 3.0 / (time * time), d / (time * time * time))?;
                    c.End(f64::from(wait + time), b)?;
                    Ok(c)
                };
                p._tree.1.SetOffsetX(&curve(from[0], to[0])?)?;
                p._tree.1.SetOffsetY(&curve(from[1], to[1])?)?;
                let e = self.comp.CreateEffectGroup()?;
                e.SetOpacity(&curve(light[0], light[1])?)?;
                p._tree.1.SetEffect(&e)?;
                self.comp.Commit()
            }
        };
        let _ = go();
    }
    /// Puts every window where it belongs, and makes only the ones whose size is another.
    fn arrange(&mut self) -> R<()> {
        // another section, or a widget more or less: the windows follow their widgets, and not their places in the list
        let ids = idents(self.view.profile().map_or(&[][..], |p| &p.widgets));
        if ids != self.ids {
            let map = remap(&self.ids, &ids);
            for p in self.panes.iter_mut().chain(&mut self.stash) {
                if let Part::Widget(n) = p.part {
                    p.part = Part::Widget(map.get(n).copied().flatten().unwrap_or(usize::MAX));
                    (p.dirty, p.hits) = (true, vec![]);
                }
            }
            self.ids = ids;
        }
        let light = match self.view.config.pace {
            files::Pace::Light => true,
            files::Pace::Auto => self.weak,
            files::Pace::Smooth => false,
        };
        let smooth = self.settled && !self.game && !self.calm && !light && self.view.editor.is_none();
        let mut want = vec![];
        {
            let news = self.feed.news();
            for (m, k) in &self.monitors {
                let l = self.view.place(m, *k, &news);
                if m.main && self.view.editor.is_none() {
                    // the page says which ones, and what to do
                    let out = (self.view.profile().map_or(String::new(), |p| p.id.clone()), self.view.out(m, &l, &news));
                    if self.out.as_ref() != Some(&out) && files::save(&self.home.dir().join(files::OUT), &out).is_ok() {
                        self.out = Some(out);
                    }
                }
                want.extend(l);
            }
        }
        let ms: Vec<Monitor> = self.monitors.iter().map(|m| m.0).collect();
        let covers = win::covers(&ms);
        let taken = self.taken(&covers);
        let hidden = |at: [i32; 4]| ms.iter().zip(&taken).any(|(m, t)| *t && at[0] >= m.at[0] && at[0] < m.at[2] && at[1] >= m.at[1] - 1 && at[1] < m.at[3]);
        let mut old = std::mem::take(&mut self.panes);
        old.append(&mut self.stash);
        let over: Vec<Pane> = old.extract_if(.., |p| matches!(p.part, Part::Pop | Part::Sub(_) | Part::Tip | Part::Switch)).collect();
        // the bars of two monitors are the same part in two places: first the ones that already are where they should
        let mut ready: Vec<Option<Pane>> = want.iter().map(|(part, at, k)| old.iter().position(|p| p.part == *part && p.at == *at && p.scale == *k).map(|n| old.remove(n))).collect();
        self.skipped = false;
        let (mut other, mut new) = (vec![], vec![]);
        for (n, (part, at, k)) in want.into_iter().enumerate() {
            let size = |a: [i32; 4]| (a[2] - a[0], a[3] - a[1]);
            let same = ready[n].take().or_else(|| old.iter().position(|p| p.part == part && size(p.at) == size(at) && p.scale == k).map(|n| old.remove(n)));
            let mut p = match same {
                Some(p) => p,
                // under a game nobody sees it, and the game may only be changing the size of the screen
                None if hidden(at) && !matches!(part, Part::Edit(_)) => {
                    self.skipped = true;
                    continue;
                }
                None => {
                    // a dock with one more program goes on as it was, in the same window: another one would be empty for a moment, and
                    // every maximized window would be told that the place of the dock is free and then that it is not
                    // (a dock at the side keeps its sides; a widget is the same whatever its size)
                    let strip = |a: [i32; 4]| a[3] == at[3] && a[0] < at[2] && a[2] > at[0] || a[0] == at[0] && a[2] == at[2] && a[1] < at[3] && a[3] > at[1];
                    let was = old.iter().position(|p| p.part == part && p.scale == k && (matches!(part, Part::Widget(_)) || strip(p.at))).map(|n| old.remove(n));
                    match was.and_then(|mut p| {
                        let from = [p.at[0], p.at[1]];
                        self.resize(&mut p, at).is_ok().then_some((p, from))
                    }) {
                        Some((mut p, from)) => {
                            other.push(p.h);
                            if smooth && low(&p.part) {
                                let _ = unsafe { SetWindowPos(p.h, None, from[0], from[1], 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
                                p.slide = Some(from.map(|x| Spring::at(x as f32)));
                            }
                            p
                        }
                        None => {
                            let p = self.pane(part, at, k)?;
                            if matches!(p.part, Part::Edit(_)) {
                                self.focus = true;
                            } else if smooth && matches!(p.part, Part::Widget(_) | Part::Words) {
                                new.push(p.h);
                            }
                            p
                        }
                    }
                }
            };
            if p.at != at && smooth && low(&p.part) {
                // `travel` takes it there; one already on its way goes on with its speed
                p.slide.get_or_insert_with(|| [Spring::at(p.at[0] as f32), Spring::at(p.at[1] as f32)]);
                p.at = at;
            } else if p.at != at || !smooth && p.slide.is_some() {
                (p.at, p.slide) = (at, None);
                let _ = unsafe { SetWindowPos(p.h, None, at[0], at[1], 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
            }
            self.panes.push(p);
        }
        // the ones that come do it one after the other, all of them within a moment
        let apart = (0.12 / new.len().saturating_sub(1).max(1) as f32).min(0.04);
        for (n, p) in new.iter().filter_map(|h| self.panes.iter().find(|p| p.h == *h)).enumerate() {
            self.glide(p, [0.0, 10.0 * p.scale], [0.0; 2], [0.0, 1.0], 0.18, n as f32 * apart);
        }
        // the ones that leave fade
        if smooth && !taken.contains(&true) {
            for p in old.extract_if(.., |p| matches!(p.part, Part::Widget(_) | Part::Words)).collect::<Vec<_>>() {
                self.fade_out(p);
            }
        }
        // while something has a whole screen, the ones without a place wait for theirs to come back
        if taken.contains(&true) {
            for p in &mut old {
                p.shown = false;
                let _ = unsafe { ShowWindow(p.h, SW_HIDE) };
            }
            self.stash = old;
        }
        self.panes.extend(over);
        // the dock that had the mouse was made again
        if self.held.is_some_and(|x| self.at(x.0).is_none() || other.contains(&x.0)) {
            self.let_go();
        }
        // what was under the mouse is somewhere else
        self.pressed = self.pressed.filter(|x| !other.contains(&x.0));
        self.narrow();
        // the gallery of the editor shows every one of them alive
        let names: Vec<String> = if self.view.editor.is_some() {
            WIDGETS.map(String::from).into()
        } else {
            self.view.profile().filter(|_| self.view.config.widgets).map(|p| p.widgets.iter().map(|w| w.what.clone()).collect()).unwrap_or_default()
        };
        self.feed.want(names.into_iter(), self.view.memory.lyrics == Some(true), self.view.games_wanted());
        let front = unsafe { GetForegroundWindow() };
        // the new ones do not know yet that they are up
        self.up = false;
        self.covered(front);
        // a bar that was made now is not over the editor
        self.raise_layers();
        self.reserve();
        self.settled |= !self.panes.is_empty();
        if std::mem::take(&mut self.focus) {
            self.focus_editor();
        }
        Ok(())
    }
    fn raise_layers(&self) {
        for p in self.panes.iter().filter(|p| p.shown && matches!(p.part, Part::Edit(_))) {
            let _ = unsafe { SetWindowPos(p.h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
    }
    /// Takes the widgets that move to their places. The card shows the same picture: nothing is drawn again. True: on the way.
    fn travel(&mut self, dt: f32) -> bool {
        let (at_once, mut any) = (self.game || self.calm, false);
        for p in &mut self.panes {
            let Some([x, y]) = &mut p.slide else { continue };
            let way = !at_once && (x.step(p.at[0] as f32, motion::SLIDE, dt, 0.5) | y.step(p.at[1] as f32, motion::SLIDE, dt, 0.5));
            let [x, y] = if way { [x.x.round() as i32, y.x.round() as i32] } else { [p.at[0], p.at[1]] };
            let _ = unsafe { SetWindowPos(p.h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
            if !way {
                p.slide = None;
            }
            any |= way;
        }
        any
    }
    /// A section comes by itself when one of its rules begins to hold, and the one of before when it ends.
    fn follow(&mut self, open: &[apps::Win]) {
        let l: &[Section] = &self.view.config.custom.sections;
        if self.game || self.view.editor.is_some() || l.iter().all(|s| s.when.is_empty()) {
            return;
        }
        let (programs, minute) = (apps::exes(open), self.view.time.hour * 60 + self.view.time.minute);
        let monitors: Vec<String> = self.monitors.iter().filter(|m| !m.0.main).map(|m| m.0.name()).collect();
        let due = sections::due(l, &sections::Now { minute, programs: &programs, monitors: &monitors }).map(String::from);
        let now = self.view.profile().map_or(String::new(), |p| p.id.clone());
        let was = self.view.memory.profile.clone();
        if self.view.memory.follow(due.as_deref(), &now) {
            self.view.memory.save(&self.home);
        }
        if was != self.view.memory.profile {
            self.layout = true;
            self.dirty(|_| true);
        }
    }
    /// At rest only the panel of the dock takes the mouse: around it are the windows of the person.
    fn narrow(&mut self) {
        let all = self.view.surfaces();
        for p in &self.panes {
            let Part::Dock(n) = p.part else { continue };
            let (w, h) = ((p.at[2] - p.at[0]) as f32 / p.scale, (p.at[3] - p.at[1]) as f32 / p.scale);
            let mut b = if p.wave.up > 0.0 { [0.0, 0.0, w, h] } else { self.view.dock_box(&all[n], w, h) };
            // the edge that calls it back
            if p.wave.away >= 1.0 {
                match all[n].edge {
                    Edge::Left => (b[0], b[2]) = (0.0, 3.0),
                    Edge::Right => (b[0], b[2]) = (w - 3.0, w),
                    _ => b[1] = h - 3.0,
                }
            }
            let b = b.map(|x| (x * p.scale).round() as i32);
            unsafe { SetWindowRgn(p.h, Some(CreateRectRgn(b[0], b[1], b[2], b[3])), false) };
        }
    }
    /// The place of the bars, so that maximized windows stop at them. Windows forgets it when Explorer starts again.
    fn reserve(&mut self) {
        let all = self.view.surfaces();
        let hides = self.view.config.dock_hides;
        for p in &mut self.panes {
            let (edge, tall) = match p.part {
                Part::Bar(n) => (all[n].edge, all[n].size),
                Part::Dock(_) if hides => {
                    if std::mem::take(&mut p.bar) {
                        taskbar::ask(ABM_REMOVE, &mut APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: p.h, ..Default::default() });
                    }
                    continue;
                }
                Part::Dock(n) => (if all[n].edge.side() { all[n].edge } else { Edge::Bottom }, self.view.dock_tall(&all[n])),
                _ => continue,
            };
            let Some(m) = self.monitors.iter().map(|m| m.0).find(|m| p.at[0] >= m.at[0] && p.at[0] < m.at[2] && p.at[3] > m.at[1] && p.at[3] <= m.at[3]) else { continue };
            let size = (tall * p.scale).round() as i32;
            let mut rc = RECT { left: m.at[0], top: m.at[1], right: m.at[2], bottom: m.at[3] };
            let (uedge, there) = match edge {
                Edge::Top => {
                    rc.bottom = p.at[1] + size;
                    (ABE_TOP, m.work[1] >= rc.bottom)
                }
                Edge::Left => {
                    rc.right = p.at[0] + size;
                    (ABE_LEFT, m.work[0] >= rc.right)
                }
                Edge::Right => {
                    rc.left = p.at[2] - size;
                    (ABE_RIGHT, m.work[2] <= rc.left)
                }
                Edge::Bottom => {
                    rc.top = p.at[3] - size;
                    (ABE_BOTTOM, m.work[3] <= rc.top)
                }
            };
            if p.bar && there {
                continue;
            }
            let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: p.h, uCallbackMessage: WM_APP + EDGE, uEdge: uedge, rc, ..Default::default() };
            if p.bar {
                taskbar::ask(ABM_REMOVE, &mut d); // an Explorer that started again may know it only by half
            }
            taskbar::ask(ABM_NEW, &mut d);
            taskbar::ask(ABM_SETPOS, &mut d);
            p.bar = true;
        }
    }

    // --------------------------------------------------- what others said
    fn told(&mut self) {
        if self.lost.1 <= Instant::now() {
            // the cover of a new game takes a moment to come
            self.lost.0.drain(..).for_each(|k| _ = self.asked.remove(&k));
        }
        let cover = {
            let mut n = self.feed.news();
            for g in n.faces() {
                let ([cover, icon], has) = (g.keys(), |p: &Path| !p.as_os_str().is_empty());
                let job: Art = if has(&g.cover) {
                    (cover, Ok(g.cover.clone()), has(&g.icon).then(|| (icon, g.icon.clone())))
                } else if has(&g.icon) {
                    (icon, Ok(g.icon.clone()), None)
                } else {
                    continue;
                };
                if self.asked.insert(job.0.clone()) {
                    let _ = self.art.0.send(job);
                }
            }
            n.cover.take()
        };
        match cover {
            Some(c) if c.is_empty() => _ = self.view.kit.pictures.borrow_mut().remove("cover"),
            Some(c) => _ = self.art.0.send(("cover".into(), Err(c), None)),
            None => {}
        }
        // a line more or less in a widget moves the ones below it
        self.layout = true;
        self.dirty(|p| live(p) || matches!(p, Part::Bar(_)));
    }
    /// Covers that were opened go on the card.
    fn hung(&mut self) {
        while let Ok((key, px)) = self.art.1.try_recv() {
            let b = px.and_then(|(px, size)| self.view.kit.bitmap(&px, size).ok());
            let mut all = self.view.kit.pictures.borrow_mut();
            all.remove(&key);
            match b {
                Some(b) => _ = all.insert(key, b),
                None if key != "cover" => {
                    self.lost.0.push(key);
                    self.lost.1 = Instant::now() + Duration::from_secs(60);
                }
                None => {}
            }
        }
        self.dirty(live);
    }
    fn tray_changed(&mut self) {
        let Some(all) = &self.icons else { return };
        self.view.icons = all.lock().map(|l| l.clone()).unwrap_or_default();
        let mut p = self.view.kit.pictures.borrow_mut();
        p.retain(|k, _| k.strip_prefix("tray:").is_none_or(|n| self.view.icons.iter().any(|i| i.stamp.to_string() == n)));
        for i in &self.view.icons {
            if let Some((px, size)) = &i.px && !p.contains_key(&format!("tray:{}", i.stamp)) && let Ok(b) = self.view.kit.bitmap(px, *size) {
                p.insert(format!("tray:{}", i.stamp), b);
            }
        }
        drop(p);
        self.dirty(|p| *p == Part::Pop);
        let Some(p) = self.panes.iter().find(|p| p.part == Part::Pop).filter(|p| matches!(self.view.pop, Some(Pop::Tray)) && unsafe { GetForegroundWindow() } == p.h) else { return };
        // one more, or one less, may ask for another size: open again at once, over the same button
        let [w, h] = self.view.pop_size([4000.0; 2]).map(|x| (x * p.scale).ceil() as i32);
        let far = |b: &[i32; 4]| (b[0] + b[2] - p.at[0] - p.at[2]).abs() + (b[1] + b[3] - p.at[1] - p.at[3]).abs();
        let by = self.panes.iter().flat_map(|b| b.hits.iter().filter(|h| matches!(h.act, Act::Tray)).map(|h| self.on_screen(b, h.at))).min_by_key(far);
        if [p.at[2] - p.at[0], p.at[3] - p.at[1]] != [w, h] && let Some(by) = by {
            let calm = std::mem::replace(&mut self.calm, true);
            let _ = self.pop(Pop::Tray, by);
            self.calm = calm;
        }
    }
    fn met(&mut self) {
        while let Ok(f) = self.faces.try_recv() {
            self.view.names.insert(f.key.clone(), f.name);
            if f.lost {
                self.view.lost.insert(f.key.clone());
            }
            if let Some((mut px, size)) = f.px {
                if self.view.config.tinted {
                    let c = self.view.kit.ink(kit::Ink::Corona);
                    apps::tint(&mut px, [c.r, c.g, c.b]);
                }
                if let Ok(b) = self.view.kit.bitmap(&px, size) {
                    self.view.kit.pictures.borrow_mut().insert(f.key, b);
                }
            }
        }
        self.look = true;
        let start = matches!(self.view.pop, Some(Pop::Start));
        self.dirty(|p| matches!(p, Part::Bar(_) | Part::Dock(_) | Part::Switch) || start && *p == Part::Pop);
    }
    fn copy_soon(&self) {
        unsafe { SetTimer(Some(self.hidden), COPIED, 400, None) };
    }
    fn clipboard(&self) -> Option<String> {
        unsafe {
            OpenClipboard(Some(self.hidden)).ok()?;
            let t = GetClipboardData(13).ok().and_then(|h| {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g).cast::<u16>();
                if p.is_null() {
                    return None;
                }
                let n = GlobalSize(g) / 2;
                let s: Vec<u16> = std::slice::from_raw_parts(p, n.min(20_000)).iter().take_while(|c| **c != 0).copied().collect();
                let _ = GlobalUnlock(g);
                (s.len() < 20_000).then(|| String::from_utf16_lossy(&s))
            });
            let _ = CloseClipboard();
            t
        }
    }
    /// The last texts that were copied, only in the memory of this program. What a password manager copies is not looked at.
    fn copied(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hidden), COPIED);
            let named = |n: PCWSTR| IsClipboardFormatAvailable(RegisterClipboardFormatW(n)).is_ok();
            if named(w!("ExcludeClipboardContentFromMonitorProcessing")) || named(w!("Clipboard Viewer Ignore")) {
                return;
            }
            if OpenClipboard(Some(self.hidden)).is_err() {
                return self.copy_soon();
            }
            let history = w!("CanIncludeInClipboardHistory");
            let kept = !named(history) || GetClipboardData(RegisterClipboardFormatW(history)).is_ok_and(|h| wanted(HGLOBAL(h.0)));
            let _ = CloseClipboard();
            if !kept {
                return;
            }
            if let Some(t) = self.clipboard().filter(|t| !t.trim().is_empty()) {
                self.view.clips.retain(|c| *c != t);
                self.view.clips.insert(0, t);
                self.view.clips.truncate(8);
                self.layout = true;
                self.dirty(live);
            }
        }
    }
    fn copy(&self, t: &str) {
        unsafe {
            if OpenClipboard(Some(self.hidden)).is_err() {
                return;
            }
            let u: Vec<u16> = t.encode_utf16().chain([0]).collect();
            let _ = EmptyClipboard();
            if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) {
                let p = GlobalLock(g).cast::<u16>();
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
                    let _ = GlobalUnlock(g);
                    let _ = SetClipboardData(13, Some(HANDLE(g.0)));
                }
            }
            let _ = CloseClipboard();
        }
    }

    // ---------------------------------------------------------- the mouse
    fn at(&self, h: HWND) -> Option<usize> {
        self.panes.iter().position(|p| p.h == h)
    }
    fn hit(&self, n: usize, [x, y]: [i32; 2]) -> Option<usize> {
        let p = &self.panes[n];
        let at = [x as f32 / p.scale, y as f32 / p.scale];
        // the last one drawn is on top
        p.hits.iter().rposition(|h| kit::inside(h.at, at))
    }
    fn moved(&mut self, h: HWND, xy: [i32; 2]) {
        let Some(n) = self.at(h) else { return };
        if !self.panes[n].over {
            self.panes[n].over = true;
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = unsafe { TrackMouseEvent(&mut t) };
        }
        self.point(h, xy);
        if let Some((n, of)) = self.at(h).and_then(|n| Some((n, self.layer(n)?))) {
            let at = self.dip(n, xy);
            let did = self.view.edit_move(of, at, keys(), &self.feed.news());
            self.did(did);
        }
    }
    /// The mouse is there, with or without something in its hand.
    fn point(&mut self, h: HWND, xy: [i32; 2]) {
        let Some(n) = self.at(h) else { return };
        self.left = None;
        if self.panes[n].part == Part::Pop {
            let p = &self.panes[n];
            // Windows tells of a move when a window opens under a pointer that is still
            if self.still == Some([p.at[0] + xy[0], p.at[1] + xy[1]]) {
                return;
            }
            self.still = None;
        }
        if let Part::Dock(d) = self.panes[n].part {
            // along the dock: down one at the side
            let all = self.view.surfaces();
            let a = usize::from(all[d].edge.side());
            let x = xy[a] as f32 / self.panes[n].scale;
            self.panes[n].mouse = x;
            self.panes[n].dirty = true;
            if let Some((held, from, pin, carried)) = &mut self.held && *held == h {
                *carried |= (xy[a] - *from).abs() > 10;
                if *carried {
                    let long = (self.panes[n].at[a + 2] - self.panes[n].at[a]) as f32 / self.panes[n].scale;
                    let to = self.view.pin_at(&all[d], long, x);
                    if to != *pin && let Some(l) = &mut self.view.memory.pins && *pin < l.len() && to < l.len() {
                        let p = l.remove(*pin);
                        l.insert(to, p);
                        *pin = to;
                        self.look = true;
                    }
                }
            }
        }
        let mut hot = self.hit(n, xy);
        // out of the lines, Enter still opens the one that was chosen
        if hot.is_none() && self.panes[n].part == Part::Pop && !self.view.typed.query.is_empty() {
            hot = self.panes[n].hot;
        }
        if hot != self.panes[n].hot {
            self.panes[n].hot = hot;
            self.panes[n].dirty = true;
            self.pointed = hot.map(|_| (h, Instant::now()));
            self.leave(|p| *p == Part::Tip);
            let Some(n) = self.at(h) else { return };
            let app = hot.and_then(|i| match &self.panes[n].hits[i].act {
                Act::App(a) => Some(a.clone()),
                _ => None,
            });
            if matches!(self.panes[n].part, Part::Pop | Part::Sub(_)) {
                self.turn = Some((h, Instant::now()));
            } else {
                self.rest = app.map(|a| (a, Instant::now()));
            }
        }
    }
    fn gone(&mut self, h: HWND) {
        let Some(n) = self.at(h) else { return };
        let p = &mut self.panes[n];
        let typed = p.part == Part::Pop && !self.view.typed.query.is_empty();
        (p.over, p.hot, p.dirty) = (false, typed.then_some(0), true);
        (self.rest, self.pointed) = (None, None);
        self.leave(|p| *p == Part::Tip);
        self.left = Some(Instant::now());
    }
    /// The dock wakes up under the mouse, and leaves when a window needs its place. True: it is still on the way.
    fn wave(&mut self, dt: f32) -> bool {
        let docks: Vec<(usize, usize)> = self.panes.iter().enumerate().filter(|p| p.1.shown).filter_map(|(n, p)| if let Part::Dock(d) = p.part { Some((n, d)) } else { None }).collect();
        let all = if docks.is_empty() { return false } else { self.view.surfaces() };
        docks.into_iter().fold(false, |any, (n, d)| self.wave_of(n, &all[d], dt) | any)
    }
    fn wave_of(&mut self, n: usize, s: &desk_model::shell::Surface, dt: f32) -> bool {
        let over = self.panes[n].over;
        let mut away = 0.0;
        if self.view.config.dock_hides && self.view.editor.is_none() && !over && !self.panes.iter().any(|p| p.part == Part::Pop) {
            let p = &self.panes[n];
            let b = self.view.dock_box(s, (p.at[2] - p.at[0]) as f32 / p.scale, (p.at[3] - p.at[1]) as f32 / p.scale).map(|x| (x * p.scale) as i32);
            let b = [b[0] + p.at[0], b[1] + p.at[1], b[2] + p.at[0], b[3] + p.at[1]];
            // the windows of the dock are the ones that count, in front or not
            for h in self.view.tiles.iter().filter(|_| !self.up).flat_map(|t| &t.open).map(|w| HWND(w.0 as _)) {
                let mut r = RECT::default();
                if unsafe { GetWindowRect(h, &mut r).is_ok() && !IsIconic(h).as_bool() } && r.left < b[2] && r.right > b[0] && r.top < b[3] && r.bottom > b[1] {
                    away = 1.0;
                }
            }
        }
        let was = self.panes[n].wave;
        let to = f32::from(u8::from(over));
        let calm = self.calm;
        let go = |s: &mut Spring, to: f32, f: motion::Feel, near: f32| {
            if calm {
                *s = Spring::at(to);
            } else {
                s.step(to, f, dt, near);
            }
            s.x
        };
        let p = &mut self.panes[n];
        let [up, x, gone] = &mut p.wake;
        // asleep it wakes up where the mouse came in; awake it follows without the steps of the mouse
        if was.up < 0.02 {
            *x = Spring::at(p.mouse);
        }
        let near = if over { motion::WAKE } else { motion::REST };
        p.wave = Wave { up: go(up, to, near, 0.002).clamp(0.0, 1.0), x: go(x, p.mouse, motion::FOLLOW, 0.1), away: go(gone, away, motion::WAKE, 0.002).clamp(0.0, 1.0) };
        let now = p.wave;
        let moved = was != now;
        if moved {
            self.panes[n].dirty = true;
            if (was.up > 0.0) != (now.up > 0.0) || (was.away >= 1.0) != (now.away >= 1.0) {
                self.narrow();
            }
        }
        moved
    }
    /// The small pictures of the windows of a program, after the mouse rests on it.
    fn hover(&mut self) {
        if let Some((app, since)) = self.rest.clone() && since.elapsed() > Duration::from_millis(420) && self.held.is_none() && !matches!(self.view.pop, Some(Pop::Menu(_) | Pop::Tray | Pop::Start)) {
            self.rest = None;
            let open = self.view.tile(&app).map(|t| t.open.clone()).unwrap_or_default();
            if open.is_empty() {
                self.close_pop();
            } else if let Some(b) = self.where_is(&app) {
                let _ = self.pop_windows(open, b);
            }
        }
        if let Some((h, since)) = self.pointed && since.elapsed() > Duration::from_millis(550) {
            self.pointed = None;
            let _ = self.name(h);
        }
        // a line that opens another menu opens it; on the way to that one the mouse may cross others
        if let Some((h, since)) = self.turn && since.elapsed() > Duration::from_millis(190) {
            self.turn = None;
            if matches!(self.view.pop, Some(Pop::Menu(_))) && let Some(n) = self.at(h) && let Some(hit) = self.panes[n].hot.and_then(|i| self.panes[n].hits.get(i)) {
                let (level, act, at) = (level(&self.panes[n].part), hit.act.clone(), self.on_screen(&self.panes[n], hit.at));
                match act {
                    Act::Sub(key) if self.view.subs.get(level) == Some(&key) => {}
                    Act::Sub(key) => self.sub(&key, at),
                    _ => self.close_subs(level),
                }
            }
        }
        if self.left.is_some_and(|t| t.elapsed() > Duration::from_millis(280)) {
            self.left = None;
            if matches!(self.view.pop, Some(Pop::Windows(..))) && !self.panes.iter().any(|p| p.over) {
                self.close_pop();
            }
        }
    }
    /// Says in words what is under the mouse. The dock does it by itself.
    fn name(&mut self, h: HWND) -> R<()> {
        let Some(p) = self.at(h).map(|n| &self.panes[n]).filter(|p| !matches!(p.part, Part::Dock(_))) else { return Ok(()) };
        let Some(hit) = p.hot.and_then(|i| p.hits.get(i)).filter(|h| !h.tip.is_empty()) else { return Ok(()) };
        let (at, k) = (self.on_screen(p, hit.at), p.scale);
        self.view.tip = hit.tip.lines().next().unwrap_or_default().chars().take(90).collect();
        let w = ((self.view.kit.wide(&self.view.tip, kit::Face::Medium, 12.0)[0] + 22.0) * k).ceil() as i32;
        let (tall, gap) = ((25.0 * k) as i32, (6.0 * k) as i32);
        let Some((m, _)) = nearest(&self.monitors, at) else { return Ok(()) };
        let x = ((at[0] + at[2] - w) / 2).clamp(m.at[0] + gap, (m.at[2] - w - gap).max(m.at[0] + gap));
        let y = if at[1] - m.at[1] > (m.at[3] - m.at[1]) / 2 { at[1] - tall - gap } else { at[3] + gap };
        let mut p = self.pane(Part::Tip, [x, y, x + w, y + tall], k)?;
        p.shown = true;
        if !self.calm {
            self.glide(&p, [0.0; 2], [0.0; 2], [0.0, 1.0], COME, 0.0);
        }
        let _ = unsafe { ShowWindow(p.h, SW_SHOWNA) };
        self.panes.push(p);
        Ok(())
    }
    /// The place of a program on the screen.
    fn where_is(&self, app: &str) -> Option<[i32; 4]> {
        self.panes.iter().filter(|p| p.over).find_map(|p| p.hits.iter().find(|h| matches!(&h.act, Act::App(a) if a == app)).map(|h| self.on_screen(p, h.at)))
    }
    fn on_screen(&self, p: &Pane, b: [f32; 4]) -> [i32; 4] {
        let b = b.map(|x| (x * p.scale) as i32);
        [b[0] + p.at[0], b[1] + p.at[1], b[2] + p.at[0], b[3] + p.at[1]]
    }
    fn down(&mut self, h: HWND, xy: [i32; 2]) {
        let Some(n) = self.at(h) else { return };
        let hit = self.hit(n, xy);
        // on the layer of the editor what is under no button is taken by the hand
        if let Some(of) = self.layer(n) && hit.is_none() {
            let at = self.dip(n, xy);
            (self.grab, self.pressed) = (Some(h), None);
            unsafe { SetCapture(h) };
            let did = self.view.edit_down(of, at, keys(), &self.feed.news());
            return self.did(did);
        }
        self.pressed = Some((h, hit.unwrap_or(usize::MAX)));
        if let (Part::Dock(d), Some(i)) = (&self.panes[n].part, hit) && let Act::App(a) = &self.panes[n].hits[i].act && let Some(pin) = self.view.tiles.iter().position(|t| t.pinned && t.key == *a) {
            let from = xy[usize::from(self.view.surfaces()[*d].edge.side())];
            self.held = Some((h, from, pin, false));
            unsafe { SetCapture(h) };
        }
    }
    /// The mouse is of another window now, or what it held is gone: the pin stays where it was taken to.
    fn let_go(&mut self) {
        if self.held.take().is_some_and(|x| x.3) {
            self.view.memory.save(&self.home);
        }
        if self.grab.take().is_some() {
            let did = self.view.edit_lost();
            self.did(did);
        }
    }
    fn up(&mut self, h: HWND, xy: [i32; 2]) {
        // taken before it is let go: Windows tells of that while we are busy
        if self.grab.take().is_some() {
            let _ = unsafe { ReleaseCapture() };
            let did = self.view.edit_up(&self.feed.news());
            return self.did(did);
        }
        let from = self.pressed.take();
        if let Some((_, _, _, carried)) = self.held.take() {
            let _ = unsafe { ReleaseCapture() };
            if carried {
                return self.view.memory.save(&self.home);
            }
        }
        let Some(n) = self.at(h) else { return };
        let Some(i) = self.hit(n, xy) else { return };
        // pressed on one button, or on nothing, and let go on another: the person gave up
        if from.is_some_and(|f| f != (h, i) && self.at(f.0).is_some()) {
            return;
        }
        let hit = &self.panes[n].hits[i];
        let (act, at) = (hit.act.clone(), self.on_screen(&self.panes[n], hit.at));
        if let Act::Tool(t) = &act && let Some(of) = self.layer(n) {
            let did = self.view.edit_do(of, t, &self.feed.news());
            return self.did(did);
        }
        self.act(act, at);
    }
    fn middle(&mut self, h: HWND, xy: [i32; 2]) {
        let Some(n) = self.at(h) else { return };
        match self.hit(n, xy).map(|i| self.panes[n].hits[i].act.clone()) {
            Some(Act::App(a)) => self.act(Act::Again(a), [0; 4]),
            Some(Act::Window(w)) => self.act(Act::Shut(w), [0; 4]),
            Some(Act::Volume) => self.act(Act::Volume, [0; 4]),
            _ => {}
        }
    }
    fn wheel(&mut self, h: HWND, turns: i16, [x, y]: [i32; 2]) {
        let step = steps(&mut self.turned, turns);
        if self.view.editor.is_some() {
            // the wheel comes with its place on the screen, and not always to the window that is under it
            let under = (0..self.panes.len()).find_map(|n| {
                let (of, a) = (self.layer(n)?, self.panes[n].at);
                (x >= a[0] && x < a[2] && y >= a[1] && y < a[3]).then(|| (of, self.dip(n, [x - a[0], y - a[1]])))
            });
            if let Some((of, at)) = under.filter(|_| step != 0) {
                let did = self.view.edit_wheel(of, at, step, &self.feed.news());
                self.did(did);
            }
            return;
        }
        let Some(p) = self.at(h).map(|n| &self.panes[n]).filter(|_| step != 0) else { return };
        if matches!(p.part, Part::Bar(_)) && let Some(v) = &self.volume && p.hot.is_some_and(|i| p.hits.get(i).is_some_and(|h| matches!(h.act, Act::Volume))) {
            unsafe {
                let now = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                let _ = v.SetMasterVolumeLevelScalar((now + step as f32 * 0.02).clamp(0.0, 1.0), std::ptr::null());
            }
            self.ticked = None;
        }
        if p.part == Part::Pop && matches!(self.view.pop, Some(Pop::Start)) && self.view.typed.query.is_empty() && self.view.typed.all {
            self.scroll(-step as isize * 2);
        }
    }
    fn menu(&mut self, h: HWND, xy: [i32; 2]) {
        let Some(n) = self.at(h).filter(|n| self.layer(*n).is_none()) else { return };
        let hit = self.hit(n, xy).map(|i| (self.panes[n].hits[i].act.clone(), self.panes[n].hits[i].at));
        let at = hit.as_ref().map_or([xy[0] + self.panes[n].at[0], xy[1] + self.panes[n].at[1], xy[0] + self.panes[n].at[0], xy[1] + self.panes[n].at[1]], |x| self.on_screen(&self.panes[n], x.1));
        let part = self.panes[n].part.clone();
        let v = &self.view;
        if matches!(part, Part::Widget(_)) && v.config.menu && !hit.as_ref().is_some_and(|x| matches!(x.0, Act::App(_) | Act::Icon(..))) && !self.sings(&part) {
            let p = self.panes[n].at;
            return self.on_desktop([p[0] + xy[0], p[1] + xy[1]]);
        }
        if let Some(l) = hit.as_ref().and_then(|x| v.spot_items(&x.0, apps::hub().is_some())) {
            let _ = self.pop(Pop::Menu(l), at);
            return;
        }
        let l: Vec<(&'static str, String, Act)> = match hit.map(|x| x.0) {
            Some(Act::Icon(owner, id)) => {
                if let Some(i) = v.icons.iter().find(|i| (i.owner, i.id) == (owner, id)) {
                    tray::click(i, tray::Click::Right, [at[0], at[1]]);
                }
                return self.close_pop();
            }
            Some(Act::App(a)) => {
                let Some(l) = v.tile(&a).map(|t| v.app_items(t)) else { return };
                let _ = self.pop(Pop::Menu(l), at);
                return;
            }
            Some(Act::Launch(id)) => {
                let Some(a) = v.apps.iter().find(|a| a.id == id) else { return };
                let (kept, dock) = (v.memory.start.contains(&a.key()), v.memory.pins.iter().flatten().any(|p| p.key == a.key()));
                let mut l = vec![("ExternalLink", v.tx("Abrir", "Open").to_string(), Act::Launch(id.clone()))];
                if a.exe.to_lowercase().ends_with(".exe") {
                    l.push(("Shield", v.tx("Abrir como administrador", "Open as administrator").into(), Act::Admin(id.clone())));
                }
                l.push(("Pin", v.tx(if kept { "Tirar do Iniciar" } else { "Fixar no Iniciar" }, if kept { "Take off Start" } else { "Pin to Start" }).into(), Act::Keep(id.clone())));
                if !dock {
                    l.push(("Plus", v.tx("Manter na dock", "Keep on the dock").into(), Act::Dock(id)));
                }
                l
            }
            _ if matches!(part, Part::Pop | Part::Sub(_)) => return,
            _ if matches!(part, Part::Widget(_) | Part::Words) => {
                let on = v.memory.lyrics == Some(true);
                if !self.sings(&part) && part != Part::Words {
                    return;
                }
                vec![("ListMusic", v.tx(if on { "Esconder a letra" } else { "Mostrar a letra (lrclib.net)" }, if on { "Hide the words" } else { "Show the words (lrclib.net)" }).into(), Act::Words(!on))]
            }
            _ => self.house(),
        };
        let _ = self.pop(menu(l), at);
    }
    /// A player that may show the words.
    fn sings(&self, part: &Part) -> bool {
        self.view.profile().zip(match part { Part::Widget(n) => Some(*n), _ => None }).is_some_and(|(p, n)| p.widgets.get(n).is_some_and(|w| w.flag("lyrics")))
    }
    /// The menu of the mark.
    fn house(&self) -> Vec<(&'static str, String, Act)> {
        let v = &self.view;
        let line = || ("", String::new(), Act::Bars);
        let mut l = vec![];
        if let Some(h) = apps::hub() {
            l.extend([("DarkHubMark", v.tx("Abrir o DarkHub", "Open DarkHub").to_string(), Act::Open(h.to_string_lossy().into_owned(), String::new())), line()]);
        }
        l.extend([
            ("Settings", v.tx("Configurações do Windows", "Windows settings").into(), Act::Open("ms-settings:".into(), String::new())),
            ("Activity", v.tx("Gerenciador de Tarefas", "Task Manager").into(), Act::Open("taskmgr.exe".into(), String::new())),
            line(),
            ("Undo2", v.tx("Voltar à barra do Windows", "Back to the bar of Windows").into(), Act::Bars),
            line(),
        ]);
        l.extend(self.energy());
        l
    }
    fn energy(&self) -> Vec<(&'static str, String, Act)> {
        let v = &self.view;
        vec![
            ("Lock", v.tx("Bloquear", "Lock").into(), Act::Lock),
            ("LogOut", v.tx("Sair da conta", "Sign out").into(), Act::Power("/l")),
            ("Moon", v.tx("Suspender", "Sleep").into(), Act::Sleep),
            ("RotateCcw", v.tx("Reiniciar", "Restart").into(), Act::Power("/r")),
            ("Power", v.tx("Desligar", "Shut down").into(), Act::Power("/s")),
        ]
    }

    // ---------------------------------------------------- the Start menu
    /// Folders open in our explorer, unless the person prefers the one of Windows.
    fn open(&self, target: &str, args: &str) {
        match self.swap.as_ref().and_then(|s| Some((s, apps::folders()?, apps::for_ours(target, args)?))) {
            Some((s, f, args)) => s.open(&f, args),
            None => apps::open(target, args),
        }
    }
    /// `by`: the button that asked for it; none for the Windows key.
    fn start(&mut self, by: Option<[i32; 4]>) {
        if matches!(self.view.pop, Some(Pop::Start)) {
            return self.close_pop();
        }
        if !self.view.config.start {
            self.close_pop();
            return apps::press(self.hidden, &[VK_LWIN]);
        }
        let Some(m) = by.and_then(|b| nearest(&self.monitors, b)).or(self.monitors.get(self.main()).copied()).map(|m| m.0) else { return };
        // over the middle of the dock, or over the button of the bar
        let all = self.view.surfaces();
        let at = self.panes.iter().filter(|p| nearest(&self.monitors, p.at).is_some_and(|x| x.0.at == m.at)).find_map(|p| match p.part {
            Part::Dock(n) => Some(self.on_screen(p, self.view.dock_box(&all[n], (p.at[2] - p.at[0]) as f32 / p.scale, (p.at[3] - p.at[1]) as f32 / p.scale))),
            Part::Bar(_) => p.hits.iter().find(|h| matches!(h.act, Act::Start)).map(|h| self.on_screen(p, h.at)).map(|b| [b[0], p.at[1], b[2], p.at[3]]),
            _ => None,
        });
        let middle = (m.at[0] + m.at[2]) / 2;
        self.view.typed = Default::default();
        let _ = self.pop(Pop::Start, at.or(by).unwrap_or([middle, m.work[3], middle, m.work[3]]));
        self.see();
        if self.listed.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            self.list();
        }
    }
    /// The Start menu of Windows opened all the same (a key that we did not hear, a program that asked for it): it is closed, and ours
    /// takes its place once it is gone. Before that Windows gives the keyboard to nobody else.
    fn instead(&mut self, h: HWND) {
        // without the key, the person has the one of Windows
        if self.key[0].load(Relaxed) && !win::cloaked(h) {
            self.closing = Some(Instant::now());
            apps::press_with(&[VK_LWIN]);
        }
    }
    fn in_its_place(&mut self) {
        if self.closing.take().is_some_and(|t| t.elapsed() < Duration::from_secs(2)) && !matches!(self.view.pop, Some(Pop::Start)) {
            self.start(None);
        }
    }
    /// Asks for the programs of the PC, on a thread of its own.
    fn list(&mut self) {
        self.listed = Some(Instant::now());
        let (tx, to) = (self.apps.0.clone(), self.hidden.0 as isize);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _ = tx.send(start::apps());
            unsafe { CoUninitialize() };
            let _ = unsafe { PostMessageW(Some(HWND(to as _)), WM_APP + APPS, WPARAM(0), LPARAM(0)) };
        });
    }
    fn listed(&mut self) {
        while let Ok(l) = self.apps.1.try_recv() {
            if !l.is_empty() && l != self.view.apps {
                self.view.apps = l;
                self.see();
            }
        }
    }
    /// Something else is seen in the menu: draws it, and asks for the icons that are missing.
    fn see(&mut self) {
        let size = self.start_size();
        self.view.typed.skip = self.view.typed.skip.min(self.view.deepest(size));
        for n in self.view.shown(size) {
            let a = &self.view.apps[n];
            if self.asked.insert(a.face()) {
                let _ = self.ask.send((a.face(), a.target(), a.exe.clone()));
            }
        }
        self.dirty(|p| *p == Part::Pop);
    }
    fn start_size(&self) -> [f32; 2] {
        self.panes.iter().find(|p| p.part == Part::Pop).map_or_else(|| self.view.start_size(), |p| [(p.at[2] - p.at[0]) as f32 / p.scale, (p.at[3] - p.at[1]) as f32 / p.scale])
    }
    fn scroll(&mut self, by: isize) {
        self.view.typed.skip = self.view.typed.skip.saturating_add_signed(by);
        self.see();
    }
    fn typed(&mut self, c: u32) {
        if self.view.editor.is_some() {
            if let Some(c) = char::from_u32(c).filter(|c| !c.is_control()) {
                let did = self.view.edit_char(c);
                self.did(did);
            }
            return;
        }
        if !matches!(self.view.pop, Some(Pop::Start)) {
            return;
        }
        let q = &mut self.view.typed.query;
        match c {
            8 => _ = q.pop(),
            // Ctrl + Backspace
            0x7F => {
                let to = q.trim_end().rfind(' ').map_or(0, |n| n + 1);
                q.truncate(to);
            }
            0x16 => {
                let t = self.clipboard().unwrap_or_default();
                self.view.typed.query.extend(t.lines().next().unwrap_or_default().chars().filter(|c| !c.is_control()).take(120));
            }
            c => match char::from_u32(c) {
                Some(c) if !c.is_control() && q.chars().count() < 120 && !(q.is_empty() && c == ' ') => q.push(c),
                _ => return,
            },
        }
        let some = !self.view.typed.query.is_empty();
        (self.view.typed.all, self.view.typed.skip) = (false, 0);
        if let Some(p) = self.panes.iter_mut().find(|p| p.part == Part::Pop) {
            // other lines came: the light of the old ones is not of these
            p.hot = some.then_some(0);
            p.lit = p.hot.map(|h| (h, Spring::at(1.0))).into_iter().collect();
        }
        self.see();
    }
    /// The arrows, among what the menu shows. The first one of the programs comes after the button beside the title.
    fn walk(&mut self, n: usize, k: VIRTUAL_KEY) {
        let typed = !self.view.typed.query.is_empty();
        let first = usize::from(!typed);
        let l = &self.panes[n].hits;
        let count = if typed { l.len().saturating_sub(view::FOOT) } else { l.iter().filter(|h| matches!(h.act, Act::Launch(_))).count() };
        let size = self.start_size();
        let step = self.view.columns(size[0]);
        let page = self.view.lines(size[1]).max(1) as isize;
        let now = self.panes[n].hot.filter(|h| *h >= first && *h < first + count).map(|h| h - first);
        let to = match (k, now) {
            (VK_HOME | VK_PRIOR, _) => {
                self.scroll(if k == VK_HOME { isize::MIN / 2 } else { -page });
                0
            }
            (VK_END | VK_NEXT, _) => {
                self.scroll(if k == VK_END { isize::MAX / 2 } else { page });
                count
            }
            (_, None) => 0,
            (VK_RIGHT, Some(i)) => i + 1,
            (VK_LEFT, Some(i)) => i.saturating_sub(1),
            (VK_DOWN, Some(i)) if i + step < count => i + step,
            (VK_DOWN, Some(i)) => {
                self.scroll(1);
                i
            }
            (_, Some(i)) if i >= step => i - step,
            (_, Some(i)) => {
                self.scroll(-1);
                i
            }
        };
        self.panes[n].hot = (count > 0).then(|| first + to.min(count - 1));
        self.panes[n].dirty = true;
    }
    fn key(&mut self, k: VIRTUAL_KEY) {
        if self.view.editor.is_some() {
            return self.edit_key(k.0);
        }
        // the last menu that opened has the keys
        let Some(n) = (0..self.panes.len()).filter(|n| matches!(self.panes[*n].part, Part::Pop | Part::Sub(_))).max_by_key(|n| level(&self.panes[*n].part)) else { return };
        let start = matches!(self.view.pop, Some(Pop::Start));
        if matches!(self.view.pop, Some(Pop::Menu(_))) {
            let depth = level(&self.panes[n].part);
            let on = self.panes[n].hot.and_then(|h| self.panes[n].hits.get(h)).map(|h| (h.act.clone(), self.on_screen(&self.panes[n], h.at)));
            match (k, on) {
                (VK_LEFT | VK_ESCAPE, _) if depth > 0 => return self.close_subs(depth - 1),
                (VK_LEFT, _) => return,
                (VK_RIGHT | VK_RETURN | VK_SPACE, Some((Act::Sub(key), at))) => {
                    self.sub(&key, at);
                    if let Some(p) = self.panes.last_mut().filter(|p| level(&p.part) == depth + 1) {
                        p.hot = Some(0);
                    }
                    return;
                }
                (VK_RIGHT, _) => return,
                _ => {}
            }
        }
        if start && [VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_HOME, VK_END, VK_PRIOR, VK_NEXT].contains(&k) {
            return self.walk(n, k);
        }
        if start && k == VK_ESCAPE && (self.view.typed.all || !self.view.typed.query.is_empty()) {
            self.view.typed = Default::default();
            self.panes[n].hot = None;
            return self.see();
        }
        if start && k == VK_SPACE {
            return; // it is part of what is typed
        }
        let count = self.panes[n].hits.len();
        let p = &mut self.panes[n];
        match k {
            VK_ESCAPE => return self.close_pop(),
            VK_TAB if count > 0 && unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0 => p.hot = Some(p.hot.map_or(count - 1, |h| (h + count - 1) % count)),
            VK_HOME if count > 0 => p.hot = Some(0),
            VK_END if count > 0 => p.hot = Some(count - 1),
            VK_DOWN | VK_TAB | VK_RIGHT if count > 0 => p.hot = Some(p.hot.map_or(0, |h| (h + 1) % count)),
            VK_UP | VK_LEFT if count > 0 => p.hot = Some(p.hot.map_or(count - 1, |h| (h + count - 1) % count)),
            VK_RETURN | VK_SPACE => {
                if let Some(h) = p.hot.and_then(|h| p.hits.get(h)) {
                    let (act, at) = (h.act.clone(), h.at);
                    let at = self.on_screen(&self.panes[n], at);
                    self.act(act, at);
                }
                return;
            }
            _ => return,
        }
        p.dirty = true;
    }

    // --------------------------------------------------------------- acts
    fn act(&mut self, a: Act, at: [i32; 4]) {
        let eleven = win::build() >= desk_model::ELEVEN;
        let stays = matches!(a, Act::Tray | Act::Icon(..) | Act::More(_) | Act::Mark | Act::Start | Act::AllApps(_) | Act::Sub(_) | Act::With(_));
        // closing the menu ends who reads it
        let programs = if matches!(a, Act::Desk(Do::Program(_))) { self.programs.take() } else { None };
        if !stays {
            self.close_pop();
        }
        match a {
            Act::Start => self.start(Some(at)),
            Act::Sub(key) => self.sub(&key, at),
            Act::Edit => self.begin_edit(),
            // heard where the button is (`up`), which knows of which monitor
            Act::Tool(_) => {}
            Act::Order(o) => order(&o),
            // more than one is chosen without opening the menu again
            Act::With(w) => {
                let set = move |p: &mut files::Play| match w {
                    With::Windows => p.windows = !p.windows,
                    With::Latency => p.latency = !p.latency,
                    With::Overlay => p.overlay = !p.overlay,
                    With::Clips => p.clips = !p.clips,
                    With::Fps(f) => p.fps = f,
                };
                set(&mut self.view.config.play);
                let now = self.view.config.play;
                desktop::set(&self.home, &self.view.config, |c| c.play = now);
                self.dirty(|p| matches!(p, Part::Sub(_)));
            }
            Act::Boost(id) => {
                let Some(g) = self.feed.news().game(&id).cloned() else { return };
                match self.view.config.play.order(&g.id).filter(|_| apps::hub().is_some()) {
                    Some(o) => order(&o),
                    None => apps::open(&g.open.0, &g.open.1),
                }
            }
            Act::Repo(dir) => match desktop::code() {
                Some(c) => apps::open(&c.to_string_lossy(), &format!("\"{dir}\"")),
                None => self.open(&dir, ""),
            },
            Act::Here(code) => {
                let Some(dir) = desktop::folder() else { return };
                let (exe, args) = match desktop::code().filter(|_| code) {
                    Some(c) => (c.to_string_lossy().into_owned(), format!("\"{}\"", dir.display())),
                    None => desktop::terminal(&dir),
                };
                apps::open(&exe, &args);
            }
            Act::Desk(d) => self.desk_act(d, programs),
            Act::AllApps(on) => {
                (self.view.typed.all, self.view.typed.skip) = (on, 0);
                self.see();
            }
            Act::Energy => _ = self.pop(menu(self.energy()), at),
            Act::Hub => {
                if let Some(h) = apps::hub() {
                    apps::open(&h.to_string_lossy(), "");
                }
            }
            Act::Launch(id) | Act::Admin(id) | Act::Keep(id) | Act::Dock(id) if !self.view.apps.iter().any(|a| a.id == id) => {}
            Act::Launch(ref id) | Act::Admin(ref id) | Act::Keep(ref id) | Act::Dock(ref id) => {
                let Some(app) = self.view.apps.iter().find(|a| a.id == *id).cloned() else { return };
                if matches!(a, Act::Launch(_)) {
                    self.open(&app.target(), "");
                }
                let (m, key) = (&mut self.view.memory, app.key());
                match a {
                    Act::Keep(_) if m.start.contains(&key) => m.start.retain(|k| *k != key),
                    Act::Keep(_) => m.start.push(key),
                    Act::Dock(_) => {
                        m.pins.get_or_insert_default().push(apps::Pin { key, target: app.target(), exe: app.exe });
                        (self.look, self.layout) = (true, true);
                    }
                    _ => {
                        *m.used.entry(key).or_default() += 1;
                        if matches!(a, Act::Admin(_)) {
                            apps::open_as_admin(&app.target());
                        }
                    }
                }
                m.save(&self.home);
            }
            Act::Sleep => {
                std::thread::spawn(|| unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) });
            }
            Act::Mark if self.view.pop.is_some() => self.close_pop(),
            Act::Tray if self.view.pop.is_some() => self.close_pop(),
            Act::Mark => _ = self.pop(menu(self.house()), at),
            Act::Tray => _ = self.pop(Pop::Tray, at),
            Act::More(_) if self.view.pop.is_some() => self.close_pop(),
            Act::More(l) => _ = self.pop(Pop::Menu(self.view.more_items(&l)), at),
            Act::Quick | Act::Charge => apps::press(self.hidden, &[VK_LWIN, VK_A]),
            Act::Bell => apps::press(self.hidden, &[VK_LWIN, if eleven { VK_N } else { VK_A }]),
            Act::Volume => {
                if let Some(v) = &self.volume {
                    let _ = unsafe { v.SetMute(!self.view.pc.mute, std::ptr::null()) };
                }
                self.ticked = None;
            }
            Act::Profile(n) => {
                if let Some(p) = self.view.theme.profiles.get(n) {
                    self.view.memory.profile.clone_from(&p.id);
                    self.view.memory.save(&self.home);
                }
                self.layout = true;
                self.dirty(|_| true);
            }
            Act::App(k) => {
                let Some(mut t) = self.view.tile(&k).cloned() else { return };
                // a window of Windows that was there before does not stand between the person and ours
                if let Some(w) = self.swap.as_ref().filter(|_| apps::for_ours(&t.exe, "").is_some()) {
                    t.open.retain(|o| w.kept(o.0));
                }
                match t.open.as_slice() {
                    [] => self.open(if apps::for_ours(&t.exe, "").is_some() { &t.exe } else { &t.target }, ""),
                    // the one in use goes down, as on any taskbar
                    [w] if self.view.front.as_ref().is_some_and(|f| f.h == w.0) => apps::minimize(w.0),
                    [w] => apps::show(w.0),
                    all => {
                        if at != [0; 4] {
                            let _ = self.pop_windows(all.to_vec(), at);
                        }
                    }
                }
            }
            Act::Again(k) => {
                if let Some(t) = self.view.tile(&k) {
                    self.open(if t.target.is_empty() || apps::for_ours(&t.exe, "").is_some() { &t.exe } else { &t.target }, "");
                }
            }
            Act::ShutAll(k) => self.view.tile(&k).into_iter().flat_map(|t| &t.open).for_each(|w| apps::close(w.0)),
            Act::Down(k) => self.view.tile(&k).into_iter().flat_map(|t| &t.open).for_each(|w| apps::minimize(w.0)),
            Act::End(k) => {
                if let Some(t) = self.view.tile(&k) {
                    apps::end(t.open.iter().map(|w| w.0).collect(), t.exe.clone());
                }
            }
            Act::Raise(k) => {
                if let Some(t) = self.view.tile(&k) {
                    apps::open_as_admin(if t.target.is_empty() { &t.exe } else { &t.target });
                }
            }
            Act::Where(k) => {
                if let Some(t) = self.view.tile(&k) {
                    match self.swap.as_ref().zip(apps::folders()) {
                        Some((s, f)) => s.open(&f, format!("\"/select,{}\"", t.exe)),
                        None => apps::open("explorer.exe", &format!("/select,\"{}\"", t.exe)),
                    }
                }
            }
            Act::Pin(k) => {
                let Some(t) = self.view.tile(&k).cloned() else { return };
                let l = self.view.memory.pins.get_or_insert_default();
                if t.pinned {
                    l.retain(|p| p.key != t.key);
                } else {
                    l.push(apps::Pin { key: t.key, target: t.target, exe: t.exe });
                }
                self.view.memory.save(&self.home);
                (self.look, self.layout) = (true, true);
            }
            Act::Bin => apps::open("shell:RecycleBinFolder", ""),
            Act::Press(p) => self.feed.press(p),
            Act::Open(t, a) => self.open(&t, &a),
            Act::Copy(n) => {
                if let Some(t) = self.view.clips.get(n) {
                    self.copy(t);
                }
            }
            Act::Game(id) => {
                let g = self.feed.news().game(&id).map(|g| g.open.clone());
                if let Some((t, a)) = g {
                    apps::open(&t, &a);
                }
            }
            Act::Words(on) => {
                self.view.memory.lyrics = Some(on);
                self.view.memory.save(&self.home);
                self.layout = true;
                self.dirty(low);
            }
            Act::Window(h) => {
                self.end_switch();
                apps::show(h);
            }
            Act::Shut(h) => apps::close(h),
            Act::Icon(owner, id) => {
                if let Some(i) = self.view.icons.iter().find(|i| (i.owner, i.id) == (owner, id)) {
                    // the panel stays for the second click, and leaves when the program comes to the front
                    let twice = self.rung.take().is_some_and(|(k, t)| k == (owner, id) && t.elapsed() < Duration::from_millis(unsafe { GetDoubleClickTime() } as u64));
                    tray::click(i, if twice { tray::Click::Twice } else { tray::Click::Left }, [at[0], at[1]]);
                    self.rung = (!twice).then(|| ((owner, id), Instant::now()));
                }
            }
            Act::Bars => {
                if let Some(g) = win::find(None, None, w!("DarkHubDeskGuard")) {
                    let _ = unsafe { PostMessageW(Some(g), WM_APP + files::BARS, WPARAM(0), LPARAM(0)) };
                }
            }
            Act::Power(how) => apps::open("shutdown.exe", &format!("{how} /t 0")),
            Act::Lock => {
                let _ = unsafe { windows::Win32::System::Shutdown::LockWorkStation() };
            }
        }
    }
    fn close_pop(&mut self) {
        self.leave(|p| matches!(p, Part::Pop | Part::Sub(_) | Part::Tip));
        if self.view.pop.is_some() {
            self.dirty(|p| matches!(p, Part::Dock(_)));
        }
        (self.view.pop, self.pointed, self.turn, self.programs) = (None, None, None, None);
        self.view.subs.clear();
        self.sub_at.clear();
    }

    // ------------------------------------------------------------- the editor
    fn begin_edit(&mut self) {
        if self.view.editor.is_some() {
            return self.focus_editor();
        }
        // a video that has a whole monitor is taken down with the other windows, and comes back with them
        if self.game {
            return;
        }
        let Ok(bare) = self.home.bare(&self.view.config) else { return };
        self.close_pop();
        self.end_switch();
        let exes = apps::exes(&self.open.look());
        self.was.clone_from(&self.view.memory.profile);
        self.before = unsafe { GetForegroundWindow() };
        // the desktop is what is edited: windows over it are taken down, and come back at the end
        self.hid = !win::clear();
        if self.hid {
            desktop::show_desktop();
            self.before = HWND::default();
        }
        let before = files::previous(&self.home.data);
        self.view.edit_begin(bare.t, before, exes, &self.feed.news());
        if let Some(e) = &mut self.view.editor {
            e.still = self.calm;
        }
        self.layout = true;
        self.dirty(|_| true);
    }
    /// Has the keyboard and is not seen: what stands over everything, as the Task Manager does, is.
    fn under_editor(&self, front: HWND, open: &[apps::Win]) -> bool {
        let ours = || self.panes.iter().any(|p| p.h == front);
        let high = || unsafe { GetWindowLongPtrW(front, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
        !front.is_invalid() && !ours() && !high() && !win::passing(front, false) && open.iter().any(|w| w.h == front.0 as isize)
    }
    fn focus_editor(&self) {
        let main = self.main();
        let mine = self.panes.iter().find(|p| p.part == Part::Edit(main)).or_else(|| self.panes.iter().find(|p| matches!(p.part, Part::Edit(_))));
        if let Some(p) = mine {
            keyboard(p.h);
        }
    }
    fn layer(&self, n: usize) -> Option<usize> {
        if let Part::Edit(of) = self.panes[n].part { Some(of) } else { None }
    }
    fn dip(&self, n: usize, [x, y]: [i32; 2]) -> [f32; 2] {
        let k = self.panes[n].scale;
        [x as f32 / k, y as f32 / k]
    }
    fn edit_key(&mut self, k: u16) {
        let did = self.view.edit_key(k, keys(), &self.feed.news());
        self.did(did);
    }
    fn did(&mut self, d: edit::Did) {
        match d {
            edit::Did::Nothing => {}
            edit::Did::Paint => self.dirty(|p| matches!(p, Part::Edit(_))),
            edit::Did::Change => {
                self.dirty(|p| matches!(p, Part::Edit(_) | Part::Bar(_) | Part::Dock(_)));
                self.layout = true;
            }
            edit::Did::Save => self.end_edit(true),
            edit::Did::Leave => self.end_edit(false),
        }
    }
    /// The draft goes to the file, with the desktop of before kept to go back to. Nothing changed: nothing is written.
    fn keep_draft(&mut self) -> std::io::Result<()> {
        // the editor knows if something is another than it was: its draft has the sections filled in, and `first` may not
        let main = self.main();
        self.view.edit_do(main, &edit::Tool::Done, &self.feed.news());
        let changed = self.view.editor.is_some() && self.view.changed();
        let Some(e) = &self.view.editor else { return Ok(()) };
        if changed {
            files::remember(&self.home.data, &e.first)?;
            files::change(&self.home.data, &e.first, &self.view.config)?;
            desktop::tell_guard();
        }
        Ok(())
    }
    /// `keep`: what was made stays; when it cannot be written the editor stays open and says so.
    fn end_edit(&mut self, keep: bool) {
        if self.view.editor.is_none() {
            return;
        }
        if keep && let Err(e) = self.keep_draft() {
            eprintln!("{e}");
            if let Some(x) = &mut self.view.editor {
                x.say = Some(("Não deu para salvar as mudanças.", "The changes could not be saved."));
            }
            return self.dirty(|p| matches!(p, Part::Edit(_)));
        }
        let Some(e) = self.view.editor.take() else { return };
        if !keep {
            self.view.config = e.first;
            self.view.memory.profile = std::mem::take(&mut self.was);
        }
        if self.grab.take().is_some() {
            let _ = unsafe { ReleaseCapture() };
        }
        self.leave(|p| matches!(p, Part::Edit(_) | Part::Tip));
        self.view.memory.save(&self.home);
        // config and theme from the file again
        self.reload();
        // not over a game
        if std::mem::take(&mut self.hid) && !self.game && win::clear() {
            desktop::show_desktop();
        }
    }

    // ------------------------------------------------ the menu of the desktop
    fn on_desktop(&mut self, at: [i32; 2]) {
        self.close_pop();
        self.desk = at;
        let (tx, to) = (self.there.0.clone(), self.hidden.0 as isize);
        // over a widget there is no icon
        let icons = taskbar::icons_seen() && !self.panes.iter().any(|p| p.shown && matches!(p.part, Part::Widget(_)) && at[0] >= p.at[0] && at[0] < p.at[2] && at[1] >= p.at[1] && at[1] < p.at[3]);
        desktop::ask(at, icons, move |l| {
            let _ = tx.send(l);
            let _ = unsafe { PostMessageW(Some(HWND(to as _)), WM_APP + THERE, WPARAM(0), LPARAM(0)) };
        });
    }
    fn desk_menu(&mut self) {
        let Some(look) = self.there.1.try_iter().last() else { return };
        while self.entries.1.try_recv().is_ok() {}
        self.view.desk = view::Desk { look, shown: taskbar::icons_seen(), theirs: None, hub: desktop::hub(&self.home) };
        {
            let n = self.feed.news();
            self.view.games = n.games.iter().map(|g| chosen(&self.view, g)).collect();
            self.view.repos = n.repos.iter().take(10).map(|r| (r.name.clone(), r.dir.to_string_lossy().into_owned())).collect();
        }
        let l = self.view.desk_items(desktop::can_paste(), desktop::code().is_some(), apps::hub().is_some());
        let [x, y] = self.desk;
        let _ = self.pop(Pop::Menu(l), [x, y, x, y]);
        // the click was on the desktop: it is the one in use when the menu goes
        if let Some(d) = win::find(None, None, w!("Progman")) {
            self.before = d;
        }
        let (tx, to) = (self.entries.0.clone(), self.hidden.0 as isize);
        self.programs = desktop::Programs::start(&self.home, move |l| {
            let _ = tx.send(l);
            let _ = unsafe { PostMessageW(Some(HWND(to as _)), WM_APP + PROGRAMS, WPARAM(0), LPARAM(0)) };
        }, self.view.desk.shown, self.swap.clone()).ok();
    }
    fn programs(&mut self) {
        let Some(l) = self.entries.1.try_iter().last().filter(|_| self.programs.is_some()) else { return };
        fn faces(l: &[desktop::Entry], k: &Kit) {
            for e in l {
                if let Some((px, size)) = &e.px && let Ok(b) = k.bitmap(px, *size) {
                    k.pictures.borrow_mut().insert(format!("menu:{}", e.id), b);
                }
                faces(&e.kids, k);
            }
        }
        self.view.kit.pictures.borrow_mut().retain(|k, _| !k.starts_with("menu:"));
        faces(&l, &self.view.kit);
        self.view.desk.theirs = Some(desktop::split(l));
        // one that is open shows them now
        if self.view.subs.first().is_some_and(|k| k == "new" || k == "more") {
            let (key, at) = (self.view.subs[0].clone(), self.sub_at[0]);
            self.sub(&key, at);
        }
    }
    /// Opens a menu beside its line, on the side where there is room.
    fn sub(&mut self, key: &str, by: [i32; 4]) {
        let n = key.matches('/').count();
        self.close_subs(n);
        let Some((m, k)) = nearest(&self.monitors, by) else { return };
        let Ok(mut p) = self.pane(Part::Sub(n), out_of(by, m.at, k, key, &self.view), k) else { return };
        if !self.calm {
            self.glide(&p, [0.0; 2], [0.0; 2], [0.0, 1.0], COME, 0.0);
        }
        p.shown = true;
        let _ = unsafe { ShowWindow(p.h, SW_SHOWNA) };
        self.view.subs.push(key.into());
        self.sub_at.push(by);
        self.panes.push(p);
        self.dirty(|p| matches!(p, Part::Pop | Part::Sub(_)));
    }
    /// Closes the menus from this one on.
    fn close_subs(&mut self, from: usize) {
        if self.view.subs.len() > from {
            self.leave(|p| matches!(p, Part::Sub(n) if *n >= from));
            self.view.subs.truncate(from);
            self.sub_at.truncate(from);
            self.dirty(|p| matches!(p, Part::Pop | Part::Sub(_)));
        }
    }
    fn desk_act(&mut self, d: Do, programs: Option<desktop::Programs>) {
        let (widgets, icons, shown) = (self.view.config.widgets, self.view.config.icons, self.view.desk.shown);
        match d {
            Do::Theirs => desktop::theirs(self.desk),
            Do::Widgets => desktop::set(&self.home, &self.view.config, |c| c.widgets = !widgets),
            // with widgets the icons are kept away by us, and not by the setting of Windows
            Do::Icons if widgets && (shown || !icons) => {
                if self.view.desk.look.none {
                    desktop::go(d);
                }
                desktop::set(&self.home, &self.view.config, |c| c.icons = !shown);
            }
            Do::New(text) => desktop::make(text, if text { self.view.tx("Novo documento de texto", "New text document") } else { self.view.tx("Nova pasta", "New folder") }, shown, self.swap.clone()),
            Do::Program(id) => {
                if let Some(p) = programs {
                    p.choose(id);
                }
            }
            _ => {
                desktop::go(d);
                if d == Do::Refresh {
                    self.ticked = None;
                    self.dirty(|_| true);
                }
            }
        }
    }
    fn pop_windows(&mut self, l: Vec<(isize, String)>, by: [i32; 4]) -> R<()> {
        let Some((m, k)) = nearest(&self.monitors, by) else { return Ok(()) };
        let [w, h] = match self.from_side(by) {
            (from, Some(e)) => room_aside(from, m.at, k, e),
            _ => room(by, m.at, k).1,
        };
        self.pop(Pop::windows(l, [w, h - NAME]), by)
    }
    /// What comes out of a dock at the side opens to its inside: from the edge of its panel, at the height of what asked.
    fn from_side(&self, by: [i32; 4]) -> ([i32; 4], Option<Edge>) {
        // a point is a click beside the icons: the menu begins there
        if by[0] == by[2] {
            return (by, None);
        }
        let (all, [x, y]) = (self.view.surfaces(), [(by[0] + by[2]) / 2, (by[1] + by[3]) / 2]);
        for p in &self.panes {
            let Part::Dock(n) = p.part else { continue };
            if all[n].edge.side() && x >= p.at[0] && x < p.at[2] && y >= p.at[1] && y < p.at[3] {
                let b = self.on_screen(p, self.view.dock_box(&all[n], (p.at[2] - p.at[0]) as f32 / p.scale, (p.at[3] - p.at[1]) as f32 / p.scale));
                return ([b[0].min(by[0]), by[1], b[2].max(by[2]), by[3]], Some(all[n].edge));
            }
        }
        (by, None)
    }
    /// Opens beside `by`, on the side where there is room.
    fn pop(&mut self, what: Pop, by: [i32; 4]) -> R<()> {
        self.close_pop();
        let Some((m, k)) = nearest(&self.monitors, by) else { return Ok(()) };
        let quiet = matches!(what, Pop::Windows(..));
        let front = unsafe { GetForegroundWindow() };
        if !self.leaving.iter().any(|l| l.0.h == front) {
            self.before = front;
        }
        let (windows, across): (Vec<isize>, _) = match &what {
            Pop::Windows(l, across) if *across > 0 => (l.iter().map(|w| w.0).collect(), *across),
            _ => (vec![], 1),
        };
        self.view.pop = Some(what);
        self.dirty(|p| matches!(p, Part::Dock(_)));
        let (by, side) = self.from_side(by);
        let at = match side {
            Some(e) => beside_dock(by, m.at, k, e, &self.view),
            None => beside(by, m.at, k, quiet, &self.view),
        };
        let mut p = self.pane(Part::Pop, at, k)?;
        if !self.calm {
            // out of what opened it: up from the dock, down from the bar, to the inside from a dock at the side
            let far = k * if quiet { 0.0 } else if matches!(self.view.pop, Some(Pop::Start)) { 14.0 } else { 8.0 };
            p.from = match side {
                Some(Edge::Left) => [-far, 0.0],
                Some(_) => [far, 0.0],
                None => [0.0, if at[1] < by[1] { far } else { -far }],
            };
            self.glide(&p, p.from, [0.0; 2], [0.0, 1.0], COME, 0.0);
        }
        p.shown = true;
        let mut c = POINT::default();
        self.still = unsafe { GetCursorPos(&mut c) }.is_ok().then_some([c.x, c.y]);
        for (n, s) in windows.iter().enumerate() {
            let [x, y] = view::thumb(n, across);
            p.live(*s, [x, y, THUMB[0], THUMB[1]].map(|x| x * k));
        }
        unsafe {
            let _ = ShowWindow(p.h, SW_SHOWNA);
            if !quiet {
                // without the keyboard the menu would hear neither Esc nor a click outside of it
                keyboard(p.h);
            }
        }
        self.panes.push(p);
        Ok(())
    }
}
/// Puts the keyboard on a window of ours.
fn keyboard(h: HWND) {
    // the click that asked for it may not have come to us, and Windows only lets who was pressed last come to the front
    let front = || unsafe { SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h };
    if !front() {
        apps::nudge();
        if !front() {
            apps::show(h.0 as isize);
        }
    }
}
/// A window of ours that takes the keyboard when it is clicked.
fn takes_keys(h: HWND) -> bool {
    (unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) }) as u32 & WS_EX_NOACTIVATE.0 == 0
}
/// The keys that are held with what comes.
fn keys() -> edit::Keys {
    let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(k.0)) } < 0;
    edit::Keys { ctrl: held(VK_CONTROL), shift: held(VK_SHIFT), alt: held(VK_MENU) }
}
/// Who each widget is, and of which kind. The ones of a theme have no name: they are told apart by their turn.
fn idents(l: &[Widget]) -> Vec<(String, String)> {
    let mut l = l.to_vec();
    sections::name(&mut l);
    l.iter().map(|w| (w.id.clone(), w.name().to_string())).collect()
}
/// Of each widget that was there, its place among the ones that are: the same name and the same kind.
fn remap(was: &[(String, String)], now: &[(String, String)]) -> Vec<Option<usize>> {
    was.iter().map(|w| now.iter().position(|n| n == w)).collect()
}
fn menu(l: Vec<(&'static str, String, Act)>) -> Pop {
    Pop::Menu(l.into_iter().map(Item::from).collect())
}
fn level(p: &Part) -> usize {
    if let Part::Sub(n) = p { n + 1 } else { 0 }
}
/// The monitor where something is, or the nearest one: monitors stand side by side and one over the other.
fn nearest(l: &[(Monitor, f32)], b: [i32; 4]) -> Option<(Monitor, f32)> {
    let [x, y] = [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2];
    let far = |v: i32, from: i32, to: i32| i64::from((from - v).max(v - to + 1).max(0)).pow(2);
    l.iter().copied().min_by_key(|(m, _)| far(x, m.at[0], m.at[2]) + far(y, m.at[1], m.at[3]))
}
/// The whole steps of the wheel in what was turned; the rest waits for the next time.
fn steps(kept: &mut i32, turns: i16) -> i32 {
    if kept.signum() == -i32::from(turns).signum() {
        *kept = 0;
    }
    *kept += i32::from(turns);
    let n = *kept / 120;
    *kept -= n * 120;
    n
}
/// The name of an icon of the dock stands right above it.
const NAME: f32 = 38.0;
/// The room over what asked for a menu, or under it at the top of the screen (false).
fn room(by: [i32; 4], m: [i32; 4], k: f32) -> (bool, [f32; 2]) {
    let gap = (8.0 * k) as i32;
    let up = by[1] - m[1] > (m[3] - m[1]) / 2;
    let tall = if up { by[1] - m[1] } else { m[3] - by[3] };
    (up, [(m[2] - m[0] - 2 * gap) as f32 / k, (tall - 2 * gap) as f32 / k])
}
/// The same beside a dock at a side: to the inside of the monitor, as tall as it is.
fn room_aside(by: [i32; 4], m: [i32; 4], k: f32, e: Edge) -> [f32; 2] {
    let gap = (8.0 * k) as i32;
    let wide = if e == Edge::Left { m[2] - by[2] } else { by[0] - m[0] };
    [(wide - 2 * gap) as f32 / k, (m[3] - m[1] - 2 * gap) as f32 / k]
}
/// Beside what asked, to the inside of the monitor, with the middle of one at the height of the other.
fn aside(by: [i32; 4], [w, h]: [i32; 2], m: [i32; 4], gap: i32, e: Edge) -> [i32; 4] {
    let x = if e == Edge::Left { by[2] + gap } else { by[0] - gap - w };
    let x = x.clamp(m[0] + gap, (m[2] - w - gap).max(m[0] + gap));
    let y = ((by[1] + by[3] - h) / 2).clamp(m[1] + gap, (m[3] - h - gap).max(m[1] + gap));
    [x, y, x + w, y + h]
}
fn beside_dock(by: [i32; 4], m: [i32; 4], k: f32, e: Edge, v: &View) -> [i32; 4] {
    let [w, h] = v.pop_size(room_aside(by, m, k, e)).map(|x| (x * k).ceil() as i32);
    aside(by, [w, h], m, (8.0 * k) as i32, e)
}
/// Where a menu opens: over what asked for it, or under it at the top of the screen. From a point, it begins there.
fn beside(by: [i32; 4], m: [i32; 4], k: f32, quiet: bool, v: &View) -> [i32; 4] {
    let gap = (8.0 * k) as i32;
    if by[0] == by[2] && by[1] == by[3] && matches!(v.pop, Some(Pop::Menu(_))) {
        let [w, h] = v.pop_size([m[2] - m[0], m[3] - m[1]].map(|x| (x - 2 * gap) as f32 / k)).map(|x| (x * k).ceil() as i32);
        let one = |at: i32, size: i32, from: i32, to: i32| if at + size + gap <= to { at } else if at - size - gap >= from { at - size } else { (to - size - gap).max(from + gap) };
        let (x, y) = (one(by[0], w, m[0], m[2]), one(by[1], h, m[1], m[3]));
        return [x, y, x + w, y + h];
    }
    let (up, [wide, tall]) = room(by, m, k);
    let tall = match v.pop {
        Some(Pop::Menu(_)) => tall,
        // not to the very top when it can be shorter
        Some(Pop::Start) => (tall - 32.0).max(tall.min(view::LEAST)),
        _ if quiet => tall - NAME,
        _ => tall - 32.0,
    };
    let [w, h] = v.pop_size([wide, tall]).map(|x| (x * k).ceil() as i32);
    let x = ((by[0] + by[2] - w) / 2).clamp(m[0] + gap, (m[2] - w - gap).max(m[0] + gap));
    // over the name of the icon, which is right above it
    let y = if up { by[1] - h - gap - if quiet { (NAME * k) as i32 } else { 0 } } else { by[3] + gap };
    let y = y.min(m[3] - h).max(m[1]);
    [x, y, x + w, y + h]
}
/// Where the menu that comes out of a line opens: at its side, on the one where there is room.
fn out_of(by: [i32; 4], m: [i32; 4], k: f32, key: &str, v: &View) -> [i32; 4] {
    let (gap, up) = ((5.0 * k) as i32, (6.0 * k) as i32);
    let [w, h] = v.sub_size(key, [(m[2] - m[0]) as f32 / k, (m[3] - m[1] - 2 * up) as f32 / k]).map(|x| (x * k).ceil() as i32);
    let w = w.min(m[2] - m[0]);
    let (right, left) = (by[2] + gap, by[0] - gap - w);
    let x = if right + w <= m[2] || left < m[0] && m[2] - by[2] >= by[0] - m[0] { right.min(m[2] - w) } else { left.max(m[0]) };
    let y = (by[1] - up).min(m[3] - h - up).max(m[1] + up);
    [x, y, x + w, y + h]
}
fn chosen(v: &View, g: &feed::Game) -> view::Choice {
    view::Choice { id: g.id.clone(), name: g.name.clone(), face: v.game_face(g) }
}
/// On the desktop, under the windows of the person.
fn low(p: &Part) -> bool {
    matches!(p, Part::Widget(_) | Part::Clock | Part::Words)
}
/// Shows what the widgets show.
fn live(p: &Part) -> bool {
    low(p) || matches!(p, Part::Edit(_))
}
/// DarkHub does it. The one that is open answers, and it does not come to the front for what has no page.
fn order(o: &str) {
    if let Some(h) = apps::hub() {
        apps::open(&h.to_string_lossy(), &format!("{} {o}{}", files::ORDER, if o.starts_with("page.") { "" } else { " --tray" }));
    }
}
/// A picture file, or the icon of a program or of an `.ico`, which Windows gives.
fn of_file(f: &Path, max: u32) -> Option<Pixels> {
    if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("ico")) {
        // for a program without one Windows gives a white window, the same for all: the sign of a game says more
        return if apps::has_icon(f) { apps::icon_of(f) } else { None };
    }
    pixels(&std::fs::read(f).ok()?, max)
}
/// A picture of a file or of a song, no larger than it will be shown.
fn pixels(b: &[u8], max: u32) -> Option<Pixels> {
    let i = image::load_from_memory(b).ok()?.thumbnail(max, max * 2).into_rgba8();
    let size = [i.width(), i.height()];
    let px: Vec<u8> = i.pixels().flat_map(|p| {
        let a = u16::from(p[3]);
        let m = |c: u8| (u16::from(c) * a / 255) as u8;
        [m(p[2]), m(p[1]), m(p[0]), p[3]]
    }).collect();
    Some((px, size))
}

/// `picture <file.png> <width> <height> [profile] [theme|single] [scale] [hover|start|all|menu|long|many|empty|shelf|windows|switch|switch-many|edit|gallery|sections|bar-edit|dock-edit|side-dock|own|typed words]`: the whole desktop on no screen, with made-up data.
/// `edit` and the ones after it: the editor, with that part of it open; `side-dock`: the dock at the left; `own`: a desktop made by hand.
/// `shelf`: but the games are the ones of the data folder it runs with, with their pictures and the choices made about them.
pub fn picture(home: &Home, file: &Path, size: [u32; 2], profile: &str, bars: &str, scale: f32, more: &str) -> R<()> {
    let hover = more == "hover";
    let theme = home.themed(&home.config())?;
    let g = Gpu::new(false)?;
    let sky = g.canvas(size)?;
    let mut moment = rules::Moment { hour: 11.0 + 3.0 / 60.0, woke: 1.0, ..rules::MARK };
    moment.heard(&view::sample_news().sound.try_into().map_err(|_| "bands")?);
    Program::wgsl(&g, &theme.shader)?.draw(&g, &g.view(&sky)?, size, &rules::uniform(&theme.t, size, moment));
    let back = g.read(&sky, size)?;
    let kit = Kit::new(&theme.t)?;
    let to = kit.g.canvas(size)?;
    unsafe { kit.g.c.UpdateSubresource(&to, 0, None, back.as_ptr().cast(), size[0] * 4, 0) };
    let mut v = view::sample(kit, theme.t, home.config(), lang(home));
    v.memory.profile = profile.into();
    v.config.bars = match bars {
        "single" => Layout::Single,
        "dock" => Layout::Dock,
        _ => Layout::Theme,
    };
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // programs that anybody may have, not the ones of this PC
    let pin = |(exe, name): (&str, &str)| {
        v.names.insert(exe.into(), name.into());
        apps::Pin { key: exe.into(), target: exe.into(), exe: format!(r"C:\{exe}.exe") }
    };
    v.memory.pins = Some([("explorer", "Explorer"), ("code", "Visual Studio Code"), ("windowsterminal", "Terminal"), ("githubdesktop", "GitHub"), ("discord", "Discord"), ("spotify", "Spotify"), ("darkhub", "DarkHub")].map(pin).into());
    let open: Vec<apps::Win> = v.memory.pins.iter().flatten().take(3).enumerate().map(|(n, p)| apps::Win { h: n as isize + 1, key: p.key.clone(), exe: p.exe.clone(), title: "x".into() }).collect();
    v.make_tiles(&open);
    // `many`: a person who closes nothing
    if more == "many" {
        let l: Vec<apps::Win> = open.into_iter().chain((0..40).map(|n| apps::Win { h: 100 + n, key: format!("p{n}"), exe: format!(r"C:\Programa {n}.exe"), title: "x".into() })).collect();
        v.make_tiles(&l);
    }
    let mut news = view::sample_news();
    // `long`: a song whose name does not fit on a bar
    if let Some(s) = news.song.as_mut().filter(|_| more == "long") {
        s.title = "Sinfonia nº 9 em ré menor, op. 125 (gravação ao vivo remasterizada)".into();
    }
    // `empty`: a PC with nothing to tell
    if more == "empty" {
        news = Default::default();
        v.clips.clear();
        v.pc = Pc::default();
    }
    if more == "shelf" {
        let (games, picks, played) = feed::shelf(&home.data, feed::now(), &v.games_choice()).unwrap_or_default();
        // at once, and not on a thread as on the screen: there is only one picture to take
        for g in games.iter().chain(&picks) {
            let [cover, icon] = g.keys();
            let found = [(cover, &g.cover), (icon, &g.icon)].into_iter().filter(|x| !x.1.as_os_str().is_empty()).find_map(|(key, f)| of_file(f, 320).map(|p| (key, p)));
            if let Some((key, (px, of))) = found {
                let b = v.kit.bitmap(&px, of)?;
                v.kit.pictures.borrow_mut().insert(key, b);
            }
        }
        (news.games, news.picks, news.played) = (games, picks, played);
    }
    let m = Monitor { at: [0, 0, size[0] as i32, size[1] as i32], work: [0, 0, size[0] as i32, size[1] as i32], main: true, id: 0 };
    v.screens = vec![(m, scale)];
    if more == "side-dock" {
        v.config.custom.dock_side = Some(Edge::Left);
    }
    if more == "own" {
        let bare = home.bare(&v.config)?.t;
        by_hand(&mut v, &bare);
    }
    let editor = match more {
        "edit" | "gallery" | "sections" => Some(more),
        "bar-edit" => Some("bar"),
        "dock-edit" => Some("dock"),
        _ => None,
    };
    if let Some(what) = editor {
        let bare = home.bare(&v.config)?.t;
        v.edit_begin(bare, None, vec![], &news);
        if let Some(e) = &mut v.editor {
            e.still = true;
        }
        v.edit_show(what, &news);
        for _ in 0..60 {
            v.edit_step(0.05);
        }
    }
    let mut all = v.place(&m, scale, &news);
    all.sort_by_key(|p| !low(&p.0)); // as on the screen: the widgets are under the dock
    // `hover`: the dock with the mouse on its fourth button
    if let Some((p, at, k)) = all.iter().find(|p| hover && matches!(p.0, Part::Dock(_))) {
        let (c, mut hits) = (v.kit.g.canvas([8, 8])?, vec![]);
        v.kit.on(&c, *k, true, |_| hits = v.paint(p, [(at[2] - at[0]) as f32 / k, (at[3] - at[1]) as f32 / k], &news, &[]))?;
        let b = hits.get(3).ok_or("no fourth button")?.at;
        v.wave = Wave { up: 1.0, x: (b[0] + b[2]) / 2.0, away: 0.0 };
    }
    if more == "menu" {
        // the menu of the desktop, with one open out of it
        let e = |text: &str, verb: &str| desktop::Entry { text: text.into(), verb: verb.into(), ..Default::default() };
        v.desk = view::Desk { look: desktop::Look { size: 48, grid: true, sort: Some(0), ..Default::default() }, shown: true, hub: vec!["overlay".into()], theirs: Some((vec![e("Pasta", "NewFolder"), e("Atalho", "NewLink")], vec![])) };
        v.games = news.games.iter().map(|g| chosen(&v, g)).collect();
        v.repos = news.repos.iter().map(|r| (r.name.clone(), String::new())).collect();
        let key = match profile { "play" => "with", _ => "view" };
        let l = v.desk_items(false, true, true);
        v.pop = Some(Pop::Menu(l));
        let by = [size[0] as i32 / 3, size[1] as i32 / 4];
        let at = beside([by[0], by[1], by[0], by[1]], m.at, scale, false, &v);
        v.subs = vec![key.into()];
        // out of its own line, as on the screen
        let (c, mut hits) = (v.kit.g.canvas([8, 8])?, vec![]);
        v.kit.on(&c, scale, true, |_| hits = v.paint(&Part::Pop, [(at[2] - at[0]) as f32 / scale, (at[3] - at[1]) as f32 / scale], &news, &[]))?;
        let line = hits.iter().find(|h| matches!(&h.act, Act::Sub(k) if k == key)).ok_or("no such line")?.at.map(|x| (x * scale) as i32);
        let sub = out_of([line[0] + at[0], line[1] + at[1], line[2] + at[0], line[3] + at[1]], m.at, scale, key, &v);
        all.extend([(Part::Pop, at, scale), (Part::Sub(0), sub, scale)]);
    } else if more == "windows" {
        let l = (0..5).map(|n| (n + 1, "main.rs - darkhub-suite - Visual Studio Code".to_string())).collect();
        let by = all.iter().find_map(|(p, a, _)| matches!(p, Part::Dock(_)).then_some([(a[0] + a[2]) / 2 - 20, a[1] + (58.0 * scale) as i32, (a[0] + a[2]) / 2 + 20, a[3]])).ok_or("no dock")?;
        let (_, [w, h]) = room(by, m.at, scale);
        v.pop = Some(Pop::windows(l, [w, h - NAME]));
        all.push((Part::Pop, beside(by, m.at, scale, true, &v), scale));
    } else if more.starts_with("switch") {
        let names = [("code", "switch.rs - darkhub-suite - Visual Studio Code", 1.78), ("explorer", "Downloads", 1.5), ("windowsterminal", "cargo test", 1.9), ("discord", "#geral | DarkHub - Discord", 1.7), ("spotify", "Spotify", 1.6), ("telefone", "Um telefone espelhado", 0.5), ("darkhub", "DarkHub", 1.78)];
        let n = if more == "switch" { names.len() } else { 34 };
        let l: Vec<_> = (0..n).map(|n| (n, names[n % names.len()])).collect();
        let mut s = switch::Switch::new(l.iter().map(|(n, x)| apps::Win { h: *n as isize, key: x.0.into(), exe: format!(r"C:\{}.exe", x.0), title: x.1.into() }).collect(), 1, HWND::default());
        let [w, h] = s.place(&l.iter().map(|x| x.1.2).collect::<Vec<_>>(), size.map(|x| x as f32 / scale)).map(|x| (x * scale) as i32);
        let (x, y) = ((size[0] as i32 - w) / 2, (size[1] as i32 - h) / 2);
        v.switch = Some(s);
        all.push((Part::Switch, [x, y, x + w, y + h], scale));
    } else if !hover && !more.is_empty() && !["long", "many", "empty", "shelf", "side-dock", "own"].contains(&more) && editor.is_none() {
        v.typed = start::Typed { query: if ["start", "all"].contains(&more) { String::new() } else { more.into() }, all: more == "all", skip: 0 };
        v.pop = Some(Pop::Start);
        let by = all.iter().find_map(|(p, a, _)| match p {
            Part::Dock(n) => {
                let b = v.dock_box(&v.surfaces()[*n], (a[2] - a[0]) as f32 / scale, (a[3] - a[1]) as f32 / scale).map(|x| (x * scale) as i32);
                Some([b[0] + a[0], b[1] + a[1], b[2] + a[0], b[3] + a[1]])
            }
            _ => None,
        });
        let by = by.or(all.iter().find(|p| matches!(p.0, Part::Bar(_))).map(|p| [p.1[0], p.1[1], p.1[0] + 40, p.1[3]])).unwrap_or(m.at);
        all.push((Part::Pop, beside(by, m.at, scale, false, &v), scale));
    }
    v.kit.on(&to, scale, false, |k| {
        for (p, at, scale) in &all {
            let b = at.map(|x| x as f32 / scale);
            k.scaled(*scale, [b[0], b[1]]);
            v.paint(p, [b[2] - b[0], b[3] - b[1]], &news, &(hover && matches!(p, Part::Dock(_))).then_some(3).or((*p == Part::Pop).then_some(usize::from(v.typed.query.is_empty()))).map(|n| (n, 1.0)).into_iter().collect::<Vec<_>>());
        }
    })?;
    let rgb: Vec<u8> = v.kit.g.read(&to, size)?.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    Ok(image::save_buffer(file, &rgb, size[0], size[1], image::ColorType::Rgb8)?)
}
/// For the pictures: a section as a person would make it, with widgets where they put them, two clocks of other places and
/// the machine as a graph.
fn by_hand(v: &mut View, bare: &desk_model::theme::Theme) {
    use desk_model::place::{Anchor, Place};
    let put = |id: &str, what: &str, anchor, x, y, chosen: &[(&str, serde_json::Value)]| {
        let mut w = Widget { id: id.into(), place: Some(Place { anchor, x, y, ..Default::default() }), ..Widget::plain(what) };
        chosen.iter().for_each(|(k, x)| w.choose(k, x.clone()));
        w
    };
    let widgets = vec![
        put("clock", "clock", Anchor::TopLeft, 28, 28, &[("zone", "Tokyo Standard Time".into()), ("seconds", true.into()), ("ring", true.into())]),
        put("clock-2", "clock", Anchor::TopLeft, 364, 28, &[("zone", "GMT Standard Time".into())]),
        put("machine", "machine", Anchor::TopRight, -28, 28, &[("look", "graph".into())]),
        put("gpu", "gpu", Anchor::TopRight, -28, 300, &[("graph", true.into())]),
        put("repos", "repos", Anchor::BottomLeft, 28, -28, &[]),
        put("clips-text", "clips-text", Anchor::BottomRight, -28, -28, &[]),
        put("player", "player", Anchor::Bottom, 0, -28, &[]),
    ];
    v.config.custom.sections = vec![Section { id: v.memory.profile.clone(), icon: "Star".into(), widgets, ..Default::default() }];
    v.theme = bare.clone();
    v.config.custom.theme(&mut v.theme);
}
/// `CanIncludeInClipboardHistory`: 0 asks to be left out, and what cannot be read is left out too. The others may be kept.
fn wanted(g: HGLOBAL) -> bool {
    unsafe {
        let p = if GlobalSize(g) < 4 { std::ptr::null_mut() } else { GlobalLock(g).cast::<u32>() };
        let yes = !p.is_null() && p.read_unaligned() != 0;
        let _ = GlobalUnlock(g);
        yes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_goes_on_as_the_same_widget() {
        let w = |id: &str, what: &str| Widget { id: id.into(), ..Widget::plain(what) };
        let was = idents(&[w("", "gpu"), w("", "clock"), w("", "clock")]);
        // in another section, in another order: the first clock and the second one are not the same
        let now = idents(&[w("clock-2", "clock"), w("gpu", "repos"), w("gpu", "gpu"), w("", "clock")]);
        assert_eq!(remap(&was, &[was[2].clone(), was[0].clone()]), [Some(1), None, Some(0)]);
        // the same name of another kind is another one
        assert_eq!(remap(&was[..1], &now[1..2]), [None]);
        assert_eq!(remap(&was[1..], &now), [Some(3), Some(0)]);
    }
    #[test]
    fn a_dock_at_the_side_opens_to_the_inside() {
        let m = [0, 0, 1920, 1080];
        assert_eq!(aside([0, 500, 80, 560], [200, 300], m, 8, Edge::Left), [88, 380, 288, 680]);
        assert_eq!(aside([1840, 500, 1920, 560], [200, 300], m, 8, Edge::Right), [1632, 380, 1832, 680]);
        // at the ends of the dock it stays on the monitor
        assert_eq!(aside([0, 0, 80, 40], [200, 300], m, 8, Edge::Left)[1], 8);
        assert_eq!(aside([0, 1040, 80, 1080], [200, 300], m, 8, Edge::Left)[3], 1072);
        assert_eq!(room_aside([0, 500, 80, 560], m, 1.0, Edge::Left), [1824.0, 1064.0]);
        assert_eq!(room_aside([1840, 500, 1920, 560], m, 2.0, Edge::Right), [904.0, 524.0]);
    }
    /// Nothing is put on the clipboard of the person.
    #[test]
    fn what_asks_for_the_history_is_kept_and_what_refuses_it_is_not() {
        let of = |b: &[u8]| unsafe {
            let g = GlobalAlloc(GMEM_MOVEABLE, b.len()).unwrap();
            std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(g).cast(), b.len());
            let _ = GlobalUnlock(g);
            let r = wanted(g);
            let _ = GlobalFree(Some(g));
            r
        };
        assert_eq!([of(&[1, 0, 0, 0]), of(&[0; 4]), wanted(HGLOBAL::default())], [true, false, false]);
    }
}
