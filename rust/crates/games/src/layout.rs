//! What the overlay can show, the layouts made of it (the same JSON of the Electron editor) and how they are drawn.
use crate::css::{self, Area, At, Part, Sheet, Text, Tone};
use crate::frames::{Session, Stats, Trace};
use crate::power::Power;
use base64::Engine as _;
use dh_core::i18n::{I18n, Lang};
use dh_core::sensors::{Gpu, Snapshot};
use dh_core::theme::{P, part};
use eframe::egui::{self, Color32, FontId, Galley, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, emath::GuiRounding, epaint::PathStroke, pos2, text::LayoutJob, text::TextFormat, vec2};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::sync::{Arc, LazyLock};

// ------------------------------------------------------------------- numbers
/// NVIDIA's own readings that the sensor list does not have.
#[derive(Clone, Default, Debug)]
pub struct Nv {
    pub pcie: Option<(u32, u32)>,
    pub encoder: Option<f64>,
    pub decoder: Option<f64>,
    pub limits: Option<Vec<&'static str>>,
    pub joules: Option<f64>,
}
/// Everything a layout can draw at one moment.
#[derive(Clone, Default)]
pub struct Now {
    pub frames: Option<Stats>,
    pub trace: Trace,
    /// The frame time that DarkPacer holds now (ms).
    pub target: Option<f32>,
    pub session: Session,
    pub snap: Arc<Snapshot>,
    pub nv: Nv,
    /// Memory transfers per second (MT/s), from the firmware tables.
    pub ram_rate: Option<f64>,
    pub power: Power,
    /// The last minute of fps, gpu, cpu, gpu temperature, cpu temperature: a value a second, not a number where nothing was read.
    pub history: [Vec<f32>; 5],
    pub clock: String,
}
pub enum Val {
    N(f64),
    S(String),
}

pub struct Metric {
    pub id: String,
    /// Of its name in the translations.
    pub key: String,
    pub group: &'static str,
    pub unit: &'static str,
    pub digits: usize,
    /// Warn and bad; bad under warn means lower is worse.
    pub tone: Option<(f64, f64)>,
    /// Computed or estimated, not read: marked with "*".
    pub star: bool,
    pub prefix: &'static str,
}
pub static METRICS: LazyLock<Vec<Metric>> = LazyLock::new(|| {
    let mut l = vec![];
    let mut add = |group: &'static str, items: &[(&str, &'static str, usize)]| l.extend(items.iter().map(|(id, unit, digits)| Metric { id: id.to_string(), key: format!("ovle.m.{id}"), group, unit, digits: *digits, tone: None, star: false, prefix: "" }));
    add("fps", &[("fps", "FPS", 0), ("frametime", "ms", 1), ("low1", "", 0), ("low01", "", 0), ("maxFrame", "ms", 1), ("latency", "ms", 1), ("gpuBusy", "ms", 1), ("bound", "", 0), ("renderLatency", "ms", 1), ("presentMode", "", 0)]);
    add("gpu", &[("gpu.load", "%", 0), ("gpu.temp", "°C", 0), ("gpu.hotspot", "°C", 0), ("gpu.memJunction", "°C", 0), ("gpu.clock", "MHz", 0), ("gpu.memClock", "MHz", 0), ("gpu.power", "W", 0), ("gpu.powerPct", "%", 0), ("gpu.voltage", "V", 3), ("gpu.fanRpm", "RPM", 0), ("gpu.fanPct", "%", 0), ("gpu.vram", "GB", 2), ("gpu.vramTotal", "GB", 0), ("gpu.vramPct", "%", 0), ("gpu.memCtrl", "%", 0), ("gpu.name", "", 0), ("gpu.bus", "%", 0), ("gpu.videoEngine", "%", 0), ("gpu.encoder", "%", 0), ("gpu.decoder", "%", 0), ("gpu.pcie", "", 0), ("gpu.pcieRx", "MB/s", 0), ("gpu.pcieTx", "MB/s", 0), ("gpu.d3dShared", "MB", 0), ("gpu.powerLimit", "W", 0), ("gpu.energy", "kJ", 2), ("gpu.throttle", "", 0)]);
    add("cpu", &[("cpu.load", "%", 0), ("cpu.temp", "°C", 0), ("cpu.clock", "MHz", 0), ("cpu.clockMax", "MHz", 0), ("cpu.power", "W", 0), ("cpu.vcore", "V", 3), ("cpu.loadMax", "%", 0), ("cpu.name", "", 0)]);
    add("ram", &[("ram.used", "GB", 1), ("ram.total", "GB", 0), ("ram.load", "%", 0), ("ram.rate", "MT/s", 0), ("ram.base", "MHz", 0)]);
    add("session", &[("session.time", "", 0), ("session.avgFps", "", 1), ("session.minFps", "", 0), ("session.maxFps", "", 0), ("session.low1", "", 0), ("session.low01", "", 0), ("session.worst", "ms", 1), ("session.stdDev", "ms", 2), ("session.stutters", "", 0), ("session.frames", "", 0), ("session.renderMin", "ms", 1), ("session.renderAvg", "ms", 1), ("session.renderMax", "ms", 1)]);
    add("power", &[("pwr.fpsPerWatt", "FPS/W", 2), ("pwr.fpsPerWattAvg", "FPS/W", 2), ("pwr.jpf", "J", 2), ("pwr.jpfAvg", "J", 2), ("psu.load", "%", 0), ("psu.eff", "%", 0), ("psu.dc", "W", 0), ("psu.ac", "W", 0)]);
    for s in ["gpu", "cpuGpu", "withExtra"] {
        for (k, unit, digits, prefix) in [("hour", "", 2, "R$ "), ("day", "", 2, "R$ "), ("month", "", 2, "R$ "), ("year", "", 2, "R$ "), ("kwhDay", "kWh", 1, ""), ("kwhMonth", "kWh", 1, "")] {
            l.push(Metric { id: format!("cost.{s}.{k}"), key: format!("ovle.m.cost.{s}.{k}"), group: "cost", unit, digits, tone: None, star: true, prefix });
        }
    }
    l.push(Metric { id: "clock".into(), key: "ovle.m.clock".into(), group: "other", unit: "", digits: 0, tone: None, star: false, prefix: "" });
    for m in &mut l {
        m.tone = match m.id.as_str() {
            "fps" | "low1" => Some((50.0, 30.0)),
            "low01" => Some((40.0, 25.0)),
            "gpu.temp" => Some((80.0, 88.0)),
            "gpu.hotspot" | "gpu.memJunction" => Some((95.0, 105.0)),
            "gpu.vramPct" | "ram.load" => Some((85.0, 95.0)),
            "cpu.temp" => Some((80.0, 90.0)),
            "cpu.loadMax" => Some((90.0, 98.0)),
            "psu.load" => Some((80.0, 95.0)),
            _ => None,
        };
        m.star |= m.group == "power" || matches!(m.id.as_str(), "gpu.energy" | "ram.rate" | "ram.base");
    }
    l
});
pub fn metric(id: &str) -> Option<&'static Metric> {
    METRICS.iter().find(|m| m.id == id)
}

/// A value of the advanced sensors by its name there.
fn lhm(n: &Now, hw: impl Fn(&str, &str) -> bool, kind: &str, names: &[&str]) -> Option<f64> {
    let a = n.snap.advanced.as_ref()?;
    let h = a.all.iter().find(|h| hw(&h.kind, &h.name))?;
    names.iter().find_map(|n| h.sensors.iter().find(|s| s.kind == kind && s.name == *n)).map(|s| f64::from(s.value))
}
fn vcore(n: &Now) -> Option<f64> {
    let v = lhm(n, |k, _| k == "Cpu", "Voltage", &["Core (SVI2 TFN)", "CPU Core", "Vcore", "Core (SVI3 TFN)"]).filter(|v| *v > 0.0);
    // 1.55 V is how AMD boards say "not read"
    v.filter(|v| (v - 1.55).abs() > 1e-4)
}
const GB: f64 = 1_073_741_824.0;

/// None: this PC does not say. Temperatures, clocks and watts of zero are "not read" too.
pub fn read(id: &str, n: &Now) -> Option<Val> {
    let g: Option<&Gpu> = n.snap.main_gpu();
    let f = n.frames.as_ref();
    let some = |v: Option<f32>| v.map(f64::from).filter(|v| *v > 0.0);
    let card = |kind: &str, names: &[&str]| g.and_then(|g| lhm(n, |k, name| k.starts_with("Gpu") && (name.contains(&g.name) || g.name.contains(name)), kind, names));
    let gb = |b: u64| b as f64 / GB;
    let p = &n.power;
    let s = &n.session;
    let text = |s: String| (!s.is_empty()).then_some(Val::S(s));
    if let Some((which, per)) = id.strip_prefix("cost.").and_then(|r| r.split_once('.')) {
        let c = match which {
            "gpu" => p.cost_gpu,
            "cpuGpu" => p.cost_both,
            _ => p.cost_all,
        }?;
        return Some(Val::N(match per {
            "hour" => c.hour,
            "day" => c.day,
            "month" => c.month(),
            "year" => c.year(),
            "kwhDay" => c.kwh_day,
            _ => c.kwh_day * 30.0,
        }));
    }
    let v = match id {
        "fps" => f?.fps,
        "frametime" => f?.ms,
        "low1" => f?.low1,
        "low01" => f?.low01,
        "maxFrame" => f?.max,
        "latency" => f?.latency?,
        "gpuBusy" => f?.gpu?,
        "renderLatency" => f?.render?,
        // the card works almost the whole frame: it is the limit
        "bound" => return Some(Val::S(if f?.gpu.filter(|x| *x > 0.0)? / f?.ms >= 0.9 { "GPU" } else { "CPU" }.into())),
        "presentMode" => return text(f?.mode.clone()),
        "gpu.load" => g?.load?.into(),
        "gpu.temp" => some(g?.temp)?,
        "gpu.hotspot" => some(g?.hotspot)?,
        "gpu.memJunction" => some(g?.mem_temp)?,
        "gpu.clock" => some(g?.clock)?,
        "gpu.memClock" => some(g?.mem_clock)?,
        "gpu.power" => some(g?.power)?,
        "gpu.powerLimit" => some(g?.power_limit)?,
        "gpu.powerPct" => some(g?.power)? / some(g?.power_limit)? * 100.0,
        "gpu.voltage" => card("Voltage", &["GPU Core Voltage", "GPU Core"]).filter(|v| *v > 0.0)?,
        "gpu.fanRpm" => g?.fan_rpm?.into(),
        "gpu.fanPct" => g?.fan?.into(),
        "gpu.vram" => gb(g?.vram_used?),
        "gpu.vramTotal" => gb(g?.vram_total.filter(|b| *b > 0)?),
        "gpu.vramPct" => g?.vram_used? as f64 / g?.vram_total.filter(|b| *b > 0)? as f64 * 100.0,
        "gpu.memCtrl" => card("Load", &["GPU Memory Controller"])?,
        "gpu.bus" => card("Load", &["GPU Bus"])?,
        "gpu.videoEngine" => card("Load", &["GPU Video Engine"])?,
        "gpu.encoder" => n.nv.encoder?,
        "gpu.decoder" => n.nv.decoder?,
        "gpu.pcie" => return n.nv.pcie.map(|(g, w)| Val::S(format!("{g}.0 x{w}"))),
        "gpu.pcieRx" => card("Throughput", &["GPU PCIe Rx"])? / 1_048_576.0,
        "gpu.pcieTx" => card("Throughput", &["GPU PCIe Tx"])? / 1_048_576.0,
        "gpu.d3dShared" => card("SmallData", &["D3D Shared Memory Used"])?,
        "gpu.energy" => p.gpu_joules? / 1000.0,
        "gpu.throttle" => return n.nv.limits.as_ref().map(|l| Val::S(if l.is_empty() { "-".into() } else { l.join(" · ") })),
        "gpu.name" => return text(g?.name.clone()),
        "cpu.load" => n.snap.cpu_load?.into(),
        "cpu.temp" => some(n.snap.cpu_temp)?,
        "cpu.clockMax" => some(n.snap.cpu_clock_max.or(n.snap.cpu_clock))?,
        "cpu.clock" => match n.snap.advanced.as_ref().map(|a| &a.core_clocks).filter(|c| !c.is_empty()) {
            Some(c) => c.iter().map(|c| f64::from(c.1)).sum::<f64>() / c.len() as f64,
            None => some(n.snap.cpu_clock)?,
        },
        "cpu.power" => some(n.snap.cpu_power)?,
        "cpu.vcore" => vcore(n)?,
        "cpu.loadMax" => n.snap.cores.iter().copied().reduce(f32::max)?.into(),
        "cpu.name" => return text(n.snap.cpu_name.clone()),
        "ram.used" => gb(Some(n.snap.ram_used).filter(|b| *b > 0)?),
        "ram.total" => gb(Some(n.snap.ram_total).filter(|b| *b > 0)?),
        "ram.load" => n.snap.ram_pct()?.into(),
        "ram.rate" => n.ram_rate?,
        "ram.base" => n.ram_rate? / 2.0,
        "clock" => return text(n.clock.clone()),
        "pwr.fpsPerWatt" => p.fps_watt?,
        "pwr.fpsPerWattAvg" => p.fps_watt_avg?,
        "pwr.jpf" => 1.0 / p.fps_watt.filter(|v| *v > 0.0)?,
        "pwr.jpfAvg" => 1.0 / p.fps_watt_avg.filter(|v| *v > 0.0)?,
        "psu.load" => p.load?,
        "psu.eff" => p.efficiency?,
        "psu.dc" => p.dc?,
        "psu.ac" => p.ac?,
        _ if s.frames == 0 => return None,
        "session.time" => return Some(Val::S(format!("{}:{:02}", s.seconds() as u64 / 60, s.seconds() as u64 % 60))),
        "session.avgFps" => s.fps()?,
        "session.minFps" => s.min?,
        "session.maxFps" => s.max?,
        "session.low1" => s.low(1.0)?,
        "session.low01" => s.low(0.1)?,
        "session.worst" => s.worst,
        "session.stdDev" => s.deviation()?,
        "session.stutters" => s.stutters.into(),
        "session.frames" => s.frames as f64,
        "session.renderMin" => s.render()?.0,
        "session.renderAvg" => s.render()?.1,
        "session.renderMax" => s.render()?.2,
        _ => return None,
    };
    v.is_finite().then_some(Val::N(v))
}

