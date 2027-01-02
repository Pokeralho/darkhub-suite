//! The parts of this PC at work: how hot, how fast, how full. Also its processes, the alerts and the recording.
use crate::facts::{self, Facts};
use crate::stress::{self, End, Test};
use crate::watch::{self, Alerts};
use crate::{disk_map, installer};
use dh_core::chart::{self, Line, Look};
use dh_core::history::{Bucket, Metric, stats};
use dh_core::i18n::{I18n, Lang};
use dh_core::sensors::lhm::Driver;
use dh_core::sensors::{Drive, Gpu, Heat, Of, Sensors, Snapshot, State, short_name};
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Background, Cx, motion, nav, sys};
use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, Response, RichText, Role, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Overview,
    Temps,
    Cpu,
    Gpu,
    Ram,
    Storage,
    Network,
    Procs,
    History,
    Latency,
    Sensors,
    System,
}
impl Tab {
    /// What belongs together: how the PC is, its parts, what makes it work now and before, and the fine print.
    const MENU: [&[Tab]; 4] = [&[Tab::Overview, Tab::Temps], &[Tab::Cpu, Tab::Gpu, Tab::Ram, Tab::Storage, Tab::Network], &[Tab::Procs, Tab::Latency, Tab::History], &[Tab::Sensors, Tab::System]];
    fn about(self, t: &I18n) -> (&'static str, &'static str) {
        match self {
            Tab::Overview => ("Activity", t.tx("Visão geral", "Overview")),
            Tab::Temps => ("Thermometer", t.tx("Temperaturas", "Temperatures")),
            Tab::Cpu => ("Cpu", t.tx("Processador", "Processor")),
            Tab::Gpu => ("Gpu", t.tx("Vídeo", "Graphics")),
            Tab::Ram => ("MemoryStick", t.tx("Memória", "Memory")),
            Tab::Storage => ("HardDrive", t.tx("Discos", "Drives")),
            Tab::Network => ("Network", t.tx("Rede", "Network")),
            Tab::Procs => ("AppWindow", t.tx("Processos", "Processes")),
            Tab::History => ("Bell", t.tx("Histórico", "History")),
            Tab::Latency => ("Clock", t.tx("Latência", "Latency")),
            Tab::Sensors => ("List", t.tx("Sensores", "Sensors")),
            Tab::System => ("Board", t.tx("Placa-mãe", "Motherboard")),
        }
    }
}

/// What the history shows: its last moment, the choice of the person, how many seconds that really is, and the lines.
type Past = (f64, u32, f64, Vec<(Metric, Vec<Option<Bucket>>)>);

#[derive(Default)]
pub struct Page {
    tab: Tab,
    facts: Option<Facts>,
    facts_job: Job<Facts>,
    live_job: Job<(Vec<facts::Card>, Vec<facts::Screen>, Vec<facts::Adapter>)>,
    live_at: Option<Instant>,
    copied: Option<Instant>,
    /// Another page to open, and its part.
    go: Option<(&'static str, String)>,
    // processes
    filter: String,
    by_mem: bool,
    /// The order on screen, by number of process. It holds still while the pointer is over the list.
    order: Vec<u32>,
    over: bool,
    /// The one whose button has the keyboard.
    focus: Option<u32>,
    ending: Option<(u32, String)>,
    end_job: Job<(String, Result<(), String>)>,
    ended: Option<(String, Result<(), String>)>,
    // history
    minutes: u32,
    past: Option<Past>,
    saving: Ask<std::path::PathBuf>,
    measure: crate::session::Panel,
    // the rest
    /// The parts of "all sensors" that a click opened or closed.
    open: HashMap<usize, bool>,
    find: String,
    find_driver: String,
    virtuals: bool,
    stress_minutes: u64,
    install_ask: bool,
    install: Job<Result<bool, String>>,
    installed: Option<Result<bool, String>>,
    failed: Option<String>,
}

fn opt(t: &I18n, v: Option<f32>, digits: usize, unit: &str) -> String {
    v.map_or("--".into(), |v| format!("{}{}{unit}", t.num(f64::from(v), digits), if unit == "%" { "" } else { " " }))
}
fn ghz(t: &I18n, v: Option<f32>) -> String {
    opt(t, v.map(|v| v / 1000.0), 2, "GHz")
}
fn rate(t: &I18n, v: Option<f64>) -> String {
    v.map_or("--".into(), |v| format!("{}/s", t.bytes(v)))
}
pub fn say(t: &I18n, m: Metric, v: Option<f32>) -> String {
    match m.unit() {
        "B/s" => rate(t, v.map(f64::from)),
        _ if m == Metric::CpuClock => ghz(t, v),
        "%" => opt(t, v, if m == Metric::Kernel { 2 } else { 0 }, "%"),
        u => opt(t, v, 0, u),
    }
}
/// The least the scale shows: without it a quiet line would look like a storm. `None`: 0 to 100%.
fn least(m: Metric) -> Option<f32> {
    match m.unit() {
        "%" if m != Metric::Kernel => None,
        "%" => Some(5.0),
        "°C" => Some(100.0),
        "MHz" => Some(1000.0),
        "W" => Some(50.0),
        _ => Some(100_000.0),
    }
}
/// The icon and the colour of the part that a reading belongs to.
pub fn look(m: Metric) -> (&'static str, Color32) {
    match m {
        Metric::CpuLoad => ("Cpu", part::cpu()),
        Metric::GpuLoad => ("Gpu", part::gpu()),
        Metric::RamUsed => ("MemoryStick", part::ram()),
        Metric::DiskActivity => ("HardDrive", part::disk()),
        Metric::DiskTemp => ("Thermometer", part::disk()),
        Metric::CpuTemp => ("Thermometer", part::cpu()),
        Metric::GpuTemp | Metric::GpuHotspot => ("Thermometer", part::gpu()),
        Metric::CpuClock => ("Gauge", part::cpu()),
        Metric::GpuClock => ("Gauge", part::gpu()),
        Metric::CpuPower => ("Zap", part::cpu()),
        Metric::GpuPower => ("Zap", part::gpu()),
        Metric::Kernel => ("Clock", part::cpu()),
        Metric::NetDown => ("Download", part::net()),
        Metric::NetUp => ("Upload", part::ram()),
    }
}
fn of(o: Of) -> (&'static str, Color32) {
    match o {
        Of::Cpu => ("Cpu", part::cpu()),
        Of::Gpu => ("Gpu", part::gpu()),
        Of::Drive => ("HardDrive", part::disk()),
        Of::Memory => ("MemoryStick", part::ram()),
        Of::Board => ("Board", P.soft),
    }
}

/// The plate of a card. `link`: a click on it opens something, and it shows its light under the pointer.
fn board(ui: &mut Ui, tall: f32, link: Option<Color32>, say: &str) -> (Rect, Response) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), if link.is_some() { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(if link.is_some() { Role::Button } else { Role::Label }, true, say));
    if ui.is_rect_visible(r) {
        match link {
            Some(tint) => { ui::surface(ui, r, &resp, tint, false); }
            None => { ui.painter().add(ui::plate(r, P.card, P.line)); }
        }
    }
    (r, resp)
}
/// Where the chart of a card goes, under its name and its number.
fn under_title(r: Rect) -> Rect {
    Rect::from_min_max(pos2(r.left() + 14.0, r.top() + 68.0), r.max - vec2(14.0, 10.0))
}
/// One sentence with the icon of what it is about.
fn note(ui: &mut Ui, icon: &'static str, tint: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui::icon(ui, icon, 15.0, tint);
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(P.text)).wrap());
    });
}
/// The head of a card: what it is, with its icon.
fn headline(ui: &mut Ui, icon: &'static str, tint: Color32, name: &str, line: &str, right: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 44.0), Layout::left_to_right(Align::Center), |ui| {
        ui::at_right(ui, right);
        ui::glyph(ui, icon, tint, 42.0);
        ui.add_space(4.0);
        ui::lines(ui, name, line);
    });
}
/// The name of a reading at the top of its card.
fn title(ui: &Ui, r: Rect, icon: &'static str, tint: Color32, name: &str) {
    ui::icon_at(ui, icon, r.min + vec2(21.0, 20.0), 14.0, tint);
    let g = ui::text_in(ui, name, FontId::proportional(12.0), P.muted, r.width() - 50.0, 1);
    ui.painter().galley(r.min + vec2(36.0, 20.0 - g.size().y / 2.0), g, P.muted);
}
/// Lines of the last `seconds` inside a card.
fn draw(ui: &Ui, cx: &Cx, r: Rect, over: &Response, lines: &[(Metric, Color32)], seconds: f64, limit: Option<f32>) {
    let (t, now, m) = (cx.t, cx.sensors.now(), lines[0].0);
    let lines: Vec<Line> = {
        let g = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner());
        lines.iter().map(|(m, tint)| Line { samples: g.1.window(*m, now - 3.0 - seconds), tint: *tint }).collect()
    };
    chart::paint(ui, r, over, t, &Look { now, seconds, least: least(m), limit, axis: seconds > 120.0, say: &|v| say(t, m, Some(v)) }, &lines);
}

/// A reading on a card: what it is, how much now and what it did lately.
struct Plot<'a> {
    metric: Metric,
    name: &'a str,
    value: String,
    detail: String,
    /// Too hot: a warning takes the place of the icon.
    state: State,
    seconds: f64,
    limit: Option<f32>,
    /// A click on it opens its part.
    link: bool,
}
impl<'a> Plot<'a> {
    fn new(t: &'a I18n, s: &Snapshot, metric: Metric) -> Self {
        Self { metric, name: t.t(metric.key()), value: say(t, metric, s.row()[metric as usize]), detail: String::new(), state: State::Unknown, seconds: 60.0, limit: None, link: false }
    }
    /// With the limits that its temperature is judged by.
    fn heat(mut self, t: &I18n, h: Option<&Heat>) -> Self {
        if let Some(h) = h {
            (self.state, self.limit) = (h.state(), Some(h.hot));
            self.detail = t.tx("limite {n} °C", "limit {n} °C").replace("{n}", &t.num(h.hot.into(), 0));
        }
        self
    }
    fn show(self, ui: &mut Ui, cx: &Cx, tall: f32) -> Response {
        let (icon, tint) = look(self.metric);
        let (r, resp) = board(ui, tall, self.link.then_some(tint), &format!("{}: {}. {}", self.name, self.value, self.detail));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let alert = self.state >= State::Attention;
        title(ui, r, if alert { "AlertTriangle" } else { icon }, if alert { self.state.color() } else { tint }, self.name);
        let v = ui::text_in(ui, &self.value, theme::mono(19.0), if self.state == State::Failing { P.bad } else { P.strong }, r.width() - 28.0, 1);
        let left = r.width() - 40.0 - v.size().x;
        let base = r.top() + 32.0 + v.size().y;
        ui.painter().galley(pos2(r.left() + 14.0, r.top() + 32.0), v, P.strong);
        if !self.detail.is_empty() && left > 40.0 {
            let d = ui::text_in(ui, &self.detail, FontId::proportional(11.5), P.muted, left, 1);
            ui.painter().galley(pos2(r.right() - 14.0 - d.size().x, base - d.size().y - 1.5), d, P.muted);
        }
        draw(ui, cx, under_title(r), &resp, &[(self.metric, tint)], self.seconds, self.limit);
        resp
    }
}

/// What comes and what goes, in one chart.
fn traffic(ui: &mut Ui, cx: &Cx, s: &Snapshot, tall: f32, link: bool) -> Response {
    let t = cx.t;
    let l = [(t.tx("Baixando", "Receiving"), s.net_down, look(Metric::NetDown).1), (t.tx("Enviando", "Sending"), s.net_up, look(Metric::NetUp).1)];
    let (r, resp) = board(ui, tall, link.then_some(part::net()), &l.iter().map(|(n, v, _)| format!("{n} {}", rate(t, *v))).collect::<Vec<_>>().join(", "));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    title(ui, r, "Network", part::net(), t.tx("Internet e rede", "Internet and network"));
    let mut x = r.left() + 14.0;
    for (name, v, tint) in l {
        let v = ui::text_in(ui, &rate(t, v), theme::mono(16.0), P.strong, r.width() / 2.0 - 20.0, 1);
        let n = ui::text_in(ui, name, FontId::proportional(11.5), P.muted, 90.0, 1);
        let y = r.top() + 44.0;
        ui.painter().circle_filled(pos2(x + 4.0, y), 3.5, tint);
        ui.painter().galley(pos2(x + 14.0, y - n.size().y / 2.0), n.clone(), P.muted);
        ui.painter().galley(pos2(x + 22.0 + n.size().x, y - v.size().y / 2.0), v, P.strong);
        x += (r.width() / 2.0).min(230.0);
    }
    draw(ui, cx, under_title(r), &resp, &[(Metric::NetDown, l[0].2), (Metric::NetUp, l[1].2)], 60.0, None);
    resp
}

/// Every thread of the processor as a column: one that is full shows here even when the average is low.
fn columns(ui: &mut Ui, t: &I18n, s: &Snapshot, tall: f32) -> Response {
    let n = s.cores.len();
    let name = t.tx("Núcleos do processador", "Cores of the processor");
    let what = format!("{} {}  ·  {n} threads", s.cores_physical.map_or("--".into(), |c| c.to_string()), t.tx("núcleos", "cores"));
    let (r, resp) = board(ui, tall, Some(part::cpu()), &format!("{name}: {what}"));
    if !ui.is_rect_visible(r) || n == 0 {
        return resp;
    }
    title(ui, r, "Cpu", part::cpu(), name);
    let g = ui::text_in(ui, &what, FontId::proportional(11.5), P.muted, r.width() / 2.0, 1);
    ui.painter().galley(pos2(r.right() - 24.0 - g.size().x, r.top() + 20.0 - g.size().y / 2.0), g, P.muted);
    let at = Rect::from_min_max(pos2(r.left() + 14.0, r.top() + 40.0), r.max - vec2(14.0, 12.0));
    let gap = if n > 32 { 2.0 } else { 4.0 };
    let w = (at.width() + gap) / n as f32;
    let over = resp.hover_pos().map(|p| ((p.x - at.left()) / w) as usize).filter(|i| *i < n);
    for (i, v) in s.cores.iter().enumerate() {
        let c = Rect::from_min_size(pos2(at.left() + w * i as f32, at.top()), vec2(w - gap, at.height()));
        ui.painter().rect_filled(c, 3.0, P.line.gamma_multiply(if over == Some(i) { 1.0 } else { 0.55 }));
        let v = ui::calm(ui, resp.id.with(("core", i)), v / 100.0).clamp(0.0, 1.0);
        ui.painter().rect_filled(c.with_min_y(c.bottom() - (c.height() * v).max(2.0)), 3.0, part::cpu().gamma_multiply(0.45 + 0.55 * v));
    }
    match over {
        Some(i) => resp.on_hover_text_at_pointer(format!("Thread {}: {}", i + 1, opt(t, Some(s.cores[i]), 0, "%"))),
        None => resp,
    }
}

