//! What keeps the games of this PC from their highest FPS: what Windows, the firmware and the graphics card say of
//! themselves, and what held back the last game that was played. Nothing here changes anything.
use crate::{facts, pnp};
use dh_core::i18n::I18n;
use dh_core::sensors::{self, Snapshot};
use dh_core::sys;
use dh_optimizer::catalog::{GAME_BAR, GAME_MODE, GAMES_IN_WINDOWS, GPU_PREFERENCES, Want};
use dh_optimizer::engine::{Engine, Setting, Val};
use dh_optimizer::win;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, Mutex, Once};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, out: *mut [u32; 2], size: u32, got: *mut u32) -> i32;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Maker {
    Nvidia,
    Amd,
    Intel,
    #[default]
    Other,
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Video {
    pub name: String,
    pub maker: Maker,
    /// Its own memory (bytes). Graphics inside the processor have next to none.
    pub vram: u64,
    /// The part of it that the processor reaches at once.
    pub window: Option<u64>,
    /// The main screen is plugged into it.
    pub main: bool,
}
impl Video {
    pub fn dedicated(&self) -> bool {
        // Radeon and Iris inside a processor get up to 512 MB set aside, some handhelds more: their names have no model
        // number. An Arc card ("Arc(TM) B580 Graphics") has one
        let arc = self.name.contains("Arc") && self.name.split_whitespace().any(|w| matches!(w.as_bytes(), [b'A' | b'B', n, _, _, ..] if n.is_ascii_digit()));
        // "Radeon (TM) RX 480 Graphics" has one too, and "RX Vega 11 Graphics" does not
        let rx = self.name.split("RX ").nth(1).is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()));
        self.vram > 1 << 30 && (arc || rx || !["Graphics", "UHD", "Iris"].iter().any(|n| self.name.ends_with(n) || self.name.ends_with(&format!("{n}(TM)"))))
    }
    /// Resizable BAR (Smart Access Memory) counts from the series that games gain from.
    fn could_resize(&self) -> bool {
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"RTX (3|4|5)0\d\d|RX (5|6|7)\d{3}|RX 90\d0|Arc").unwrap());
        self.dedicated() && R.is_match(&self.name)
    }
}

#[derive(Clone, Default, Debug)]
pub struct Scan {
    pub facts: facts::Facts,
    pub cpu: String,
    pub video: Vec<Video>,
    pub laptop: bool,
    /// The firmware is UEFI: only then Windows can open its screen by itself.
    pub uefi: bool,
    pub secure_boot: Option<bool>,
    pub tpm: Option<bool>,
    /// The system drive is encrypted, and a change in the firmware may ask for the recovery key.
    pub bitlocker: Option<bool>,
    /// Memory integrity is running now.
    pub isolation: Option<bool>,
    pub hags: Option<bool>,
    pub game_mode: bool,
    pub windowed: bool,
    /// 0 = saves power, 1 = high performance, 2 = balanced.
    pub plan: Option<u32>,
    pub build: u32,
}

