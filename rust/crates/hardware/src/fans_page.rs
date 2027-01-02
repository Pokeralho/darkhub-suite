//! Ventoinhas: the processor, the case and the pump, on every motherboard whose chip the sensors know. The speeds are decided
//! in `dh_core::sensors::fans`; closing DarkHub gives the fans back to the motherboard.
use crate::fan_chart::{self, Chart};
use crate::fps_page::small;
use crate::{installer, monitor};
use dh_core::i18n::I18n;
use dh_core::sensors::fans::{self, FIND, Fans, How, Plan, Points, Source, curve, is_cpu, is_pump, least, pumps};
use dh_core::sensors::lhm::{Advanced, Control, Driver};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Background, Cx, choices, motion, nav};
use eframe::egui::{self, Label, RichText, Role, Slider, Ui};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// What the buttons put on every fan.
const QUIET: Points = curve([25, 30, 40, 60, 85]);
const EVEN: Points = curve([30, 40, 55, 75, 100]);
const STRONG: Points = curve([45, 55, 70, 90, 100]);

#[derive(Default)]
pub struct Page {
    fans: Option<Fans>,
    install: Job<Result<bool, String>>,
    installed: Option<Result<bool, String>>,
    ask: bool,
    /// The header whose name is being written.
    naming: Option<String>,
    /// Of `start`: `open_tab` has none.
    ctx: Option<egui::Context>,
    /// The last sample of the sensors, for `choose`, which has no `Cx`.
    seen: Arc<Mutex<Option<Arc<Advanced>>>>,
}

/// What the installer chose for the fans, as far as it can be done now. `coming`: the driver is on its way.
/// `None`: ask again in a moment. `Some`: nothing more to wait for, with what to write, if anything.
fn chosen(on: bool, a: Option<&Advanced>, mut p: Plan, coming: bool) -> Option<Option<Plan>> {
    if !on {
        return Some(p.on.then(|| Plan { on: false, ..p }));
    }
    if p.on {
        return Some(None);
    }
    let a = a?;
    if a.driver != Driver::Ok {
        return (!coming || a.driver == Driver::Unsupported).then_some(None);
    }
    p.on = true;
    if p.how.is_empty() {
        p = all_with(&p, &a.controls, EVEN);
    }
    // never on with nothing to follow: the switch would say that the fans turn by the temperature, and none would
    Some((a.ring0 && p.how.values().any(|h| *h != How::Board)).then_some(p))
}

fn turns(c: &Control) -> bool {
    c.rpm.is_some_and(|r| r > 0.0)
}
/// The pump stays with the motherboard: who knows how fast the water must go is who built the cooler.
fn all_with(p: &Plan, controls: &[Control], f: Points) -> Plan {
    let mut p = p.clone();
    for c in controls.iter().filter(|c| turns(c)) {
        let how = if pumps(&p, c) { How::Board } else { How::Curve(if is_cpu(&c.name) { Source::Cpu } else { Source::Both }, f) };
        p.how.insert(c.id.clone(), how);
    }
    p
}
fn title(t: &I18n, p: &Plan, c: &Control) -> String {
    if let Some(n) = p.names.get(&c.id).filter(|n| !n.is_empty()) {
        return n.clone();
    }
    let n = c.name.trim();
    let number = n.rsplit_once('#').map(|x| format!(" {}", x.1.trim())).unwrap_or_default();
    match n {
        _ if is_pump(n) => format!("{}{number}", t.tx("Bomba", "Pump")),
        _ if is_cpu(n) => format!("{}{number}", t.tx("Processador", "Processor")),
        _ if ["System", "Chassis", "Case", "SYS", "CHA"].iter().any(|w| n.contains(w)) => format!("{}{number}", t.tx("Gabinete", "Case")),
        _ if n.starts_with("Fan #") || n.is_empty() => format!("{}{number}", t.tx("Conector", "Header")),
        _ => n.into(),
    }
}