/// A volume without room stops programs and updates. A hundred GB are room enough, whatever part of a big disk they are.
fn room(free: u64, total: u64) -> State {
    const GB: u64 = 1 << 30;
    let part = free as f64 / total.max(1) as f64;
    if total == 0 { State::Unknown } else if part < 0.05 && free < 25 * GB { State::Failing } else if part < 0.1 && free < 100 * GB { State::Attention } else { State::Healthy }
}

/// One temperature on a line: its part and which place of it, a bar where both its limits are marked, and the number.
fn heat_line(ui: &Ui, t: &I18n, r: Rect, h: &Heat, name: &str, spot: &str, name_wide: f32) {
    let (s, (icon, tint)) = (h.state(), of(h.of));
    let c = if s >= State::Attention { s.color() } else { tint };
    let y = r.center().y;
    ui::icon_at(ui, icon, pos2(r.left() + 8.0, y), 15.0, c);
    let n = ui::text_in(ui, name, FontId::proportional(12.5), P.text, name_wide, 1);
    let end = r.left() + 26.0 + n.size().x;
    ui.painter().galley(pos2(r.left() + 26.0, y - n.size().y / 2.0), n, P.text);
    if !spot.is_empty() {
        let g = ui::text_in(ui, spot, FontId::proportional(11.5), P.muted, r.left() + 26.0 + name_wide - end - 8.0, 1);
        if g.size().x > 20.0 {
            ui.painter().galley(pos2(end + 8.0, y - g.size().y / 2.0), g, P.muted);
        }
    }
    let v = ui::text_in(ui, &opt(t, Some(h.value), 0, "°C"), theme::mono(14.0), if s == State::Failing { P.bad } else { P.strong }, 70.0, 1);
    let bar = Rect::from_min_max(pos2(r.left() + 38.0 + name_wide, y - 3.0), pos2(r.right() - 74.0, y + 3.0));
    ui.painter().galley(pos2(r.right() - v.size().x, y - v.size().y / 2.0), v, P.strong);
    let x = |v: f32| bar.left() + bar.width() * (v / 110.0).clamp(0.0, 1.0);
    ui.painter().rect_filled(bar, 3.0, P.line);
    let v = ui::calm(ui, ui.scope_id().with(("heat", watch::heat_id(h))), h.value / 110.0) * 110.0;
    ui.painter().rect_filled(bar.with_max_x(x(v)), 3.0, c);
    for l in [h.warm, h.hot] {
        ui.painter().vline(x(l), bar.top() - 3.0..=bar.bottom() + 3.0, Stroke::new(1.0, P.faint));
    }
}
/// Where in the part it was read, when more than one place of it is on the list.
fn place<'a>(t: &'a I18n, h: &Heat, list: &[&Heat]) -> &'a str {
    match h.spot {
        Some(s) => t.tx(s[0], s[1]),
        None if list.iter().any(|x| x.of == h.of && x.name == h.name && x.spot.is_some()) => t.tx("núcleo", "core"),
        None => "",
    }
}
fn limits(t: &I18n, h: &Heat) -> String {
    format!("{} {} °C, {} {} °C\n{}", t.tx("Quente a partir de", "Hot from"), t.num(h.warm.into(), 0), t.tx("crítico a partir de", "critical from"), t.num(h.hot.into(), 0), if h.own { t.tx("Limites informados pela própria peça.", "Limits given by the part itself.") } else { t.tx("Limites usuais para este tipo de peça.", "Usual limits for this kind of part.") })
}

/// The driver is there and does not open: what may be in the way, and the way out.
pub(crate) fn blocked(t: &I18n) -> &str {
    t.tx("O driver PawnIO está instalado, mas o Windows ou um anticheat não o deixa abrir. Feche o jogo e o anticheat ou reinicie o PC. A Integridade da memória também pode barrar drivers.", "The PawnIO driver is installed, but Windows or an anti-cheat does not let it open. Close the game and the anti-cheat or restart the PC. Memory integrity may also block drivers.")
}
pub(crate) fn unsupported(t: &I18n) -> &str {
    t.tx("Este PC não consegue usar o driver PawnIO: ele pede um processador Intel ou AMD e o Windows 10 1809 ou mais novo. O resto continua funcionando.", "This PC cannot use the PawnIO driver: it needs an Intel or AMD processor and Windows 10 1809 or newer. Everything else goes on working.")
}
/// The code of Windows, for who asks for help.
pub(crate) fn code(t: &I18n, error: u32) -> String {
    t.tx("erro {n}", "error {n}").replace("{n}", &error.to_string())
}

/// Why there is no temperature of the processor.
enum Blind {
    Off,
    Waiting,
    Driver,
    Blocked(Option<u32>),
    Unsupported,
    Failed(String),
    NoSensor,
}
fn blind(s: &Snapshot, x: &Sensors) -> Option<Blind> {
    if s.cpu_temp.is_some() {
        return None;
    }
    Some(if !x.advanced.enabled() {
        Blind::Off
    } else {
        match &s.advanced {
            None => x.advanced.error().map_or(Blind::Waiting, Blind::Failed),
            Some(a) if a.driver == Driver::Missing => Blind::Driver,
            Some(a) if a.driver == Driver::Blocked => Blind::Blocked(a.driver_error),
            Some(a) if a.driver == Driver::Unsupported => Blind::Unsupported,
            Some(a) if !a.ring0 => Blind::Failed(String::new()),
            Some(_) => Blind::NoSensor,
        }
    })
}
impl Blind {
    fn text(&self, t: &I18n) -> String {
        match self {
            Blind::Off => t.tx("Os sensores avançados estão desligados.", "The advanced sensors are off.").into(),
            Blind::Waiting => t.tx("Lendo a temperatura...", "Reading the temperature...").into(),
            Blind::Driver => t.tx("O processador só conta a temperatura a um driver, o PawnIO.", "The processor only tells its temperature to a driver, PawnIO.").into(),
            Blind::Blocked(_) => blocked(t).into(),
            Blind::Unsupported => unsupported(t).into(),
            Blind::Failed(e) => format!("{} {e}", t.tx("O leitor de sensores não respondeu.", "The sensor reader did not answer.")).trim_end().into(),
            Blind::NoSensor => t.tx("Este processador não informa a temperatura.", "This processor does not tell its temperature.").into(),
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        watch::start();
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        Some(Background { on: watch::with(|s| s.alerts().on), line: t.tx("Avisa quando o processador, a placa de vídeo ou um disco esquenta demais", "Warns when the processor, the graphics card or a drive gets too hot").into() })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        self.failed = watch::with(|w| w.set_alerts(Alerts { on, ..w.alerts() })).err().map(|e| e.to_string());
    }
    fn choose(&mut self, on: bool, _: &I18n, ctx: &egui::Context) -> bool {
        if watch::with(|w| w.alerts().on) != on {
            self.set_background(on, ctx);
        }
        // not written (the disk, or a file that could not be read): it is asked again
        watch::with(|w| w.alerts().on) == on
    }

    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "overview" => Tab::Overview,
            "cpu" => Tab::Cpu,
            "gpu" | "displays" => Tab::Gpu,
            "ram" | "memory" => Tab::Ram,
            "storage" | "disks" => Tab::Storage,
            "network" => Tab::Network,
            "temps" => Tab::Temps,
            "history" | "alerts" => Tab::History,
            "latency" => Tab::Latency,
            "procs" | "processes" => Tab::Procs,
            "sensors" => Tab::Sensors,
            "os" | "mobo" | "system" => Tab::System,
            _ => return,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.collect(&ctx, cx);
        // a copy: the thread of the sensors never waits for the screen
        let s = cx.sensors.snapshot();
        ui::head(ui, t, |ui| {
            // without the parts the report would be half empty
            if ui::act(ui, "Clipboard", t.tx("Copiar relatório", "Copy report"), self.facts.is_some() && s.ready).clicked() {
                ctx.copy_text(report(t, &s, self.facts.as_ref().unwrap_or(&Facts::default())));
                self.copied = Some(Instant::now());
            }
            if ui::act(ui, "Overlay", t.tx("Mostrar no jogo", "Show in the game"), true).clicked() {
                self.go = Some(("overlay", String::new()));
            }
            if let Some(left) = self.copied.and_then(|c| Duration::from_secs(4).checked_sub(c.elapsed())) {
                ui.label(RichText::new(t.tx("Copiado", "Copied")).color(P.soft));
                ui::icon(ui, "Check", 14.0, P.ok);
                ctx.request_repaint_after(left);
            }
        });
        let before = self.tab;
        let mut tab = before;
        let mut items = vec![];
        for group in Tab::MENU {
            if !items.is_empty() {
                items.push((group[0], "", ""));
            }
            items.extend(group.iter().map(|x| (*x, x.about(t).0, x.about(t).1)));
        }
        ui::side(ui, &mut tab, &items, |ui, now| {
            if s.ready {
                self.part(ui, cx, &s, now);
            } else {
                disk_map::cells(ui, 236.0, 4, |ui, _| { ui::skeleton(ui, vec2(ui.available_width(), 158.0)); });
                ui::grid(ui, 400.0, 2, |ui, _| { ui::skeleton(ui, vec2(ui.available_width(), 190.0)); });
            }
        });
        if tab != before {
            self.tab = tab;
        }
        self.questions(&ctx, t);
        if let Some((page, tab)) = self.go.take() {
            nav::go_to(cx, page, &tab);
        }
    }

