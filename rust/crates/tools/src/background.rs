//! Clicks sent to one window, also behind the others, without the mouse and without taking the focus. Each step says where:
//! a position, a piece of the window to look for, or a text that the recognizers of the OCR page read.
use crate::clicker::{Act, Button, Io, wait};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dh_core::i18n::{I18n, Lang};
use image::{RgbImage, imageops};
use serde::{Deserialize, Serialize};
use sha1::Digest;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LPARAM, LocalFree, POINT, RECT, WPARAM};
use windows::Win32::Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

// ---- what is kept ----

/// Where a step clicks.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Seek {
    #[default]
    Spot,
    /// A PNG in base64, and the click goes to its middle.
    Picture(String),
    Text(String),
}

/// What a window is known by when the program opens again. `exe` has no path: it may be another version in another folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Target {
    pub exe: String,
    pub class: String,
    pub title: String,
}

pub const MAX_STEPS: usize = 500;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Step {
    pub label: String,
    pub enabled: bool,
    pub seek: Seek,
    pub button: Button,
    /// Inside the window. For a picture or a text, where it was: of several equal texts, the nearest one counts.
    pub x: i32,
    pub y: i32,
    /// The inside of the window when this was made. In another size the position goes along in proportion.
    pub size: [i32; 2],
    pub wait_ms: u32,
    /// How long it may take to appear.
    pub limit_ms: u32,
    /// Did not appear: go on with the next one instead of stopping.
    pub skip: bool,
    /// A dialog of the same program: class and title. None: the chosen window.
    pub dialog: Option<(String, String)>,
}
impl Default for Step {
    fn default() -> Self {
        Self { label: String::new(), enabled: true, seek: Seek::Spot, button: Button::Left, x: 0, y: 0, size: [0; 2], wait_ms: 1000, limit_ms: 15_000, skip: false, dialog: None }
    }
}
impl Step {
    fn fix(&mut self) {
        self.label = self.label.chars().take(48).collect();
        self.wait_ms = self.wait_ms.clamp(10, 86_400_000);
        self.limit_ms = self.limit_ms.min(3_600_000);
    }
    /// The position in a window of this size.
    pub fn at(&self, now: [i32; 2]) -> (i32, i32) {
        let k = |v: i32, now: i32, then: i32| if then > 0 { (f64::from(v) * f64::from(now) / f64::from(then)).round() as i32 } else { v };
        (k(self.x, now[0], self.size[0]), k(self.y, now[1], self.size[1]))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Script {
    pub name: String,
    pub target: Target,
    pub steps: Vec<Step>,
    pub loops: u32,
    pub continuous: bool,
    /// The real mouse for an instant, for programs that ignore what is sent to them.
    pub flash: bool,
}
impl Default for Script {
    fn default() -> Self {
        Self { name: String::new(), target: Target::default(), steps: vec![], loops: 1, continuous: false, flash: false }
    }
}
impl Script {
    pub fn fix(&mut self) {
        self.name = self.name.chars().take(48).collect();
        self.loops = self.loops.clamp(1, 99_999);
        self.steps.truncate(MAX_STEPS);
        self.steps.iter_mut().for_each(Step::fix);
    }
    /// To give to somebody else. The title of the window stays out: it may have the name of a file or of a person.
    pub fn export(&self) -> Vec<u8> {
        let mut s = self.clone();
        s.target.title.clear();
        serde_json::to_vec_pretty(&File { darkhub_macro: 1, script: s }).expect("only texts and numbers")
    }
    /// Only what `export` made, with everything in its limits.
    pub fn import(b: &[u8]) -> Option<Self> {
        let mut s = serde_json::from_slice::<File>(dh_core::settings::no_bom(b)).ok().filter(|f| f.darkhub_macro == 1)?.script;
        s.fix();
        // a picture that does not open would only fail in the middle of the run
        (!s.steps.is_empty() && s.steps.iter().all(|s| !matches!(&s.seek, Seek::Picture(p) if unpack(p).is_none()))).then_some(s)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    darkhub_macro: u32,
    script: Script,
}
/// Games ask Windows where the pointer is and do not read the place that comes in the click. Proven in Unity (Duel Links, behind the
/// other windows); the other engines read the pointer too, and for them it changes nothing where it was not needed.
fn asks_the_pointer(class: &str) -> bool {
    ["UnityWndClass", "UnrealWindow", "GLFW30", "SDL_app", "YYGameMakerYY", "Engine"].contains(&class)
}

// ---- why not ----

#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    Closed,
    /// The dialog, by its title.
    NoDialog(String),
    Locked,
    Hung,
    NoArea,
    NoPicture,
    NoText(String),
    Outside(i32, i32),
    Covered,
    Denied,
    Windows(String),
    Ocr(String),
}
impl Why {
    pub fn text(&self, t: &I18n) -> String {
        match self {
            Self::Closed => t.tx("A janela do programa foi fechada.", "The window of the program was closed.").into(),
            Self::NoDialog(n) => t.tx("A janela \"{n}\" não apareceu.", "The window \"{n}\" did not appear.").replace("{n}", n),
            Self::Locked => t.tx("O programa tem um aviso aberto que não deixa clicar nesta janela.", "The program has a message open that keeps this window from being clicked.").into(),
            Self::Hung => t.tx("O programa não está respondendo.", "The program is not responding.").into(),
            Self::NoArea => t.tx("A janela está sem área visível.", "The window has no visible area.").into(),
            Self::NoPicture => t.tx("A imagem não foi encontrada na janela.", "The picture was not found in the window.").into(),
            Self::NoText(s) => t.tx("O texto \"{s}\" não foi encontrado na janela.", "The text \"{s}\" was not found in the window.").replace("{s}", s),
            Self::Outside(x, y) => format!("{} ({x}, {y})", t.tx("O ponto fica fora da janela.", "The point is outside the window.")),
            Self::Covered => t.tx("O ponto está fora da tela ou coberto por uma janela que fica sempre na frente.", "The point is off the screen, or covered by a window that always stays in front.").into(),
            Self::Denied => t.tx("O Windows não deixou clicar: o programa roda como administrador e o DarkHub não.", "Windows did not allow the click: the program runs as administrator and DarkHub does not.").into(),
            Self::Windows(e) | Self::Ocr(e) => e.clone(),
        }
    }
    /// May change by itself: worth looking again until the time is over.
    fn passes(&self) -> bool {
        matches!(self, Self::NoDialog(_) | Self::Locked | Self::Hung | Self::NoArea | Self::NoPicture | Self::NoText(_))
    }
}
impl From<windows::core::Error> for Why {
    fn from(e: windows::core::Error) -> Self {
        if e.code() == ERROR_ACCESS_DENIED.to_hresult() { Self::Denied } else { Self::Windows(e.message()) }
    }
}

// ---- looking ----

fn apart(a: [u8; 3], b: [u8; 3]) -> u32 {
    (0..3).map(|i| u32::from(a[i].abs_diff(b[i]))).sum()
}
/// The mean colour, and how far the pixels are from it on average.
fn contrast(p: &[[u8; 3]]) -> ([u8; 3], f64) {
    let n = p.len().max(1) as u64;
    let mean = std::array::from_fn(|i| (p.iter().map(|c| u64::from(c[i])).sum::<u64>() / n) as u8);
    (mean, p.iter().map(|c| u64::from(apart(*c, mean))).sum::<u64>() as f64 / n as f64)
}
fn pixels(i: &RgbImage) -> Vec<[u8; 3]> {
    i.pixels().map(|p| p.0).collect()
}
/// A piece without letters or drawing would be found everywhere.
pub fn plain(i: &RgbImage) -> bool {
    contrast(&pixels(i)).1 < 6.0
}

/// Left, top, width and height of the piece in the picture.
pub type Area = [i32; 4];
fn middle(a: Area) -> (i32, i32) {
    (a[0] + a[2] / 2, a[1] + a[3] / 2)
}

/// The size it had comes first, then the scales Windows uses: the same program on a monitor with another scale.
const SCALES: [f32; 9] = [1.0, 1.25, 1.5, 0.8, 1.0 / 1.5, 1.2, 1.0 / 1.2, 2.0, 0.5];
pub fn find_picture(all: &RgbImage, piece: &RgbImage) -> Option<Area> {
    const SAMPLES: usize = 3000;
    let (big, wide, tall) = (pixels(all), all.width() as usize, all.height() as usize);
    SCALES.iter().find_map(|k| {
        let size = |v: u32| ((v as f32 * k).round() as u32).max(1);
        let (w, h) = (size(piece.width()) as usize, size(piece.height()) as usize);
        if w < 8 || h < 8 || w > wide || h > tall {
            return None;
        }
        let p = if *k == 1.0 { pixels(piece) } else { pixels(&imageops::resize(piece, w as u32, h as u32, imageops::FilterType::CatmullRom)) };
        let (mean, far) = contrast(&p);
        // what differs most from the background comes first: a wrong place is given up after a few pixels
        let mut look: Vec<(usize, [u8; 3])> = (0..p.len()).step_by(p.len() / SAMPLES + 1).map(|i| (i / w * wide + i % w, p[i])).collect();
        look.sort_by_key(|x| std::cmp::Reverse(apart(x.1, mean)));
        // in proportion to its contrast, or an empty background would pass for a button with little writing
        let mut best = ((far * 0.3).min(45.0) * look.len() as f64) as u32 + 1;
        let mut at = None;
        for o in (0..=tall - h).flat_map(|y| (0..=wide - w).map(move |x| y * wide + x)) {
            let mut sum = 0;
            if look.iter().all(|(d, c)| { sum += apart(big[o + d], *c); sum < best }) {
                (best, at) = (sum, Some(o));
            }
        }
        at.map(|o| [(o % wide) as i32, (o / wide) as i32, w as i32, h as i32])
    })
}

/// Small letters, without accents, spaces and signs.
fn bare(s: &str) -> String {
    dh_core::nav::plain(s).chars().filter(|c| c.is_alphanumeric()).collect()
}
/// How many letters are different, missing or too many.
fn mistakes(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let best = (before + usize::from(x != *y)).min(row[j] + 1).min(row[j + 1] + 1);
            before = std::mem::replace(&mut row[j + 1], best);
        }
    }
    row[b.len()]
}
/// Whole words, one after the other in a line. One letter read wrong is forgiven in a long text without numbers: "Conta 12"
/// must never become "Conta 13".
pub fn find_text(lines: &[Vec<(String, Area)>], text: &str, near: (i32, i32)) -> Option<Area> {
    let want = bare(text);
    let n = want.chars().count();
    if n == 0 {
        return None;
    }
    let forgive = usize::from(n >= 6 && !want.contains(|c: char| c.is_numeric()));
    let far = |a: Area| { let m = middle(a); i64::from(m.0 - near.0).pow(2) + i64::from(m.1 - near.1).pow(2) };
    let mut found: Vec<(usize, i64, Area)> = vec![];
    for l in lines {
        for i in (0..l.len()).filter(|i| !bare(&l[*i].0).is_empty()) {
            let (mut got, [mut x, mut y, mut r, mut b]) = (String::new(), [i32::MAX, i32::MAX, 0, 0]);
            for (s, a) in &l[i..] {
                got += &bare(s);
                if got.chars().count() > n + forgive {
                    break;
                }
                (x, y, r, b) = (x.min(a[0]), y.min(a[1]), r.max(a[0] + a[2]), b.max(a[1] + a[3]));
                let wrong = mistakes(&got, &want);
                if wrong <= forgive {
                    found.push((wrong, far([x, y, r - x, b - y]), [x, y, r - x, b - y]));
                }
            }
        }
    }
    found.into_iter().min_by_key(|f| (f.0, f.1)).map(|f| f.2)
}