impl Page {
    /// The end of an installation of the driver. The sensors start again by themselves once it opens (`lhm`).
    fn poll(&mut self) -> bool {
        let Some(r) = self.install.poll() else { return false };
        let r = r.unwrap_or_else(|()| Err("--".into()));
        let ok = r.is_ok();
        self.installed = Some(r);
        ok
    }

    /// The driver that was chosen in the installer, which showed the warning: that was the yes to the question of the button.
    fn bring(&mut self) {
        let Some(ctx) = self.ctx.clone() else { return }; // a page that was not started, as in a picture, installs nothing
        if self.install.running() || self.installed.is_some() {
            return;
        }
        self.install.start(&ctx, || {
            // closing now would cut the setup: DarkHub asks first
            let _busy = dh_core::proc::Busy::new("a instalação do driver dos sensores", "the installation of the sensor driver");
            // already there
            let there = std::fs::OpenOptions::new().read(true).write(true).open(r"\\?\GLOBALROOT\Device\PawnIO").is_ok();
            let r = if there { Ok(false) } else { installer::install_pawnio(&Default::default()) };
            // the page may never be opened
            let t = I18n::new(dh_core::settings::lang());
            let bad = match &r {
                Ok(true) => Some(t.t("monitor.adv.reboot").to_string()),
                Err(e) => Some(format!("{} {e} {}", t.t("monitor.adv.installFail"), t.tx("As ventoinhas continuam como estão. Dá para tentar de novo em Ventoinhas.", "The fans stay as they are. It can be tried again in Fans."))),
                Ok(false) => None,
            };
            if let Some(body) = bad {
                dh_core::sys::notify(t.tx("Driver dos sensores", "Driver of the sensors"), &body, true);
            }
            // only now the installer's choice of it is done with: closed before this, it is asked again at the next start
            choices::BROUGHT.store(true, Relaxed);
            r
        });
    }

    fn blank(&mut self, ui: &mut Ui, cx: &mut Cx, a: Option<&Advanced>) -> bool {
        let (t, adv) = (cx.t, &cx.sensors.advanced);
        let Some(a) = a else {
            if !adv.enabled() {
                ui::empty(ui, "Fan", t.tx("Os sensores estão desligados", "The sensors are off"), t.tx("É por eles que o DarkHub lê a temperatura e fala com as ventoinhas.", "Through them DarkHub reads the temperature and talks to the fans."), |ui| if ui::go(ui, "Power", t.tx("Ligar os sensores", "Turn the sensors on"), true).clicked() {
                    adv.set_enabled(true);
                });
            } else if ui::waiting(ui, t, adv.error().as_deref(), 3, 120.0) {
                adv.restart();
            }
            return true;
        };
        if a.driver == Driver::Unsupported {
            ui::empty(ui, "Fan", t.tx("Este PC não deixa o DarkHub cuidar das ventoinhas", "This PC does not let DarkHub take care of the fans"), monitor::unsupported(t), |_| {});
            return true;
        }
        if a.driver != Driver::Ok {
            let blocked = a.driver == Driver::Blocked;
            let busy = self.install.running();
            let mut text = match &self.installed {
                Some(Ok(true)) => t.t("monitor.adv.reboot").to_string(),
                Some(Err(e)) => format!("{} {e}", t.t("monitor.adv.installFail")),
                _ if blocked => monitor::blocked(t).into(),
                _ => t.tx("O chip que gira as ventoinhas só responde através do PawnIO, um driver assinado e aberto. Sem ele o DarkHub não vê nem muda a velocidade.", "The chip that turns the fans only answers through PawnIO, a signed and open driver. Without it DarkHub neither sees nor changes the speed.").into(),
            };
            if let Some(e) = a.driver_error.filter(|_| blocked) {
                text = format!("{text} ({})", monitor::code(t, e));
            }
            let head = if blocked { t.tx("O driver das ventoinhas não abre", "The driver of the fans does not open") } else { t.tx("Falta o driver das ventoinhas", "The driver of the fans is missing") };
            ui::empty(ui, "Fan", head, &text, |ui| if busy {
                ui::spinner(ui);
            } else {
                if blocked && ui::go(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    adv.restart();
                }
                if self.installed != Some(Ok(true)) {
                    let clicked = if blocked { ui::act(ui, "Download", t.tx("Reinstalar o driver", "Reinstall the driver"), true) } else { ui::go(ui, "Download", t.tx("Instalar o driver", "Install the driver"), true) }.clicked();
                    self.ask |= clicked;
                }
            });
            return true;
        }
        if !a.ring0 || a.controls.is_empty() {
            let text = if a.ring0 { t.tx("A placa-mãe não abre o controle das ventoinhas. É o normal em notebooks e em alguns PCs de marca (Dell, HP, Lenovo); neles só o programa do fabricante ou a BIOS mudam a velocidade.", "The motherboard does not open the control of the fans. It is normal in laptops and in some brand PCs (Dell, HP, Lenovo); there only the program of the maker or the BIOS changes the speed.") } else { t.tx("O driver está instalado, mas não respondeu. Reinicie o PC e abra o DarkHub de novo.", "The driver is installed, but it did not answer. Restart the PC and open DarkHub again.") };
            ui::empty(ui, "Fan", t.tx("Nenhuma ventoinha para controlar", "No fan to control"), text, |ui| if ui::act(ui, "RefreshCw", t.tx("Procurar de novo", "Look again"), true).clicked() {
                adv.restart();
            });
            return true;
        }
        false
    }