    /// A measurement that is being made ends here and is kept.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        Some(Box::new(|| _ = crate::session::stop()))
    }
    fn hidden(&mut self, cx: &mut Cx) {
        cx.sensors.want_procs.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The speed of the memory: as on the box, with the clock that the driver counts below it, where the two are known.
pub(crate) fn mem_speed(t: &I18n, g: &Gpu) -> (String, String) {
    let clock = opt(t, g.mem_clock, 0, "MHz");
    match g.mem_rate() {
        Some(r) => (format!("{} Gbps", t.num(r.into(), if r.fract() == 0.0 { 0 } else { 1 })), format!("driver: {clock}")),
        None => (clock, String::new()),
    }
}

impl Page {
    fn collect(&mut self, ctx: &egui::Context, cx: &Cx) {
        if self.facts.is_none() && !self.facts_job.running() {
            self.facts_job.start(ctx, facts::read);
        }
        if let Some(r) = self.facts_job.poll() {
            self.facts = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.end_job.poll() {
            self.ended = r.ok();
        }
        if let Some(r) = self.install.poll() {
            self.installed = Some(r.unwrap_or(Err(String::new())));
            cx.sensors.advanced.restart();
        }
        if let Some(r) = self.live_job.poll() {
            if let (Ok(r), Some(f)) = (r, &mut self.facts) {
                (f.cards, f.screens, f.adapters) = r;
            }
            self.live_at = Some(Instant::now());
        }
        // a cable or a display can change while the tab is open
        if matches!(self.tab, Tab::Gpu | Tab::Network) && self.facts.is_some() && !self.live_job.running() && self.live_at.is_none_or(|a| a.elapsed().as_secs() >= 5) {
            self.live_job.start(ctx, facts::live);
        }
        if let Some(f) = self.saving.poll() {
            let english = cx.t.lang == Lang::En;
            watch::with(|w| w.start_recording(f, english));
        }
    }

    fn part(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot, tab: Tab) {
        let t = cx.t;
        if self.facts.is_none() && matches!(tab, Tab::System) {
            ui::skeleton(ui, vec2(ui.available_width(), 220.0));
            return;
        }
        match tab {
            Tab::Overview => self.overview(ui, cx, s),
            Tab::Temps => self.temps(ui, cx, s),
            Tab::Cpu => self.cpu(ui, cx, s),
            Tab::Gpu => self.gpu(ui, cx, s),
            Tab::Ram => self.ram(ui, cx, s),
            Tab::Storage => self.storage(ui, cx, s),
            Tab::Network => self.network(ui, cx, s),
            Tab::History => self.history(ui, cx, s),
            Tab::Latency => self.latency(ui, cx, s),
            Tab::Procs => self.procs(ui, t, s, cx.sensors),
            Tab::Sensors => self.sensors(ui, t, s, cx.sensors),
            Tab::System => system(ui, t, s, self.facts.as_ref().unwrap_or(&Facts::default())),
        }
    }

    // ---------------------------------------------------------------- overview

    fn overview(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        let (heats, g) = (s.heats(), s.main_gpu().cloned().unwrap_or_default());
        let two = |a: String, b: String| [a, b].into_iter().filter(|x| !matches!(x.as_str(), "" | "--")).collect::<Vec<_>>().join("  ·  ");
        let busy = s.drives.iter().max_by(|a, b| a.busy.unwrap_or(0.0).total_cmp(&b.busy.unwrap_or(0.0))).cloned().unwrap_or_default();
        let free = t.tx("{n} livres", "{n} free").replace("{n}", &t.bytes(s.ram_total.saturating_sub(s.ram_used) as f64));
        let l = [
            (Tab::Cpu, "CPU", Metric::CpuLoad, short_name(&s.cpu_name), two(ghz(t, s.cpu_clock), opt(t, s.cpu_temp, 0, "°C"))),
            (Tab::Gpu, "GPU", Metric::GpuLoad, short_name(&g.name), two(opt(t, g.temp, 0, "°C"), opt(t, g.clock, 0, "MHz"))),
            (Tab::Ram, t.tx("Memória", "Memory"), Metric::RamUsed, format!("{} / {}", t.bytes(s.ram_used as f64), t.bytes(s.ram_total as f64)), free),
            (Tab::Storage, t.tx("Disco mais ocupado", "Busiest drive"), Metric::DiskActivity, busy.model.clone(), two(busy.letters(), disk_map::speed(t, busy.read.zip(busy.write).map(|(r, w)| r + w)))),
        ];
        let row = s.row();
        disk_map::cells(ui, 236.0, l.len(), |ui, i| {
            let (tab, name, m, line, detail) = &l[i];
            let ((icon, tint), v) = (look(*m), row[*m as usize]);
            let d = ui::Dial { icon, tint, name, value: v.map(|v| v / 100.0), alarm: *m == Metric::RamUsed, text: &opt(t, v, 0, "%"), line, detail };
            if ui::dial_tall(ui, &d, 62.0, |ui, r, over| draw(ui, cx, r, over, &[(*m, tint)], 60.0, None)).clicked() {
                self.tab = *tab;
            }
        });
        const TALL: f32 = 196.0;
        ui::spans(ui, 236.0, 4, &[(2, TALL), (1, TALL), (1, TALL)], |ui, i| motion::staged(ui, |ui| match i {
            0 => {
                if hottest(ui, t, &heats, TALL).clicked() {
                    self.tab = Tab::Temps;
                }
            }
            1 => self.cpu_temp(ui, cx, s, &heats, TALL, true),
            _ => {
                let (state, detail) = match verdict(s) {
                    Some(2) => (State::Failing, t.tx("Muito alto", "Very high")),
                    Some(1) => (State::Attention, t.tx("Acima do normal", "Above normal")),
                    Some(_) => (State::Healthy, "Normal"),
                    None => (State::Unknown, ""),
                };
                if (Plot { state, detail: detail.into(), name: t.tx("Atraso dos drivers (DPC/ISR)", "Driver delay (DPC/ISR)"), link: true, ..Plot::new(t, s, Metric::Kernel) }).show(ui, cx, TALL).clicked() {
                    self.tab = Tab::Latency;
                }
            }
        }));
        disk_map::cells(ui, 400.0, 2, |ui, i| {
            let (r, tab) = if i == 0 { (traffic(ui, cx, s, 150.0, true), Tab::Network) } else { (columns(ui, t, s, 150.0), Tab::Cpu) };
            if r.clicked() {
                self.tab = tab;
            }
        });
        ui::help(ui, &t.tx("O DarkHub usa {cpu} do processador e {ram} de memória, com o leitor de sensores.", "DarkHub uses {cpu} of the processor and {ram} of memory, with its sensor reader.").replace("{cpu}", &opt(t, s.own_cpu, 1, "%")).replace("{ram}", &t.bytes(s.own_mem as f64)));
    }

    /// The temperature of the processor or, in the same place, why there is none and the way to have it.
    fn cpu_temp(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot, heats: &[Heat], tall: f32, main: bool) {
        let t = cx.t;
        let Some(why) = blind(s, cx.sensors) else {
            Plot::new(t, s, Metric::CpuTemp).heat(t, heats.iter().find(|h| h.of == Of::Cpu)).show(ui, cx, tall);
            return;
        };
        let (r, _) = board(ui, tall, None, &why.text(t));
        title(ui, r, "Thermometer", part::cpu(), t.t(Metric::CpuTemp.key()));
        let c = &mut ui.new_child(UiBuilder::new().id_salt("no temperature").max_rect(Rect::from_min_max(r.min + vec2(14.0, 38.0), r.max - vec2(14.0, 10.0))).layout(Layout::top_down(Align::Min)));
        c.spacing_mut().item_spacing.y = 8.0;
        if matches!(why, Blind::Waiting) {
            // where the number and its chart are about to be
            ui::skeleton(c, vec2(84.0, 22.0));
            let left = c.available_size();
            ui::skeleton(c, left);
            return;
        }
        let text = match &self.installed {
            Some(Ok(true)) => t.t("monitor.adv.reboot").into(),
            Some(Err(e)) if matches!(why, Blind::Driver | Blind::Blocked(_)) => format!("{} {e}", t.t("monitor.adv.installFail")),
            _ => why.text(t),
        };
        c.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap());
        if self.install.running() {
            c.horizontal(|ui| {
                ui::spinner(ui);
                ui::help(ui, t.t("monitor.adv.installing"));
            });
            return;
        }
        match why {
            Blind::Off => {
                if ui::act(c, "Power", t.tx("Ligar os sensores", "Turn the sensors on"), true).clicked() {
                    cx.sensors.advanced.set_enabled(true);
                }
            }
            Blind::Driver if !matches!(self.installed, Some(Ok(true))) => {
                let text = t.tx("Ativar a temperatura", "Turn it on");
                self.install_ask |= if main { ui::go(c, "Thermometer", text, true) } else { ui::act(c, "Thermometer", text, true) }.clicked();
            }
            Blind::Failed(_) => {
                if ui::act(c, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    cx.sensors.advanced.restart();
                }
            }
            Blind::Blocked(error) => {
                c.horizontal_wrapped(|ui| {
                    if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                        cx.sensors.advanced.restart();
                    }
                    self.install_ask |= ui::act(ui, "Download", t.tx("Reinstalar o driver", "Reinstall the driver"), true).clicked();
                    if let Some(e) = error {
                        ui.label(RichText::new(code(t, e)).size(11.0).color(P.muted));
                    }
                });
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- temperatures

    fn temps(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let (t, mut heats) = (cx.t, s.heats());
        let why = blind(s, cx.sensors);
        let soon = matches!(why, Some(Blind::Waiting));
        if why.is_some() && !soon {
            self.cpu_temp(ui, cx, s, &heats, 116.0, true);
            ui.add_space(4.0);
        }
        // by part, so that each one stays in its place
        heats.sort_by_key(|h| (h.of as u8, h.name.clone(), h.spot.map(|s| s[1])));
        let seen = watch::with(|w| w.heats.clone());
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Temperaturas agora", "Temperatures now"));
                ui::at_right(ui, |ui| {
                    if ui::act(ui, "RotateCcw", t.t("monitor.lhm.reset"), true).clicked() {
                        watch::with(|w| w.heats.clear());
                    }
                });
            });
            ui.add_space(4.0);
            if soon {
                // the processor, which is the first of them
                ui::skeleton(ui, vec2(ui.available_width(), 38.0));
            }
            for h in &heats {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                let word = match h.state() { State::Failing => t.tx("Crítico", "Critical"), State::Attention => t.tx("Quente", "Hot"), _ => t.tx("Normal", "Normal") };
                let spot = place(t, h, &heats.iter().collect::<Vec<_>>());
                resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} {spot}: {}, {word}", h.name, opt(t, Some(h.value), 0, "°C"))));
                if resp.hovered() {
                    ui.painter().rect_filled(r.expand2(vec2(8.0, 0.0)), 8.0, P.raised.gamma_multiply(0.7));
                }
                const MORE: f32 = 230.0;
                heat_line(ui, t, r.with_max_x(r.right() - MORE), h, &h.name, spot, (r.width() * 0.36).min(330.0));
                let (lo, hi) = seen.get(&watch::heat_id(h)).copied().unwrap_or((h.value, h.value));
                let text = format!("{} a {} °C", t.num(lo.into(), 0), t.num(hi.into(), 0)).replace(" a ", t.tx(" a ", " to "));
                let g = ui::text_in(ui, &text, theme::mono(11.5), P.muted, 120.0, 1);
                ui.painter().galley(pos2(r.right() - MORE + 24.0, r.center().y - g.size().y / 2.0), g, P.muted);
                let g = ui::text_in(ui, word, theme::medium(12.0), P.text, 80.0, 1);
                let x = r.right() - 78.0;
                ui.painter().circle_filled(pos2(x, r.center().y), 3.5, h.state().color());
                ui.painter().galley(pos2(x + 10.0, r.center().y - g.size().y / 2.0), g, P.text);
                resp.on_hover_text_at_pointer(limits(t, h));
            }
            if heats.is_empty() && !soon {
                ui::help(ui, t.t("monitor.hw.temps.noProbes"));
            }
        });
        let main = s.main_gpu().map(|g| g.name.clone()).unwrap_or_default();
        let limit = |m: Metric| s.heats().into_iter().find(|h| match m {
            Metric::CpuTemp => h.of == Of::Cpu,
            Metric::DiskTemp => h.of == Of::Drive,
            _ => h.of == Of::Gpu && h.name == main && h.spot.is_none() == (m == Metric::GpuTemp),
        });
        let row = s.row();
        let m: Vec<Metric> = [Metric::CpuTemp, Metric::GpuTemp, Metric::GpuHotspot, Metric::DiskTemp].into_iter().filter(|m| row[*m as usize].is_some()).collect();
        disk_map::cells(ui, 400.0, m.len(), |ui, i| { Plot { seconds: 300.0, ..Plot::new(t, s, m[i]) }.heat(t, limit(m[i]).as_ref()).show(ui, cx, 168.0); });
        if let Some(a) = s.advanced.as_ref().filter(|a| a.ring0) {
            if !a.fans.is_empty() {
                ui::section(ui, t.t("monitor.adv.fans"));
                disk_map::cells(ui, 170.0, a.fans.len(), |ui, i| {
                    let (name, v) = &a.fans[i];
                    ui::metric(ui, ui::Metric { icon: "Fan", tint: P.sky, label: name, value: &opt(t, Some(*v), 0, "RPM"), detail: if *v < 1.0 { t.tx("parada", "stopped") } else { t.tx("girando", "spinning") }, level: None, alarm: false, link: false });
                });
            }
            let rows = |v: &[(String, f32)], digits, unit: &str| v.iter().map(|(n, v)| (n.clone(), opt(t, Some(*v), digits, unit))).collect::<Vec<_>>();
            for (title, rows) in [(t.t("monitor.adv.cores"), rows(&a.core_temps, 0, "°C")), (t.t("monitor.adv.volts"), rows(&a.volts, 3, "V"))] {
                if !rows.is_empty() {
                    ui::card(ui, |ui| ui::fold(format!("{title} ({})", rows.len())).id_salt(title).show(ui, |ui| ui::facts(ui, title, &rows)));
                }
            }
        }
        self.advanced(ui, t, cx.sensors);
    }

    fn advanced(&mut self, ui: &mut Ui, t: &I18n, x: &Sensors) {
        ui::card(ui, |ui| {
            let (was, driver) = (x.advanced.enabled(), x.advanced.sample().map(|a| a.driver));
            let mut on = was;
            let help = t.t(if !was { "monitor.adv.off2" } else if driver == Some(Driver::Ok) { "monitor.adv.onFull" } else { "monitor.adv.onPartial" });
            ui::setting(ui, "Settings2", t.t("monitor.adv.title"), help, |ui| ui::switch(ui, &mut on, t.t("monitor.adv.title")));
            if on != was {
                x.advanced.set_enabled(on);
            }
            if let Some(e) = x.advanced.error().filter(|_| was) {
                ui::notice(ui, P.warn, &e);
            }
            match &self.installed {
                Some(Ok(true)) => ui::notice(ui, P.warn, t.t("monitor.adv.reboot")),
                Some(Ok(false)) => ui::notice(ui, P.ok, t.tx("Driver instalado. Os sensores da CPU e da placa-mãe aparecem em alguns segundos.", "Driver installed. The CPU and motherboard sensors appear in a few seconds.")),
                Some(Err(e)) => ui::notice(ui, P.bad, &format!("{} {e}", t.t("monitor.adv.installFail"))),
                None => {}
            }
            if let Some(e) = &self.failed {
                ui::notice(ui, P.bad, e);
            }
        });
    }

    // ---------------------------------------------------------------- processor

    fn cpu(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        ui::section(ui, &s.cpu_name);
        let heats = s.heats();
        let mut l = vec![Metric::CpuLoad, Metric::CpuClock, Metric::CpuTemp];
        if s.cpu_power.is_some() {
            l.push(Metric::CpuPower);
        }
        disk_map::cells(ui, 236.0, l.len(), |ui, i| match l[i] {
            Metric::CpuTemp => self.cpu_temp(ui, cx, s, &heats, 158.0, false),
            m => {
                let detail = if m == Metric::CpuClock { s.cpu_clock_max.map_or(String::new(), |v| t.tx("maior {n}", "fastest {n}").replace("{n}", &ghz(t, Some(v)))) } else { String::new() };
                Plot { detail, ..Plot::new(t, s, m) }.show(ui, cx, 158.0);
            }
        });
        let (n, real) = (s.cores.len(), s.cores_physical.unwrap_or(0));
        // cores of two kinds do not have the same number of threads: then each thread is shown by itself
        let per = if real > 0 && n.is_multiple_of(real) { n / real } else { 1 };
        let count = n / per.max(1);
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Núcleo por núcleo", "Core by core"));
            ui::help(ui, &format!("{} {}  ·  {n} threads", s.cores_physical.map_or("--".into(), |c| c.to_string()), t.tx("núcleos", "cores")));
        });
        let of = |l: Option<&Vec<(String, f32)>>, i: usize| l.filter(|l| l.len() == count).map(|l| l[i].1);
        let a = s.advanced.as_ref();
        disk_map::cells(ui, if count > 16 { 160.0 } else { 220.0 }, count, |ui, i| {
            let loads = &s.cores[i * per..(i + 1) * per];
            let name = format!("{} {}", if per > 1 || real == n { t.tx("Núcleo", "Core") } else { "Thread" }, i + 1);
            let more = [ghz(t, of(a.map(|a| &a.core_clocks), i)), opt(t, of(a.map(|a| &a.core_temps), i), 0, "°C")].into_iter().filter(|x| x != "--").collect::<Vec<_>>().join("  ");
            let most = opt(t, Some(loads.iter().copied().fold(0.0, f32::max)), 0, "%");
            let (r, resp) = board(ui, 58.0, None, &format!("{name}: {most} {more}"));
            let (left, right) = (r.left() + 14.0, r.right() - 14.0);
            let g = ui::text_in(ui, &name, FontId::proportional(12.0), P.muted, 80.0, 1);
            ui.painter().galley(pos2(left, r.top() + 10.0), g, P.muted);
            let v = ui::text_in(ui, &most, theme::mono(13.0), P.strong, 50.0, 1);
            let x = right - v.size().x;
            ui.painter().galley(pos2(x, r.top() + 9.0), v, P.strong);
            let m = ui::text_in(ui, &more, theme::mono(11.0), P.muted, x - left - 78.0, 1);
            ui.painter().galley(pos2(x - 10.0 - m.size().x, r.top() + 11.0), m, P.muted);
            let tall = if per > 1 { 5.0 } else { 8.0 };
            for (k, v) in loads.iter().enumerate() {
                let bar = Rect::from_min_size(pos2(left, r.top() + 33.0 + k as f32 * (tall + 3.0)), vec2(right - left, tall));
                ui.painter().rect_filled(bar, 2.5, P.line);
                let v = ui::calm(ui, resp.id.with(k), v / 100.0).clamp(0.0, 1.0);
                ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * v), 2.5, part::cpu());
            }
        });
        self.stress(ui, t, s);
        let none = Facts::default();
        let f = self.facts.as_ref().unwrap_or(&none);
        ui::card(ui, |ui| {
            let w = &f.firmware;
            let kb = |v: u64| if v == 0 { String::new() } else { t.bytes((v * 1024) as f64) };
            ui::section(ui, t.tx("Ficha do processador", "About the processor"));
            ui::facts(ui, "cpu", &[
                (t.t("monitor.hw.cpu.socket").into(), w.socket.clone()),
                (t.tx("Frequência base", "Base frequency").into(), f.cpu_base.map_or(String::new(), |v| ghz(t, Some(v as f32)))),
                (t.tx("Máxima informada pela BIOS", "Maximum reported by the BIOS").into(), w.cpu_max.map_or(String::new(), |v| ghz(t, Some(v as f32)))),
                ("Cache L1, L2, L3".into(), w.cache.map(kb).into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ")),
                (t.tx("Família, modelo e revisão", "Family, model and stepping").into(), f.cpu_id.clone()),
            ]);
        });
    }

    fn stress(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot) {
        ui::card(ui, |ui| {
            let (hot, own) = stress::stop_at(s.advanced.as_ref().and_then(|a| a.cpu_limit), &s.cpu_name);
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Teste de estresse", "Stress test"));
                let limit = if own { t.tx("o limite deste processador", "the limit of this processor") } else { t.tx("limite de segurança do teste", "safety limit of the test") };
                ui::tip(ui, &format!("{} {hot:.0} °C ({limit}), {}", t.tx("Ocupa todos os núcleos e confere cada resultado: um erro indica overclock ou tensão instável. Para sozinho ao chegar a", "Keeps every core busy and checks each result: an error points to an unstable overclock or voltage. It stops by itself at"), t.tx("mesmo com outra página aberta ou o DarkHub minimizado.", "even with another page open or DarkHub minimized.")));
            });
            ui::help(ui, t.tx("Leva o processador ao máximo para ver se ele aguenta sem errar nem esquentar demais.", "Takes the processor to its maximum to see if it holds without mistakes or too much heat."));
            if s.cpu_temp.is_none() {
                note(ui, "AlertTriangle", P.warn, t.tx("Sem a temperatura do processador, o teste não para sozinho quando esquenta. Acompanhe por outro meio.", "Without the temperature of the processor the test does not stop by itself when it gets hot. Watch it by other means."));
            }
            stress::current(|test| {
                let running = test.as_mut().is_some_and(Test::running);
                if self.stress_minutes == 0 {
                    self.stress_minutes = 5;
                }
                ui.horizontal_wrapped(|ui| {
                    if running {
                        if ui::risk(ui, "X", t.tx("Parar", "Stop"), true).clicked() {
                            test.iter().for_each(Test::stop);
                        }
                    } else {
                        for m in [1, 5, 15, 30] {
                            ui::choice(ui, &mut self.stress_minutes, m, format!("{m} min"));
                        }
                        ui.add_space(8.0);
                        if ui::go(ui, "Flame", t.tx("Começar o teste", "Start the test"), true).clicked() {
                            *test = Some(Test::start(Duration::from_secs(self.stress_minutes * 60), s.cores.len()));
                        }
                    }
                });
                let Some(x) = test else { return };
                let secs = x.elapsed().as_secs();
                if running {
                    let w = ui.available_width();
                    ui::bar(ui, x.elapsed().as_secs_f32() / x.length.as_secs_f32(), part::cpu(), w);
                } else {
                    let (c, text) = match x.end() {
                        End::Finished => (P.ok, t.tx("Terminou sem erros.", "Finished with no errors.")),
                        End::Stopped => (P.muted, t.tx("Parado por você, sem erros até ali.", "Stopped by you, no errors up to then.")),
                        End::Hot if own => (P.warn, t.tx("Parado: a CPU chegou ao próprio limite de temperatura e reduz o clock para se proteger. Confira o cooler e a pasta térmica.", "Stopped: the CPU reached its own temperature limit and lowers its clock to protect itself. Check the cooler and the thermal paste.")),
                        End::Hot => (P.warn, t.tx("Parado no limite de segurança do teste, sem erros até ali. Vários processadores atuais são feitos para trabalhar perto dessa temperatura: só confira o cooler se ela for mais alta do que era antes.", "Stopped at the safety limit of the test, no errors up to then. Several current processors are made to work near this temperature: only check the cooler if it is higher than it used to be.")),
                        End::Wrong => (P.bad, t.tx("A CPU errou um cálculo: está instável. Volte o overclock ou a tensão ao padrão.", "The CPU got a calculation wrong: it is unstable. Return the overclock or voltage to stock.")),
                    };
                    ui::notice(ui, c, text);
                }
                let l = [
                    ("Timer", t.tx("Tempo", "Time"), format!("{}:{:02}", secs / 60, secs % 60), t.tx("de {n} min", "of {n} min").replace("{n}", &(x.length.as_secs() / 60).to_string())),
                    ("Trophy", t.tx("Pontuação", "Score"), t.num(x.score(), 0), t.tx("cálculos por segundo", "calculations per second").into()),
                    ("Thermometer", t.tx("Temperatura máxima", "Highest temperature"), opt(t, x.hottest, 0, "°C"), String::new()),
                    ("Gauge", t.tx("Clock mais baixo", "Lowest clock"), ghz(t, x.slowest), t.tx("sob carga", "under load").into()),
                ];
                disk_map::cells(ui, 200.0, l.len(), |ui, i| { disk_map::number(ui, l[i].0, part::cpu(), l[i].1, &l[i].2, &l[i].3); });
            });
        });
    }

    // ---------------------------------------------------------------- graphics

    fn gpu(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        if s.gpus.is_empty() {
            ui::empty(ui, "Gpu", t.tx("Nenhuma placa de vídeo encontrada", "No graphics card found"), "", |_| {});
        }
        let none = Facts::default();
        let f = self.facts.as_ref().unwrap_or(&none);
        let heats = s.heats();
        let main = s.main_gpu().map(|g| (g.name.clone(), g.vram_total));
        // the one that does the work first: it has the charts
        let mut cards: Vec<(bool, &Gpu)> = s.gpus.iter().map(|g| (main.as_ref() == Some(&(g.name.clone(), g.vram_total)), g)).collect();
        cards.sort_by_key(|c| !c.0);
        for (i, (charts, g)) in cards.into_iter().enumerate() {
            let charts = charts && i == 0;
            ui::section(ui, &g.name);
            let heat = heats.iter().find(|h| h.of == Of::Gpu && h.name == g.name && h.spot.is_none());
            if charts {
                let l: Vec<Metric> = [Metric::GpuLoad, Metric::GpuTemp, Metric::GpuClock, Metric::GpuPower].into_iter().filter(|m| *m == Metric::GpuLoad || s.row()[*m as usize].is_some()).collect();
                disk_map::cells(ui, 236.0, l.len(), |ui, i| {
                    let p = Plot::new(t, s, l[i]);
                    match l[i] {
                        Metric::GpuTemp => p.heat(t, heat),
                        Metric::GpuPower => Plot { limit: g.power_limit, detail: g.power_limit.map_or(String::new(), |v| t.tx("limite {n} W", "limit {n} W").replace("{n}", &t.num(v.into(), 0))), ..p },
                        _ => p,
                    }.show(ui, cx, 158.0);
                });
            }
            let c = f.cards.iter().find(|c| c.name == g.name || c.name.contains(&g.name));
            let link = |(gen_, lanes): (u32, u32)| format!("PCIe {gen_}.0 x{lanes}");
            let mut l: Vec<(&'static str, &str, String, String, Option<f32>)> = vec![];
            if !charts {
                l.push(("Gpu", t.tx("Uso", "Load"), opt(t, g.load, 0, "%"), String::new(), None));
                l.push(("Thermometer", t.tx("Temperatura", "Temperature"), opt(t, g.temp, 0, "°C"), String::new(), None));
            }
            if let Some(all) = g.vram_total {
                let (v, d) = g.vram_used.map_or((t.bytes(all as f64), String::new()), |u| (t.bytes(u as f64), t.tx("de {n}", "of {n}").replace("{n}", &t.bytes(all as f64))));
                l.push(("MemoryStick", t.tx("Memória de vídeo", "Video memory"), v, d, g.vram_used.map(|u| u as f32 / all.max(1) as f32)));
            }
            if g.fan.or(g.fan_rpm).is_some() {
                let rpm = g.fan_rpm.filter(|v| *v > 0.0).map_or(if g.fan == Some(0.0) { t.tx("parada", "stopped").into() } else { String::new() }, |r| opt(t, Some(r), 0, "RPM"));
                l.push(("Fan", t.tx("Ventoinha", "Fan"), opt(t, g.fan, 0, "%"), rpm, None));
            }
            l.extend(g.hotspot.map(|v| ("Flame", t.t("monitor.hist.m.gpuHotspot"), opt(t, Some(v), 0, "°C"), String::new(), None)));
            l.extend(g.mem_temp.map(|v| ("Thermometer", t.t("monitor.adv.vram"), opt(t, Some(v), 0, "°C"), String::new(), None)));
            if g.mem_clock.is_some() {
                let (v, d) = mem_speed(t, g);
                l.push(("Gauge", t.tx("Velocidade da memória", "Memory speed"), v, d, None));
            }
            l.extend(g.pcie.map(|p| ("Board", t.tx("Ligação com a placa-mãe", "Link to the motherboard"), link(p), g.pcie_max.filter(|m| *m != p).map_or(String::new(), |m| t.tx("vai a {n} em uso", "goes to {n} in use").replace("{n}", &link(m))), None)));
            l.extend(g.encoder.map(|v| ("Video", t.tx("Gravação de vídeo", "Video encoder"), opt(t, Some(v), 0, "%"), "NVENC".into(), Some(v / 100.0))));
            l.extend(g.decoder.map(|v| ("Film", t.tx("Reprodução de vídeo", "Video decoder"), opt(t, Some(v), 0, "%"), "NVDEC".into(), Some(v / 100.0))));
            disk_map::cells(ui, 190.0, l.len(), |ui, i| {
                let (icon, label, value, detail, level) = &l[i];
                ui::metric(ui, ui::Metric { icon, tint: part::gpu(), label, value, detail, level: *level, alarm: *icon == "MemoryStick", link: false });
            });
            ui::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if let Some(held) = &g.held {
                    let text = if held.is_empty() { t.tx("Nada segura o clock agora.", "Nothing holds the clock back now.").to_string() } else { format!("{} {}.", t.tx("O clock está segurado agora por:", "The clock is held back now by:"), held.iter().map(|k| t.t(&format!("pwr.throttle.{k}")).to_string()).collect::<Vec<_>>().join(", ")) };
                    note(ui, "Gauge", part::gpu(), &text);
                }
                if !g.rails.is_empty() {
                    ui.horizontal(|ui| {
                        ui::section(ui, t.t("rails.title"));
                        ui::tip(ui, t.t("rails.source"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 34.0;
                        for r in &g.rails {
                            // the names it does not know come back as the key
                            let (key, id) = (format!("rails.{}", r.id), r.id.as_str());
                            let name = Some(t.t(&key)).filter(|n| *n != key).unwrap_or(id);
                            let c = if r.volts.is_some_and(|v| r.low() && v < 11.0) { P.bad } else if r.low() { P.warn } else { P.strong };
                            ui.vertical(|ui| {
                                ui::stat(ui, name, &opt(t, r.watts, 0, "W"), P.strong);
                                ui.label(RichText::new(format!("{}  ·  {}", opt(t, r.volts, 2, "V"), opt(t, r.amps, 1, "A"))).font(theme::mono(11.5)).color(if r.low() { c } else { P.muted }));
                            });
                        }
                    });
                    if g.rails.iter().any(|r| r.low()) {
                        ui::notice(ui, P.warn, t.t("rails.lowV"));
                    }
                }
                ui.horizontal(|ui| {
                    ui::at_right(ui, |ui| {
                        if ui::more(ui, t.tx("Fonte, eficiência e custo", "Supply, efficiency and cost")).clicked() {
                            self.go = Some(("overlay", "power".into()));
                        }
                        ui.add_space(8.0);
                        if ui::more(ui, nav::name(t, "driver")).clicked() {
                            self.go = Some(("driver", String::new()));
                        }
                    });
                    let version = if g.driver.is_empty() { c.map_or(String::new(), |c| c.driver.clone()) } else { g.driver.clone() };
                    let text = [version, c.map_or(String::new(), |c| date(t, &c.date)), c.map_or(String::new(), |c| c.provider.clone())].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
                    ui::lines(ui, "Driver", if text.is_empty() { "--" } else { &text });
                });
            });
        }
        if !f.screens.is_empty() {
            ui::section(ui, t.t("monitor.tab.displays"));
        }
        ui::grid(ui, 400.0, f.screens.len(), |ui, i| {
            let d = &f.screens[i];
            ui::card(ui, |ui| {
                // the panel can do more than Windows is using
                let better = d.best.filter(|b| (b.0, b.1) == (d.width, d.height) && f64::from(b.2) > d.hz + 5.0);
                let line = [format!("{} x {}", d.width, d.height), format!("{} Hz", t.num(d.hz, 0)), d.link.into()].into_iter().filter(|s: &String| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
                headline(ui, "Monitor", part::gpu(), if d.name.is_empty() { t.tx("Tela", "Display") } else { &d.name }, &line, |ui| if d.primary {
                    ui::badge(ui, t.t("monitor.hw.displays.primary"), P.soft);
                });
                if let Some(b) = better {
                    ui.horizontal(|ui| {
                        ui::at_right(ui, |ui| if ui::act(ui, "Settings", t.tx("Mudar no Windows", "Change it in Windows"), true).clicked() {
                            sys::open_settings("ms-settings:display-advanced");
                        });
                        ui::icon(ui, "Lightbulb", 15.0, P.warn);
                        ui.add(egui::Label::new(RichText::new(t.tx("Esta tela aceita {n} Hz.", "This display accepts {n} Hz.").replace("{n}", &b.2.to_string())).color(P.text)).truncate());
                    });
                }
            });
        });
    }

    // ---------------------------------------------------------------- memory

    fn ram(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        let bytes = |v: u64| t.bytes(v as f64);
        let of = |v: String| t.tx("de {n}", "of {n}").replace("{n}", &v);
        let m = self.facts.as_ref().map_or(&[][..], |f| &f.firmware.modules);
        let used: Vec<&facts::Module> = m.iter().filter(|m| m.size > 0).collect();
        Plot { detail: format!("{} {}", bytes(s.ram_used), of(bytes(s.ram_total))), ..Plot::new(t, s, Metric::RamUsed) }.show(ui, cx, 190.0);
        let page = s.page_used.map(|v| v as f32 / s.page_total.max(1) as f32).filter(|_| s.page_total > 0);
        let l = [
            ("MemoryStick", t.tx("Livre agora", "Free now"), bytes(s.ram_total.saturating_sub(s.ram_used)), of(bytes(s.ram_total)), None),
            ("File", t.tx("Arquivo de paginação", "Page file"), if s.page_total == 0 { t.tx("Desligado", "Off").into() } else { s.page_used.map_or("--".into(), bytes) }, if s.page_total == 0 { String::new() } else { of(bytes(s.page_total)) }, page),
            ("Gauge", t.tx("Velocidade", "Speed"), used.first().and_then(|m| m.running.or(m.rated)).map_or("--".into(), |v| format!("{v} MT/s")), used.first().map_or(String::new(), |m| m.kind.clone()), None),
            ("Layers", t.tx("Encaixes em uso", "Slots in use"), if m.is_empty() { "--".into() } else { used.len().to_string() }, if m.is_empty() { String::new() } else { of(m.len().to_string()) }, None),
        ];
        disk_map::cells(ui, 236.0, l.len(), |ui, i| {
            let (icon, label, value, detail, level) = &l[i];
            ui::metric(ui, ui::Metric { icon, tint: part::ram(), label, value, detail, level: *level, alarm: false, link: false });
        });
        if let Some((slow, rated, now)) = m.iter().find_map(|m| m.rated.zip(m.running).filter(|(r, n)| *r > n + 50).map(|(r, n)| (m, r, n))) {
            // notebook and soldered memory has no such profile
            let why = if slow.form == "DIMM" { t.tx("Se a BIOS oferecer o perfil XMP/EXPO, ative-o para usar a velocidade do módulo.", "If the BIOS offers the XMP/EXPO profile, turn it on to use the module's speed.") } else { t.tx("Em notebooks, o processador ou o fabricante costuma limitar essa velocidade.", "On laptops, the processor or the maker usually limits this speed.") };
            let text = t.tx("A memória aceita {r} MT/s e está a {n} MT/s.", "The memory accepts {r} MT/s and runs at {n} MT/s.").replace("{r}", &rated.to_string()).replace("{n}", &now.to_string());
            ui::card(ui, |ui| note(ui, "Lightbulb", P.warn, &format!("{text} {why}")));
        }
        if !m.is_empty() {
            ui::section(ui, t.tx("Módulos", "Modules"));
        }
        ui::grid(ui, 400.0, m.len(), |ui, i| {
            let m = &m[i];
            ui::card(ui, |ui| {
                if m.size == 0 {
                    headline(ui, "MemoryStick", P.muted, t.tx("Vazio", "Empty"), &m.slot, |_| {});
                    return;
                }
                headline(ui, "MemoryStick", part::ram(), &[bytes(m.size), m.kind.clone(), m.form.clone()].join(" "), &m.slot, |ui| {
                    ui.label(RichText::new(m.running.or(m.rated).map_or("--".into(), |v| format!("{v} MT/s"))).font(theme::mono(13.0)).color(P.strong));
                });
                let l = [m.maker.clone(), m.part.clone(), opt(t, m.volts, 2, "V")];
                ui.add(egui::Label::new(RichText::new(l.into_iter().filter(|s| !s.is_empty() && s != "--").collect::<Vec<_>>().join("  ·  ")).size(12.5).color(P.soft)).truncate());
            });
        });
    }

    // ---------------------------------------------------------------- drives

    fn storage(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        if s.drives.is_empty() {
            ui::grid(ui, 400.0, 2, |ui, _| disk_map::ghost(ui, true));
        }
        disk_map::cells(ui, 400.0, s.drives.len(), |ui, i| {
            let d = &s.drives[i];
            if disk_map::drive_card(ui, cx, d, false, true).on_hover_text(t.tx("Abrir no Disk Studio: saúde completa e ferramentas.", "Open in Disk Studio: complete health and tools.")).clicked() {
                self.go = Some(("disk-rescue", format!("disk:{}", d.number)));
            }
        });
        ui::section(ui, t.tx("Espaço", "Space"));
        disk_map::cells(ui, 236.0, s.volumes.len(), |ui, i| {
            let v = &s.volumes[i];
            let used = v.total.saturating_sub(v.free) as f32 / v.total.max(1) as f32;
            let (r, _) = board(ui, 86.0, None, &format!("{} {}, {} {} {}", v.mount, v.label, t.bytes(v.free as f64), t.t("home.freeOf"), t.bytes(v.total as f64)));
            let (left, wide) = (r.left() + 16.0, r.width() - 32.0);
            let name = ui::text_in(ui, &format!("{}  {}", v.mount.trim_end_matches('\\'), v.label), theme::semibold(14.0), P.strong, wide - 50.0, 1);
            ui.painter().galley(pos2(left, r.top() + 13.0), name, P.strong);
            let fs = ui::text_in(ui, &v.fs, FontId::proportional(11.5), P.muted, 50.0, 1);
            ui.painter().galley(pos2(left + wide - fs.size().x, r.top() + 15.0), fs, P.muted);
            let state = room(v.free, v.total);
            let (alarm, c) = if state >= State::Attention { (true, state.color()) } else { (false, part::disk()) };
            let bar = Rect::from_min_size(pos2(left, r.top() + 41.0), vec2(wide, 6.0));
            ui.painter().rect_filled(bar, 3.0, P.line);
            ui.painter().rect_filled(bar.with_max_x(bar.left() + wide * used), 3.0, c);
            let mut x = left;
            if alarm {
                ui::icon_at(ui, "AlertTriangle", pos2(left + 6.0, r.top() + 65.0), 12.0, c);
                x += 18.0;
            }
            let text = ui::text_in(ui, &format!("{} {} {}", t.bytes(v.free as f64), t.t("home.freeOf"), t.bytes(v.total as f64)), theme::mono(11.5), P.soft, wide - 18.0, 1);
            ui.painter().galley(pos2(x, r.top() + 57.0), text, P.soft);
        });
        // which one it is, when there is more than one
        let most = |v: fn(&Drive) -> Option<f32>| s.drives.iter().filter(|d| s.drives.len() > 1 && v(d).is_some()).max_by(|a, b| v(a).partial_cmp(&v(b)).unwrap_or(std::cmp::Ordering::Equal)).map_or(String::new(), |d| s.drive_name(d));
        let l = [(Metric::DiskActivity, most(|d| d.busy)), (Metric::DiskTemp, most(|d| d.temp))];
        disk_map::cells(ui, 400.0, 2, |ui, i| { Plot { detail: l[i].1.clone(), ..Plot::new(t, s, l[i].0) }.show(ui, cx, 158.0); });
    }

    // ---------------------------------------------------------------- network

    fn network(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        traffic(ui, cx, s, 200.0, false);
        let Some(f) = &self.facts else {
            ui::grid(ui, 400.0, 2, |ui, _| { ui::skeleton(ui, vec2(ui.available_width(), 130.0)); });
            return;
        };
        let hidden = f.adapters.iter().filter(|a| !a.real).count();
        ui.horizontal(|ui| {
            if hidden > 0 {
                let name = t.tx("Mostrar VPN e redes virtuais ({n})", "Show VPN and virtual networks ({n})").replace("{n}", &hidden.to_string());
                ui::at_right(ui, |ui| {
                    ui::switch(ui, &mut self.virtuals, &name);
                    ui.label(RichText::new(&name).size(12.5).color(P.muted));
                });
            }
            ui::section(ui, t.tx("Placas de rede", "Network adapters"));
            ui::tip(ui, t.tx("O gráfico soma só as placas físicas. VPN e redes virtuais passam por elas e contariam duas vezes.", "The chart adds the physical adapters only. VPN and virtual networks go through them and would count twice."));
        });
        let l: Vec<&facts::Adapter> = f.adapters.iter().filter(|a| a.real || self.virtuals).collect();
        if l.is_empty() {
            ui::help(ui, t.t("monitor.hw.net.none"));
        }
        ui::grid(ui, 400.0, l.len(), |ui, i| {
            let a = l[i];
            ui::card(ui, |ui| {
                let icon = if a.wifi { "Wifi" } else if a.real { "Network" } else { "Layers" };
                headline(ui, icon, if a.up { part::net() } else { P.muted }, &a.name, &a.device, |ui| {
                    let speed = match a.bits as f64 / 1e6 {
                        _ if !a.up => t.t("monitor.hw.net.disconnected").into(),
                        v if v >= 1000.0 => format!("{} Gbps", t.num(v / 1000.0, usize::from(v % 1000.0 != 0.0))),
                        v if v > 0.0 => format!("{} Mbps", t.num(v, 0)),
                        _ => t.tx("Conectada", "Connected").into(),
                    };
                    ui.label(RichText::new(speed).font(theme::mono(13.0)).color(if a.up { P.strong } else { P.muted }));
                });
                let (six, four): (Vec<&String>, Vec<&String>) = a.ips.iter().partition(|ip| ip.contains(':'));
                let all = |l: &[&String]| l.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n");
                let mut rows = vec![(t.t("monitor.hw.net.mac").to_string(), a.mac.clone())];
                if a.up {
                    rows.insert(0, ("IPv4".into(), all(&four)));
                }
                ui::facts(ui, &format!("net{i}"), &rows);
                if a.up && !six.is_empty() {
                    ui::fold(format!("IPv6 ({})", six.len())).id_salt(("ipv6", i)).show(ui, |ui| ui.label(RichText::new(all(&six)).font(theme::mono(12.0))));
                }
            });
        });
    }

    // ---------------------------------------------------------------- processes

    fn procs(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot, x: &Sensors) {
        x.list_procs();
        let was = self.by_mem;
        ui.horizontal(|ui| {
            ui::search(ui, &mut self.filter, t.tx("Nome ou PID", "Name or PID"), 260.0);
            ui.add_space(6.0);
            ui::tabs_with(ui, &mut self.by_mem, &[(false, "Cpu", t.tx("Quem usa mais CPU", "Uses the most CPU")), (true, "MemoryStick", t.tx("Quem usa mais memória", "Uses the most memory"))]);
        });
        if s.procs.is_empty() {
            for _ in 0..8 {
                ui::skeleton(ui, vec2(ui.available_width(), 38.0));
            }
            return;
        }
        match &self.ended {
            Some((name, Ok(()))) => ui::notice(ui, P.ok, &format!("{name}: {}", t.tx("encerrado.", "ended."))),
            Some((name, Err(e))) => ui::notice(ui, if e == "gone" { P.muted } else { P.bad }, &format!("{name}: {}", end_error(t, e))),
            None => {}
        }
        let q = self.filter.trim().to_lowercase();
        let mut list: Vec<_> = s.procs.iter().filter(|p| p.pid != 0 && (q.is_empty() || p.name.to_lowercase().contains(&q) || p.pid.to_string() == q)).collect();
        if self.over && was == self.by_mem {
            // nothing moves away from under the pointer; the new ones go to the end
            let at: HashMap<u32, usize> = self.order.iter().enumerate().map(|(i, p)| (*p, i)).collect();
            list.sort_by_key(|p| at.get(&p.pid).copied().unwrap_or(usize::MAX));
        } else {
            list.sort_by(|a, b| if self.by_mem || !s.procs_cpu { b.mem.cmp(&a.mem) } else { b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)) });
        }
        self.order = list.iter().map(|p| p.pid).collect();
        const SHOWN: usize = 60;
        let mut count = format!("{} {}", list.len(), if list.len() == 1 { t.tx("processo", "process") } else { t.tx("processos", "processes") });
        if list.len() > SHOWN {
            count += &t.tx(", mostrando os {n} primeiros. Pesquise para achar os outros.", ", showing the first {n}. Search to find the others.").replace("{n}", &SHOWN.to_string());
        }
        let head = ui::help(ui, &count).rect;
        const NUMBER: f32 = 146.0;
        const BUTTON: f32 = 104.0;
        const GAP: f32 = 30.0;
        let mut right = ui.max_rect().right() - 12.0 - BUTTON - 8.0;
        for name in [t.tx("Memória", "Memory"), "CPU"] {
            let g = ui::text_in(ui, name, FontId::proportional(12.0), P.muted, NUMBER, 1);
            ui.painter().galley(pos2(right - g.size().x, head.center().y - g.size().y / 2.0), g, P.muted);
            right -= NUMBER + GAP;
        }
        let top = ui.cursor().min;
        ui.spacing_mut().item_spacing.y = 2.0;
        for p in list.iter().take(SHOWN) {
            let (cpu, mem) = (if s.procs_cpu { opt(t, Some(p.cpu), 1, "%") } else { "--".into() }, t.bytes(p.mem as f64));
            let chosen = self.focus == Some(p.pid);
            let resp = ui::row(ui, p.pid, &format!("{}, PID {}, CPU {cpu}, {mem}", p.name, p.pid), chosen, 38.0, |ui| {
                let hot = ui.rect_contains_pointer(ui.max_rect().expand(2.0));
                ui::at_right(ui, |ui| {
                    ui.allocate_ui_with_layout(vec2(BUTTON, 32.0), Layout::right_to_left(Align::Center), |ui| {
                        ui.set_min_width(BUTTON);
                        if protected(p.pid, &p.name) {
                            if hot || chosen {
                                ui.label(RichText::new("Windows").size(12.0).color(P.muted)).on_hover_text(t.tx("O Windows depende deste processo: ele não pode ser encerrado.", "Windows depends on this process: it cannot be ended."));
                            }
                        } else if (hot || chosen) && ui::act(ui, "X", t.tx("Encerrar", "End"), !self.end_job.running()).clicked() {
                            self.ending = Some((p.pid, p.name.clone()));
                        }
                    });
                    ui.spacing_mut().item_spacing.x = GAP;
                    for (text, part, tint, first) in [(&mem, p.mem as f32 / s.ram_total.max(1) as f32, part::ram(), self.by_mem), (&cpu, if s.procs_cpu { p.cpu / 100.0 } else { 0.0 }, part::cpu(), !self.by_mem)] {
                        let (r, _) = ui.allocate_exact_size(vec2(NUMBER, 24.0), Sense::hover());
                        let g = ui::text_in(ui, text, theme::mono(12.5), if first { P.strong } else { P.soft }, 78.0, 1);
                        ui.painter().galley(pos2(r.right() - g.size().x, r.center().y - g.size().y / 2.0), g, P.strong);
                        let bar = Rect::from_min_size(pos2(r.left(), r.center().y - 2.0), vec2(64.0, 4.0));
                        ui.painter().rect_filled(bar, 2.0, P.line);
                        ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * part.clamp(0.0, 1.0)), 2.0, tint);
                    }
                });
                // a long name gives way to its number
                let wide = (ui.available_width() - 52.0).max(40.0);
                let g = ui::text_in(ui, &p.name, FontId::proportional(13.0), P.text, wide, 1);
                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                ui.painter().galley(r.min, g, P.text);
                ui.label(RichText::new(p.pid.to_string()).font(theme::mono(11.0)).color(P.faint));
            });
            if resp.clicked() {
                self.focus = (!chosen).then_some(p.pid);
            }
        }
        self.over = ui.rect_contains_pointer(Rect::from_min_max(top, pos2(ui.max_rect().right(), ui.cursor().top())));
    }

    // ---------------------------------------------------------------- history

    fn history(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        if self.minutes == 0 {
            self.minutes = 15;
        }
        let x = cx.sensors;
        self.alerts(ui, t, s, x);
        self.recording(ui, t);
        self.measure.show(ui, t);
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| for m in [60, 15, 5] {
                ui::choice(ui, &mut self.minutes, m, format!("{m} min"));
            });
            ui::section(ui, t.t("monitor.hist.title"));
            ui::tip(ui, t.t("monitor.hist.help"));
        });
        // once for each new sample: an hour of readings is not walked in every frame
        let fresh = {
            let g = x.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.1.span().filter(|(_, end)| self.past.as_ref().is_none_or(|p| (p.0, p.1) != (*end, self.minutes))).map(|(start, end)| {
                // while there is less than that, only the minutes that there are
                let seconds = (((end - start) / 60.0).ceil() * 60.0).clamp(60.0, f64::from(self.minutes) * 60.0);
                let points = (seconds / 3.0).min(150.0) as usize;
                (end, self.minutes, seconds, Metric::ALL.into_iter().map(|m| (m, g.1.series(m, seconds, points))).collect())
            })
        };
        if fresh.is_some() {
            self.past = fresh;
        }
        let Some((end, _, seconds, all)) = &self.past else {
            ui::help(ui, t.t("monitor.hist.empty"));
            return;
        };
        let l: Vec<(Metric, &Vec<Option<Bucket>>, Bucket)> = all.iter().filter_map(|(m, v)| Some((*m, v, stats(v)?))).collect();
        disk_map::cells(ui, 400.0, l.len(), |ui, i| {
            let (m, line, b) = l[i];
            let ((icon, tint), name) = (look(m), t.t(m.key()));
            let (r, resp) = board(ui, 150.0, None, &format!("{name}: {} {}, {} {}, {} {}", t.t("monitor.lhm.min"), say(t, m, Some(b.min)), t.tx("média", "average"), say(t, m, Some(b.avg)), t.t("monitor.lhm.max"), say(t, m, Some(b.max))));
            if !ui.is_rect_visible(r) {
                return;
            }
            title(ui, r, icon, tint, name);
            let mut x = r.right() - 24.0;
            for (word, v) in [(t.t("monitor.lhm.max"), b.max), (t.tx("Média", "Average"), b.avg), (t.t("monitor.lhm.min"), b.min)] {
                let v = ui::text_in(ui, &say(t, m, Some(v)), theme::mono(12.0), P.text, 110.0, 1);
                x -= v.size().x;
                ui.painter().galley(pos2(x, r.top() + 13.0), v, P.text);
                let w = ui::text_in(ui, word, FontId::proportional(11.0), P.muted, 60.0, 1);
                x -= w.size().x + 5.0;
                ui.painter().galley(pos2(x, r.top() + 14.0), w, P.muted);
                x -= 12.0;
            }
            let at = Rect::from_min_max(pos2(r.left() + 14.0, r.top() + 40.0), r.max - vec2(14.0, 10.0));
            chart::band(ui, at, &resp, t, &Look { now: *end, seconds: *seconds, least: least(m), limit: None, axis: true, say: &|v| say(t, m, Some(v)) }, line, tint);
        });
        let none: Vec<&str> = all.iter().filter(|(_, v)| v.iter().all(Option::is_none)).map(|(m, _)| t.t(m.key())).collect();
        if !none.is_empty() {
            ui::help(ui, &format!("{} {}.", t.t("monitor.hist.missing"), none.join(", ")));
        }
    }

    fn alerts(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot, x: &Sensors) {
        let mut a = watch::with(|w| w.alerts());
        let before = a.clone();
        ui::card(ui, |ui| {
            ui::setting(ui, "Bell", t.t("monitor.alerts.title"), t.tx("O Windows avisa quando algo fica 10 segundos acima do limite, mesmo com o DarkHub minimizado.", "Windows warns when something stays above its limit for 10 seconds, even with DarkHub minimized."), |ui| ui::switch(ui, &mut a.on, t.t("monitor.alerts.title")));
            let on = a.on;
            // an alert without a reading never fires: say it here
            let r = s.row();
            let none = |m: Metric, pt, en| r[m as usize].is_none().then(|| t.tx(pt, en).to_string());
            let why = [
                blind(s, x).filter(|b| !matches!(b, Blind::Waiting)).map(|b| b.text(t)),
                none(Metric::GpuTemp, "A placa de vídeo não informa a temperatura.", "The graphics card does not report its temperature."),
                none(Metric::DiskTemp, "Nenhum disco informa a temperatura.", "No drive reports its temperature."),
            ];
            let mut own = a.disk_own == Some(true);
            let mut blinds = vec![];
            ui.add_enabled_ui(on, |ui| ui.horizontal_wrapped(|ui| {
                ui.set_min_height(34.0);
                for (i, (((name, v, range, usual), why), o)) in [("CPU", &mut a.cpu, Alerts::CPU, 90), ("GPU", &mut a.gpu, Alerts::GPU, 85), (t.tx("Discos", "Drives"), &mut a.disk, Alerts::DISK, Alerts::DISK_USUAL)].into_iter().zip(why).zip([Of::Cpu, Of::Gpu, Of::Drive]).enumerate() {
                    if i > 0 {
                        ui.add_space(26.0);
                    }
                    let mut watched = v.is_some();
                    ui::icon(ui, of(o).0, 15.0, if on && watched { of(o).1 } else { P.faint });
                    let l = ui::check(ui, &mut watched, name);
                    if l.changed() {
                        *v = watched.then_some(usual);
                    }
                    let Some(v) = v else { continue };
                    blinds.extend(why);
                    if i == 2 {
                        ui::choice(ui, &mut own, true, t.tx("O limite de cada um", "The limit of each one"));
                        ui::choice(ui, &mut own, false, t.tx("Escolher", "Choose"));
                    }
                    if i < 2 || !own {
                        ui.add(egui::DragValue::new(v).range(range).suffix(" °C")).labelled_by(l.id);
                    }
                }
            }));
            for why in blinds.iter().filter(|_| on) {
                note(ui, "AlertTriangle", P.warn, &format!("{} {why}", t.tx("Não vai avisar:", "Will not warn:")));
            }
            a.disk_own = Some(own);
            if a != before {
                self.failed = watch::with(|w| w.set_alerts(a)).err().map(|e| e.to_string());
            }
            if let Some(e) = &self.failed {
                ui::notice(ui, P.bad, e);
            }
        });
    }

    fn recording(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| {
            let (now, last, error) = watch::with(|w| (w.recording.as_ref().map(|r| (r.rows, r.file.clone())), w.last_file.clone(), w.error.clone()));
            ui::setting(ui, "FileText", t.t("monitor.rec.title"), t.t("monitor.rec.help"), |ui| {
                if now.is_some() {
                    if ui::act(ui, "StopFill", t.t("monitor.rec.stop"), true).clicked() {
                        watch::with(|w| w.stop_recording());
                    }
                } else if ui::act(ui, "Radio", t.t("monitor.rec.start"), !self.saving.running()).clicked() {
                    self.saving.open(ui.ctx(), |d| d.add_filter("CSV", &["csv"]).set_file_name("darkhub-sensores.csv").save_file());
                }
            });
            if let Some((rows, file)) = now {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.add(egui::Label::new(format!("{rows} {} {}", t.t("monitor.rec.rows"), file.display())).wrap());
                });
                return;
            }
            if let Some(e) = error {
                ui::notice(ui, P.bad, &format!("{} {e}", t.t("monitor.rec.failed")));
            }
            if let Some(f) = last {
                ui.horizontal(|ui| {
                    ui::at_right(ui, |ui| if ui::act(ui, "FolderOpen", t.t("monitor.rec.show"), true).clicked() {
                        sys::show_in_folder(&f);
                    });
                    ui::icon(ui, "Check", 14.0, P.ok);
                    ui.add(egui::Label::new(format!("{} {}", t.t("monitor.rec.saved"), f.display())).truncate());
                });
            }
        });
    }

    // ---------------------------------------------------------------- latency

    fn latency(&mut self, ui: &mut Ui, cx: &Cx, s: &Snapshot) {
        let t = cx.t;
        let (state, icon, text) = match verdict(s) {
            None => (State::Unknown, "HelpCircle", t.t("monitor.hw.lat.noCounter")),
            Some(2) => (State::Failing, "AlertTriangle", t.tx("Muito alto: um driver ocupa o processador e pode causar engasgos e estalos no som.", "Very high: a driver keeps the processor busy and can cause stutter and audio pops.")),
            Some(1) => (State::Attention, "AlertTriangle", t.tx("Acima do normal. Se durar, atualize os drivers de rede, áudio e vídeo.", "Above normal. If it lasts, update the network, audio and video drivers.")),
            _ => (State::Healthy, "CheckCircle", t.tx("Normal: os drivers quase não ocupam o processador.", "Normal: drivers barely use the processor.")),
        };
        ui::card(ui, |ui| {
            headline(ui, icon, state.color(), text, t.tx("Quanto do processador os drivers ocupam, a cada segundo.", "How much of the processor the drivers take, every second."), |ui| {
                ui::tip(ui, t.tx("Não mede quanto dura cada chamada: um atraso isolado de poucos milissegundos pode não aparecer aqui.", "It does not measure how long each call lasts: a single delay of a few milliseconds may not show here."));
            });
        });
        disk_map::cells(ui, 400.0, 2, |ui, i| {
            if i == 0 {
                Plot::new(t, s, Metric::Kernel).show(ui, cx, 176.0);
                return;
            }
            let name = t.t("monitor.hw.lat.dpcQueued");
            let v = opt(t, s.dpcs, 0, "/s");
            let (r, resp) = board(ui, 176.0, None, &format!("{name}: {v}"));
            title(ui, r, "Activity", part::cpu(), name);
            let g = ui::text_in(ui, &v, theme::mono(19.0), P.strong, r.width() - 28.0, 1);
            ui.painter().galley(pos2(r.left() + 14.0, r.top() + 32.0), g, P.strong);
            let now = cx.sensors.now();
            let samples = watch::with(|w| w.dpcs.iter().map(|(at, v)| (now - at.elapsed().as_secs_f64(), *v)).collect());
            chart::paint(ui, under_title(r), &resp, t, &Look { now, seconds: 60.0, least: Some(1000.0), limit: None, axis: false, say: &|v| opt(t, Some(v), 0, "/s") }, &[Line { samples, tint: part::cpu() }]);
        });
        let l = [
            ("Cpu", t.tx("Núcleo mais ocupado por drivers", "Core most used by drivers"), s.kernel_peak.as_ref().map_or("--".into(), |p| opt(t, Some(p.1), 2, "%")), s.kernel_peak.as_ref().map_or(String::new(), |p| format!("CPU {}", p.0))),
            ("Clock", t.t("monitor.hw.lat.dpcTime"), opt(t, s.dpc, 2, "%"), String::new()),
            ("Clock", t.t("monitor.hw.lat.isrTime"), opt(t, s.isr, 2, "%"), String::new()),
            ("Zap", t.tx("Interrupções por segundo", "Interrupts per second"), opt(t, s.interrupts, 0, "/s"), String::new()),
        ];
        disk_map::cells(ui, 236.0, l.len(), |ui, i| { disk_map::number(ui, l[i].0, part::cpu(), l[i].1, &l[i].2, &l[i].3); });
        ui::card(ui, |ui| self.kernel_drivers(ui, t));
        ui::fold(t.t("monitor.hw.lat.whatTitle")).id_salt("what is dpc").show(ui, |ui| {
            for keys in [&["p1a", "p1b", "p1c"][..], &["p2a", "", "p2b"], &["tipLabel", " ", "tipBody"]] {
                let text: String = keys.iter().map(|k| match *k {
                    "" => "DPC (Deferred Procedure Call)".into(),
                    " " => " ".into(),
                    k => t.t(&format!("monitor.hw.lat.{k}")).to_string(),
                }).collect();
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap());
            }
        });
    }

    fn kernel_drivers(&mut self, ui: &mut Ui, t: &I18n) {
        let all = self.facts.as_ref().map_or(&[][..], |f| &f.drivers);
        let q = self.find_driver.trim().to_lowercase();
        let list: Vec<&facts::Driver> = all.iter().filter(|d| d.name.to_lowercase().contains(&q) || d.display.to_lowercase().contains(&q)).collect();
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| ui::search(ui, &mut self.find_driver, t.tx("Nome do driver, ex.: nvlddmkm", "Name of the driver, e.g. nvlddmkm"), 300.0));
            ui::section(ui, &t.tx("Drivers carregados ({shown} de {total})", "Loaded drivers ({shown} of {total})").replace("{shown}", &list.len().to_string()).replace("{total}", &all.len().to_string()));
        });
        if list.is_empty() {
            ui::help(ui, if self.facts.is_none() { t.t("monitor.hw.lat.readingDrivers") } else if all.is_empty() { "--" } else { t.t("monitor.hw.lat.noDrivers") });
            return;
        }
        let w = ui.available_width() - 40.0;
        ui.spacing_mut().item_spacing.y = 2.0;
        let high = ui.spacing().interact_size.y;
        let row = |ui: &mut Ui, cells: [RichText; 3]| {
            ui.horizontal(|ui| {
                for (c, part) in cells.into_iter().zip([0.18, 0.36, 0.46]) {
                    ui.allocate_ui_with_layout(vec2(w * part, high), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(w * part);
                        ui.add(egui::Label::new(c).truncate());
                    });
                }
            });
        };
        row(ui, [t.t("monitor.procs.name"), t.tx("Descrição", "Description"), t.tx("Arquivo", "File")].map(|n| RichText::new(n).size(11.5).color(P.muted)));
        egui::ScrollArea::vertical().id_salt("kernel drivers").max_height(320.0).min_scrolled_height(320.0).auto_shrink([false, true]).show_rows(ui, high, list.len(), |ui, range| {
            for d in &list[range] {
                let or = |s: &str| if s.is_empty() { "--".to_string() } else { s.to_string() };
                row(ui, [RichText::new(&d.name).font(theme::mono(12.0)).color(P.strong), RichText::new(or(&d.display)).size(12.5), RichText::new(or(&d.path)).font(theme::mono(11.5)).color(P.soft)]);
            }
        });
    }

    // ---------------------------------------------------------------- all the sensors

    fn sensors(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot, x: &Sensors) {
        let Some(a) = &s.advanced else {
            let (icon, text) = if !x.advanced.enabled() { ("Power", t.tx("Os sensores avançados estão desligados", "The advanced sensors are off")) } else if x.advanced.error().is_some() { ("AlertTriangle", t.tx("O leitor de sensores não respondeu", "The sensor reader did not answer")) } else {
                for _ in 0..4 {
                    ui::skeleton(ui, vec2(ui.available_width(), 46.0));
                }
                return;
            };
            ui::empty(ui, icon, text, &x.advanced.error().unwrap_or_else(|| t.tx("Eles mostram tensões, temperaturas, potência, clocks e ventoinhas de cada peça.", "They show voltages, temperatures, power, clocks and fans of each part.").into()), |ui| {
                if ui::go(ui, "Power", if x.advanced.enabled() { t.tx("Tentar de novo", "Try again") } else { t.tx("Ligar os sensores", "Turn the sensors on") }, true).clicked() {
                    if x.advanced.enabled() { x.advanced.restart() } else { x.advanced.set_enabled(true) }
                }
            });
            return;
        };
        if !a.ring0 {
            ui::card(ui, |ui| ui.horizontal(|ui| {
                ui::at_right(ui, |ui| if ui::more(ui, t.tx("Ver Temperaturas", "See Temperatures")).clicked() {
                    self.tab = Tab::Temps;
                });
                note(ui, "AlertTriangle", P.warn, match a.driver {
                    Driver::Ok => t.tx("Faltam os sensores do processador e da placa-mãe: o driver PawnIO está instalado, mas não respondeu.", "The sensors of the processor and the motherboard are missing: the PawnIO driver is installed, but did not answer."),
                    Driver::Missing => t.tx("Faltam os sensores do processador e da placa-mãe: eles só respondem com o driver PawnIO.", "The sensors of the processor and the motherboard are missing: they only answer with the PawnIO driver."),
                    Driver::Blocked => blocked(t),
                    Driver::Unsupported => unsupported(t),
                });
            }));
        }
        let all = watch::flat(s);
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| if ui::act(ui, "RotateCcw", t.t("monitor.lhm.reset"), true).clicked() {
                watch::with(|w| w.extremes.clear());
            });
            ui::search(ui, &mut self.find, t.t("monitor.lhm.filter"), 260.0);
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(t.tx("{n} sensores em {h} peças", "{n} sensors in {h} parts").replace("{n}", &all.len().to_string()).replace("{h}", &a.all.len().to_string())).size(12.5).color(P.muted)).truncate());
        });
        let q = self.find.trim().to_lowercase();
        let mut names = all.iter();
        let mut any = false;
        let seen = watch::with(|w| w.extremes.clone());
        for (i, hw) in a.all.iter().enumerate() {
            // `flat` lists them in this same order
            let rows: Vec<_> = hw.sensors.iter().zip(names.by_ref()).filter(|(_, (k, _))| q.is_empty() || k.to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                continue;
            }
            any = true;
            let (icon, tint) = kind(&hw.kind);
            let open = !q.is_empty() || self.open.get(&i).copied().unwrap_or(i < 2);
            let count = t.tx("{n} sensores", "{n} sensors").replace("{n}", &rows.len().to_string());
            let r = ui::row(ui, ("hw", i), &format!("{}, {count}", hw.name), open, 44.0, |ui| {
                ui::at_right(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    ui::chevron(ui, r.center(), motion::on(ui.ctx(), ui.scope_id().with("turn"), open, motion::BASE), P.soft);
                    ui.label(RichText::new(&count).size(12.0).color(P.muted));
                });
                ui::icon(ui, icon, 17.0, tint);
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(&hw.name).font(theme::semibold(13.5)).color(P.strong)).truncate());
            });
            if r.clicked() {
                self.open.insert(i, !open);
            }
            if !open {
                continue;
            }
            const VALUE: f32 = 110.0;
            const TALL: f32 = 25.0;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL * (rows.len() + 1) as f32), Sense::hover());
            let line = |y: f32, group: &str, name: &str, l: [String; 3], c: Color32| {
                let y = y + TALL / 2.0;
                let put = |x: f32, s: &str, font: FontId, c: Color32, width: f32, right: bool| {
                    let g = ui::text_in(ui, s, font, c, width, 1);
                    ui.painter().galley(pos2(if right { x - g.size().x } else { x }, y - g.size().y / 2.0), g, c);
                };
                put(r.left() + 14.0, group, FontId::proportional(12.0), P.muted, 120.0, false);
                put(r.left() + 144.0, name, FontId::proportional(13.0), c, r.width() - 158.0 - VALUE * 3.0, false);
                for (k, s) in l.iter().enumerate() {
                    put(r.right() - 14.0 - VALUE * (2 - k) as f32, s, theme::mono(12.0), if k == 0 { c } else { P.muted }, VALUE - 10.0, true);
                }
            };
            line(r.top(), "", "", ["monitor.lhm.value", "monitor.lhm.min", "monitor.lhm.max"].map(|k| t.t(k).to_string()), P.muted);
            let mut last = "";
            for (n, (x, (key, _))) in rows.iter().enumerate() {
                let y = r.top() + TALL * (n + 1) as f32;
                let at = Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), TALL));
                let group = format!("monitor.lhm.type.{}", x.kind);
                let new = last != x.kind;
                last = &x.kind;
                if !ui.is_rect_visible(at) {
                    continue;
                }
                if new && n > 0 {
                    ui.painter().hline(at.shrink2(vec2(14.0, 0.0)).x_range(), y, Stroke::new(1.0, P.line));
                }
                let e = seen.get(key);
                line(y, if new { t.t(&group) } else { "" }, &x.name, [Some(x.value), e.map(|e| e.0), e.map(|e| e.1)].map(|v| reading(t, &x.kind, v)), P.text);
            }
        }
        if !any {
            ui::help(ui, t.t("monitor.lhm.noMatch"));
        }
    }

    // ---------------------------------------------------------------- questions

    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some((pid, name)) = self.ending.clone() {
            let q = format!("{} {name}?", t.tx("Encerrar", "End"));
            let text = format!("PID {pid}. {}", t.tx("O programa fecha na hora e o que não foi salvo se perde.", "The program closes at once and anything not saved is lost."));
            if let Some(yes) = ui::confirm(ctx, t, "end", &q, &text, t.tx("Encerrar", "End")) {
                self.ending = None;
                if yes {
                    self.ended = None;
                    self.end_job.start(ctx, move || {
                        let r = end_process(pid, &name);
                        (name, r)
                    });
                }
            }
        }
        if self.install_ask {
            if let Some(yes) = ask_pawnio(ctx, t) {
                self.install_ask = false;
                if yes {
                    self.install.start(ctx, || installer::install_pawnio(&Default::default()));
                }
            }
        }
    }
}