pub fn pack(i: &RgbImage) -> Result<String, String> {
    let mut b = std::io::Cursor::new(vec![]);
    i.write_to(&mut b, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(B64.encode(b.into_inner()))
}
pub fn unpack(s: &str) -> Option<RgbImage> {
    image::load_from_memory(&B64.decode(s).ok()?).ok().map(|i| i.to_rgb8())
}

/// Where the step would click in this picture of the window.
pub fn look(i: &RgbImage, s: &Step, stop: &AtomicBool) -> Result<Area, Why> {
    let (x, y) = s.at([i.width() as i32, i.height() as i32]);
    match &s.seek {
        Seek::Spot => Ok([x, y, 0, 0]),
        Seek::Picture(p) => unpack(p).and_then(|p| find_picture(i, &p)).ok_or(Why::NoPicture),
        Seek::Text(want) => {
            let mut why = None;
            // Windows is quick; Tesseract is asked only when Windows cannot, or did not see it
            for tess in [false, true] {
                match dh_media::read_lines(i, tess, stop) {
                    Ok(l) => match find_text(&l, want, (x, y)) {
                        Some(a) => return Ok(a),
                        None => why = Some(Why::NoText(want.clone())),
                    },
                    Err(e) => why = Some(match why {
                        Some(Why::Ocr(first)) => Why::Ocr(format!("{first} {e}").trim().into()),
                        Some(w) => w,
                        None => Why::Ocr(e),
                    }),
                }
            }
            Err(why.unwrap_or(Why::NoText(want.clone())))
        }
    }
}

// ---- windows ----

/// HWND, which can go to another thread as a number.
pub type Win = isize;
fn hwnd(w: Win) -> HWND {
    HWND(w as *mut _)
}

/// While it lives, this thread counts pixels like the window does: one that does not know the scale of its monitor counts
/// them at 100 %, and takes the clicks in them too.
struct Scale(DPI_AWARENESS_CONTEXT);
impl Scale {
    fn of(h: HWND) -> Self {
        // SAFETY: no pointers.
        Self(unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h)) })
    }
    /// Real pixels of the desktop.
    fn real() -> Self {
        // SAFETY: no pointers.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for Scale {
    fn drop(&mut self) {
        // SAFETY: what was there before.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

fn pid(h: HWND) -> u32 {
    let mut p = 0;
    // SAFETY: writes to a local.
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}
fn title(h: HWND) -> String {
    let mut b = [0u16; 512];
    // SAFETY: a local buffer with its size.
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
/// Windows Forms ends the name with something that changes every time the program opens: "….app.0.141b42a_r6_ad1".
fn steady(class: &str) -> &str {
    class.split_once(".app.").map_or(class, |c| c.0)
}
fn class(h: HWND) -> String {
    let mut b = [0u16; 256];
    // SAFETY: a local buffer with its size.
    let n = unsafe { GetClassNameW(h, &mut b) };
    steady(&String::from_utf16_lossy(&b[..n.max(0) as usize])).into()
}
fn exe(pid: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::*;
    let mut b = [0u16; 1024];
    let mut n = b.len() as u32;
    // SAFETY: a local buffer with its size; the handle is closed here.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok { return String::new() }
    }
    String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().unwrap_or_default().into()
}
fn visible() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        // SAFETY: the list below, alive during the call.
        unsafe {
            if IsWindowVisible(h).as_bool() {
                (*(l.0 as *mut Vec<HWND>)).push(h);
            }
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    // SAFETY: the list outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut v as isize)) };
    v
}
/// Programs of the Store that sleep have a window that nobody sees.
fn cloaked(h: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut v = 0u32;
    // SAFETY: writes to a local of that size.
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut v).cast(), 4) }.is_ok() && v != 0
}

