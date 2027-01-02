//! The overlay at work: which game is open, its frames through Intel's PresentMon, the sensors, the sessions, and what of
//! all that is on the screen. Nothing enters the game. One thread does it, and nobody waits for it: the page and the
//! window take the last picture of its state.
use crate::float::{Hotkey, parse_hotkey};
use crate::frames::{self, Csv, Frame, Main, Session, Window};
use crate::fsx::{self, Fail, Res, fail};
use crate::glass::{self, Glass};
use crate::hud::{self, Front, Hud, Mind, Phase, Program, Show, Tag};
use crate::layout::{self, Layout, Line, Now, Nv, Widget};
use crate::power::{self, Energy, Supply};
use crate::say::fill;
use dh_core::i18n::I18n;
use dh_core::sensors::Snapshot;
use dh_core::{proc, settings, sys, web};
use eframe::egui::{self, ViewportId, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, w};

const FILE: &str = "overlay";
const PAST: &str = "overlay-sessions";

// ------------------------------------------------------------------ settings
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// It shows by itself when a game opens.
    pub on: bool,
    /// One of `layout::READY`, a classic of `layout::PRESETS`, or "custom": the user's own, `Config::active`.
    pub layout: String,
    /// Empty: the corner that the layout was made for.
    pub position: String,
    pub offset_x: f32,
    pub offset_y: f32,
    /// "game", "primary", or the key of a monitor.
    pub monitor: String,
    pub scale: f32,
    pub opacity: f32,
    /// None: as the layout was made.
    pub background: Option<f32>,
    pub interval_ms: u64,
    pub hotkey: String,
    /// Of the panel over the game. Empty: none.
    pub panel_key: String,
    /// Blocks that the user took out of the ready-made layouts.
    pub hidden: Vec<String>,
    /// The only program to measure, "hl2.exe". Empty: any game.
    pub game: String,
    pub never: Vec<String>,
    /// The shortcuts beside the overlay when a game opens.
    pub hint: bool,
    pub log_folder: String,
    /// What the simple layout of earlier versions showed. Only read.
    #[serde(skip_serializing)]
    metrics: Vec<String>,
}
impl Default for Settings {
    fn default() -> Self {
        let s = |s: &str| s.to_string();
        Self { on: false, layout: s(layout::READY[0].0), position: s(""), offset_x: 0.0, offset_y: 0.0, monitor: s("game"), scale: 1.0, opacity: 1.0, background: None, interval_ms: 500, hotkey: s("Ctrl+Shift+F9"), panel_key: s("Ctrl+Shift+F10"), hidden: vec![], game: s(""), never: vec![], hint: true, log_folder: s(""), metrics: vec![] }
    }
}
impl Settings {
    /// By its rules, the overlay shows when this program opens.
    pub fn shows(&self, exe: &str) -> bool {
        self.on && !self.never.iter().any(|n| n.eq_ignore_ascii_case(exe)) && (self.game.is_empty() || self.game.eq_ignore_ascii_case(exe))
    }
    /// The switch of one game.
    pub fn show_in(&mut self, exe: &str, on: bool) {
        self.never.retain(|n| !n.eq_ignore_ascii_case(exe));
        if !on {
            self.never.push(exe.into());
        } else {
            self.on = true;
            // another one was the only one
            if !self.game.is_empty() {
                self.game = exe.into();
            }
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Config {
    /// 0: from the Electron edition or the alpha.
    version: u32,
    pub settings: Settings,
    pub power: Supply,
    pub active: String,
    pub layouts: Vec<Layout>,
}
/// The same shortcut, however it is written.
pub fn same_keys(a: &str, b: &str) -> bool {
    parse_hotkey(a).is_some_and(|a| Some(a) == parse_hotkey(b))
}
/// Where the overlay goes and how big it is. The user's own layouts carry it with them; for the others it is a setting.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub corner: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub opacity: f32,
    pub back: f32,
}
impl Config {
    fn checked(mut self) -> Self {
        if self.version < 2 {
            self.renew();
            self.version = 2;
        }
        let (s, d) = (&mut self.settings, Settings::default());
        let num = |v: &mut f32, lo: f32, hi: f32, or: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
        if !s.position.is_empty() && !layout::CORNERS.contains(&s.position.as_str()) {
            s.position.clear();
        }
        num(&mut s.offset_x, -4000.0, 4000.0, 0.0);
        num(&mut s.offset_y, -4000.0, 4000.0, 0.0);
        num(&mut s.scale, 0.6, 2.5, d.scale);
        num(&mut s.opacity, 0.2, 1.0, d.opacity);
        s.background = s.background.filter(|b| b.is_finite()).map(|b| b.clamp(0.0, 1.0));
        if ![250, 500, 1000].contains(&s.interval_ms) {
            s.interval_ms = d.interval_ms;
        }
        // the overlay is never left without the shortcut that puts it away; the other one may be none
        if parse_hotkey(&s.hotkey).is_none() {
            s.hotkey = d.hotkey.clone();
        }
        if !s.panel_key.is_empty() && (parse_hotkey(&s.panel_key).is_none() || same_keys(&s.panel_key, &s.hotkey)) {
            s.panel_key = if same_keys(&s.hotkey, &d.panel_key) { d.hotkey } else { d.panel_key };
        }
        self.power.check();
        // far more than can be made here: only a file that somebody else wrote has so many
        self.layouts.truncate(500);
        self.layouts = std::mem::take(&mut self.layouts).into_iter().map(Layout::checked).collect();
        let s = &mut self.settings;
        let ready = layout::READY.iter().any(|r| r.0 == s.layout) || layout::PRESETS.contains(&s.layout.as_str());
        if !ready && !self.layouts.iter().any(|l| l.id == self.active) {
            (s.layout, self.active) = (d.layout, String::new());
        } else if !ready {
            s.layout = "custom".into();
        }
        self
    }
    /// The simple layout of earlier versions is a design now; with other values than the usual ones it becomes a layout of
    /// the user. Nothing touches the edge of the screen any more just because nobody chose a distance.
    fn renew(&mut self) {
        let s = &mut self.settings;
        let usual = |m: &str| ["fps", "low1", "frametime", "graph", "cpu", "cpuTemp", "gpu", "gpuTemp"].contains(&m);
        s.layout = match s.layout.as_str() {
            "advanced" => "rivatuner".into(),
            "oc" => "overclocker".into(),
            "compact" if s.metrics.is_empty() || s.metrics.len() >= 7 && s.metrics.iter().all(|m| usual(m)) => layout::READY[0].0.into(),
            "compact" => {
                let mut l = simple(&s.metrics);
                (l.id, l.name) = (layout::new_id("layout"), "Compacto (antigo)".into());
                (l.anchor, l.offset_x, l.offset_y, l.scale, l.opacity) = (s.position.clone(), s.offset_x, s.offset_y, s.scale, s.opacity);
                l.theme.background_opacity = s.background.unwrap_or(l.theme.background_opacity);
                self.active = l.id.clone();
                self.layouts.insert(0, l);
                "custom".into()
            }
            _ => std::mem::take(&mut s.layout),
        };
        let was = Settings::default();
        if (s.offset_x, s.offset_y) == (0.0, 0.0) {
            // the first corner of the list was never a choice
            if s.position == "tl" {
                s.position.clear();
            }
            let m = hud::margin(&s.position, "");
            (s.offset_x, s.offset_y) = if s.position.is_empty() { (0.0, 0.0) } else { (m.x, m.y) };
        }
        s.background = s.background.filter(|b| (b - 0.72).abs() > 0.001);
        if s.monitor != "primary" {
            s.monitor = was.monitor;
        }
        s.metrics.clear();
        // the copy of the classic that every new installation got
        let copy = layout::ready("rivatuner");
        let unused = |l: &Layout| l.name == copy.name && l.widgets.len() == copy.widgets.len() && l.theme == copy.theme && l.css.is_empty() && l.widgets.iter().zip(&copy.widgets).all(|(a, b)| Widget { id: String::new(), ..a.clone() } == Widget { id: String::new(), ..b.clone() });
        let kept = (s.layout == "custom").then(|| self.active.clone());
        self.layouts.retain(|l| kept.as_ref() == Some(&l.id) || !unused(l));
        for l in self.layouts.iter_mut().filter(|l| (l.offset_x, l.offset_y) == (0.0, 0.0)) {
            let m = hud::margin(&l.anchor, if l.theme.direction == "row" && l.theme.radius == 0.0 { "notch" } else { "" });
            (l.offset_x, l.offset_y) = (m.x, m.y);
        }
    }
    /// First time: what the Electron edition had, read only.
    pub fn from_electron(dir: &Path) -> Self {
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap_or_default();
        let (a, b) = (read("overlay.json"), read("overlay-layouts.json"));
        let l: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
        Self {
            version: 0,
            settings: serde_json::from_slice(&a).unwrap_or_default(),
            power: serde_json::from_slice(&a).unwrap_or_default(),
            active: l["active"].as_str().unwrap_or("").into(),
            layouts: l["layouts"].as_array().into_iter().flatten().filter_map(|l| serde_json::from_value(l.clone()).ok()).collect(),
        }.checked()
    }
    pub fn load() -> Self {
        if settings::data_dir().join(format!("{FILE}.json")).is_file() { settings::load::<Self>(FILE).checked() } else { Self::from_electron(&settings::electron_dir()) }
    }
    /// The layout of the user that is in use, if it is one.
    pub fn own(&self) -> Option<&Layout> {
        self.layouts.iter().find(|l| self.settings.layout == "custom" && l.id == self.active)
    }
    /// The layout in use, with the changes of the user, and how much the general size and opacity change it.
    pub fn current(&self) -> (Layout, f32, f32) {
        let s = &self.settings;
        if let Some(l) = self.own() {
            return (l.clone(), 1.0, 1.0);
        }
        (self.dressed(&s.layout), s.scale, s.opacity)
    }
    /// A ready-made layout as the user has them.
    pub fn dressed(&self, id: &str) -> Layout {
        let s = &self.settings;
        let mut l = layout::ready(id).without(&s.hidden);
        if s.position.is_empty() {
            let m = hud::margin(&l.anchor, &l.theme.shape);
            (l.offset_x, l.offset_y) = (m.x, m.y);
        } else {
            (l.anchor, l.offset_x, l.offset_y) = (s.position.clone(), s.offset_x, s.offset_y);
        }
        // one that was drawn without a box has none
        if l.theme.background_opacity > 0.0 {
            l.theme.background_opacity = s.background.unwrap_or(l.theme.background_opacity);
        }
        l
    }
    pub fn look(&self) -> Look {
        let (l, size, opacity) = self.current();
        Look { size: size * if self.own().is_some() { l.scale } else { 1.0 }, opacity: opacity * if self.own().is_some() { l.opacity } else { 1.0 }, corner: l.anchor, x: l.offset_x, y: l.offset_y, back: l.theme.background_opacity }
    }
    pub fn set_look(&mut self, v: &Look) {
        let was = self.look();
        let s = &mut self.settings;
        if s.layout == "custom" && let Some(l) = self.layouts.iter_mut().find(|l| l.id == self.active) {
            (l.anchor, l.offset_x, l.offset_y, l.scale, l.opacity, l.theme.background_opacity) = (v.corner.clone(), v.x, v.y, v.size, v.opacity, v.back);
            return;
        }
        (s.scale, s.opacity) = (v.size, v.opacity);
        if (&was.corner, was.x, was.y) != (&v.corner, v.x, v.y) {
            (s.position, s.offset_x, s.offset_y) = (v.corner.clone(), v.x, v.y);
        }
        if was.back != v.back {
            s.background = Some(v.back);
        }
    }
    /// A corner chosen with a click.
    pub fn set_corner(&mut self, corner: &str) {
        let (l, ..) = self.current();
        let m = hud::margin(corner, &l.theme.shape);
        let v = Look { corner: corner.into(), x: m.x, y: m.y, ..self.look() };
        self.set_look(&v);
    }
}
const SIMPLE: [(&str, &str); 13] = [("fps", "fps"), ("low1", "low1"), ("frametime", "frametime"), ("graph", ""), ("cpu", "cpu.load"), ("cpuTemp", "cpu.temp"), ("gpu", "gpu.load"), ("gpuTemp", "gpu.temp"), ("vram", "gpu.vram"), ("gpuClock", "gpu.clock"), ("ram", "ram.load"), ("cpuPower", "cpu.power"), ("latency", "latency")];
/// The simple layout of earlier versions, by the names it had for its metrics.
fn simple(metrics: &[String]) -> Layout {
    let on = |m: &str| metrics.iter().any(|x| x == m);
    let mut w = vec![];
    if on("fps") {
        w.push(Widget { label: "FPS".into(), size: Some(22.0), ..Widget::new("value") });
    }
    let keys: Vec<String> = SIMPLE.iter().filter(|m| on(m.0) && !matches!(m.0, "fps" | "graph")).map(|m| m.1.into()).collect();
    if !keys.is_empty() {
        w.push(Widget { keys, columns: Some(1.0), ..Widget::new("stats") });
    }
    if on("graph") {
        w.push(Widget { series: vec![Line { source: "frametime".into(), color: "#60a5fa".into() }], height: Some(34.0), info: Some(false), ..Widget::new("graph") });
    }
    let mut l = Layout { widgets: w, ..Default::default() };
    l.theme.font_family = "sans-serif".into();
    l
}

// --------------------------------------------------------------------- games
/// Folders where the stores put games. What comes after them is the folder of the game, and usually its name.
const STORES: [&str; 10] = [r"\steamapps\common\", r"\epic games\", r"\gog games\", r"\gog galaxy\games\", r"\xboxgames\", r"\riot games\", r"\ea games\", r"\origin games\", r"\ubisoft game launcher\games\", r"\games\"];
/// Programs that live in those folders and are no game. Whole names, and parts of names.
const TOOLS: [&str; 39] = ["steam", "steamservice", "epicgameslauncher", "galaxyclient", "upc", "uplay", "ubisoftconnect", "eadesktop", "ealauncher", "eabackgroundservice", "origin", "battle.net", "agent", "riotclientservices", "riotclientux", "leagueclient", "leagueclientux", "vgtray", "vgc", "wallpaper32", "wallpaper64", "wallpaperservice32", "vrserver", "vrmonitor", "vrcompositor", "vrdashboard", "vrstartup", "soundpad", "obs64", "obs32", "losslessscaling", "playnite.desktopapp", "playnite.fullscreenapp", "ui32", "ui64", "rtss", "msiafterburner", "heroic", "beservice"];
const PARTS: [&str; 12] = ["launcher", "webhelper", "webview", "crash", "setup", "install", "unins", "updater", "redist", "anticheat", "battleye", "helper"];
fn tool(exe: &str) -> bool {
    let n = exe.to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    TOOLS.contains(&n) || PARTS.iter().any(|p| n.contains(p))
}
/// Over everything until the user comes back: the lock screen, a screen saver.
fn locked(exe: &str) -> bool {
    let n = exe.to_lowercase();
    n == "lockapp.exe" || n == "logonui.exe" || n.ends_with(".scr")
}
/// Windows itself: the desktop, the start menu, the lock screen.
fn shell(exe: &str) -> bool {
    let n = exe.to_lowercase();
    ["explorer", "searchhost", "searchapp", "startmenuexperiencehost", "shellexperiencehost", "shellhost", "textinputhost", "lockapp", "logonui", "applicationframehost", "systemsettings", "taskmgr", "dwm"].contains(&n.trim_end_matches(".exe"))
}
/// The games of this PC: folders that the stores say, programs of the library.
#[derive(Default, Debug)]
pub struct Shelf {
    dirs: Vec<(PathBuf, String)>,
    exes: Vec<(String, String)>,
}
impl Shelf {
    /// From the files of the stores. On a thread.
    fn read() -> Self {
        let mut s = Self::default();
        for f in crate::discover::known() {
            // for the ones the user added, the folder may be Downloads: only the program counts
            if !f.store.is_empty() {
                s.dirs.push((f.dir, f.name.clone()));
            }
            s.exes.extend(f.exe.map(|e| (fsx::key(e), f.name)));
        }
        s
    }
    fn name(&self, path: &Path) -> Option<String> {
        let key = fsx::key(path);
        self.exes.iter().find(|e| e.0 == key).map(|e| &e.1).or_else(|| self.dirs.iter().find(|d| fsx::inside(path, &d.0)).map(|d| &d.1)).cloned()
    }
}
/// What a program is called: by the library, by its folder in a store, by its file.
fn title(path: &Path, shelf: &Shelf) -> String {
    let (low, all) = (path.to_string_lossy().to_lowercase(), path.to_string_lossy());
    let folder = || {
        let at = STORES.iter().find_map(|d| low.find(d).map(|i| i + d.len()))?;
        // lower case may have another length in a few alphabets
        let (name, rest) = all.get(at..)?.split_once('\\')?;
        (!rest.is_empty()).then(|| name.to_string())
    };
    shelf.name(path).or_else(folder).or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default()
}
/// The name of a game by where its program is. None: it is no game, or the user does not want it here.
fn game(path: &Path, s: &Settings, shelf: &Shelf, open: Option<&crate::launch::Playing>) -> Option<String> {
    let exe = path.file_name()?.to_string_lossy();
    if s.never.iter().any(|n| n.eq_ignore_ascii_case(&exe)) {
        return None;
    }
    if !s.game.is_empty() {
        return exe.eq_ignore_ascii_case(&s.game).then(|| title(path, shelf));
    }
    if tool(&exe) {
        return None;
    }
    if let Some(p) = open.filter(|p| fsx::inside(path, &p.dir)) {
        return Some(p.name.clone());
    }
    let low = path.to_string_lossy().to_lowercase();
    (shelf.name(path).is_some() || STORES.iter().any(|d| low.contains(d))).then(|| title(path, shelf))
}

// ------------------------------------------------------------------- windows
/// A window with something in it. The overlay and its panel are not among them; DarkHub's own is.
struct Seen {
    pid: u32,
    window: HWND,
    at: [i32; 4],
    monitor: isize,
    /// It hides what is behind it: an ordinary window, not one that floats over the others.
    solid: bool,
}
impl Seen {
    fn size(&self) -> i64 {
        i64::from(self.at[2] - self.at[0]) * i64::from(self.at[3] - self.at[1])
    }
}
fn class(w: HWND) -> String {
    let mut b = [0; 64];
    let n = unsafe { GetClassNameW(w, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
/// The one with the icons: as wide as all the monitors together, and behind everything until somebody asks for it.
fn desktop(class: &str) -> bool {
    class == "Progman" || class == "WorkerW"
}
/// The program of a window. Those of the Microsoft Store live inside a window of Windows.
fn owner(w: HWND) -> u32 {
    let pid = |w: HWND| {
        let mut p = 0;
        unsafe { GetWindowThreadProcessId(w, Some(&mut p)) };
        p
    };
    if class(w) == "ApplicationFrameWindow" && let Ok(c) = unsafe { FindWindowExW(Some(w), None, w!("Windows.UI.Core.CoreWindow"), None) } {
        return pid(c);
    }
    pid(w)
}
fn on(w: HWND) -> isize {
    unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) }.0 as isize
}
/// The windows that can be seen, from the front to the back.
fn windows() -> Vec<Seen> {
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> BOOL {
        unsafe { (*(out.0 as *mut Vec<HWND>)).push(w) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all.into_iter().filter_map(|w| {
        // on another desktop, or an app that Windows keeps asleep
        let mut away = 0u32;
        let mut r = RECT::default();
        unsafe {
            use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut away).cast(), 4).is_ok() && away != 0 {
                return None;
            }
            GetWindowRect(w, &mut r).ok()?;
        }
        let pid = owner(w);
        let floats = WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let solid = desktop(&class(w)) || unsafe { GetWindowLongPtrW(w, GWL_EXSTYLE) } as u32 & floats.0 == 0;
        (r.right - r.left >= 200 && r.bottom - r.top >= 150 && pid > 4 && !glass::is_glass(w)).then(|| Seen { pid, window: w, at: [r.left, r.top, r.right, r.bottom], monitor: on(w), solid })
    }).collect()
}
/// A window of another program covers this point of the game. `all` goes from the front to the back.
fn over(all: &[Seen], game: usize, at: [i32; 2]) -> bool {
    all[..game].iter().any(|s| s.solid && s.pid != all[game].pid && (0..2).all(|a| (s.at[a]..s.at[a + 2]).contains(&at[a])))
}
/// The monitor is not where it was any more, or its size, its direction or its scale is another.
fn moved(s: &sys::Screen) -> bool {
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (h, mut i, mut x, mut y) = (HMONITOR(s.id as _), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }, 96, 96);
    let there = unsafe { GetMonitorInfoW(h, &mut i).as_bool() && GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() };
    let r = i.rcMonitor;
    !there || [r.left, r.top, r.right, r.bottom] != s.at || x as f32 / 96.0 != s.scale
}
/// Where a window draws: the whole monitor when it covers it, else without its title and its borders.
fn inside(s: &Seen, screen: Option<[i32; 4]>) -> [i32; 4] {
    if let Some(m) = screen.filter(|m| s.at[0] <= m[0] && s.at[1] <= m[1] && s.at[2] >= m[2] && s.at[3] >= m[3]) {
        return m;
    }
    let (mut r, mut p) = (RECT::default(), POINT::default());
    if unsafe { GetClientRect(s.window, &mut r).is_ok() && ClientToScreen(s.window, &mut p).as_bool() } && r.right > 0 { [p.x, p.y, p.x + r.right, p.y + r.bottom] } else { s.at }
}
/// The monitor to draw on: the chosen one while it is connected, else the one of the game, else the main one.
fn pick<'a>(want: &str, all: &'a [sys::Screen], game: Option<isize>) -> Option<&'a sys::Screen> {
    let main = || all.iter().find(|m| m.primary).or(all.first());
    if want == "primary" {
        return main();
    }
    chosen(want, all).or_else(|| all.iter().find(|m| Some(m.id) == game)).or_else(main)
}
/// The monitor that was chosen by its key: its name and its place on the desktop. Moved to another place in Windows, or beside
/// a new one, it is still the only one with its name.
pub fn chosen<'a>(want: &str, all: &'a [sys::Screen]) -> Option<&'a sys::Screen> {
    all.iter().find(|m| m.key == want).or_else(|| {
        // "Monitor" is what one without a name is called
        let name = want.split_once('@').map(|w| w.0).filter(|n| !n.is_empty() && *n != "Monitor")?;
        let mut same = all.iter().filter(|m| m.name == name);
        same.next().filter(|_| same.next().is_none())
    })
}
/// Programs with a window, to choose one by hand. On a thread.
pub fn programs() -> Vec<(u32, String)> {
    let pids: Vec<u32> = windows().iter().map(|w| w.pid).filter(|p| *p != std::process::id()).collect();
    let mut l: Vec<_> = fsx::processes().into_iter().filter(|p| pids.contains(&p.0) && !shell(&p.2)).map(|p| (p.0, p.2)).collect();
    l.sort_by_key(|p| p.1.to_lowercase());
    l.dedup_by(|a, b| a.1.eq_ignore_ascii_case(&b.1));
    l
}