pub fn ask_pawnio(ctx: &egui::Context, t: &I18n) -> Option<bool> {
    let text = t.tx("O DarkHub baixa o PawnIO 2.2.0 do autor (namazso, GitHub), confere o SHA-256 e a assinatura e instala o driver. Ele fica instalado até você removê-lo em Aplicativos do Windows.", "DarkHub downloads PawnIO 2.2.0 from its author (namazso, GitHub), checks the SHA-256 and the signature and installs the driver. It stays installed until you remove it in Windows Apps.");
    ui::confirm(ctx, t, "pawnio", t.tx("Instalar o driver dos sensores?", "Install the driver of the sensors?"), text, t.tx("Instalar", "Install"))
}

/// The five lines of "hottest now": every part by its own temperature, and then its other places while there is room. The
/// memory of a graphics card alone, under the name of the card, read as a wrong temperature of the GPU.
fn hottest_of(heats: &[Heat]) -> Vec<&Heat> {
    let (mut l, more): (Vec<&Heat>, Vec<&Heat>) = heats.iter().partition(|h| h.spot.is_none());
    l.extend(more);
    l.truncate(5);
    l.sort_by(|a, b| b.value.total_cmp(&a.value));
    l
}
fn hottest(ui: &mut Ui, t: &I18n, heats: &[Heat], tall: f32) -> Response {
    let name = t.tx("Mais quentes agora", "Hottest now");
    let l = hottest_of(heats);
    let (r, resp) = board(ui, tall, Some(part::heat()), &format!("{name}: {}", l.iter().map(|h| format!("{} {}", h.name, opt(t, Some(h.value), 0, "°C"))).collect::<Vec<_>>().join(", ")));
    title(ui, r, "Flame", part::heat(), name);
    let at = r.shrink2(vec2(16.0, 0.0)).with_min_y(r.top() + 38.0).with_max_y(r.bottom() - 8.0);
    let step = at.height() / 5.0;
    for (i, h) in l.iter().enumerate() {
        let name = if matches!(h.of, Of::Cpu | Of::Gpu) { short_name(&h.name) } else { h.name.clone() };
        heat_line(ui, t, Rect::from_min_size(at.min + vec2(0.0, step * i as f32), vec2(at.width(), step)), h, &name, place(t, h, &l), at.width() * 0.44);
    }
    if l.is_empty() {
        let g = ui::text_in(ui, t.t("monitor.hw.temps.noProbes"), FontId::proportional(12.5), P.muted, at.width(), 2);
        ui.painter().galley(at.min, g, P.muted);
    }
    resp
}