/// What can be chosen: the windows with a title, without the ones of DarkHub.
pub fn windows() -> Vec<(Win, Target)> {
    visible().into_iter().filter_map(|h| {
        // SAFETY: no pointers.
        let tool = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 != 0;
        let (p, t) = (pid(h), title(h));
        let c = class(h);
        (!tool && !t.is_empty() && p != std::process::id() && c != "Progman" && !cloaked(h)).then(|| (h.0 as Win, Target { exe: exe(p), class: c, title: t }))
    }).collect()
}
/// The window again, after the program was closed and opened. The title may have changed, the program not.
pub fn find(t: &Target) -> Option<Win> {
    let like = |x: &Target| usize::from(x.title == t.title) * 2 + usize::from(x.class == t.class);
    // the first one is the most in front
    windows().into_iter().rev().filter(|w| !t.exe.is_empty() && w.1.exe.eq_ignore_ascii_case(&t.exe) && like(&w.1) > 0).max_by_key(|w| like(&w.1)).map(|w| w.0)
}
pub fn open(w: Win) -> bool {
    // SAFETY: no pointers; a window that is gone answers no.
    unsafe { IsWindow(Some(hwnd(w))) }.as_bool()
}
/// The other windows of the same program that are open now.
pub fn dialogs(w: Win) -> Vec<(Win, (String, String))> {
    let p = pid(hwnd(w));
    visible().into_iter().filter(|h| h.0 as Win != w && pid(*h) == p && !cloaked(*h) && inside(*h) != [0, 0]).map(|h| (h.0 as Win, (class(h), title(h)))).collect()
}
fn window_of(main: Win, s: &Step) -> Result<HWND, Why> {
    if !open(main) {
        return Err(Why::Closed);
    }
    let h = match &s.dialog {
        None => hwnd(main),
        // by the whole title: a click in one that only looks like it would be worse than stopping
        Some(d) => dialogs(main).into_iter().find(|x| x.1 == *d).map(|x| hwnd(x.0)).ok_or_else(|| Why::NoDialog(d.1.clone()))?,
    };
    // what is posted would go in even with a message open over it
    // SAFETY: no pointers.
    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h) }.as_bool() { Ok(h) } else { Err(Why::Locked) }
}

/// Width and height of the inside, in the pixels of the window.
fn inside(h: HWND) -> [i32; 2] {
    let _s = Scale::of(h);
    let mut r = RECT::default();
    // SAFETY: writes to a local.
    let _ = unsafe { GetClientRect(h, &mut r) };
    [r.right, r.bottom]
}
/// A minimized window has nothing to click: it opens behind all the others, without the focus.
fn unfold(h: HWND) {
    // SAFETY: no pointers.
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

/// What is inside the window, also when others cover it.
pub fn shot(w: Win) -> Result<RgbImage, Why> {
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    let h = hwnd(w);
    if !open(w) {
        return Err(Why::Closed);
    }
    unfold(h);
    // SAFETY: no pointers.
    if unsafe { IsHungAppWindow(h) }.as_bool() {
        return Err(Why::Hung); // it would never draw itself
    }
    let [cx, cy] = inside(h);
    if cx <= 0 || cy <= 0 {
        return Err(Why::NoArea);
    }
    let _s = Scale::of(h);
    let mut out = vec![];
    // SAFETY: every object made here is given back here, and the pixels are copied before.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        ReleaseDC(None, screen);
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: cx, biHeight: -cy, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let b = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => { let _ = DeleteDC(dc); return Err(e.into()) }
        };
        let old = SelectObject(dc, b.into());
        // 1: only the inside. 2: also what the graphics card draws, which older programs may refuse. None: what Windows kept of it
        for way in [Some(3), Some(1), None] {
            let ok = way.map_or_else(
                || {
                    let from = GetDC(Some(h));
                    let ok = BitBlt(dc, 0, 0, cx, cy, Some(from), 0, 0, SRCCOPY).is_ok();
                    ReleaseDC(Some(h), from);
                    ok
                },
                |f| PrintWindow(h, dc, PRINT_WINDOW_FLAGS(f)).as_bool(),
            );
            let _ = GdiFlush();
            if ok {
                let p: Vec<[u8; 3]> = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), (cx * cy) as usize).iter().map(|p| [p[2], p[1], p[0]]).collect();
                let seen = contrast(&p).1 >= 1.0;
                if seen || out.is_empty() {
                    out = p.into_flattened();
                }
                if seen {
                    break;
                }
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(b.into());
        let _ = DeleteDC(dc);
    }
    RgbImage::from_raw(cx as u32, cy as u32, out).ok_or(Why::NoArea)
}