/// Never call it from the screen.
pub fn scan() -> Scan {
    let reg = |k: &str, n: &str| win::dword(k, n);
    Scan {
        facts: facts::read(),
        cpu: win::text(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default().trim().into(),
        video: video(),
        laptop: laptop(),
        uefi: uefi(),
        secure_boot: reg(r"HKLM\SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled").map(|v| v == 1),
        tpm: tpm(),
        bitlocker: bitlocker(),
        isolation: isolation(),
        hags: scheduling(reg(r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode"), win::hags()),
        // Windows has it on from the start
        game_mode: reg(GAME_BAR, GAME_MODE) != Some(0),
        windowed: flag(&global(), "SwapEffectUpgradeEnable"),
        plan: win::active_plan().ok().and_then(|g| win::plan_personality(&g)),
        build: win::windows_build(),
    }
}

/// The choice written in Windows counts, now or after the restart. Without one the driver decides, and only the kernel knows what it
/// did: can the card do it, and is it on. A card that cannot has nothing to turn on.
fn scheduling(chosen: Option<u32>, kernel: Option<(bool, bool)>) -> Option<bool> {
    match (chosen, kernel) {
        (_, Some((false, _))) => None,
        (Some(v @ 1..=2), _) => Some(v == 2),
        (_, k) => k.map(|k| k.1),
    }
}

fn video() -> Vec<Video> {
    let displays: Vec<(String, Option<u64>)> = pnp::present_on("PCI").into_iter().filter_map(|id| {
        let n = pnp::node(&id, false)?;
        let m = n.memory();
        Some((id.to_uppercase(), m))
    }).collect();
    let mut out: Vec<Video> = vec![];
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        for i in 0.. {
            let Ok(a) = f.EnumAdapters1(i) else { break };
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let here = format!(r"PCI\VEN_{:04X}&DEV_{:04X}&SUBSYS_{:08X}", d.VendorId, d.DeviceId, d.SubSysId);
            let main = (0..).map_while(|n| a.EnumOutputs(n).ok()).filter_map(|o| o.GetDesc().ok()).any(|o| o.AttachedToDesktop.as_bool() && (o.DesktopCoordinates.left, o.DesktopCoordinates.top) == (0, 0));
            out.push(Video {
                name: String::from_utf16_lossy(&d.Description).trim_end_matches('\0').trim().into(),
                maker: match d.VendorId { 0x10de => Maker::Nvidia, 0x1002 => Maker::Amd, 0x8086 => Maker::Intel, _ => Maker::Other },
                vram: d.DedicatedVideoMemory as u64,
                window: displays.iter().filter(|x| x.0.starts_with(&here)).filter_map(|x| x.1).max(),
                main,
            });
        }
    }
    out
}
pub use dh_optimizer::win::laptop;
fn uefi() -> bool {
    use windows::Win32::System::SystemInformation::{FirmwareTypeUefi, GetFirmwareType};
    let mut k = Default::default();
    unsafe { GetFirmwareType(&mut k) }.is_ok() && k == FirmwareTypeUefi
}
fn tpm() -> Option<bool> {
    // the device exists for Windows only when the firmware has it on
    Some(pnp::present_on("ACPI").iter().any(|i| i.to_uppercase().contains("MSFT0101")))
}
fn isolation() -> Option<bool> {
    const CODE_INTEGRITY: u32 = 103;
    const HVCI: u32 = 0x400;
    let mut v = [8, 0];
    (unsafe { NtQuerySystemInformation(CODE_INTEGRITY, &mut v, 8, std::ptr::null_mut()) } >= 0).then_some(v[1] & HVCI != 0)
}
fn bitlocker() -> Option<bool> {
    use windows::Win32::UI::Shell::{IShellItem2, PropertiesSystem::PSGetPropertyKeyFromName, SHCreateItemFromParsingName};
    use windows::core::HSTRING;
    let drive = std::env::var("SystemDrive").unwrap_or("C:".into()) + "\\";
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let mut key = Default::default();
        PSGetPropertyKeyFromName(&HSTRING::from("System.Volume.BitLockerProtection"), &mut key).ok()?;
        let i: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(drive), None).ok()?;
        // 1 on, 2 off, 3 encrypting, 4 decrypting, 5 suspended, 6 locked
        i.GetInt32(&key).ok().filter(|v| *v > 0).map(|v| matches!(v, 1 | 3 | 6))
    }
}

/// "SwapEffectUpgradeEnable=1;VRROptimizeEnable=0;"
fn global() -> String {
    win::text(GPU_PREFERENCES, GAMES_IN_WINDOWS).unwrap_or_default()
}
fn flag(all: &str, name: &str) -> bool {
    all.split(';').any(|p| p.split_once('=') == Some((name, "1")))
}
/// The same text with those on, and the other choices as they were.
fn with(all: &str, names: &[&str]) -> String {
    let mut l: Vec<String> = all.split(';').filter(|p| !p.is_empty() && !names.iter().any(|n| p.split('=').next() == Some(n))).map(String::from).collect();
    l.extend(names.iter().map(|n| format!("{n}=1")));
    l.join(";") + ";"
}