/// Drivers against the time of the processor. One busy core is enough to make sound pop, and the average hides it.
/// 0 normal, 1 above, 2 very high.
fn kernel_level(total: f32, core: f32) -> u8 {
    if total >= 8.0 || core >= 30.0 { 2 } else { u8::from(total >= 3.0 || core >= 15.0) }
}
fn verdict(s: &Snapshot) -> Option<u8> {
    s.kernel().zip(s.kernel_peak.as_ref()).map(|(total, core)| kernel_level(total, core.1))
}

/// `end_process` answers with codes: the text depends on the language.
fn end_error(t: &I18n, e: &str) -> String {
    match e {
        "gone" => t.tx("já estava encerrado.", "it had already ended.").into(),
        "access" => t.tx("o Windows negou: o programa é protegido (antivírus, anticheat ou parte do sistema).", "Windows refused: the program is protected (antivirus, anti-cheat or part of the system).").into(),
        "critical" => t.tx("o Windows depende dele: encerrar causaria tela azul.", "Windows depends on it: ending it would cause a blue screen.").into(),
        "timeout" => t.tx("o Windows aceitou, mas o programa ainda não fechou depois de 5 segundos.", "Windows accepted, but the program has not closed after 5 seconds.").into(),
        "other" => t.tx("já tinha fechado, e outro programa usa esse número agora. Nada foi encerrado.", "it had already closed, and another program uses that number now. Nothing was ended.").into(),
        e => e.into(),
    }
}

