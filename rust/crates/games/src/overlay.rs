//! The overlay at work: which game is in front, its frames through Intel's PresentMon, the sensors, the log, and the
//! transparent window. Nothing enters the game.
use crate::float;
use crate::frames::{Csv, Session, Window};
use crate::fsx::{self, Fail, Res, fail};
use crate::layout::{self, Layout, Line, Now, Nv, Widget};
use crate::power::{self, Energy, Supply};
use dh_core::i18n::I18n;
use dh_core::sensors::Snapshot;
use dh_core::{proc, settings, sys, web};
use eframe::egui::{self, Rect, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const NAME: &str = "DarkHub Overlay";
const FILE: &str = "overlay";
/// Choices of the simple layout: name in the settings, metric it shows.
pub const SIMPLE: [(&str, &str); 13] = [("fps", "fps"), ("low1", "low1"), ("frametime", "frametime"), ("graph", ""), ("cpu", "cpu.load"), ("cpuTemp", "cpu.temp"), ("gpu", "gpu.load"), ("gpuTemp", "gpu.temp"), ("vram", "gpu.vram"), ("gpuClock", "gpu.clock"), ("ram", "ram.load"), ("cpuPower", "cpu.power"), ("latency", "latency")];
pub const LAYOUTS: [&str; 4] = ["compact", "advanced", "oc", "custom"];

// ------------------------------------------------------------------ settings
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub layout: String,
    pub position: String,
    pub offset_x: f32,
    pub offset_y: f32,
    /// game, primary, cursor or the name Windows gives the monitor.
    pub monitor: String,
    pub scale: f32,
    pub opacity: f32,
    pub background: f32,
    pub interval_ms: u64,
    pub hotkey: String,
    pub metrics: Vec<String>,
    pub log_folder: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self { layout: "compact".into(), position: "tl".into(), offset_x: 0.0, offset_y: 0.0, monitor: "game".into(), scale: 1.0, opacity: 1.0, background: 0.72, interval_ms: 500, hotkey: "Ctrl+Shift+F9".into(), metrics: SIMPLE[..8].iter().map(|m| m.0.into()).collect(), log_folder: String::new() }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    pub power: Supply,
    pub active: String,
    pub layouts: Vec<Layout>,
}
impl Config {
    fn checked(mut self) -> Self {
        let (s, d) = (&mut self.settings, Settings::default());
        let num = |v: &mut f32, lo: f32, hi: f32, or: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
        if !LAYOUTS.contains(&s.layout.as_str()) {
            s.layout = d.layout;
        }
        if !layout::CORNERS.contains(&s.position.as_str()) {
            s.position = d.position;
        }
        if !["game", "primary", "cursor"].contains(&s.monitor.as_str()) && !s.monitor.starts_with(r"\\.\") {
            s.monitor = d.monitor;
        }
        num(&mut s.offset_x, -4000.0, 4000.0, 0.0);
        num(&mut s.offset_y, -4000.0, 4000.0, 0.0);
        num(&mut s.scale, 0.6, 2.5, d.scale);
        num(&mut s.opacity, 0.2, 1.0, d.opacity);
        num(&mut s.background, 0.0, 1.0, d.background);
        if ![250, 500, 1000].contains(&s.interval_ms) {
            s.interval_ms = d.interval_ms;
        }
        s.metrics.retain(|m| SIMPLE.iter().any(|x| x.0 == m));
        self.power.check();
        self.layouts.truncate(50);
        self.layouts = std::mem::take(&mut self.layouts).into_iter().map(Layout::checked).collect();
        if self.layouts.is_empty() {
            self.layouts.push(layout::preset("rivatuner"));
        }
        if !self.layouts.iter().any(|l| l.id == self.active) {
            self.active = self.layouts[0].id.clone();
        }
        self
    }
    /// First time: what the Electron edition had, read only.
    pub fn from_electron(dir: &Path) -> Self {
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap_or_default();
        let (a, b) = (read("overlay.json"), read("overlay-layouts.json"));
        let l: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
        Self {
            settings: serde_json::from_slice(&a).unwrap_or_default(),
            power: serde_json::from_slice(&a).unwrap_or_default(),
            active: l["active"].as_str().unwrap_or("").into(),
            layouts: l["layouts"].as_array().into_iter().flatten().filter_map(|l| serde_json::from_value(l.clone()).ok()).collect(),
        }.checked()
    }
    pub fn load() -> Self {
        if settings::data_dir().join(format!("{FILE}.json")).is_file() { settings::load::<Self>(FILE).checked() } else { Self::from_electron(&settings::electron_dir()) }
    }
    pub fn save(&self) -> std::io::Result<()> {
        settings::save(FILE, self)
    }
    /// The layout in use and how much the general size and opacity change it.
    pub fn current(&self) -> (Layout, f32, f32) {
        let s = &self.settings;
        if let ("custom", Some(l)) = (s.layout.as_str(), self.layouts.iter().find(|l| l.id == self.active)) {
            return (l.clone(), 1.0, 1.0);
        }
        let mut l = match s.layout.as_str() {
            "advanced" => layout::preset("rivatuner"),
            "oc" => layout::preset("overclocker"),
            _ => simple(&s.metrics),
        };
        (l.anchor, l.offset_x, l.offset_y, l.theme.background_opacity) = (s.position.clone(), s.offset_x, s.offset_y, s.background);
        l.id = s.layout.clone();
        for (i, w) in l.widgets.iter_mut().enumerate() {
            w.id = format!("w{i}"); // the same in every frame
        }
        (l, s.scale, s.opacity)
    }
}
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