/// The speed in the name of a kit (MT/s) and its CL: what it was sold for, which the board only uses with XMP or EXPO on.
pub fn kit(part: &str) -> Option<(u32, Option<u32>)> {
    static L: LazyLock<Vec<Regex>> = LazyLock::new(|| [
        r"^F[45]-(\d{4})[CJ](\d{2})",             // G.Skill
        r"^CM\w*?[AMBCDEKX]\d?[A-Z]?(\d{4})[CZ](\d{2})", // Corsair
        r"^KF[45](\d{2})[CR](\d{2})",             // Kingston Fury
        r"^HX[45](\d{2})[CS](\d{2})",             // HyperX
        r"^KHX(\d{4})C(\d{2})",                   // older HyperX
        r"^BL\w*?G(\d{2})C(\d{2})",               // Crucial Ballistix
        r"^CP\w*?G(\d{2})C(\d{2})",               // Crucial Pro
        r"UD[45]-(\d{4})",                        // TeamGroup
        r"^AX[45]U(\d{4})",                       // XPG
    ].map(|r| Regex::new(r).unwrap()).into());
    let part = part.trim().to_uppercase();
    let c = L.iter().find_map(|r| r.captures(&part))?;
    let n: u32 = c[1].parse().ok()?;
    let speed = if n < 100 { [2133, 2400, 2666, 2933, 3000, 3200, 3466, 3600, 3733, 4000, 4133, 4266, 4400, 4600, 4800, 5000, 5200, 5600, 6000, 6200, 6400, 6800, 7200, 7600, 8000, 8200, 8400].into_iter().find(|v| v / 100 == n)? } else { n };
    (1600..=10_000).contains(&speed).then(|| (speed, c.get(2).and_then(|m| m.as_str().parse().ok()).filter(|c| (9..=60).contains(c))))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Id {
    Memory,
    Channel,
    Refresh,
    Cable,
    Rebar,
    Isolation,
    Hags,
    GameMode,
    Windowed,
    Plan,
    Bios,
}
/// The first ones give the most.
pub const ALL: [Id; 11] = [Id::Memory, Id::Channel, Id::Cable, Id::Refresh, Id::Rebar, Id::Isolation, Id::Windowed, Id::Hags, Id::GameMode, Id::Plan, Id::Bios];

#[derive(Clone, PartialEq, Debug)]
pub enum Is {
    Good,
    /// There is something to gain.
    Could,
    /// It is a choice, with something to lose too.
    Choice,
    /// This PC does not have it, or does not say.
    Absent,
}

impl Scan {
    pub fn modules(&self) -> impl Iterator<Item = &facts::Module> {
        self.facts.firmware.modules.iter().filter(|m| m.size > 0)
    }
    /// The speed now and the one all modules were sold for.
    pub fn memory(&self) -> Option<(u32, u32)> {
        let now = self.modules().filter_map(|m| m.running.or(m.rated)).min()?;
        // a kit cannot run faster than its slowest module
        // some boards write the overclocked speed as the module's own: there the name of the kit is right
        let own = |m: &facts::Module| match kit(&m.part) { Some(k) if m.rated == m.running => Some(k.0), k => k.map(|k| k.0).max(m.rated) };
        let sold = self.modules().map(own).min()??;
        Some((now, sold))
    }
    /// The speed that the board does not let the memory pass, when the kit is made for more.
    pub fn held(&self) -> Option<u32> {
        let f = &self.facts.firmware;
        crate::bios::held(&f.board, &self.cpu, &self.modules().next()?.kind)
    }
    /// The speed now and the one it can have in this PC.
    pub fn reach(&self) -> Option<(u32, u32)> {
        self.memory().map(|(now, sold)| (now, self.held().map_or(sold, |h| sold.min(h))))
    }
    pub fn card(&self) -> Option<&Video> {
        self.video.iter().filter(|v| v.dedicated()).max_by_key(|v| v.vram)
    }
    /// The screen that shows fewer frames than it could: name, now, best.
    pub fn slow_screen(&self) -> Option<(&str, u32, u32)> {
        self.facts.screens.iter().find_map(|d| {
            let b = d.best.filter(|b| (b.0, b.1) == (d.width, d.height) && f64::from(b.2) > d.hz + 5.0)?;
            Some((d.name.as_str(), d.hz.round() as u32, b.2))
        })
    }
    /// Years since the firmware was made.
    pub fn bios_age(&self, today: chrono::NaiveDate) -> Option<f64> {
        let d = chrono::NaiveDate::parse_from_str(&self.facts.firmware.bios_date, "%m/%d/%Y").ok()?;
        Some((today - d).num_days() as f64 / 365.25).filter(|y| *y >= 0.0)
    }
    pub fn is(&self, i: Id) -> Is {
        let good = |v: Option<bool>| v.map_or(Is::Absent, |v| if v { Is::Good } else { Is::Could });
        match i {
            Id::Memory => good(self.reach().map(|(now, sold)| now + 50 >= sold)),
            Id::Channel => {
                let n = self.modules().count();
                // soldered memory and one module of a server say nothing here
                if n == 0 || self.modules().any(|m| !matches!(m.form.as_str(), "DIMM" | "SODIMM")) { Is::Absent } else { good(Some(n > 1)) }
            }
            // in a laptop the screen usually belongs to the graphics of the processor, and that is right
            Id::Cable => match self.card() {
                Some(c) if !self.laptop && self.video.iter().any(|v| v.main) => good(Some(c.main)),
                _ => Is::Absent,
            },
            Id::Refresh => if self.facts.screens.is_empty() { Is::Absent } else { good(Some(self.slow_screen().is_none())) },
            Id::Rebar => match self.card().filter(|c| c.could_resize()) {
                Some(c) => good(c.window.map(|w| w > 1 << 28)),
                None => Is::Absent,
            },
            Id::Isolation => match self.isolation { Some(true) => Is::Choice, Some(false) => Is::Good, None => Is::Absent },
            Id::Hags => good(self.hags),
            Id::GameMode => good(Some(self.game_mode)),
            // it came with Windows 11
            Id::Windowed => if self.build < 22000 { Is::Absent } else { good(Some(self.windowed)) },
            // Balanced is what AMD and Intel ask for in new processors: only saving power costs FPS
            Id::Plan => good(self.plan.map(|p| p != 0)),
            Id::Bios => match self.bios_age(chrono::Local::now().date_naive()) { Some(y) if y > 2.0 => Is::Choice, Some(_) => Is::Good, None => Is::Absent },
        }
    }
    /// The ones that DarkHub can turn on by itself, with an undo in the Optimizer.
    pub fn fixable(&self) -> Vec<Id> {
        [Id::Windowed, Id::GameMode, Id::Hags, Id::Plan].into_iter().filter(|i| self.is(*i) == Is::Could).collect()
    }
}

/// `Ok(true)`: it counts after a restart.
pub fn fix(e: &Engine, i: Id) -> Result<bool, String> {
    let set = |key: &str, name: &str, to| Want { on: Setting::Reg { key: key.into(), name: name.into() }, to, usual: Some(None) };
    match i {
        Id::Windowed => {
            let data = (with(&global(), &["SwapEffectUpgradeEnable", "VRROptimizeEnable"]) + "\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
            e.apply_as("fps:windowed", vec![set(GPU_PREFERENCES, GAMES_IN_WINDOWS, Val::Reg { kind: 1, data })])
        }
        Id::GameMode => e.apply_as("fps:gamemode", vec![set(GAME_BAR, GAME_MODE, Val::Reg { kind: 4, data: 1u32.to_le_bytes().into() })]),
        Id::Hags => return e.apply("group:hags").map(|_| true),
        Id::Plan => e.apply("optimizer:powerPlanBalanced"),
        _ => return Err("unknown".into()),
    }.map(|_| false)
}

/// Restarts straight into the screen of the firmware. Without `/f`, a program with work to save can still say no.
pub fn restart_to_firmware() -> Result<(), String> {
    let go = || win::tool("shutdown.exe", &["/r", "/fw", "/t", "0"]).map(drop);
    // some boards refuse the first request (error 203) and take the second
    go().or_else(|_| { std::thread::sleep(Duration::from_millis(400)); go() })
}

// ---------------------------------------------------------------- the last game

/// How the seconds of a game went. Shares are of `secs`, and more than one can be true at a time.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Round {
    pub game: String,
    pub at: i64,
    pub secs: u32,
    /// The card gave all it had.
    pub card: u32,
    /// The card waited and one core was full.
    pub core: u32,
    /// Neither: a limit of FPS, V-Sync, a menu, or the disk and the network.
    pub free: u32,
    pub vram: u32,
    pub ram: u32,
    pub heat: u32,
    pub power: u32,
    pub hottest: Option<f32>,
}
impl Round {
    /// `n`: the seconds that this reading stands for.
    fn add(&mut self, s: &Snapshot, n: u32) {
        let Some(g) = s.main_gpu() else { return };
        let Some(load) = g.load else { return };
        let core = s.cores.iter().copied().fold(0.0, f32::max);
        self.secs += n;
        *(if load >= 94.0 { &mut self.card } else if core >= 85.0 || s.cpu_load.is_some_and(|c| c >= 90.0) { &mut self.core } else { &mut self.free }) += n;
        // 95 °C is where several Ryzen are made to work: only over its own limit a processor slows down
        let hot = crate::stress::stop_at(s.advanced.as_ref().and_then(|a| a.cpu_limit), &s.cpu_name).0;
        let held = |n: &[&str]| g.held.as_ref().is_some_and(|h| h.iter().any(|x| n.contains(x)));
        self.vram += n * u32::from(g.vram_used.zip(g.vram_total).is_some_and(|(u, all)| u as f64 > 0.95 * all as f64));
        self.ram += n * u32::from(s.ram_pct().is_some_and(|p| p >= 92.0));
        self.heat += n * u32::from(held(&["swThermal", "hwThermal", "hwSlowdown"]) || s.cpu_temp.is_some_and(|t| t >= hot));
        self.power += n * u32::from(held(&["swPowerCap", "hwPowerBrake"]) && load >= 94.0);
        self.hottest = [self.hottest, g.temp].into_iter().flatten().reduce(f32::max);
    }
    pub fn share(&self, n: u32) -> f32 {
        n as f32 / self.secs.max(1) as f32
    }
    /// What to say first.
    pub fn verdict(&self) -> Limit {
        let much = |n: u32, of: f32| self.share(n) >= of;
        if much(self.heat, 0.15) {
            Limit::Heat
        } else if much(self.vram, 0.3) {
            Limit::Vram
        } else if much(self.ram, 0.3) {
            Limit::Ram
        } else if self.card >= self.core && self.card >= self.free {
            Limit::Card
        } else if self.core >= self.free {
            Limit::Processor
        } else {
            Limit::Nothing
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Limit {
    Heat,
    Vram,
    Ram,
    Card,
    Processor,
    Nothing,
}

const FILE: &str = "fps-last";
static LAST: Mutex<Option<Round>> = Mutex::new(None);
/// The last game with at least two minutes on the full screen, also from before DarkHub was opened.
pub fn last() -> Option<Round> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn game_in_front() -> Option<String> {
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n);
        let _ = windows::Win32::Foundation::CloseHandle(h);
        r.ok()?;
        std::path::Path::new(&String::from_utf16_lossy(&b[..n as usize])).file_stem().map(|n| n.to_string_lossy().into_owned())
    }
}
/// Browsers and players use the full screen too, and the desktop is not a game.
fn plays(name: &str) -> bool {
    let name = name.to_lowercase();
    // DarkHub has several programs, and its desktop fills the screen
    !name.starts_with("darkhub") && !["chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "librewolf", "zen", "vlc", "mpc-hc64", "mpc-be64", "potplayermini64", "mpv", "video.ui", "stremio", "kodi", "plex", "spotify", "discord", "ms-teams", "zoom", "explorer", "applicationframehost", "powerpnt", "obs64", "netflix", "lockapp"].contains(&name.as_str())
}
/// Whole seconds since the last reading that counted, at most the slowest pace of the sensors: over that the PC was asleep.
fn seconds(last: &mut Instant, now: Instant) -> u32 {
    let n = now.duration_since(*last).as_secs_f32().round().min(5.0) as u32;
    if n > 0 {
        *last = now;
    }
    n
}
/// Watches from the sensor thread, at every reading.
pub fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = dh_core::settings::load::<Option<Round>>(FILE).filter(|r| r.secs > 0);
        let (mut now, mut seen, mut since, mut last) = (Round::default(), Instant::now(), Instant::now(), Instant::now());
        sensors::observe(move |s| {
            let n = seconds(&mut last, Instant::now());
            if sys::in_use().full_screen && let Some(game) = game_in_front().filter(|n| plays(n)) {
                if now.game != game {
                    end(&mut now);
                    (now, since) = (Round { game, at: chrono::Utc::now().timestamp_millis(), ..Default::default() }, Instant::now());
                }
                // the first half minute is loading
                if since.elapsed() > Duration::from_secs(30) {
                    now.add(s, n);
                }
                seen = Instant::now();
            } else if !now.game.is_empty() && seen.elapsed() > Duration::from_secs(60) {
                end(&mut now);
            }
        });
    });
}
fn end(r: &mut Round) {
    let r = std::mem::take(r);
    if r.secs >= 120 {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.clone());
        dh_core::settings::save_later(FILE, &Some(r));
    }
}