// ----------------------------------------------------------------- PresentMon
const URL: &str = "https://github.com/GameTechDev/PresentMon/releases/download/v2.6.0/PresentMon-2.6.0-x64.exe";
const SHA: &str = "b2a706bc6ad475749e3b7e3409263aa1e6906d45bdcf993f6dbc0f660188f1af";
/// Its own name, so it never ends a capture of the Electron edition.
const TRACE: &str = "DarkHubNativeOverlay";

/// The program that counts the frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Meter {
    #[default]
    Unknown,
    /// 0 to 1.
    Fetching(f32),
    Ready(PathBuf),
    Failed(Fail),
}
/// PresentMon in a folder that only administrators can write. Checked once each time DarkHub opens; downloaded the first.
fn present_mon(mut progress: impl FnMut(f32)) -> Res<PathBuf> {
    let good = |f: &Path| web::sha256_file(f).is_ok_and(|h| h == SHA);
    let f = sys::admin_dir("presentmon")?.join("PresentMon-2.6.0-x64.exe");
    if good(&f) {
        return Ok(f);
    }
    // the one that earlier versions of DarkHub kept
    let old = settings::data_dir().join("tools").join("PresentMon-2.6.0-x64.exe");
    if good(&old) && std::fs::copy(&old, &f).is_ok() && good(&f) {
        return Ok(f);
    }
    progress(0.0);
    web::download(URL, &f, Some(SHA), 8 << 20, &AtomicBool::new(false), |got, all| progress(all.map_or(0.0, |a| got as f32 / a.max(1) as f32))).map_err(|e| fail("O PresentMon, da Intel, não foi baixado:", "Intel's PresentMon was not downloaded:").with(e))?;
    Ok(f)
}
/// Without a graphics driver (new Windows, virtual machine) frames never reach the screen events PresentMon waits for,
/// and it would write nothing. FPS and frame times still exist there.
/// Microsoft's basic driver does not always declare itself as software: its numbers are 1414:8C.
fn has_gpu() -> bool {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.is_ok_and(|f| (0..).map_while(|i| unsafe { f.EnumAdapters1(i) }.ok()).any(|a| unsafe { a.GetDesc1() }.is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 && (d.VendorId, d.DeviceId) != (0x1414, 0x8c))))
}
fn args(pid: u32) -> Vec<String> {
    ["--output_stdout", "--no_console_stats", "--session_name", TRACE, "--stop_existing_session", "--process_id", &pid.to_string(), "--terminate_on_proc_exit"].map(String::from).to_vec()
}
/// Ends the trace that Windows keeps when nobody closed it: PresentMon was stopped, or DarkHub died with a game open.
fn end_trace(name: &str) -> windows::core::Result<()> {
    use windows::Win32::Foundation::ERROR_WMI_INSTANCE_NOT_FOUND;
    use windows::Win32::System::Diagnostics::Etw::{CONTROLTRACE_HANDLE, ControlTraceW, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_PROPERTIES};
    /// Bytes for the two names that Windows writes after the structure.
    const ROOM: usize = 4096;
    let head = size_of::<EVENT_TRACE_PROPERTIES>();
    let mut b = vec![0u64; (head + ROOM).div_ceil(8)];
    let p = b.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>();
    // SAFETY: `b` is aligned for the structure and has room for it and for both names after it
    let r = unsafe {
        (*p).Wnode.BufferSize = (b.len() * 8) as u32;
        (*p).LoggerNameOffset = head as u32;
        (*p).LogFileNameOffset = (head + ROOM / 2) as u32;
        ControlTraceW(CONTROLTRACE_HANDLE::default(), &HSTRING::from(name), p, EVENT_TRACE_CONTROL_STOP)
    };
    if r == ERROR_WMI_INSTANCE_NOT_FOUND { Ok(()) } else { r.ok() }
}
/// Folders that the alpha left when it was not closed as it should.
fn sweep() {
    let temp = std::env::var_os("SystemRoot").map_or(r"C:\Windows".into(), PathBuf::from).join("Temp");
    for d in std::fs::read_dir(temp).into_iter().flatten().flatten().filter(|d| d.file_name().to_string_lossy().starts_with("DarkHubOvl_")) {
        let _ = std::fs::remove_dir_all(d.path());
    }
}