// -------------------------------------------------------------------- screens
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub id: String,
    pub primary: bool,
    /// Physical pixels: left, top, right, bottom.
    pub area: [i32; 4],
}
pub fn monitors() -> Vec<Monitor> {
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::core::BOOL;
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<Monitor>) };
        out.extend(monitor(m));
        true.into()
    }
    let mut v: Vec<Monitor> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut v as isize));
    }
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}
fn monitor(m: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<Monitor> {
    use windows::Win32::Graphics::Gdi::*;
    let mut i = MONITORINFOEXW::default();
    i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    unsafe { GetMonitorInfoW(m, (&raw mut i).cast()).as_bool() }.then(|| {
        let r = i.monitorInfo.rcMonitor;
        Monitor { id: fsx::wide(&i.szDevice), primary: i.monitorInfo.dwFlags & 1 != 0, area: [r.left, r.top, r.right, r.bottom] }
    })
}
/// The monitor to draw on. One that was unplugged falls back to the game's, then the main one.
fn pick(want: &str, all: &[Monitor], game: Option<&str>, cursor: Option<&str>) -> Option<Monitor> {
    let by = |id: Option<&str>| all.iter().find(|m| Some(m.id.as_str()) == id);
    let main = || all.iter().find(|m| m.primary).or(all.first());
    match want {
        "primary" => main(),
        "cursor" => by(cursor).or_else(main),
        "game" => by(game).or_else(main),
        id => by(Some(id)).or(by(game)).or_else(main),
    }.cloned()
}
/// Programs with a window, to fix one as the target.
pub fn windows_of_programs() -> Vec<(u32, String)> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::BOOL;
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(w).as_bool() && GetWindowTextLengthW(w) > 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                (*(out.0 as *mut Vec<u32>)).push(pid);
            }
        }
        true.into()
    }
    let mut pids: Vec<u32> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut pids as isize)) };
    let mut l: Vec<_> = fsx::processes().into_iter().filter(|p| p.0 != std::process::id() && pids.contains(&p.0) && !shell(&p.2)).map(|p| (p.0, p.2)).collect();
    l.sort_by_key(|p| p.1.to_lowercase());
    l
}
struct Front {
    pid: u32,
    name: String,
    monitor: Option<String>,
    /// Covers the whole monitor, as games do.
    full: bool,
}
/// Program in front; DarkHub and Windows' own surfaces do not count.
fn front() -> Option<Front> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId};
    let (w, pid) = unsafe {
        let w = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        (w, pid)
    };
    if w.is_invalid() || pid <= 4 || pid == std::process::id() {
        return None;
    }
    let name = fsx::process_path(pid).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).or_else(|| fsx::processes().into_iter().find(|p| p.0 == pid).map(|p| p.2))?;
    let on = monitor(unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) });
    let mut r = Default::default();
    let full = unsafe { GetWindowRect(w, &mut r) }.is_ok() && on.as_ref().is_some_and(|m| r.left <= m.area[0] && r.top <= m.area[1] && r.right >= m.area[2] && r.bottom >= m.area[3]);
    (!shell(&name)).then(|| Front { pid, name, monitor: on.map(|m| m.id), full })
}
fn shell(name: &str) -> bool {
    let n = name.to_lowercase();
    ["explorer", "searchhost", "startmenuexperiencehost", "shellexperiencehost", "textinputhost", "lockapp"].contains(&n.trim_end_matches(".exe"))
}
fn cursor() -> Option<String> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let mut p = Default::default();
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p).ok()?;
        monitor(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)).map(|m| m.id)
    }
}