fn pair(x: i32, y: i32) -> LPARAM {
    LPARAM(((y << 16) | (x & 0xffff)) as isize)
}
/// What `WindowFromPoint` would say if nothing covered the window.
fn control(h: HWND, p: POINT) -> Option<HWND> {
    // SAFETY: no pointers but locals; the question gives up after half a second.
    unsafe {
        let mut c = GetWindow(h, GW_CHILD).ok();
        while let Some(k) = c {
            let mut r = RECT::default();
            let here = GetWindowRect(k, &mut r).is_ok() && (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y);
            if here && IsWindowVisible(k).as_bool() && windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(k).as_bool() && let Some(f) = control(k, p) {
                return Some(f);
            }
            c = GetWindow(k, GW_HWNDNEXT).ok();
        }
        let mut hit = 0usize;
        let told = SendMessageTimeoutW(h, WM_NCHITTEST, WPARAM(0), pair(p.x, p.y), SMTO_ABORTIFHUNG, 500, Some(&mut hit)).0 != 0;
        // the frame of a group lies over its buttons and lets the clicks through
        (!told || hit as i32 != HTTRANSPARENT).then_some(h)
    }
}

/// The messages of a click, straight to the control that is there. The window stays where it is, also behind the others.
fn post(h: HWND, button: Button, (x, y): (i32, i32)) -> Result<(), Why> {
    let [cx, cy] = inside(h);
    if !(0..cx).contains(&x) || !(0..cy).contains(&y) {
        return Err(Why::Outside(x, y));
    }
    let _s = Scale::of(h);
    let mut p = POINT { x, y };
    // SAFETY: a local.
    let _ = unsafe { ClientToScreen(h, &mut p) };
    let c = control(h, p).unwrap_or(h);
    // SAFETY: messages without pointers.
    let send = |m: u32, w: usize, l: LPARAM| unsafe { PostMessageW(Some(c), m, WPARAM(w), l) }.map_err(Why::from);
    let times = if button == Button::Double { 2 } else { 1 };
    // a button of Windows Forms asks what is under the pointer and ignores a click while it is covered; this one it takes
    if matches!(button, Button::Left | Button::Double) && class(c).to_ascii_uppercase().ends_with(".BUTTON") {
        return (0..times).try_for_each(|_| send(BM_CLICK, 0, LPARAM(0)));
    }
    let game = asks_the_pointer(&class(h)).then(|| Pointer::of(pid(h))).transpose()?;
    // a game reads the pointer once per picture: it has to know where it is before the button goes down
    let mut told = false;
    if let Some(g) = &game {
        g.at(p);
        // Unity shows the touch but runs no button unless it takes itself for the window in use; the window stays where it is
        // SAFETY: no pointers.
        told = unsafe { GetForegroundWindow() != h && PostMessageW(Some(h), WM_ACTIVATE, WPARAM(1), LPARAM(0)).is_ok() };
    }
    // SAFETY: a local.
    let _ = unsafe { ScreenToClient(c, &mut p) };
    let at = pair(p.x, p.y);
    let (down, up, twice, held) = match button {
        Button::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, WM_RBUTTONDBLCLK, 2),
        Button::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MBUTTONDBLCLK, 0x10),
        Button::Left | Button::Double => (WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, 1),
    };
    let mut screen = p;
    // SAFETY: a local.
    let _ = unsafe { ClientToScreen(c, &mut screen) };
    let pause = |ms| {
        if let Some(g) = &game {
            g.at(screen);
        }
        std::thread::sleep(Duration::from_millis(ms));
    };
    send(WM_MOUSEMOVE, 0, at)?;
    if game.is_some() {
        // until the game takes itself for the window in use, also one that draws only a few pictures a second
        pause(250);
    }
    for n in 0..times {
        // Windows makes the second press a double click only for a real mouse
        send(if n == 0 { down } else { twice }, held, at)?;
        pause(if game.is_some() { 150 } else { 40 });
        send(WM_MOUSEMOVE, held, at)?;
        send(up, 0, at)?;
        if game.is_some() {
            // until the game drew again and saw the release in the same place; a double click needs its two presses close
            // shortcut: a game slower than 4 pictures a second still misses; count its readings in rust/pointer if one does
            pause(if n + 1 < times { 80 } else { 250 });
        }
    }
    if told {
        // SAFETY: no pointers.
        let front = || unsafe { GetForegroundWindow() } == h;
        let say = |v| unsafe { PostMessageW(Some(h), WM_ACTIVATE, WPARAM(v), LPARAM(0)) };
        if !front() {
            let _ = say(0);
            pause(60); // while it leaves, it is still answered
        }
        // the person may have come to the game meanwhile: "you are not in use" must not be the last thing it hears, or it
        // ignores them until they leave and come back
        if front() {
            let _ = say(1);
        }
    }
    Ok(())
}
#[path = "../../../pointer/src/shared.rs"]
mod shared;

