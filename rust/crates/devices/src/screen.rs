//! The monitors as Windows and their own label (EDID) describe them, and the calls that change them.
use serde::{Deserialize, Serialize};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LUID, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::{BOOL, HSTRING};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mode {
    pub w: u32,
    pub h: u32,
    pub hz: u32,
}
impl Mode {
    pub fn size(self) -> (u32, u32) {
        (self.w, self.h)
    }
}

/// Colour as it leaves the graphics card.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Colour {
    pub bits: u32,
    pub code: &'static str,
    /// None: this monitor or this connection has no HDR.
    pub hdr: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monitor {
    /// `\\.\DISPLAY1`: Windows may give it to another monitor when they reconnect.
    pub gdi: String,
    /// The device: the same one while it stays in the same port.
    pub path: String,
    /// Its place among the monitors of Windows, the order in which a window asks for one.
    pub index: usize,
    pub name: String,
    pub primary: bool,
    /// Left, top, right, bottom, in pixels.
    pub at: [i32; 4],
    /// 1.0 at 100 %.
    pub scale: f32,
    pub now: Mode,
    /// All that this connection takes, without interlaced ones.
    pub modes: Vec<Mode>,
    /// How it is connected; empty when Windows does not say.
    pub plug: &'static str,
    pub internal: bool,
    pub colour: Option<Colour>,
    pub label: Label,
}
/// A rate that is more than a rounding (59.94 is written 59 or 60) under another one.
const LESS: u32 = 2;
impl Monitor {
    /// The highest rate at the resolution in use.
    pub fn best(&self) -> u32 {
        self.rates(self.now.size()).last().copied().unwrap_or(self.now.hz).max(self.now.hz)
    }
    pub fn slow(&self) -> bool {
        self.now.hz > 1 && self.best() > self.now.hz + LESS
    }
    /// Lowest first; of two that are the same one rounded in two ways, the higher.
    pub fn rates(&self, size: (u32, u32)) -> Vec<u32> {
        let mut l: Vec<u32> = self.modes.iter().filter(|m| m.size() == size).map(|m| m.hz).collect();
        l.sort_unstable();
        l.dedup();
        (0..l.len()).filter(|i| l.get(i + 1) != Some(&(l[*i] + 1)) || l[*i] == self.now.hz && size == self.now.size()).map(|i| l[i]).collect()
    }
    /// Largest first.
    pub fn sizes(&self) -> Vec<(u32, u32)> {
        let mut l: Vec<_> = self.modes.iter().map(|m| m.size()).collect();
        l.sort_unstable_by_key(|s| std::cmp::Reverse((u64::from(s.0) * u64::from(s.1), s.0)));
        l.dedup();
        l
    }
    /// The one the panel is made of, as it is turned now.
    pub fn native(&self) -> Option<(u32, u32)> {
        let (w, h) = self.label.native?;
        [(w, h), (h, w)].into_iter().find(|s| self.modes.iter().any(|m| m.size() == *s))
    }
    /// The mode for another resolution: the rate in use if it is there, else the highest.
    pub fn at_size(&self, size: (u32, u32)) -> Option<Mode> {
        let l = self.rates(size);
        let hz = l.iter().copied().find(|h| h.abs_diff(self.now.hz) <= 1).or(l.last().copied())?;
        Some(Mode { w: size.0, h: size.1, hz })
    }
    /// The label promises a rate that no mode of this connection has: a cable, an adapter or a port in between.
    pub fn held_back(&self) -> Option<u32> {
        let top = self.modes.iter().map(|m| m.hz).max()?;
        self.label.max_hz.filter(|m| *m >= 75 && *m > top + top / 8)
    }
    pub fn inches(&self) -> Option<f32> {
        self.label.mm.map(|(w, h)| (w as f32).hypot(h as f32) / 25.4)
    }
    /// Pixels per inch.
    pub fn density(&self) -> Option<f32> {
        Some((self.now.w as f32).hypot(self.now.h as f32) / self.inches()?)
    }
}