// ----------------------------------------------------------------- PresentMon
const URL: &str = "https://github.com/GameTechDev/PresentMon/releases/download/v2.6.0/PresentMon-2.6.0-x64.exe";
const SHA: &str = "b2a706bc6ad475749e3b7e3409263aa1e6906d45bdcf993f6dbc0f660188f1af";
/// Its own name, so it never ends a capture of the Electron edition.
const TRACE: &str = "DarkHubNativeOverlay";

/// PresentMon in a folder only administrators can write: the checked file is the one that runs.
struct Tool {
    dir: PathBuf,
}
impl Tool {
    fn new(stop: &AtomicBool) -> Res<Self> {
        let kept = settings::data_dir().join("tools").join("PresentMon-2.6.0-x64.exe");
        if !web::sha256_file(&kept).is_ok_and(|h| h == SHA) {
            std::fs::create_dir_all(kept.parent().expect("a file has a folder"))?;
            web::download(URL, &kept, Some(SHA), 8 << 20, stop, |_, _| {}).map_err(|e| fail("O PresentMon não foi baixado:", "PresentMon was not downloaded:").with(e))?;
        }
        let t = Self { dir: private_dir()? };
        std::fs::copy(&kept, t.exe())?;
        if web::sha256_file(&t.exe())? != SHA {
            return Err(fail("O PresentMon não confere com a versão esperada.", "PresentMon does not match the expected version."));
        }
        Ok(t)
    }
    fn exe(&self) -> PathBuf {
        self.dir.join("PresentMon.exe")
    }
    fn start(&self, pid: u32, e: &Arc<Engine>) -> Res<Capture> {
        let mut child = proc::hidden(self.exe()).args(args(pid)).args(if has_gpu() { &[][..] } else { &["--no_track_display", "--no_track_gpu", "--no_track_input"] }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|x| fail("O PresentMon não abriu:", "PresentMon did not open:").with(x))?;
        let group = proc::Group::new(&child);
        let (out, err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
        let alive = Arc::new(AtomicBool::new(true));
        let (e, on) = (e.clone(), alive.clone());
        std::thread::spawn(move || {
            let mut csv = Csv::default();
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let Some(f) = csv.line(&l).filter(|f| f.pid == pid) else { continue };
                if !on.load(Relaxed) {
                    return;
                }
                let mut s = e.get();
                s.window.push(&f);
                s.session.push(&f);
            }
            // it ends by itself when the game closes; a message then is only worth showing when nothing was measured
            let last = BufReader::new(err).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).last();
            let mut s = e.get();
            if on.swap(false, Relaxed) && s.session.frames == 0 {
                s.error = last.map(|l| fail("O PresentMon parou:", "PresentMon stopped:").with(l));
            }
        });
        Ok(Capture { child, _group: group, exe: self.exe(), alive })
    }
}
impl Drop for Tool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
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
/// `%SystemRoot%\Temp\DarkHubOvl_<random>`: system and administrators only, nothing inherited, never one that existed.
fn private_dir() -> Res<PathBuf> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::{Authorization::*, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;
    use windows::core::{HSTRING, w};
    let dir = std::env::var_os("SystemRoot").map_or(r"C:\Windows".into(), PathBuf::from).join("Temp").join(layout::new_id("DarkHubOvl_"));
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"), SDDL_REVISION_1, &mut sd, None).map_err(|e| std::io::Error::other(e.to_string()))?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let r = CreateDirectoryW(&HSTRING::from(dir.as_path()), Some(&sa));
        LocalFree(Some(HLOCAL(sd.0)));
        r.map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    Ok(dir)
}
struct Capture {
    child: Child,
    _group: Option<proc::Group>,
    exe: PathBuf,
    alive: Arc<AtomicBool>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.alive.store(false, Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Windows' trace outlives a killed PresentMon: it has to be ended by name
        let mut c = proc::hidden(&self.exe);
        c.args(["--terminate_existing_session", "--session_name", TRACE]);
        let _ = proc::output(c, Duration::from_secs(10));
    }
}

