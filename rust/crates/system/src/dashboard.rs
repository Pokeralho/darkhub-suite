//! Dashboard: how the PC is, in one look, and the quick maintenance actions.
use crate::score::{self, Score};
use crate::{maintenance, memory, temp};
use dh_core::activity;
use dh_core::chart::{self, Look};
use dh_core::history::Metric;
use dh_core::i18n::I18n;
use dh_core::nav::Note;
use dh_core::sensors::{Heat, Of, Snapshot};
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Job};
use dh_core::{Cx, motion, nav, parts, proc, sys, work};
use eframe::egui::{self, Align, Align2, Color32, Context, FontId, Layout, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, ViewportId, WidgetInfo, pos2, vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// A count older than this is made again when the page opens.
const OLD: i64 = 10 * 60_000;
/// Four of these side by side, or two when the window is narrow: the longest title of a tile fits.
const COLUMN: f32 = 242.0;
/// The three cards of the second line.
const SECOND: f32 = 164.0;
const THIRD: f32 = 214.0;

fn ago(t: &I18n, at: i64) -> String {
    let m = (crate::now() - at).max(0) / 60_000;
    let (k, n) = match m {
        0 => return t.t("dashboard.ago.now").into(),
        1..60 => ("dashboard.ago.min", m),
        60..1440 => ("dashboard.ago.h", m / 60),
        _ => ("dashboard.ago.d", m / 1440),
    };
    t.t(k).replace("{n}", &n.to_string())
}

// ---- what asks for attention

/// Averages of ten seconds: one sample alone says little, and the state must not flicker. Nothing while there are too few.
#[derive(Default)]
struct Calm {
    cpu: Option<f32>,
    memory: Option<f32>,
    disk: Option<f32>,
    drivers: Option<f32>,
}
impl Calm {
    fn now(cx: &Cx) -> Self {
        let g = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner());
        if g.1.span().is_none_or(|(a, b)| b - a < 8.0) {
            return Self::default();
        }
        let of = |m| g.1.average(m, 10.0);
        Self { cpu: of(Metric::CpuLoad), memory: of(Metric::RamUsed), disk: of(Metric::DiskActivity), drivers: of(Metric::Kernel) }
    }
}

/// Drivers against the time of the processor, with the limits of the Monitor: 0 normal, 1 above, 2 very high. One busy core is enough to
/// make sound pop. A level is left only some way below its limit, so that it does not come and go.
fn kernel_level(total: f32, core: f32, was: u8) -> u8 {
    let over = |level: u8, v: f32, limit: f32| v >= if was >= level { limit * 0.75 } else { limit };
    if over(2, total, 8.0) || over(2, core, 30.0) { 2 } else { u8::from(over(1, total, 3.0) || over(1, core, 15.0)) }
}

/// The past in a chart that widens with the history: in steps of a tenth, so that what is drawn does not change with every reading.
fn past(age: f64) -> f64 {
    (120.0 * 1.1f64.powf((age / 120.0).max(1.0).log(1.1).ceil())).min(3600.0)
}

/// What works at its limit now, `drivers` at their highest level: why the PC feels slow. It passes by itself, so it is no warning.
fn busy(t: &I18n, c: &Calm, drivers: bool, was: &[Note]) -> Vec<Note> {
    let l = [
        ("busy-cpu", "Cpu", c.cpu, 95.0, t.tx("Processador no limite", "Processor at its limit"), "procs"),
        ("busy-memory", "MemoryStick", c.memory, 85.0, t.tx("Memória quase cheia", "Memory nearly full"), "ram"),
        ("busy-disk", "HardDrive", c.disk, 95.0, t.tx("Disco no limite", "Drive at its limit"), "storage"),
        ("busy-drivers", "Timer", c.drivers.filter(|_| drivers), 0.0, t.tx("Drivers ocupam o processador", "Drivers take up the processor"), "latency"),
    ];
    l.into_iter().filter_map(|(id, icon, v, from, text, tab)| {
        // it goes only some way below its limit, so that it does not come and go
        let from = if was.iter().any(|n| n.id == id) { from * 0.95 } else { from };
        let text = format!("{text}: {}%", t.num(f64::from(v.filter(|v| *v >= from)?), 0));
        Some(Note { id, icon, text: [text.clone(), text], page: "monitor", tab: tab.into(), bad: false })
    }).collect()
}

/// A part that stays too hot asks for the user, whatever page is open: ten readings in a row begin it, and it ends five degrees below.
/// The limits are those of the part itself, or what is usual for its kind.
#[derive(Default)]
struct Hot(u32);
impl Hot {
    /// Called with every reading. `None`: nothing to say about it.
    fn see(&mut self, l: Vec<Heat>) -> Option<Heat> {
        let less = if self.0 >= 10 { 5.0 } else { 0.0 };
        let worst = l.into_iter().filter(|h| h.value >= h.hot - less).max_by(|a, b| (a.value - a.hot).total_cmp(&(b.value - b.hot)));
        self.0 = if worst.is_some() { self.0 + 1 } else { 0 };
        worst.filter(|_| self.0 >= 10)
    }
}
fn hot(h: &Heat) -> Note {
    let [pt, en] = match h.of {
        Of::Cpu => ["Processador", "Processor"],
        Of::Gpu => ["Placa de vídeo", "Graphics card"],
        Of::Drive => ["Disco", "Drive"],
        Of::Memory => ["Memória", "Memory"],
        Of::Board => ["Placa-mãe", "Motherboard"],
    };
    Note { id: "heat", icon: "Thermometer", text: [format!("{pt} no limite de temperatura: {:.0} °C", h.value), format!("{en} at its temperature limit: {:.0} °C", h.value)], page: "monitor", tab: "temps".into(), bad: true }
}

// ---- actions