    fn body(&mut self, ui: &mut Ui, cx: &mut Cx, a: &Advanced, f: &Fans) {
        let t = cx.t;
        let was = f.plan();
        let mut p = was.clone();
        if a.controls.iter().any(|c| c.lost) {
            ui::notice(ui, P.warn, t.tx("O controle foi cortado no meio e a placa-mãe só consegue as ventoinhas de volta quando o Windows reiniciar. Até lá o DarkHub cuida delas com uma curva segura: deixe-o aberto ou reinicie o PC.", "The control was cut in the middle and the motherboard only gets the fans back when Windows restarts. Until then DarkHub takes care of them with a safe curve: keep it open or restart the PC."));
        }
        ui::card(ui, |ui| {
            let name = t.tx("Controlar as ventoinhas", "Control the fans");
            ui::setting(ui, "Fan", name, t.tx("Enquanto o DarkHub estiver aberto, também na bandeja. Ao fechar, ou se ele travar, a placa-mãe volta a cuidar delas.", "While DarkHub is open, also in the tray. When it closes, or if it crashes, the motherboard takes care of them again."), |ui| ui::switch(ui, &mut p.on, name));
            if p.on && p.how.is_empty() {
                p = all_with(&p, &a.controls, EVEN);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t.tx("Todas de uma vez", "All at once")).size(12.5).color(P.soft));
                for (icon, words, curve) in [("Moon", ["Silencioso", "Quiet"], QUIET), ("Gauge", ["Equilibrado", "Balanced"], EVEN), ("Snowflake", ["Mais frio", "Cooler"], STRONG)] {
                    let new = all_with(&Plan { on: true, ..p.clone() }, &a.controls, curve);
                    if ui::act(ui, icon, t.tx(words[0], words[1]), new != p).clicked() {
                        p = new;
                    }
                }
            });
            let heat = |s, name: &str| fans::heat(a, s).map(|h| format!("{name} {h:.0} °C"));
            let l: Vec<String> = [heat(Source::Cpu, t.tx("Processador", "Processor")), heat(Source::Gpu, t.tx("Placa de vídeo", "Graphics card"))].into_iter().flatten().collect();
            small(ui, &if l.is_empty() { t.tx("Nenhuma temperatura chegou: as curvas ficam com a placa-mãe até ela aparecer.", "No temperature arrived: the curves stay with the motherboard until it shows up.").into() } else { l.join("   ") }, if l.is_empty() { P.warn } else { P.muted });
        });
        let (used, free): (Vec<&Control>, Vec<&Control>) = a.controls.iter().partition(|c| turns(c) || f.asked(&c.id).is_some() || f.stopped(&c.id) || p.names.contains_key(&c.id) || p.how.get(&c.id).is_some_and(|h| *h != How::Board));
        ui::grid(ui, 380.0, used.len(), |ui, i| self.fan(ui, t, a, f, &mut p, used[i]));
        if used.is_empty() {
            ui::notice(ui, P.warn, t.tx("Nenhum conector disse que tem uma ventoinha girando. As de dois fios, ou ligadas direto na fonte, não informam a velocidade: abra os conectores abaixo e use \"Achar\".", "No header said that a fan is turning in it. Those with two wires, or plugged into the power supply, do not tell their speed: open the headers below and use \"Find\"."));
        }
        if !free.is_empty() {
            ui::fold(format!("{} ({})", t.tx("Conectores sem ventoinha girando", "Headers with no fan turning"), free.len())).show(ui, |ui| ui::grid(ui, 380.0, free.len(), |ui, i| self.fan(ui, t, a, f, &mut p, free[i])));
        }
        ui::card(ui, |ui| ui::setting(ui, "GpuTune", t.tx("Ventoinhas da placa de vídeo", "Fans of the graphics card"), t.tx("Ficam com o overclock da placa, com curva própria.", "They are with the overclock of the card, with a curve of their own."), |ui| if ui::act(ui, "ChevronRight", t.tx("Abrir", "Open"), true).clicked() {
            nav::go_to(cx, "gpuoc", "");
        }));
        small(ui, t.tx("Outro programa de ventoinhas aberto (FanControl, Armoury Crate, MSI Center) troca as velocidades ao mesmo tempo: use só um.", "Another fan program open (FanControl, Armoury Crate, MSI Center) changes the speeds at the same time: use only one."), P.muted);
        if p != was {
            f.set(p);
        }
    }

    fn fan(&mut self, ui: &mut Ui, t: &I18n, a: &Advanced, f: &Fans, p: &mut Plan, c: &Control) {
        let name = title(t, p, c);
        ui::card(ui, |ui| ui.push_id(&c.id, |ui| {
            let finding = f.finding().as_deref() == Some(&c.id);
            ui.horizontal(|ui| {
                ui::glyph(ui, "Fan", if turns(c) { P.sky } else { P.muted }, 34.0);
                ui::at_right(ui, |ui| {
                    if finding {
                        ui::spinner(ui);
                    }
                    if ui::act(ui, "Search", t.tx("Achar", "Find"), f.finding().is_none()).on_hover_text(t.tx("Gira esta no máximo por {n} segundos, para você ver qual é.", "Turns this one at its most for {n} seconds, for you to see which one it is.").replace("{n}", &FIND.as_secs().to_string())).clicked() {
                        f.find(&c.id);
                    }
                    if ui::icon_button(ui, "Edit3", &format!("{} {name}", t.tx("Renomear", "Rename"))).clicked() {
                        self.naming = if self.naming.as_ref() == Some(&c.id) { None } else { Some(c.id.clone()) };
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        if self.naming.as_ref() == Some(&c.id) {
                            let mut n = p.names.get(&c.id).cloned().unwrap_or_default();
                            let r = ui.add(egui::TextEdit::singleline(&mut n).desired_width(150.0).char_limit(28).hint_text(&name));
                            crate::name(&r, Role::TextInput, t.tx("Nome da ventoinha", "Name of the fan"));
                            if r.changed() {
                                if n.trim().is_empty() { p.names.remove(&c.id) } else { p.names.insert(c.id.clone(), n) };
                            }
                            if r.lost_focus() {
                                self.naming = None;
                            }
                        } else {
                            ui.add(Label::new(RichText::new(&name).font(theme::medium(14.0)).color(P.strong)).truncate());
                        }
                        let speed = c.rpm.map_or_else(|| t.tx("não informa a rotação", "does not tell its speed").into(), |r| format!("{r:.0} RPM"));
                        ui.add(Label::new(RichText::new(match c.percent { Some(v) => format!("{speed}   {v:.0}%"), None => speed }).font(theme::mono(12.0)).color(P.soft)).truncate()).on_hover_text(format!("{}: {}", c.part, c.name));
                    });
                });
            });
            ui.add_space(2.0);
            if f.stopped(&c.id) {
                ui::notice(ui, P.warn, t.tx("Ela não girou com a velocidade que recebeu e voltou para a placa-mãe. Escolha uma velocidade maior.", "It did not turn with the speed it got and went back to the motherboard. Choose a higher speed."));
            }
            ui.add_space(4.0);
            // what the fan really gets: it may be called a pump since the curve was made
            let how = match p.how.get(&c.id).copied().unwrap_or_default() {
                How::Curve(s, x) => How::Curve(s, fans::safe(x, least(p, c))),
                How::Fixed(v) => How::Fixed(v.clamp(least(p, c), 100)),
                How::Board => How::Board,
            };
            let mut new = how;
            ui.add_enabled_ui(p.on, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui::pick(ui, how == How::Board, t.tx("Placa-mãe", "Motherboard")).clicked() {
                        new = How::Board;
                    }
                    if ui::pick(ui, matches!(how, How::Curve(..)), t.tx("Curva", "Curve")).clicked() && !matches!(how, How::Curve(..)) {
                        new = How::Curve(if is_cpu(&c.name) || pumps(p, c) { Source::Cpu } else { Source::Both }, fans::safe(EVEN, least(p, c)));
                    }
                    if ui::pick(ui, matches!(how, How::Fixed(_)), t.tx("Fixa", "Fixed")).clicked() && !matches!(how, How::Fixed(_)) {
                        new = How::Fixed(if pumps(p, c) { 100 } else { 60 });
                    }
                });
                match &mut new {
                    How::Board => {}
                    How::Fixed(v) => {
                        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(100.0, 320.0);
                        ui.name_inputs(&name, |ui| ui.add(Slider::new(v, least(p, c)..=100).suffix("%")));
                    }
                    How::Curve(s, curve) => Self::curve(ui, t, a, &name, least(p, c), s, curve),
                }
                if p.on && new != How::Board && !f.stopped(&c.id) {
                    if fans::burns(a, fans::HOT) {
                        small(ui, t.tx("Uma peça passou de 90 °C: esta ventoinha fica no máximo até ela esfriar.", "A part went over 90 °C: this fan stays at its most until it cools."), P.warn);
                    } else if a.cpu_temp.is_none() {
                        small(ui, t.tx("A temperatura do processador não chegou: a placa-mãe cuida desta ventoinha até ela aparecer.", "The temperature of the processor did not arrive: the motherboard takes care of this fan until it shows up."), P.warn);
                    }
                }
            });
            if new != how {
                p.how.insert(c.id.clone(), new);
            }
        }));
    }
    fn curve(ui: &mut Ui, t: &I18n, a: &Advanced, name: &str, least: u8, s: &mut Source, f: &mut Points) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t.tx("Segue", "Follows")).size(12.5).color(P.muted));
            for (v, words) in [(Source::Cpu, ["Processador", "Processor"]), (Source::Gpu, ["Placa de vídeo", "Graphics card"]), (Source::Both, ["O mais quente", "The hotter"])] {
                ui::choice(ui, s, v, t.tx(words[0], words[1]));
            }
        });
        let chart = Chart { name, tall: 190.0, free: true, speeds: (least, 100), at: &|p, h| fans::height(*p, h), now: fans::heat(a, *s) };
        if fan_chart::show(ui, t, &chart, f) {
            *f = fans::safe(*f, least);
        }
        match fans::heat(a, *s) {
            // `fan` says the rest
            _ if a.cpu_temp.is_none() || fans::burns(a, fans::HOT) => {}
            Some(h) => small(ui, &t.tx("Agora: {h} °C, então {n}%. Arraste os pontos; de 90 °C em diante é sempre 100%.", "Now: {h} °C, so {n}%. Drag the points; from 90 °C on it is always 100%.").replace("{h}", &format!("{h:.0}")).replace("{n}", &fans::at(*f, h).to_string()), P.muted),
            None => small(ui, t.tx("Esta temperatura não chegou: a placa-mãe cuida desta ventoinha até ela aparecer.", "This temperature did not arrive: the motherboard takes care of this fan until it shows up."), P.warn),
        }
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.poll() {
            cx.sensors.advanced.restart();
        }
        let f = self.fans.get_or_insert_with(|| cx.sensors.advanced.fans.clone()).clone();
        ui::head(ui, t, |_| {});
        let a = cx.sensors.snapshot().advanced.clone();
        if !self.blank(ui, cx, a.as_deref()) && let Some(a) = &a {
            motion::staged(ui, |ui| self.body(ui, cx, a, &f));
        }
        if self.ask && let Some(yes) = monitor::ask_pawnio(ui.ctx(), t) {
            self.ask = false;
            if yes {
                self.install.start(ui.ctx(), || installer::install_pawnio(&Default::default()));
            }
        }
    }
    fn start(&mut self, ctx: &egui::Context) {
        self.fans = Some(fans::mine());
        self.ctx = Some(ctx.clone());
        let seen = self.seen.clone();
        dh_core::sensors::observe(move |s| *seen.lock().unwrap_or_else(|e| e.into_inner()) = s.advanced.clone());
    }
    fn open_tab(&mut self, tab: &str) {
        if tab == "pawnio" {
            self.bring();
        }
    }
    fn choose(&mut self, on: bool, _: &I18n, _: &egui::Context) -> bool {
        self.poll();
        // still installing, or its end not received: nothing of the sensors is judged yet
        if on && self.install.running() {
            return false;
        }
        let Some(f) = &self.fans else { return false };
        // installed a moment ago, the samples still say missing; and one that asks for a restart is waited for across it
        let coming = matches!(self.installed, Some(Ok(_)));
        let a = self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(new) = chosen(on, a.as_deref(), f.plan(), coming) else { return false };
        if let Some(p) = new {
            f.set(p);
        }
        true
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.naming = None;
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let p = self.fans.as_ref()?.plan();
        (p.on || !p.how.is_empty()).then(|| Background { on: p.on, line: t.tx("Gira as ventoinhas pela temperatura do PC", "Turns the fans by the temperature of the PC").into() })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        if let Some(f) = &self.fans {
            f.set(Plan { on, ..f.plan() });
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, egui::Color32)> {
        self.fans.as_ref()?.plan().on.then(|| (t.tx("Ligado", "On").into(), P.ok))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::Arc;

    fn headers() -> Vec<Control> {
        let c = |id: &str, name: &str, rpm: Option<f32>| Control { id: id.into(), part: "ITE IT8613E".into(), name: name.into(), rpm, percent: Some(45.0), lost: false };
        vec![c("/a", "CPU Fan", Some(1420.0)), c("/b", "System Fan #1", Some(880.0)), c("/p", "AIO Pump", Some(2800.0)), c("/c", "System Fan #2", Some(0.0))]
    }
    fn on(controls: Vec<Control>, driver: Driver, lang: Lang) -> Harness<'static, Page> {
        let mut s = testkit::pc();
        let a = Advanced { driver, driver_error: (driver == Driver::Blocked).then_some(1275), ring0: driver == Driver::Ok, controls, cards: vec![dh_core::sensors::lhm::Card { temp: Some(71.0), ..Default::default() }], cpu_temp: Some(62.0), ..(**s.advanced.as_ref().unwrap()).clone() };
        s.advanced = Some(Arc::new(a));
        testkit::screen_with(Page { fans: Some(Fans::default()), ..Default::default() }, lang, testkit::still(s))
    }
    #[test]
    fn says_what_is_missing() {
        testkit::wait(&mut on(vec![], Driver::Ok, Lang::Pt), "Nenhuma ventoinha para controlar");
        let mut h = on(vec![], Driver::Missing, Lang::En);
        testkit::wait(&mut h, "The driver of the fans is missing");
        h.get_by_label("Install the driver").click();
        testkit::wait(&mut h, "PawnIO 2.2.0");
        assert!(!h.state().install.running(), "not without a yes");

        let mut h = on(vec![], Driver::Blocked, Lang::Pt);
        testkit::wait(&mut h, "O driver das ventoinhas não abre");
        testkit::wait(&mut h, "(erro 1275)");
        h.get_by_label("Tentar de novo");
        h.get_by_label("Reinstalar o driver").click();
        testkit::wait(&mut h, "PawnIO 2.2.0");
        assert!(!h.state().install.running(), "not without a yes");

        let mut h = on(vec![], Driver::Unsupported, Lang::En);
        testkit::wait(&mut h, "This PC does not let DarkHub take care of the fans");
        assert!(h.query_by_label("Install the driver").is_none() && h.query_by_label("Reinstall the driver").is_none());
    }
    #[test]
    fn the_first_time_everything_that_turns_gets_a_curve() {
        for lang in [Lang::Pt, Lang::En] {
            let mut h = on(headers(), Driver::Ok, lang);
            let (switch, pump) = if lang == Lang::Pt { ("Controlar as ventoinhas", "Bomba") } else { ("Control the fans", "Pump") };
            testkit::wait(&mut h, pump);
            assert!(!h.state().fans.as_ref().unwrap().driving(), "nothing moves before the switch");
            h.get_all_by_role_and_label(egui::accesskit::Role::Switch, switch).next().unwrap().click();
            (0..5).for_each(|_| h.step());
            let p = h.state().fans.as_ref().unwrap().plan();
            assert!(p.on);
            assert_eq!(["/a", "/b", "/p", "/c"].map(|i| p.how.get(i).copied()), [Some(How::Curve(Source::Cpu, EVEN)), Some(How::Curve(Source::Both, EVEN)), Some(How::Board), None]);
        }
    }
    #[test]
    fn each_fan_has_its_own_way() {
        let mut h = on(headers()[..1].to_vec(), Driver::Ok, Lang::Pt);
        let f = h.state().fans.clone().unwrap();
        f.put(Plan { on: true, how: [("/a".to_string(), How::Curve(Source::Cpu, EVEN))].into(), ..Default::default() });
        testkit::wait(&mut h, "Agora: 62 °C, então 59%");
        h.get_by_label("Achar").click();
        (0..3).for_each(|_| h.step());
        assert_eq!(f.finding().as_deref(), Some("/a"));
        h.get_by_label("Renomear Processador").click();
        testkit::wait(&mut h, "Nome da ventoinha");
    }
    #[test]
    fn says_what_the_fan_really_does() {
        let page = |cpu: Option<f32>, gpu: Option<f32>, p: Plan| {
            let mut s = testkit::pc();
            let a = Advanced { controls: headers()[..1].to_vec(), cards: vec![dh_core::sensors::lhm::Card { temp: gpu, ..Default::default() }], cpu_temp: cpu, ..(**s.advanced.as_ref().unwrap()).clone() };
            s.advanced = Some(Arc::new(a));
            let f = Fans::default();
            f.put(Plan { on: true, ..p });
            testkit::screen_with(Page { fans: Some(f), ..Default::default() }, Lang::Pt, testkit::still(s))
        };
        let how = |h| [("/a".to_string(), h)].into();
        // a pump by its given name never goes slower than the least of a pump
        let mut h = page(Some(40.0), None, Plan { how: how(How::Curve(Source::Cpu, EVEN)), names: [("/a".to_string(), "Bomba".to_string())].into(), ..Default::default() });
        testkit::wait(&mut h, "Agora: 40 °C, então 60%");
        for x in [How::Fixed(30), How::Curve(Source::Gpu, EVEN)] {
            testkit::wait(&mut page(None, Some(40.0), Plan { how: how(x), ..Default::default() }), "A temperatura do processador não chegou");
            testkit::wait(&mut page(Some(92.0), Some(40.0), Plan { how: how(x), ..Default::default() }), "passou de 90 °C");
        }
    }
    #[test]
    fn a_helper_that_failed_can_be_tried_again() {
        let mut s = testkit::pc();
        s.advanced = None;
        let mut sensors = testkit::still(s);
        sensors.advanced = dh_core::sensors::lhm::Client::failed("0xc0000005");
        let adv = sensors.advanced.clone();
        let mut h = testkit::screen_with(Page { fans: Some(Fans::default()), ..Default::default() }, Lang::Pt, sensors);
        testkit::wait(&mut h, "0xc0000005");
        h.get_by_label("Tentar de novo").click();
        (0..3).for_each(|_| h.step());
        assert_eq!(adv.error(), None, "the button did nothing");
    }
    #[test]
    fn names_that_people_know() {
        let (t, p) = (I18n::new(Lang::Pt), Plan::default());
        let of = |n: &str| title(&t, &p, &Control { name: n.into(), ..Default::default() });
        assert_eq!(["CPU Fan", "CPU Optional Fan", "Chassis Fan #2", "System Fan #3 / Pump", "Fan #4", "Power Fan"].map(of), ["Processador", "Processador", "Gabinete 2", "Bomba 3 / Pump", "Conector 4", "Power Fan"]);
    }
    #[test]
    fn the_choice_of_the_installer_never_turns_on_without_a_curve() {
        let a = |driver, controls| Advanced { driver, ring0: driver == Driver::Ok, controls, ..Default::default() };
        let none = Plan::default;
        // not known yet, or on its way
        assert_eq!(chosen(true, None, none(), false), None);
        assert_eq!(chosen(true, Some(&a(Driver::Missing, vec![])), none(), true), None);
        // nobody is bringing it, or there is nothing to turn: off, and not asked again
        for x in [a(Driver::Missing, vec![]), a(Driver::Blocked, vec![]), a(Driver::Unsupported, vec![]), a(Driver::Ok, vec![]), a(Driver::Ok, headers()[3..].to_vec())] {
            assert_eq!(chosen(true, Some(&x), none(), false), Some(None), "{:?}", x.driver);
        }
        let p = chosen(true, Some(&a(Driver::Ok, headers())), none(), true).unwrap().unwrap();
        assert!(p.on && p.how.get("/a") == Some(&How::Curve(Source::Cpu, EVEN)) && p.how.get("/p") == Some(&How::Board));
        assert_eq!((chosen(false, None, none(), true), chosen(false, None, p.clone(), false).unwrap().unwrap().on), (Some(None), false));
    }
    #[test]
    fn a_choice_made_before_the_sensors_answered_is_kept() {
        use dh_core::Page as _;
        assert!(dh_core::settings::testing());
        let (ctx, t) = (egui::Context::default(), I18n::new(Lang::En));
        let mut p = Page { fans: Some(Fans::default()), ..Default::default() };
        p.open_tab("pawnio");
        assert!(!p.install.running(), "a page that was not started installs nothing");
        assert!(!p.choose(true, &t, &ctx));
        *p.seen.lock().unwrap() = Some(Arc::new(Advanced { driver: Driver::Ok, ring0: true, controls: headers(), ..Default::default() }));
        assert!(p.choose(true, &t, &ctx) && p.background(&t).unwrap().on);
        dh_core::settings::flush();
        assert!(dh_core::settings::load::<Plan>("fans").on);
        std::fs::remove_file(dh_core::settings::data_dir().join("fans.json")).unwrap();
    }
}