// -------------------------------------------------------------------- engine
#[derive(Clone)]
pub struct Last {
    pub name: String,
    pub session: Session,
}
#[derive(Default)]
pub struct State {
    pub config: Config,
    /// Language of the names drawn in the overlay.
    pub t: Option<Arc<I18n>>,
    pub target: Option<(u32, String)>,
    /// The target was seen covering a monitor: leaving it for a moment does not end its session.
    target_full: bool,
    /// Measure only this process instead of the one in front.
    pub fixed: Option<(u32, String)>,
    pub error: Option<Fail>,
    pub capturing: bool,
    pub last: Option<Last>,
    pub now: Arc<Now>,
    pub on: Option<Monitor>,
    window: Window,
    session: Session,
    energy: Energy,
    history: [Vec<f32>; 5],
}
#[derive(Default)]
pub struct Engine {
    state: Mutex<State>,
    pub open: Arc<AtomicBool>,
    stop: AtomicBool,
    worker: Mutex<Option<JoinHandle<()>>>,
}
/// The last sensor sample, and (time, GPU + CPU watts) of the last seconds for the calibration.
type Seen = (Option<Arc<Snapshot>>, Vec<(f64, f64)>);
static SEEN: Mutex<Seen> = Mutex::new((None, vec![]));
fn seen() -> MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}
/// Follows the sensors whatever page is open.
pub fn follow() {
    let start = Instant::now();
    dh_core::sensors::observe(move |s| {
        let mut l = seen();
        let w = s.main_gpu().and_then(|g| g.power).zip(s.cpu_power).filter(|(g, c)| *g > 0.0 && *c > 0.0);
        match w {
            Some((g, c)) => l.1.push((start.elapsed().as_secs_f64(), f64::from(g + c))),
            None => l.1.clear(), // a missing reading would end up in the result as hidden load
        }
        if l.1.len() > 30 {
            l.1.remove(0);
        }
        l.0 = Some(Arc::new(s.clone()));
    });
}
pub fn watts() -> Vec<(f64, f64)> {
    seen().1.clone()
}