/// PresentMon on one program. Its frames wait here until they are taken.
struct Capture {
    child: Child,
    _group: Option<proc::Group>,
    frames: Arc<Mutex<Vec<Frame>>>,
    /// What it said when it stopped by itself.
    end: Arc<Mutex<Option<String>>>,
}
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
impl Capture {
    fn start(exe: &Path, pid: u32) -> Res<Self> {
        static GPU: OnceLock<bool> = OnceLock::new();
        let less: &[&str] = if *GPU.get_or_init(has_gpu) { &[] } else { &["--no_track_display", "--no_track_gpu", "--no_track_input"] };
        let mut child = proc::hidden(exe).args(args(pid)).args(less).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|x| fail("O PresentMon não abriu:", "PresentMon did not open:").with(x))?;
        let group = proc::Group::new(&child);
        let (out, err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
        let (frames, end) = (Arc::<Mutex<Vec<Frame>>>::default(), Arc::<Mutex<Option<String>>>::default());
        let (to, said) = (frames.clone(), end.clone());
        std::thread::spawn(move || {
            let mut csv = Csv::default();
            for f in BufReader::new(out).lines().map_while(Result::ok).filter_map(|l| csv.line(&l)).filter(|f| f.pid == pid) {
                let mut l = held(&to);
                // nobody takes them any more
                if l.len() < 20_000 {
                    l.push(f);
                }
            }
            *held(&said) = Some(BufReader::new(err).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).last().unwrap_or_default());
        });
        Ok(Self { child, _group: group, frames, end })
    }
    fn take(&self) -> Vec<Frame> {
        std::mem::take(&mut *held(&self.frames))
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Windows keeps the trace of a PresentMon that was stopped like this
        let _ = end_trace(TRACE);
    }
}

// ------------------------------------------------------------------ sessions
/// A game that was measured, as it is kept.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Past {
    pub name: String,
    pub exe: String,
    /// When it ended, in ms.
    pub at: i64,
    pub seconds: f64,
    pub fps: f64,
    pub low1: f64,
    pub low01: f64,
    pub worst: f64,
    pub stutters: u32,
    /// FPS along the way.
    pub line: Vec<f32>,
}
impl Past {
    /// None: too short to say anything.
    fn of(who: &Program, s: &Session, at: i64) -> Option<Self> {
        let round = |v: f64| (v * 10.0).round() / 10.0;
        (s.seconds() >= 10.0).then_some(())?;
        Some(Self { name: who.name.clone(), exe: who.exe.clone(), at, seconds: s.seconds().round(), fps: round(s.fps()?), low1: round(s.low(1.0)?), low01: round(s.low(0.1)?), worst: round(s.worst), stutters: s.stutters, line: s.line.iter().map(|v| v.round()).collect() })
    }
}
/// How many are kept.
const KEPT: usize = 50;