/// What the maker wrote in the monitor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    pub mm: Option<(u32, u32)>,
    pub native: Option<(u32, u32)>,
    pub max_hz: Option<u32>,
    /// Range in which the rate follows the game (FreeSync, HDMI VRR, Adaptive-Sync).
    pub vrr: Option<(u32, u32)>,
    pub year: Option<u32>,
}
pub fn label(b: &[u8]) -> Label {
    let mut l = Label::default();
    if b.len() < 128 || b[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return l;
    }
    l.year = (b[17] > 0).then(|| 1990 + u32::from(b[17]));
    if b[21] > 0 && b[22] > 0 {
        l.mm = Some((u32::from(b[21]) * 10, u32::from(b[22]) * 10));
    }
    for d in b[54..126].chunks_exact(18) {
        let n = |i: usize| u32::from(d[i]);
        if n(0) | n(1) != 0 {
            if l.native.is_none() {
                l.native = Some((n(2) | (n(4) & 0xF0) << 4, n(5) | (n(7) & 0xF0) << 4)).filter(|s| s.0 > 0 && s.1 > 0);
                // to the millimetre, unless it only repeats a proportion (16 x 9) or is another size altogether
                let fine = (n(12) | (n(14) & 0xF0) << 4, n(13) | (n(14) & 0x0F) << 8);
                if l.mm.is_some_and(|c| c.0.abs_diff(fine.0) <= 15 && c.1.abs_diff(fine.1) <= 15) {
                    l.mm = Some(fine);
                }
            }
        } else if d[3] == 0xFD {
            l.max_hz = Some(n(6) + if n(4) & 2 != 0 { 255 } else { 0 }).filter(|m| *m > 0);
        }
    }
    for x in b[128..].chunks_exact(128) {
        l.vrr = l.vrr.or(match x[0] {
            0x02 => vrr_tv(x),
            0x70 => vrr_displayid(x),
            _ => None,
        });
    }
    l
}
fn range(min: u32, max: u32) -> Option<(u32, u32)> {
    (min > 0 && max > min).then_some((min, max))
}
/// The blocks of makers in a CTA-861 extension: AMD FreeSync and the HDMI Forum.
fn vrr_tv(x: &[u8]) -> Option<(u32, u32)> {
    let end = usize::from(x[2]).min(127);
    let mut i = 4;
    while i < end {
        let size = usize::from(x[i] & 31);
        let d = x.get(i + 1..i + 1 + size).filter(|_| i + 1 + size <= end)?;
        let n = |i: usize| d.get(i).map_or(0, |b| u32::from(*b));
        if x[i] >> 5 == 3 {
            let found = match d.get(..3) {
                Some([0x1A, 0, 0]) => range(n(5), n(6)),
                Some([0xD8, 0x5D, 0xC4]) => range(n(8) & 63, (n(8) & 0xC0) << 2 | n(9)),
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        i += 1 + size;
    }
    None
}
/// The Adaptive-Sync block of DisplayID 2.0.
fn vrr_displayid(x: &[u8]) -> Option<(u32, u32)> {
    let end = (5 + usize::from(x[2])).min(127);
    let mut i = 5;
    while i + 3 <= end {
        let size = usize::from(x[i + 2]);
        let d = x.get(i + 3..i + 3 + size).filter(|_| x[i] | x[i + 1] | x[i + 2] != 0)?;
        if x[i] == 0x2B && d.len() >= 6 {
            return range(u32::from(d[2]), 1 + (u32::from(d[3]) | (u32::from(d[4]) & 3) << 8));
        }
        i += 3 + size;
    }
    None
}

fn text(u: &[u16]) -> String {
    String::from_utf16_lossy(&u[..u.iter().position(|c| *c == 0).unwrap_or(u.len())])
}
/// `\\?\DISPLAY#GSM5B09#5&1a2b&0&UID4353#{...}` is a key of the registry.
fn edid(path: &str) -> Option<Vec<u8>> {
    let mut p = path.strip_prefix(r"\\?\")?.split('#');
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{}\{}\{}\Device Parameters", p.next()?, p.next()?, p.next()?);
    let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(key).ok()?;
    Some(k.get_raw_value("EDID").ok()?.bytes.to_vec())
}

struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    fn new() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

/// What Windows calls each screen, its connection and the device behind it.
struct Path {
    gdi: String,
    name: String,
    device: String,
    plug: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY,
    adapter: LUID,
    target: u32,
}
fn header(kind: i32, size: usize, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind), size: size as u32, adapterId: adapter, id }
}
fn paths() -> Vec<Path> {
    for _ in 0..3 {
        let (mut np, mut nm) = (0, 0);
        // SAFETY: both arrays have the size that Windows asked for.
        unsafe {
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
                return vec![];
            }
            let (mut p, mut m) = (vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize]);
            // a monitor plugged in between the two calls: once more
            if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, p.as_mut_ptr(), &mut nm, m.as_mut_ptr(), None) != ERROR_SUCCESS {
                continue;
            }
            return p.iter().take(np as usize).filter_map(|p| {
                let (a, s, t) = (p.targetInfo.adapterId, p.sourceInfo.id, p.targetInfo.id);
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header: header(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME.0, size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(), p.sourceInfo.adapterId, s), ..Default::default() };
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME { header: header(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME.0, size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(), a, t), ..Default::default() };
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                    return None;
                }
                let named = DisplayConfigGetDeviceInfo(&mut target.header) == 0;
                Some(Path { gdi: text(&source.viewGdiDeviceName), name: if named { text(&target.monitorFriendlyDeviceName) } else { String::new() }, device: text(&target.monitorDevicePath), plug: p.targetInfo.outputTechnology, adapter: a, target: t })
            }).collect();
        }
    }
    vec![]
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, of Windows 11 24H2: it tells HDR from the wide colour that Windows may turn on alone.
#[repr(C)]
struct Colour2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    bits: u32,
    code: DISPLAYCONFIG_COLOR_ENCODING,
    depth: u32,
    mode: i32,
}
#[repr(C)]
struct HdrState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    on: u32,
}
const GET_COLOUR_2: i32 = 15;
const SET_HDR: i32 = 16;

