//! What the overlay can show, the layouts made of it (the same JSON of the Electron editor) and how they are drawn.
use crate::css::{self, Area, At, Part, Sheet, Text, Tone};
use crate::frames::{Session, Stats};
use crate::power::Power;
use base64::Engine as _;
use dh_core::i18n::I18n;
use dh_core::sensors::{Gpu, Snapshot};
use eframe::egui::{self, Color32, FontId, Rect, Sense, Shape, Stroke, Ui, pos2, text::LayoutJob, text::TextFormat, vec2};
use serde::{Deserialize, Serialize};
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
    pub graph: Vec<f32>,
    pub session: Session,
    pub snap: Snapshot,
    pub nv: Nv,
    /// Memory transfers per second (MT/s), from the firmware tables.
    pub ram_rate: Option<f64>,
    pub power: Power,
    /// Last samples of fps, gpu, cpu, gpu temperature, cpu temperature.
    pub history: [Vec<f32>; 5],
    pub clock: String,
}
pub enum Val {
    N(f64),
    S(String),
}

pub struct Metric {
    pub id: String,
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
    let mut add = |group: &'static str, items: &[(&str, &'static str, usize)]| l.extend(items.iter().map(|(id, unit, digits)| Metric { id: id.to_string(), group, unit, digits: *digits, tone: None, star: false, prefix: "" }));
    add("fps", &[("fps", "FPS", 0), ("frametime", "ms", 1), ("low1", "", 0), ("low01", "", 0), ("maxFrame", "ms", 1), ("latency", "ms", 1), ("gpuBusy", "ms", 1), ("bound", "", 0), ("renderLatency", "ms", 1), ("presentMode", "", 0)]);
    add("gpu", &[("gpu.load", "%", 0), ("gpu.temp", "°C", 0), ("gpu.hotspot", "°C", 0), ("gpu.memJunction", "°C", 0), ("gpu.clock", "MHz", 0), ("gpu.memClock", "MHz", 0), ("gpu.power", "W", 0), ("gpu.powerPct", "%", 0), ("gpu.voltage", "V", 3), ("gpu.fanRpm", "RPM", 0), ("gpu.fanPct", "%", 0), ("gpu.vram", "GB", 2), ("gpu.vramTotal", "GB", 0), ("gpu.vramPct", "%", 0), ("gpu.memCtrl", "%", 0), ("gpu.name", "", 0), ("gpu.bus", "%", 0), ("gpu.videoEngine", "%", 0), ("gpu.encoder", "%", 0), ("gpu.decoder", "%", 0), ("gpu.pcie", "", 0), ("gpu.pcieRx", "MB/s", 0), ("gpu.pcieTx", "MB/s", 0), ("gpu.d3dShared", "MB", 0), ("gpu.powerLimit", "W", 0), ("gpu.energy", "kJ", 2), ("gpu.throttle", "", 0)]);
    add("cpu", &[("cpu.load", "%", 0), ("cpu.temp", "°C", 0), ("cpu.clock", "MHz", 0), ("cpu.clockMax", "MHz", 0), ("cpu.power", "W", 0), ("cpu.vcore", "V", 3), ("cpu.loadMax", "%", 0), ("cpu.name", "", 0)]);
    add("ram", &[("ram.used", "GB", 1), ("ram.total", "GB", 0), ("ram.load", "%", 0), ("ram.rate", "MT/s", 0), ("ram.base", "MHz", 0)]);
    add("session", &[("session.time", "", 0), ("session.avgFps", "", 1), ("session.minFps", "", 0), ("session.maxFps", "", 0), ("session.low1", "", 0), ("session.low01", "", 0), ("session.worst", "ms", 1), ("session.stdDev", "ms", 2), ("session.stutters", "", 0), ("session.frames", "", 0), ("session.renderMin", "ms", 1), ("session.renderAvg", "ms", 1), ("session.renderMax", "ms", 1)]);
    add("power", &[("pwr.fpsPerWatt", "FPS/W", 2), ("pwr.fpsPerWattAvg", "FPS/W", 2), ("pwr.jpf", "J", 2), ("pwr.jpfAvg", "J", 2), ("psu.load", "%", 0), ("psu.eff", "%", 0), ("psu.dc", "W", 0), ("psu.ac", "W", 0)]);
    for s in ["gpu", "cpuGpu", "withExtra"] {
        for (k, unit, digits, prefix) in [("hour", "", 2, "R$ "), ("day", "", 2, "R$ "), ("month", "", 2, "R$ "), ("year", "", 2, "R$ "), ("kwhDay", "kWh", 1, ""), ("kwhMonth", "kWh", 1, "")] {
            l.push(Metric { id: format!("cost.{s}.{k}"), group: "cost", unit, digits, tone: None, star: true, prefix });
        }
    }
    l.push(Metric { id: "clock".into(), group: "other", unit: "", digits: 0, tone: None, star: false, prefix: "" });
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
        "cpu.clockMax" => some(n.snap.cpu_clock)?,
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
fn series<'a>(id: &str, n: &'a Now) -> &'a [f32] {
    match id {
        "frametime" => &n.graph,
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
}
impl Default for Theme {
    fn default() -> Self {
        let s = |s: &str| s.to_string();
        Self { font_family: s(r#""Cascadia Mono", Consolas, "Segoe UI", monospace"#), font_size: 13.0, font_weight: 600.0, color: s("#fafafa"), label_color: s("#a1a1aa"), unit_color: s("#a1a1aa"), good: s("#4ade80"), warn: s("#fbbf24"), bad: s("#f87171"), background: s("#09090b"), background_opacity: 0.72, border: s(""), radius: 6.0, padding: 8.0, gap: 2.0, direction: s("column"), text_shadow: true }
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
pub const KINDS: [&str; 8] = ["metrics", "value", "graph", "bars", "stats", "text", "separator", "spacer"];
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
        self.keys.retain(|k| metric(k).is_some());
        self.keys.truncate(24);
        self.series.retain(|s| SERIES.iter().any(|x| x.0 == s.source));
        self.series.truncate(4);
        opt(&mut self.height, 1.0, 200.0);
        opt(&mut self.width, 0.0, 1200.0);
        opt(&mut self.line_width, 0.5, 6.0);
        opt(&mut self.columns, 1.0, 4.0);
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
        "overclocker" => json!({ "name": "Overclocker", "widgets": [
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
struct Pen<'a> {
    t: &'a I18n,
    n: &'a Now,
    th: &'a Theme,
    /// Multiplies every size.
    k: f32,
    sheet: Arc<Sheet>,
    /// Of the block being drawn.
    text: Text,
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
    fn put(&self, j: &mut LayoutJob, s: &str, t: &Text) {
        let size = t.size * self.k;
        let font_id = if t.mono {
            dh_core::theme::mono(size)
        } else if t.weight >= 600.0 {
            dh_core::theme::semibold(size)
        } else if t.weight >= 500.0 {
            dh_core::theme::medium(size)
        } else {
            FontId::proportional(size)
        };
        let back = t.back.gamma_multiply(t.opacity);
        j.append(s, 0.0, TextFormat { font_id, color: t.color.gamma_multiply(t.opacity), background: back, extra_letter_spacing: t.spacing * self.k, valign: egui::Align::BOTTOM, ..Default::default() });
    }
    fn show(&self, ui: &mut Ui, j: LayoutJob, look: &Text) -> f32 {
        if j.is_empty() {
            return 0.0;
        }
        let g = ui.painter().layout_job(j);
        let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
        if let Some(s) = look.shadow {
            let put = |d: egui::Vec2, c: Color32| ui.painter().add(egui::epaint::TextShape::new(r.min + (vec2(s.x, s.y) + d) * self.k, g.clone(), c).with_override_text_color(c));
            let c = s.color.gamma_multiply(look.opacity);
            if s.blur < 2.0 {
                put(egui::Vec2::ZERO, c);
            } else {
                // text cannot be blurred here: faint copies around it look like the glow
                for i in 0..12 {
                    let far = s.blur * if i % 2 == 0 { 0.12 } else { 0.28 };
                    put(egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 12.0) * far, c.gamma_multiply(0.13));
                }
            }
        }
        let text = g.text().to_string();
        ui.painter().galley(r.min, g, look.color);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text.clone()));
        r.width()
    }
    fn label(&self, ui: &mut Ui, s: &str, t: &Text) -> f32 {
        let mut j = LayoutJob::default();
        self.put(&mut j, s, t);
        self.show(ui, j, t)
    }
    /// The name of a value or block, with its own colour or the theme's.
    fn name(&self, w: &Widget, own: &str, head: bool, from: &Text) -> Text {
        let c = if self.text.own { self.text.color } else { self.c(&self.th.label_color, from.color) };
        self.part(w, Part::Label, None, head, from, |t| t.color = c, |t| t.color = color(own).unwrap_or(t.color))
    }
    fn small(&self, w: &Widget, part: Part, tone: Option<Tone>, head: bool, from: &Text) -> Text {
        self.part(w, part, tone, head, from, |t| (t.color, t.size) = (self.c(&self.th.unit_color, t.color), t.size * 0.78), |_| {})
    }
    fn value(&self, w: &Widget, i: &Item, size: Option<f32>) -> (LayoutJob, Text) {
        let mut j = LayoutJob::default();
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
        let Some(m) = m else {
            self.put(&mut j, "--", &look);
            return (j, look);
        };
        let prefix = i.prefix.as_deref().unwrap_or(m.prefix).trim();
        if !prefix.is_empty() {
            self.put(&mut j, &format!("{prefix} "), &self.small(w, Part::Prefix, tone, false, &look));
        }
        let (s, read) = match v {
            Some(Val::N(x)) => (format!("{x:.*}", i.decimals.map_or(m.digits, |d| d as usize)), true),
            Some(Val::S(s)) if m.id == "gpu.throttle" => (s.split(" · ").map(|k| self.t.t(&if k == "-" { "pwr.none".into() } else { format!("pwr.throttle.{k}") }).to_string()).collect::<Vec<_>>().join(" · "), true),
            Some(Val::S(s)) => (s, true),
            None => ("--".into(), false),
        };
        self.put(&mut j, &s, &look);
        let unit = i.unit.as_deref().unwrap_or(m.unit).trim();
        // the star stays even when the unit is hidden: an estimate never looks like a reading
        let star = if m.star && read { "*" } else { "" };
        if read && !(unit.is_empty() && star.is_empty()) {
            self.put(&mut j, &format!(" {unit}{star}"), &self.small(w, Part::Unit, tone, false, &look));
        }
        (j, look)
    }
    fn head(&self, ui: &mut Ui, w: &Widget, info: &str, width: f32) {
        if w.title.is_empty() && info.is_empty() {
            return;
        }
        let line = self.part(w, Part::Head, None, true, &self.text, |t| t.size *= 0.85, |_| {});
        ui.horizontal(|ui| {
            ui.set_width(width);
            self.label(ui, &w.title, &self.name(w, "", true, &line));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.label(ui, info, &self.small(w, Part::Unit, None, true, &line)));
        });
    }
    /// A line of `width` with its content at the left, in the middle or at the right. The content's size is the one of the last frame.
    fn line(&self, ui: &mut Ui, width: f32, at: f32, add: impl FnOnce(&mut Ui)) -> f32 {
        let id = ui.scope_id().with("line");
        let last: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
        ui.horizontal(|ui| {
            if at > 0.0 {
                ui.add_space(((width - last) * at).max(0.0));
            }
            let from = ui.cursor().min.x;
            add(ui);
            let now = (ui.min_rect().right() - from).max(0.0);
            if at > 0.0 && (now - last).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(id, now));
                ui.ctx().request_repaint();
            }
            now
        }).inner
    }
    fn graph(&self, ui: &mut Ui, w: &Widget, width: f32) {
        let width = w.width.filter(|x| *x > 0.0).map_or(width, |x| x * self.k);
        let first = series(&w.series[0].source, self.n);
        let info = if w.info != Some(false) && first.len() > 1 {
            let d = usize::from(w.series[0].source == "frametime");
            format!("{:.d$} – {:.d$}", first.iter().copied().fold(f32::MAX, f32::min), first.iter().copied().fold(0.0, f32::max))
        } else {
            String::new()
        };
        self.head(ui, w, &info, width);
        let (r, resp) = ui.allocate_exact_size(vec2(width, w.height.unwrap_or(40.0) * self.k), Sense::hover());
        let p = ui.painter().with_clip_rect(r);
        if w.grid != Some(false) {
            for i in 0..=2 {
                p.hline(r.x_range(), r.top() + r.height() * i as f32 / 2.0, Stroke::new(1.0, Color32::from_white_alpha(18)));
            }
        }
        let spec = SERIES.iter().find(|s| s.0 == w.series[0].source).expect("checked");
        let top = w.series.iter().flat_map(|s| series(&s.source, self.n)).copied().fold(spec.1, f32::max);
        for s in &w.series {
            let v = series(&s.source, self.n);
            if v.len() < 2 {
                continue;
            }
            let c = color(&s.color).unwrap_or(self.text.color).gamma_multiply(self.text.opacity);
            let at = |i: usize| pos2(r.left() + r.width() * i as f32 / (v.len() - 1) as f32, r.bottom() - ((v[i] - spec.2) / (top - spec.2)).clamp(0.0, 1.0) * (r.height() - 1.0));
            let pts: Vec<_> = (0..v.len()).map(at).collect();
            if w.fill == Some(true) {
                let mut m = egui::Mesh::default();
                for (i, q) in pts.iter().enumerate() {
                    m.colored_vertex(*q, c.gamma_multiply(0.22));
                    m.colored_vertex(pos2(q.x, r.bottom()), c.gamma_multiply(0.22));
                    if i > 0 {
                        let b = i as u32 * 2;
                        m.add_triangle(b - 2, b - 1, b);
                        m.add_triangle(b - 1, b, b + 1);
                    }
                }
                p.add(Shape::mesh(m));
            }
            p.add(Shape::line(pts, Stroke::new(w.line_width.unwrap_or(1.5) * self.k, c)));
        }
        let label = format!("{} {info}", w.title);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label.clone()));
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
    fn stats(&self, ui: &mut Ui, w: &Widget, gap: Option<(f32, f32)>) {
        let cols = w.columns.unwrap_or(2.0) as usize;
        let (y, x) = gap.unwrap_or((1.0, 12.0));
        egui::Grid::new(&w.id).num_columns(cols * 2).spacing(vec2(x, y) * self.k).min_col_width(0.0).show(ui, |ui| {
            for (i, k) in w.keys.iter().enumerate() {
                self.label(ui, self.t.t(&format!("ovle.m.{k}")), &self.name(w, "", false, &self.text));
                let (j, look) = self.value(w, &Item { metric: k.clone(), ..Default::default() }, None);
                self.show(ui, j, &look);
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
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
        let inside = (width - around).max(1.0);
        let filled = !row && (area.back != Color32::TRANSPARENT || area.border.is_some() || area.shadow.is_some());
        let gap = area.gap.map_or(self.text.size * if w.kind == "value" { 0.4 } else { 0.8 }, |g| g.1) * self.k;
        let used = ui.scope(|ui| {
            ui.multiply_opacity(area.opacity.unwrap_or(1.0));
            framed(ui, &area, f, self.k, |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, 0.0);
                if filled {
                    ui.set_min_width(inside);
                }
                let side = if row { 0.0 } else { area.justify.unwrap_or(0.0) };
                match w.kind.as_str() {
                    "metrics" => self.line(ui, inside, side, |ui| {
                        if !w.label.is_empty() || !row {
                            let look = self.name(w, &w.label_color, false, &self.text);
                            let used = self.label(ui, &w.label, &look);
                            // names of the same column end together
                            let left = look.size * 2.9 * self.k - used;
                            if left > 0.0 && !row {
                                ui.add_space(left - if used == 0.0 { ui.spacing().item_spacing.x } else { 0.0 });
                            }
                        }
                        for i in &w.items {
                            let (j, look) = self.value(w, i, i.size);
                            self.show(ui, j, &look);
                        }
                    }),
                    "value" => self.line(ui, inside, side, |ui| {
                        let mut i = w.item();
                        // "144 FPS" with the name beside it does not say FPS twice
                        if i.unit.is_none() && !w.label.is_empty() {
                            i.unit = Some(String::new());
                        }
                        let (j, look) = self.value(w, &i, Some(w.size.unwrap_or(28.0)));
                        self.show(ui, j, &look);
                        self.label(ui, &w.label, &self.name(w, "", false, &self.text));
                    }),
                    "graph" => {
                        self.graph(ui, w, inside);
                        0.0
                    }
                    "bars" => {
                        self.bars(ui, w, inside);
                        0.0
                    }
                    "stats" => ui.scope(|ui| self.stats(ui, w, area.gap)).response.rect.width(),
                    "text" => self.line(ui, inside, if row { 0.0 } else { self.text.align }, |ui| {
                        self.label(ui, &w.text, &self.text);
                    }),
                    "separator" => {
                        let (r, _) = ui.allocate_exact_size(vec2(inside, 7.0 * self.k), Sense::hover());
                        let c = if self.text.own { self.text.color } else { self.c(&self.th.label_color, self.text.color) };
                        ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, c.gamma_multiply(0.3)));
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
/// The box of an element, and how much wider than its content it is.
fn frame(a: &Area, k: f32) -> (egui::Frame, f32) {
    let side = |v: [f32; 4], more: [f32; 4]| {
        let x = |i: usize| ((v[i] + more[i]) * k).round().clamp(0.0, 127.0) as i8;
        egui::Margin { top: x(0), right: x(1), bottom: x(2), left: x(3) }
    };
    let mut f = egui::Frame::new().fill(a.back).corner_radius((a.radius * k).clamp(0.0, 255.0) as u8).inner_margin(side(a.pad, [0.0; 4])).outer_margin(side(a.margin, [0.0; 4]));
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
/// The layout's CSS, read again only when it changes: the overlay draws many times a second.
pub fn sheet(ctx: &egui::Context, l: &Layout) -> Arc<Sheet> {
    let id = egui::Id::unique(("overlay css", &l.id));
    if let Some((_, s)) = ctx.data(|d| d.get_temp::<(String, Arc<Sheet>)>(id)).filter(|x| x.0 == l.css) {
        return s;
    }
    let s = Arc::new(css::parse(&l.css));
    ctx.data_mut(|d| d.insert_temp(id, (l.css.clone(), s.clone())));
    s
}

/// Draws the layout at the cursor and returns the box it took. `scale` multiplies the layout's own.
pub fn draw(ui: &mut Ui, l: &Layout, t: &I18n, n: &Now, scale: f32, opacity: f32) -> Rect {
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
    let (f, _) = frame(&area, k);
    let mut pen = Pen { t, n, th, k, sheet, text };
    ui.scope(|ui| {
        ui.multiply_opacity(l.opacity * opacity * area.opacity.unwrap_or(1.0));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.spacing_mut().interact_size = vec2(0.0, 0.0);
        framed(ui, &area, f, k, |ui| {
            // graphs are as wide as the widest line of text, measured in the last frame
            let id = ui.scope_id().with(("overlay width", &l.id));
            let last: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
            let width = if row { 120.0 * k } else { last.max(180.0 * k) };
            let mut widest: f32 = 0.0;
            let mut all = |ui: &mut Ui| {
                for w in l.widgets.iter().filter(|w| !w.hidden) {
                    widest = widest.max(ui.push_id(&w.id, |ui| pen.block(ui, w, width)).inner);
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
            if (widest - last).abs() > 4.0 {
                ui.data_mut(|d| d.insert_temp(id, widest));
                ui.ctx().request_repaint();
            }
        }).response.rect
    }).inner
}
/// Name of a metric for lists, with the star of the ones that are not readings.
pub fn name(t: &I18n, m: &Metric) -> String {
    format!("{}{}", t.t(&format!("ovle.m.{}", m.id)), if m.star { "*" } else { "" })
}

/// Believable numbers for the preview while no game is being measured. The screen says they are samples.
pub fn sample() -> Now {
    use crate::frames::{Frame, Window};
    let (mut w, mut s) = (Window::default(), Session::default());
    for i in 0..3000 {
        let ms = 6.9 + (i as f64 / 6.0).sin() * 0.5 + if i % 470 == 0 { 9.0 } else { 0.0 };
        let f = Frame { pid: 1, mode: "Hardware: Independent Flip".into(), ms, gpu: Some(6.6), latency: Some(18.4), render: Some(2.1) };
        w.push(&f);
        s.push(&f);
    }
    let wave = |b: f32, a: f32| (0..120).map(|i| b + (i as f32 / 9.0).sin() * a).collect::<Vec<f32>>();
    let gpu = Gpu { name: "GeForce RTX".into(), load: Some(97.0), temp: Some(67.0), clock: Some(2805.0), mem_clock: Some(14001.0), power: Some(138.0), power_limit: Some(145.0), fan: Some(52.0), vram_used: Some(6_732_000_000), vram_total: Some(8_546_000_000), driver: String::new(), hotspot: Some(79.0), mem_temp: Some(72.0), fan_rpm: Some(1640.0) };
    let snap = Snapshot { ready: true, cpu_name: "Ryzen".into(), cpu_load: Some(41.0), cores: vec![88.0, 34.0, 72.0, 21.0, 65.0, 40.0, 58.0, 12.0, 47.0, 30.0, 97.0, 25.0, 36.0, 18.0, 52.0, 29.0], cpu_clock: Some(4650.0), ram_used: 19_756_000_000, ram_total: 34_359_738_368, gpus: vec![gpu], cpu_temp: Some(71.0), cpu_power: Some(62.0), ..Default::default() };
    let frames = w.stats();
    let mut e = crate::power::Energy::default();
    e.push(0.0, Some(138.0), Some(62.0), None);
    e.push(5.0, Some(138.0), Some(62.0), None);
    let power = crate::power::power(&Default::default(), ("GeForce RTX", "Ryzen"), Some(138.0), Some(62.0), frames.as_ref().map(|f| f.fps), 700, &e);
    Now { frames, graph: w.graph(), session: s, snap, nv: Nv { pcie: Some((4, 16)), encoder: Some(0.0), decoder: Some(0.0), limits: Some(vec!["swPowerCap"]), joules: None }, ram_rate: Some(3200.0), power, history: [wave(142.0, 8.0), wave(95.0, 3.0), wave(40.0, 9.0), wave(66.0, 2.0), wave(70.0, 3.0)], clock: "21:30".into() }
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
                let k = format!("ovle.m.{}", m.id);
                assert_ne!(I18n::new(l).t(&k), k);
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
            for p in PRESETS {
                for n in [&SAMPLE, &LazyLock::new(|| Arc::new(Now::default()))] {
                    let r = ui.push_id((p, n.frames.is_some()), |ui| draw(ui, &preset(p), &t, n, 1.0, 1.0)).inner;
                    assert!(r.width() > 10.0 && r.height() > 10.0, "{p}");
                }
            }
        });
        h.run_steps(3);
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
                ui.push_id(c, |ui| draw(ui, &l, &t, &SAMPLE, 1.0, 1.0)).inner.size()
            }).collect();
            *out.borrow_mut() = r;
        });
        h.run_steps(6);
        let s = size.borrow();
        assert!((s[1].x - s[0].x - 64.0).abs() < 1.0 && s[2].x > s[0].x * 1.3 && s[3] == s[0], "{s:?}");
    }
}
