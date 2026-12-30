//! Overclock da GPU: clocks, voltage, power and fans of the graphics card on one screen, for NVIDIA, AMD and Intel. Nothing
//! goes to the card before the button, and an overclock not before the person checked it against their own PC.
use crate::fps;
use crate::fps_page::{Agree, ask, best, choose, kind, on_one_line, risk, small};
use crate::fan_chart::{self, Chart};
use crate::gpu_oc::{self, Card, HEAT, No, State, TUNER, Tune, View, fan_at, fan_height};
use crate::know::{self, Family, Limits, Setup};
use dh_core::i18n::I18n;
use dh_core::sensors::fans::Points;
use dh_core::sensors::Gpu;
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Job, Metric};
use dh_core::{Cx, motion, nav, settings};
use eframe::egui::{self, Align2, Color32, Label, RichText, Role, Sense, Shape, Slider, Stroke, Ui, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const FILE: &str = "gpu-profiles";
/// Of each card.
const MOST: usize = 8;

/// Numbers that the person gave a name to.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Profile {
    uuid: String,
    name: String,
    tune: Tune,
}

#[derive(Default)]
pub struct Page {
    /// The card was read since the page opened: another program may have changed it.
    fresh: bool,
    look: Job<bool>,
    laptop: bool,
    /// What the controls say, until it is on the card.
    tune: Option<Tune>,
    /// The numbers go to the card; it lasts until the person answers.
    sending: Job<()>,
    /// The controls go as far as the driver takes, and not only as far as cards of this family do.
    free: bool,
    setup: Setup,
    /// Another page asked for this suggestion: it goes to the controls when the card is known.
    wish: Option<Setup>,
    agree: Option<Agree<Tune>>,
    /// The card that these are for.
    of: String,
    profiles: Vec<Profile>,
    name: String,
    erase: Option<Profile>,
    volts: Option<f32>,
    measuring: Job<Option<f32>>,
    measured: Option<Instant>,
    /// A card that is not of this PC.
    #[cfg(test)]
    paper: Option<View>,
}

/// More than the card was sold to do.
pub fn is_overclock(t: &Tune, c: &Card) -> bool {
    t.core > 0 || t.memory > 0 || t.volts > 0 || t.power.zip(c.power).is_some_and(|(w, p)| w > p.normal)
}
/// The numbers of a family with checked limits, for this card.
fn offer(l: &Limits, c: &Card, s: Setup) -> Tune {
    let half = |a: i32, b: i32| (a + b) / 10 * 5;
    let power = c.power.filter(|p| p.max > p.normal).map(|p| p.max);
    let x = |core, memory, power, cap| Tune { core, memory, power, cap, ..Default::default() };
    match s {
        Setup::Light => x(l.core_start / 10 * 5, l.memory_start / 10 * 5, None, None),
        Setup::Most => x(l.core_most, l.memory_most, power, None),
        // more power only pays off on a cool card: it is not where to start
        Setup::Ideal => x(l.core_start, l.memory_start, None, None),
        // half-way to the daily limit: few cards take the limit itself
        Setup::More => x(half(l.core_start, l.core_most), half(l.memory_start, l.memory_most), power, None),
        // the driver's top is far over the clock of a game: 85% of it is a little under that one, on a step of the control
        Setup::Less => x(l.core_start, 0, None, (c.top > 0).then(|| c.top / 3 + (c.top * 17 / 20 - c.top / 3) / 15 * 15)),
    }
}
/// The number in "25 mV less", "+50 MHz" and "19.5 Gbps", with its sign.
fn number(s: &str) -> Option<f32> {
    let at = s.find(|c: char| c.is_ascii_digit())?;
    let n: f32 = s[at..].split(|c: char| !c.is_ascii_digit() && c != '.').next()?.parse().ok()?;
    Some(if s[..at].ends_with('-') || s.contains("less") { -n } else { n })
}
/// What DarkHub suggests for this card, as numbers that its driver takes; `None`: it has no such suggestion.
pub fn suggested(f: Option<&'static Family>, c: &Card, s: Setup) -> Option<Tune> {
    let f = f?;
    let x = match &f.tune {
        // a card with no top to hold gives heat away with less power
        Some(_) if s == Setup::Less && c.top == 0 => Tune { power: Some(c.power?).map(|p| (p.normal * 4 / 5).max(p.min)), ..Default::default() },
        Some(l) => offer(l, c, s),
        None => {
            let mut x = Tune::default();
            for (what, v) in know::setup(f, s) {
                let (n, unit) = (number(v[1]), |u: &str| v[1].contains(u));
                match (what[1], n) {
                    ("Voltage", Some(n)) if unit("mV") && c.volts.is_some_and(|v| v.unit == "mV") => x.volts = n as i32,
                    ("Core", Some(n)) if unit("MHz") => x.core = n as i32,
                    ("Memory", Some(n)) if unit("MHz") && c.memory_unit == "MHz" => x.memory = n as i32,
                    // both cards of the family that is written like this come with 19 Gbps
                    ("Memory", Some(n)) if unit("Gbps") && c.memory_unit == "Mbps" => x.memory = ((n - 19.0) * 1000.0) as i32,
                    ("Power limit", Some(n)) if unit("%") => x.power = c.power.map(|p| (p.normal as f32 * (1.0 + n / 100.0)).round() as u32),
                    ("Power limit", None) if unit("the most") => x.power = c.power.map(|p| p.max),
                    _ => {}
                }
            }
            x
        }
    }.within(c);
    (!x.is_normal()).then_some(x)
}
/// "+100 MHz" of the core, and so on: only what changes.
pub fn values(t: &I18n, x: &Tune, c: &Card) -> Vec<(String, String)> {
    let mut l = vec![];
    let mut add = |pt, en, v: String| l.push((t.tx(pt, en).to_string(), v));
    if x.core != 0 { add("Núcleo", "Core", format!("{:+} MHz", x.core)) }
    if x.memory != 0 { add("Memória", "Memory", format!("{:+} {}", x.memory, c.memory_unit)) }
    if x.volts != 0 { add("Tensão", "Voltage", format!("{:+} {}", x.volts, c.volts.map_or("", |v| v.unit))) }
    if let Some(w) = x.power { add("Energia", "Power", format!("{w} {}", c.power.map_or("W", |p| p.unit))) }
    if let Some(m) = x.cap { add("Clock até", "Clock up to", format!("{m} MHz")) }
    if let Some(f) = x.fan { add("Ventoinhas", "Fans", format!("{}-{}%", f[0], f[4])) }
    l
}
/// The name of a suggestion in `nav::go_to`.
pub fn key(s: Setup) -> &'static str {
    match s { Setup::Light => "light", Setup::Ideal => "ideal", Setup::More => "more", Setup::Most => "most", Setup::Less => "less" }
}
fn for_card(t: &I18n, c: &Card, x: Tune, temp: Option<f32>) -> Agree<Tune> {
    let now = temp.map_or("--".into(), |v| format!("{v:.0} °C"));
    let mut checks = vec![
        t.tx("Minha placa é a {n}, e a fonte e os cabos dão conta dela.", "My card is the {n}, and the power supply and cables are enough for it.").replace("{n}", fps::short(&c.name)),
        t.tx("Jogando, ela fica abaixo de 80 °C. Agora está em {v}.", "In games it stays below 80 °C. Now it is at {v}.").replace("{v}", &now),
        risk(t),
        if c.keeps { t.tx("Sei que tenho 20 segundos para confirmar a imagem, e que esta placa guarda os números mesmo depois de reiniciar.", "I know that I have 20 seconds to confirm the picture, and that this card keeps the numbers even after a restart.") } else { t.tx("Sei que tenho 20 segundos para confirmar a imagem, e que reiniciar o PC volta ao padrão.", "I know that I have 20 seconds to confirm the picture, and that restarting the PC brings the standard back.") }.into(),
    ];
    if x.volts > 0 {
        checks.insert(2, t.tx("Sei que mais tensão gasta a placa mais rápido e esquenta mais, mesmo sem travar.", "I know that more voltage wears the card faster and runs hotter, even without a crash.").into());
    }
    Agree { todo: x, values: on_one_line(&values(t, &x, c)), checks: checks.into_iter().map(|c| (c, false)).collect() }
}