/// The answer, and whether this Windows has the newer calls.
fn colour(adapter: LUID, target: u32) -> Option<(Colour, bool)> {
    let of = |code: DISPLAYCONFIG_COLOR_ENCODING, bits: u32, hdr: Option<bool>| {
        let code = match code {
            DISPLAYCONFIG_COLOR_ENCODING_RGB => "RGB",
            DISPLAYCONFIG_COLOR_ENCODING_YCBCR444 => "YCbCr 4:4:4",
            DISPLAYCONFIG_COLOR_ENCODING_YCBCR422 => "YCbCr 4:2:2",
            DISPLAYCONFIG_COLOR_ENCODING_YCBCR420 => "YCbCr 4:2:0",
            _ => "",
        };
        Colour { bits, code, hdr }
    };
    // SAFETY: each packet says its own size.
    unsafe {
        let mut n = Colour2 { header: header(GET_COLOUR_2, size_of::<Colour2>(), adapter, target), bits: 0, code: Default::default(), depth: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut n.header) == 0 {
            let (can, held) = (n.bits & 1 << 4 != 0, n.bits & 1 << 3 != 0);
            return Some((of(n.code, n.depth, (can && !held).then_some(n.bits & 1 << 5 != 0)), true));
        }
        let mut o = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header: header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0, size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(), adapter, target), ..Default::default() };
        if DisplayConfigGetDeviceInfo(&mut o.header) != 0 {
            return None;
        }
        let v = o.Anonymous.value;
        // supported, on, and turned off for good by a policy or a program
        Some((of(o.colorEncoding, o.bitsPerColorChannel, (v & 1 != 0 && v & 8 == 0).then_some(v & 2 != 0)), false))
    }
}

fn plug(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> &'static str {
    match t {
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => "HDMI",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL => "DisplayPort",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL => "USB-C",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI => "DVI",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 => "VGA",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST => "Wi-Fi",
        _ => "",
    }
}
fn empty_mode() -> DEVMODEW {
    DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() }
}
fn mode_of(d: &DEVMODEW) -> Mode {
    Mode { w: d.dmPelsWidth, h: d.dmPelsHeight, hz: d.dmDisplayFrequency }
}
/// Which: `ENUM_CURRENT_SETTINGS`, or what is kept for the next sign-in.
fn stored(gdi: &str, which: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut d = empty_mode();
    unsafe { EnumDisplaySettingsExW(&HSTRING::from(gdi), which, &mut d, ENUM_DISPLAY_SETTINGS_FLAGS(0)) }.as_bool().then_some(d)
}
pub fn current(gdi: &str) -> Option<Mode> {
    stored(gdi, ENUM_CURRENT_SETTINGS).as_ref().map(mode_of)
}
#[cfg(test)]
pub fn kept(gdi: &str) -> Option<Mode> {
    stored(gdi, ENUM_REGISTRY_SETTINGS).as_ref().map(mode_of)
}