/// Windows and this app cannot go on without these.
fn protected(pid: u32, name: &str) -> bool {
    const KEEP: [&str; 14] = ["system", "registry", "memory compression", "secure system", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "lsaiso.exe", "svchost.exe", "fontdrvhost.exe", "dwm.exe"];
    pid <= 4 || pid == std::process::id() || KEEP.contains(&name.to_lowercase().as_str())
}

/// Ends the process only if that number still belongs to the program the user chose.
fn end_process(pid: u32, name: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::*;
    use windows::core::{BOOL, PWSTR};
    if protected(pid, name) {
        return Err("critical".into());
    }
    unsafe {
        let p = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).map_err(|e| if e.code() == ERROR_INVALID_PARAMETER.to_hresult() { "gone" } else { "access" }.to_string())?;
        let go = || {
            // still listed because someone holds it, but it is over
            if WaitForSingleObject(p, 0) == WAIT_OBJECT_0 {
                return Err("gone".into());
            }
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).map_err(|e| e.to_string())?;
            let path = String::from_utf16_lossy(&b[..n as usize]);
            if !path.rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case(name)) {
                return Err("other".into());
            }
            let mut critical = BOOL(0);
            // ending a critical process is a blue screen
            if IsProcessCritical(p, &mut critical).is_err() || critical.as_bool() {
                return Err("critical".into());
            }
            TerminateProcess(p, 1).map_err(|_| "access".to_string())?;
            if WaitForSingleObject(p, 5000) == WAIT_OBJECT_0 { Ok(()) } else { Err("timeout".into()) }
        };
        let r = go();
        let _ = CloseHandle(p);
        r
    }
}

