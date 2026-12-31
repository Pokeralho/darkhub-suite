//! Less voltage for the same clock: cooler and quieter, with about the same FPS. Each maker opens another door to it: the
//! curve of the card (NVIDIA), less millivolts (Radeon) or, with neither, a raised core under a lower power limit.
use crate::fps_page::small;
use crate::gpu_oc::{self, Card, Tune};
use crate::gpu_page::number;
use crate::know::Family;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::ui;
use eframe::egui::{self, Align2, Color32, Role, Sense, Shape, Slider, Stroke, Ui, WidgetInfo, pos2, vec2};

/// The most that the core is raised by it (MHz): what the cards of the forums take at a low voltage.
const RAISE: i32 = 405;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// The clock stops at a chosen voltage of its curve.
    Curve,
    /// Millivolts less at every clock.
    Volts,
    /// The driver hides the voltage: with the core raised, less power makes the same clock at less of it.
    Power,
}
pub fn way(c: &Card) -> Option<Way> {
    if c.points.len() > 1 && c.core.is_some() && c.top > 0 {
        Some(Way::Curve)
    } else if c.volts.is_some_and(|v| v.unit == "mV" && v.min < 0) {
        Some(Way::Volts)
    } else {
        c.power.filter(|p| p.min < p.normal).map(|_| Way::Power)
    }
}
/// It is on, in the way that this card has.
pub fn is_on(c: &Card, x: &Tune) -> bool {
    match way(c) {
        Some(Way::Curve) => x.core > 0 && x.cap.is_some(),
        Some(Way::Volts) => x.volts < 0,
        Some(Way::Power) => x.power.zip(c.power).is_some_and(|(w, p)| w < p.normal),
        None => false,
    }
}
/// The core is raised, but never to more than the card does by itself: it is the voltage that goes down.
pub fn holds(c: &Card, x: &Tune) -> bool {
    x.cap.zip(c.points.last()).is_some_and(|(m, p)| m <= u32::from(p.1))
}
/// `level` over what is on the controls, which keep what an undervolt does not touch.
fn put(c: &Card, x: Tune, level: Tune) -> Tune {
    match way(c) {
        Some(Way::Curve) => Tune { core: level.core, cap: level.cap, volts: 0, ..x },
        Some(Way::Volts) => Tune { volts: level.volts, ..x },
        Some(Way::Power) => Tune { core: level.core, power: level.power, ..x },
        None => x,
    }
}
/// The voltage that the card, as it came, needs for this clock.
fn needs(c: &Card, mhz: f32) -> f32 {
    let l: Vec<(f32, f32)> = c.points.iter().map(|p| (f32::from(p.1), f32::from(p.0))).collect();
    gpu_oc::reach(&l, mhz)
}
/// Light, ideal and strong: the numbers of the family where it has them, or a step of 50 mV under the voltage of games.
pub fn levels(f: Option<&'static Family>, c: &Card) -> Option<[Tune; 3]> {
    let line = |what: &str| f.and_then(|f| f.lines.iter().find(|l| l.what[1].starts_with(what)));
    Some(match way(c)? {
        Way::Curve => {
            let plays = (f32::from(c.points.last()?.0) - 50.0).min(1000.0);
            // "1800 MHz at 900 mV", "normal clock at 1000 mV"
            let read = |s: &str| {
                let (clock, mv) = s.split_once(" at ")?;
                Some((if clock.ends_with("MHz") { number(clock)? } else { base(c, plays + 50.0) }, number(mv)?))
            };
            let own = line("Undervolt").and_then(|l| Some([read(l.start[1])?, read(l.most[1])?]));
            // a card that already does it as it came gains nothing from the numbers of its family
            let [ideal, strong] = own.filter(|l| l.iter().all(|(mhz, mv)| needs(c, *mhz) >= mv + 25.0)).unwrap_or([(base(c, plays), plays - 50.0), (base(c, plays), plays - 100.0)]);
            let light = (ideal.0, (needs(c, ideal.0).min(plays + 50.0) + ideal.1) / 2.0);
            [light, ideal, strong].map(|(mhz, mv)| pulled(c, Tune::default(), (mv, mhz), 0))
        }
        Way::Volts => {
            let of = |s: Option<&str>, or: i32| s.and_then(number).map_or(or, |n| n as i32);
            let l = line("Voltage");
            let (light, strong) = (of(l.map(|l| l.start[1]), -25), of(l.map(|l| l.most[1]), -50));
            [light, (light + strong) / 10 * 5, strong].map(|volts| Tune { volts, ..Default::default() })
        }
        Way::Power => {
            let p = c.power?;
            let core = f.and_then(|f| f.tune).map(|l| l.core_start).or_else(|| line("Core")?.start[1].strip_suffix("MHz").and_then(number).map(|n| n as i32)).filter(|_| c.core.is_some()).unwrap_or(0);
            [(core / 10 * 5, 90), (core, 80), (core, 70)].map(|(core, n)| Tune { core, power: Some((p.normal * n / 100).max(p.min)), ..Default::default() })
        }
    }.map(|x| x.within(c)))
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
/// The voltage of each clock, as the card came and as it will be. A drag is the undervolt that people make in the curve
/// editor of MSI Afterburner; the two controls over it say the same without a mouse.
fn curve(ui: &mut Ui, t: &I18n, c: &Card, x: &mut Tune, everyday: i32, live: Option<(f32, f32)>, on: bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 230.0), if on { Sense::click_and_drag() } else { Sense::hover() });
    let (first, last) = (c.points[0], c.points[c.points.len() - 1]);
    let (x0, x1) = (f32::from(first.0).max(650.0), f32::from(last.0));
    let (y0, y1) = ((base(c, x0) - 250.0).max(0.0), f32::from(last.1) + 250.0);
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
        *x = pulled(c, *x, (egui::remap(p.x, plot.x_range(), x0..=x1), egui::remap(p.y, plot.bottom()..=plot.top(), y0..=y1)), everyday);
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