/// An action with a tile of its own: what it is doing and how the last time went.
#[derive(Default)]
struct Quick {
    job: Job<Result<String, String>>,
    last: Option<Result<String, String>>,
}
impl Quick {
    fn go(&mut self, ctx: &Context, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        if !self.job.running() {
            self.last = None;
            self.job.start(ctx, f);
        }
    }
    /// The tile. `line` is what it does; `doing`, what it says meanwhile. True: clicked.
    fn tile(&mut self, ui: &mut Ui, t: &I18n, icon: &'static str, tint: Color32, title: &str, line: &str, doing: &str, tip: &str) -> bool {
        if let Some(r) = self.job.poll() {
            self.last = Some(r.unwrap_or_else(|()| Err(crate::explain(t, ""))));
        }
        let busy = self.job.running();
        let (icon, tint, line) = match &self.last {
            _ if busy => (icon, tint, doing),
            Some(Ok(s)) => ("CheckCircle2", P.ok, &**s),
            Some(Err(s)) => ("AlertTriangle", P.bad, &**s),
            None => (icon, tint, line),
        };
        let r = ui::tile(ui, icon, tint, title, line, None);
        if busy {
            let at = Rect::from_center_size(r.rect.right_top() + vec2(-24.0, 24.0), Vec2::splat(18.0));
            ui.new_child(UiBuilder::new().id_salt("busy").max_rect(at)).scope(|ui| ui::spinner(ui));
        }
        let r = match &self.last {
            Some(Err(e)) => r.on_hover_text(format!("{e}\n{}", t.tx("Clique para tentar de novo.", "Click to try again."))),
            _ => r.on_hover_text(tip),
        };
        r.clicked() && !busy
    }
}

fn free_memory(t: &I18n) -> Result<String, String> {
    match memory::trim(0).freed {
        None => Err(t.t("dashboard.ram.fail").into()),
        Some(b) if b < 1 << 20 => Ok(t.tx("Não havia nada parado para liberar", "There was nothing idle to free").into()),
        Some(b) => {
            let s = format!("{} {}", t.bytes(b as f64), t.tx("liberados", "freed"));
            activity::add("dashboard", t.t("dashboard.ram.activity"), &s);
            Ok(s)
        }
    }
}

/// Restore point now. The answer is its number, checked in Windows' own list.
fn restore_point(t: &I18n) -> Result<String, String> {
    let _busy = proc::Busy::new("a criação do ponto de restauração", "the creation of the restore point");
    let o = crate::ps(&["restorePoint"], &serde_json::Value::Null, 300).map_err(|e| crate::explain(t, &e))?;
    let n = o.lines().find_map(|l| l.strip_prefix("DHRP|")).ok_or_else(|| crate::explain(t, "NO_RESTORE_POINT"))?;
    let s = format!("{} {}", t.tx("Criado, número", "Created, number"), n.trim());
    activity::add("dashboard", t.t("dashboard.restore.done"), &format!("{} {}", t.tx("Número", "Number"), n.trim()));
    Ok(s)
}