impl Engine {
    pub fn get(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn toggle(self: &Arc<Self>, ctx: &egui::Context) {
        if self.open.load(Relaxed) { self.hide(ctx) } else { self.show(ctx) }
    }
    pub fn hide(&self, ctx: &egui::Context) {
        self.end();
        float::wake(ctx, NAME);
    }
    fn end(&self) {
        self.open.store(false, Relaxed);
        self.stop.store(true, Relaxed);
        if let Some(w) = &*self.worker() {
            w.thread().unpark();
        }
    }
    /// The app is closing: Windows would keep the trace if nobody ended it.
    pub fn finish(&self) {
        self.end();
        let w = self.worker().take();
        if let Some(w) = w {
            let _ = w.join();
        }
    }
    fn worker(&self) -> MutexGuard<'_, Option<JoinHandle<()>>> {
        self.worker.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn show(self: &Arc<Self>, ctx: &egui::Context) {
        {
            let mut s = self.get();
            s.error = None;
            s.on = None;
        }
        self.open.store(true, Relaxed);
        float::wake(ctx, NAME);
        let (me, ctx) = (self.clone(), ctx.clone());
        let mut worker = self.worker();
        let last = worker.take();
        *worker = Some(std::thread::spawn(move || {
            // the one before ends its trace first: both use the same name
            if let Some(l) = last {
                let _ = l.join();
            }
            // hidden again meanwhile: nothing to do
            me.stop.store(!me.open.load(Relaxed), Relaxed);
            me.run(&ctx);
            me.get().capturing = false;
            ctx.request_repaint();
        }));
    }
    fn run(self: &Arc<Self>, ctx: &egui::Context) {
        // without administrator Windows does not hand over frame events; the sensors still work
        let tool = if sys::elevated() { Tool::new(&self.stop) } else { Err(fail("O PresentMon precisa que o DarkHub rode como administrador para medir o FPS. Os sensores continuam aparecendo.", "PresentMon needs DarkHub running as administrator to measure FPS. The sensors still show.")) };
        let tool = match tool {
            Ok(t) => Some(t),
            Err(e) => {
                self.get().error = Some(e);
                None
            }
        };
        let nvml = nvml_wrapper::Nvml::init().ok();
        let ram_rate = ram_rate();
        let start = Instant::now();
        let (mut look, mut second) = (Instant::now(), Instant::now());
        let mut capture: Option<Capture> = None;
        let mut log = Log::default();
        let mut nv = Nv::default();
        while !self.stop.load(Relaxed) {
            if Instant::now() >= look {
                look = Instant::now() + Duration::from_secs(2);
                self.look(&tool, &mut capture);
            }
            let snap = seen().0.clone().unwrap_or_default();
            let each = Instant::now() >= second;
            if each {
                second = Instant::now() + Duration::from_secs(1);
                nv = nvml.as_ref().zip(snap.main_gpu()).map(|(n, g)| nvidia(n, &g.name)).unwrap_or_default();
            }
            let now = {
                let mut s = self.get();
                s.capturing = capture.as_ref().is_some_and(|c| c.alive.load(Relaxed));
                let g = snap.main_gpu();
                let (gw, cw) = (g.and_then(|g| g.power).map(f64::from), snap.cpu_power.map(f64::from));
                if each {
                    s.energy.push(start.elapsed().as_secs_f64(), gw, cw, nv.joules);
                }
                let frames = s.window.stats();
                for (h, v) in s.history.iter_mut().zip([frames.as_ref().map(|f| f.fps as f32), g.and_then(|g| g.load), snap.cpu_load, g.and_then(|g| g.temp), snap.cpu_temp]) {
                    h.extend(v);
                    if h.len() > 120 {
                        h.remove(0);
                    }
                }
                let power = power::power(&s.config.power, (g.map_or("", |g| &g.name), &snap.cpu_name), gw, cw, frames.as_ref().map(|f| f.fps), s.session.frames, &s.energy);
                s.now = Arc::new(Now { frames, graph: s.window.graph(), session: s.session.clone(), snap: (*snap).clone(), nv: nv.clone(), ram_rate, power, history: s.history.clone(), clock: chrono::Local::now().format("%H:%M").to_string() });
                s.now.clone()
            };
            if each {
                let (dir, name) = {
                    let s = self.get();
                    (s.config.settings.log_folder.clone(), s.target.as_ref().map(|t| t.1.clone()))
                };
                if let (false, Some(name), Some(_)) = (dir.is_empty(), name, &now.frames) {
                    if let Err(e) = log.write(Path::new(&dir), &name, &now) {
                        self.get().error = Some(fail("O arquivo da sessão não foi gravado:", "The session file was not written:").with(e));
                    }
                }
            }
            ctx.request_repaint();
            ctx.request_repaint_of(float::id(NAME));
            std::thread::park_timeout(Duration::from_millis(self.get().config.settings.interval_ms));
        }
        drop(capture);
        self.close();
    }
    /// Which monitor, and which game: a new one starts a new session.
    fn look(self: &Arc<Self>, tool: &Option<Tool>, capture: &mut Option<Capture>) {
        let f = front();
        let all = monitors();
        let running = fsx::processes();
        let alive = |t: &(u32, String)| running.iter().any(|p| p.0 == t.0 && p.2.eq_ignore_ascii_case(&t.1));
        let gone = self.get().target.as_ref().is_some_and(|t| !alive(t));
        if gone {
            *capture = None;
            self.close();
        }
        let (want, was) = {
            let mut s = self.get();
            // the cursor's monitor only counts when the overlay opens
            let at = if s.config.settings.monitor == "cursor" && s.on.is_some() { s.on.as_ref().map(|m| m.id.clone()) } else { cursor() };
            let game = f.as_ref().and_then(|f| f.monitor.clone()).or(s.on.as_ref().map(|m| m.id.clone()));
            s.on = pick(&s.config.settings.monitor, &all, game.as_deref(), at.as_deref());
            // the chosen game was opened again: same name, another process
            if let Some(n) = s.fixed.as_ref().filter(|f| !alive(f)).and_then(|f| running.iter().find(|p| p.2.eq_ignore_ascii_case(&f.1))) {
                s.fixed = Some((n.0, n.2.clone()));
            }
            let want = match &s.fixed {
                Some(x) => Some(x.clone()).filter(|x| alive(x)),
                None => {
                    let same = f.as_ref().zip(s.target.as_ref()).is_some_and(|(f, t)| f.pid == t.0);
                    let full = f.as_ref().is_some_and(|f| f.full);
                    s.target_full = if same { s.target_full || full } else { s.target_full };
                    if s.target.is_some() && s.target_full && !full { s.target.clone() } else { f.as_ref().map(|f| (f.pid, f.name.clone())) }
                }
            };
            (want, s.target.clone())
        };
        let Some(want) = want.filter(|w| Some(w) != was.as_ref()) else { return };
        *capture = None;
        self.close();
        {
            let mut s = self.get();
            s.target_full = f.is_some_and(|f| f.pid == want.0 && f.full);
            s.target = Some(want.clone());
        }
        if let Some(t) = tool {
            match t.start(want.0, self) {
                Ok(c) => {
                    self.get().error = None;
                    *capture = Some(c);
                }
                Err(e) => self.get().error = Some(e),
            }
        }
    }
    /// Ends the session of the current game, keeping its summary.
    fn close(&self) {
        let mut s = self.get();
        let session = std::mem::take(&mut s.session);
        if let Some((_, name)) = s.target.take().filter(|_| session.frames >= 30) {
            s.last = Some(Last { name, session });
        }
        s.window = Window::default();
        s.energy = Energy::default();
        s.history = Default::default();
    }
}
pub fn attach(ctx: &egui::Context, e: &Arc<Engine>) {
    let me = e.clone();
    float::window(ctx, NAME, e.open.clone(), Arc::new(AtomicBool::new(true)), move |ui| me.paint(ui));
}
impl Engine {
    fn paint(&self, ui: &mut Ui) {
        let (l, scale, opacity, now, on, t) = {
            let s = self.get();
            let (l, k, o) = s.config.current();
            let mut n = (*s.now).clone();
            n.graph = s.window.graph(); // moves between two samples of the sensors
            (l, k, o, n, s.on.clone(), s.t.clone())
        };
        let Some(t) = t else { return };
        let moving = now.frames.is_some() && l.widgets.iter().any(|w| w.kind == "graph" && !w.hidden);
        let r = layout::draw(ui, &l, &t, &now, scale, opacity);
        let size = r.max.to_vec2().ceil();
        if let Some(m) = on {
            let k = ui.ctx().pixels_per_point();
            let a = m.area.map(|v| v as f32 / k);
            let at = float::place(Rect::from_min_max(pos2(a[0], a[1]), pos2(a[2], a[3])), size, &l.anchor, vec2(l.offset_x, l.offset_y));
            float::settle(ui, at, size);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(if moving { 33 } else { 500 }));
    }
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
mod tests {
    use super::*;
    use crate::fsx::temp;
    #[test]
    fn settings_come_from_electron_and_are_checked() {
        let d = temp("overlay");
        std::fs::write(d.join("overlay.json"), r#"{"layout":"oc","position":"br","monitor":"2528732444","scale":9,"metrics":["fps","nope"],"psuWatts":850,"tariff":1.1,"labels":{},"powerCal":null}"#).unwrap();
        std::fs::write(d.join("overlay-layouts.json"), format!(r#"{{"active":"b","layouts":[{{"id":"a","widgets":[]}},{},{{"id":3}}]}}"#, r#"{"id":"b","name":"B","widgets":[{"type":"text","text":"x"}]}"#)).unwrap();
        let c = Config::from_electron(&d);
        assert_eq!((c.settings.layout.as_str(), c.settings.monitor.as_str(), c.settings.scale, c.settings.metrics.len()), ("oc", "game", 2.5, 1));
        assert_eq!((c.power.psu_watts, c.power.tariff, c.active.as_str(), c.layouts.len()), (850.0, 1.1, "b", 2));
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.checked(), c);
        std::fs::remove_dir_all(&d).unwrap();
        let none = Config::from_electron(&d);
        assert_eq!((none.settings.clone(), none.layouts.len()), (Settings::default(), 1));
        let (l, ..) = none.current();
        assert_eq!(l.widgets.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>(), ["value", "stats", "graph"]);
        assert_eq!(none.current().0, l); // the same blocks in every frame
    }
    #[test]
    fn monitor_choice() {
        let m = |id: &str, primary| Monitor { id: id.into(), primary, area: [0; 4] };
        let all = [m("a", false), m("b", true)];
        let p = |w, g, c| pick(w, &all, g, c).unwrap().id;
        assert_eq!([p("primary", Some("a"), None), p("game", Some("a"), None), p("game", None, Some("a")), p("cursor", None, Some("a")), p("gone", Some("a"), None), p("a", Some("b"), None)], ["b", "a", "b", "a", "a", "a"]);
        assert!(pick("game", &[], None, None).is_none());
        assert!(shell("Explorer.EXE") && !shell("game.exe"));
    }
    #[test]
    fn this_pc_can_be_read() {
        let m = monitors();
        assert!(m.iter().filter(|m| m.primary).count() == 1 && m.iter().all(|m| m.area[2] > m.area[0]));
        println!("{m:?} ram {:?}", ram_rate());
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
    fn a_session_is_kept_when_it_measured_something() {
        let e = Engine::default();
        for n in [10, 40] {
            let mut s = e.get();
            s.target = Some((1, format!("g{n}")));
            for _ in 0..n {
                s.session.push(&crate::frames::Frame { ms: 10.0, ..Default::default() });
            }
            drop(s);
            e.close();
        }
        assert_eq!(e.get().last.as_ref().map(|l| (l.name.clone(), l.session.frames)), Some(("g40".into(), 40)));
        assert!(e.get().target.is_none());
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_measures_a_real_window() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("dhover");
        let e = Arc::new(Engine::default());
        e.get().config = Config::default().checked();
        e.get().config.settings.log_folder = r"C:\dh\ovl-log".into();
        println!("graphics card: {}", has_gpu());
        let mut c = std::process::Command::new(&exe).arg("16").spawn().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        e.show(&egui::Context::default());
        for _ in 0..5 {
            std::thread::sleep(Duration::from_secs(3));
            let s = e.get();
            println!("target={:?} capturing={} error={:?} on={:?} frames={} {:?}", s.target, s.capturing, s.error, s.on.as_ref().map(|m| &m.id), s.session.frames, s.now.frames);
        }
        let _ = c.wait();
        std::thread::sleep(Duration::from_secs(1));
        println!("game itself:\n{}", std::fs::read_to_string(r"C:\dh\game.txt").unwrap());
        e.finish();
        let last = e.get().last.clone().expect("the session is kept");
        println!("{} fps={:?} low1={:?} s={:.1}", last.name, last.session.fps(), last.session.low(1.0), last.session.seconds());
        let q = dh_core::proc::ps("logman query -ets", Duration::from_secs(20)).unwrap();
        assert!(!q.contains(TRACE), "{q}");
        for f in std::fs::read_dir(r"C:\dh\ovl-log").unwrap().flatten() {
            println!("{:?}\n{}", f.file_name(), std::fs::read_to_string(f.path()).unwrap().lines().take(4).collect::<Vec<_>>().join("\n"));
        }
    }
}