/// The point of the curve that was dragged there: from this voltage on, the card stays at this clock. Over what it does by
/// itself it is an overclock, and stops at the `everyday` limit.
fn pulled(c: &Card, x: Tune, (mv, mhz): (f32, f32), everyday: i32) -> Tune {
    let b = base(c, mv);
    let (least, most) = c.core.unwrap_or_default();
    let raise = |most: i32| {
        let core = (((mhz - b) / 15.0).round() as i32 * 15).clamp(least.max(-300), most.max(0));
        let cap = ((b + core as f32) / 15.0).round() as u32 * 15;
        let last = c.points.last().is_some_and(|p| mv >= f32::from(p.0) - 10.0);
        Tune { core, cap: (!last && cap < c.top).then_some(cap), ..x }
    };
    let new = raise(most.min(RAISE));
    if holds(c, &new) { new } else { raise(most.min(everyday)) }
}
/// Where the clock stops: the voltage and the clock of it.
fn stop(c: &Card, x: &Tune) -> Option<(f32, f32)> {
    let m = x.cap? as f32;
    Some((needs(c, m - x.core as f32), m))
}

/// A slider that goes `by` steps and leaves a value between two of them alone: the one of egui rounds it as soon as it shows.
pub fn steps(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, by: f32, say: impl Fn(f64, std::ops::RangeInclusive<usize>) -> String) {
    let (was, ends) = (*v, range.clone());
    if ui.add(Slider::new(v, range).custom_formatter(say)).changed() {
        let near = (*v / by).round() * by;
        // an arrow key moves less than a step
        let key = near == was && *v != was && !ui.input(|i| i.pointer.any_down());
        *v = if key { was + by.copysign(*v - was) } else { near }.clamp(*ends.start(), *ends.end());
    }
}
/// What the controls were left at: from the numbers of the card alone the voltage would jump by some mV under the mouse.
#[derive(Default)]
pub struct Aim(Option<(Tune, f32, f32)>);