/// A game is told where the pointer is from inside it (rust/pointer): nothing moves on the screen, nor does the person's mouse.
struct Pointer {
    map: HANDLE,
    page: MEMORY_MAPPED_VIEW_ADDRESS,
}
impl Pointer {
    fn of(pid: u32) -> Result<Self, Why> {
        let (name, size) = (shared::name(pid), size_of::<shared::Shared>());
        // DarkHub is an administrator and the game is not: without saying so, the game may not write its "ready" there
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: a text that ends in zero; the descriptor is given back below.
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)"), SDDL_REVISION_1, &mut sd, None) }?;
        let who = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        // SAFETY: a name that ends in zero and a local; the view and the handle are given back by `Drop`.
        let map = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, Some(&who), PAGE_READWRITE, 0, size as u32, PCWSTR(name.as_ptr())) };
        unsafe { LocalFree(Some(HLOCAL(sd.0))) };
        let map = map?;
        let page = unsafe { MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size) };
        let me = Self { map, page };
        if page.Value.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        if me.page().ready.load(Acquire) != 1 {
            let t = I18n::new(dh_core::settings::lang());
            let no = |e: &str| Why::Windows(format!("{} {e}", t.tx("Não deu para clicar em segundo plano neste jogo.", "Could not click in the background in this game.")));
            dh_games::load_dll(pid, &exe(pid), &component().map_err(|e| no(&e.to_string()))?).map_err(|e| no(&e[usize::from(t.lang == Lang::En)]))?;
            let end = Instant::now() + Duration::from_secs(3);
            while me.page().ready.load(Acquire) == 0 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            if me.page().ready.load(Acquire) != 1 {
                return Err(no(""));
            }
        }
        Ok(me)
    }
    fn page(&self) -> &shared::Shared {
        // SAFETY: not null (`of`), of that size, and mapped while `self` lives.
        unsafe { &*self.page.Value.cast() }
    }
    /// `p`: on the screen, as the game counts. For a second, also if nothing more is said.
    fn at(&self, p: POINT) {
        self.page().at.store(u64::from(p.x as u32) | (u64::from(p.y as u32) << 32), Release);
        // SAFETY: no arguments.
        self.page().until.store(unsafe { GetTickCount64() } + 1000, Release);
    }
}
impl Drop for Pointer {
    fn drop(&mut self) {
        // SAFETY: made in `of`.
        unsafe {
            if !self.page.Value.is_null() {
                self.page().until.store(0, Release);
                let _ = UnmapViewOfFile(self.page);
            }
            let _ = CloseHandle(self.map);
        }
    }
}
/// The component, copied out of the folder of DarkHub: a game keeps the file open until it closes, and an update of DarkHub must
/// not have to wait for that. Named after what is in it, in a folder only an administrator writes to.
fn component() -> std::io::Result<std::path::PathBuf> {
    let src = match std::env::var_os("DH_POINTER_DLL").filter(|_| cfg!(test)) {
        Some(p) => p.into(),
        None => std::env::current_exe()?.with_file_name("DarkHubPointer.dll"),
    };
    let bytes = std::fs::read(&src)?;
    let sum: String = sha1::Sha1::digest(&bytes).iter().take(6).map(|b| format!("{b:02x}")).collect();
    let dir = std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or(r"C:\Program Files".into())).join("DarkHubPointer");
    let copy = dir.join(format!("DarkHubPointer-{sum}.dll"));
    let there = std::fs::read(&copy).is_ok_and(|b| b == bytes);
    Ok(if there || std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&copy, &bytes)).is_ok() { copy } else { src })
}
/// Waits while the person is in the middle of a drag or a shortcut: buttons of the mouse, Shift, Ctrl, Alt. False: stopped.
fn free(io: &dyn Io, go_on: &dyn Fn() -> bool) -> bool {
    while [1, 2, 4, 0x10, 0x11, 0x12].iter().any(|k| io.down(*k)) {
        if !wait(Instant::now() + Duration::from_millis(20), go_on) {
            return false;
        }
    }
    true
}

/// The real mouse: the window comes to the front, is clicked, and the pointer and the window in use come back.
fn flash(io: &dyn Io, h: HWND, button: Button, (x, y): (i32, i32), go_on: &dyn Fn() -> bool) -> Result<(), Why> {
    if !free(io, go_on) {
        return Ok(());
    }
    let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let back = { let _s = Scale::real(); io.cursor() };
    // SAFETY: no pointers but locals.
    unsafe {
        let top = |h: HWND| GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let (used, always) = (GetForegroundWindow(), top(h));
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, still);
        let mine = {
            let _s = Scale::of(h);
            let mut p = POINT { x, y };
            let _ = ClientToScreen(h, &mut p);
            let _ = SetCursorPos(p.x, p.y);
            pid(WindowFromPoint(p)) == pid(h)
        };
        if mine {
            let b = match button { Button::Right => 1, Button::Middle => 2, _ => 0 };
            for _ in 0..if button == Button::Double { 2 } else { 1 } {
                io.send(Act::Button(b, true));
                std::thread::sleep(Duration::from_millis(30)); // a game looks once per picture
                io.send(Act::Button(b, false));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        {
            let _s = Scale::real();
            let _ = SetCursorPos(back.0, back.1);
        }
        if !always {
            let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, still);
        }
        if !used.is_invalid() && used != h && IsWindow(Some(used)).as_bool() {
            use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
            // Windows only lets the thread that has the input give it to another window
            let (me, front) = (GetCurrentThreadId(), GetWindowThreadProcessId(GetForegroundWindow(), None));
            let tied = front != 0 && front != me && AttachThreadInput(me, front, true).as_bool();
            let _ = SetForegroundWindow(used);
            if tied {
                let _ = AttachThreadInput(me, front, false);
            }
            if !always && !top(used) {
                let _ = SetWindowPos(h, Some(used), 0, 0, 0, 0, still);
            }
        }
        if mine { Ok(()) } else { Err(Why::Covered) }
    }
}