pub fn read() -> Vec<Monitor> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<HMONITOR>)).push(h) };
        true.into()
    }
    let _dpi = Dpi::new();
    let paths = paths();
    let mut all: Vec<HMONITOR> = vec![];
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut all as isize)) };
    all.into_iter().enumerate().filter_map(|(index, h)| {
        let mut i = MONITORINFOEXW::default();
        i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(h, (&raw mut i).cast()) }.as_bool() {
            return None;
        }
        let gdi = text(&i.szDevice);
        let now = current(&gdi)?;
        let mut modes: Vec<Mode> = (0..).map_while(|n| stored(&gdi, ENUM_DISPLAY_SETTINGS_MODE(n))).filter(|d| {
            let half = unsafe { d.Anonymous2.dmDisplayFlags } & 2 != 0; // DM_INTERLACED
            d.dmBitsPerPel == 32 && !half && d.dmDisplayFrequency > 1 && d.dmPelsHeight >= 480
        }).map(|d| mode_of(&d)).collect();
        modes.sort_unstable_by_key(|m| (m.w, m.h, m.hz));
        modes.dedup();
        // monitors that show the same picture are one screen for Windows
        let mine: Vec<&Path> = paths.iter().filter(|p| p.gdi == gdi).collect();
        let names: Vec<String> = mine.iter().filter(|p| !p.name.is_empty()).map(|p| p.name.replace('@', " ")).collect();
        let first = mine.first();
        let (mut x, mut y) = (96, 96);
        let _ = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        let r = i.monitorInfo.rcMonitor;
        Some(Monitor {
            index,
            name: names.join(" + "),
            primary: i.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            at: [r.left, r.top, r.right, r.bottom],
            scale: x as f32 / 96.0,
            now,
            modes,
            path: first.map(|p| p.device.clone()).unwrap_or_default(),
            plug: first.map_or("", |p| plug(p.plug)),
            internal: first.is_some_and(|p| [DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED].contains(&p.plug)),
            colour: first.and_then(|p| colour(p.adapter, p.target)).map(|c| c.0),
            label: first.and_then(|p| edid(&p.device)).map(|b| label(&b)).unwrap_or_default(),
            gdi,
        })
    }).collect()
}

/// The screen of a device, which may have another number now.
pub fn gdi_of(path: &str) -> Option<String> {
    paths().into_iter().find(|p| p.device == path).map(|p| p.gdi)
}
pub fn hdr(path: &str) -> Option<bool> {
    let p = paths().into_iter().find(|p| p.device == path)?;
    colour(p.adapter, p.target)?.0.hdr
}

/// Why Windows did not change it: the number of `DISP_CHANGE` or of the system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct No(pub i32);