// -------------------------------------------------------------------- engine
/// What the engine is doing now. The page draws it; it is never changed, only replaced.
#[derive(Clone, Default)]
pub struct View {
    pub phase: Phase,
    pub who: Option<Program>,
    pub now: Arc<Now>,
    /// Seconds of sample that are left.
    pub left: f64,
    pub meter: Meter,
    /// The last game measured that has the screen for itself: nothing can be over it. It stays after the game is gone:
    /// who reads this had to leave it.
    pub exclusive: Option<String>,
    /// What drawing it took the last time, in millionths of a second.
    pub cost: u32,
    /// Text keys of what is wrong with each shortcut.
    pub keys: [Option<&'static str>; 2],
    /// The file of the session could not be written, or the window could not be shown.
    pub log: Option<Fail>,
}
pub enum Order {
    /// The settings are others.
    Changed,
    /// The two shortcuts.
    Press,
    Panel,
    /// A button that says so: put it away, or bring it back.
    Hide(bool),
    /// Sample numbers for so many seconds more; 0 closes them.
    Preview(f64),
    /// The page is hearing a new shortcut: the ones in use must not answer.
    Listen(bool),
    /// Look for PresentMon again.
    Retry,
    Meter(Meter),
    Shelf(Shelf),
    /// How writing the file of the session went.
    Logged(Option<Fail>),
    Quit,
    /// An error of the program, for a test.
    #[cfg(test)]
    Break,
}
/// The one of the app: the pages and the panel share it.
pub static ENGINE: LazyLock<Arc<Engine>> = LazyLock::new(Arc::default);
#[derive(Default)]
pub struct Engine {
    /// None until it is read from the disk.
    config: Mutex<Option<Arc<Config>>>,
    view: Mutex<Arc<View>>,
    past: Mutex<Arc<Vec<Past>>>,
    t: Mutex<Option<I18n>>,
    orders: Mutex<Option<Sender<Order>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    reading: AtomicBool,
    /// Last time the page was drawn, in ms of `frames::real`.
    watched: AtomicU64,
}
impl Engine {
    pub fn config(&self) -> Option<Arc<Config>> {
        held(&self.config).clone()
    }
    pub fn on(&self) -> bool {
        held(&self.config).as_ref().is_some_and(|c| c.settings.on)
    }
    pub fn view(&self) -> Arc<View> {
        held(&self.view).clone()
    }
    pub fn past(&self) -> Arc<Vec<Past>> {
        held(&self.past).clone()
    }
    pub fn set(&self, c: Config) {
        *held(&self.config) = Some(Arc::new(c));
        self.send(Order::Changed);
    }
    /// Changes the settings from any thread.
    pub fn change(&self, f: impl FnOnce(&mut Config)) {
        let mut l = held(&self.config);
        if let Some(c) = &mut *l {
            f(Arc::make_mut(c));
        }
        drop(l);
        self.send(Order::Changed);
    }
    /// Writes what there is now, without waiting for the worker: for a choice that is not asked for again.
    pub fn keep(&self) {
        if let Some(c) = self.config() {
            settings::save_later(FILE, &*c);
        }
    }
    /// Without a thread, in a picture or a test, nobody hears it.
    pub fn send(&self, o: Order) {
        let gone = held(&self.orders).as_ref().is_some_and(|tx| tx.send(o).is_err());
        // it stopped with an error: what the user changes is kept all the same
        if gone && let Some(c) = self.config() {
            settings::save_later(FILE, &*c);
        }
    }
    /// Takes a session, or all of them, out of the list.
    pub fn forget(&self, at: Option<i64>) {
        self.edit_past(|l| l.retain(|p| at.is_some_and(|a| a != p.at)));
    }
    /// The page takes sessions out while a game that closes puts one in: both change the list that is there.
    fn edit_past(&self, f: impl FnOnce(&mut Vec<Past>)) {
        f(Arc::make_mut(&mut held(&self.past)));
        // only with DarkHub open for real: a picture or a test writes nothing
        if held(&self.orders).is_some() {
            settings::save_later(PAST, &*self.past());
        }
    }
    /// What a page or a window orders, for a test to look at.
    #[cfg(test)]
    pub fn listen(&self) -> Receiver<Order> {
        let (tx, rx) = channel();
        *held(&self.orders) = Some(tx);
        rx
    }
    #[cfg(test)]
    pub fn pretend(&self, v: View, past: Vec<Past>) {
        (*held(&self.view), *held(&self.past)) = (Arc::new(v), Arc::new(past));
    }
    /// The page is being looked at, in this language.
    pub fn watch(&self, t: &I18n) {
        self.watched.store(frames::real() as u64, Relaxed);
        let mut l = held(&self.t);
        if l.as_ref().is_none_or(|x| x.lang != t.lang || x.imported() != t.imported()) {
            *l = Some(t.clone());
        }
    }
    fn speaks(&self) -> I18n {
        let known = held(&self.t).clone();
        // read without the lock: the page takes it in every frame
        known.unwrap_or_else(|| {
            let t = I18n::new(settings::lang());
            held(&self.t).get_or_insert(t).clone()
        })
    }
    /// Reads the settings and the sessions, once. On a thread.
    fn read(&self) {
        if self.reading.swap(true, Relaxed) {
            return;
        }
        let (c, p) = (Config::load(), settings::load::<Vec<Past>>(PAST));
        *held(&self.past) = Arc::new(p);
        held(&self.config).get_or_insert(Arc::new(c));
    }
    /// For a page that is drawn before anybody read them.
    pub fn need(self: &Arc<Self>, ctx: &egui::Context) {
        if !self.reading.load(Relaxed) {
            let (me, ctx) = (self.clone(), ctx.clone());
            std::thread::spawn(move || {
                me.read();
                ctx.request_repaint_of(ViewportId::ROOT);
            });
        }
    }
    pub fn start(self: &Arc<Self>, ctx: &egui::Context) {
        let (tx, rx) = channel();
        *held(&self.orders) = Some(tx.clone());
        let (me, ctx) = (self.clone(), ctx.clone());
        *held(&self.worker) = std::thread::Builder::new().name("overlay".into()).spawn(move || me.guard(&ctx, || Worker::new(me.clone(), ctx.clone(), tx.clone()).run(&rx))).ok();
    }
    /// An error of the program takes everything off the screen, and the work starts again. After a few in a row it stops,
    /// and says so.
    fn guard(&self, ctx: &egui::Context, mut work: impl FnMut()) {
        const TRIES: u32 = 3;
        let mut left = TRIES;
        while left > 0 {
            let since = Instant::now();
            if catch_unwind(AssertUnwindSafe(&mut work)).is_ok() {
                return;
            }
            left = if since.elapsed() > Duration::from_secs(60) { TRIES } else { left - 1 };
            let log = (left == 0).then(|| fail("O overlay parou por um erro. Feche o DarkHub e abra de novo.", "The overlay stopped because of an error. Close DarkHub and open it again."));
            *held(&self.view) = Arc::new(View { log, ..Default::default() });
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
    /// Takes everything off the screen, then ends the trace.
    pub fn quit(&self) {
        self.send(Order::Quit);
        let w = held(&self.worker).take();
        if let Some(w) = w {
            let _ = w.join();
        }
    }
}

/// The program that is measured, by its handle: another one may get its number after it closes.
struct Alive(Option<fsx::Handle>, u32, Option<Instant>);
impl Alive {
    fn new(pid: u32) -> Self {
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE};
        Self(unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(fsx::Handle), pid, None)
    }
    fn closed(&mut self) -> bool {
        match &self.0 {
            Some(h) => unsafe { windows::Win32::System::Threading::WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0 },
            // some protections refuse even this. The whole list of programs costs too much for every tick beside a game
            None => {
                if self.2.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    return false;
                }
                self.2 = Some(Instant::now());
                !fsx::processes().iter().any(|p| p.0 == self.1)
            }
        }
    }
}

struct Worker {
    me: Arc<Engine>,
    ctx: egui::Context,
    tx: Sender<Order>,
    start: Instant,
    mind: Mind,
    front: Front,
    // where
    screens: Vec<sys::Screen>,
    screens_at: f64,
    screen: [i32; 4],
    area: [i32; 4],
    dpi: f32,
    /// The game could be seen the last time somebody looked.
    sight: bool,
    paths: HashMap<u32, Option<PathBuf>>,
    shelf: Shelf,
    shelf_at: f64,
    look_at: f64,
    // windows
    hud: Option<Hud>,
    /// Times that its window closed by itself.
    broken: u32,
    shown: Option<Show>,
    /// Since when nothing is on the screen, and since when the numbers of this game are.
    idle: f64,
    live: Option<f64>,
    panel: Option<Glass>,
    keys: [(String, Option<Result<Hotkey, &'static str>>); 2],
    /// When to try again a shortcut that another program had.
    again: f64,
    listening: bool,
    // numbers
    meter: Meter,
    /// A thread is looking for it.
    preparing: bool,
    capture: Option<Capture>,
    /// Times that PresentMon stopped by itself with this game.
    fell: u32,
    who: Option<(Program, Alive)>,
    main: Main,
    window: Window,
    session: Session,
    energy: Energy,
    history: [Vec<f32>; 5],
    nvml: Option<Option<nvml_wrapper::Nvml>>,
    nv: Nv,
    ram_rate: Option<f64>,
    now: Arc<Now>,
    sample_at: f64,
    second_at: f64,
    log: Option<SyncSender<Row>>,
    said: Option<Fail>,
    exclusive: Option<String>,
    /// Games of which it was already told that nothing can be over them: once each while DarkHub is open.
    told: HashSet<String>,
    /// The layout in use, made again only when the settings change.
    layout: (Arc<Layout>, f32, f32),
    save_at: Option<f64>,
}
/// How often everything is looked at while something is on the screen or could be.
const TICK: Duration = Duration::from_millis(250);
/// Seconds between two tries of a shortcut that another program has.
const RETRY: f64 = 5.0;
impl Worker {
    fn new(me: Arc<Engine>, ctx: egui::Context, tx: Sender<Order>) -> Self {
        Self { me, ctx, tx, start: Instant::now(), mind: Mind::default(), front: Front::Nobody, screens: vec![], screens_at: f64::MIN, screen: [0; 4], area: [0; 4], dpi: 1.0, sight: false, paths: HashMap::new(), shelf: Shelf::default(), shelf_at: f64::MIN, look_at: 0.0, hud: None, broken: 0, shown: None, idle: 0.0, live: None, panel: None, keys: Default::default(), again: 0.0, listening: false, meter: Meter::Unknown, preparing: false, capture: None, fell: 0, who: None, main: Main::default(), window: Window::default(), session: Session::default(), energy: Energy::default(), history: Default::default(), nvml: None, nv: Nv::default(), ram_rate: None, now: Arc::default(), sample_at: 0.0, second_at: 0.0, log: None, said: None, exclusive: None, told: HashSet::new(), layout: (Arc::default(), 1.0, 1.0), save_at: None }
    }
    fn t(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    fn config(&self) -> Arc<Config> {
        self.me.config().unwrap_or_default()
    }
    /// Frames can be measured, or will be in a moment.
    fn able(&self) -> bool {
        matches!(self.meter, Meter::Ready(_) | Meter::Unknown)
    }
    fn phase(&self) -> Phase {
        self.mind.phase(self.t(), self.able())
    }

    fn run(mut self, rx: &Receiver<Order>) {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        self.me.read();
        std::thread::spawn(|| {
            let _ = end_trace(TRACE);
            sweep();
        });
        self.changed();
        self.save_at = None;
        loop {
            self.tick();
            let first = match self.wait() {
                Some(d) => rx.recv_timeout(d).ok(),
                None => rx.recv().ok(),
            };
            for o in first.into_iter().chain(rx.try_iter()) {
                if matches!(o, Order::Quit) {
                    return self.quit();
                }
                self.hear(o);
            }
        }
    }
    /// First what is on the screen, then the trace, then the files.
    fn quit(mut self) {
        (self.hud, self.panel) = (None, None);
        self.finish();
        if self.save_at.is_some() {
            settings::save_later(FILE, &*self.config());
        }
    }
    /// None: turned off, there is nothing to do until somebody asks.
    fn wait(&self) -> Option<Duration> {
        let (phase, nothing) = (self.phase(), self.hud.is_none() && self.panel.is_none());
        let step = match phase {
            Phase::Off if nothing => None,
            Phase::Armed if nothing => Some(Duration::from_secs(1)),
            // something else came to the front: the overlay goes as soon as that is not just a blink
            Phase::Live | Phase::Measuring | Phase::Silent if !self.sight => Some(Duration::from_millis(60)),
            _ => Some(TICK),
        };
        let at = |t: f64| Duration::from_secs_f64((t - self.t()).max(0.01));
        let keys = (self.listening || self.keys.iter().any(refused)).then(|| at(if self.listening { self.t() + 1.0 } else { self.again }));
        step.into_iter().chain(self.save_at.map(at)).chain(keys).min()
    }
    fn hear(&mut self, o: Order) {
        match o {
            Order::Changed => self.changed(),
            Order::Press => {
                self.prepare(true);
                // by what is on the screen now, not a quarter of a second ago
                if self.who.is_some() {
                    self.place();
                }
                self.paths.clear();
                let front = self.in_front();
                if self.mind.press(front, self.t(), self.able()) {
                    self.begin();
                }
            }
            Order::Hide(yes) => self.mind.hide(yes, self.t()),
            Order::Panel => match self.panel.take().filter(Glass::alive) {
                Some(p) => drop(p),
                None => {
                    self.place();
                    self.panel = Some(crate::hud_panel::open(self.me.clone(), self.area, self.screen, self.dpi, self.me.speaks()));
                }
            },
            Order::Preview(secs) => {
                self.prepare(false);
                self.mind.preview(secs, self.t());
            }
            Order::Listen(on) => self.listening = on,
            Order::Retry => self.prepare(true),
            Order::Meter(m) => {
                self.preparing = matches!(m, Meter::Fetching(_));
                self.meter = m;
                self.measure();
            }
            Order::Shelf(s) => (self.shelf, self.look_at) = (s, 0.0),
            Order::Logged(e) => self.said = e,
            Order::Quit => {}
            #[cfg(test)]
            Order::Break => panic!("an error, as the test wants"),
        }
    }
    fn changed(&mut self) {
        let c = self.config();
        let (l, scale, opacity) = c.current();
        self.layout = (Arc::new(l), scale, opacity);
        self.save_at = Some(self.t() + 0.5);
        if c.settings.log_folder.is_empty() || self.broken > 0 {
            (self.log, self.said, self.broken) = (None, None, 0);
        }
        if c.settings.on != self.mind.on {
            self.mind.on = c.settings.on;
            self.look_at = 0.0;
            if c.settings.on {
                self.prepare(true);
            } else {
                self.finish();
                self.mind.preview(0.0, 0.0);
            }
        }
        // the program that is measured may not be wanted any more
        let s = &c.settings;
        let unwanted = |exe: &str| if self.mind.known() { !s.shows(exe) } else { s.never.iter().any(|n| n.eq_ignore_ascii_case(exe)) };
        if self.who.as_ref().is_some_and(|w| unwanted(&w.0.exe)) {
            self.finish();
        }
        if self.phase() == Phase::Preview {
            // long enough to see what the change did
            self.mind.preview(4.0, self.t());
        }
    }

    // --------------------------------------------------------------- which game
    fn path(&mut self, pid: u32) -> Option<PathBuf> {
        self.paths.entry(pid).or_insert_with(|| fsx::process_path(pid)).clone()
    }
    fn program(&mut self, pid: u32) -> Option<(PathBuf, String)> {
        let p = self.path(pid)?;
        let exe = p.file_name()?.to_string_lossy().into_owned();
        Some((p, exe))
    }
    /// What the shortcut can measure: whatever is in front, except DarkHub and Windows.
    fn in_front(&mut self) -> Option<Program> {
        let w = unsafe { GetForegroundWindow() };
        let pid = owner(w);
        if w.is_invalid() || pid <= 4 || pid == std::process::id() {
            return None;
        }
        let (path, exe) = self.program(pid)?;
        let never = self.config().settings.never.iter().any(|n| n.eq_ignore_ascii_case(&exe));
        (!never && !shell(&exe)).then(|| Program { pid, name: title(&path, &self.shelf), exe })
    }
    /// A game in front; with none followed, one on any screen.
    fn find(&mut self) {
        let t = self.t();
        let list = windows();
        self.paths.retain(|pid, _| list.iter().any(|w| w.pid == *pid));
        let (c, open) = (self.config(), crate::launch::now());
        let front = owner(unsafe { GetForegroundWindow() });
        let mut pids: Vec<u32> = list.iter().map(|w| w.pid).filter(|p| *p != std::process::id() && (*p == front || self.mind.who().is_none())).collect();
        pids.sort_by_key(|p| *p != front);
        pids.dedup();
        for pid in pids {
            let Some((path, exe)) = self.program(pid) else { continue };
            if let Some(name) = game(&path, &c.settings, &self.shelf, open.as_ref()) {
                if self.mind.found(Program { pid, exe, name }, t) {
                    self.begin();
                }
                return;
            }
        }
    }
    /// Another program is followed: the session of the one before ends here.
    fn begin(&mut self) {
        let who = self.mind.who().cloned();
        self.end_session();
        self.who = who.map(|w| (w.clone(), Alive::new(w.pid)));
        // another game is another chance, also after something went wrong in the one before
        (self.fell, self.broken, self.exclusive, self.said) = (0, 0, None, None);
        self.prepare(true);
        self.measure();
    }
    fn measure(&mut self) {
        let (Meter::Ready(exe), Some((who, _)), None) = (&self.meter, &self.who, &self.capture) else { return };
        match Capture::start(exe, who.pid) {
            Ok(c) => self.capture = Some(c),
            Err(e) => self.meter = Meter::Failed(e),
        }
    }
    fn end_session(&mut self) {
        // off the screen first: ending the trace takes a moment
        self.hide();
        self.capture = None;
        let s = std::mem::take(&mut self.session);
        if let Some(p) = self.who.take().and_then(|w| Past::of(&w.0, &s, fsx::now_ms())) {
            self.me.edit_past(|l| {
                l.insert(0, p);
                l.truncate(KEPT);
            });
        }
        (self.main, self.window, self.energy, self.history, self.log, self.live, self.sight) = Default::default();
        self.now = Arc::default();
    }
    fn finish(&mut self) {
        self.end_session();
        self.mind.gone();
    }

    // -------------------------------------------------------------------- where
    /// The game's window, what is in front, and the part of the screen that the overlay is placed in.
    fn place(&mut self) {
        let (t, all) = (self.t(), windows());
        let front = unsafe { GetForegroundWindow() };
        let pid = owner(front);
        let playing = self.who.as_ref().map(|w| w.0.pid);
        // Windows gives the number of a program that closed to another one
        self.paths.retain(|p, _| all.iter().any(|w| w.pid == *p));
        self.front = if front.is_invalid() {
            Front::Nobody
        } else if glass::is_glass(front) {
            Front::Glass
        } else if playing == Some(pid) {
            Front::Game
        } else if self.program(pid).is_some_and(|p| locked(&p.1)) {
            Front::Nobody
        } else {
            Front::Other
        };
        let mine = playing.and_then(|p| (0..all.len()).filter(|i| all[*i].pid == p).max_by_key(|i| all[*i].size()));
        let game = mine.map(|i| all[i].monitor);
        if t - self.screens_at > 5.0 || self.screens.iter().any(moved) || game.is_some_and(|g| !self.screens.iter().any(|s| s.id == g)) {
            (self.screens, self.screens_at) = (sys::screens(), t);
        }
        let want = self.config();
        // the sample goes where DarkHub is: that is where the user looks
        let Some(screen) = pick(&want.settings.monitor, &self.screens, game.or((!front.is_invalid()).then(|| on(front)))) else {
            self.sight = false;
            return;
        };
        if (self.screen, self.dpi) != (screen.at, screen.scale) {
            // it was made for another monitor, or for this one as it was
            (self.panel, self.screen, self.dpi) = (None, screen.at, screen.scale);
        }
        self.area = screen.at;
        let here = mine.filter(|i| all[*i].monitor == screen.id);
        if let Some(i) = here.filter(|_| want.settings.monitor == "game") {
            self.area = inside(&all[i], Some(screen.at));
        }
        // the desktop is on no monitor: when it is lifted over the others, it covers the game
        let other = if desktop(&class(front)) { 0 } else { on(front) };
        let covered = mine.is_some_and(|i| over(&all, i, if here.is_some() { self.probe() } else { [0, 1].map(|a| (all[i].at[a] + all[i].at[a + 2]) / 2) }));
        self.sight = hud::in_sight(self.front, game, other, covered);
        if self.sight {
            self.mind.seen(t);
        }
    }
    /// A point where the overlay is, whatever its size.
    fn probe(&self) -> [i32; 2] {
        let (l, size) = (&self.layout.0, vec2(160.0, 60.0));
        let at = hud::spot(self.area, self.dpi, size, &l.anchor, vec2(l.offset_x, l.offset_y));
        [at[0] + (size.x * self.dpi / 2.0) as i32, at[1] + (size.y * self.dpi / 2.0) as i32]
    }

    // ------------------------------------------------------------------ numbers
    /// PresentMon, on a thread. The first time it comes from the internet. `again`: also after it failed.
    fn prepare(&mut self, again: bool) {
        if self.preparing || matches!(self.meter, Meter::Ready(_)) || matches!(self.meter, Meter::Failed(_)) && !again {
            return;
        }
        (self.meter, self.preparing) = (Meter::Unknown, true);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let r = present_mon(|p| {
                let _ = tx.send(Order::Meter(Meter::Fetching(p)));
            });
            let _ = tx.send(Order::Meter(match r {
                Ok(f) => Meter::Ready(f),
                Err(e) => Meter::Failed(e),
            }));
        });
    }
    fn sample(&mut self, c: &Config) {
        let t = self.t();
        let frames = self.main.only(self.capture.as_ref().map(Capture::take).unwrap_or_default());
        let new = !frames.is_empty();
        if new {
            self.mind.framed();
            self.window.add(frames::real(), &frames);
            // the time on the desktop is not part of how the game ran
            if matches!(self.front, Front::Game | Front::Glass) {
                frames.iter().for_each(|f| self.session.push(f));
            }
        }
        // it stopped by itself while the game goes on
        let end = self.capture.as_ref().and_then(|c| held(&c.end).take());
        if let Some(e) = end {
            self.capture = None;
            self.fell += 1;
            if self.fell < 3 { self.measure() } else { self.meter = Meter::Failed(fail("O PresentMon parou:", "PresentMon stopped:").with(e)) }
        }
        let second = t >= self.second_at;
        if second {
            self.second_at = t + 1.0;
        }
        if t < self.sample_at && !second {
            if new {
                // between two readings only the graph moves
                self.now = Arc::new(Now { trace: self.window.trace(), ..(*self.now).clone() });
            }
            return;
        }
        // a little early is better than one step late
        self.sample_at = t + c.settings.interval_ms as f64 / 1000.0 - 0.06;
        dh_core::sensors::every_second();
        let snap = sensed().snap(Instant::now()).unwrap_or_default();
        let g = snap.main_gpu();
        let frames = self.window.stats();
        let (gw, cw) = (g.and_then(|g| g.power).map(f64::from), snap.cpu_power.map(f64::from));
        if second {
            let nvml = self.nvml.get_or_insert_with(|| nvml_wrapper::Nvml::init().ok());
            self.nv = nvml.as_ref().zip(g).map(|(n, g)| nvidia(n, &g.name)).unwrap_or_default();
            self.ram_rate = self.ram_rate.or_else(ram_rate);
            // counted with the frames above, or what one costs would be wrong
            if matches!(self.front, Front::Game | Front::Glass) { self.energy.push(t, gw, cw, self.nv.joules) } else { self.energy.skip(self.nv.joules) }
            for (h, v) in self.history.iter_mut().zip([frames.as_ref().map(|f| f.fps as f32), g.and_then(|g| g.load), snap.cpu_load, g.and_then(|g| g.temp), snap.cpu_temp]) {
                // a second without a reading is a hole in the line, or the last one would look like the one of now
                h.push(v.unwrap_or(f32::NAN));
                if h.len() > layout::PAST {
                    h.remove(0);
                }
            }
            // only the frames know: Windows also says so of games that it draws in a window without borders
            if let (Some(f), Some((who, _))) = (&frames, &self.who) && !matches!(f.mode.as_str(), "" | "Other") {
                self.exclusive = f.mode.starts_with("Hardware: Legacy").then(|| who.name.clone());
                if self.exclusive.is_some() && c.settings.on && !cfg!(test) && self.told.insert(who.exe.to_lowercase()) {
                    let t = I18n::new(settings::lang());
                    // the page says it too, but who is in the game does not see the page
                    sys::notify(t.tx("O overlay não aparece neste jogo", "The overlay does not show in this game"), &fill(t.tx("{g} usa tela cheia exclusiva: nenhuma janela aparece por cima dele. No jogo, escolha tela cheia sem bordas.", "{g} uses exclusive full screen: no window can be over it. In the game, choose borderless full screen."), &[("g", &who.name)]), false);
                }
            }
        }
        let power = power::power(&c.power, (g.map_or("", |g| &g.name), &snap.cpu_name), gw, cw, frames.as_ref().map(|f| f.fps), self.session.frames, &self.energy);
        self.now = Arc::new(Now { frames, trace: self.window.trace(), target: crate::pacer::holding(), session: self.session.clone(), snap, nv: self.nv.clone(), ram_rate: self.ram_rate, power, history: self.history.clone(), clock: chrono::Local::now().format("%H:%M").to_string() });
        let dir = &c.settings.log_folder;
        if let (true, false, Some((who, _)), Some(_)) = (second, dir.is_empty(), &self.who, &self.now.frames) {
            let tx = &self.tx;
            // a folder that takes too long loses lines, and the game nothing
            let _ = self.log.get_or_insert_with(|| logger(tx.clone())).try_send((dir.into(), who.exe.clone(), self.now.clone()));
        }
    }

    // --------------------------------------------------------------------- show
    fn tick(&mut self) {
        let (t, c) = (self.t(), self.config());
        if self.save_at.is_some_and(|s| t >= s) {
            self.save_at = None;
            settings::save_later(FILE, &*c);
        }
        if self.who.as_mut().is_some_and(|w| w.1.closed()) {
            self.finish();
        }
        if self.mind.on {
            if t - self.shelf_at > 600.0 {
                self.shelf_at = t;
                let tx = self.tx.clone();
                std::thread::spawn(move || tx.send(Order::Shelf(Shelf::read())));
            }
            if t >= self.look_at {
                self.look_at = t + 1.0;
                self.find();
            }
        }
        if self.who.is_some() || self.phase() == Phase::Preview {
            self.place();
        }
        if self.who.is_some() {
            self.sample(&c);
        }
        if self.mind.tired(t, self.able()) {
            self.finish();
        }
        if self.panel.as_ref().is_some_and(|p| !p.alive()) {
            self.panel = None;
        }
        self.display(&c);
        self.bind(&c.settings);
        self.publish();
    }
    fn tag(&mut self, phase: Phase, s: &Settings, l: &I18n) -> Tag {
        let t = self.t();
        let name = self.who.as_ref().map_or("", |w| w.0.name.as_str());
        let without = || match &self.meter {
            Meter::Failed(e) => e.text(l),
            Meter::Fetching(p) => format!("{} {:.0}%", l.tx("Preparando o medidor de quadros…", "Preparing the frame meter…"), p * 100.0),
            _ => l.tx("Este programa não mostra quadros para medir", "This program shows no frames to measure").into(),
        };
        match phase {
            // the panel keeps it there while it is open: no time to say
            Phase::Preview => Tag::Preview(if self.panel.is_some() { 0 } else { self.mind.left(t).ceil() as u32 }),
            Phase::Measuring if self.able() => Tag::Note(fill(l.tx("Medindo {n}…", "Measuring {n}…"), &[("n", name)])),
            Phase::Silent => Tag::Note(without()),
            Phase::Measuring if matches!(self.meter, Meter::Fetching(_)) => Tag::Note(without()),
            // what went wrong is said, and then only the sensors stay
            Phase::Measuring | Phase::Live => {
                let since = t - *self.live.get_or_insert(t);
                let keys = || self.keys.iter().zip([&s.hotkey, &s.panel_key]).any(|(b, k)| !k.is_empty() && !refused(b));
                if !self.mind.has_frames() && since < 10.0 { Tag::Note(without()) } else if s.hint && since < 6.0 && keys() { Tag::Hint } else { Tag::None }
            }
            _ => Tag::None,
        }
    }
    fn hide(&mut self) {
        let t = self.t();
        if let Some(s) = self.shown.as_mut().filter(|s| s.visible) {
            s.visible = false;
            self.idle = t;
            self.hud.iter().for_each(|h| h.show(s.clone()));
        }
    }
    fn display(&mut self, c: &Config) {
        let (t, phase) = (self.t(), self.phase());
        if !phase.on_screen() {
            self.hide();
            // it costs memory: gone when no game is there any more
            if matches!(phase, Phase::Off | Phase::Armed) && t - self.idle > 1.0 {
                (self.hud, self.shown) = (None, None);
            }
            return;
        }
        let l = self.me.speaks();
        let tag = self.tag(phase, &c.settings, &l);
        let (layout, scale, opacity) = self.layout.clone();
        let now = if phase == Phase::Preview { layout::SAMPLE.clone() } else { self.now.clone() };
        // one that Windows did not give is not promised
        let keys = [(0, &c.settings.hotkey), (1, &c.settings.panel_key)].map(|(i, k)| Arc::from(if refused(&self.keys[i]) { "" } else { k.as_str() }));
        let new = Show { visible: true, layout, scale, opacity, now, area: self.area, dpi: self.dpi, tag, keys, t: l };
        if self.hud.as_ref().is_none_or(|h| !h.alive()) {
            self.broken += u32::from(self.hud.is_some());
            if self.broken > 3 {
                self.said = Some(fail("A janela do overlay fechou com erro várias vezes. Escolha outro modelo.", "The window of the overlay closed with an error several times. Choose another layout."));
                return;
            }
            self.hud = Some(Hud::open(self.me.clone(), new.clone()));
            self.shown = Some(new);
        } else if self.shown.as_ref().is_none_or(|s| !same(s, &new)) {
            self.hud.iter().for_each(|h| h.show(new.clone()));
            self.shown = Some(new);
        }
    }
    /// The second shortcut only exists while it does something: other programs use it too.
    fn bind(&mut self, s: &Settings) {
        let t = self.t();
        // the page is not drawn any more, so nobody will say that it stopped hearing
        self.listening &= frames::real() - (self.me.watched.load(Relaxed) as f64) < 2000.0;
        let there = self.phase().on_screen() || self.panel.is_some() || self.who.is_some();
        let want = [s.hotkey.as_str(), if there { s.panel_key.as_str() } else { "" }].map(|k| if self.listening { "" } else { k });
        // the program that had it may have closed; it may also be the DarkHub that this one takes the place of
        let again = t >= self.again;
        if again {
            self.again = t + RETRY;
        }
        for (i, k) in want.into_iter().enumerate() {
            if self.keys[i].0 == k && !(again && refused(&self.keys[i])) {
                continue;
            }
            // the old one goes first: it may be the same keys
            self.keys[i] = (k.into(), None);
            if !k.is_empty() {
                let tx = self.tx.clone();
                self.keys[i].1 = Some(Hotkey::new(k, move || {
                    let _ = tx.send(if i == 0 { Order::Press } else { Order::Panel });
                }));
            }
        }
    }
    fn publish(&self) {
        let t = self.t();
        let keys = [0, 1].map(|i| self.keys[i].1.as_ref().and_then(|r| r.as_ref().err().copied()));
        let v = View { phase: self.phase(), who: self.who.as_ref().map(|w| w.0.clone()), now: self.now.clone(), left: self.mind.left(t), meter: self.meter.clone(), exclusive: self.exclusive.clone(), cost: self.hud.as_ref().map_or(0, Hud::cost), keys, log: self.said.clone() };
        let was = std::mem::replace(&mut *held(&self.me.view), Arc::new(v.clone()));
        let same = was.phase == v.phase && was.who == v.who && Arc::ptr_eq(&was.now, &v.now) && was.left.ceil() == v.left.ceil() && was.meter == v.meter && was.exclusive == v.exclusive && was.keys == v.keys && was.log == v.log;
        // the page is on the screen, or its line in the settings changed
        if !same {
            self.panel.iter().for_each(Glass::wake);
        }
        if !same && (was.phase != v.phase || (frames::real() as u64).saturating_sub(self.me.watched.load(Relaxed)) < 2500) {
            self.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}
/// Windows did not give this shortcut.
fn refused(k: &(String, Option<Result<Hotkey, &'static str>>)) -> bool {
    matches!(k.1, Some(Err(_)))
}
/// Nothing new to draw.
fn same(a: &Show, b: &Show) -> bool {
    a.visible == b.visible && Arc::ptr_eq(&a.layout, &b.layout) && Arc::ptr_eq(&a.now, &b.now) && (a.scale, a.opacity, a.area, a.dpi) == (b.scale, b.opacity, b.area, b.dpi) && a.tag == b.tag && a.keys == b.keys && a.t.lang == b.t.lang
}

/// The last sensor sample and when it came, and (time, GPU + CPU watts) of the last seconds for the calibration.
struct Sensed {
    last: Option<(Instant, Arc<Snapshot>)>,
    watts: Vec<(f64, f64)>,
}
/// The sensors answer every 5 seconds at the slowest. Past this they stopped: an old number is not shown as the one of now.
const SILENT: Duration = Duration::from_secs(10);
impl Sensed {
    fn snap(&self, now: Instant) -> Option<Arc<Snapshot>> {
        self.last.as_ref().filter(|l| now.saturating_duration_since(l.0) < SILENT).map(|l| l.1.clone())
    }
}
static SENSED: Mutex<Sensed> = Mutex::new(Sensed { last: None, watts: vec![] });
fn sensed() -> MutexGuard<'static, Sensed> {
    held(&SENSED)
}
/// Follows the sensors whatever page is open.
pub fn follow() {
    let start = Instant::now();
    dh_core::sensors::observe(move |s| {
        let mut l = sensed();
        let w = s.main_gpu().and_then(|g| g.power).zip(s.cpu_power).filter(|(g, c)| *g > 0.0 && *c > 0.0);
        match w {
            Some((g, c)) => l.watts.push((start.elapsed().as_secs_f64(), f64::from(g + c))),
            None => l.watts.clear(), // a missing reading would end up in the result as hidden load
        }
        if l.watts.len() > 30 {
            l.watts.remove(0);
        }
        l.last = Some((Instant::now(), Arc::new(s.clone())));
    });
}
pub fn watts() -> Vec<(f64, f64)> {
    dh_core::sensors::every_second();
    let l = sensed();
    l.snap(Instant::now()).map(|_| l.watts.clone()).unwrap_or_default()
}

// ------------------------------------------------------------ other readings
fn nvidia(n: &nvml_wrapper::Nvml, name: &str) -> Nv {
    use nvml_wrapper::bitmasks::device::ThrottleReasons as T;
    let Some(d) = (0..n.device_count().unwrap_or(0)).filter_map(|i| n.device_by_index(i).ok()).find(|d| d.name().is_ok_and(|x| x == name)) else { return Nv::default() };
    let limits = d.current_throttle_reasons().ok().map(|r| {
        [(T::SW_POWER_CAP, "swPowerCap"), (T::HW_SLOWDOWN, "hwSlowdown"), (T::SYNC_BOOST, "syncBoost"), (T::SW_THERMAL_SLOWDOWN, "swThermal"), (T::HW_THERMAL_SLOWDOWN, "hwThermal"), (T::HW_POWER_BRAKE_SLOWDOWN, "hwPowerBrake"), (T::DISPLAY_CLOCK_SETTING, "displayClock")].into_iter().filter(|(b, _)| r.contains(*b)).map(|(_, s)| s).collect()
    });
    Nv {
        pcie: d.current_pcie_link_gen().ok().zip(d.current_pcie_link_width().ok()),
        encoder: d.encoder_utilization().ok().map(|u| u.utilization.into()),
        decoder: d.decoder_utilization().ok().map(|u| u.utilization.into()),
        limits,
        joules: d.total_energy_consumption().ok().map(|mj| mj as f64 / 1000.0),
    }
}
/// Configured speed of the memory in MT/s, from the firmware tables (not a live counter).
fn ram_rate() -> Option<f64> {
    use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
    let mut b = vec![0u8; unsafe { GetSystemFirmwareTable(RSMB, 0, None) } as usize];
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut b)) } as usize;
    smbios_rate(b.get(8..n.min(b.len()))?)
}
fn smbios_rate(mut t: &[u8]) -> Option<f64> {
    let mut best = None;
    while t.len() >= 4 {
        let (kind, len) = (t[0], t[1] as usize);
        if len < 4 || len > t.len() || kind == 127 {
            break;
        }
        // type 17, one memory module: configured speed at 0x20, rated speed at 0x15; an empty socket has size 0
        let word = |at: usize| (at + 2 <= len).then(|| u16::from_le_bytes([t[at], t[at + 1]])).filter(|v| !matches!(v, 0 | 0xFFFF));
        if kind == 17 && word(0x0C).is_some() {
            best = best.max(word(0x20).or(word(0x15)));
        }
        let text = &t[len..];
        t = &text[text.windows(2).position(|w| w == [0, 0])? + 2..];
    }
    best.map(f64::from)
}

const COLUMNS: [(&str, &str, usize); 13] = [("fps", "fps", 1), ("frametime_ms", "frametime", 2), ("low1_fps", "low1", 1), ("low01_fps", "low01", 1), ("latency_ms", "latency", 1), ("cpu_pct", "cpu.load", 1), ("cpu_c", "cpu.temp", 1), ("cpu_w", "cpu.power", 1), ("gpu_pct", "gpu.load", 1), ("gpu_c", "gpu.temp", 1), ("gpu_w", "gpu.power", 1), ("vram_gb", "gpu.vram", 2), ("gpu_mhz", "gpu.clock", 0)];
/// The folder, the program and its numbers.
type Row = (String, String, Arc<Now>);
/// Writes the file of one session on a thread of its own, until it is dropped: the folder may be on a slow disk or on
/// another PC, and neither the overlay nor closing DarkHub waits for it.
fn logger(tx: Sender<Order>) -> SyncSender<Row> {
    let (put, rows) = sync_channel::<Row>(30);
    std::thread::spawn(move || {
        let (mut log, mut said) = (Log::default(), None);
        for (dir, exe, now) in rows {
            let e = log.write(Path::new(&dir), &exe, &now).err().map(|e| fail("O arquivo da sessão não foi gravado:", "The session file was not written:").with(e));
            if e != said {
                said = e.clone();
                let _ = tx.send(Order::Logged(e));
            }
        }
    });
    put
}
/// One line a second while a game is measured. What was not read stays empty, never zero.
#[derive(Default)]
struct Log(Option<(String, PathBuf)>);
impl Log {
    fn write(&mut self, dir: &Path, game: &str, n: &Now) -> std::io::Result<()> {
        if self.0.as_ref().is_none_or(|(g, f)| g != game || f.parent() != Some(dir)) {
            let safe: String = game.chars().map(|c| if c.is_alphanumeric() || "-._".contains(c) { c } else { '_' }).collect();
            let f = dir.join(format!("darkhub-{safe}-{}.csv", fsx::stamp()));
            let head = COLUMNS.map(|c| c.0).join(",");
            std::fs::create_dir_all(dir)?;
            std::fs::OpenOptions::new().write(true).create_new(true).open(&f)?.write_all(format!("time,{head}\n").as_bytes())?;
            self.0 = Some((game.into(), f));
        }
        let row = COLUMNS.map(|(_, id, d)| match layout::read(id, n) {
            Some(layout::Val::N(v)) => format!("{v:.d$}"),
            _ => String::new(),
        }).join(",");
        let f = &self.0.as_ref().expect("set above").1;
        std::fs::OpenOptions::new().append(true).open(f)?.write_all(format!("{},{row}\n", chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)).as_bytes())
    }
}