/// What the core asks for at this voltage with `x` on it.
fn tuned(c: &Card, x: &Tune, mv: f32) -> f32 {
    let v = base(c, mv) + x.core as f32;
    x.cap.map_or(v, |m| v.min(m as f32))
}
fn base(c: &Card, mv: f32) -> f32 {
    let l: Vec<(f32, f32)> = c.points.iter().map(|p| (f32::from(p.0), f32::from(p.1))).collect();
    gpu_oc::reach(&l, mv)
}
/// The point of the curve that was dragged there: from this voltage on, the card stays at this clock.
fn pulled(c: &Card, x: Tune, (mv, mhz): (f32, f32), (least, most): (i32, i32)) -> Tune {
    let b = base(c, mv);
    let core = (((mhz - b) / 15.0).round() as i32 * 15).clamp(least, most);
    let cap = ((b + core as f32) / 15.0).round() as u32 * 15;
    let last = c.points.last().is_some_and(|p| mv >= f32::from(p.0) - 10.0);
    Tune { core, cap: (!last && cap < c.top).then_some(cap), ..x }
}
/// The voltage of each clock, as the card came and as it will be. A drag is the undervolt that people make in the curve
/// editor of MSI Afterburner; the numbers of the controls say the same without a mouse.
fn curve(ui: &mut Ui, t: &I18n, c: &Card, x: &mut Tune, reach: (i32, i32), live: Option<(f32, f32)>, on: bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 230.0), if on { Sense::click_and_drag() } else { Sense::hover() });
    let (first, last) = (c.points[0], c.points[c.points.len() - 1]);
    let (x0, x1) = (f32::from(first.0).max(650.0), f32::from(last.0));
    let (y0, y1) = ((base(c, x0) - 250.0).max(0.0), f32::from(last.1) + reach.1.clamp(100, 400) as f32);
    let own = *x;
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, on, t.tx("Curva de tensão e clock. De fábrica, até {n} MHz; com o ajuste, até {m} MHz.", "Curve of voltage and clock. As it came, up to {n} MHz; with the tune, up to {m} MHz.").replace("{n}", &last.1.to_string()).replace("{m}", &format!("{:.0}", tuned(c, &own, x1)))));
    if !ui.is_rect_visible(r) || x1 <= x0 {
        return;
    }
    let plot = egui::Rect::from_min_max(r.min + vec2(46.0, 8.0), r.max - vec2(8.0, 22.0));
    let at = |mv: f32, mhz: f32| pos2(egui::remap(mv, x0..=x1, plot.x_range()), egui::remap(mhz, y0..=y1, plot.bottom()..=plot.top()));
    let say = |p: egui::Pos2, a: Align2, s: String, c: Color32| _ = ui.painter().text(p, a, s, theme::mono(10.5), c);
    let mut v = (y0 / 500.0).ceil() * 500.0;
    while v <= y1 {
        let y = at(x0, v).y;
        ui.painter().hline(plot.x_range(), y, Stroke::new(1.0, P.line));
        say(pos2(plot.left() - 6.0, y), Align2::RIGHT_CENTER, format!("{v:.0}"), P.muted);
        v += 500.0;
    }
    let mut v = (x0 / 100.0).ceil() * 100.0;
    while v <= x1 {
        let p = at(v, y0).x;
        ui.painter().vline(p, plot.y_range(), Stroke::new(1.0, P.line.gamma_multiply(0.6)));
        say(pos2(p, plot.bottom() + 5.0), Align2::CENTER_TOP, format!("{v:.0} mV"), P.muted);
        v += 100.0;
    }
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        let p = pos2(p.x.clamp(plot.left(), plot.right()), p.y.clamp(plot.top(), plot.bottom()));
        *x = pulled(c, *x, (egui::remap(p.x, plot.x_range(), x0..=x1), egui::remap(p.y, plot.bottom()..=plot.top(), y0..=y1)), reach);
    }
    let line = |f: &dyn Fn(f32) -> f32| (0..=120).map(|i| x0 + (x1 - x0) * i as f32 / 120.0).map(|mv| at(mv, f(mv).clamp(y0, y1))).collect::<Vec<_>>();
    ui.painter().add(Shape::line(line(&|mv| base(c, mv)), Stroke::new(1.5, P.faint)));
    let tint = if x.is_normal() { P.soft } else { part::gpu() };
    ui.painter().add(Shape::line(line(&|mv| tuned(c, x, mv)), Stroke::new(2.4, tint)));
    if let Some((mv, mhz)) = live.filter(|l| l.0 >= x0 && l.0 <= x1 && l.1 >= y0 && l.1 <= y1) {
        ui.painter().circle_filled(at(mv, mhz), 6.5, P.card);
        ui.painter().circle_filled(at(mv, mhz), 4.5, P.ok);
    }
    if on && let Some(p) = resp.hover_pos().filter(|p| plot.contains(*p)) {
        let mv = egui::remap(p.x, plot.x_range(), x0..=x1);
        let q = at(mv, tuned(c, x, mv).clamp(y0, y1));
        ui.painter().circle_stroke(q, 5.0, Stroke::new(1.5, P.strong));
        let left = q.x > plot.center().x;
        say(q + vec2(if left { -10.0 } else { 10.0 }, 14.0), if left { Align2::RIGHT_TOP } else { Align2::LEFT_TOP }, format!("{mv:.0} mV  {:.0} MHz", tuned(c, x, mv)), P.strong);
    }
}