/// "RTX 5060" from the whole name.
pub fn short(name: &str) -> &str {
    ["NVIDIA GeForce ", "NVIDIA ", "AMD Radeon ", "Intel(R) "].iter().find_map(|p| name.strip_prefix(p)).unwrap_or(name)
}
pub fn percent(t: &I18n, v: f32) -> String {
    format!("{}%", t.num(f64::from(v) * 100.0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::sensors::Gpu;
    #[test]
    fn the_name_of_a_kit_says_its_speed() {
        for (part, want) in [("CMK16GX4M2A2400C16  ", (2400, Some(16))), ("KHX2400C15/8G", (2400, Some(15))), ("F4-3200C16-8GVKB", (3200, Some(16))), ("F5-6000J3038F16G", (6000, Some(30))), ("KF560C36BBEK2-32", (6000, Some(36))), ("HX432C16FB3/8", (3200, Some(16))), ("BL8G32C16U4B.8FE", (3200, Some(16))), ("CP16G60C36U5B.M8D1", (6000, Some(36))), ("CMH32GX5M2B6000C30", (6000, Some(30))), ("CMK32GX4M2E3200C16", (3200, Some(16))), ("TEAMGROUP-UD4-3200", (3200, None)), ("AX4U320016G16A", (3200, None))] {
            assert_eq!(kit(part), Some(want), "{part}");
        }
        assert!(["", "M378A1K43CB2-CRC", "HMA81GU6CJR8N-VK", "CT8G4DFS824A"].iter().all(|p| kit(p).is_none()));
    }
    #[test]
    fn other_choices_of_windows_stay() {
        assert_eq!(with("", &["A"]), "A=1;");
        assert_eq!(with("VRROptimizeEnable=0;AutoHDREnable=1;", &["SwapEffectUpgradeEnable", "VRROptimizeEnable"]), "AutoHDREnable=1;SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;");
        assert!(flag("AutoHDREnable=1;SwapEffectUpgradeEnable=1;", "SwapEffectUpgradeEnable") && !flag("SwapEffectUpgradeEnable=0;", "SwapEffectUpgradeEnable"));
    }
    fn pc() -> Scan {
        let m = |running| facts::Module { size: 8 << 30, form: "DIMM".into(), kind: "DDR4".into(), part: "F4-3600C18-8GVK".into(), rated: Some(2133), running: Some(running), ..Default::default() };
        let v = |name: &str, vram, window, main| Video { name: name.into(), vram, window: Some(window), main, ..Default::default() };
        let own = |name| v(name, 8 << 30, 0, true).dedicated();
        assert!(own("Intel(R) Arc(TM) B580 Graphics") && own("NVIDIA GeForce RTX 5060") && own("Radeon (TM) RX 480 Graphics") && !own("AMD Radeon(TM) RX Vega 11 Graphics") && !own("Intel(R) Arc(TM) Graphics") && !own("AMD Radeon(TM) Graphics"));
        let mut s = Scan { video: vec![v("NVIDIA GeForce RTX 3060", 12 << 30, 1 << 28, false), v("AMD Radeon(TM) Graphics", 512 << 20, 1 << 28, true)], isolation: Some(true), hags: Some(false), build: 26100, plan: Some(0), ..Default::default() };
        s.facts.firmware.modules = vec![m(2133), facts::Module::default()];
        s.facts.firmware.bios_date = "01/15/2020".into();
        s.facts.screens = vec![facts::Screen { width: 1920, height: 1080, hz: 59.94, best: Some((1920, 1080, 144)), ..Default::default() }];
        s
    }
    #[test]
    fn finds_what_a_badly_set_pc_loses() {
        let mut s = pc();
        assert_eq!(s.memory(), Some((2133, 3600)));
        let mut over = s.clone();
        let m = &mut over.facts.firmware.modules[0];
        (m.part, m.rated, m.running) = ("CMK16GX4M2A2400C16".into(), Some(2667), Some(2667));
        assert_eq!((over.memory(), over.is(Id::Memory)), (Some((2667, 2400)), Is::Good), "overclocked, and the board says that 2667 is its own speed");
        for i in ALL {
            assert_eq!(s.is(i), if matches!(i, Id::Isolation | Id::Bios) { Is::Choice } else { Is::Could }, "{i:?}");
        }
        assert_eq!(s.fixable(), [Id::Windowed, Id::GameMode, Id::Hags, Id::Plan]);
        s.laptop = true;
        assert_eq!(s.is(Id::Cable), Is::Absent);
        s.video[0].window = Some(12 << 30);
        assert_eq!(s.is(Id::Rebar), Is::Good);
        s.video[0].name = "NVIDIA GeForce GTX 1060".into();
        assert_eq!(s.is(Id::Rebar), Is::Absent, "it never had it");
        assert!(ALL.iter().all(|i| Scan::default().is(*i) != Is::Choice), "nothing known, nothing said");
    }
    #[test]
    fn the_driver_may_turn_the_scheduling_on_by_itself() {
        let on = |chosen, kernel| scheduling(chosen, kernel);
        assert_eq!([on(None, Some((true, true))), on(None, Some((true, false))), on(None, None)], [Some(true), Some(false), None]);
        assert_eq!([on(Some(2), Some((true, false))), on(Some(1), Some((true, true))), on(Some(2), None)], [Some(true), Some(false), Some(true)], "waits for the restart");
        assert_eq!(on(Some(2), Some((false, false))), None, "a card without it");
    }
    /// Only the profile that the board can run is something to gain.
    #[test]
    fn the_board_may_hold_the_memory() {
        let mut s = pc();
        s.cpu = "Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz".into();
        for (board, now, want) in [("PRIME B460M-A", 2666, Is::Good), ("PRIME B460M-A", 2133, Is::Could), ("PRIME Z490-A", 2666, Is::Could)] {
            s.facts.firmware.board = board.into();
            s.facts.firmware.modules[0].running = Some(now);
            assert_eq!(s.is(Id::Memory), want, "{board} {now}");
        }
    }
    #[test]
    fn says_what_held_the_game_back() {
        let s = |gpu: f32, core: f32, held: &[&'static str]| Snapshot { cores: vec![20.0, core], cpu_load: Some(30.0), ram_total: 100, ram_used: 50, gpus: vec![Gpu { load: Some(gpu), vram_used: Some(5), vram_total: Some(8), temp: Some(70.0), held: Some(held.into()), ..Default::default() }], ..Default::default() };
        let round = |l: &[(Snapshot, u32)]| {
            let mut r = Round::default();
            l.iter().for_each(|(s, n)| (0..*n).for_each(|_| r.add(s, 1)));
            r
        };
        assert_eq!(round(&[(s(98.0, 40.0, &["swPowerCap"]), 80), (s(60.0, 95.0, &[]), 20)]).verdict(), Limit::Card);
        assert_eq!(round(&[(s(60.0, 95.0, &[]), 80), (s(98.0, 50.0, &[]), 20)]).verdict(), Limit::Processor);
        assert_eq!(round(&[(s(50.0, 40.0, &[]), 100)]).verdict(), Limit::Nothing);
        let r = round(&[(s(98.0, 40.0, &["swThermal"]), 30), (s(98.0, 40.0, &["swPowerCap"]), 70)]);
        assert!(r.verdict() == Limit::Heat && r.power == 70 && r.secs == 100 && r.hottest == Some(70.0));
        assert_eq!(round(&[(Snapshot::default(), 5)]).secs, 0, "without a card that tells, there is nothing to say");
        // the same game, read every three seconds
        let mut slow = Round::default();
        (0..10).for_each(|_| slow.add(&s(98.0, 40.0, &["swThermal"]), 3));
        assert_eq!(slow, round(&[(s(98.0, 40.0, &["swThermal"]), 30)]));
    }
    #[test]
    fn a_processor_at_work_is_not_a_hot_one() {
        let at = |temp, limit| {
            let mut r = Round::default();
            let a = dh_core::sensors::lhm::Advanced { cpu_limit: Some(limit), ..Default::default() };
            r.add(&Snapshot { cpu_temp: Some(temp), advanced: Some(std::sync::Arc::new(a)), gpus: vec![Gpu { load: Some(99.0), ..Default::default() }], ..Default::default() }, 100);
            r.verdict()
        };
        assert_eq!((at(96.0, 100.0), at(100.0, 100.0)), (Limit::Card, Limit::Heat));
        assert!(["DarkHubDesk", "DarkHubFiles", "darkhub", "Spotify", "explorer"].iter().all(|n| !plays(n)) && plays("cs2"));
    }
    #[test]
    fn seconds_between_readings_add_up() {
        let t = Instant::now();
        let mut last = t;
        let l = [250, 500, 1500, 4530, 9550, 3_609_550].map(|ms| seconds(&mut last, t + Duration::from_millis(ms)));
        assert_eq!(l, [0, 1, 1, 3, 5, 5], "quick ones wait for the next, and sleep is not play");
    }
    /// This PC, only read.
    #[test]
    fn reads_this_pc() {
        let t = Instant::now();
        let s = scan();
        println!("{:?} {:#?} memory {:?}\n{:?}", t.elapsed(), Scan { facts: Default::default(), ..s.clone() }, s.memory(), ALL.map(|i| (i, s.is(i))));
        assert!(!s.cpu.is_empty() && s.build > 10000);
        println!("{:?}", game_in_front().map(|n| n.len()));
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_fps_turns_on_and_goes_back() {
        dh_core::sys::only_in_vm();
        let e = dh_optimizer::engine::engine();
        let plans = || win::tool("powercfg.exe", &["/list"]).unwrap_or_default();
        win::tool("reg.exe", &["add", r"HKCU\Software\Microsoft\GameBar", "/v", GAME_MODE, "/t", "REG_DWORD", "/d", "0", "/f"]).unwrap();
        win::tool("reg.exe", &["add", r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences", "/v", GAMES_IN_WINDOWS, "/t", "REG_SZ", "/d", "AutoHDREnable=1;SwapEffectUpgradeEnable=0;", "/f"]).unwrap();
        let (was, had) = (scan(), plans());
        println!("{:?} {:?}", was.fixable(), global());
        assert!(was.fixable().contains(&Id::GameMode) && was.fixable().contains(&Id::Windowed));
        for i in was.fixable() {
            println!("{i:?} {:?}", fix(e, i));
        }
        let now = scan();
        println!("{:?} {:?}", now.fixable(), global());
        assert!(now.fixable().is_empty() && global().contains("AutoHDREnable=1") && global().contains("SwapEffectUpgradeEnable=1"));
        for id in ["fps:windowed", "fps:gamemode", "group:hags", "optimizer:powerPlanBalanced"] {
            println!("{id} {:?}", e.undo(id).map(drop));
        }
        assert_eq!((scan().fixable(), global()), (was.fixable(), "AutoHDREnable=1;SwapEffectUpgradeEnable=0;".to_string()));
        assert_eq!(plans(), had);
    }
    #[test]
    #[ignore = "restarts the PC: only in the test VM"]
    fn vm_restarts_into_the_firmware() {
        dh_core::sys::only_in_vm();
        println!("uefi {} {:?}", uefi(), restart_to_firmware());
    }
}
