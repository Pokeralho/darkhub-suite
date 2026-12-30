//! The wallpaper that moves: one window for each monitor, behind the icons. While a game is open it sleeps with its last picture
//! on the screen: nothing is drawn, heard or kept that can be made again, and it is there at once when the person comes back.
use crate::draw::{Gpu, Program};
use crate::video::Video;
use crate::win::{self, Monitor};
use crate::{Home, R, ear};
use desk_model::files::Pace;
use desk_model::rules::{self, BANDS, Cover, Moment, Rect};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HWND, RECT, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT};
use windows::core::*;

/// Ended because the desktop is not the one it started on: nothing is wrong, it only starts again.
pub const DESK_GONE: i32 = 3;

pub struct Pane {
    pub window: HWND,
    pub at: Monitor,
    chain: IDXGISwapChain1,
    pub back: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    /// How many of its two pictures still have to be drawn whole.
    whole: Cell<u8>,
}
impl Pane {
    pub fn new(g: &Gpu, p: &win::Place, at: Monitor) -> R<Self> {
        let window = p.put(&at)?;
        let [w, h] = at.size();
        let desc = DXGI_SWAP_CHAIN_DESC1 { Width: w, Height: h, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..Default::default() };
        unsafe {
            let f: IDXGIFactory2 = g.d.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let chain = f.CreateSwapChainForHwnd(&g.d, window, &desc, None, None)?;
            let _ = f.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
            let back: ID3D11Texture2D = chain.GetBuffer(0)?;
            Ok(Self { view: g.view(&back)?, window, at, chain, back, whole: Cell::new(2) })
        }
    }
    /// What has to be drawn of a picture of which only `moves` changes.
    fn part(&self, moves: Option<Rect>) -> Option<Rect> {
        moves.filter(|_| self.whole.get() == 0)
    }
    /// `part`: the rest is as it was, and the desktop does not put it together again.
    pub fn show(&self, part: Option<Rect>) -> R<()> {
        self.whole.set(self.whole.get().saturating_sub(1));
        let mut dirty = part.map(|[left, top, right, bottom]| RECT { left, top, right, bottom });
        let p = DXGI_PRESENT_PARAMETERS { DirtyRectsCount: u32::from(dirty.is_some()), pDirtyRects: dirty.as_mut().map_or(std::ptr::null_mut(), |r| r), ..Default::default() };
        // 0: the desktop takes the last one at its own pace, and two monitors do not wait for each other
        Ok(unsafe { self.chain.Present1(0, DXGI_PRESENT(0), &p) }.ok()?)
    }
}
impl Drop for Pane {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

/// What is drawn in all the panes.
pub enum What {
    Shader(Program, Box<desk_model::theme::Theme>),
    /// One for each file: two monitors of the same size share it.
    Videos(Vec<(PathBuf, Video)>),
}
impl What {
    pub fn show(&mut self, g: &Gpu, p: &Pane, file: usize, m: Moment) -> R<()> {
        let part = if let Self::Shader(_, t) = self { p.part(rules::moving(t, p.at.size())) } else { None };
        self.draw_to(g, &p.view, p.at.size(), file, m, part);
        p.show(part)
    }
    pub fn draw_to(&mut self, g: &Gpu, to: &ID3D11RenderTargetView, size: [u32; 2], file: usize, m: Moment, part: Option<Rect>) {
        match self {
            Self::Shader(p, t) => p.draw_part(g, to, size, &rules::uniform(t, size, m), part),
            Self::Videos(v) => v[file].1.draw(g, to, size),
        }
    }
}

/// The guard closes it when nobody sees the desktop or a game is open.
pub const AWAKE: PCWSTR = w!("Local\\DarkHubDeskAwake");
pub fn awake() -> R<HANDLE> {
    Ok(unsafe { CreateEventW(None, true, true, AWAKE) }?)
}
/// Nobody touches the PC for this long: in silence, almost nothing moves.
const IDLE: Duration = Duration::from_secs(300);
/// A window on a monitor, and which of the files is on it.
struct Slot {
    pane: Pane,
    file: usize,
    first: bool,
}
/// Each window on a monitor again. A game changes the size of the screen and gives it back: the picture of a screen that nobody
/// sees (`later`) waits for that. False: this needs another start.
fn settle(g: &Gpu, place: &win::Place, all: &mut Vec<Slot>, now: &[Monitor], later: impl Fn(usize) -> bool, video: bool) -> R<bool> {
    let fit = rules::fit(&all.iter().map(|s| s.pane.at.at).collect::<Vec<_>>(), &now.iter().map(|m| m.at).collect::<Vec<_>>());
    let mut old: Vec<Option<Slot>> = std::mem::take(all).into_iter().map(Some).collect();
    let mut new: Vec<Option<Slot>> = fit.iter().map(|f| f.and_then(|n| old[n].take())).collect();
    for (n, (s, m)) in new.iter_mut().zip(now).enumerate() {
        match s {
            Some(s) if s.pane.at.at != m.at => {
                place.carry(s.pane.window, m);
                s.pane.at = *m;
            }
            Some(_) => {}
            None if later(n) && let Some(o) = old.iter_mut().find_map(Option::take) => *s = Some(o),
            None if video => return Ok(false),
            None => *s = Some(Slot { pane: Pane::new(g, place, *m)?, file: 0, first: true }),
        }
    }
    *all = new.into_iter().flatten().collect();
    Ok(true)
}

/// The theme drawn live, so many pictures a second with sound and in silence (0: as the theme says), or a file with one video for
/// each monitor, a line each.
pub fn run(home: &Home, of: std::result::Result<(u32, u32), &Path>) -> R<()> {
    let list = of.err();
    let config = home.config();
    let g = Gpu::new(list.is_some())?;
    let place = win::place().unwrap_or_else(|_| std::process::exit(DESK_GONE));
    let mut monitors = win::monitors();
    let theme = home.themed(&config)?;
    let live = theme.t.wallpaper.live.clone();
    // in silence what moves is slow, and fewer pictures look the same
    let (mut fps, mut rest) = of.ok().filter(|p| p.1 > 0).unwrap_or_else(|| config.pace.of(live.fps, if live.rest > 0 { live.rest } else { live.fps }));
    let music = config.music && list.is_none() && theme.t.wallpaper.wake.iter().any(|w| w == "media.playing");
    let mut files = vec![0; monitors.len()];
    let mut what = match list {
        None => What::Shader(Program::kept(&g, &theme.shader, &home.dir().join(format!("cache/shader-{}.bin", theme.key)))?, Box::new(theme.t)),
        Some(list) => {
            let mut all: Vec<(PathBuf, Video)> = vec![];
            for (n, line) in std::fs::read_to_string(list)?.lines().take(monitors.len()).enumerate() {
                files[n] = match all.iter().position(|v| v.0 == Path::new(line)) {
                    Some(n) => n,
                    None => {
                        // only what was made here from a drawing needs the steps smoothed
                        all.push((line.into(), Video::open(&g, line.as_ref(), config.video.is_none())?));
                        all.len() - 1
                    }
                };
            }
            fps = if config.video.is_some() { 60 } else { theme.t.wallpaper.baked.fps };
            rest = fps;
            What::Videos(all)
        }
    };
    let mut slots = monitors.iter().zip(&files).map(|(m, f)| Ok(Slot { pane: Pane::new(&g, &place, *m)?, file: *f, first: true })).collect::<R<Vec<_>>>()?;
    let bell = awake()?;
    let (seen, sound) = (Arc::new(AtomicBool::new(true)), Arc::new(Mutex::new([0.0; BANDS])));
    if music {
        let (seen, sound) = (seen.clone(), sound.clone());
        std::thread::spawn(move || {
            ear::listen(BANDS, || seen.load(Relaxed), |b| {
                if let Ok(mut s) = sound.lock() {
                    s.copy_from_slice(b);
                }
            });
        });
    }
    let from = Instant::now();
    let (mut woke, mut step) = (0.0f32, Duration::from_secs(1) / rest);
    let (mut covers, mut looked, mut placed) = (vec![Cover::Open; slots.len()], None::<Instant>, Instant::now());
    // since when a window is not of the size of its monitor
    let mut wrong = None::<Instant>;
    let (mut next, mut asleep, mut still, mut trimmed) = (Instant::now(), false, false, false);
    while win::pump() {
        let sleeps = unsafe { WaitForSingleObject(bell, 0) } == WAIT_TIMEOUT;
        if sleeps != asleep {
            asleep = sleeps;
            win::light(asleep);
            seen.store(!asleep, Relaxed);
            if asleep {
                if let Ok(d) = g.d.cast::<IDXGIDevice3>() {
                    unsafe {
                        g.c.ClearState();
                        g.c.Flush();
                        d.Trim();
                    }
                }
                win::trim();
            } else {
                (looked, next) = (None, Instant::now());
            }
        }
        if looked.is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
            covers = win::covers(&monitors);
            still = win::idle() > IDLE;
            looked = Some(Instant::now());
        }
        if placed.elapsed() > Duration::from_millis(if wrong.is_some() { 300 } else { 1000 }) {
            placed = Instant::now();
            // the place that the bars take may change, and a game changes the screen itself; none at all is only a moment
            let now = win::monitors();
            if !now.is_empty() {
                monitors = now;
                if slots.iter().any(|s| !place.holds(s.pane.window)) {
                    drop(slots);
                    place.left();
                    std::process::exit(DESK_GONE);
                }
                if slots.iter().map(|s| s.pane.at.at).ne(monitors.iter().map(|m| m.at)) {
                    covers = win::covers(&monitors);
                    let since = *wrong.get_or_insert_with(Instant::now);
                    let later = |n: usize| asleep || covers[n] == Cover::Full || since.elapsed() < Duration::from_secs(1);
                    if !settle(&g, &place, &mut slots, &monitors, later, list.is_some())? {
                        place.left();
                        std::process::exit(DESK_GONE);
                    }
                    if slots.iter().map(|s| s.pane.at.at).eq(monitors.iter().map(|m| m.at)) {
                        wrong = None;
                    }
                    looked = None;
                } else {
                    wrong = None;
                }
            }
        }
        if asleep {
            unsafe { MsgWaitForMultipleObjectsEx(Some(&[bell]), 1000, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            continue;
        }
        let open: Vec<usize> = (0..slots.len()).filter(|n| slots[*n].first || covers.get(*n) == Some(&Cover::Open)).collect();
        seen.store(!open.is_empty(), Relaxed);
        if open.is_empty() {
            unsafe { MsgWaitForMultipleObjectsEx(None, 300, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            next = Instant::now();
            continue;
        }
        let t = from.elapsed();
        let mut m = Moment { time: t.as_secs_f64().rem_euclid(3600.0 * 24.0) as f32, hour: win::hour(), ..rules::MARK };
        if let What::Shader(_, theme) = &what {
            m.time = (t.as_secs_f64() % f64::from(theme.wallpaper.live.period)) as f32;
            let bands = sound.lock().map_or([0.0; BANDS], |s| *s);
            m.heard(&bands);
            let loud = bands.iter().any(|b| *b > 0.0);
            woke = (woke + if loud { step.as_secs_f32() / 0.4 } else { -step.as_secs_f32() / 1.5 }).clamp(0.0, 1.0);
            m.woke = rules::REST + (1.0 - rules::REST) * woke * woke * (3.0 - 2.0 * woke);
            step = Duration::from_secs(1) / if loud || woke > 0.0 { fps } else if still && config.pace != Pace::Smooth { rest.min(5) } else { rest };
        }
        let mut fresh = vec![true];
        if let What::Videos(v) = &mut what {
            fresh = v.iter_mut().enumerate().map(|(k, v)| if open.iter().any(|n| slots[*n].file == k) { v.1.show(&g, t.as_secs_f64()) } else { Ok(false) }).collect::<R<_>>()?;
        }
        for n in open {
            let s = &mut slots[n];
            if std::mem::take(&mut s.first) | fresh[s.file] {
                what.show(&g, &s.pane, s.file, m)?;
            }
        }
        // what was only needed to begin
        if !trimmed && from.elapsed() > Duration::from_secs(10) {
            trimmed = true;
            win::trim();
        }
        next += step;
        match next.checked_duration_since(Instant::now()) {
            Some(d) => std::thread::sleep(d),
            None => next = Instant::now(), // late: go on from here, without running after what was lost
        }
    }
    drop(slots);
    place.left();
    Ok(())
}