/// The controls of it, and the curve where there is one. `everyday`: how far this card may be raised over its own clock.
#[allow(clippy::too_many_arguments)]
pub fn show(ui: &mut Ui, t: &I18n, c: &Card, f: Option<&'static Family>, x: &mut Tune, aim: &mut Aim, everyday: i32, live: Option<(f32, f32)>, free: bool) {
    let (Some(way), Some(levels)) = (way(c), levels(f, c)) else { return };
    let mut on = is_on(c, x);
    let was = on;
    ui::setting(ui, "Snowflake", "Undervolt", t.tx("O mesmo clock com menos tensão: a placa fica mais fria e quieta, com quase o mesmo FPS.", "The same clock with less voltage: the card runs cooler and quieter, with almost the same FPS."), |ui| ui::switch(ui, &mut on, "Undervolt"));
    if on != was {
        *x = put(c, *x, if on { levels[1] } else { Tune::default() });
    }
    if on {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (l, name) in levels.iter().zip([t.tx("Leve", "Light"), "Ideal", t.tx("Forte", "Strong")]) {
                let want = put(c, *x, *l);
                if ui::pick(ui, *x == want, name).clicked() {
                    *x = want;
                }
            }
        });
        ui.spacing_mut().slider_width = (ui.available_width() * 0.30).clamp(130.0, 320.0);
        match way {
            Way::Curve => {
                let (mut mv, mut mhz) = aim.0.filter(|a| a.0 == *x).map(|a| (a.1, a.2)).or_else(|| stop(c, x)).unwrap_or_default();
                let before = (mv, mhz);
                let ends = |a: u16, b: u16| f32::from(a)..=f32::from(b);
                let (first, last) = (c.points[0], c.points[c.points.len() - 1]);
                ui.separator();
                ui::setting(ui, "Zap", t.tx("Tensão", "Voltage"), t.tx("Quanto menos, mais fria. Travou ou piscou: suba 10 mV.", "The less, the cooler. A crash or a flicker: go up 10 mV."), |ui| steps(ui, &mut mv, ends(first.0.max(700), last.0), 5.0, |v, _| format!("{v:.0} mV")));
                ui.separator();
                ui::setting(ui, "Gauge", t.tx("Clock nessa tensão", "Clock at that voltage"), t.tx("A placa não passa dele. Perto do clock que você vê jogando, o FPS fica igual.", "The card does not go over it. Close to the clock that you see in games, the FPS stays the same."), |ui| steps(ui, &mut mhz, ends(first.1, last.1), 15.0, |v, _| format!("{v:.0} MHz")));
                if (mv, mhz) != before {
                    *x = pulled(c, Tune { volts: 0, ..*x }, (mv, mhz), everyday);
                    aim.0 = Some((*x, mv, mhz));
                }
                if let Some((mv, mhz)) = stop(c, x) {
                    let own = needs(c, mhz);
                    if own - mv >= 5.0 {
                        let s = t.tx("De fábrica, {m} MHz pedem {a} mV. Assim, {b} mV: {n} mV a menos, perto de {p}% menos energia no núcleo.", "As it came, {m} MHz need {a} mV. Like this, {b} mV: {n} mV less, about {p}% less power in the core.");
                        let n = |v: f32| format!("{v:.0}");
                        small(ui, &s.replace("{m}", &n(mhz)).replace("{a}", &n(own)).replace("{b}", &n(mv)).replace("{n}", &n(own - mv)).replace("{p}", &n((1.0 - (mv / own).powi(2)) * 100.0)), P.ok);
                    }
                }
            }
            Way::Volts => {
                let v = c.volts.map_or((0, 5), |v| (v.min, v.step));
                ui.separator();
                ui::setting(ui, "Zap", t.tx("Tensão a menos", "Less voltage"), t.tx("Desça de 10 em 10 mV, com um teste a cada passo. Travou ou piscou: suba 10 mV.", "Go down 10 mV at a time, with a test at each step. A crash or a flicker: go up 10 mV."), |ui| ui.add(Slider::new(&mut x.volts, v.0..=0).step_by(v.1.into()).custom_formatter(|v, _| format!("{v:+.0} mV"))));
            }
            Way::Power => small(ui, t.tx("O driver desta placa não deixa baixar a tensão direto. Com menos energia, ela mesma escolhe uma tensão menor, e o núcleo em mais devolve o clock. Ajuste os dois nos controles abaixo.", "The driver of this card does not let the voltage be lowered directly. With less power it picks a lower voltage by itself, and the raised core gives the clock back. Tune both on the controls below."), P.soft),
        }
        small(ui, t.tx("Cada placa aguenta um tanto. Se a imagem travar, os números de antes voltam sozinhos em 20 segundos.", "Each card takes a different amount. If the picture freezes, the numbers of before come back by themselves in 20 seconds."), P.muted);
    }
    if way == Way::Curve {
        ui.add_space(6.0);
        small(ui, t.tx("Arraste um ponto da curva: a placa faz esse clock com essa tensão e não passa dele. A linha apagada é a de fábrica.", "Drag a point of the curve: the card makes that clock at that voltage and does not go over it. The dim line is how it came."), P.muted);
        curve(ui, t, c, x, everyday, live, free);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_page::tests::{arc, geforce, radeon};
    use crate::know;

    #[test]
    fn a_point_of_the_curve_is_a_clock_at_a_voltage() {
        let c = geforce();
        // at 900 mV this card makes 2140 MHz: asking for 2440 there raises all of it by 300 and stops it there
        let x = pulled(&c, Tune::default(), (900.0, 2440.0), 250);
        assert_eq!((x.core, x.cap), (300, Some(2445)));
        assert!((tuned(&c, &x, 1100.0) - 2445.0).abs() < 1.0 && tuned(&c, &x, 800.0) < 2445.0);
        assert!(stop(&c, &x).is_some_and(|(mv, mhz)| (mv - 900.0).abs() < 5.0 && mhz == 2445.0));
        assert_eq!(pulled(&c, Tune::default(), (900.0, 9000.0), 250).core, RAISE, "never over what an undervolt raises");
        // over the clock of the factory it is an overclock, and that one has the everyday limit
        assert_eq!(pulled(&c, Tune::default(), (1100.0, 9000.0), 250).core, 250);
        assert_eq!(pulled(&c, Tune::default(), (1175.0, 3100.0), 250).cap, None, "the last point has nothing after it");
    }
    #[test]
    fn every_card_has_its_way_down() {
        let of = |c: &Card| levels(know::card(&c.name, false), c).unwrap();
        for name in ["NVIDIA GeForce RTX 5060", "NVIDIA GeForce RTX 3080", "NVIDIA GeForce RTX 4090", "NVIDIA GeForce GTX 1660", "NVIDIA GeForce GTX 1080", "A card of tomorrow"] {
            let c = Card { name: name.into(), ..geforce() };
            assert_eq!(way(&c), Some(Way::Curve));
            let l = of(&c).map(|x| {
                assert!(is_on(&c, &x) && holds(&c, &x) && !crate::gpu_page::is_overclock(&x, &c) && x.memory == 0, "{name}: {x:?}");
                let (mv, mhz) = stop(&c, &x).unwrap();
                needs(&c, mhz) - mv
            });
            assert!(l[0] >= 10.0 && l[0] < l[1] && l[1] <= l[2] + 60.0, "{name}: {l:?} mV less");
        }
        let r = of(&radeon()).map(|x| x.volts);
        assert_eq!((way(&radeon()), r), (Some(Way::Volts), [-25, -35, -50]));
        let a = of(&arc());
        assert_eq!((way(&arc()), a.map(|x| x.power)), (Some(Way::Power), [Some(90), Some(80), Some(70)]));
        assert!(a[1].core > 0 && is_on(&arc(), &a[1]));
        // a GTX 900: power is all that its driver opens
        let old = Card { name: "NVIDIA GeForce GTX 970".into(), top: 0, points: vec![], ..geforce() };
        assert_eq!((way(&old), of(&old)[1].power), (Some(Way::Power), Some(123)), "never under what the card takes");
        assert_eq!(levels(None, &Card { power: None, volts: None, ..old }), None);
    }
    #[test]
    fn on_and_off_leave_the_rest_alone() {
        for c in [geforce(), radeon(), arc()] {
            let mine = Tune { memory: 200, fan: Some([30, 40, 55, 70, 90]), ..Default::default() };
            let on = put(&c, mine, levels(None, &c).unwrap()[1]);
            assert!(is_on(&c, &on) && on.memory == 200 && on.fan == mine.fan);
            assert_eq!(put(&c, on, Tune::default()), mine);
        }
    }
}