/// Units of LibreHardwareMonitor.
fn reading(t: &I18n, kind: &str, v: Option<f32>) -> String {
    let (digits, unit) = match kind {
        "Temperature" => (1, "°C"),
        "Voltage" => (3, "V"),
        "Current" => (2, "A"),
        "Power" => (1, "W"),
        "Energy" => (0, "mWh"),
        "Clock" => (0, "MHz"),
        "Frequency" => (0, "Hz"),
        "Fan" => (0, "RPM"),
        "Load" | "Control" | "Level" | "Humidity" => (1, "%"),
        "Data" => (1, "GB"),
        "SmallData" => (0, "MB"),
        "Throughput" => return v.map_or("--".into(), |v| format!("{}/s", t.bytes(f64::from(v)))),
        "TimeSpan" => (0, "s"),
        "Noise" => (0, "dBA"),
        "Flow" => (0, "L/h"),
        _ => (2, ""),
    };
    opt(t, v, digits, unit).trim_end().into()
}

pub fn date(t: &I18n, mdy: &str) -> String {
    // the registry and the firmware both use month-day-year
    match mdy.split(['-', '/']).collect::<Vec<_>>()[..] {
        [m, d, y] if t.lang == dh_core::i18n::Lang::Pt => format!("{d}/{m}/{y}"),
        [m, d, y] => format!("{y}-{m}-{d}"),
        _ => mdy.into(),
    }
}