/// `keep`: also for the next sign-in. Without it Windows goes back by itself when it starts again.
pub fn set(gdi: &str, m: Mode, keep: bool) -> Result<(), No> {
    let mut d = stored(gdi, ENUM_CURRENT_SETTINGS).ok_or(No(DISP_CHANGE_BADPARAM.0))?;
    (d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency) = (m.w, m.h, m.hz);
    d.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    let name = HSTRING::from(gdi);
    for flags in [CDS_TEST, if keep { CDS_UPDATEREGISTRY } else { CDS_TYPE(0) }] {
        let r = unsafe { ChangeDisplaySettingsExW(&name, Some(&d), None::<HWND>, flags, None) };
        if r != DISP_CHANGE_SUCCESSFUL {
            return Err(No(r.0));
        }
    }
    Ok(())
}
pub fn set_hdr(path: &str, on: bool) -> Result<(), No> {
    let p = paths().into_iter().find(|p| p.device == path).ok_or(No(DISP_CHANGE_BADPARAM.0))?;
    let (_, new) = colour(p.adapter, p.target).ok_or(No(DISP_CHANGE_BADPARAM.0))?;
    let kind = if new { SET_HDR } else { DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE.0 };
    let s = HdrState { header: header(kind, size_of::<HdrState>(), p.adapter, p.target), on: u32::from(on) };
    match unsafe { DisplayConfigSetDeviceInfo(&s.header) } {
        0 => Ok(()),
        e => Err(No(e)),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A monitor of 27 inches, 2560 x 1440, from 48 to 165 Hz.
    pub fn sample() -> Vec<u8> {
        let mut b = vec![0u8; 256];
        b[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        (b[17], b[21], b[22], b[126]) = (31, 60, 34, 1);
        // 2560 x 1440 at 597 x 336 mm
        b[54..72].copy_from_slice(&[0x56, 0x5E, 0x00, 0xA0, 0xA0, 0xA0, 0x29, 0x50, 0x30, 0x20, 0x35, 0x00, 0x55, 0x50, 0x21, 0, 0, 0x1A]);
        b[72..90].copy_from_slice(&[0, 0, 0, 0xFD, 0, 48, 165, 30, 250, 60, 0, 10, 32, 32, 32, 32, 32, 32]);
        // CTA: a video block to jump over and the one of AMD
        b[128..132].copy_from_slice(&[2, 3, 15, 0]);
        b[132..135].copy_from_slice(&[0x42, 0x10, 0x04]);
        b[135..143].copy_from_slice(&[0x67, 0x1A, 0, 0, 1, 1, 48, 165]);
        b
    }
    #[test]
    fn the_label_of_a_monitor() {
        let l = label(&sample());
        assert_eq!(l, Label { mm: Some((597, 336)), native: Some((2560, 1440)), max_hz: Some(165), vrr: Some((48, 165)), year: Some(2021) });
        // the forum of HDMI writes it in nine bits: 40 to 120, and a block that lies about its size is not read
        let mut b = sample();
        b[135..146].copy_from_slice(&[0x6A, 0xD8, 0x5D, 0xC4, 1, 120, 0, 0, 0, 40, 120]);
        b[130] = 18;
        assert_eq!(label(&b).vrr, Some((40, 120)));
        b[135] = 0x7F;
        assert_eq!(label(&b).vrr, None);
        // DisplayID: 48 to 240
        b[128..142].copy_from_slice(&[0x70, 0x20, 9, 0, 0, 0x2B, 0, 6, 0, 0, 48, 239, 0, 0]);
        assert_eq!(label(&b).vrr, Some((48, 240)));
        assert_eq!((label(&[]), label(&[0; 128])), (Label::default(), Label::default()));
    }
    pub fn monitor(now: Mode, modes: &[(u32, u32, u32)]) -> Monitor {
        Monitor { now, modes: modes.iter().map(|m| Mode { w: m.0, h: m.1, hz: m.2 }).collect(), label: label(&sample()), ..Default::default() }
    }
    #[test]
    fn a_monitor_under_its_best() {
        let l = [(1920, 1080, 59), (1920, 1080, 60), (1920, 1080, 240), (2560, 1440, 59), (2560, 1440, 60), (2560, 1440, 120), (2560, 1440, 143), (2560, 1440, 144)];
        let m = monitor(Mode { w: 2560, h: 1440, hz: 60 }, &l);
        assert_eq!((m.best(), m.slow(), m.rates((2560, 1440))), (144, true, vec![60, 120, 144]));
        assert_eq!((m.sizes(), m.native()), (vec![(2560, 1440), (1920, 1080)], Some((2560, 1440))));
        assert_eq!(m.held_back(), None);
        assert_eq!((m.inches().unwrap().round(), m.density().unwrap().round()), (27.0, 109.0));
        assert_eq!(m.at_size((1920, 1080)), Some(Mode { w: 1920, h: 1080, hz: 60 }));
        // 143 in use is 144, and 59 is 60
        assert!(!monitor(Mode { w: 2560, h: 1440, hz: 143 }, &l).slow());
        let tv = monitor(Mode { w: 3840, h: 2160, hz: 59 }, &[(3840, 2160, 59), (3840, 2160, 60)]);
        assert_eq!((tv.slow(), tv.held_back()), (false, Some(165)));
        assert_eq!(monitor(Mode { w: 800, h: 600, hz: 0 }, &[]).best(), 0);
    }
    /// Only reads. `cargo test -p dh_devices this_pc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn this_pc() {
        let t = std::time::Instant::now();
        let l = read();
        println!("{:?}", t.elapsed());
        for m in l {
            println!("{} modes, best {}, {:?} in, registry {:?}, {:?}", m.modes.len(), m.best(), m.inches(), kept(&m.gdi), Monitor { modes: vec![], path: String::new(), ..m.clone() });
        }
    }
}