#[cfg(test)]
#[path = "overlay_vm.rs"]
mod vm;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    fn old(settings: &str) -> Config {
        serde_json::from_str::<Config>(&format!(r#"{{"settings":{settings}}}"#)).unwrap().checked()
    }
    #[test]
    fn settings_come_from_electron_and_are_checked() {
        let d = temp("overlay");
        std::fs::write(d.join("overlay.json"), r#"{"layout":"custom","position":"br","monitor":"2528732444","scale":9,"metrics":["fps","nope"],"psuWatts":850,"tariff":1.1,"labels":{},"powerCal":null}"#).unwrap();
        std::fs::write(d.join("overlay-layouts.json"), format!(r#"{{"active":"b","layouts":[{{"id":"a","widgets":[]}},{},{{"id":3}}]}}"#, r#"{"id":"b","name":"B","widgets":[{"type":"text","text":"x"}]}"#)).unwrap();
        let c = Config::from_electron(&d);
        assert_eq!((c.settings.monitor.as_str(), c.settings.scale, c.own().unwrap().id.as_str()), ("game", 2.5, "b"));
        assert_eq!((c.power.psu_watts, c.power.tariff, c.layouts.len()), (850.0, 1.1, 2));
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.checked(), c, "what is new stays as it is");
        std::fs::remove_dir_all(&d).unwrap();
        let none = Config::from_electron(&d);
        assert_eq!((none.settings.clone(), none.layouts.len()), (Settings::default(), 0));
        assert_eq!(none.current(), none.current(), "the same blocks every time");
    }
    /// A shortcut that Windows cannot take would leave the overlay without a way to put it away.
    #[test]
    fn there_is_always_a_shortcut() {
        let keys = |hotkey: &str, panel: &str| {
            let c = serde_json::from_value::<Config>(serde_json::json!({ "version": 2, "settings": { "hotkey": hotkey, "panelKey": panel } })).unwrap().checked();
            [c.settings.hotkey, c.settings.panel_key]
        };
        assert_eq!(keys("Alt+K", "F7"), ["Alt+K", "F7"]);
        assert_eq!(keys("", ""), ["Ctrl+Shift+F9", ""], "the panel can be without one");
        assert_eq!(keys("CommandOrControl+K", "K"), ["Ctrl+Shift+F9", "Ctrl+Shift+F10"]);
        assert_eq!(keys("shift+ctrl+f10", "Ctrl+Shift+F10"), ["shift+ctrl+f10", "Ctrl+Shift+F9"], "never the same keys for both");
        // nobody loses a layout for having many
        let many: Vec<_> = (0..60).map(|i| serde_json::json!({ "id": format!("l{i}"), "widgets": [] })).collect();
        assert_eq!(serde_json::from_value::<Config>(serde_json::json!({ "version": 2, "layouts": many })).unwrap().checked().layouts.len(), 60);
    }
    /// The alpha put everything at 0/0 and called its simple layout "compact".
    #[test]
    fn settings_of_the_alpha_are_renewed() {
        let c = old(r#"{"layout":"compact","position":"tl","offsetX":0,"offsetY":0,"background":0.72,"metrics":["fps","frametime","graph","cpu","cpuTemp","gpu","gpuTemp"]}"#);
        assert_eq!((c.settings.layout.as_str(), c.settings.position.as_str(), c.settings.background), ("dh-compact", "", None));
        let (l, ..) = c.current();
        assert_eq!((l.anchor.as_str(), l.offset_x, l.offset_y), ("tl", 16.0, 16.0));
        // another corner keeps it, with the sign that keeps it on the screen
        let (l, ..) = old(r#"{"layout":"oc","position":"br"}"#).current();
        assert_eq!((l.id.as_str(), l.anchor.as_str(), l.offset_x, l.offset_y), ("overclocker", "br", -16.0, -16.0));
        // a distance that was chosen is not touched
        let (l, ..) = old(r#"{"layout":"advanced","position":"tr","offsetX":-3,"offsetY":40,"background":0.5}"#).current();
        assert_eq!((l.id.as_str(), l.offset_x, l.offset_y, l.theme.background_opacity), ("rivatuner", -3.0, 40.0, 0.5));
        // other values in the simple layout: it goes on as a layout of the user
        let c = old(r#"{"layout":"compact","position":"bl","scale":1.4,"metrics":["fps","ram","latency"]}"#);
        let l = c.own().unwrap();
        assert_eq!((l.anchor.as_str(), l.scale, l.offset_x, l.offset_y, l.widgets[1].keys.as_slice()), ("bl", 1.4, 16.0, -16.0, &["ram.load".to_string(), "latency".into()][..]));
        // the copy of the classic that nobody made goes away; one in use, or changed, stays
        let mut copy = Layout { id: "x1".into(), ..layout::preset("rivatuner") };
        let with = |layout: &str, l: &Layout| serde_json::from_value::<Config>(serde_json::json!({ "settings": { "layout": layout }, "active": "x1", "layouts": [l] })).unwrap().checked();
        assert_eq!((with("compact", &copy).layouts.len(), with("custom", &copy).layouts.len()), (0, 1));
        copy.widgets.pop();
        assert_eq!(with("compact", &copy).layouts.len(), 1);
        // a bar at the edge without round corners was made to touch it
        assert_eq!(with("custom", &Layout { id: "x1".into(), ..layout::preset("topbar") }).own().unwrap().offset_y, 0.0);
    }
    #[test]
    fn place_and_size_belong_to_the_layout_in_use() {
        let mut c = Config::default().checked();
        assert_eq!(c.look(), Look { corner: "tl".into(), x: 16.0, y: 16.0, size: 1.0, opacity: 1.0, back: 0.8 });
        c.set_look(&Look { size: 1.5, ..c.look() });
        assert!(c.settings.position.is_empty() && c.settings.background.is_none(), "only what changed is kept");
        c.set_corner("br");
        assert_eq!((c.look().x, c.look().y, c.look().size), (-16.0, -16.0, 1.5));
        // the bar hangs from the edge wherever it goes
        c.settings.layout = "dh-bar".into();
        c.set_corner("bc");
        assert_eq!((c.look().x, c.look().y), (0.0, 0.0));
        // one without a box does not get one from the settings
        c.set_look(&Look { back: 0.4, ..c.look() });
        assert_eq!((c.current().0.theme.background_opacity, c.dressed("dh-stream").theme.background_opacity), (0.4, 0.0));
        // a layout of the user has all that inside of it
        c.layouts.push(Layout { id: "me".into(), ..layout::preset("neon") });
        (c.settings.layout, c.active) = ("custom".into(), "me".into());
        c.set_corner("tr");
        c.set_look(&Look { size: 2.0, opacity: 0.5, ..c.look() });
        assert_eq!((c.layouts[0].anchor.as_str(), c.layouts[0].scale, c.layouts[0].opacity, c.settings.scale), ("tr", 2.0, 0.5, 1.5));
        assert_eq!((c.current().1, c.look().size), (1.0, 2.0));
        // blocks that were taken out
        c.settings.hidden = vec!["graph".into(), "gpu".into()];
        let ids: Vec<String> = c.dressed("dh-bar").widgets.into_iter().filter(|w| !w.hidden).map(|w| w.id).collect();
        assert_eq!(ids, ["fps", "low", "bar1", "cpu", "bar3", "ram", "bar4", "clock"], "no two lines in a row");
    }
    #[test]
    fn one_game_has_its_own_switch() {
        let mut s = Settings::default();
        assert!(!s.shows("a.exe"));
        s.show_in("a.exe", true);
        assert!(s.on && s.shows("A.EXE") && s.shows("b.exe"));
        s.show_in("a.exe", false);
        s.show_in("a.exe", false);
        assert!(!s.shows("A.exe") && s.shows("b.exe") && s.never.len() == 1);
        s.game = "b.exe".into();
        assert!(!s.shows("c.exe"));
        s.show_in("c.exe", true);
        assert!(s.shows("c.exe") && !s.shows("b.exe"));
    }
    #[test]
    fn sensors_that_stopped_are_not_the_ones_of_now() {
        let now = Instant::now();
        let s = Sensed { last: Some((now, Arc::new(Snapshot { cpu_temp: Some(70.0), ..Default::default() }))), watts: vec![] };
        assert_eq!(s.snap(now + Duration::from_secs(5)).unwrap().cpu_temp, Some(70.0), "on battery they come every 5 seconds");
        assert!(s.snap(now + SILENT).is_none());
    }
    /// A program that does not let itself be opened is looked for in the list, and not on every tick.
    #[test]
    fn a_protected_game_is_followed_without_its_handle() {
        let mut a = Alive(None, std::process::id(), None);
        assert!(!a.closed());
        a.1 = u32::MAX;
        assert!(!a.closed(), "the list was read a moment ago");
        a.2 = Instant::now().checked_sub(Duration::from_secs(3));
        assert!(a.closed());
    }
    #[test]
    fn monitor_choice() {
        let m = |key: &str, id, primary| sys::Screen { key: key.into(), name: String::new(), primary, at: [0; 4], work: [0; 4], hz: 60, scale: 1.0, id };
        let all = [m("a@-1080,-672", 1, false), m("b@0,0", 2, true)];
        let p = |w, g| pick(w, &all, g).unwrap().id;
        assert_eq!([p("primary", Some(1)), p("game", Some(1)), p("game", None), p("unplugged@9,9", Some(1)), p("a@-1080,-672", Some(2))], [2, 1, 2, 1, 1]);
        assert!(pick("game", &[], None).is_none());
        // moved in the settings of Windows: the same monitor, unless two have that name
        let named = |name: &str, at: &str, id| sys::Screen { name: name.into(), ..m(&format!("{name}@{at}"), id, false) };
        let mut all = vec![named("AOC 24", "2560,0", 1), named("DELL", "0,0", 2)];
        let at = |all: &[sys::Screen]| chosen("AOC 24@-1920,0", all).map(|s| s.id);
        assert_eq!(at(&all), Some(1));
        all.push(named("AOC 24", "0,-1080", 3));
        assert_eq!((at(&all), chosen("AOC 24@0,-1080", &all).map(|s| s.id), chosen("Monitor@5,5", &[named("Monitor", "0,0", 4)]).is_none()), (None, Some(3), true));
    }
    /// The browser covers the game, and the chat on the other monitor is in front: the overlay would be over the browser.
    #[test]
    fn a_window_over_the_game() {
        let w = |pid, at, solid| Seen { pid, window: HWND::default(), at, monitor: 1, solid };
        let (screen, corner) = ([0, 0, 2560, 1440], [96, 46]);
        let chat = w(5, [-1080, -672, 0, 1248], true);
        let game = || w(1, screen, true);
        assert!(!over(&[w(5, chat.at, true), game()], 1, corner), "the chat is beside it");
        assert!(over(&[w(5, chat.at, true), w(6, [-8, -8, 2568, 1448], true), game()], 2, corner));
        assert!(!over(&[game(), w(6, screen, true)], 0, corner), "behind it");
        // half of the screen: only where the overlay is
        let half = [w(6, [0, 0, 1280, 1440], true), game()];
        assert!(over(&half, 1, corner) && !over(&half, 1, [2400, 46]));
        assert!(!over(&[w(7, screen, false), w(1, [0, 0, 600, 400], true), game()], 2, corner), "the glass of another program, and another window of the game");
        // "show desktop" lifts the desktop over everything
        assert!(desktop("WorkerW") && desktop("Progman") && !desktop("Shell_TrayWnd"));
        assert!(locked("LockApp.exe") && locked("Bubbles.SCR") && !locked("explorer.exe") && !locked("scr.exe"));
    }
    #[test]
    fn which_programs_are_games() {
        let shelf = Shelf { dirs: vec![(r"E:\Jogos\Celeste".into(), "Celeste".into())], exes: vec![(r"c:\baixados\doom.exe".into(), "DOOM".into())] };
        let open = crate::launch::Playing { name: "Meu jogo".into(), dir: r"D:\x\meu".into(), count: Default::default(), id: String::new(), waiting: false };
        let s = Settings { never: vec!["Skip.exe".into()], ..Default::default() };
        let g = |p: &str| game(Path::new(p), &s, &shelf, Some(&open));
        for (path, name) in [
            (r"D:\Steam\steamapps\common\Half-Life 2\hl2.exe", Some("Half-Life 2")),
            (r"C:\Program Files\Epic Games\Fortnite\Binaries\Win64\FortniteClient-Win64-Shipping.exe", Some("Fortnite")),
            (r"C:\XboxGames\Forza Horizon 5\Content\ForzaHorizon5.exe", Some("Forza Horizon 5")),
            (r"D:\Games\solo.exe", Some("solo")),
            (r"E:\Jogos\Celeste\Celeste.exe", Some("Celeste")),
            (r"C:\Baixados\DOOM.exe", Some("DOOM")),
            (r"C:\Baixados\outro.exe", None),
            (r"D:\x\meu\bin\run.exe", Some("Meu jogo")),
            (r"D:\x\meu2\run.exe", None),
            (r"D:\Steam\steamapps\common\Skip\skip.exe", None),
            (r"D:\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe", None),
            (r"C:\Riot Games\Riot Client\RiotClientServices.exe", None),
            (r"D:\Steam\steamapps\common\X\EasyAntiCheat_Setup.exe", None),
            (r"D:\Steam\steamapps\common\Observer\TheObserver-Win64-Shipping.exe", Some("Observer")),
            (r"C:\Program Files\Google\Chrome\Application\chrome.exe", None),
        ] {
            assert_eq!(g(path).as_deref(), name, "{path}");
        }
        // one chosen by hand: only that one, wherever it is
        let s = Settings { game: "Editor.exe".into(), ..Default::default() };
        assert_eq!(game(Path::new(r"C:\a\editor.exe"), &s, &shelf, None).as_deref(), Some("editor"));
        assert_eq!(game(Path::new(r"D:\Steam\steamapps\common\Half-Life 2\hl2.exe"), &s, &shelf, None), None);
        assert!(shell("Explorer.EXE") && !shell("game.exe"));
    }
    #[test]
    fn this_pc_can_be_read() {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
        // as the engine's own thread
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let l = windows();
        assert!(l.iter().all(|w| w.at[2] > w.at[0]) && programs().iter().all(|p| p.0 != std::process::id()));
        println!("{} windows, ram {:?}", l.len(), ram_rate());
        let mut s = sys::screens();
        assert!(!s.is_empty() && !s.iter().any(moved), "the monitors are as they were read");
        s[0].scale += 0.25;
        assert!(moved(&s[0]) && moved(&sys::Screen { id: 0, ..s[0].clone() }), "another scale; a monitor that is not there");
        assert!(!Alive::new(std::process::id()).closed() && Alive::new(u32::MAX - 3).closed());
    }
    #[test]
    fn firmware_tables() {
        let mut module = vec![17u8, 0x22, 0, 0];
        module.resize(0x22, 0);
        module[0x0C] = 1;
        module[0x15..0x17].copy_from_slice(&3600u16.to_le_bytes());
        module[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
        module.extend(b"DIMM\0\0");
        let mut t = vec![0u8, 4, 0, 0, 0, 0];
        t.extend(&module);
        assert_eq!(smbios_rate(&t), Some(3200.0));
        assert_eq!(smbios_rate(&t[..20]), None);
        assert_eq!(smbios_rate(&[17, 200, 0, 0]), None);
    }
    #[test]
    fn log_has_one_file_per_session() {
        let d = temp("ovl-log");
        let mut l = Log::default();
        let n = &layout::SAMPLE;
        l.write(&d, "a:b.exe", n).unwrap();
        l.write(&d, "a:b.exe", &Now::default()).unwrap();
        let f = &l.0.as_ref().unwrap().1;
        let s = std::fs::read_to_string(f).unwrap();
        let rows: Vec<&str> = s.lines().collect();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.matches(',').count() == COLUMNS.len()) && rows[2].ends_with(&",".repeat(COLUMNS.len())));
        // a deleted folder is made again; one that cannot be made is reported
        let file = f.clone();
        assert!(l.write(&d.join("gone"), "x", n).is_ok() && l.write(&file.join("no"), "x", n).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_session_is_kept_when_it_says_something() {
        let who = Program { pid: 1, exe: "g.exe".into(), name: "G".into() };
        let mut s = Session::default();
        let mut play = |n: u32| (0..n).for_each(|_| s.push(&Frame { ms: 10.0, ..Default::default() }));
        play(900);
        assert!(Past::of(&who, &Session::default(), 1).is_none());
        play(300);
        let p = Past::of(&who, &s, 7).unwrap();
        assert_eq!((p.name.as_str(), p.at, p.seconds, p.fps, p.low1, p.line.len()), ("G", 7, 12.0, 100.0, 100.0, 12));
        // the list of the page, without a file: nothing is written by a picture or a test
        let e = Engine::default();
        e.edit_past(|l| l.extend([p.clone(), Past { at: 8, ..p }]));
        e.forget(Some(8));
        assert_eq!(e.past().len(), 1);
        e.forget(None);
        assert!(e.past().is_empty());
    }
    /// The page takes one out in the same moment in which a game that closed puts one in: none of the two is lost.
    #[test]
    fn two_hands_on_the_list_of_sessions() {
        let e = Arc::new(Engine::default());
        e.edit_past(|l| l.extend((0..200).map(|at| Past { at, ..Default::default() })));
        let other = e.clone();
        let page = std::thread::spawn(move || (0..200).for_each(|at| other.forget(Some(at))));
        (1000..1200).for_each(|at| e.edit_past(|l| l.insert(0, Past { at, ..Default::default() })));
        page.join().unwrap();
        assert!(e.past().len() == 200 && e.past().iter().all(|p| p.at >= 1000));
    }
    /// An error of the program: nothing stays as if it were working, and it goes on from there.
    #[test]
    fn a_worker_that_fails_says_so() {
        let (e, ctx) = (Engine::default(), egui::Context::default());
        let live = || e.pretend(View { phase: Phase::Live, ..Default::default() }, vec![]);
        let mut runs = 0;
        live();
        e.guard(&ctx, || {
            runs += 1;
            assert!(runs > 1, "an error, as the test wants");
        });
        assert!(runs == 2 && e.view().phase == Phase::Off && e.view().log.is_none(), "once: it is on again, and nobody has to know");
        live();
        e.guard(&ctx, || {
            runs += 1;
            panic!("an error, as the test wants");
        });
        assert!(runs == 5 && e.view().phase == Phase::Off && e.view().log.is_some(), "every time: it stops, and says so");
    }
    /// Under another name: DarkHub may be measuring a game on this PC right now.
    #[test]
    fn a_trace_that_is_not_there_is_no_error() {
        assert!(end_trace(&format!("DarkHubNativeTest{}", std::process::id())).is_ok());
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_measures_a_real_window() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("dhover");
        let e = Arc::new(Engine::default());
        e.reading.store(true, Relaxed);
        let mut c = Config::default().checked();
        (c.settings.on, c.settings.log_folder) = (true, r"C:\dh\ovl-log".into());
        *held(&e.config) = Some(Arc::new(c));
        println!("graphics card: {}", has_gpu());
        e.start(&egui::Context::default());
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(e.view().phase, Phase::Armed);
        // C:\dh\games\dhover: a folder of games, so nobody has to say what it is
        let mut c = std::process::Command::new(&exe).arg("16").spawn().unwrap();
        for _ in 0..12 {
            std::thread::sleep(Duration::from_secs(1));
            let v = e.view();
            println!("{:?} who={:?} meter={:?} exclusive={:?} frames={} {:?}", v.phase, v.who, v.meter, v.exclusive, v.now.session.frames, v.now.frames.as_ref().map(|f| f.fps));
        }
        assert_eq!(e.view().phase, Phase::Live);
        e.send(Order::Press);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(e.view().phase, Phase::Hidden);
        e.send(Order::Press);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(e.view().phase, Phase::Live);
        let _ = c.wait();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(e.view().phase, Phase::Armed, "gone within a second");
        println!("game itself:\n{}", std::fs::read_to_string(r"C:\dh\game.txt").unwrap());
        let last = e.past().first().cloned().expect("the session is kept");
        println!("{last:?}");
        let t = Instant::now();
        e.quit();
        println!("closed in {:?}", t.elapsed());
        assert!(t.elapsed() < Duration::from_secs(1));
        let q = dh_core::proc::ps("logman query -ets", Duration::from_secs(20)).unwrap();
        assert!(!q.contains(TRACE), "{q}");
        for f in std::fs::read_dir(r"C:\dh\ovl-log").unwrap().flatten() {
            println!("{:?}\n{}", f.file_name(), std::fs::read_to_string(f.path()).unwrap().lines().take(4).collect::<Vec<_>>().join("\n"));
        }
    }
}