/// The icon of a part, by the kind that LibreHardwareMonitor gives it.
fn kind(k: &str) -> (&'static str, Color32) {
    match k {
        "Cpu" => of(Of::Cpu),
        k if k.starts_with("Gpu") => of(Of::Gpu),
        "Memory" => of(Of::Memory),
        "Storage" => of(Of::Drive),
        "Network" => ("Network", part::net()),
        "Battery" => ("Battery", P.soft),
        "Cooler" => ("Fan", P.soft),
        "Psu" => ("Zap", P.soft),
        _ => of(Of::Board),
    }
}

fn system(ui: &mut Ui, t: &I18n, s: &Snapshot, f: &Facts) {
    let w = &f.firmware;
    ui::grid(ui, 400.0, 2, |ui, i| ui::card(ui, |ui| if i == 0 {
        headline(ui, "Board", P.sky, if w.board.is_empty() { "--" } else { &w.board }, t.tx("Placa-mãe", "Motherboard"), |_| {});
        ui::facts(ui, "board", &[
            (t.t("monitor.hw.manufacturer").into(), w.board_maker.clone()),
            (t.tx("Computador", "Computer").into(), w.system.clone()),
            (t.tx("Revisão", "Revision").into(), w.board_version.clone()),
            ("BIOS".into(), format!("{} {}", w.bios_maker, w.bios_version).trim().into()),
            (t.tx("Data da BIOS", "BIOS date").into(), date(t, &w.bios_date)),
        ]);
        // nobody should photograph it by accident
        ui::fold(t.tx("Número de série", "Serial number")).show(ui, |ui| ui.label(if w.board_serial.is_empty() { "--" } else { &w.board_serial }));
    } else {
        headline(ui, "Laptop", P.violet, if s.os.is_empty() { "Windows" } else { &s.os }, t.tx("Sistema", "System"), |_| {});
        let (d, h, m) = (s.uptime / 86400, s.uptime / 3600 % 24, s.uptime / 60 % 60);
        ui::facts(ui, "os", &[
            (t.tx("Versão", "Version").into(), format!("{} {}", f.os_version, f.os_edition).trim().into()),
            (t.tx("Compilação", "Build").into(), f.os_build.clone()),
            (t.tx("Nome do computador", "Computer name").into(), s.host.clone()),
            (t.tx("Ligado há", "Uptime").into(), if d > 0 { format!("{d} d {h} h {m} min") } else if h > 0 { format!("{h} h {m} min") } else { format!("{m} min") }),
        ]);
    }));
}

/// Plain text with the parts and the current readings: no serial numbers, addresses or names.
fn report(t: &I18n, s: &Snapshot, f: &Facts) -> String {
    let w = &f.firmware;
    let mut o = format!("DarkHub\nWindows {} ({})\nCPU: {} | {} | {}\n", f.os_version, f.os_build, s.cpu_name, opt(t, s.cpu_load, 0, "%"), opt(t, s.cpu_temp, 0, "°C"));
    o += &format!("{}: {} {} | BIOS {} {}\n", t.t("monitor.tab.mobo"), w.board_maker, w.board, w.bios_version, date(t, &w.bios_date));
    o += &format!("RAM: {} / {}\n", t.bytes(s.ram_used as f64), t.bytes(s.ram_total as f64));
    for m in w.modules.iter().filter(|m| m.size > 0) {
        o += &format!("  {}: {} {} {} MT/s {} {}\n", m.slot, t.bytes(m.size as f64), m.kind, m.running.or(m.rated).unwrap_or(0), m.maker, m.part);
    }
    for g in &s.gpus {
        o += &format!("GPU: {} | {} | {} | driver {}\n", g.name, opt(t, g.load, 0, "%"), opt(t, g.temp, 0, "°C"), if g.driver.is_empty() { "--" } else { &g.driver });
    }
    for d in &s.drives {
        o += &format!("{}: {} {} {} | {}\n", t.t("rescue.disk"), d.model, d.bus, d.size.map_or("--".into(), |b| t.bytes(b as f64)), opt(t, d.temp, 0, "°C"));
    }
    for d in &f.screens {
        o += &format!("{}: {} {} x {} @ {} Hz {}\n", t.t("monitor.tab.displays"), d.name, d.width, d.height, t.num(d.hz, 0), d.link);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{pc, screen_with, still};
    use egui_kittest::kittest::Queryable;

    fn on(tab: Tab, s: Snapshot) -> egui_kittest::Harness<'static, Page> {
        let mut h = screen_with(Page { tab, facts: Some(Facts::default()), ..Default::default() }, Lang::Pt, still(s));
        h.run_steps(3);
        h
    }
    #[test]
    fn every_part_of_a_complete_pc() {
        for (tab, what) in [
            (Tab::Overview, "Mais quentes agora: AMD Ryzen 7 5700 94 °C, NVIDIA GeForce RTX 5060 71 °C, WDC WD20EZRZ 52 °C"),
            (Tab::Overview, "Temperatura da CPU: 94 °C. limite 90 °C"),
            (Tab::Overview, "Atraso dos drivers (DPC/ISR): 0,73%"),
            (Tab::Temps, "AMD Ryzen 7 5700 : 94 °C, Crítico"),
            (Tab::Temps, "KINGSTON SNV3S1000G : 46 °C, Normal"),
            (Tab::Cpu, "Clock da CPU: 4,39 GHz. maior 4,64 GHz"),
            (Tab::Gpu, "Temperatura da GPU: 71 °C. limite 91 °C"),
            (Tab::Gpu, "O clock está segurado agora por"),
            (Tab::Ram, "Livre agora"),
            (Tab::Storage, "WDC WD20EZRZ, E:, Atenção  ·  3 setores não puderam ser lidos, 52 °C"),
            (Tab::Storage, "SanDisk Ultra, G:, Sem leitura  ·  O adaptador esconde a saúde, --"),
            (Tab::Network, "Baixando"),
            (Tab::Procs, "game.exe, PID 1000, CPU 38,2%, 4,7 GB"),
            (Tab::History, "Alertas de temperatura"),
            (Tab::Latency, "Normal: os drivers quase não ocupam o processador."),
            (Tab::Sensors, "0 sensores em 0 peças"),
            (Tab::System, "Windows 11 Pro"),
        ] {
            assert!(on(tab, pc()).query_all_by_label_contains(what).next().is_some(), "{tab:?}: {what}");
        }
    }
    /// The summary has each part by its own temperature, and never only by the memory of a card; in the list each line says
    /// which place it is.
    #[test]
    fn a_part_is_known_by_its_own_temperature() {
        let mut s = pc();
        s.gpus[0].hotspot = Some(79.0);
        on(Tab::Overview, s.clone()).get_by_label("Mais quentes agora: AMD Ryzen 7 5700 94 °C, NVIDIA GeForce RTX 5060 71 °C, WDC WD20EZRZ 52 °C, KINGSTON SNV3S1000G 46 °C, XrayDisk 1TB SSD 41 °C");
        let h = on(Tab::Temps, s);
        h.get_by_label("NVIDIA GeForce RTX 5060 núcleo: 71 °C, Normal");
        h.get_by_label("NVIDIA GeForce RTX 5060 ponto mais quente: 79 °C, Normal");
        let one = |spot, value| Heat { of: Of::Gpu, name: "RTX".into(), spot, value, warm: 80.0, hot: 90.0, own: false };
        let two = [one(Some(["memória de vídeo", "video memory"]), 58.0), one(None, 49.0)];
        assert_eq!(hottest_of(&two).iter().map(|h| h.value).collect::<Vec<_>>(), [58.0, 49.0], "both, while there is room");
    }
    /// Without readings there is a reason and a way out, never a zero.
    #[test]
    fn what_cannot_be_read_says_why() {
        for tab in Tab::MENU.concat() {
            on(tab, Snapshot { ready: true, ..Default::default() });
            on(tab, Snapshot::default());
        }
        let h = on(Tab::Overview, Snapshot { ready: true, ..Default::default() });
        assert!(h.query_all_by_label("Os sensores avançados estão desligados.").next().is_some());
        h.get_by_label("Ligar os sensores");
        let mut s = pc();
        (s.cpu_temp, s.advanced) = (None, Some(std::sync::Arc::new(dh_core::sensors::lhm::Advanced::default())));
        for tab in [Tab::Overview, Tab::Temps, Tab::Cpu] {
            let h = on(tab, s.clone());
            h.get_by_label("Ativar a temperatura");
            assert!(h.query_by_label_contains("Temperatura da CPU: --").is_none(), "{tab:?}");
        }
        s.procs_cpu = false;
        on(Tab::Procs, s).get_by_label("game.exe, PID 1000, CPU --, 4,7 GB");
    }
    #[test]
    fn each_state_of_the_driver_has_its_own_words_and_way_out() {
        use dh_core::sensors::lhm::Advanced;
        let with = |driver, driver_error| {
            let mut s = pc();
            (s.cpu_temp, s.advanced) = (None, Some(std::sync::Arc::new(Advanced { driver, driver_error, ring0: driver == Driver::Ok, ..Default::default() })));
            s
        };
        for tab in [Tab::Overview, Tab::Temps, Tab::Cpu] {
            let h = on(tab, with(Driver::Missing, None));
            assert!(h.query_all_by_label_contains("a um driver, o PawnIO").next().is_some() && h.query_by_label("Ativar a temperatura").is_some(), "{tab:?}");
            let h = on(tab, with(Driver::Blocked, Some(1275)));
            assert!(h.query_all_by_label_contains("anticheat não o deixa abrir").next().is_some(), "{tab:?}");
            assert!(["Tentar de novo", "Reinstalar o driver", "erro 1275"].iter().all(|l| h.query_by_label(l).is_some()), "{tab:?}");
            let h = on(tab, with(Driver::Unsupported, None));
            assert!(h.query_all_by_label_contains("Este PC não consegue usar o driver PawnIO").next().is_some(), "{tab:?}");
            assert!(h.query_by_label("Ativar a temperatura").is_none() && h.query_by_label("Reinstalar o driver").is_none(), "{tab:?}");
            let h = on(tab, with(Driver::Ok, None));
            assert!(h.query_all_by_label_contains("Este processador não informa a temperatura").next().is_some(), "{tab:?}");
        }
        assert!(on(Tab::Sensors, with(Driver::Blocked, None)).query_all_by_label_contains("anticheat").next().is_some());
    }
    #[test]
    fn a_long_name_does_not_cover_the_numbers() {
        let mut s = pc();
        s.procs[0].name = "Microsoft.Management.Services.IntuneWindowsAgent.AgentExecutor.With.A.Very.Long.Name.That.Never.Ends.And.Goes.On.exe".into();
        let h = on(Tab::Procs, s);
        let row = h.get_by_label_contains("Never.Ends").rect();
        let pid = h.get_by_label("1000").rect();
        assert!(pid.right() < row.right() - 2.0 * 146.0 - 104.0, "{pid:?} {row:?}");
    }
    /// A click must end the program that was under the pointer when the hand went down.
    #[test]
    fn the_list_of_programs_holds_still_under_the_pointer() {
        let x = still(pc());
        let shared = x.shared.clone();
        let mut h = screen_with(Page { tab: Tab::Procs, facts: Some(Facts::default()), ..Default::default() }, Lang::Pt, x);
        h.run_steps(3);
        assert_eq!(h.state().order, [1000, 1001, 1002]);
        h.get_by_label_contains("browser.exe, PID 1001").hover();
        h.run_steps(2);
        shared.lock().unwrap().0.procs.iter_mut().for_each(|p| p.cpu = 100.0 - p.cpu);
        h.run_steps(2);
        assert_eq!(h.state().order, [1000, 1001, 1002]);
        h.hover_at(pos2(5.0, 5.0));
        h.run_steps(3);
        assert_eq!(h.state().order, [1002, 1001, 1000]);
    }
    #[test]
    fn ends_only_the_chosen_program() {
        let mut c = dh_core::proc::hidden("ping.exe").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = c.id();
        assert!(end_process(pid, "other.exe").is_err(), "the number now belongs to another program");
        assert!(c.try_wait().unwrap().is_none());
        end_process(pid, "ping.exe").unwrap();
        assert_eq!(end_process(pid, "ping.exe"), Err("gone".into()), "over, but this test still holds it");
        c.wait().unwrap();
        assert_eq!(end_process(0xffff_fff0, "ping.exe"), Err("gone".into()));
        for (pid, name) in [(4, "System"), (900, "lsass.exe"), (std::process::id(), "me.exe"), (900, "CSRSS.exe")] {
            assert!(protected(pid, name));
        }
        assert!(!protected(900, "notepad.exe"));
    }
    #[test]
    fn a_volume_without_room() {
        const GB: u64 = 1 << 30;
        assert_eq!([(105, 931), (74, 954), (150, 3725), (20, 931), (4, 118), (30, 118), (0, 0)].map(|(f, t)| room(f * GB, t * GB)), [State::Healthy, State::Attention, State::Healthy, State::Failing, State::Failing, State::Healthy, State::Unknown]);
    }
    #[test]
    fn one_busy_core_counts() {
        assert_eq!([(0.5, 2.0), (1.0, 16.0), (2.0, 40.0), (3.5, 5.0), (9.0, 12.0)].map(|(a, b)| kernel_level(a, b)), [0, 1, 2, 1, 2]);
    }
    #[test]
    fn units_and_dates() {
        let (pt, en) = (I18n::new(dh_core::i18n::Lang::Pt), I18n::new(dh_core::i18n::Lang::En));
        assert_eq!((reading(&pt, "Voltage", Some(1.25)), reading(&en, "Fan", Some(900.0)), reading(&pt, "Load", None)), ("1,250 V".into(), "900 RPM".into(), "--".into()));
        assert_eq!((date(&pt, "11-28-2026"), date(&en, "11/28/2026"), date(&pt, "")), ("28/11/2026".into(), "2026-11-28".into(), "".into()));
    }
    #[test]
    fn a_choice_of_the_alerts_is_written() {
        use dh_core::Page as _;
        assert!(dh_core::settings::testing());
        let (ctx, t) = (egui::Context::default(), I18n::new(dh_core::i18n::Lang::En));
        let mut p = Page::default();
        assert!(p.choose(true, &t, &ctx) && p.background(&t).unwrap().on);
        let file = dh_core::settings::data_dir().join("sensor-alerts.json");
        assert!(std::fs::read_to_string(&file).unwrap().contains(r#""on": true"#));
        assert!(p.choose(false, &t, &ctx) && !p.background(&t).unwrap().on);
        std::fs::remove_file(file).unwrap();
    }
}