/// Lines a graph can have: name, smallest top of the scale, bottom, fixed top.
pub const SERIES: [(&str, f32, f32); 6] = [("frametime", 16.7, 0.0), ("fps", 60.0, 0.0), ("gpu.load", 100.0, 0.0), ("cpu.load", 100.0, 0.0), ("gpu.temp", 100.0, 30.0), ("cpu.temp", 100.0, 30.0)];
fn past<'a>(id: &str, n: &'a Now) -> &'a [f32] {
    match id {
        "fps" => &n.history[0],
        "gpu.load" => &n.history[1],
        "cpu.load" => &n.history[2],
        "gpu.temp" => &n.history[3],
        _ => &n.history[4],
    }
}

// --------------------------------------------------------------------- model
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Item {
    pub metric: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimals: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bad: Option<f64>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Line {
    pub source: String,
    pub color: String,
}
/// One block. Which fields count depends on `kind`; the others keep their default and are not written.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Widget {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "is_default")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub label: String,
    #[serde(skip_serializing_if = "is_default")]
    pub label_color: String,
    #[serde(skip_serializing_if = "is_default")]
    pub items: Vec<Item>,
    #[serde(skip_serializing_if = "is_default")]
    pub metric: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimals: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bad: Option<f64>,
    #[serde(skip_serializing_if = "is_default")]
    pub title: String,
    #[serde(skip_serializing_if = "is_default")]
    pub series: Vec<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bad_color: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<f32>,
    #[serde(skip_serializing_if = "is_default")]
    pub text: String,
    /// One of `ICONS` before the name.
    #[serde(skip_serializing_if = "is_default")]
    pub icon: String,
    /// The reading that a line of values shows as a level.
    #[serde(skip_serializing_if = "is_default")]
    pub meter: String,
    /// The name over the number.
    #[serde(skip_serializing_if = "is_default")]
    pub stack: bool,
    /// Red points where the game stuttered.
    #[serde(skip_serializing_if = "is_default")]
    pub marks: bool,
    /// CSS by property name (`fontSize`); `css` draws the same part of it as of the layout's own.
    #[serde(skip_serializing_if = "is_default")]
    pub style: serde_json::Map<String, serde_json::Value>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Theme {
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: f32,
    pub color: String,
    pub label_color: String,
    pub unit_color: String,
    pub good: String,
    pub warn: String,
    pub bad: String,
    pub background: String,
    pub background_opacity: f32,
    pub border: String,
    pub radius: f32,
    pub padding: f32,
    pub gap: f32,
    pub direction: String,
    pub text_shadow: bool,
    /// Empty: a box with round corners. "cut", "pill" and "notch" are DarkHub's own.
    #[serde(skip_serializing_if = "is_default")]
    pub shape: String,
    /// What the edge of those shapes is lit with.
    #[serde(skip_serializing_if = "is_default")]
    pub light: String,
}
impl Default for Theme {
    fn default() -> Self {
        let s = |s: &str| s.to_string();
        Self { font_family: s(r#""Cascadia Mono", Consolas, "Segoe UI", monospace"#), font_size: 13.0, font_weight: 600.0, color: s("#fafafa"), label_color: s("#a1a1aa"), unit_color: s("#a1a1aa"), good: s("#4ade80"), warn: s("#fbbf24"), bad: s("#f87171"), background: s("#09090b"), background_opacity: 0.72, border: s(""), radius: 6.0, padding: 8.0, gap: 2.0, direction: s("column"), text_shadow: true, shape: s(""), light: s("") }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Layout {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub anchor: String,
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale: f32,
    pub opacity: f32,
    pub theme: Theme,
    pub widgets: Vec<Widget>,
    /// Free CSS, over the theme and the blocks. `css` says which part of it is drawn.
    #[serde(skip_serializing_if = "is_default")]
    pub css: String,
}
impl Default for Layout {
    fn default() -> Self {
        Self { version: 1, id: String::new(), name: "Meu overlay".into(), anchor: "tl".into(), offset_x: 0.0, offset_y: 0.0, scale: 1.0, opacity: 1.0, theme: Theme::default(), widgets: vec![], css: String::new() }
    }
}
pub const KINDS: [&str; 9] = ["metrics", "value", "graph", "dials", "bars", "stats", "text", "separator", "spacer"];
pub const SHAPES: [&str; 4] = ["", "cut", "pill", "notch"];
/// The ones a line may have: a shared code names them, it brings none.
pub const ICONS: [&str; 10] = ["Gpu", "Cpu", "MemoryStick", "HardDrive", "Gauge", "Thermometer", "Zap", "Fan", "Clock", "Activity"];
fn icon_name(s: &str) -> Option<&'static str> {
    ICONS.into_iter().find(|i| *i == s)
}
/// The parts of the PC in a block of rings: id, name, load, what goes under it, icon.
pub const PARTS: [(&str, &str, &str, [&str; 2], &str); 4] = [("gpu", "GPU", "gpu.load", ["gpu.temp", "gpu.power"], "Gpu"), ("vram", "VRAM", "gpu.vramPct", ["gpu.vram", ""], "Gpu"), ("cpu", "CPU", "cpu.load", ["cpu.temp", "cpu.power"], "Cpu"), ("ram", "RAM", "ram.load", ["ram.used", ""], "MemoryStick")];
fn tint(id: &str) -> Color32 {
    match id {
        "cpu" => part::cpu(),
        "ram" => part::ram(),
        _ => part::gpu(),
    }
}
pub const CORNERS: [&str; 8] = ["tl", "tc", "tr", "ml", "mr", "bl", "bc", "br"];

pub fn new_id(kind: &str) -> String {
    let mut b = [0; 4];
    let _ = getrandom::fill(&mut b);
    format!("{kind}{:08x}", u32::from_le_bytes(b))
}
fn cut(s: &mut String, max: usize) {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
}
fn limit(v: &mut f32, lo: f32, hi: f32, or: f32) {
    *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
}
fn opt(v: &mut Option<f32>, lo: f32, hi: f32) {
    *v = v.filter(|x| x.is_finite()).map(|x| x.clamp(lo, hi));
}
/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()` and a few names.
pub fn color(s: &str) -> Option<Color32> {
    let s = s.trim().to_lowercase();
    if s.starts_with('#') {
        return Color32::from_hex(&s).ok();
    }
    if let Some(l) = s.strip_prefix("rgba(").or(s.strip_prefix("rgb(")).and_then(|r| r.strip_suffix(')')) {
        let v: Vec<f32> = l.split([',', ' ', '/']).filter(|x| !x.is_empty()).map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let c = |i: usize| v[i].clamp(0.0, 255.0) as u8;
        return (3..=4).contains(&v.len()).then(|| Color32::from_rgba_unmultiplied(c(0), c(1), c(2), (v.get(3).unwrap_or(&1.0).clamp(0.0, 1.0) * 255.0) as u8));
    }
    Some(match s.as_str() {
        "white" => Color32::WHITE,
        "black" => Color32::BLACK,
        "red" => Color32::RED,
        "green" => Color32::from_rgb(0, 128, 0),
        "lime" => Color32::GREEN,
        "blue" => Color32::BLUE,
        "yellow" => Color32::YELLOW,
        "orange" => Color32::ORANGE,
        "cyan" => Color32::CYAN,
        "magenta" => Color32::MAGENTA,
        "transparent" => Color32::TRANSPARENT,
        _ => return None,
    })
}
impl Item {
    fn check(&mut self) {
        if metric(&self.metric).is_none() && !self.metric.starts_with("rail.") {
            self.metric = "fps".into();
        }
        opt(&mut self.decimals, 0.0, 3.0);
        opt(&mut self.size, 6.0, 160.0);
        self.unit.iter_mut().for_each(|s| cut(s, 12));
        self.prefix.iter_mut().for_each(|s| cut(s, 16));
    }
}
impl Widget {
    pub fn new(kind: &str) -> Self {
        let mut w = Self { id: new_id(kind), kind: kind.into(), ..Default::default() };
        match kind {
            "metrics" => w.items = vec![Item { metric: "fps".into(), ..Default::default() }],
            "value" => w.metric = "fps".into(),
            "stats" => w.keys = ["session.avgFps", "session.low1", "session.worst"].map(String::from).to_vec(),
            "text" => w.text = "DarkHub".into(),
            "dials" => w.keys = PARTS.map(|p| p.0.into()).to_vec(),
            _ => {}
        }
        w.check();
        w
    }
    fn check(&mut self) -> bool {
        if !KINDS.contains(&self.kind.as_str()) {
            return false;
        }
        if self.id.is_empty() || self.id.len() > 32 || !self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            self.id = new_id(&self.kind);
        }
        for s in [&mut self.label, &mut self.title] {
            cut(s, 30);
        }
        cut(&mut self.text, 120);
        self.items.truncate(12);
        self.items.iter_mut().for_each(Item::check);
        let dials = self.kind == "dials";
        self.keys.retain(|k| if dials { PARTS.iter().any(|p| p.0 == k) } else { metric(k).is_some() });
        if icon_name(&self.icon).is_none() {
            self.icon.clear();
        }
        if !metric(&self.meter).is_some_and(|m| matches!(m.unit, "%" | "°C")) {
            self.meter.clear();
        }
        self.keys.truncate(24);
        self.series.retain(|s| SERIES.iter().any(|x| x.0 == s.source));
        self.series.truncate(4);
        opt(&mut self.height, 1.0, 200.0);
        opt(&mut self.width, 0.0, 1200.0);
        opt(&mut self.line_width, 0.5, 6.0);
        opt(&mut self.columns, 1.0, 4.0);
        opt(&mut self.size, 6.0, 160.0);
        if self.kind == "value" {
            let mut i = self.item();
            i.check();
            self.set_item(i);
        }
        if self.kind == "graph" && self.series.is_empty() {
            self.series.push(Line { source: "frametime".into(), color: "#fbbf24".into() });
        }
        true
    }
    pub fn set_item(&mut self, i: Item) {
        (self.metric, self.decimals, self.unit, self.prefix, self.color, self.size, self.warn, self.bad) = (i.metric, i.decimals, i.unit, i.prefix, i.color, i.size, i.warn, i.bad);
    }
    /// The value of a big-number block.
    pub fn item(&self) -> Item {
        Item { metric: self.metric.clone(), decimals: self.decimals, unit: self.unit.clone(), prefix: self.prefix.clone(), color: self.color.clone(), size: self.size, warn: self.warn, bad: self.bad }
    }
}
impl Layout {
    pub fn checked(mut self) -> Self {
        self.version = 1;
        if self.id.is_empty() || self.id.len() > 32 {
            self.id = new_id("layout");
        }
        cut(&mut self.name, 40);
        if self.name.trim().is_empty() {
            self.name = "Meu overlay".into();
        }
        if !CORNERS.contains(&self.anchor.as_str()) {
            self.anchor = "tl".into();
        }
        limit(&mut self.offset_x, -4000.0, 4000.0, 0.0);
        limit(&mut self.offset_y, -4000.0, 4000.0, 0.0);
        limit(&mut self.scale, 0.4, 4.0, 1.0);
        limit(&mut self.opacity, 0.1, 1.0, 1.0);
        let (t, d) = (&mut self.theme, Theme::default());
        limit(&mut t.font_size, 6.0, 64.0, d.font_size);
        limit(&mut t.font_weight, 100.0, 900.0, d.font_weight);
        limit(&mut t.background_opacity, 0.0, 1.0, d.background_opacity);
        limit(&mut t.radius, 0.0, 60.0, d.radius);
        limit(&mut t.padding, 0.0, 60.0, d.padding);
        limit(&mut t.gap, 0.0, 40.0, d.gap);
        if t.direction != "row" {
            t.direction = d.direction;
        }
        if !SHAPES.contains(&t.shape.as_str()) {
            t.shape.clear();
        }
        for (c, d) in [(&mut t.color, d.color), (&mut t.label_color, d.label_color), (&mut t.unit_color, d.unit_color), (&mut t.good, d.good), (&mut t.warn, d.warn), (&mut t.bad, d.bad), (&mut t.background, d.background)] {
            if color(c).is_none() {
                *c = d;
            }
        }
        self.widgets.truncate(60);
        self.widgets.retain_mut(Widget::check);
        cut(&mut self.css, 20_000);
        self
    }
    /// Without some of its blocks, and without the lines and spaces that then separate nothing. One that would be empty
    /// stays whole.
    pub fn without(mut self, ids: &[String]) -> Self {
        let line = |w: &Widget| matches!(w.kind.as_str(), "separator" | "spacer");
        if self.widgets.iter().all(|w| line(w) || ids.contains(&w.id)) {
            return self;
        }
        let mut last = true;
        self.widgets.retain(|w| !ids.contains(&w.id) && !(std::mem::replace(&mut last, line(w)) && line(w)));
        if last {
            self.widgets.pop();
        }
        self
    }
    /// The code people share: the same of the Electron edition.
    pub fn code(&self) -> String {
        format!("dhovl1:{}", base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(self).unwrap_or_default()))
    }
    /// A share code or plain JSON.
    pub fn from_code(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() > 1 << 20 {
            return None;
        }
        let json = match s.strip_prefix("dhovl1:") {
            Some(b) => base64::engine::general_purpose::STANDARD.decode(b.trim()).ok()?,
            None => s.as_bytes().to_vec(),
        };
        serde_json::from_slice::<serde_json::Value>(&json).ok().filter(|v| v["widgets"].is_array())?;
        let mut l = serde_json::from_slice::<Self>(&json).ok()?;
        l.id = new_id("layout"); // never replaces one of the user's
        Some(l.checked())
    }
}

/// The ones DarkHub brings: id, Portuguese, English.
pub const READY: [(&str, &str, &str); 6] = [("dh-compact", "Compacto", "Compact"), ("dh-pill", "Pílula", "Pill"), ("dh-bar", "Barra", "Bar"), ("dh-smooth", "Fluidez", "Smoothness"), ("dh-full", "Completo", "Complete"), ("dh-stream", "Transmissão", "Broadcast")];
/// A layout of DarkHub, or a classic of earlier versions. A block has the same id in all of them.
pub fn ready(id: &str) -> Layout {
    use serde_json::{Value, json};
    let hex = |c: Color32| c.to_hex()[..7].to_string();
    let (cream, gpu, cpu, ram) = (hex(P.corona), hex(part::gpu()), hex(part::cpu()), hex(part::ram()));
    let line = |id: &str, label: &str, color: &str, icon: &str, meter: &str, items: &[&str]| json!({ "id": id, "type": "metrics", "label": label, "labelColor": color, "icon": icon, "meter": meter, "items": items.iter().map(|i| json!({ "metric": i })).collect::<Vec<_>>() });
    let fps = |size: u32, more: Value| json!({ "id": "fps", "type": "value", "metric": "fps", "size": size, "label": "FPS", "color": cream, "items": more });
    let low = |id: &str, name: &str| json!({ "metric": id, "prefix": name, "color": "#f7f7f5" });
    let graph = |height: u32| json!({ "id": "graph", "type": "graph", "series": [{ "source": "frametime", "color": cream }], "height": height, "fill": true, "grid": false, "info": false });
    let with = |mut v: Value, more: Value| {
        v.as_object_mut().zip(more.as_object()).into_iter().for_each(|(v, m)| v.extend(m.clone()));
        v
    };
    let stack = |id: &str, metric: &str, label: &str, color: &str| json!({ "id": id, "type": "value", "metric": metric, "size": 34, "label": label, "labelColor": color, "stack": true, "color": "#ffffff" });
    let (theme, own) = match id {
        "dh-compact" => (json!({ "backgroundOpacity": 0.8, "padding": 12, "gap": 3 }), json!({ "anchor": "tl", "widgets": [
            fps(34, json!([{ "metric": "frametime" }])),
            graph(28),
            { "id": "space", "type": "spacer", "height": 2 },
            line("gpu", "GPU", &gpu, "Gpu", "gpu.load", &["gpu.load", "gpu.temp"]),
            line("cpu", "CPU", &cpu, "Cpu", "cpu.load", &["cpu.load", "cpu.temp"]),
            line("ram", "RAM", &ram, "MemoryStick", "ram.load", &["ram.load", "ram.used"]),
        ] })),
        "dh-pill" => (json!({ "direction": "row", "shape": "pill", "backgroundOpacity": 0.84, "gap": 1 }), json!({ "anchor": "tr", "css": "#box.custom { padding: 4px 18px }", "widgets": [
            fps(24, json!([])),
            { "id": "bar1", "type": "separator" },
            { "id": "low", "type": "metrics", "items": [low("low1", "1%")] },
        ] })),
        "dh-bar" => (json!({ "direction": "row", "shape": "notch", "backgroundOpacity": 0.84, "gap": 0.75 }), json!({ "anchor": "tc", "css": "#box.custom { padding: 5px 30px 6px }", "widgets": [
            fps(22, json!([])),
            { "id": "low", "type": "metrics", "items": [low("low1", "1%")] },
            with(graph(20), json!({ "width": 110 })),
            { "id": "bar1", "type": "separator" },
            line("gpu", "GPU", &gpu, "Gpu", "", &["gpu.load", "gpu.temp", "gpu.power"]),
            { "id": "bar2", "type": "separator" },
            line("cpu", "CPU", &cpu, "Cpu", "", &["cpu.load", "cpu.temp"]),
            { "id": "bar3", "type": "separator" },
            line("ram", "RAM", &ram, "MemoryStick", "", &["ram.used"]),
            { "id": "bar4", "type": "separator" },
            { "id": "clock", "type": "value", "metric": "clock", "size": 13 },
        ] })),
        "dh-smooth" => (json!({ "backgroundOpacity": 0.82, "padding": 14, "gap": 5 }), json!({ "anchor": "tr", "widgets": [
            { "id": "ms", "type": "value", "metric": "frametime", "size": 32, "label": "ms", "color": cream, "items": [{ "metric": "fps", "size": 17, "color": "#f7f7f5" }] },
            with(graph(84), json!({ "width": 300, "lineWidth": 2, "marks": true })),
            { "id": "session", "type": "stats", "columns": 2, "keys": ["low1", "low01", "session.stutters", "latency"] },
        ] })),
        "dh-full" => (json!({ "backgroundOpacity": 0.84, "padding": 14, "gap": 5 }), json!({ "anchor": "tl", "widgets": [
            fps(42, json!([low("low1", "1%"), low("low01", "0.1%")])),
            with(graph(46), json!({ "marks": true })),
            { "id": "space", "type": "spacer", "height": 3 },
            { "id": "dials", "type": "dials", "keys": ["gpu", "vram", "cpu", "ram"], "size": 56 },
            { "id": "bar1", "type": "separator" },
            { "id": "session", "type": "stats", "columns": 2, "keys": ["session.time", "session.avgFps", "session.stutters", "session.worst"] },
        ] })),
        "dh-stream" => (json!({ "direction": "row", "shape": "", "border": "", "backgroundOpacity": 0, "color": "#ffffff", "unitColor": "#ffffff", "fontSize": 13, "padding": 6, "gap": 3 }), json!({ "anchor": "bl", "css": "#box.custom { text-shadow: 0 0 8px #000000 }", "widgets": [
            with(stack("fps", "fps", "FPS", &cream), json!({ "color": cream })),
            stack("low", "low1", "1% LOW", "#ffffff"),
            with(stack("gpu", "gpu.temp", "GPU", &gpu), json!({ "unit": "°C" })),
            with(stack("cpu", "cpu.temp", "CPU", &cpu), json!({ "unit": "°C" })),
        ] })),
        _ => {
            let mut l = preset(id);
            l.id = id.into();
            l.widgets.iter_mut().enumerate().for_each(|(i, w)| w.id = format!("w{i}"));
            return l;
        }
    };
    let common = json!({ "fontFamily": "sans-serif", "fontSize": 13, "fontWeight": 600, "color": "#f7f7f5", "labelColor": "#b5b2ad", "unitColor": "#a3a09b", "good": "#f7f7f5", "warn": hex(P.warn), "bad": hex(P.bad), "background": "#0e0d0b", "border": "1px solid rgba(238,230,209,.16)", "radius": 10, "textShadow": false, "shape": "cut", "light": cream });
    let name = READY.iter().find(|r| r.0 == id).map_or(id, |r| r.1);
    serde_json::from_value::<Layout>(with(own, json!({ "id": id, "name": name, "theme": with(common, theme) }))).expect("the ready-made layouts are valid").checked()
}

/// The classics: the starting points of the editor in earlier versions.
pub const PRESETS: [&str; 6] = ["rivatuner", "overclocker", "topbar", "minimal", "neon", "compact"];
pub fn preset(id: &str) -> Layout {
    use serde_json::{Value, json};
    let m = |label: &str, color: &str, items: Value| {
        let items: Vec<Value> = items.as_array().into_iter().flatten().map(|i| if i.is_string() { json!({ "metric": i }) } else { i.clone() }).collect();
        json!({ "type": "metrics", "label": label, "labelColor": color, "items": items })
    };
    let fps = || m("FPS", "#fbbf24", json!([{ "metric": "fps", "size": 18, "unit": "" }, "frametime", { "metric": "low1", "prefix": "1%" }, { "metric": "low01", "prefix": "0.1%" }]));
    let ft = json!({ "type": "graph", "title": "Frametime", "series": [{ "source": "frametime", "color": "#fbbf24" }], "height": 40 });
    let v = match id {
        "oc" | "overclocker" => json!({ "name": "Overclocker", "widgets": [
            m("GPU", "#4ade80", json!(["gpu.load", "gpu.temp", "gpu.clock", "gpu.power", "gpu.voltage", "gpu.powerPct"])),
            m("", "", json!([{ "metric": "gpu.hotspot", "unit": "°C hot" }, { "metric": "gpu.memJunction", "unit": "°C mem" }, "gpu.fanRpm", "gpu.fanPct"])),
            m("VRAM", "#a78bfa", json!(["gpu.vram", "gpu.memClock", "gpu.memCtrl"])),
            m("CPU", "#60a5fa", json!(["cpu.load", "cpu.temp", "cpu.clock", "cpu.power", "cpu.vcore"])),
            m("", "", json!([{ "metric": "cpu.loadMax", "unit": "% max" }, { "metric": "cpu.clockMax", "unit": "MHz max" }])),
            m("RAM", "#f472b6", json!(["ram.used", "ram.load", "ram.rate"])),
            fps(),
            m("PWR", "#4ade80", json!(["gpu.power", "pwr.fpsPerWatt", "pwr.jpf", "gpu.energy"])),
            m("PSU", "#60a5fa", json!(["psu.load", "psu.eff", "psu.dc", "psu.ac"])),
            m("R$", "#fbbf24", json!(["cost.gpu.hour", "cost.cpuGpu.hour", "cost.withExtra.hour"])),
            ft,
            { "type": "graph", "title": "GPU · CPU %", "series": [{ "source": "gpu.load", "color": "#4ade80" }, { "source": "cpu.load", "color": "#60a5fa" }], "height": 34, "info": false },
            { "type": "graph", "title": "GPU · CPU °C", "series": [{ "source": "gpu.temp", "color": "#4ade80" }, { "source": "cpu.temp", "color": "#60a5fa" }], "height": 34, "info": false },
            { "type": "bars", "title": "Threads", "height": 24 },
            { "type": "separator" },
            { "type": "stats", "columns": 2, "keys": ["session.time", "session.avgFps", "session.low1", "session.low01", "session.worst", "session.stdDev", "session.stutters", "bound"] },
        ] }),
        "topbar" => json!({ "name": "Barra superior", "anchor": "tc", "theme": { "direction": "row", "radius": 0, "padding": 4, "backgroundOpacity": 0.55 }, "widgets": [
            { "type": "value", "metric": "fps", "size": 16, "label": "FPS" },
            m("", "", json!([{ "metric": "low1", "prefix": "1%" }, "frametime"])),
            m("GPU", "#4ade80", json!(["gpu.load", "gpu.temp"])),
            m("CPU", "#60a5fa", json!(["cpu.load", "cpu.temp"])),
            { "type": "value", "metric": "clock", "size": 13 },
        ] }),
        "minimal" => json!({ "name": "Só FPS", "theme": { "backgroundOpacity": 0, "padding": 2 }, "widgets": [{ "type": "value", "metric": "fps", "size": 30, "unit": "" }] }),
        "neon" => json!({ "name": "Neon", "theme": { "fontFamily": "\"Segoe UI\", system-ui, sans-serif", "color": "#e0f2fe", "labelColor": "#22d3ee", "unitColor": "#67e8f9", "background": "#020617", "backgroundOpacity": 0.6, "border": "1px solid rgba(34,211,238,.6)", "radius": 12, "padding": 10, "gap": 4 }, "widgets": [
            { "type": "value", "metric": "fps", "size": 34, "label": "FPS", "style": { "color": "#f0abfc", "textShadow": "0 0 10px #d946ef" } },
            m("GPU", "#22d3ee", json!(["gpu.load", "gpu.temp", "gpu.power"])),
            m("CPU", "#22d3ee", json!(["cpu.load", "cpu.temp"])),
            { "type": "graph", "series": [{ "source": "frametime", "color": "#f0abfc" }], "height": 34, "fill": true, "info": false },
        ], "css": "#box.custom { box-shadow: 0 0 18px rgba(34, 211, 238, .35); }" }),
        "compact" => json!({ "name": "Compacto", "theme": { "fontFamily": "\"Segoe UI\", system-ui, sans-serif" }, "widgets": [
            { "type": "value", "metric": "fps", "size": 22, "label": "FPS" },
            { "type": "stats", "columns": 1, "keys": ["low1", "frametime", "cpu.load", "cpu.temp", "gpu.load", "gpu.temp"] },
            { "type": "graph", "series": [{ "source": "frametime", "color": "#60a5fa" }], "height": 34, "info": false },
        ] }),
        _ => json!({ "name": "RivaTuner clássico", "widgets": [
            m("GPU", "#4ade80", json!(["gpu.load", "gpu.temp", "gpu.clock", "gpu.power"])),
            m("VRAM", "#a78bfa", json!(["gpu.vram", "gpu.memClock"])),
            m("CPU", "#60a5fa", json!(["cpu.load", "cpu.temp", "cpu.clock", "cpu.power"])),
            m("RAM", "#f472b6", json!(["ram.used", "ram.load"])),
            fps(),
            ft,
        ] }),
    };
    serde_json::from_value::<Layout>(v).expect("the built-in layouts are valid").checked()
}

// ------------------------------------------------------------------- drawing
/// Seconds of frame times in a graph, in ms, and points of the others: one a second.
pub const SPAN: f64 = 4000.0;
pub const PAST: usize = 60;

enum Ink {
    Text(Arc<Galley>, Box<Text>),
    Icon(&'static str, f32, Color32),
}
/// A piece of a line. The pieces of a line stand on the same baseline, whatever their size.
struct Piece {
    ink: Ink,
    /// Room before it.
    gap: f32,
    w: f32,
    up: f32,
    down: f32,
}
fn wide(p: &[Piece]) -> f32 {
    p.iter().map(|p| p.gap + p.w).sum()
}
fn push(to: &mut Vec<Piece>, mut more: Vec<Piece>, gap: f32) {
    if let Some(f) = more.first_mut() {
        f.gap += gap;
    }
    to.append(&mut more);
}
/// The same, with no room before the first of the line.
fn push_next(to: &mut Vec<Piece>, more: Vec<Piece>, gap: f32) {
    let gap = if to.is_empty() { 0.0 } else { gap };
    push(to, more, gap);
}
/// How many digits a reading has at most, as a rule. Their place is kept, so nothing beside a number moves with it.
fn places(m: &Metric) -> usize {
    match (m.id.as_str(), m.unit) {
        ("fps" | "low1" | "low01" | "session.avgFps" | "session.minFps" | "session.maxFps" | "session.low1" | "session.low01", _) | (_, "%" | "W") => 3,
        (_, "MHz" | "RPM" | "MT/s") => 4,
        (_, "°C" | "GB" | "ms") => 2,
        _ => 1,
    }
}

/// The ones that are a word and not a number: how long it is nobody knows before it is read.
const WORDS: [&str; 8] = ["bound", "presentMode", "gpu.name", "gpu.pcie", "gpu.throttle", "cpu.name", "session.time", "clock"];

struct Pen<'a> {
    t: &'a I18n,
    n: &'a Now,
    th: &'a Theme,
    /// Multiplies every size.
    k: f32,
    sheet: Arc<Sheet>,
    /// Of the block being drawn.
    text: Text,
    /// Where the graph of the frames ends, on the game's clock. Without it the picture is still.
    edge: Option<f64>,
    /// Widths that the rows with a level share: in the last pass, and in this one.
    cols: Vec<f32>,
    new: Vec<f32>,
    /// Numbers keep the room of the digits they may still get.
    roomy: bool,
}
impl Pen<'_> {
    fn c(&self, s: &str, or: Color32) -> Color32 {
        color(s).unwrap_or(or)
    }
    /// The look of a part of the block: the theme, the CSS, and what the block sets for itself.
    fn part(&self, w: &Widget, part: Part, tone: Option<Tone>, head: bool, from: &Text, base: impl FnOnce(&mut Text), own: impl FnOnce(&mut Text)) -> Text {
        let (mut t, mut a) = (Text { back: Color32::TRANSPARENT, ..from.clone() }, Area::default());
        let at = At { part, id: &w.id, kind: &w.kind, tone, head };
        base(&mut t);
        self.sheet.apply(&at, false, &mut t, &mut a);
        own(&mut t);
        self.sheet.apply(&at, true, &mut t, &mut a);
        t
    }
    fn font(&self, t: &Text) -> FontId {
        let size = t.size * self.k;
        if t.mono {
            dh_core::theme::mono(size)
        } else if t.weight >= 600.0 {
            dh_core::theme::semibold(size)
        } else if t.weight >= 500.0 {
            dh_core::theme::medium(size)
        } else {
            FontId::proportional(size)
        }
    }
    fn piece(&self, ui: &Ui, s: &str, t: &Text, gap: f32) -> Piece {
        let mut j = LayoutJob::default();
        j.append(s, 0.0, TextFormat { font_id: self.font(t), color: t.color.gamma_multiply(t.opacity), background: t.back.gamma_multiply(t.opacity), extra_letter_spacing: t.spacing * self.k, ..Default::default() });
        let g = ui.painter().layout_job(j);
        let up = g.rows.first().map_or(0.0, |r| r.pos.y + r.glyphs.first().map_or(0.0, |x| x.pos.y));
        // nothing to read takes no height: with no first letter there is no line to stand on
        let down = if s.is_empty() { 0.0 } else { g.size().y - up };
        Piece { gap, w: g.size().x, up, down, ink: Ink::Text(g, Box::new(t.clone())) }
    }
    /// An icon beside text of `size`, as high as its capitals.
    fn icon(&self, name: &'static str, size: f32, c: Color32) -> Piece {
        let s = size * self.k * 1.12;
        Piece { ink: Ink::Icon(name, s, c.gamma_multiply(self.text.opacity)), gap: 0.0, w: s, up: s * 0.86, down: s * 0.14 }
    }
    fn set(&self, ui: &Ui, mut x: f32, base: f32, line: &[Piece]) {
        for p in line {
            x += p.gap;
            let at = pos2(x, base - p.up);
            x += p.w;
            let (g, look) = match &p.ink {
                Ink::Text(g, look) => (g, look),
                Ink::Icon(name, s, c) => {
                    dh_core::ui::icon_at(ui, name, at + Vec2::splat(s / 2.0), *s, *c);
                    continue;
                }
            };
            if let Some(s) = look.shadow {
                let put = |d: Vec2, c: Color32| ui.painter().add(egui::epaint::TextShape::new(at + (vec2(s.x, s.y) + d) * self.k, g.clone(), c).with_override_text_color(c));
                let c = s.color.gamma_multiply(look.opacity);
                if s.blur < 2.0 {
                    put(Vec2::ZERO, c);
                } else {
                    // text cannot be blurred here: faint copies around it look like the glow
                    for i in 0..12 {
                        let far = s.blur * if i % 2 == 0 { 0.12 } else { 0.28 };
                        put(Vec2::angled(i as f32 * TAU / 12.0) * far, c.gamma_multiply(0.13));
                    }
                }
            }
            ui.painter().galley(at, g.clone(), look.color);
        }
    }
    /// One line: `left` by `side` (0 left, 1 right), `right` at the end. Returns the width it asks for, its place and baseline.
    fn line(&self, ui: &mut Ui, width: f32, side: f32, left: &[Piece], right: &[Piece]) -> (f32, Rect, f32) {
        let all = || left.iter().chain(right);
        let (up, down) = (all().map(|p| p.up).fold(0.0, f32::max), all().map(|p| p.down).fold(0.0, f32::max));
        let (l, r) = (wide(left), wide(right));
        let asks = l + r + if right.is_empty() || left.is_empty() { 0.0 } else { 14.0 * self.k };
        let (at, resp) = ui.allocate_exact_size(vec2(asks.max(width), up + down), Sense::hover());
        let base = at.top() + up;
        self.set(ui, at.left() + (at.width() - r - l).max(0.0) * side, base, left);
        self.set(ui, at.right() - r, base, right);
        resp.widget_info(|| {
            let text: Vec<&str> = all().filter_map(|p| if let Ink::Text(g, _) = &p.ink { Some(g.text()) } else { None }).collect();
            egui::WidgetInfo::labeled(egui::Role::Label, true, text.join(" "))
        });
        (asks, at, base)
    }
    /// The name of a value or block, with its own colour or the theme's.
    fn name(&self, w: &Widget, own: &str, head: bool, from: &Text) -> Text {
        let c = if self.text.own { self.text.color } else { self.c(&self.th.label_color, from.color) };
        self.part(w, Part::Label, None, head, from, |t| t.color = c, |t| t.color = color(own).unwrap_or(t.color))
    }
    fn small(&self, w: &Widget, part: Part, tone: Option<Tone>, head: bool, from: &Text) -> Text {
        self.part(w, part, tone, head, from, |t| (t.color, t.size) = (self.c(&self.th.unit_color, t.color), (t.size * 0.78).min(16.0)), |_| {})
    }
    /// With its decimal separator, never one for thousands.
    fn number(&self, v: f64, digits: usize) -> String {
        let s = format!("{v:.digits$}");
        if self.t.lang == Lang::Pt { s.replace('.', ",") } else { s }
    }
    fn value(&self, ui: &Ui, w: &Widget, i: &Item, size: Option<f32>) -> Vec<Piece> {
        let mut out = vec![];
        let v = read(&i.metric, self.n);
        let m = metric(&i.metric);
        let tone = match (&v, i.warn.zip(i.bad).or(m.and_then(|m| m.tone))) {
            (Some(Val::N(x)), Some((warn, bad))) => {
                let over = |lim: f64| if bad < warn { *x <= lim } else { *x >= lim };
                if over(bad) { Some(Tone::Bad) } else if over(warn) { Some(Tone::Warn) } else { (bad < warn && i.color.is_none() && !self.text.own).then_some(Tone::Good) }
            }
            _ => None,
        };
        let look = self.part(w, Part::Value, tone, false, &self.text, |t| {
            t.color = match tone {
                Some(Tone::Bad) => self.c(&self.th.bad, t.color),
                Some(Tone::Warn) => self.c(&self.th.warn, t.color),
                Some(Tone::Good) => self.c(&self.th.good, t.color),
                None => t.color,
            };
        }, |t| {
            if let (Some(c), None) = (i.color.as_deref().and_then(color), tone) {
                t.color = c;
            }
            t.size = size.unwrap_or(t.size);
        });
        let Some(m) = m else { return vec![self.piece(ui, "--", &look, 0.0)] };
        let prefix = i.prefix.as_deref().unwrap_or(m.prefix).trim();
        let after = look.size * self.k * 0.3;
        let name = |room: f32| (!prefix.is_empty()).then(|| self.piece(ui, prefix, &self.small(w, Part::Prefix, tone, false, &look), room));
        let (s, lead) = match v {
            Some(Val::N(x)) => {
                let s = self.number(x, i.decimals.map_or(m.digits, |d| d as usize));
                let have = s.chars().take_while(char::is_ascii_digit).count();
                // a big number keeps the place it had a moment ago; the others the one of their unit
                let want = if look.size < 20.0 { places(m) } else { held(ui, (&w.id, &m.id), have) };
                (s, if self.roomy { want.saturating_sub(have) } else { 0 })
            }
            Some(Val::S(s)) if m.id == "gpu.throttle" => (s.split(" · ").map(|k| self.t.t(&if k == "-" { "pwr.none".into() } else { format!("pwr.throttle.{k}") }).to_string()).collect::<Vec<_>>().join(" · "), 0),
            Some(Val::S(s)) => (s, 0),
            None => {
                out.extend(name(0.0));
                let faint = Text { color: self.c(&self.th.unit_color, look.color), ..look.clone() };
                push_next(&mut out, vec![self.piece(ui, "--", &faint, 0.0)], after);
                // in the room of the number that is not there, or the box would shrink and grow each time a reading stops
                if self.roomy && !WORDS.contains(&m.id.as_str()) {
                    let digits = i.decimals.map_or(m.digits, |d| d as usize);
                    let zeros = if look.size < 20.0 { places(m) } else { last_held(ui, (&w.id, &m.id)).unwrap_or(places(m)) };
                    let mut like = vec![self.piece(ui, &format!("{}{}", "0".repeat(zeros.saturating_sub(1)), self.number(0.0, digits)), &look, if prefix.is_empty() { 0.0 } else { after })];
                    like.extend(name(0.0));
                    like.extend(self.unit(ui, w, i, m, tone, &look));
                    let room = (wide(&like) - wide(&out)).max(0.0);
                    if let Some(first) = out.first_mut() {
                        first.gap += room;
                    }
                }
                return out;
            }
        };
        let room = if lead > 0 { lead as f32 * ui.ctx().fonts_mut(|f| f.glyph_width(&self.font(&look), '0')) } else { 0.0 };
        out.extend(name(room));
        out.push(self.piece(ui, &s, &look, if prefix.is_empty() { room } else { after }));
        out.extend(self.unit(ui, w, i, m, tone, &look));
        out
    }
    fn unit(&self, ui: &Ui, w: &Widget, i: &Item, m: &Metric, tone: Option<Tone>, look: &Text) -> Option<Piece> {
        let unit = i.unit.as_deref().unwrap_or(m.unit).trim();
        // the star stays even when the unit is hidden: an estimate never looks like a reading
        let unit = format!("{unit}{}", if m.star { "*" } else { "" });
        let close = unit.starts_with(['%', '°', '*']);
        (!unit.is_empty()).then(|| self.piece(ui, &unit, &self.small(w, Part::Unit, tone, false, look), look.size.min(24.0) * self.k * if close { 0.06 } else { 0.22 }))
    }
    fn head(&self, ui: &mut Ui, w: &Widget, info: &str, width: f32) {
        if w.title.is_empty() && info.is_empty() {
            return;
        }
        let line = self.part(w, Part::Head, None, true, &self.text, |t| t.size *= 0.85, |_| {});
        let (l, r) = (self.piece(ui, &w.title, &self.name(w, "", true, &line), 0.0), self.piece(ui, info, &self.small(w, Part::Unit, None, true, &line), 0.0));
        self.line(ui, width, 0.0, &[l], &[r]);
    }
    /// Values of one or more parts of the PC in a line: name, then its readings. With `meter` a level goes between them,
    /// and the readings of all such lines stand in columns.
    fn metrics(&mut self, ui: &mut Ui, w: &Widget, inside: f32, side: f32, gap: f32, row: bool) -> f32 {
        let look = self.name(w, &w.label_color, false, &self.text);
        let mut line = vec![];
        if let Some(n) = icon_name(&w.icon) {
            line.push(self.icon(n, look.size, look.color));
        }
        if !w.label.is_empty() {
            let p = self.piece(ui, &w.label, &look, 0.0);
            push_next(&mut line, vec![p], 5.0 * self.k);
        }
        let values: Vec<_> = w.items.iter().map(|i| self.value(ui, w, i, i.size)).collect();
        if row || w.meter.is_empty() {
            // names of the same column end together
            let used = wide(&line);
            let col = if row { used } else { used.max(look.size * 2.9 * self.k) };
            for (i, v) in values.into_iter().enumerate() {
                push(&mut line, v, if i > 0 { gap } else if col > 0.0 { col - used + gap } else { 0.0 });
            }
            return self.line(ui, inside, side, &line, &[]).0;
        }
        let own: Vec<f32> = std::iter::once(wide(&line)).chain(values.iter().map(|v| wide(v))).collect();
        self.new.resize(self.new.len().max(own.len()), 0.0);
        self.new.iter_mut().zip(&own).for_each(|(n, o)| *n = n.max(*o));
        let col = |i: usize| self.cols.get(i).copied().unwrap_or(0.0).max(own[i]);
        let mut right = vec![];
        for (i, v) in values.into_iter().enumerate() {
            push(&mut right, v, col(i + 1) - own[i + 1] + if i > 0 { 12.0 * self.k } else { 0.0 });
        }
        let (room, level) = (10.0 * self.k, 46.0 * self.k);
        let used: f32 = col(0) + room * 2.0 + wide(&right);
        let (_, r, base) = self.line(ui, inside.max(used + level), 0.0, &line, &right);
        let ppp = ui.ctx().pixels_per_point();
        let h = (3.0 * self.k * ppp).round().max(2.0) / ppp;
        let y = base - look.size * self.k * 0.36;
        let bar = Rect::from_min_max(pos2(r.left() + col(0) + room, y - h / 2.0), pos2(r.right() - wide(&right) - room, y + h / 2.0)).round_to_pixels(ppp);
        ui.painter().rect_filled(bar, h / 2.0, Color32::from_white_alpha(26).gamma_multiply(self.text.opacity));
        if let Some(Val::N(v)) = read(&w.meter, self.n) {
            let on = bar.with_max_x(bar.left() + (bar.width() * (v as f32 / 100.0).clamp(0.0, 1.0)).max(h));
            ui.painter().rect_filled(on, h / 2.0, look.color.gamma_multiply(self.text.opacity));
        }
        used + level
    }
    fn big(&self, ui: &mut Ui, w: &Widget, inside: f32, side: f32, gap: f32) -> f32 {
        let mut i = w.item();
        // "144 FPS" with the name beside it does not say FPS twice
        if i.unit.is_none() && !w.label.is_empty() {
            i.unit = Some(String::new());
        }
        let size = w.size.unwrap_or(28.0);
        let mut line = self.value(ui, w, &i, Some(size));
        let name = self.name(w, &w.label_color, false, &self.text);
        let label = self.piece(ui, &w.label, &name, 0.0);
        if w.stack {
            // the name over the number, and a line of its colour at their left, as television does. Both are as high as their capitals
            let (x, high, low) = (10.0 * self.k, name.size * 0.72 * self.k, size * 0.72 * self.k);
            let (r, resp) = ui.allocate_exact_size(vec2(wide(&line).max(label.w) + x, high + low + 6.0 * self.k), Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, w.label.clone()));
            self.set(ui, r.left() + x, r.top() + high, &[label]);
            self.set(ui, r.left() + x, r.bottom(), &line);
            ui.painter().rect_filled(r.with_max_x(r.left() + 2.5 * self.k), 0, name.color.gamma_multiply(self.text.opacity));
            return r.width();
        }
        if !w.label.is_empty() {
            push(&mut line, vec![label], gap.min(size * 0.2 * self.k));
        }
        let mut right = vec![];
        for i in &w.items {
            let v = self.value(ui, w, i, i.size);
            push_next(&mut right, v, gap);
        }
        self.line(ui, inside, side, &line, &right).0
    }
    fn graph(&self, ui: &mut Ui, w: &Widget, width: f32) {
        let width = w.width.filter(|x| *x > 0.0).map_or(width, |x| x * self.k);
        let frames = w.series[0].source == "frametime";
        let edge = self.edge.unwrap_or(self.n.trace.last());
        let mut around: Option<(f32, f32)> = None;
        let mut see = |v: f32| around = Some(around.map_or((v, v), |(a, b)| (a.min(v), b.max(v))));
        if frames { self.n.trace.within(edge, SPAN).for_each(|f| see(f.1)) } else { past(&w.series[0].source, self.n).iter().filter(|v| v.is_finite()).for_each(|v| see(*v)) }
        let info = match around {
            Some((lo, hi)) if w.info != Some(false) => format!("{} – {}", self.number(lo.into(), usize::from(frames)), self.number(hi.into(), usize::from(frames))),
            _ => String::new(),
        };
        self.head(ui, w, &info, width);
        let (r, resp) = ui.allocate_exact_size(vec2(width, w.height.unwrap_or(40.0) * self.k), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{} {info}", if w.title.is_empty() { self.t.t("ovle.t.graph") } else { &w.title })));
        let p = ui.painter().with_clip_rect(r);
        if w.grid != Some(false) {
            for i in 0..=2 {
                p.hline(r.x_range(), r.top() + r.height() * i as f32 / 2.0, Stroke::new(1.0, Color32::from_white_alpha(18)));
            }
        }
        let (_, least, lo) = SERIES.into_iter().find(|s| s.0 == w.series[0].source).expect("checked");
        let peak = w.series.iter().filter(|s| s.source != "frametime").flat_map(|s| past(&s.source, self.n)).copied().fold(around.filter(|_| frames).map_or(0.0, |a| a.1), f32::max);
        let limit = self.n.target.filter(|_| frames);
        // room over the highest point, and the scale never jumps
        let goal = least.max(peak * if frames { 1.15 } else { 1.0 }).max(limit.map_or(0.0, |t| t * 1.7));
        let top = if self.edge.is_some() { settle(ui, ui.scope_id().with((&w.id, "top")), goal) } else { goal };
        let line = w.line_width.unwrap_or(1.5) * self.k;
        let y = |v: f32| r.bottom() - ((v - lo) / (top - lo)).clamp(0.0, 1.0) * (r.height() - line) - line / 2.0;
        let ink = |c: Color32| c.gamma_multiply(self.text.opacity);
        for s in &w.series {
            let c = ink(color(&s.color).unwrap_or(self.text.color));
            let runs: Vec<Vec<Pos2>> = if s.source == "frametime" {
                vec![self.n.trace.slices(edge, SPAN, (width / (1.5 * self.k)).clamp(20.0, 400.0) as usize).into_iter().map(|(x, v)| pos2(r.left() + r.width() * x, y(v))).collect()]
            } else {
                // the last minute, a point a second: it comes in from the right
                let v = past(&s.source, self.n);
                pieces(v).into_iter().map(|run| run.map(|i| pos2(r.right() - (v.len() - 1 - i) as f32 * r.width() / (PAST - 1) as f32, y(v[i]))).collect()).collect()
            };
            for pts in runs.into_iter().filter(|p| p.len() > 1) {
                if w.fill == Some(true) {
                    let mut m = egui::Mesh::default();
                    for (i, q) in pts.iter().enumerate() {
                        m.colored_vertex(*q, c.gamma_multiply(0.34));
                        m.colored_vertex(pos2(q.x, r.bottom()), Color32::TRANSPARENT);
                        if i > 0 {
                            let b = i as u32 * 2;
                            m.add_triangle(b - 2, b - 1, b);
                            m.add_triangle(b - 1, b, b + 1);
                        }
                    }
                    p.add(Shape::mesh(m));
                }
                p.add(Shape::line(pts, Stroke::new(line, c)));
            }
        }
        if let Some(t) = limit {
            let c = ink(self.c(&self.th.good, P.ok));
            p.extend(Shape::dashed_line(&[pos2(r.left(), y(t)), pos2(r.right(), y(t))], Stroke::new(self.k, c.gamma_multiply(0.8)), 5.0 * self.k, 4.0 * self.k));
        }
        if frames && (w.marks || limit.is_some()) {
            let c = ink(self.c(&self.th.bad, P.bad));
            for (t, ms, _) in self.n.trace.within(edge, SPAN).filter(|f| f.2) {
                let at = pos2(r.right() - ((edge - t) / SPAN) as f32 * r.width(), y(*ms) + 1.0);
                p.circle_filled(at, 5.0 * self.k, c.gamma_multiply(0.25));
                p.circle_filled(at, 2.4 * self.k, c);
            }
        }
    }
    fn bars(&self, ui: &mut Ui, w: &Widget, width: f32) {
        let v = &self.n.snap.cores;
        self.head(ui, w, &if v.is_empty() { String::new() } else { v.len().to_string() }, width);
        let (r, _) = ui.allocate_exact_size(vec2(width, w.height.unwrap_or(26.0) * self.k), Sense::hover());
        let c = |s: &Option<String>, or: &str| s.as_deref().and_then(color).or(color(or)).unwrap_or(self.text.color);
        let step = r.width() / v.len().max(1) as f32;
        for (i, x) in v.iter().enumerate() {
            let c = if *x >= 95.0 { c(&w.bad_color, "#f87171") } else if *x >= 80.0 { c(&w.warn_color, "#fbbf24") } else { c(&w.color, "#60a5fa") };
            let left = r.left() + i as f32 * step;
            ui.painter().rect_filled(Rect::from_min_max(pos2(left, r.bottom() - r.height() * (x / 100.0).clamp(0.02, 1.0)), pos2(left + (step - 1.0).max(1.0), r.bottom())), 0.0, c);
        }
    }
    /// Names at the left and values at the right of each column.
    fn stats(&self, ui: &mut Ui, w: &Widget, gap: Option<(f32, f32)>, inside: f32) -> f32 {
        let cols = w.columns.unwrap_or(2.0) as usize;
        let (gy, gx) = gap.map_or((2.0, 20.0), |(y, x)| (y, x));
        let (gy, gx) = (gy * self.k, gx * self.k);
        let cells: Vec<_> = w.keys.iter().map(|k| {
            // the font has no small sigma
            let name = if k == "session.stdDev" { self.t.tx("Variação", "Variation") } else { metric(k).map_or("", |m| self.t.t(&m.key)) };
            (self.piece(ui, name, &self.name(w, "", false, &self.text), 0.0), self.value(ui, w, &Item { metric: k.clone(), ..Default::default() }, None))
        }).collect();
        let asks: Vec<f32> = (0..cols).map(|c| {
            let col = || cells.iter().skip(c).step_by(cols);
            col().map(|x| x.0.w).fold(0.0, f32::max) + 10.0 * self.k + col().map(|x| wide(&x.1)).fold(0.0, f32::max)
        }).collect();
        let total = asks.iter().sum::<f32>() + gx * (cols - 1) as f32;
        let more = (inside - total).max(0.0) / cols as f32;
        ui.spacing_mut().item_spacing = vec2(gx, gy);
        ui.vertical(|ui| {
            let mut cells = cells.into_iter();
            while cells.len() > 0 {
                ui.horizontal(|ui| {
                    for (a, (name, value)) in asks.iter().zip(cells.by_ref()) {
                        self.line(ui, a + more, 0.0, &[name], &value);
                    }
                });
            }
        });
        total
    }
    /// A ring for each part of the PC: how busy it is, and under it how hot and how much it draws.
    fn dials(&self, ui: &mut Ui, w: &Widget, inside: f32) -> f32 {
        let size = w.size.unwrap_or(52.0) * self.k;
        let small = Text { size: self.text.size * 0.92, ..self.text.clone() };
        let mut widest: f32 = 0.0;
        let cells: Vec<_> = w.keys.iter().filter_map(|k| PARTS.into_iter().find(|p| p.0 == k)).map(|(id, name, load, under, icon)| {
            let tint = tint(id);
            let mut label = vec![self.icon(icon, small.size, tint)];
            push(&mut label, vec![self.piece(ui, name, &Text { color: tint, ..small.clone() }, 0.0)], 4.0 * self.k);
            let (mut below, mut room) = (vec![], 0.0);
            for u in under.into_iter().filter(|u| !u.is_empty()) {
                let v = Text { weight: 500.0, ..small.clone() };
                let keep = self.value_as(ui, w, u, &v, false);
                push_next(&mut below, keep, 7.0 * self.k);
                room += wide(&self.value_as(ui, w, u, &v, true)) + if room > 0.0 { 7.0 * self.k } else { 0.0 };
            }
            // in the middle of its ring, but the rings stand as far from each other as the widest number needs
            widest = widest.max(room).max(wide(&label)).max(size);
            (tint, load, label, below)
        }).collect();
        if cells.is_empty() {
            return 0.0;
        }
        let gap = 16.0 * self.k;
        let n = cells.len() as f32;
        let asks = widest * n + gap * (n - 1.0);
        let line = |p: &[Piece]| p.iter().map(|p| p.up + p.down).fold(0.0, f32::max);
        let (h1, h2) = (cells.iter().map(|c| line(&c.2)).fold(0.0, f32::max), cells.iter().map(|c| line(&c.3)).fold(0.0, f32::max));
        let (r, resp) = ui.allocate_exact_size(vec2(asks.max(inside), size + 3.0 * self.k + h1 + h2), Sense::hover());
        let step = r.width() / n;
        let mut say = vec![];
        for (i, (tint, load, label, below)) in cells.iter().enumerate() {
            let x = r.left() + step * (i as f32 + 0.5);
            let c = pos2(x, r.top() + size / 2.0);
            let v = match read(load, self.n) {
                Some(Val::N(v)) => Some(v as f32 / 100.0),
                _ => None,
            };
            ring(ui.painter(), c, size / 2.0, size * 0.075, v, tint.gamma_multiply(self.text.opacity));
            let text = v.map_or("--".into(), |v| format!("{:.0}", v * 100.0));
            say.push(format!("{} {text}%", PARTS.iter().find(|p| p.2 == *load).map_or("", |p| p.1)));
            let number = self.piece(ui, &text, &Text { size: size / self.k * 0.33, weight: 600.0, ..self.text.clone() }, 0.0);
            self.set(ui, x - number.w / 2.0, c.y + number.up * 0.36, &[number]);
            for (p, y) in [(label, r.top() + size + 3.0 * self.k), (below, r.top() + size + 3.0 * self.k + h1)] {
                self.set(ui, x - wide(p) / 2.0, y + p.iter().map(|p| p.up).fold(0.0, f32::max), p);
            }
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, say.join(", ")));
        asks
    }
    fn value_as(&self, ui: &Ui, w: &Widget, id: &str, look: &Text, roomy: bool) -> Vec<Piece> {
        let pen = Pen { text: look.clone(), sheet: self.sheet.clone(), cols: vec![], new: vec![], roomy, ..*self };
        let decimals = metric(id).filter(|m| m.unit == "GB").map(|_| 1.0);
        pen.value(ui, w, &Item { metric: id.into(), decimals, ..Default::default() }, None)
    }
    /// Returns the width its content asks for.
    fn block(&mut self, ui: &mut Ui, w: &Widget, width: f32) -> f32 {
        let keep = self.text.clone();
        let mut area = Area::default();
        self.text.own = false;
        // the box fades as a whole, with what is in it
        self.text.opacity = 1.0;
        self.text.back = Color32::TRANSPARENT;
        css::style(&w.style, &mut self.text, &mut area);
        let at = At { part: Part::Block, id: &w.id, kind: &w.kind, tone: None, head: false };
        for important in [false, true] {
            self.sheet.apply(&at, important, &mut self.text, &mut area);
        }
        self.text.opacity = 1.0;
        let row = self.th.direction == "row";
        let (f, around) = frame(&area, self.k);
        // in a row each block is as wide as what is in it
        let inside = if row { 0.0 } else { (width - around).max(1.0) };
        let gap = area.gap.map_or(self.text.size * if w.kind == "value" { 0.4 } else { 0.8 }, |g| g.1) * self.k;
        let side = if row { 0.0 } else { area.justify.unwrap_or(0.0) };
        let used = ui.scope(|ui| {
            ui.multiply_opacity(area.opacity.unwrap_or(1.0));
            framed(ui, &area, f, self.k, |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, 0.0);
                match w.kind.as_str() {
                    "metrics" => self.metrics(ui, w, inside, side, gap, row),
                    "value" => self.big(ui, w, inside, side, gap),
                    "graph" => {
                        self.graph(ui, w, if row { 120.0 * self.k } else { inside });
                        w.width.unwrap_or(0.0) * self.k
                    }
                    "bars" => {
                        self.bars(ui, w, if row { 120.0 * self.k } else { inside });
                        0.0
                    }
                    "dials" => self.dials(ui, w, inside),
                    "stats" => self.stats(ui, w, area.gap, inside),
                    "text" => {
                        let p = self.piece(ui, &w.text, &self.text, 0.0);
                        self.line(ui, inside, if row { 0.0 } else { self.text.align }, &[p], &[]).0
                    }
                    "separator" => {
                        let c = if self.text.own { self.text.color } else { self.c(&self.th.label_color, self.text.color) };
                        let (size, line) = (if row { vec2(1.0, 16.0 * self.k) } else { vec2(inside, 9.0 * self.k) }, Stroke::new(1.0, c.gamma_multiply(0.3)));
                        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                        if row { ui.painter().vline(r.center().x, r.y_range(), line) } else { ui.painter().hline(r.x_range(), r.center().y, line) };
                        0.0
                    }
                    _ => {
                        ui.add_space(w.height.unwrap_or(6.0) * self.k);
                        0.0
                    }
                }
            }).inner
        }).inner;
        self.text = keep;
        used + around
    }
}
/// The most digits a big number had in the last 3 seconds: from 100 to 99 and back, what is beside it stays where it is.
fn held(ui: &Ui, id: (&str, &str), have: usize) -> usize {
    let id = ui.scope_id().with(id).with("digits");
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| {
        let was: Option<(usize, f64)> = d.get_temp(id);
        let keep = was.filter(|w| w.0 > have && now < w.1).unwrap_or((have, now + 3.0));
        d.insert_temp(id, keep);
        keep.0
    })
}
/// The digits that number had when it was last there.
fn last_held(ui: &Ui, id: (&str, &str)) -> Option<usize> {
    let id = ui.scope_id().with(id).with("digits");
    ui.data(|d| d.get_temp::<(usize, f64)>(id)).map(|h| h.0)
}
/// The stretches of a line that were read, without the holes between them.
fn pieces(v: &[f32]) -> Vec<std::ops::Range<usize>> {
    let (mut out, mut from) = (vec![], None);
    for i in 0..=v.len() {
        match (v.get(i).is_some_and(|x| x.is_finite()), from) {
            (true, None) => from = Some(i),
            (false, Some(f)) => {
                out.push(f..i);
                from = None;
            }
            _ => {}
        }
    }
    out
}
/// A scale on its way to `goal`: up at once, down slowly.
fn settle(ui: &Ui, id: Id, goal: f32) -> f32 {
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| {
        let (was, at): (f32, f64) = d.get_temp(id).unwrap_or((goal, now));
        let dt = (now - at) as f32;
        let v = was + (goal - was) * (dt * if goal > was { 14.0 } else { 2.5 }).clamp(0.0, 1.0);
        d.insert_temp(id, (v, now));
        v
    })
}
/// An arc with the bead of the brand at its end.
fn ring(p: &egui::Painter, c: Pos2, out: f32, wide: f32, v: Option<f32>, tint: Color32) {
    let r = out - wide;
    p.circle_stroke(c, r, Stroke::new(wide, Color32::from_white_alpha(24)));
    let Some(v) = v else { return };
    let end = TAU * v.clamp(0.0, 1.0);
    let at = |a: f32| c + r * vec2(a.sin(), -a.cos());
    let n = (end * 12.0).ceil().max(1.0);
    if end > 0.02 {
        p.add(Shape::line((0..=n as usize).map(|i| at(end * i as f32 / n)).collect(), Stroke::new(wide, tint)));
        p.circle_filled(at(0.0), wide / 2.0, tint);
    }
    p.circle_filled(at(end), wide * 1.25, Color32::from_rgb(14, 13, 11));
    p.circle_filled(at(end), wide * 0.85, tint);
}

/// The box of an element, and how much wider than its content it is.
fn frame(a: &Area, k: f32) -> (egui::Frame, f32) {
    let side = |v: [f32; 4]| {
        let x = |i: usize| (v[i] * k).round().clamp(0.0, 127.0) as i8;
        egui::Margin { top: x(0), right: x(1), bottom: x(2), left: x(3) }
    };
    let mut f = egui::Frame::new().fill(a.back).corner_radius((a.radius * k).clamp(0.0, 255.0) as u8).inner_margin(side(a.pad)).outer_margin(side(a.margin));
    if let Some((w, c)) = a.border {
        f = f.stroke(Stroke::new(w.clamp(0.0, 10.0) * k, c));
    }
    let wide = f.total_margin().sum().x;
    (f, wide)
}
/// Shows a frame with its shadow around it. As in CSS there is none under it: a see-through background keeps its colour.
fn framed<R>(ui: &mut Ui, a: &Area, f: egui::Frame, k: f32, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let Some(s) = a.shadow else { return f.show(ui, add) };
    let slots: [_; 4] = std::array::from_fn(|_| ui.painter().add(Shape::Noop));
    let out = f.show(ui, add);
    let r = out.response.rect - f.outer_margin;
    let n = |v: f32| (v * k).round();
    let shape = egui::Shadow { offset: [n(s.x).clamp(-127.0, 127.0) as i8, n(s.y).clamp(-127.0, 127.0) as i8], blur: n(s.blur).clamp(0.0, 255.0) as u8, spread: n(s.spread).clamp(0.0, 255.0) as u8, color: s.color }.as_shape(r, f.corner_radius);
    // up to where a rounded corner cuts in
    let i = r.shrink(a.radius * k * 0.29);
    let e = Rect::EVERYTHING;
    for (slot, side) in slots.into_iter().zip([Rect { max: pos2(e.max.x, i.min.y), ..e }, Rect { min: pos2(e.min.x, i.max.y), ..e }, Rect { min: pos2(e.min.x, i.min.y), max: pos2(i.min.x, i.max.y) }, Rect { min: pos2(i.max.x, i.min.y), max: pos2(e.max.x, i.max.y) }]) {
        ui.painter().with_clip_rect(side.intersect(ui.clip_rect())).set(slot, shape.clone());
    }
    out
}
/// The body of the whole overlay in one of DarkHub's shapes. Its edge is lit from the upper left, as an eclipse is.
/// `low`: it is at the bottom of the screen, where a piece that hangs from the edge stands on it.
fn body(r: Rect, th: &Theme, a: &Area, k: f32, low: bool) -> Shape {
    let arc = |c: Pos2, rad: f32, q: f32| (0..=6).map(move |i| c + rad * Vec2::angled((q + i as f32 / 6.0) * std::f32::consts::FRAC_PI_2));
    let rad = (a.radius * k).min(r.height() / 2.0);
    let line = a.border.map_or(0.0, |b| b.0 * k);
    let r = r.shrink(line / 2.0);
    let mut points: Vec<Pos2> = if th.shape == "pill" {
        let rad = r.height() / 2.0;
        arc(r.left_top() + Vec2::splat(rad), rad, 1.0).chain(arc(r.left_top() + Vec2::splat(rad), rad, 2.0)).chain(arc(r.right_top() + vec2(-rad, rad), rad, 3.0)).chain(arc(r.right_top() + vec2(-rad, rad), rad, 0.0)).collect()
    } else if th.shape == "notch" {
        let c = (r.height() * 0.5).min(r.width() / 6.0);
        let (flat, end) = if low { (r.bottom(), r.top()) } else { (r.top(), r.bottom()) };
        vec![pos2(r.left(), flat), pos2(r.right(), flat), pos2(r.right() - c, end), pos2(r.left() + c, end)]
    } else {
        let cut = (r.height() * 0.2).clamp(7.0 * k, 18.0 * k);
        arc(r.left_top() + Vec2::splat(rad), rad, 2.0).chain([r.right_top() - vec2(cut, 0.0), r.right_top() + vec2(0.0, cut)]).chain(arc(r.right_bottom() - Vec2::splat(rad), rad, 0.0)).chain(arc(r.left_bottom() + vec2(rad, -rad), rad, 1.0)).collect()
    };
    let plain = a.border.map_or(Color32::TRANSPARENT, |b| b.1);
    let light = color(&th.light).unwrap_or(plain);
    // two points in the same place have no direction, and the outline goes wild there
    points.dedup_by(|a, b| a.distance(*b) < 0.1);
    let stroke = PathStroke::new_uv(line, move |b, p| {
        let near = 1.0 - ((p.x - b.left()) / b.width() + (p.y - b.top()) / b.height()) / 2.0;
        plain.lerp_to_gamma(light, near.clamp(0.0, 1.0).powi(2))
    });
    Shape::Path(egui::epaint::PathShape { points, closed: true, fill: a.back, stroke })
}
/// The layout's CSS, read again only when it changes: the overlay draws many times a second.
pub fn sheet(ctx: &egui::Context, l: &Layout) -> Arc<Sheet> {
    let id = Id::unique(("overlay css", &l.id));
    if let Some((_, s)) = ctx.data(|d| d.get_temp::<(String, Arc<Sheet>)>(id)).filter(|x| x.0 == l.css) {
        return s;
    }
    let s = Arc::new(css::parse(&l.css));
    ctx.data_mut(|d| d.insert_temp(id, (l.css.clone(), s.clone())));
    s
}

/// The box a layout took, and the one of each of its blocks.
pub struct Drawn {
    pub rect: Rect,
    pub blocks: Vec<(String, Rect)>,
}
/// Draws the layout at the cursor. `scale` multiplies the layout's own. With `edge` the graph of the frames moves and ends
/// there; without it the picture is still.
pub fn draw(ui: &mut Ui, l: &Layout, t: &I18n, n: &Now, scale: f32, opacity: f32, edge: Option<f64>) -> Drawn {
    let (k, th) = (l.scale * scale, &l.theme);
    let row = th.direction == "row";
    let mut area = Area { back: color(&th.background).unwrap_or(Color32::BLACK).gamma_multiply(th.background_opacity), radius: th.radius, pad: [th.padding; 4], border: css::border(&th.border), ..Default::default() };
    let mut text = Text {
        color: color(&th.color).unwrap_or(Color32::WHITE),
        own: false,
        size: th.font_size,
        weight: th.font_weight,
        mono: css::is_mono(&th.font_family),
        spacing: 0.0,
        shadow: th.text_shadow.then(|| css::Shadow { y: 1.0, color: Color32::from_black_alpha(180), ..Default::default() }),
        align: 0.0,
        opacity: 1.0,
        back: Color32::TRANSPARENT,
    };
    let sheet = sheet(ui.ctx(), l);
    for important in [false, true] {
        sheet.apply(&At { part: Part::Whole, id: "", kind: "", tone: None, head: false }, important, &mut text, &mut area);
    }
    // the overlay's window is as big as what is returned: a shadow outside of it would be cut
    if let Some(s) = area.shadow {
        let far = s.blur + s.spread;
        for (m, d) in area.margin.iter_mut().zip([-s.y, s.x, s.y, -s.x]) {
            *m = m.max(far + d);
        }
    }
    let (mut f, _) = frame(&area, k);
    let own = !th.shape.is_empty();
    if own {
        f = f.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
    }
    let id = ui.scope_id().with(("overlay width", &l.id));
    let (last, cols): (f32, Vec<f32>) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut pen = Pen { t, n, th, k, sheet, text, edge, cols: cols.clone(), new: vec![], roomy: true };
    let mut blocks = vec![];
    let rect = ui.scope(|ui| {
        ui.multiply_opacity(l.opacity * opacity * area.opacity.unwrap_or(1.0));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.spacing_mut().interact_size = vec2(0.0, 0.0);
        let slot = ui.painter().add(Shape::Noop);
        let out = framed(ui, &area, f, k, |ui| {
            // graphs are as wide as the widest line of text, measured in the last pass
            let width = last.max(180.0 * k);
            let mut widest: f32 = 0.0;
            let mut all = |ui: &mut Ui| {
                for w in l.widgets.iter().filter(|w| !w.hidden) {
                    let b = ui.push_id(&w.id, |ui| pen.block(ui, w, width));
                    widest = widest.max(b.inner);
                    blocks.push((w.id.clone(), b.response.rect));
                }
            };
            let (y, x) = area.gap.unwrap_or((th.gap, th.gap * 4.0 + 8.0));
            if row {
                ui.spacing_mut().item_spacing.x = x * k;
                ui.horizontal(|ui| all(ui));
            } else {
                ui.spacing_mut().item_spacing.y = y * k;
                ui.vertical(|ui| all(ui));
            }
            // text of the same length changes by a pixel with the digits: no jitter
            let grew = pen.new.len() != cols.len() || pen.new.iter().zip(&cols).any(|(a, b)| (a - b).abs() > 1.5);
            if (widest - last).abs() > 4.0 || grew {
                let new = if grew { pen.new } else { cols };
                ui.data_mut(|d| d.insert_temp(id, (widest, new)));
                ui.ctx().request_discard("the overlay was measured");
            }
        }).response.rect;
        if own {
            ui.painter().set(slot, body(out - f.outer_margin, th, &area, k, l.anchor.starts_with('b')));
        }
        out
    }).inner;
    Drawn { rect, blocks }
}
/// Name of a metric for lists, with the star of the ones that are not readings.
pub fn name(t: &I18n, m: &Metric) -> String {
    format!("{}{}", t.t(&m.key), if m.star { "*" } else { "" })
}

/// Believable numbers for the preview while no game is being measured. The screen says they are samples.
pub fn sample() -> Now {
    use crate::frames::{Frame, Window};
    let (mut w, mut s) = (Window::default(), Session::default());
    let all: Vec<Frame> = (0..3000).map(|i| {
        let x = f64::from(i);
        let ms = 6.9 + (x / 47.0).sin() * 0.35 + (x / 6.0).sin() * 0.3 + (x * 1.7).sin() * 0.15 + if i % 470 == 200 { 11.0 } else { 0.0 };
        Frame { pid: 1, mode: "Hardware: Independent Flip".into(), ms, gpu: Some(6.6), latency: Some(18.4), render: Some(2.1), chain: 0 }
    }).collect();
    all.iter().for_each(|f| s.push(f));
    w.add(0.0, &all);
    let wave = |b: f32, a: f32| (0..PAST).map(|i| b + (i as f32 / 5.0).sin() * a + (i as f32 * 1.3).sin() * a * 0.3).collect::<Vec<f32>>();
    let gpu = Gpu { name: "GeForce RTX".into(), load: Some(97.0), temp: Some(67.0), clock: Some(2805.0), mem_clock: Some(14001.0), power: Some(138.0), power_limit: Some(145.0), fan: Some(52.0), vram_used: Some(6_732_000_000), vram_total: Some(8_546_000_000), driver: String::new(), hotspot: Some(79.0), mem_temp: Some(72.0), fan_rpm: Some(1640.0), ..Default::default() };
    let snap = Snapshot { ready: true, cpu_name: "Ryzen".into(), cpu_load: Some(41.0), cores: vec![88.0, 34.0, 72.0, 21.0, 65.0, 40.0, 58.0, 12.0, 47.0, 30.0, 97.0, 25.0, 36.0, 18.0, 52.0, 29.0], cpu_clock: Some(4650.0), ram_used: 19_756_000_000, ram_total: 34_359_738_368, gpus: vec![gpu], cpu_temp: Some(71.0), cpu_power: Some(62.0), ..Default::default() };
    let frames = w.stats();
    let mut e = crate::power::Energy::default();
    e.push(0.0, Some(138.0), Some(62.0), None);
    e.push(5.0, Some(138.0), Some(62.0), None);
    let power = crate::power::power(&Default::default(), ("GeForce RTX", "Ryzen"), Some(138.0), Some(62.0), frames.as_ref().map(|f| f.fps), 700, &e);
    Now { frames, trace: w.trace(), target: None, session: s, snap: Arc::new(snap), nv: Nv { pcie: Some((4, 16)), encoder: Some(0.0), decoder: Some(0.0), limits: Some(vec!["swPowerCap"]), joules: None }, ram_rate: Some(3200.0), power, history: [wave(142.0, 8.0), wave(95.0, 3.0), wave(40.0, 9.0), wave(66.0, 2.0), wave(70.0, 3.0)], clock: "21:30".into() }
}
pub static SAMPLE: LazyLock<Arc<Now>> = LazyLock::new(|| Arc::new(sample()));

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    #[test]
    fn every_metric_reads_and_has_a_name() {
        // what needs the advanced sensors is not in the sample
        let missing = ["gpu.voltage", "gpu.memCtrl", "gpu.bus", "gpu.videoEngine", "gpu.pcieRx", "gpu.pcieTx", "gpu.d3dShared", "cpu.vcore"];
        for m in METRICS.iter() {
            assert_eq!(read(&m.id, &SAMPLE).is_none(), missing.contains(&m.id.as_str()), "{}", m.id);
            for l in [Lang::Pt, Lang::En] {
                assert_ne!(I18n::new(l).t(&m.key), m.key);
            }
            // nothing read: nothing shown, never a zero
            assert!(read(&m.id, &Now::default()).is_none(), "{}", m.id);
        }
    }
    #[test]
    fn layouts_survive_the_trip_and_bad_ones_are_tamed() {
        for p in PRESETS {
            let l = preset(p);
            let mut b = Layout::from_code(&l.code()).unwrap();
            assert_ne!(b.id, l.id);
            b.id = l.id.clone();
            assert_eq!(b, l);
        }
        let l = Layout::from_code(r##"{"name":"","scale":999,"anchor":"zz","theme":{"color":"url(x)","fontSize":1e9},"css":"body{}","widgets":[{"type":"nope"},{"type":"graph","height":-4,"series":[{"source":"x"}]},{"type":"value","metric":"none","decimals":9},{"type":"metrics","id":"a b","items":[{"metric":"rail.pcie.w"}]}]}"##).unwrap();
        assert_eq!((l.scale, l.anchor.as_str(), l.theme.color.as_str(), l.theme.font_size), (4.0, "tl", "#fafafa", 64.0));
        assert_eq!((l.widgets.len(), l.widgets[0].series[0].source.as_str(), l.widgets[1].metric.as_str(), l.widgets[1].decimals), (3, "frametime", "fps", Some(3.0)));
        assert!(!l.widgets[2].id.contains(' ') && l.css == "body{}");
        for bad in ["", "dhovl1:@@", "dhovl1:", "{}", "[1]", "{\"widgets\":3}"] {
            assert!(Layout::from_code(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn colours() {
        assert_eq!(color("#fff"), Some(Color32::WHITE));
        assert_eq!(color("rgba(34,211,238,.6)"), Some(Color32::from_rgba_unmultiplied(34, 211, 238, 153)));
        assert!(color("url(http://x)").is_none() && color("#zz").is_none() && color("rgb(1,2)").is_none());
    }
    #[test]
    fn every_preset_draws() {
        let mut h = egui_kittest::Harness::builder().with_size(vec2(900.0, 700.0)).build_ui(|ui| {
            dh_core::theme::install(ui.ctx());
            let t = I18n::new(Lang::En);
            for p in PRESETS.into_iter().chain(READY.map(|r| r.0)) {
                for n in [&SAMPLE, &LazyLock::new(|| Arc::new(Now::default()))] {
                    let r = ui.push_id((p, n.frames.is_some()), |ui| draw(ui, &ready(p), &t, n, 1.0, 1.0, None)).inner.rect;
                    assert!(r.width() > 10.0 && r.height() > 10.0, "{p}");
                }
            }
        });
        h.run_steps(3);
    }
    /// What a frame of each layout costs; with a folder in `DH_RASTER`, each in its place over a dusk and a day, to look at.
    #[test]
    fn pictures() {
        use crate::float::{Sky, place, scene};
        use crate::raster::shots;
        let (t, k, stage) = (I18n::new(Lang::Pt), 2.0, vec2(960.0, 540.0));
        let px = [stage.x, stage.y].map(|v| (v * k) as usize);
        for id in READY.map(|r| r.0).into_iter().chain(PRESETS) {
            let l = ready(id);
            let mut size = Vec2::ZERO;
            shots::frame([1, 1], 1.0, |ui| size = draw(ui, &l, &t, &SAMPLE, 1.0, 1.0, None).rect.size());
            assert!(size.x > 40.0 && size.x < 900.0 && size.y > 20.0 && size.y < 520.0, "{id} {size}");
            let own = [size.x.ceil() as usize, size.y.ceil() as usize];
            let (_, took) = shots::timed(own, 1.0, |ui| {
                draw(ui, &l, &t, &SAMPLE, 1.0, 1.0, None);
            });
            println!("{id} {own:?}: content {:?}, pixels {:?}", took[0], took[1]);
            for (name, sky) in [("dusk", Sky::Dusk), ("day", Sky::Day)].into_iter().filter(|_| std::env::var_os("DH_RASTER").is_some()) {
                let p = shots::frame(px, k, |ui| {
                    let all = Rect::from_min_size(Pos2::ZERO, stage);
                    scene(ui.painter(), all, sky);
                    let at = place(if l.theme.shape == "notch" { all } else { all.shrink(16.0) }, size, &l.anchor, Vec2::ZERO);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(4000.0, 4000.0))), |ui| draw(ui, &l, &t, &SAMPLE, 1.0, 1.0, None));
                });
                shots::save(&format!("{id}-{name}"), px, &p);
            }
        }
    }
    /// The box of a layout with these numbers, after it settled.
    fn boxes(id: &str, all: &[Now]) -> Vec<Vec2> {
        let sizes = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let at = std::rc::Rc::new(std::cell::Cell::new(0));
        let (out, now, l, all) = (sizes.clone(), at.clone(), ready(id), all.to_vec());
        let n = all.len();
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1600.0, 900.0)).build_ui(move |ui| {
            dh_core::theme::install(ui.ctx());
            let s = draw(ui, &l, &I18n::new(Lang::En), &all[now.get()], 1.0, 1.0, None).rect.size();
            out.borrow_mut().push(s);
        });
        (0..n).map(|i| {
            at.set(i);
            h.run_steps(4);
            *sizes.borrow().last().unwrap()
        }).collect()
    }
    /// What the readings can be at one moment and the next: nothing of it moves the box in the corner of the game.
    #[test]
    fn the_box_does_not_jump() {
        let with = |fps: f64, load: f32, temp: Option<f32>, watts: f32| {
            let mut n = sample();
            let f = n.frames.as_mut().unwrap();
            (f.fps, f.ms, f.low1, f.low01) = (fps, 1000.0 / fps, fps * 0.8, fps * 0.6);
            let mut s = Snapshot::clone(&n.snap);
            (s.cpu_load, s.cpu_temp, s.cpu_power) = (Some(load), temp, Some(watts));
            (s.gpus[0].load, s.gpus[0].temp, s.gpus[0].power) = (Some(load), temp, Some(watts));
            n.snap = Arc::new(s);
            n
        };
        let mut still = with(100.0, 50.0, Some(60.0), 100.0);
        still.frames = None;
        let mut blind = with(100.0, 50.0, None, 100.0);
        blind.snap = Arc::default();
        let all = [with(144.0, 99.0, Some(67.0), 138.0), with(100.0, 100.0, Some(70.0), 100.0), with(101.0, 7.0, Some(41.0), 9.0), with(240.0, 0.0, Some(35.0), 20.0), still, blind];
        let mut bad = vec![];
        for id in READY.map(|r| r.0).into_iter().chain(PRESETS) {
            let b = boxes(id, &all);
            println!("{id}: {:?}", b.iter().map(|b| (b.x, b.y)).collect::<Vec<_>>());
            for (i, s) in b.iter().enumerate() {
                if (s.x - b[0].x).abs() > 4.5 || (s.y - b[0].y).abs() > 1.0 {
                    bad.push(format!("{id} {i}: {s} instead of {}", b[0]));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
    #[test]
    fn a_line_has_holes_where_nothing_was_read() {
        let n = f32::NAN;
        assert_eq!(pieces(&[1.0, 2.0, n, n, 3.0]), [0..2, 4..5]);
        assert_eq!(pieces(&[n, 1.0]), [1..2]);
        assert!(pieces(&[n, n]).is_empty() && pieces(&[]).is_empty());
        // and they change neither the scale nor what the title says
        let l = Layout { widgets: vec![Widget { series: vec![Line { source: "gpu.temp".into(), color: "#fff".into() }], ..Widget::new("graph") }], ..Default::default() };
        let mut now = sample();
        now.history[3] = vec![60.0, n, 70.0, 71.0, n];
        let mut h = egui_kittest::Harness::builder().with_size(vec2(600.0, 200.0)).build_ui(move |ui| _ = draw(ui, &l, &I18n::new(Lang::En), &now, 1.0, 1.0, None));
        h.run_steps(2);
        use egui_kittest::kittest::Queryable as _;
        assert!(h.query_all_by_label_contains("60 – 71").count() == 2);
    }
    /// The CSS changes what is drawn; a broken one draws the plain layout.
    #[test]
    fn css_is_drawn() {
        let size = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let out = size.clone();
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1600.0, 900.0)).build_ui(move |ui| {
            dh_core::theme::install(ui.ctx());
            let t = I18n::new(Lang::En);
            let r: Vec<_> = ["", "#box.custom { padding: 40px; margin: 0 }", ".val { font-size: 2em } .w { border: 1px solid red; justify-content: flex-end; text-align: center }", "}} .val{{ font-size: 99px"].iter().map(|c| {
                let l = Layout { id: c.to_string(), css: c.to_string(), ..preset("rivatuner") };
                ui.push_id(c, |ui| draw(ui, &l, &t, &SAMPLE, 1.0, 1.0, None)).inner.rect.size()
            }).collect();
            *out.borrow_mut() = r;
        });
        h.run_steps(6);
        let s = size.borrow();
        assert!((s[1].x - s[0].x - 64.0).abs() < 1.0 && s[2].x > s[0].x * 1.3 && s[3] == s[0], "{s:?}");
    }
}