fn heading(ui: &mut Ui, icon: &'static str, title: &str, line: &str) {
    ui.horizontal(|ui| {
        ui::icon(ui, icon, 16.0, part::gpu());
        ui.label(RichText::new(title).font(theme::semibold(14.0)).color(P.strong));
    });
    small(ui, line, P.muted);
}

impl Page {
    fn view(&self) -> View {
        #[cfg(test)]
        if let Some(v) = &self.paper {
            return v.clone();
        }
        TUNER.view()
    }
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.look.poll() {
            self.laptop = r.unwrap_or(false);
        }
        if self.sending.poll().is_some() {
            self.tune = None;
        }
        if let Some(r) = self.measuring.poll() {
            self.volts = r.ok().flatten();
        }
        if !std::mem::replace(&mut self.fresh, true) {
            self.look.start(ctx, || {
                TUNER.read();
                fps::laptop()
            });
        }
        if !self.measuring.running() && self.measured.is_none_or(|m| m.elapsed() >= Duration::from_secs(1)) {
            self.measured = Some(Instant::now());
            self.measuring.start(ctx, || TUNER.volts());
        }
    }
    fn put(&mut self, ctx: &egui::Context, x: Tune) {
        // on the screen until the driver says what is on the card
        self.tune = Some(x);
        let tell = ctx.clone();
        self.sending.start(ctx, move || TUNER.attempt(x, || tell.request_repaint()));
    }

    fn live(&self, ui: &mut Ui, t: &I18n, g: &Gpu, c: Option<&Card>) {
        let or = |v: Option<f32>, unit: &str| v.map_or("--".to_string(), |v| format!("{} {unit}", t.num(v.into(), 0)));
        let share = |a: Option<f32>, b: Option<f32>| a.zip(b).map(|(a, b)| a / b.max(1.0));
        let shift = |v: Option<i32>, unit: &str| v.filter(|v| *v != 0).map_or(String::new(), |v| format!("{v:+} {unit}"));
        let (speed, clock) = crate::monitor::mem_speed(t, g);
        let memory = [clock, shift(c.map(|c| c.now.memory), c.map_or("", |c| c.memory_unit))].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ");
        let l = [
            ("Gauge", t.tx("Clock do núcleo", "Core clock"), or(g.clock, "MHz"), shift(c.map(|c| c.now.core), "MHz"), None, false),
            ("MemoryStick", t.tx("Memória", "Memory"), speed, memory, None, false),
            ("Zap", t.tx("Tensão do núcleo", "Core voltage"), self.volts.map_or("--".into(), |v| format!("{} V", t.num(v.into(), 3))), String::new(), None, false),
            ("Thermometer", t.tx("Temperatura", "Temperature"), or(g.temp, "°C"), g.warm.map_or(String::new(), |w| format!("{} {w:.0} °C", t.tx("limite", "limit"))), share(g.temp, g.warm), true),
            ("Plug", t.tx("Energia", "Power"), or(g.power, "W"), g.power_limit.map_or(String::new(), |w| format!("{} {w:.0} W", t.tx("de", "of"))), share(g.power, g.power_limit), false),
            ("Fan", t.tx("Ventoinhas", "Fans"), or(g.fan, "%"), g.fan_rpm.filter(|v| *v > 0.0).map_or(String::new(), |v| format!("{} RPM", t.num(v.into(), 0))), g.fan.map(|f| f / 100.0), false),
        ];
        crate::disk_map::cells(ui, 150.0, l.len(), |ui, n| {
            let (icon, label, value, detail, level, alarm) = &l[n];
            ui::metric(ui, Metric { icon, tint: part::gpu(), label, value, detail, level: *level, alarm: *alarm, link: false });
        });
    }
    fn question(&self, ui: &mut Ui, t: &I18n, until: Instant) {
        let left = until.saturating_duration_since(Instant::now());
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::ring(ui, 72.0, Some(left.as_secs_f32() / gpu_oc::WAIT.as_secs_f32()), P.warn, t.tx("Segundos para voltar", "Seconds to go back"), &left.as_secs().to_string());
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(t.tx("A imagem está normal?", "Is the picture fine?")).font(theme::display(17.0)).color(P.strong));
                small(ui, t.tx("Os números novos já valem. Sem resposta, os antigos voltam sozinhos.", "The new numbers are already on. Without an answer, the old ones come back by themselves."), P.soft);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui::go(ui, "Check", t.tx("Manter", "Keep"), true).clicked() {
                        TUNER.answer(true);
                    }
                    if ui::act(ui, "RotateCcw", t.tx("Voltar", "Go back"), true).clicked() {
                        TUNER.answer(false);
                    }
                });
            });
        }));
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
    fn suggest(&mut self, ui: &mut Ui, cx: &mut Cx, c: &Card, f: Option<&'static Family>, x: &mut Tune) {
        let t = cx.t;
        if ![Setup::Light, Setup::Ideal, Setup::More, Setup::Most, Setup::Less].iter().any(|s| suggested(f, c, *s).is_some()) {
            return ui::notice(ui, P.soft, t.tx("O DarkHub ainda não tem números conferidos para esta placa. Suba de 15 em 15 MHz e teste a cada passo.", "DarkHub has no checked numbers for this card yet. Go up 15 MHz at a time and test at each step."));
        }
        let now = choose(ui, t, &mut self.setup, false, |s| suggested(f, c, s).is_some());
        let Some(want) = suggested(f, c, now) else { return };
        let note = match now {
            Setup::Light => t.tx("Um primeiro passo, para sentir como é, com quase nada a perder.", "A first step, to see what it is like, with hardly anything to lose."),
            Setup::Ideal => t.tx("O ponto de partida conferido para esta família de placas: ganha FPS com folga até o limite.", "The checked starting point for this family of cards: it gains FPS with room to the limit."),
            Setup::More => t.tx("A meio caminho do limite do dia a dia. Mais FPS, mas nem toda placa aguenta: teste antes de jogar valendo.", "Half-way to the everyday limit. More FPS, but not every card takes it: test before a match that counts."),
            Setup::Most => t.tx("Este é o teto do dia a dia, e poucas placas chegam lá. Parta do Forte e suba aos poucos, com um teste a cada passo.", "This is the everyday ceiling, and few cards get there. Start from Strong and go up little by little, with a test at each step."),
            Setup::Less => t.tx("Menos tensão para quase o mesmo FPS, com menos calor e barulho. Também pode travar se a placa não aguentar.", "Less voltage for almost the same FPS, with less heat and noise. It can also crash if the card does not take it."),
        };
        best(ui, t, "Rocket", part::gpu(), kind(t, now), fps::short(&c.name), &values(t, &want, c), note, |ui| {
            // the curve of the fans is the person's own
            let want = Tune { fan: x.fan, ..want };
            if ui::act(ui, "SlidersHorizontal", t.tx("Pôr nos controles", "Put on the controls"), *x != want).clicked() {
                *x = want;
            }
            if ui::more(ui, t.tx("Números e passos desta placa", "Numbers and steps of this card")).clicked() {
                nav::go_to(cx, "maxfps", &format!("gpu:{}", key(now)));
            }
        });
    }
    /// How far the control of the core goes, and the one of the memory.
    fn ends(&self, c: &Card, l: Option<Limits>, x: &Tune) -> [Option<(i32, i32)>; 2] {
        let to = |r: Option<(i32, i32)>, least: i32, most: Option<i32>, now: i32| r.map(|(lo, hi)| match most {
            Some(m) if !self.free => (lo.max(least).min(now), hi.min(m).max(now)),
            _ => (lo, hi),
        });
        [to(c.core, -300, l.map(|l| l.core_most), x.core), to(c.memory, -500, l.map(|l| l.memory_most), x.memory)]
    }
    fn controls(&mut self, ui: &mut Ui, t: &I18n, c: &Card, limits: Option<Limits>, [core, memory]: [Option<(i32, i32)>; 2], x: &mut Tune) {
        ui.spacing_mut().slider_width = (ui.available_width() * 0.30).clamp(130.0, 320.0);
        let mut first = true;
        let mut next = |ui: &mut Ui| if !std::mem::take(&mut first) {
            ui.separator();
        };
        let slider = |ui: &mut Ui, v: &mut i32, r: (i32, i32), step: f64, unit: &'static str| {
            ui.add(Slider::new(v, r.0..=r.1).step_by(step).custom_formatter(move |v, _| format!("{v:+.0} {unit}")));
        };
        if let Some(r) = core {
            next(ui);
            ui::setting(ui, "Gauge", t.tx("Núcleo", "Core"), t.tx("Soma ao clock em qualquer carga. É o que mais dá FPS.", "Adds to the clock at any load. It gives the most FPS."), |ui| slider(ui, &mut x.core, r, 5.0, "MHz"));
        }
        if let Some(r) = memory {
            next(ui);
            ui::setting(ui, "MemoryStick", t.tx("Memória", "Memory"), t.tx("Ajuda em resolução alta. Demais, o FPS cai sem travar: meça a cada passo.", "Helps at high resolution. Too much, and the FPS drops with no crash: measure at each step."), |ui| slider(ui, &mut x.memory, r, if c.memory_unit == "Mbps" { 50.0 } else { 5.0 }, c.memory_unit));
        }
        if let Some(v) = c.volts {
            next(ui);
            let help = if v.min < 0 && v.max > 0 { t.tx("Menos tensão esfria a placa; mais segura um clock alto, com mais calor e desgaste.", "Less voltage cools the card; more holds a high clock, with more heat and wear.") } else if v.max > 0 { t.tx("Deixa a placa pedir mais tensão no topo. Gasta e esquenta mais; o ganho é pequeno.", "Lets the card ask for more voltage at the top. More wear and heat; the gain is small.") } else { t.tx("Menos tensão: menos calor, e a placa sobe o clock sozinha. Demais, trava.", "Less voltage: less heat, and the card raises the clock by itself. Too much, and it crashes.") };
            ui::setting(ui, "Zap", t.tx("Tensão", "Voltage"), help, |ui| slider(ui, &mut x.volts, (v.min, v.max), v.step.into(), v.unit));
        }
        if let Some(p) = c.power {
            next(ui);
            let mut w = x.power.unwrap_or(p.normal);
            let help = if p.max > p.normal { t.tx("Mais energia deixa o clock alto por mais tempo, com mais calor.", "More power keeps the clock high for longer, with more heat.") } else { t.tx("Esta placa já sai no máximo; menos energia esfria com pouca perda.", "This card already comes at its most; less power cools it with little loss.") };
            ui::setting(ui, "Plug", t.tx("Limite de energia", "Power limit"), help, |ui| ui.add(Slider::new(&mut w, p.min..=p.max).suffix(format!(" {}", p.unit))));
            x.power = Some(w).filter(|w| *w != p.normal);
        }
        if c.top > 0 {
            next(ui);
            let top = c.top;
            let mut m = x.cap.unwrap_or(top);
            ui::setting(ui, "Snowflake", t.tx("Clock máximo", "Top clock"), t.tx("Com o núcleo em mais, mantém o FPS com menos tensão, calor e barulho: um undervolt.", "With the core raised, it keeps the FPS with less voltage, heat and noise: an undervolt."), |ui| {
                let none = t.tx("sem limite", "no limit").to_string();
                ui.add(Slider::new(&mut m, top / 3..=top).step_by(15.0).custom_formatter(move |v, _| if v as u32 >= top { none.clone() } else { format!("{v:.0} MHz") }))
            });
            // the steps of the control may stop a little before the end
            x.cap = (m + 15 <= top).then_some(m);
        }
        if limits.is_some() {
            next(ui);
            let name = t.tx("Liberar toda a faixa do driver", "Free the whole range of the driver");
            ui::setting(ui, "Unlock", name, t.tx("Sem isto, os controles param no limite do dia a dia desta família de placas.", "Without this, the controls stop at the everyday limit of this family of cards."), |ui| ui::switch(ui, &mut self.free, name));
        }
    }
    fn fans(ui: &mut Ui, t: &I18n, c: &Card, (least, most): (u8, u8), temp: Option<f32>, x: &mut Tune) {
        let name = t.tx("Curva própria das ventoinhas", "Own curve of the fans");
        let mut on = x.fan.is_some();
        ui::setting(ui, "Fan", name, if c.own_fan { t.tx("O DarkHub gira as ventoinhas enquanto está aberto; ao fechar, a placa volta a cuidar delas.", "DarkHub turns the fans while it is open; when it closes, the card takes care of them again.") } else { t.tx("Desligada, a placa cuida delas. A curva fica na própria placa.", "Off, the card takes care of them. The curve stays on the card itself.") }, |ui| ui::switch(ui, &mut on, name));
        if on != x.fan.is_some() {
            x.fan = on.then(|| gpu_oc::safe([30, 40, 55, 70, 90], (least, most)));
        }
        let Some(mut f) = x.fan else { return };
        ui.add_space(6.0);
        let mut p: Points = std::array::from_fn(|i| (HEAT[i], f[i]));
        let of = |p: &Points| p.map(|x| x.1);
        // the curve that stays on the card has no rule for 90 degrees
        let at = |p: &Points, h: f32| fan_height(of(p), if c.own_fan { h } else { h.min(89.0) });
        let chart = Chart { name: t.tx("Ventoinhas", "Fans"), tall: 220.0, free: false, speeds: (least, most), at: &at, now: temp };
        if fan_chart::show(ui, t, &chart, &mut p) {
            f = gpu_oc::safe(of(&p), (least, most));
        }
        x.fan = Some(f);
        if let Some(h) = temp {
            small(ui, &if c.own_fan { t.tx("Agora: {h} °C, então {n}%. Acima de 90 °C, sempre no máximo.", "Now: {h} °C, so {n}%. Over 90 °C, always at the top.") } else { t.tx("Agora: {h} °C, então {n}%.", "Now: {h} °C, so {n}%.") }.replace("{h}", &format!("{h:.0}")).replace("{n}", &fan_at(f, h).to_string()), P.muted);
        }
    }
    fn profiles(&mut self, ui: &mut Ui, t: &I18n, c: &Card, x: &mut Tune) {
        heading(ui, "Save", t.tx("Perfis", "Profiles"), t.tx("Um para jogar, um silencioso, um para o verão. Abrir um só enche os controles; ele vale quando você aplicar.", "One to play, a quiet one, one for the summer. Opening one only fills the controls; it counts when you apply."));
        ui.add_space(4.0);
        let mine: Vec<Profile> = self.profiles.iter().filter(|p| p.uuid == c.uuid).cloned().collect();
        for (n, p) in mine.iter().enumerate() {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    if ui::icon_button(ui, "Trash2", &format!("{} {}", t.tx("Apagar", "Delete"), p.name)).clicked() {
                        self.erase = Some(p.clone());
                    }
                    if ui.push_id(n, |ui| ui::act(ui, "FolderOpen", t.tx("Abrir", "Open"), *x != p.tune)).inner.clicked() {
                        *x = p.tune.within(c);
                    }
                    let v = on_one_line(&values(t, &p.tune, c));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(Label::new(RichText::new(&p.name).font(theme::medium(13.0)).color(P.strong)));
                        ui.add(Label::new(RichText::new(v).font(theme::mono(11.5)).color(P.muted)).truncate());
                    });
                });
            });
        }
        if mine.len() >= MOST {
            return;
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(190.0).char_limit(24).hint_text(t.tx("Nome do perfil", "Name of the profile")));
            crate::name(&r, Role::TextInput, t.tx("Nome do perfil", "Name of the profile"));
            let name = self.name.trim().to_string();
            // the same name takes the new numbers
            if ui::act(ui, "Save", t.tx("Guardar", "Save"), !name.is_empty() && !x.is_normal()).clicked() {
                self.profiles.retain(|p| p.uuid != c.uuid || p.name != name);
                self.profiles.push(Profile { uuid: c.uuid.clone(), name, tune: *x });
                self.name.clear();
                settings::save_later(FILE, &self.profiles);
            }
        });
    }
    fn body(&mut self, ui: &mut Ui, cx: &mut Cx, view: &View, c: &Card, g: &Gpu) {
        let t = cx.t;
        let family = know::card(&c.name, self.laptop);
        let limits = family.and_then(|f| f.tune);
        let busy = self.sending.running() || view.state != State::Rest;
        let now = match view.state { State::Asking(x, _) => x, _ => c.now };
        if let Some(s) = self.wish.take() {
            self.setup = s;
            self.tune = suggested(family, c, s).map(|x| Tune { fan: now.fan, ..x }).or(self.tune);
        }
        let was = self.tune.unwrap_or(now);
        let mut x = was;
        let reach = self.ends(c, limits, &x);
        ui.add_enabled_ui(!busy, |ui| {
            self.suggest(ui, cx, c, family, &mut x);
            ui::section(ui, t.tx("Controles", "Controls"));
            ui::card(ui, |ui| self.controls(ui, t, c, limits, reach, &mut x));
            if let Some(core) = reach[0].filter(|_| c.points.len() > 1) {
                ui::card(ui, |ui| {
                    heading(ui, "Activity", t.tx("Curva de tensão e clock", "Curve of voltage and clock"), t.tx("Arraste um ponto: a placa passa a fazer esse clock com essa tensão, e não sobe além dele. A linha apagada é a de fábrica.", "Drag a point: the card makes that clock at that voltage and does not go over it. The faint line is how it came."));
                    ui.add_space(4.0);
                    curve(ui, t, c, &mut x, core, self.volts.map(|v| v * 1000.0).zip(g.clock), !busy);
                });
            }
            if let Some(r) = c.fan {
                ui::card(ui, |ui| Self::fans(ui, t, c, r, g.temp, &mut x));
            }
            ui::card(ui, |ui| self.profiles(ui, t, c, &mut x));
        });
        ui::card(ui, |ui| {
            if !c.now.is_normal() || view.always {
                let (mut on, name) = (view.always, t.tx("Aplicar ao abrir o DarkHub", "Apply when DarkHub opens"));
                ui::setting(ui, "Power", name, t.tx("Só depois de testar bem. Se o PC cair ou o driver travar com ele, o DarkHub não aplica de novo.", "Only after testing well. If the PC dies or the driver crashes with it, DarkHub does not apply it again."), |ui| if ui::switch(ui, &mut on, name).clicked() {
                    std::thread::spawn(move || TUNER.set_always(on));
                });
                ui.separator();
            }
            ui::setting(ui, "Activity", t.tx("Testar a estabilidade", "Test the stability"), t.tx("A cena 3D do DarkHub por alguns minutos. Travou ou piscou: volte um passo.", "DarkHub's 3D scene for some minutes. A crash or a flicker: go back one step."), |ui| if ui::act(ui, "Gpu", t.tx("Abrir o teste", "Open the test"), true).clicked() {
                nav::go_to(cx, "gpubench", "stress");
            });
        });
        small(ui, if c.keeps { t.tx("O driver desta placa guarda os números mesmo depois de reiniciar. Eles tomam o lugar do ajuste do AMD Software: se ele trocar os números, o DarkHub aberto põe os seus de volta. Para valer também depois de reiniciar, ligue \"Aplicar ao abrir\". \"Voltar ao padrão\" desfaz tudo.", "The driver of this card keeps the numbers even after a restart. They take the place of the tune of AMD Software: if it changes them, DarkHub puts yours back while it is open. For that to hold after a restart too, turn on \"Apply when DarkHub opens\". \"Back to standard\" undoes it all.") } else { t.tx("Nada disto fica gravado na placa: reiniciar o PC sempre volta ao padrão. Feche o MSI Afterburner e parecidos: dois programas no mesmo controle brigam.", "None of this is written to the card: restarting the PC always brings the standard back. Close MSI Afterburner and the like: two programs on the same control fight.") }, P.muted);
        let mut send = None;
        ui::dock(ui, "gpu", |ui| {
            if ui::go(ui, "Check", t.tx("Aplicar", "Apply"), !busy && x != now).clicked() {
                if is_overclock(&x, c) && (Tune { fan: None, ..x }) != (Tune { fan: None, ..now }) {
                    self.agree = Some(for_card(t, c, x, g.temp));
                } else {
                    send = Some(x);
                }
            }
            if ui::act(ui, "RotateCcw", t.tx("Voltar ao padrão", "Back to standard"), !busy && !(x.is_normal() && now.is_normal())).clicked() {
                x = Tune::default();
                send = (!now.is_normal()).then_some(x);
            }
            if busy {
                ui::spinner(ui);
            }
            let (word, l) = (if x == now { t.tx("Na placa agora", "On the card now") } else { t.tx("Ainda não aplicado", "Not applied yet") }, values(t, &x, c));
            let l = if l.is_empty() { t.tx("tudo no padrão", "all at standard").into() } else { on_one_line(&l) };
            ui.add(Label::new(RichText::new(format!("{word}: {l}")).size(12.5).color(if x == now { P.soft } else { P.warn })).truncate());
        });
        if x != was {
            self.tune = (x != now).then_some(x);
        }
        if let Some(x) = send {
            self.put(ui.ctx(), x);
        }
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.poll(ui.ctx());
        let view = self.view();
        let snap = cx.sensors.snapshot();
        let free = view.state == State::Rest && !self.sending.running();
        let card = view.card.as_ref().and_then(|c| c.as_ref().ok()).cloned();
        if let Some(c) = card.as_ref().filter(|c| c.uuid != self.of) {
            // the numbers on the screen were for the card that was here before
            if !self.of.is_empty() {
                (self.tune, self.agree) = (None, None);
            }
            self.of = c.uuid.clone();
        }
        ui::head(ui, t, |ui| if view.all.len() > 1 && let Some(c) = &card {
            let mut now = c.uuid.clone();
            ui.add_enabled_ui(free, |ui| ui.name_inputs(t.tx("Placa de vídeo", "Graphics card"), |ui| ui::combo("card").selected_text(fps::short(&c.name)).show_ui(ui, |ui| for (id, name) in &view.all {
                ui.selectable_value(&mut now, id.clone(), fps::short(name));
            })));
            if now != c.uuid {
                self.tune = None;
                let laptop = self.laptop;
                self.look.start(ui.ctx(), move || {
                    TUNER.choose(&now);
                    laptop
                });
            }
        });
        if let State::Asking(_, until) = view.state {
            self.question(ui, t, until);
        }
        if let Some(e) = &view.error {
            if *e == No::Stuck {
                ui::notice(ui, P.bad, &t.tx("O driver não aceitou voltar aos números de antes, e o último ajuste ainda pode valer. Use \"Voltar ao padrão\"; se não der, reinicie o PC e abra o DarkHub, que ele desfaz.", "The driver did not take the numbers of before, and the last tune may still be on. Use \"Back to standard\"; if that fails, restart the PC and open DarkHub, which undoes it."));
            } else if *e == No::Dropped {
                ui::notice(ui, P.warn, t.tx("O driver de vídeo travou e voltou com a placa no padrão. O DarkHub não aplicou o ajuste de novo: tente números menores.", "The video driver crashed and came back with the card at standard. DarkHub did not apply the tune again: try lower numbers."));
            } else if *e == No::Fought {
                ui::notice(ui, P.warn, t.tx("Outro programa troca os números desta placa sem parar, e o DarkHub parou de insistir. Desligue o ajuste nele e aplique de novo aqui.", "Another program keeps changing the numbers of this card, and DarkHub stopped insisting. Turn off its tune and apply again here."));
            } else if *e == No::Fans {
                ui::notice(ui, P.warn, t.tx("As ventoinhas voltaram para a placa de vídeo: ela parou de informar a temperatura ou não aceitou a velocidade. Para tentar de novo, aplique a curva outra vez.", "The fans went back to the graphics card: it stopped telling its temperature or did not take the speed. To try again, apply the curve once more."));
            } else {
                let why = match e { No::Refused(s) => s.clone(), No::Ignored => t.tx("ele aceitou os números e não os manteve", "it took the numbers and did not keep them").into(), No::Later => t.tx("nesta placa a memória só muda depois de reiniciar o PC, e o DarkHub não aplica o que não dá para confirmar na hora", "on this card the memory only changes after the PC restarts, and DarkHub does not apply what cannot be confirmed at once").into(), _ => t.tx("esta placa não tem esse controle", "this card does not have this control").into() };
                ui::notice(ui, P.bad, &format!("{} {why}.", t.tx("O driver recusou o ajuste, e os números de antes voltaram:", "The driver refused the tune, and the numbers of before came back:")));
            }
        }
        if view.distrust {
            ui::notice(ui, P.warn, t.tx("O PC desligou ou travou com o último ajuste. Ele não é mais aplicado sozinho: tente números menores.", "The PC turned off or froze with the last tune. It is no longer applied by itself: try lower numbers."));
        }
        let g = card.as_ref().and_then(|c| snap.gpus.iter().find(|g| !g.name.is_empty() && (c.name.contains(&g.name) || g.name.contains(&c.name)))).or(snap.main_gpu()).cloned().unwrap_or_default();
        match (&view.card, card) {
            (None, _) => _ = ui::waiting(ui, t, None, 4, 88.0),
            (_, Some(c)) => {
                self.live(ui, t, &g, Some(&c));
                motion::staged(ui, |ui| self.body(ui, cx, &view, &c, &g));
            }
            (Some(Err(No::NotThere)), _) => ui::empty(ui, "Gpu", t.tx("Esta placa não aceita ajustes", "This card takes no tuning"), t.tx("O driver respondeu, mas não libera clock, tensão, energia nem ventoinhas deste modelo. É comum em vídeo integrado e em alguns notebooks. Em uma Radeon RX ou Intel Arc, atualize o driver.", "The driver answered, but it does not open the clock, voltage, power or fans of this model. It is common with integrated graphics and in some laptops. On a Radeon RX or Intel Arc, update the driver."), |_| {}),
            _ => ui::empty(ui, "Gpu", t.tx("Nenhum driver de placa de vídeo respondeu", "No graphics driver answered"), t.tx("Funciona com placas NVIDIA GeForce, AMD Radeon e Intel Arc, novas e antigas, com o driver do fabricante instalado: o que vem com o Windows não basta.", "It works with NVIDIA GeForce, AMD Radeon and Intel Arc cards, new and old, with the driver of the maker installed: the one that comes with Windows is not enough."), |ui| if ui::go(ui, "Board", nav::name(t, "driver"), true).clicked() {
                nav::go_to(cx, "driver", "");
            }),
        }
        if let Some(x) = ask(ui, t, &mut self.agree, t.tx("Fazer overclock", "Overclock")) {
            self.put(ui.ctx(), x);
        }
        if let Some(p) = &self.erase {
            match ui::confirm(ui.ctx(), t, "gpu-profile", &t.tx("Apagar o perfil {n}?", "Delete the profile {n}?").replace("{n}", &p.name), t.tx("O que está na placa não muda.", "What is on the card does not change."), t.tx("Apagar", "Delete")) {
                Some(yes) => {
                    if yes {
                        self.profiles.retain(|x| x != p);
                        settings::save_later(FILE, &self.profiles);
                    }
                    self.erase = None;
                }
                None => {}
            }
        }
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.fresh = false;
    }
    fn start(&mut self, _: &egui::Context) {
        self.profiles = settings::load(FILE);
        std::thread::spawn(|| TUNER.start());
        std::thread::spawn(|| TUNER.follow());
        std::thread::spawn(|| TUNER.guard());
    }
    fn open_tab(&mut self, tab: &str) {
        self.wish = [Setup::Light, Setup::Ideal, Setup::More, Setup::Most, Setup::Less].into_iter().find(|s| key(*s) == tab);
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let v = TUNER.view();
        match (v.state, v.card) {
            (State::Asking(..), _) => Some((t.tx("Confirme o ajuste", "Confirm the tune").into(), P.warn)),
            (_, Some(Ok(c))) if is_overclock(&c.now, &c) => Some((t.tx("Overclock ligado", "Overclock on").into(), P.warn)),
            (_, Some(Ok(c))) if !c.now.is_normal() => Some((t.tx("Placa ajustada", "Card tuned").into(), P.ok)),
            _ => None,
        }
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        Some(Box::new(|| TUNER.close()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fps::Maker;
    use crate::gpu_oc::{Power, Volts};
    use crate::testkit;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    fn geforce() -> Card {
        Card {
            uuid: "a".into(), name: "NVIDIA GeForce RTX 5060".into(), maker: Maker::Nvidia, core: Some((-1000, 1000)), memory: Some((-1000, 3000)), memory_unit: "MHz",
            power: Some(Power { min: 123, normal: 145, max: 145, unit: "W" }), volts: Some(Volts { min: 0, max: 100, step: 5, unit: "%" }), fan: Some((30, 100)), own_fan: true, keeps: false, top: 3090,
            points: (0..20).map(|i| (700 + 25 * i, 1500 + 80 * i)).collect(), now: Tune::default(),
        }
    }
    fn radeon() -> Card {
        Card { uuid: "b".into(), name: "AMD Radeon RX 7800 XT".into(), maker: Maker::Amd, core: Some((-500, 1000)), memory: Some((0, 575)), power: Some(Power { min: 90, normal: 100, max: 115, unit: "%" }), volts: Some(Volts { min: -450, max: 0, step: 5, unit: "mV" }), own_fan: false, keeps: true, top: 0, points: vec![], ..geforce() }
    }
    fn arc() -> Card {
        Card { uuid: "c".into(), name: "Intel(R) Arc(TM) B580 Graphics".into(), maker: Maker::Intel, core: Some((-500, 1000)), memory: Some((0, 2000)), memory_unit: "Mbps", power: Some(Power { min: 50, normal: 100, max: 126, unit: "%" }), own_fan: false, top: 0, points: vec![], ..geforce() }
    }
    fn of(c: &Card, s: Setup) -> Option<Tune> {
        suggested(know::card(&c.name, false), c, s)
    }
    fn on(c: Result<Card, No>, state: State) -> Harness<'static, Page> {
        let all = c.iter().map(|c| (c.uuid.clone(), c.name.clone())).collect();
        let paper = Some(View { state, card: Some(c), all, always: false, error: None, distrust: false });
        testkit::screen_with(Page { paper, fresh: true, ..Default::default() }, Lang::Pt, testkit::still(testkit::pc()))
    }
    #[test]
    fn the_choices_of_a_card_stay_inside_its_limits() {
        let x = |core, memory, power, cap| Some(Tune { core, memory, power, cap, ..Default::default() });
        let c = geforce();
        assert_eq!([Setup::Light, Setup::Ideal, Setup::More, Setup::Most, Setup::Less].map(|s| of(&c, s)), [x(50, 250, None, None), x(100, 500, None, None), x(175, 1250, None, None), x(250, 2000, None, None), x(100, 0, None, Some(2620))]);
        let more = Card { power: Some(Power { min: 123, normal: 145, max: 160, unit: "W" }), ..c.clone() };
        assert_eq!([Setup::Ideal, Setup::More].map(|s| of(&more, s).unwrap().power), [None, Some(160)]);
        assert!(!is_overclock(&Tune { core: -50, power: Some(130), cap: Some(2000), ..Default::default() }, &c) && is_overclock(&Tune { power: Some(150), ..Default::default() }, &more));
    }
    /// The table of a family is written for people; the driver gets the same numbers.
    #[test]
    fn the_table_of_a_radeon_and_an_arc_becomes_numbers() {
        assert_eq!(["25 mV less", "-30 mV", "+50 MHz", "19.5 Gbps", "the most of the slider"].map(number), [Some(-25.0), Some(-30.0), Some(50.0), Some(19.5), None]);
        let r = radeon();
        assert_eq!(of(&r, Setup::Ideal), Some(Tune { volts: -25, memory: 50, ..Default::default() }));
        assert_eq!(of(&r, Setup::Most), Some(Tune { volts: -50, memory: 150, power: Some(115), ..Default::default() }));
        let undervolt = of(&r, Setup::Less).unwrap();
        assert!(undervolt.volts < 0 && !is_overclock(&undervolt, &r));
        let a = of(&arc(), Setup::Most).unwrap();
        assert_eq!((a.core, a.memory, a.power, a.volts), (75, 1500, Some(120), 0));
        // a card whose driver does not open the voltage gets only the rest
        assert_eq!(of(&Card { volts: None, ..radeon() }, Setup::Ideal), Some(Tune { memory: 50, ..Default::default() }));
        assert_eq!(suggested(None, &r, Setup::Ideal), None);
        // the ones before RDNA: what each asks for, and never over what the card takes
        let old = |name: &str, s| of(&Card { name: name.into(), power: Some(Power { min: 50, normal: 100, max: 150, unit: "%" }), ..radeon() }, s).map(|t| (t.volts, t.memory, t.power, t.core));
        for (name, ideal, most) in [
            ("Radeon (TM) RX 480 Graphics", (-25, 50, None, 0), (-75, 150, Some(120), 0)), ("Radeon RX 580 Series", (-25, 50, None, 0), (-75, 150, Some(120), 0)),
            ("Radeon RX 560 Series", (-25, 25, None, 0), (-50, 100, None, 0)), ("Radeon RX Vega", (-50, 50, None, 0), (-100, 100, Some(120), 0)), ("AMD Radeon VII", (-50, 50, None, 0), (-75, 100, Some(120), 0)),
        ] {
            assert_eq!([Setup::Ideal, Setup::Most].map(|s| old(name, s)), [Some(ideal), Some(most)], "{name}");
        }
        for name in ["AMD Radeon RX 5500 XT", "AMD Radeon RX 5600 XT", "AMD Radeon RX 5700", "AMD Radeon RX 6500 XT", "AMD Radeon RX 6950 XT", "AMD Radeon RX 7600", "AMD Radeon RX 7900 XTX"] {
            assert!(old(name, Setup::Ideal).is_some_and(|t| t.0 < 0 || t.1 > 0) && old(name, Setup::Less).is_some_and(|t| t.0 < 0), "{name}");
        }
    }
    #[test]
    fn a_point_of_the_curve_is_a_clock_at_a_voltage() {
        let c = geforce();
        // at 900 mV this card makes 2140 MHz: asking for 2440 there raises all of it by 300 and stops it there
        let x = pulled(&c, Tune::default(), (900.0, 2440.0), (-300, 1000));
        assert_eq!((x.core, x.cap), (300, Some(2445)));
        assert!((tuned(&c, &x, 1100.0) - 2445.0).abs() < 1.0 && tuned(&c, &x, 800.0) < 2445.0);
        assert_eq!(pulled(&c, Tune::default(), (900.0, 9000.0), (-300, 250)).core, 250, "never over the control");
        assert_eq!(pulled(&c, Tune::default(), (1175.0, 3100.0), (-300, 1000)).cap, None, "the last point has nothing after it");
    }
    #[test]
    fn every_maker_has_its_controls() {
        for (c, l) in [(geforce(), vec!["Curva de tensão e clock. De fábrica, até 3020 MHz", "Clock máximo", "OVERCLOCK"]), (radeon(), vec!["guarda os números mesmo depois de reiniciar", "Menos tensão: menos calor"]), (arc(), vec!["Limite de energia", "+500 Mbps"])] {
            let mut h = on(Ok(c), State::Rest);
            for what in l.into_iter().chain(["Curva própria das ventoinhas", "tudo no padrão", "Perfis"]) {
                testkit::wait(&mut h, what);
            }
        }
        testkit::wait(&mut on(Err(No::NoDriver), State::Rest), "Nenhum driver de placa de vídeo respondeu");
        testkit::wait(&mut on(Err(No::NotThere), State::Rest), "Esta placa não aceita ajustes");
        testkit::wait(&mut on(Ok(geforce()), State::Asking(Tune { core: 100, ..Default::default() }, Instant::now() + Duration::from_secs(9))), "A imagem está normal?");
    }
    /// Nothing goes on before each point is checked. Never says yes to a card: the one of this PC is real.
    #[test]
    fn an_overclock_is_checked_by_the_person_first() {
        let mut h = on(Ok(geforce()), State::Rest);
        testkit::wait(&mut h, "tudo no padrão");
        dh_core::Page::open_tab(h.state_mut(), "ideal");
        testkit::wait(&mut h, "Ainda não aplicado: Núcleo +100 MHz");
        h.get_by_label("Aplicar").click();
        testkit::wait(&mut h, "Isto serve para o seu PC?");
        h.get_by_label("Fazer overclock").click();
        (0..10).for_each(|_| h.step());
        assert!(h.state().agree.is_some() && !h.state().sending.running(), "not without the checks");
        h.get_by_label("Cancelar").click();
        (0..30).for_each(|_| h.step());
        assert!(h.state().agree.is_none() && !h.state().sending.running());
        assert_eq!(h.state().tune.map(|x| x.core), Some(100), "the controls stay as they were");
        let t = I18n::new(Lang::Pt);
        assert_eq!(for_card(&t, &geforce(), Tune { volts: 50, ..Default::default() }, None).checks.len(), 5);
    }
    /// With every line that it can have, both answers are inside the smallest window.
    #[test]
    fn the_questions_fit_in_the_smallest_window() {
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let x = Tune { core: 150, memory: 1000, volts: 50, power: Some(160), cap: Some(2800), fan: Some([30, 40, 50, 60, 100]) };
            let mut agree = Some(for_card(&t, &Card { keeps: true, volts: Some(Volts { min: 0, max: 100, step: 5, unit: "%" }), ..geforce() }, x, Some(71.0)));
            let (mut first, words) = (true, t.clone());
            let mut h = Harness::builder().with_size([960.0, 600.0]).build_ui(move |ui| {
                if std::mem::take(&mut first) {
                    dh_core::theme::install(ui.ctx());
                }
                ask(ui, &words, &mut agree, "Go");
            });
            h.run_steps(20);
            for what in ["Go", t.tx("Cancelar", "Cancel")] {
                let r = h.get_by_label(what).rect();
                assert!(r.top() >= 0.0 && r.bottom() <= 600.0, "{what} at {r:?}");
            }
        }
    }
    /// The card on the screen left (an external one, or one that Windows turned off), and another took its place.
    #[test]
    fn the_numbers_of_a_card_never_go_to_another() {
        let mut h = on(Ok(geforce()), State::Rest);
        testkit::wait(&mut h, "tudo no padrão");
        dh_core::Page::open_tab(h.state_mut(), "ideal");
        testkit::wait(&mut h, "Ainda não aplicado: Núcleo +100 MHz");
        h.get_by_label("Aplicar").click();
        testkit::wait(&mut h, "Isto serve para o seu PC?");
        h.state_mut().paper.as_mut().unwrap().card = Some(Ok(Card { uuid: "z".into(), name: "NVIDIA GeForce GTX 1650".into(), ..geforce() }));
        (0..3).for_each(|_| h.step());
        assert!(h.state().agree.is_none() && h.state().tune.is_none(), "{:?} was for the other one", h.state().tune);
    }
    #[test]
    fn a_profile_fills_the_controls_and_goes_with_its_card() {
        // without the chart, for the profiles to fit on the screen of the test
        let mut h = on(Ok(Card { points: vec![], ..geforce() }), State::Rest);
        let one = |uuid: &str, name: &str, core| Profile { uuid: uuid.into(), name: name.into(), tune: Tune { core, ..Default::default() } };
        h.state_mut().profiles = vec![one("a", "Silencioso", -45), one("b", "De outra placa", 30)];
        testkit::wait(&mut h, "Silencioso");
        assert!(h.query_by_label_contains("De outra placa").is_none());
        h.get_by_label("Abrir").click();
        testkit::wait(&mut h, "Ainda não aplicado: Núcleo -45 MHz");
        h.state_mut().name = "Verão".into();
        (0..3).for_each(|_| h.step());
        h.get_by_label("Guardar").click();
        testkit::wait(&mut h, "Verão");
        assert_eq!(h.state().profiles.len(), 3);
        h.get_by_label("Apagar Silencioso").click();
        testkit::wait(&mut h, "Apagar o perfil Silencioso?");
        h.get_by_label("Apagar").click();
        (0..30).for_each(|_| h.step());
        assert_eq!(h.state().profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["De outra placa", "Verão"]);
    }
}