/// DISM and SFC in their own window, so the user follows them.
fn repair() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    std::process::Command::new(format!(r"{root}\System32\cmd.exe")).raw_arg(format!(r#"/k ""{root}\System32\Dism.exe" /Online /Cleanup-Image /RestoreHealth & "{root}\System32\sfc.exe" /scannow""#)).creation_flags(0x10).spawn().map(|_| ())
}

/// What a cleaning did, for the card.
struct Cleaned {
    /// `None`: it did not get to the end, or another cleaning was running.
    found: Option<temp::Found>,
    /// Asked to empty the Recycle Bin: how much was in it, or `None` when something is still there.
    bin: Option<Option<u64>>,
    at: Instant,
}
impl Cleaned {
    fn bytes(&self) -> u64 {
        self.found.map_or(0, |f| f.bytes) + self.bin.flatten().unwrap_or(0)
    }
    /// What stayed, and why.
    fn left(&self, t: &I18n) -> String {
        let Some(f) = &self.found else { return t.tx("tente de novo daqui a pouco", "try again in a moment").into() };
        let mut l = vec![];
        if f.partial {
            l.push(t.tx("você parou antes do fim", "you stopped it before the end").to_string());
        } else if f.kept > 0 {
            let many = if f.kept == 1 { t.tx("ficou, em uso ou recente", "was left, in use or recent") } else { t.tx("ficaram, em uso ou recentes", "were left, in use or recent") };
            l.push(format!("{} {many}", t.num(f.kept as f64, 0)));
        }
        if self.bin == Some(None) {
            l.push(t.tx("a Lixeira não esvaziou", "the Recycle Bin was not emptied").into());
        }
        l.join(", ")
    }
}

/// What the snapshot does not keep about drivers: the core they use most over the last ten samples, and how it was called.
#[derive(Default)]
struct Kernel {
    at: f64,
    cores: std::collections::VecDeque<f32>,
    level: u8,
    timer: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Clean,
    Repair,
}

#[derive(Default)]
pub struct Page {
    score: Score,
    /// What works at its limit, as it was said in the last frame.
    busy: Vec<Note>,
    /// The Recycle Bin goes too, and is in the number.
    bin: bool,
    /// "Clean" was clicked before the first count ended.
    waits: bool,
    /// How wide that button is.
    button: f32,
    ask: Option<Ask>,
    /// What Windows Update left behind, asked when the question opens.
    updates: Option<Option<temp::Found>>,
    updates_job: Job<Option<temp::Found>>,
    with_updates: bool,
    cleaning: Job<Option<Cleaned>>,
    /// How much this cleaning should free.
    goal: u64,
    cleaned: Option<Cleaned>,
    memory: Quick,
    point: Quick,
    repair: Quick,
    kernel: Kernel,
    /// What the slow readings behind the page already brought.
    read: Arc<AtomicBool>,
    on_screen: bool,
    tip: crate::ours::Tip,
}

impl Page {
    /// Everything slow, each time the page comes on screen. What was known stays on it meanwhile.
    fn visit(&mut self, ctx: &Context) {
        self.score.read(ctx);
        let (ctx, read) = (ctx.clone(), self.read.clone());
        std::thread::spawn(move || {
            work::quiet();
            temp::load();
            maintenance::read();
            activity::list();
            read.store(true, Relaxed);
            ctx.request_repaint_of(ViewportId::ROOT);
            if temp::now().last.is_none_or(|l| crate::now() - l.at > OLD) {
                temp::count(4);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        });
    }

    /// How much the cleaning that is running should free: of this page, or of the scheduled maintenance.
    fn goal(&self, now: &temp::State) -> Option<u64> {
        if self.cleaning.running() { Some(self.goal) } else { now.run.as_ref().filter(|r| r.cleaning).map(|_| now.last.map_or(0, |l| l.found.bytes)) }
    }

    /// How much "Clean" would free.
    fn size(&self, l: &temp::Last) -> u64 {
        l.found.bytes + if self.bin { l.bin.unwrap_or(0) } else { 0 }
    }

    /// The same warnings as the home page and, in a quiet colour, what is only busy.
    fn state(&mut self, ui: &mut Ui, cx: &mut Cx, calm: &Calm, ready: bool) {
        let t = cx.t;
        let asks = nav::asks();
        self.busy = busy(t, calm, self.kernel.level == 2, &self.busy);
        let (icon, text, c) = match asks.len() {
            0 if !ready => ("", t.tx("Lendo", "Reading").to_string(), P.muted),
            0 if self.busy.is_empty() => ("CheckCircle2", t.tx("Sem avisos", "No warnings").into(), P.ok),
            0 => ("Activity", t.tx("PC ocupado", "PC is busy").into(), P.soft),
            n => ("AlertTriangle", if n == 1 { t.tx("1 aviso", "1 warning").into() } else { format!("{n} {}", t.tx("avisos", "warnings")) }, if asks.iter().any(|n| n.bad) { P.bad } else { P.warn }),
        };
        let g = ui::text_in(ui, &text, theme::semibold(13.0), c, 200.0, 1);
        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 46.0, 34.0), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {text}", t.tx("Estado do PC", "State of the PC"))));
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
        ui.painter().rect(r, 10.0, c.gamma_multiply(0.10 + 0.06 * hot), Stroke::new(1.0, c.gamma_multiply(0.28 + 0.3 * hot)), StrokeKind::Inside);
        let at = pos2(r.left() + 19.0, r.center().y);
        if icon.is_empty() {
            ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(at, Vec2::splat(16.0)))).scope(|ui| ui::spinner(ui));
        } else {
            ui::icon_at(ui, icon, at, 16.0, c);
        }
        ui.painter().galley(pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, c);
        let l: Vec<_> = asks.iter().map(|n| (n, if n.bad { P.bad } else { P.warn })).chain(self.busy.iter().map(|n| (n, P.soft))).collect();
        if l.is_empty() {
            resp.on_hover_text(t.tx("Temperaturas, memória, discos, drivers e segurança, sem nada fora do normal", "Temperatures, memory, drives, drivers and security, with nothing out of the ordinary"));
            return;
        }
        egui::Popup::from_toggle_button_response(&resp).width(380.0).show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, (n, c)) in l.iter().enumerate() {
                let text = n.text(t);
                let r = ui::row(ui, i, text, false, 40.0, |ui| {
                    ui::at_right(ui, |ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui::chevron(ui, r.center(), 0.0, P.soft);
                    });
                    ui::icon(ui, n.icon, 17.0, *c);
                    ui.add_space(4.0);
                    ui::lines(ui, text, "");
                });
                if r.clicked() {
                    nav::go_to(cx, n.page, &n.tab);
                }
            }
        });
    }

    fn dials(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Snapshot) {
        let t = cx.t;
        let warm = |v: Option<f32>| v.map(|v| format!("{v:.0} °C"));
        let watts = |v: Option<f32>| v.map(|v| format!("{v:.0} W"));
        let size = |b: u64| t.bytes(b as f64);
        let rate = |v: Option<f64>| v.map(|v| format!("{}/s", t.bytes(v)));
        let of = |a: u64, b: u64| format!("{} {} {}", size(a), t.tx("de", "of"), size(b));
        // what could not be read is not on the list
        let row = |a: &str, b: Option<String>| b.map(|b| (a.to_string(), b));
        let (temp, power) = (t.tx("Temperatura", "Temperature"), t.tx("Consumo", "Power"));
        let mut drives: Vec<_> = s.volumes.iter().filter(|v| v.total > 0).collect();
        drives.sort_by(|a, b| a.mount.cmp(&b.mount));
        let mut drives: Vec<_> = drives.into_iter().map(|v| row(v.letter(), Some(format!("{} {}", of(v.free, v.total), t.tx("livres", "free"))))).collect();
        drives.extend([row(t.tx("Leitura", "Reading"), rate(s.disk_read)), row(t.tx("Gravação", "Writing"), rate(s.disk_write))]);
        let cores = s.cores_physical.map(|n| format!("{n} ({} threads)", s.cores.len()));
        let clock = s.cpu_clock.map(|v| format!("{} GHz", t.num(f64::from(v) / 1000.0, 1)));
        let (used, active) = (t.tx("em uso", "in use"), t.tx("de atividade", "active"));
        // the card, its line, what the line is, and what is under the mouse
        let cards = [
            (parts::cpu(t, s), Metric::CpuLoad, used, vec![row(t.tx("Modelo", "Model"), Some(s.cpu_name.trim().into())), row(t.tx("Núcleos", "Cores"), cores), row(temp, warm(s.cpu_temp)), row(t.tx("Frequência", "Clock"), clock), row(power, watts(s.cpu_power))]),
            (parts::gpu(t, s), Metric::GpuLoad, used, s.main_gpu().map(|g| vec![
                row(t.tx("Modelo", "Model"), Some(g.name.clone())), row(temp, warm(g.temp)), row(power, watts(g.power)),
                row(t.tx("Memória de vídeo", "Video memory"), g.vram_used.zip(g.vram_total).map(|(a, b)| of(a, b))), row("Driver", Some(g.driver.clone()).filter(|d| !d.is_empty())),
            ]).unwrap_or_default()),
            (parts::memory(t, s), Metric::RamUsed, used, vec![]),
            (parts::drives(t, s), Metric::DiskActivity, active, drives),
        ];
        ui::spans(ui, COLUMN, 4, &[(1, 92.0 + 68.0); 4], |ui, n| {
            let (part, line, what, facts) = &cards[n];
            let r = ui::dial_tall(ui, &part.dial(), 68.0, |ui, r, over| {
                chart::live(ui, r, over, cx, &[(*line, part.tint)], 60.0, None, &|v| format!("{v:.0}% {what}"));
                if s.ready && *line == Metric::DiskActivity {
                    // the ring over it is the space: two numbers on one card
                    ui.painter().text(r.center_bottom(), Align2::CENTER_BOTTOM, t.tx("atividade", "activity"), theme::mono(10.0), P.muted);
                }
            });
            if s.ready && !facts.is_empty() {
                // only over the upper part: the chart has a value of its own under the mouse
                let top = ui.interact(r.rect.with_max_y(r.rect.top() + 88.0), r.id.with("facts"), Sense::hover());
                top.on_hover_ui(|ui| drop(egui::Grid::new("facts").num_columns(2).spacing([20.0, 5.0]).show(ui, |ui| for (name, value) in facts.iter().flatten() {
                    ui.label(RichText::new(name).color(P.muted));
                    ui.add(egui::Label::new(RichText::new(value).color(P.text)).extend());
                    ui.end_row();
                })));
            }
            if r.clicked() {
                nav::go_to(cx, part.page, &part.tab);
            }
        });
    }

    fn junk(&mut self, ui: &mut Ui, cx: &mut Cx, now: &temp::State) {
        let t = cx.t;
        let run = now.run.as_ref();
        let goal = self.goal(now);
        let cleaning = goal.is_some();
        let bytes = |f: &temp::Found, b: u64| format!("{}{}", if f.partial { "≥ " } else { "" }, t.bytes(b as f64));
        let tint = P.corona;
        let name = match &self.cleaned {
            _ if cleaning => t.tx("Limpando", "Cleaning"),
            Some(Cleaned { found: Some(_), .. }) => t.tx("Limpeza feita", "Cleaning done"),
            _ => t.tx("Lixo para limpar", "Junk to clean"),
        };
        let sum = run.map(|r| r.sum()).unwrap_or_default();
        let nothing = now.last.is_some_and(|l| self.size(&l) < 1 << 20);
        let (icon, tint, big, line) = match (&self.cleaned, &now.last) {
            _ if cleaning => {
                let sum = if run.is_some_and(|r| r.cleaning) { sum } else { Default::default() };
                ("Eraser", tint, t.bytes(sum.bytes as f64), format!("{} {}, {} {}", t.tx("de", "of"), t.bytes(goal.unwrap_or(0) as f64), t.num(sum.files as f64, 0), t.tx("arquivos até agora", "files so far")))
            }
            (Some(c @ Cleaned { found: None, .. }), _) => ("AlertTriangle", P.bad, t.tx("Não terminou", "It did not finish").into(), c.left(t)),
            (Some(c), _) => ("CheckCircle2", P.ok, format!("{} {}", t.bytes(c.bytes() as f64), t.tx("liberados", "freed")), c.left(t)),
            (None, Some(_)) if nothing => ("CheckCircle2", P.ok, t.tx("Sem temporários antigos", "No old temporary files").into(), String::new()),
            (None, Some(l)) => ("Trash2", tint, bytes(&l.found, self.size(l)), format!("{} {}", t.num(l.found.files as f64, 0), t.tx("arquivos com mais de 24 horas", "files over 24 hours old"))),
            (None, None) => ("Trash2", tint, if sum.files > 0 { t.bytes(sum.bytes as f64) } else { "--".into() }, t.tx("Contando os arquivos temporários", "Counting the temporary files").into()),
        };
        let line = match now.last.filter(|_| !cleaning && self.cleaned.is_none()) {
            Some(l) => [Some(line).filter(|s| !s.is_empty()), Some(format!("{} {}", if nothing { t.tx("contado", "counted") } else { t.tx("contados", "counted") }, ago(t, l.at)))].into_iter().flatten().collect::<Vec<_>>().join(", "),
            None => line,
        };
        let mut line: String = line;
        if let Some(c) = line.chars().next() {
            line = c.to_uppercase().chain(line.chars().skip(1)).collect();
        }
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), SECOND), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {big}. {line}")));
            let hot = ui::surface(ui, r, &resp, tint, false);
            ui::glyph_at(ui, icon, tint, Rect::from_center_size(r.min + vec2(50.0, 54.0), Vec2::splat(60.0)), hot);
            let (x, w) = (r.left() + 98.0, r.width() - 98.0 - 52.0);
            for (y, s, f, c) in [(17.0, name, theme::medium(11.5), tint), (32.0, &*big, theme::display(30.0), P.strong), (73.0, &*line, FontId::proportional(12.5), P.muted)] {
                let g = ui::text_in(ui, s, f, c, w, 1);
                ui.painter().galley(pos2(x, r.top() + y), g, c);
            }
            // counting again is quiet: the last number stays
            let corner = Rect::from_center_size(r.right_top() + vec2(-34.0, 32.0), vec2(30.0, 28.0));
            let mut c = ui.new_child(UiBuilder::new().id_salt("again").max_rect(corner).layout(Layout::left_to_right(Align::Center)));
            if self.waits {
                // the one in the place of the button is enough
            } else if run.is_some_and(|r| !r.cleaning) {
                c.add_space(6.0);
                ui::spinner(&mut c).on_hover_text(t.tx("Contando", "Counting"));
            } else if !cleaning && ui::icon_button(&mut c, "RefreshCw", t.tx("Contar de novo", "Count again")).clicked() {
                self.cleaned = None;
                temp::count_behind(ui.ctx(), 4);
            }
            let foot = Rect::from_min_max(pos2(r.left() + 20.0, r.bottom() - 48.0), pos2(r.right() - 16.0, r.bottom() - 14.0));
            let mut f = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(foot).layout(Layout::left_to_right(Align::Center)));
            self.foot(&mut f, cx, now, nothing);
        });
        if run.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }

    /// The lower line of the junk card: the bin, the deep cleaning and the button; while it cleans, how far it is.
    fn foot(&mut self, ui: &mut Ui, cx: &mut Cx, now: &temp::State, nothing: bool) {
        let t = cx.t;
        if let Some(goal) = self.goal(now) {
            let run = now.run.as_ref().filter(|r| r.cleaning);
            ui::at_right(ui, |ui| {
                if ui::act(ui, "StopFill", t.tx("Parar", "Stop"), true).clicked() && let Some(r) = run {
                    r.stop();
                }
            });
            let done = run.map_or(1.0, |r| r.sum().bytes as f32 / goal.max(1) as f32);
            ui::bar(ui, done, P.corona, (ui.available_width() - 8.0).max(40.0));
            return;
        }
        ui::at_right(ui, |ui| {
            if self.waits {
                // where the button was, so that nothing moves
                let (r, _) = ui.allocate_exact_size(vec2(self.button, 32.0), Sense::hover());
                ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(r.center(), Vec2::splat(18.0)))).scope(|ui| ui::spinner(ui));
            } else if !(nothing || self.cleaned.is_some()) {
                let r = ui::go(ui, "Eraser", t.tx("Limpar", "Clean"), true);
                self.button = r.rect.width();
                self.waits = r.clicked();
                if self.waits && now.last.is_none() && now.run.is_none() {
                    temp::count_behind(ui.ctx(), 4);
                }
            }
            ui.add_space(8.0);
            if ui::more(ui, t.tx("Limpeza profunda", "Deep cleaning")).on_hover_text(nav::about(t, "cleaner")).clicked() {
                nav::go_to(cx, "cleaner", "");
            }
        });
        let Some(l) = now.last else { return };
        let (bin, name) = (l.bin.unwrap_or(0), t.tx("Lixeira", "Recycle Bin"));
        if bin > 0 {
            ui::switch(ui, &mut self.bin, name).on_hover_text(t.tx("Esvaziar também a Lixeira", "Empty the Recycle Bin too"));
            ui.label(RichText::new(format!("{name}, {}", t.bytes(bin as f64))).size(12.5).color(if self.bin { P.text } else { P.soft }));
        } else {
            self.bin = false;
            ui.label(RichText::new(t.tx("Lixeira vazia", "Recycle Bin empty")).size(12.5).color(P.muted));
        }
    }

    fn network(&self, ui: &mut Ui, cx: &mut Cx, s: &Snapshot) {
        let (t, part) = (cx.t, parts::network(cx.t, s));
        let r = ui::dial_tall(ui, &part.dial(), SECOND - 92.0, |ui, r, over| {
            chart::live(ui, r, over, cx, &[(Metric::NetDown, part.tint), (Metric::NetUp, P.soft)], 60.0, Some(100_000.0), &|v| format!("{}/s", t.bytes(f64::from(v))));
        });
        if r.clicked() {
            nav::go_to(cx, part.page, &part.tab);
        }
    }

    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let hue = nav::section("system").map_or(P.corona, nav::Section::tint);
        ui::spans(ui, COLUMN, 4, &[(1, 92.0); 4], |ui, n| match n {
            0 => {
                let tip = t.tx("Tira da memória o que os programas parados não estão usando. O efeito é temporário: cada um volta a carregar o que precisar.", "Takes out of memory what idle programs are not using. The effect is temporary: each one loads back what it needs.");
                if self.memory.tile(ui, t, "MemoryStick", part::ram(), t.tx("Liberar memória", "Free memory"), t.tx("Dos programas parados", "From idle programs"), t.tx("Liberando", "Freeing"), tip) {
                    let t = t.clone();
                    self.memory.go(ui.ctx(), move || free_memory(&t));
                }
            }
            1 => {
                let tip = t.tx("Um retrato do Windows para voltar atrás, na Restauração do Sistema. Não guarda os seus arquivos.", "A picture of Windows to go back to, in System Restore. It does not keep your files.");
                if self.point.tile(ui, t, "LifeBuoy", hue, t.tx("Ponto de restauração", "Restore point"), t.tx("Para voltar se algo der errado", "To go back if things break"), t.tx("Criando, leva até um minuto", "Creating, it takes up to a minute"), tip) {
                    let t = t.clone();
                    self.point.go(ui.ctx(), move || restore_point(&t));
                }
            }
            2 => {
                let tip = t.tx("Confere e conserta os arquivos do Windows com o DISM e o SFC, em uma janela própria.", "Checks and mends the files of Windows with DISM and SFC, in a window of its own.");
                if self.repair.tile(ui, t, "Wrench", hue, t.tx("Reparar o Windows", "Repair Windows"), t.tx("Conserta os arquivos dele", "Mends its files"), "", tip) {
                    self.ask = Some(Ask::Repair);
                }
            }
            _ => {
                let line = match maintenance::coming(t) {
                    None => String::new(),
                    Some(None) => t.tx("Nada agendado ainda", "Nothing scheduled yet").into(),
                    Some(Some(s)) => format!("{}: {s}", t.tx("Próxima", "Next")),
                };
                if ui::tile(ui, "Clock", hue, nav::name(t, "maintenance"), &line, None).clicked() {
                    nav::go_to(cx, "maintenance", "");
                }
            }
        });
    }

    /// Drivers against the time of the processor: what makes games stutter and sound pop.
    fn drivers(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Snapshot, calm: &Calm) {
        let t = cx.t;
        let (at, age) = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).1.span().map_or((0.0, 0.0), |(a, b)| (b, b - a));
        let k = &mut self.kernel;
        if at > k.at {
            k.cores.push_back(s.kernel_peak.as_ref().map_or(0.0, |k| k.1));
            if k.cores.len() > 10 {
                k.cores.pop_front();
            }
            (k.at, k.timer) = (at, dh_optimizer::win::timer_ms());
        }
        let core = k.cores.iter().sum::<f32>() / k.cores.len().max(1) as f32;
        let level = calm.drivers.map(|v| kernel_level(v, core, k.level));
        k.level = level.unwrap_or(0);
        let (word, tint) = match level {
            None => (t.tx("Medindo", "Measuring"), part::cpu()),
            Some(0) => (t.tx("Normal", "Normal"), part::cpu()),
            Some(1) => (t.tx("Acima do normal", "Above normal"), P.warn),
            Some(_) => (t.tx("Muito alto", "Very high"), P.bad),
        };
        // what made it so
        let share = match calm.drivers.or(s.kernel()) {
            None => String::new(),
            Some(total) if k.level > 0 && core / 15.0 > total / 3.0 => format!("{core:.0}% {}", t.tx("em um núcleo", "of one core")),
            Some(total) => format!("{}% {}", t.num(f64::from(total), 1), t.tx("da CPU", "of the CPU")),
        };
        let d = ui::Dial { icon: "Timer", tint, name: t.tx("Drivers e interrupções", "Drivers and interrupts"), value: None, alarm: false, text: "", line: word, detail: &share };
        let per = |v: Option<f32>| v.map_or("--".into(), |v| t.num(f64::from(v), 0));
        let r = ui::dial_tall(ui, &d, THIRD - 92.0, |ui, r, over| {
            let facts = [("DPCs/s", per(s.dpcs)), (t.tx("Interrupções/s", "Interrupts/s"), per(s.interrupts)), ("Timer", k.timer.map_or("--".into(), |v| format!("{} ms", t.num(v, 1))))];
            let mut x = r.right();
            for (name, value) in facts.iter().rev() {
                let (a, b) = (ui::text_in(ui, name, FontId::proportional(11.0), P.muted, 110.0, 1), ui::text_in(ui, value, theme::mono(13.0), P.strong, 110.0, 1));
                let w = a.size().x.max(b.size().x).max(44.0);
                ui.painter().galley(pos2(x - w, over.rect.top() + 29.0), a, P.muted);
                ui.painter().galley(pos2(x - w, over.rect.top() + 45.0), b, P.strong);
                x -= w + 18.0;
            }
            let say = |v: f32| format!("{}%", t.num(f64::from(v), 1));
            if age < 120.0 {
                return chart::live(ui, r, over, cx, &[(Metric::Kernel, tint)], 120.0, Some(5.0), &say);
            }
            let (now, seconds) = (cx.sensors.now(), past(age));
            let l = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).1.series(Metric::Kernel, seconds, 120);
            chart::band(ui, r, over, t, &Look { now, seconds, least: Some(5.0), limit: None, axis: true, say: &say }, &l, tint);
        });
        let top = ui.interact(r.rect.with_max_y(r.rect.top() + 88.0), r.id.with("facts"), Sense::hover());
        top.on_hover_text(t.tx("Tempo do processador gasto com drivers. Valores altos e constantes causam engasgos no jogo e estalos no som.", "Processor time spent on drivers. High, constant values cause stutter in games and crackling sound."));
        if r.clicked() {
            nav::go_to(cx, "monitor", "latency");
        }
    }

    fn recent(&self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        // it is in memory from the first reading on
        let l = if self.read.load(Relaxed) { activity::list() } else { vec![] };
        motion::staged(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), THIRD), Sense::hover());
            ui.painter().add(ui::plate(r, P.card, P.line));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("recent").max_rect(r.shrink2(vec2(10.0, 12.0))));
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui::section(ui, t.t("dashboard.recent"));
            });
            ui.add_space(4.0);
            if l.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui::glyph(ui, "History", P.muted, 42.0);
                    ui.add_space(4.0);
                    ui::help(ui, t.tx("O que o DarkHub limpar, instalar ou mudar aparece aqui", "What DarkHub cleans, installs or changes shows up here"));
                });
            }
            for (i, e) in l.iter().take(5).enumerate() {
                let tool = nav::find(&e.page);
                let tint = nav::section(&e.page).map_or(P.muted, nav::Section::tint);
                let r = ui::row(&mut ui, i, &format!("{}. {}", e.title, e.detail), false, 33.0, |ui| {
                    ui::at_right(ui, |ui| ui.label(RichText::new(ago(t, e.at)).size(11.5).color(P.muted)));
                    ui::icon(ui, tool.map_or("History", |i| i.icon), 17.0, tint);
                    ui.add_space(4.0);
                    let text = if e.detail.is_empty() { e.title.clone() } else { format!("{}: {}", e.title, e.detail) };
                    ui::lines(ui, &text, "");
                });
                if let Some(i) = tool.filter(|_| r.clicked()) {
                    nav::go_to(cx, i.id, "");
                }
            }
        });
    }

    fn questions(&mut self, ctx: &Context, t: &I18n, now: &temp::State) {
        if self.waits && (now.last.is_some() || now.run.is_none()) {
            self.waits = false;
            if now.last.is_some_and(|l| self.size(&l) >= 1 << 20) {
                (self.ask, self.updates, self.with_updates) = (Some(Ask::Clean), None, false);
                self.updates_job.start(ctx, temp::updates);
            }
        }
        if let Some(r) = self.updates_job.poll() {
            self.updates = Some(r.unwrap_or(None));
        }
        let answer = match self.ask {
            Some(Ask::Clean) => self.ask_clean(ctx, t, now),
            Some(Ask::Repair) => {
                let text = t.tx("Abre uma janela que confere e repara os arquivos do Windows (DISM e depois SFC). Leva de 10 a 40 minutos e usa a internet. Você pode continuar usando o PC.", "Opens a window that checks and repairs Windows' files (DISM, then SFC). It takes 10 to 40 minutes and uses the internet. You can keep using the PC.");
                ui::confirm(ctx, t, "dash-repair", t.tx("Reparar o Windows?", "Repair Windows?"), text, t.tx("Reparar", "Repair"))
            }
            None => None,
        };
        let Some(yes) = answer else { return };
        let what = self.ask.take();
        if !yes {
            return;
        }
        if what == Some(Ask::Repair) {
            let t = t.clone();
            return self.repair.go(ctx, move || {
                repair().map_err(|e| format!("{} {e}", t.t("dashboard.repairFail")))?;
                activity::add("dashboard", t.t("dashboard.repair.activity"), t.t("dashboard.repair.sub"));
                Ok(t.tx("Aberto em outra janela", "Opened in another window").into())
            });
        }
        let (updates, bin) = (self.with_updates.then(|| self.updates.flatten()).flatten(), self.bin);
        self.goal = now.last.map_or(0, |l| l.found.bytes) + updates.map_or(0, |f| f.bytes);
        self.cleaned = None;
        let (t, ctx2) = (t.clone(), ctx.clone());
        self.cleaning.start(ctx, move || {
            let found = temp::clean(updates.is_some())?;
            let c = Cleaned { found: Some(found), bin: bin.then(temp::empty_bin), at: Instant::now() };
            activity::add("cleaner", t.t("dashboard.cleanActivity"), &format!("{} {}", t.bytes(c.bytes() as f64), t.tx("liberados", "freed")));
            temp::count_behind(&ctx2, 4); // what is left
            Some(c)
        });
    }

    /// What goes, each part with its size.
    fn ask_clean(&mut self, ctx: &Context, t: &I18n, now: &temp::State) -> Option<bool> {
        let l = now.last.unwrap_or_default();
        let size = |ui: &mut Ui, b: u64| drop(ui.label(RichText::new(t.bytes(b as f64)).font(theme::medium(13.0)).color(P.strong)));
        let sure = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::hover());
            ui::icon_at(ui, "Check", r.center(), 15.0, P.ok);
        };
        let m = ui::modal(ctx, egui::Id::unique("dash-clean")).show(ctx, |ui| {
            ui.set_width(440.0);
            let extra = self.updates.flatten().filter(|_| self.with_updates).map_or(0, |f| f.bytes);
            ui::section(ui, &format!("{} {}?", t.tx("Limpar", "Clean"), t.bytes((self.size(&l) + extra) as f64)));
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui::setting(ui, "Eraser", t.tx("Arquivos temporários", "Temporary files"), t.tx("Com mais de 24 horas. O que está em uso fica", "Over 24 hours old. What is in use stays"), |ui| {
                sure(ui);
                size(ui, l.found.bytes);
            });
            if self.bin {
                ui::setting(ui, "Trash2", t.tx("Lixeira", "Recycle Bin"), t.tx("De todos os discos", "Of every drive"), |ui| {
                    sure(ui);
                    size(ui, l.bin.unwrap_or(0));
                });
            }
            let (name, help) = (t.tx("Restos do Windows Update", "Leftovers of Windows Update"), match self.updates {
                None => t.tx("Procurando", "Looking for them"),
                Some(None) => t.tx("Nada para limpar agora", "Nothing to clean now"),
                Some(Some(_)) => t.tx("De atualizações que já foram instaladas", "Of updates that are already installed"),
            });
            ui::setting(ui, "Download", name, help, |ui| match self.updates {
                None => drop(ui::spinner(ui)),
                Some(None) => {}
                Some(Some(f)) => {
                    ui::switch(ui, &mut self.with_updates, name);
                    size(ui, f.bytes);
                }
            });
            ui::help(ui, t.tx("O que for limpo não passa pela Lixeira e não volta.", "What is cleaned does not go to the Recycle Bin and does not come back."));
            ui.horizontal(|ui| (ui::danger(ui, t.tx("Limpar", "Clean"), true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
        });
        let (yes, no) = m.inner;
        if yes { Some(true) } else { (no || m.should_close()).then_some(false) }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &Context) {
        self.score.read(ctx);
        let (mut heat, mut said) = (Hot::default(), false);
        dh_core::sensors::observe(move |s| {
            let now = heat.see(s.heats());
            match &now {
                Some(h) => nav::note(hot(h)),
                None if said => nav::unnote("heat"),
                None => {}
            }
            said = now.is_some();
        });
        let (ctx, read) = (ctx.clone(), self.read.clone());
        std::thread::spawn(move || {
            work::quiet();
            temp::load();
            activity::list();
            read.store(true, Relaxed);
            ctx.request_repaint_of(ViewportId::ROOT);
            // after the app and everything that opens with it
            std::thread::sleep(Duration::from_secs(20));
            if temp::now().last.is_none_or(|l| crate::now() - l.at > OLD) && !sys::in_use().full_screen {
                temp::count(2);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            score::wait();
        });
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if !std::mem::replace(&mut self.on_screen, true) {
            self.visit(&ctx);
        }
        self.score.poll(&ctx, t);
        if let Some(r) = self.cleaning.poll() {
            self.cleaned = Some(r.ok().flatten().unwrap_or(Cleaned { found: None, bin: None, at: Instant::now() }));
        }
        // what it freed stays long enough to be read, then what is left
        if let Some(c) = &self.cleaned {
            match Duration::from_secs(12).checked_sub(c.at.elapsed()) {
                Some(d) => ctx.request_repaint_after(d),
                None => self.cleaned = None,
            }
        }
        let (now, s, calm) = (temp::now(), cx.sensors.snapshot(), Calm::now(cx));
        self.questions(&ctx, t, &now);
        self.score.window(ui, t);

        ui::head(ui, t, |ui| self.state(ui, cx, &calm, s.ready && self.score.known()));
        self.dials(ui, cx, &s);
        ui::spans(ui, COLUMN, 4, &[(2, SECOND), (1, SECOND), (1, SECOND)], |ui, n| match n {
            0 => self.junk(ui, cx, &now),
            1 => self.score.card(ui, t, SECOND),
            _ => self.network(ui, cx, &s),
        });
        self.actions(ui, cx);
        ui::spans(ui, COLUMN, 4, &[(2, THIRD), (2, THIRD)], |ui, n| match n {
            0 => self.drivers(ui, cx, &s, &calm),
            _ => self.recent(ui, cx),
        });
        if let Some(w) = nav::WIDGETS.get() {
            (w.show)(ui, cx);
        }
        self.tip.show(ui, t);
    }

    fn open_tab(&mut self, tab: &str) {
        if tab == "security" {
            self.score.open();
        }
    }

    fn hidden(&mut self, _: &mut Cx) {
        // the question of a click made a while ago would come as a surprise
        (self.on_screen, self.waits, self.ask, self.cleaned) = (false, false, None, None);
        for q in [&mut self.memory, &mut self.point, &mut self.repair] {
            q.last = None; // read already; "Recent activity" keeps what was done
        }
        if let Some(w) = nav::WIDGETS.get() {
            (w.hidden)();
        }
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let b = temp::now().last?.found.bytes;
        (b >= 1 << 30).then(|| (format!("{} {}", t.bytes(b as f64), t.tx("para limpar", "to clean")), P.muted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn how_long_ago() {
        let t = I18n::new(Lang::Pt);
        assert_eq!(ago(&t, crate::now() - 5 * 60_000), "há 5 min");
        assert_eq!(ago(&t, crate::now() - 50 * 3_600_000), "há 2 d");
        assert_eq!(ago(&t, crate::now() + 99_000), "agora mesmo");
    }

    #[test]
    fn says_what_was_left() {
        let t = I18n::new(Lang::Pt);
        let c = |kept, partial, bin| Cleaned { found: Some(temp::Found { files: 3, bytes: 2 << 20, kept, partial }), bin, at: Instant::now() };
        assert_eq!((c(4, false, None).left(&t), c(4, false, None).bytes()), ("4 ficaram, em uso ou recentes".into(), 2 << 20));
        assert_eq!((c(0, false, Some(Some(1 << 20))).left(&t), c(0, false, Some(Some(1 << 20))).bytes()), (String::new(), 3 << 20));
        assert_eq!((c(4, true, Some(None)).left(&t), c(1, false, None).left(&t)), ("você parou antes do fim, a Lixeira não esvaziou".into(), "1 ficou, em uso ou recente".into()));
    }

    #[test]
    fn a_state_does_not_come_and_go() {
        assert_eq!([(2.9, 14.0), (3.0, 1.0), (1.0, 15.0), (8.0, 9.0), (1.0, 30.0)].map(|(a, b)| kernel_level(a, b, 0)), [0, 1, 1, 2, 2]);
        assert_eq!((kernel_level(2.0, 13.0, 1), kernel_level(2.0, 11.0, 1), kernel_level(6.5, 9.0, 2), kernel_level(5.0, 9.0, 2)), (1, 0, 2, 1));
    }

    #[test]
    fn a_long_chart_widens_in_steps() {
        assert_eq!((past(3.0), past(120.0), past(9e9)), (120.0, 120.0, 3600.0));
        for age in 121..3600 {
            let s = past(f64::from(age));
            assert!(s >= f64::from(age) && s <= f64::from(age) * 1.101, "{age}: {s}");
        }
    }

    #[test]
    fn a_busy_pc_does_not_flicker() {
        let t = I18n::new(Lang::Pt);
        let of = |cpu, memory, drivers, was: &[Note]| busy(&t, &Calm { cpu: Some(cpu), memory: Some(memory), drivers: Some(9.4), ..Default::default() }, drivers, was);
        let l = of(96.0, 84.0, true, &[]);
        assert_eq!(l.iter().map(|n| n.text(&t)).collect::<Vec<_>>(), ["Processador no limite: 96%", "Drivers ocupam o processador: 9%"]);
        assert_eq!((of(91.0, 84.0, false, &l).len(), of(91.0, 84.0, false, &[]).len(), of(89.0, 84.0, false, &l).len()), (1, 0, 0));
        assert!(busy(&t, &Calm::default(), true, &[]).is_empty());
    }

    #[test]
    fn only_heat_that_lasts_asks_for_the_user() {
        let h = |value| vec![Heat { of: Of::Gpu, name: "RTX".into(), spot: None, value, warm: 80.0, hot: 88.0, own: true }];
        let mut w = Hot::default();
        assert!((0..9).all(|_| w.see(h(90.0)).is_none()) && w.see(h(60.0)).is_none(), "a peak is normal");
        assert!((0..9).all(|_| w.see(h(88.0)).is_none()));
        assert_eq!(w.see(h(90.4)).map(|h| hot(&h).text), Some(["Placa de vídeo no limite de temperatura: 90 °C".into(), "Graphics card at its temperature limit: 90 °C".into()]));
        assert_eq!((w.see(h(84.0)).is_some(), w.see(h(82.0)).is_some(), w.see(h(84.0)).is_some()), (true, false, false));
        assert!(w.see(vec![]).is_none());
    }
}