/// To the front, for the person to use it.
pub fn front(w: Win) {
    // SAFETY: no pointers.
    unsafe {
        if IsIconic(hwnd(w)).as_bool() {
            let _ = ShowWindow(hwnd(w), SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd(w));
    }
}
/// Off every monitor: still open and still drawing, so it goes on taking clicks.
pub fn away(w: Win) -> bool {
    // SAFETY: no pointers.
    open(w) && unsafe { !IsIconic(hwnd(w)).as_bool() && MonitorFromWindow(hwnd(w), MONITOR_DEFAULTTONULL).is_invalid() }
}
/// Left and top, in real pixels.
pub fn place(w: Win) -> Option<(i32, i32)> {
    unfold(hwnd(w));
    let _s = Scale::real();
    let mut r = RECT::default();
    // SAFETY: writes to a local.
    unsafe { GetWindowRect(hwnd(w), &mut r) }.ok()?;
    Some((r.left, r.top))
}
pub fn hide(w: Win) {
    let Some((x, _)) = place(w) else { return };
    let _s = Scale::real();
    // below the monitors, not beside them: on the side it could take the scale of another one. NOSENDCHANGING: a full screen game
    // that is asked first stays where it was
    // SAFETY: no pointers.
    let _ = unsafe { SetWindowPos(hwnd(w), Some(HWND_BOTTOM), x, GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN) + 50, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
}
/// The hidden window back to its place, unless the person already took it from there. Minimized, it would open off the screen.
pub fn give_back(w: Win, at: (i32, i32)) {
    unfold(hwnd(w));
    if away(w) {
        show(w, Some(at));
    }
}
pub fn show(w: Win, at: Option<(i32, i32)>) {
    let _s = Scale::real();
    let (x, y) = at.unwrap_or((40, 40));
    // SAFETY: no pointers.
    let _ = unsafe { SetWindowPos(hwnd(w), None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
}

// ---- playing and recording ----

fn step(io: &dyn Io, main: Win, s: &Step, real: bool, go_on: &dyn Fn() -> bool, stop: &AtomicBool) -> Result<bool, Why> {
    let end = Instant::now() + Duration::from_millis(s.limit_ms.into());
    loop {
        let r = window_of(main, s).and_then(|h| {
            unfold(h);
            let at = if s.seek == Seek::Spot { s.at(inside(h)) } else { middle(look(&shot(h.0 as Win)?, s, stop)?) };
            if !go_on() { Ok(()) } else if real { flash(io, h, s.button, at, go_on) } else { post(h, s.button, at) }
        });
        match r {
            Ok(()) => return Ok(true),
            Err(e) if !e.passes() => return Err(e),
            Err(_) if s.skip && Instant::now() >= end => return Ok(false),
            Err(e) if Instant::now() >= end => return Err(e),
            Err(_) => if !wait(Instant::now() + Duration::from_millis(300), go_on) { return Ok(true) }, // stopped by the person: not a step that did not appear
        }
    }
}

/// What the page shows while it runs.
#[derive(Default)]
pub struct Live {
    /// The step that is being done.
    pub step: AtomicUsize,
    pub skipped: AtomicU64,
    /// Where it stopped, and why.
    pub failed: std::sync::Mutex<Option<(usize, Why)>>,
}

/// `only`: one step, at once, to try it.
pub fn play(io: &dyn Io, main: Win, s: &Script, only: Option<usize>, live: &Live, count: &AtomicU64, stop: &AtomicBool, go_on: &dyn Fn() -> bool) {
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
    // SAFETY: no pointers; it ends with this thread. The PC does not go to sleep in the middle.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
    let all: Vec<(usize, &Step)> = s.steps.iter().enumerate().filter(|(i, s)| only.map_or(s.enabled, |o| o == *i)).collect();
    let rounds = if only.is_some() || !s.continuous { Some(if only.is_some() { 1 } else { s.loops }) } else { None };
    let mut n = 0;
    while !all.is_empty() && rounds.is_none_or(|r| n < r) {
        for (i, x) in &all {
            live.step.store(*i, Relaxed);
            if !wait(Instant::now() + Duration::from_millis(if only.is_some() { 0 } else { x.wait_ms.into() }), go_on) {
                return;
            }
            match step(io, main, x, s.flash, go_on, stop) {
                Ok(true) => {}
                Ok(false) => _ = live.skipped.fetch_add(1, Relaxed),
                Err(e) => return *crate::bridge::lock(&live.failed) = Some((*i, e)),
            }
            if !go_on() {
                return;
            }
        }
        n += 1;
        count.fetch_add(1, Relaxed);
    }
}

/// Turns the clicks of the person inside the program into steps; what they do in other programs is left out.
pub struct Recorder {
    main: Win,
    held: [bool; 3],
    /// The last click: when, where, and whether another one right after makes it double.
    last: (Instant, (i32, i32), bool),
}
impl Recorder {
    pub fn new(main: Win, io: &dyn Io) -> Self {
        Self { main, held: [1, 2, 4].map(|k| io.down(k)), last: (Instant::now(), (0, 0), false) }
    }
    /// `add`: a new step, or the last one turned into a double click.
    pub fn tick(&mut self, io: &dyn Io, mut add: impl FnMut(Option<Step>)) {
        for (n, (vk, b)) in [(1, Button::Left), (2, Button::Right), (4, Button::Middle)].into_iter().enumerate() {
            let d = io.down(vk);
            if !std::mem::replace(&mut self.held[n], d) && d && let Some(s) = self.clicked(b) {
                let (now, at) = (Instant::now(), (s.x, s.y));
                let (then, was, can) = self.last;
                // SAFETY: no arguments.
                let quick = (now - then).as_millis() <= u128::from(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() });
                if b == Button::Left && can && quick && (at.0 - was.0).abs() <= 4 && (at.1 - was.1).abs() <= 4 {
                    self.last = (now, at, false);
                    add(None);
                } else {
                    self.last = (now, at, b == Button::Left);
                    add(Some(Step { wait_ms: ((now - then).as_millis() as u32).clamp(10, 86_400_000), ..s }));
                }
            }
        }
    }
    fn clicked(&self, button: Button) -> Option<Step> {
        // SAFETY: no pointers but locals.
        unsafe {
            let over = { let _s = Scale::real(); let mut p = POINT::default(); GetCursorPos(&mut p).ok()?; WindowFromPoint(p) };
            let top = GetAncestor(over, GA_ROOT);
            if top.is_invalid() || pid(top) != pid(hwnd(self.main)) {
                return None;
            }
            let _s = Scale::of(top);
            let mut p = POINT::default();
            GetCursorPos(&mut p).ok()?;
            let _ = ScreenToClient(top, &mut p);
            let size = inside(top);
            // the title bar, the menu and the edges do not take what is sent to them
            if !(0..size[0]).contains(&p.x) || !(0..size[1]).contains(&p.y) {
                return None;
            }
            Some(Step { x: p.x, y: p.y, size, button, dialog: (top != hwnd(self.main)).then(|| (class(top), title(top))), ..Default::default() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A window with two buttons that differ only in their letters, drawn as bars.
    fn page(w: u32, h: u32, dx: u32) -> RgbImage {
        let mut i = RgbImage::from_pixel(w, h, Rgb([240; 3]));
        for (x, y, bars) in [(40 + dx, 30, 0b1011_0101u32), (40 + dx, 90, 0b1101_0011)] {
            for (a, b) in (0..80).flat_map(|a| (0..24).map(move |b| (a, b))) {
                let ink = (6..18).contains(&b) && a >= 8 && a < 72 && bars >> ((a - 8) / 8) & 1 == 1 && a % 8 < 5;
                i.put_pixel(x + a, y + b, Rgb(if ink { [30, 30, 30] } else { [200, 215, 235] }));
            }
        }
        i
    }
    #[test]
    fn a_picture_is_found_where_it_went() {
        let (then, now) = (page(400, 300, 0), page(900, 600, 333));
        let piece = imageops::crop_imm(&then, 40, 90, 80, 24).to_image();
        assert_eq!(find_picture(&then, &piece), Some([40, 90, 80, 24]));
        assert_eq!(find_picture(&now, &piece), Some([373, 90, 80, 24])); // not the other button, which is almost the same
        // the same program on a monitor at 125 %
        let big = imageops::resize(&then, 500, 375, imageops::FilterType::CatmullRom);
        let a = find_picture(&big, &piece).unwrap();
        assert!((a[0] - 50).abs() <= 1 && (a[1] - 112).abs() <= 1 && a[2] == 100, "{a:?}");
        // neither an empty window nor one with only the other button
        assert_eq!(find_picture(&RgbImage::from_pixel(400, 300, Rgb([240; 3])), &piece), None);
        let mut gone = then.clone();
        imageops::replace(&mut gone, &RgbImage::from_pixel(80, 24, Rgb([200, 215, 235])), 40, 90);
        assert_eq!(find_picture(&gone, &piece), None);
        assert!(plain(&RgbImage::from_pixel(20, 20, Rgb([9; 3]))) && !plain(&piece));
        assert_eq!(unpack(&pack(&piece).unwrap()).unwrap(), piece);
        assert!(unpack("not a picture").is_none());
    }
    #[test]
    fn a_text_is_whole_words_and_never_another_number() {
        let w = |s: &str, x, y| (s.to_string(), [x, y, 50, 10]);
        let l = vec![
            vec![w("Salvar", 0, 0), w("como...", 60, 0)],
            vec![w("Conta", 0, 50), w("13", 60, 50), w("Abrir", 200, 50)],
            vec![w("Conta", 0, 100), w("12", 60, 100), w("Abrir", 200, 100)],
            vec![w("Conflrmar", 0, 150)],
        ];
        let f = |s: &str, near| find_text(&l, s, near);
        assert_eq!(f("salvar COMO", (0, 0)), Some([0, 0, 110, 10]));
        assert_eq!(f("Conta 12", (0, 0)), Some([0, 100, 110, 10]));
        assert_eq!(f("Conta 14", (0, 0)), None);
        assert_eq!(f("Abrir", (200, 90)), Some([200, 100, 50, 10])); // of two, the nearest
        assert_eq!(f("Confirmar", (0, 0)), Some([0, 150, 50, 10]));
        assert_eq!((f("Salva", (0, 0)), f("...", (0, 0)), f("", (0, 0))), (None, None, None));
        assert_eq!((mistakes("casa", "casas"), mistakes("", "ab"), mistakes("abc", "abc")), (1, 2, 0));
    }
    #[test]
    fn positions_follow_the_size_of_the_window() {
        let s = Step { x: 100, y: 50, size: [800, 600], ..Default::default() };
        assert_eq!((s.at([1600, 900]), s.at([800, 600])), ((200, 75), (100, 50)));
        assert_eq!(Step { size: [0, 0], ..s }.at([10, 10]), (100, 50));
        assert_eq!(steady("WindowsForms10.BUTTON.app.0.141b42a_r6_ad1"), "WindowsForms10.BUTTON");
    }
    #[test]
    fn scripts_survive_the_file() {
        let mut s = Script { name: "x".into(), steps: vec![Step { seek: Seek::Text("Entrar".into()), dialog: Some(("#32770".into(), "Aviso".into())), ..Default::default() }, Step::default()], ..Default::default() };
        assert_eq!(serde_json::from_str::<Script>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
        s = serde_json::from_str(r#"{"loops":0,"steps":[{"waitMs":1,"x":3}]}"#).unwrap();
        s.fix();
        assert_eq!((s.loops, s.steps[0].wait_ms, s.steps[0].x, s.steps[0].enabled), (1, 10, 3, true));
    }
    #[test]
    fn a_macro_goes_to_another_pc_and_nothing_else_comes_in() {
        let mut s = Script { name: "farm".into(), target: Target { exe: "game.exe".into(), class: "UnityWndClass".into(), title: "Ana - save 3".into() }, steps: vec![Step { seek: Seek::Picture(pack(&page(200, 120, 0)).unwrap()), ..Default::default() }, Step { wait_ms: 1, ..Default::default() }], loops: 0, ..Default::default() };
        let b = s.export();
        assert!(!String::from_utf8_lossy(&b).contains("Ana"));
        let got = Script::import(&b).unwrap();
        s.target.title.clear();
        s.fix();
        assert_eq!(got, s);
        let text = |s: &str| Script::import(s.as_bytes());
        assert!(text("").is_none() && text(r#"{"steps":[{}]}"#).is_none() && text(r#"{"darkhubMacro":1,"script":{}}"#).is_none());
        assert!(text(r#"{"darkhubMacro":1,"script":{"steps":[{"seek":{"picture":"AAAA"}}]}}"#).is_none());
    }

    /// `DH_WINDOW=game.exe DH_AT=x,y,width,height`: one real click there, in a program that is open on this PC.
    #[test]
    #[ignore = "clicks in a program that is open: only where the owner asked for it"]
    fn one_click_in_an_open_program() {
        let exe = std::env::var("DH_WINDOW").unwrap();
        let at: Vec<i32> = std::env::var("DH_AT").unwrap().split(',').map(|n| n.parse().unwrap()).collect();
        let (w, target) = windows().into_iter().find(|w| w.1.exe.eq_ignore_ascii_case(&exe)).unwrap();
        let s = Script { target, steps: vec![Step { x: at[0], y: at[1], size: [at[2], at[3]], wait_ms: 10, ..Default::default() }], ..Default::default() };
        // SAFETY: no arguments.
        let state = || unsafe { (GetForegroundWindow().0 as isize, crate::clicker::Win.cursor()) };
        let (hide_it, home) = (std::env::var("DH_HIDE").is_ok(), place(w));
        if hide_it {
            hide(w);
            std::thread::sleep(Duration::from_millis(500));
        }
        let (live, before, was) = (Live::default(), shot(w).unwrap(), state());
        play(&crate::clicker::Win, w, &s, None, &live, &AtomicU64::new(0), &AtomicBool::new(false), &|| true);
        println!("window in front and pointer {was:?} -> {:?}", state());
        std::thread::sleep(Duration::from_millis(900));
        let after = shot(w).unwrap();
        if hide_it {
            assert!(away(w));
            show(w, home);
        }
        assert_eq!(place(w), home);
        let n = before.pixels().zip(after.pixels()).filter(|(a, b)| apart(a.0, b.0) > 40).count();
        println!("stopped {:?}, pixels that changed {n}", crate::bridge::lock(&live.failed));
    }

    /// Loads the component into a program of our own that reads the pointer like a game, and asks it what it was told.
    /// `cargo build --release -p dh_pointer --lib --examples` first.
    #[test]
    #[ignore = "starts a program and loads a DLL into it: needs the two built"]
    fn a_program_is_told_where_the_pointer_is() {
        use std::io::{BufRead, BufReader};
        let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release");
        // SAFETY: before any other thread of this test reads the variables.
        unsafe { std::env::set_var("DH_POINTER_DLL", built.join("DarkHubPointer.dll")) };
        let mut game = std::process::Command::new(built.join("examples/victim.exe")).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut said = BufReader::new(game.stdout.take().unwrap()).lines().map(Result::unwrap);
        said.next().unwrap();
        let pointer = Pointer::of(game.id()).map_err(|e| e.text(&I18n::new(Lang::En)));
        let told = pointer.as_ref().map(|p| {
            p.at(POINT { x: -30_000, y: -20_000 });
            // what it said while the component was being loaded comes first
            said.by_ref().take(200).any(|l| l == "-30000 -20000")
        });
        let told = told.map_err(Clone::clone);
        drop(pointer);
        let after = said.by_ref().take(200).find(|l| l != "-30000 -20000");
        let _ = game.kill();
        let _ = game.wait();
        assert_eq!(told, Ok(true));
        assert!(after.is_some(), "the real pointer again");
    }

    /// A game on a busy PC reads the pointer late: the release has to be seen where the press was. Same two builds.
    #[test]
    #[ignore = "starts a program and loads a DLL into it: needs the two built"]
    fn a_slow_game_sees_the_release_where_the_click_is() {
        use std::io::{BufRead, BufReader};
        let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release");
        // SAFETY: before any other thread of this test reads the variables.
        unsafe { std::env::set_var("DH_POINTER_DLL", built.join("DarkHubPointer.dll")) };
        // a game for each click (not elevated, as here, the page of one cannot be made twice), each at another moment of its picture
        for n in 0..6u64 {
            let mut game = std::process::Command::new(built.join("examples/victim.exe")).arg("slow").stdout(std::process::Stdio::piped()).spawn().unwrap();
            let mut said = BufReader::new(game.stdout.take().unwrap()).lines().map(Result::unwrap);
            let h = HWND(said.next().unwrap().parse::<isize>().unwrap() as _);
            let mut at = POINT { x: 10, y: 10 };
            let _s = Scale::of(h);
            // SAFETY: a local.
            let _ = unsafe { ClientToScreen(h, &mut at) };
            std::thread::sleep(Duration::from_millis(300 + n * 33));
            let clicked = post(h, Button::Left, (10, 10)).map_err(|e| e.text(&I18n::new(Lang::En)));
            let seen: Vec<String> = if clicked.is_ok() { said.by_ref().take(2).collect() } else { vec![] };
            let _ = game.kill();
            let _ = game.wait();
            assert_eq!(clicked, Ok(()));
            assert_eq!(seen, [format!("down {} {}", at.x, at.y), format!("up {} {}", at.x, at.y)], "click {n}");
        }
    }

    /// Real clicks in a program of Windows that is behind another one, minimized or off the screen: the pointer and the window in use stay.
    #[test]
    #[ignore = "opens programs and clicks: only in a virtual machine"]
    fn vm_clicks_reach_a_program_behind_the_others() {
        dh_core::sys::only_in_vm();
        let nap = |ms| std::thread::sleep(Duration::from_millis(ms));
        let text = |h: HWND| {
            let mut b = [0u16; 512];
            // SAFETY: a local of that size, for a control of another program that answers by itself.
            unsafe { SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(512), LPARAM(b.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 2000, None) };
            String::from_utf16_lossy(&b).trim_end_matches('\0').to_string()
        };
        let kids = |h: HWND| std::iter::successors(unsafe { GetWindow(h, GW_CHILD) }.ok(), |k| unsafe { GetWindow(*k, GW_HWNDNEXT) }.ok()).collect::<Vec<_>>();
        let mut map = std::process::Command::new("charmap.exe").spawn().unwrap();
        nap(4000);
        let mut front = std::process::Command::new("msinfo32.exe").spawn().unwrap();
        nap(5000);
        let main = find(&Target { exe: "charmap.exe".into(), class: windows().iter().find(|w| w.1.exe.eq_ignore_ascii_case("charmap.exe")).expect("charmap has a window").1.class.clone(), ..Default::default() }).unwrap();
        let edit = kids(hwnd(main)).into_iter().find(|k| class(*k).to_lowercase().contains("richedit")).expect("where the characters go");
        let buttons: Vec<String> = kids(hwnd(main)).into_iter().filter(|k| class(*k) == "Button").map(|k| text(k).replace('&', "")).collect();
        let size = inside(hwnd(main));
        let cell = Step { button: Button::Double, x: size[0] / 3, y: size[1] / 3, size, wait_ms: 200, ..Default::default() };
        let word = buttons.iter().find(|b| b.to_lowercase().starts_with("sele")).expect("a button that selects").clone();
        let by_text = Step { seek: Seek::Text(word.clone()), x: size[0] - 60, y: size[1] - 60, size, wait_ms: 200, limit_ms: 20_000, ..Default::default() };
        let state = || unsafe { let mut p = POINT::default(); GetCursorPos(&mut p).unwrap(); (p.x, p.y, GetForegroundWindow().0 as isize) };
        let mut bad = vec![];
        let mut go = |name: &str, s: &Step, real: bool| {
            let (was, before) = (text(edit), state());
            let live = Live::default();
            play(&crate::clicker::Win, main, &Script { steps: vec![s.clone()], flash: real, ..Default::default() }, None, &live, &AtomicU64::new(0), &AtomicBool::new(false), &|| true);
            nap(700);
            let (is, after, why) = (text(edit), state(), crate::bridge::lock(&live.failed).clone());
            println!("{name}: {was:?} -> {is:?}, pointer and window {before:?} -> {after:?}, {why:?}");
            if is.chars().count() <= was.chars().count() || before != after || why.is_some() {
                bad.push(name.to_string());
            }
        };
        println!("buttons {buttons:?}, inside {size:?}");
        go("behind", &cell, false);
        go(&format!("the text {word}"), &by_text, false);
        // SAFETY: no pointers.
        let _ = unsafe { ShowWindow(hwnd(main), SW_MINIMIZE) };
        nap(1000);
        go("minimized", &cell, false);
        hide(main);
        nap(500);
        assert!(away(main));
        go("off the screen", &cell, false);
        show(main, None);
        nap(500);
        go("with the real mouse", &cell, true);
        let _ = (map.kill(), front.kill(), map.wait(), front.wait());
        // and programs that draw themselves: only told, each one takes what it wants
        for exe in ["mspaint.exe", "notepad.exe", "calc.exe"] {
            if std::process::Command::new("cmd").args(["/c", "start", "", exe]).status().is_err() {
                continue;
            }
            nap(6000);
            let Some((w, t)) = windows().into_iter().next() else { continue };
            let (a, [x, y]) = (shot(w), inside(hwnd(w)));
            let _ = play(&crate::clicker::Win, w, &Script { steps: vec![Step { x: x / 2, y: y / 2, size: [x, y], wait_ms: 50, ..Default::default() }], ..Default::default() }, None, &Live::default(), &AtomicU64::new(0), &AtomicBool::new(false), &|| true);
            nap(900);
            println!("{exe}: {t:?} changed {}", matches!((&a, &shot(w)), (Ok(a), Ok(b)) if a != b));
            // SAFETY: no pointers.
            let _ = unsafe { PostMessageW(Some(hwnd(w)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
