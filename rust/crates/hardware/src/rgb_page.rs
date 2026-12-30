//! Iluminação: one colour for the whole PC or each part with its own. The conversation is in `rgb.rs`.
use crate::fps_page::small;
use crate::rgb::{self, BREATHE, Device, Effect, Look, RAINBOW, Saved, Step, Talk};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, motion, nav};
use eframe::egui::{self, Color32, DragValue, Label, RichText, Role, Sense, Slider, Stroke, Ui, WidgetInfo, vec2};
use std::time::Duration;

const COLOURS: [([u8; 3], &str, &str); 9] = [
    ([255, 30, 45], "Vermelho", "Red"),
    ([255, 110, 0], "Laranja", "Orange"),
    ([255, 200, 0], "Amarelo", "Yellow"),
    ([0, 255, 70], "Verde", "Green"),
    ([0, 220, 255], "Ciano", "Cyan"),
    ([20, 70, 255], "Azul", "Blue"),
    ([140, 40, 255], "Roxo", "Purple"),
    ([255, 40, 160], "Rosa", "Pink"),
    ([255, 255, 255], "Branco", "White"),
];

#[derive(Default)]
pub struct Page {
    talk: Option<Talk>,
    saved: Option<Saved>,
    /// What the buttons of "all" show. `None`: nobody pressed them yet, and they show the first part.
    all: Option<Look>,
    install: Job<Result<(), String>>,
    removing: Job<Result<(), String>>,
    stuck: Option<String>,
    failed: Option<String>,
    ask: bool,
    /// Whether the OpenRGB in use is the one that DarkHub downloaded.
    ours: bool,
    /// Sizes of headers while they are being written: part, zone, LEDs.
    size: Option<(usize, usize, u32)>,
}

fn icon(kind: u32) -> &'static str {
    match kind {
        0 => "Board",
        1 => "MemoryStick",
        2 => "Gpu",
        3 => "Fan",
        5 | 18 => "Keyboard",
        6 => "Mouse",
        8 | 9 => "Headphones",
        _ => "Lightbulb",
    }
}
/// The names that most makers use; the others stay as they are.
fn effect<'a>(t: &'a I18n, name: &'a str) -> &'a str {
    const L: [(&str, &str); 12] = [("Breathing", "Respirando"), ("Rainbow", "Arco-íris"), ("Rainbow Wave", "Onda arco-íris"), ("Spectrum Cycle", "Ciclo de cores"), ("Color Cycle", "Ciclo de cores"), ("Flashing", "Piscando"), ("Strobe", "Estrobo"), ("Wave", "Onda"), ("Chase", "Perseguição"), ("Random", "Aleatório"), ("Reactive", "Reativo"), ("Ripple", "Ondulação")];
    L.iter().find(|x| x.0.eq_ignore_ascii_case(name)).map_or(name, |x| t.tx(x.1, name))
}
fn plain(name: &str) -> bool {
    ["Off", "Static", "Direct"].iter().any(|n| name.eq_ignore_ascii_case(n))
}
/// The look of the first part that has one, with the names that the buttons of "all" use.
fn first(s: &Saved, l: &[Device]) -> Look {
    let Some((d, x)) = l.iter().find_map(|d| Some((d, s.looks.get(&d.key)?))) else { return Look::default() };
    let effect = match &x.effect {
        Effect::Named(n) => [&BREATHE[..], &RAINBOW[..]].into_iter().find(|w| rgb::common(d, w).as_ref() == Some(n)).map_or(Effect::Still, |w| Effect::Named(w[0].into())),
        e => e.clone(),
    };
    Look { effect, ..x.clone() }
}
/// A colour out of the ready ones or any other. `known`: it is really there, and is marked. True: one was pressed, maybe the same.
fn colours(ui: &mut Ui, t: &I18n, c: &mut [u8; 3], known: bool) -> bool {
    let mut pressed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (rgb, pt, en) in COLOURS {
            let (name, on) = (t.tx(pt, en), known && *c == rgb);
            let (at, r) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), on, name));
            ui.painter().circle_filled(at.center(), 10.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
            if on || r.hovered() || r.has_focus() {
                ui.painter().circle_stroke(at.center(), 13.0, Stroke::new(1.5, if on { P.strong } else { P.muted }));
            }
            if r.on_hover_text(name).clicked() {
                *c = rgb;
                pressed = true;
            }
        }
        let l = ui.label(RichText::new(t.tx("Outra cor", "Another colour")).size(12.5).color(P.muted));
        ui.color_edit_button_srgb(c).labelled_by(l.id);
    });
    pressed
}
fn percent(ui: &mut Ui, name: &str, whose: &str, v: &mut u8) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(70.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(70.0);
            ui.label(RichText::new(name).size(12.5).color(P.muted));
        });
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(80.0, 260.0);
        ui.name_inputs(&format!("{name}: {whose}"), |ui| ui.add(Slider::new(v, 0..=100).suffix("%")));
    });
}

impl Page {
    fn blank(&mut self, ui: &mut Ui, cx: &mut Cx, step: Step, error: Option<&str>, none: bool) -> bool {
        let t = cx.t;
        if self.install.running() {
            ui::empty(ui, "Lightbulb", t.tx("Instalando o OpenRGB", "Installing OpenRGB"), t.tx("Leva até um minuto. A página continua sozinha.", "It takes up to a minute. The page goes on by itself."), |ui| _ = ui::spinner(ui));
            return true;
        }
        if step == Step::Missing {
            if let Some(e) = &self.failed {
                ui::notice(ui, P.bad, &t.tx("O OpenRGB não foi instalado: {e}", "OpenRGB was not installed: {e}").replace("{e}", e));
            }
            ui::empty(ui, "Lightbulb", t.tx("As luzes do PC em um lugar só", "The lights of the PC in one place"), t.tx("Quem conversa com as peças de cada marca é o OpenRGB, um programa gratuito e aberto. O DarkHub instala, usa escondido e fecha quando você sai daqui: nada fica pesando.", "The one that talks to the parts of every maker is OpenRGB, a free and open program. DarkHub installs it, uses it hidden and closes it when you leave: nothing stays behind using the PC."), |ui| if ui::go(ui, "Download", t.tx("Instalar o OpenRGB", "Install OpenRGB"), true).clicked() {
                self.ask = true;
            });
            return true;
        }
        if let Some(e) = error {
            // it starts and ends at once without the libraries of Visual C++
            let bare = !std::path::Path::new(r"C:\Windows\System32\msvcp140.dll").is_file();
            let text = if bare { t.tx("Falta o Visual C++ da Microsoft neste PC. Ele está em Instalar programas.", "Visual C++ from Microsoft is missing on this PC. It is in Install programs.") } else { e };
            ui::empty(ui, "Lightbulb", t.tx("O OpenRGB não respondeu", "OpenRGB did not answer"), text, |ui| {
                if bare && ui::go(ui, "Package", t.tx("Abrir Instalar programas", "Open Install programs"), true).clicked() {
                    nav::go_to(cx, "setuphub", "");
                }
                if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    self.talk = None;
                }
            });
            return true;
        }
        if none {
            if step != Step::Ready {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui::help(ui, t.tx("Procurando as peças com luz. A primeira vez leva alguns segundos.", "Looking for the parts with lights. The first time takes a few seconds."));
                });
                return true;
            }
            ui::empty(ui, "Lightbulb", t.tx("Nenhuma peça com luz foi achada", "No part with lights was found"), t.tx("Ou nada neste PC tem RGB controlável, ou outro programa está usando as luzes: feche o Armoury Crate, o iCUE, o MSI Center ou o RGB Fusion e procure de novo. Fitas de quatro pinos ligadas só na fonte não obedecem a ninguém.", "Either nothing on this PC has RGB that can be controlled, or another program is using the lights: close Armoury Crate, iCUE, MSI Center or RGB Fusion and look again. Strips plugged only into the power supply obey nobody."), |ui| if ui::act(ui, "RefreshCw", t.tx("Procurar de novo", "Look again"), true).clicked() {
                self.again();
            });
            return true;
        }
        false
    }
    fn again(&self) {
        if let Some(k) = &self.talk {
            k.again();
        }
    }

    fn whole(&mut self, ui: &mut Ui, t: &I18n, s: &mut Saved, l: &[Device], looking: bool) {
        let all = self.all.clone().unwrap_or_else(|| first(s, l));
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::glyph(ui, "Lightbulb", Color32::from_rgb(all.colour[0], all.colour[1], all.colour[2]), 34.0);
                ui::at_right(ui, |ui| {
                    if looking {
                        ui::spinner(ui);
                    } else if ui::act(ui, "RefreshCw", t.tx("Procurar de novo", "Look again"), true).clicked() {
                        self.again();
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add(Label::new(RichText::new(t.tx("O PC inteiro", "The whole PC")).font(theme::medium(14.0)).color(P.strong)).truncate());
                        small(ui, &if l.len() == 1 { t.tx("1 peça com luz", "1 part with lights").into() } else { t.tx("{n} peças com luz", "{n} parts with lights").replace("{n}", &l.len().to_string()) }, P.soft);
                    });
                });
            });
            ui.add_space(6.0);
            // the effect of each part is another name: here it is only which button was pressed
            let mut pressed = false;
            let mut look = all.clone();
            ui.horizontal_wrapped(|ui| {
                let now = match &look.effect { Effect::Still => 0, Effect::Off => 3, Effect::Named(n) => if n == BREATHE[0] { 1 } else { 2 } };
                for (i, words) in [["Cor parada", "Still colour"], ["Respirando", "Breathing"], ["Arco-íris", "Rainbow"], ["Apagado", "Off"]].into_iter().enumerate() {
                    if ui::pick(ui, now == i, t.tx(words[0], words[1])).clicked() {
                        look.effect = [Effect::Still, Effect::Named(BREATHE[0].into()), Effect::Named(RAINBOW[0].into()), Effect::Off][i].clone();
                        pressed = true;
                    }
                }
            });
            if look.effect != Effect::Off {
                if look.effect != Effect::Named(RAINBOW[0].into()) {
                    pressed |= colours(ui, t, &mut look.colour, self.all.is_some() || l.iter().any(|d| s.looks.contains_key(&d.key)));
                }
                percent(ui, t.tx("Brilho", "Brightness"), t.tx("O PC inteiro", "The whole PC"), &mut look.bright);
            }
            if look != all || pressed {
                let dimmer = !pressed && look == Look { bright: look.bright, ..all };
                for d in l {
                    // only the brightness: each part stays with its colour and its effect
                    if dimmer && let Some(x) = s.looks.get(&d.key).cloned() {
                        self.put(s, d, Look { bright: look.bright, ..x });
                        continue;
                    }
                    let mut x = Look { speed: s.looks.get(&d.key).map_or(50, |l| l.speed), ..look.clone() };
                    if let Effect::Named(n) = &look.effect {
                        // a part without this effect stays in the colour
                        x.effect = rgb::common(d, if n == BREATHE[0] { &BREATHE } else { &RAINBOW }).map_or(Effect::Still, Effect::Named);
                    }
                    self.put(s, d, x);
                }
                self.all = Some(look);
            }
        });
    }
    fn put(&self, s: &mut Saved, d: &Device, l: Look) {
        if let Some(k) = &self.talk {
            k.look(&d.key, &l);
        }
        s.looks.insert(d.key.clone(), l);
    }

    fn part(&mut self, ui: &mut Ui, t: &I18n, s: &mut Saved, i: usize, d: &Device) {
        ui::card(ui, |ui| ui.push_id(&d.key, |ui| {
            let was = s.looks.get(&d.key).cloned();
            let mut l = was.clone().unwrap_or_else(|| Look { effect: d.modes.get(d.active).filter(|m| !plain(&m.name)).map_or(Effect::Still, |m| Effect::Named(m.name.clone())), ..Default::default() });
            ui.horizontal(|ui| {
                ui::glyph(ui, icon(d.kind), if was.is_some() && l.effect != Effect::Off { Color32::from_rgb(l.colour[0], l.colour[1], l.colour[2]) } else { P.muted }, 34.0);
                ui.vertical(|ui| {
                    ui.add(Label::new(RichText::new(&d.key).font(theme::medium(14.0)).color(P.strong)).truncate());
                    small(ui, &format!("{}{} LEDs", if d.vendor.is_empty() || d.name.starts_with(&d.vendor) { String::new() } else { format!("{}   ", d.vendor) }, d.leds), P.soft);
                });
            });
            ui.add_space(4.0);
            let (before, mut pressed) = (l.clone(), false);
            let name = match &l.effect {
                Effect::Still => t.tx("Cor parada", "Still colour"),
                Effect::Off => t.tx("Apagado", "Off"),
                Effect::Named(n) => effect(t, n),
            }.to_string();
            ui.horizontal(|ui| {
                let label = ui.label(RichText::new(t.tx("Efeito", "Effect")).size(12.5).color(P.muted));
                egui::ComboBox::from_id_salt("effect").selected_text(name).width(180.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut l.effect, Effect::Still, t.tx("Cor parada", "Still colour"));
                    ui.selectable_value(&mut l.effect, Effect::Off, t.tx("Apagado", "Off"));
                    // as the maker calls them
                    for m in d.modes.iter().filter(|m| !plain(&m.name)) {
                        ui.selectable_value(&mut l.effect, Effect::Named(m.name.clone()), effect(t, &m.name));
                    }
                }).response.labelled_by(label.id);
            });
            let mode = match &l.effect { Effect::Named(n) => d.modes.iter().find(|m| m.name == *n), _ => None };
            if l.effect == Effect::Still || mode.is_some_and(rgb::Mode::has_colour) {
                pressed = colours(ui, t, &mut l.colour, was.is_some());
            }
            if l.effect == Effect::Still || mode.is_some_and(|m| m.has_bright() || m.has_colour()) {
                percent(ui, t.tx("Brilho", "Brightness"), &d.key, &mut l.bright);
            }
            if mode.is_some_and(rgb::Mode::has_speed) {
                percent(ui, t.tx("Velocidade", "Speed"), &d.key, &mut l.speed);
            }
            if l != before || pressed {
                self.put(s, d, l);
            }
            for (n, z) in d.zones.iter().enumerate().filter(|(_, z)| z.open()) {
                self.header(ui, t, &d.key, (i, n), z, s.looks.get(&d.key));
            }
        }));
    }
    /// A header of the motherboard does not know what is plugged into it.
    fn header(&mut self, ui: &mut Ui, t: &I18n, part: &str, at: (usize, usize), z: &rgb::Zone, look: Option<&Look>) {
        let mut n = self.size.filter(|s| (s.0, s.1) == at).map_or(z.leds, |s| s.2);
        ui.horizontal(|ui| {
            ui.add(Label::new(RichText::new(&z.name).size(12.5).color(P.soft)).truncate());
            let r = ui.add(DragValue::new(&mut n).range(z.least..=z.most).suffix(" LEDs"));
            crate::name(&r, Role::SpinButton, &t.tx("LEDs em {n}", "LEDs on {n}").replace("{n}", &z.name));
            if r.changed() {
                self.size = Some((at.0, at.1, n));
            }
            // not at each step of the mouse: the board is set up again
            if (r.drag_stopped() || r.lost_focus() || !r.dragged() && !r.has_focus()) && self.size.is_some_and(|s| (s.0, s.1) == at) {
                if n != z.leds && let Some(k) = &self.talk {
                    k.size(part, at.1, n);
                    // the new LEDs are dark until somebody says a colour
                    if let Some(l) = look {
                        k.look(part, l);
                    }
                }
                self.size = None;
            }
        });
        if z.leds == 0 {
            small(ui, t.tx("Com zero ele fica apagado. Diga quantos LEDs tem o que está ligado aqui: some os das ventoinhas (8 a 20 cada) ou os da fita.", "At zero it stays dark. Say how many LEDs has what is plugged in here: add up those of the fans (8 to 20 each) or of the strip."), P.warn);
        }
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if let Some(r) = self.install.poll() {
            self.failed = r.unwrap_or_else(|()| Err("--".into())).err();
            self.talk = None;
        }
        if let Some(r) = self.removing.poll() {
            self.stuck = r.unwrap_or_else(|()| Err("--".into())).err();
            self.talk = None;
        }
        // it closed while nobody was looking
        if self.talk.as_ref().map(Talk::state).is_some_and(|s| s.step == Step::Rest && s.error.is_none()) {
            self.talk = None;
        }
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_secs(20));
        if self.removing.running() {
            ui::head(ui, t, |_| {});
            ui::empty(ui, "Lightbulb", t.tx("Removendo o OpenRGB", "Removing OpenRGB"), t.tx("As luzes ficam como estão.", "The lights stay as they are."), |ui| _ = ui::spinner(ui));
            return;
        }
        if self.talk.is_none() {
            self.ours = rgb::ours().is_some();
        }
        let state = self.talk.get_or_insert_with(|| Talk::start(move || ctx.request_repaint_of(egui::ViewportId::ROOT))).state();
        ui::head(ui, t, |_| {});
        if let Some(e) = &self.stuck {
            ui::notice(ui, P.bad, &t.tx("O OpenRGB não foi removido: {e}", "OpenRGB was not removed: {e}").replace("{e}", e));
        }
        if !self.blank(ui, cx, state.step, state.error.as_deref(), state.devices.is_empty()) {
            let was = self.saved.get_or_insert_with(rgb::load).clone();
            let mut s = was.clone();
            motion::staged(ui, |ui| {
                self.whole(ui, t, &mut s, &state.devices, state.step != Step::Ready);
                ui::grid(ui, 380.0, state.devices.len(), |ui, i| self.part(ui, t, &mut s, i, &state.devices[i]));
                ui::card(ui, |ui| {
                    let name = t.tx("Repor ao abrir o DarkHub", "Put back when DarkHub opens");
                    ui::setting(ui, "Power", name, t.tx("Muitas peças esquecem a cor quando o PC desliga. O OpenRGB abre, põe as suas cores e fecha.", "Many parts forget the colour when the PC turns off. OpenRGB opens, puts your colours and closes."), |ui| ui::switch(ui, &mut s.at_start, name));
                    if self.ours {
                        let name = t.tx("Remover o OpenRGB", "Remove OpenRGB");
                        ui::setting(ui, "Trash2", name, t.tx("Apaga o que o DarkHub baixou. As luzes ficam como estão.", "Deletes what DarkHub downloaded. The lights stay as they are."), |ui| if ui::act(ui, "Trash2", t.tx("Remover", "Remove"), true).clicked() {
                            // it closes with this, and the removal waits for it
                            self.talk = None;
                            s.at_start = false;
                            self.removing.start(ui.ctx(), rgb::remove);
                        });
                    }
                });
                small(ui, t.tx("Use um programa de luzes por vez: Armoury Crate, iCUE, MSI Center e RGB Fusion abertos brigam pela cor.", "Use one program of lights at a time: Armoury Crate, iCUE, MSI Center and RGB Fusion fight for the colour when open."), P.muted);
            });
            if s != was {
                rgb::save(&s);
                self.saved = Some(s);
            }
        }
        if self.ask {
            let text = t.tx("O DarkHub baixa o OpenRGB 1.1 da página do autor no GitHub, confere o arquivo e guarda em uma pasta só dele. Nenhum serviço fica no Windows, e você pode remover quando quiser.\n\nEle é feito pela comunidade, sem os fabricantes. Em modelos raros uma peça pode não acender direito até o PC ser desligado da tomada.", "DarkHub downloads OpenRGB 1.1 from the page of its author on GitHub, checks the file and keeps it in a folder of its own. No service stays in Windows, and you can remove it whenever you want.\n\nIt is made by the community, without the makers. On rare models a part may not light up properly until the PC is unplugged.");
            if let Some(yes) = ui::confirm(ui.ctx(), t, "openrgb", t.tx("Instalar o OpenRGB?", "Install OpenRGB?"), text, t.tx("Instalar", "Install")) {
                self.ask = false;
                if yes {
                    self.failed = None;
                    self.install.start(ui.ctx(), || {
                        let _busy = dh_core::proc::Busy::new("instalando o OpenRGB", "installing OpenRGB");
                        rgb::install(&Default::default())
                    });
                }
            }
        }
    }
    fn start(&mut self, _: &egui::Context) {
        rgb::restore();
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.size = None;
        // the person may be going to install it, or to open it
        if self.talk.as_ref().map(Talk::state).is_some_and(|s| s.step == Step::Missing || s.error.is_some()) {
            self.talk = None;
        }
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.talk = None;
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::rgb::State;
    use crate::testkit;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    fn on(state: State, lang: Lang) -> Harness<'static, Page> {
        testkit::screen_with(Page { talk: Some(Talk::still(state)), saved: Some(Saved::default()), ..Default::default() }, lang, testkit::still(testkit::pc()))
    }
    #[test]
    fn asks_before_it_installs() {
        let mut h = on(State { step: Step::Missing, ..Default::default() }, Lang::Pt);
        h.get_by_label("Instalar o OpenRGB").click();
        testkit::wait(&mut h, "Instalar o OpenRGB?");
        assert!(!h.state().install.running());
        testkit::wait(&mut on(State { step: Step::Ready, ..Default::default() }, Lang::En), "No part with lights was found");
        testkit::wait(&mut on(State { step: Step::Looking, ..Default::default() }, Lang::En), "Looking for the parts");
    }
    fn ready(saved: Saved) -> Harness<'static, Page> {
        let mut h = on(State { step: Step::Ready, devices: rgb::tests::parts(), error: None }, Lang::Pt);
        h.state_mut().saved = Some(saved);
        testkit::wait(&mut h, "3 peças com luz");
        h
    }
    fn looks(h: &Harness<'static, Page>) -> std::collections::BTreeMap<String, Look> {
        h.state().saved.clone().unwrap().looks
    }
    /// The page opens with red in hand, and nothing of the PC is red yet.
    #[test]
    fn the_colour_that_is_marked_can_be_chosen() {
        let mut h = ready(Saved::default());
        h.get_all_by_label("Vermelho").next().unwrap().click();
        (0..3).for_each(|_| h.step());
        assert_eq!(looks(&h).len(), 3, "the button did nothing");
        let mut h = ready(Saved::default());
        h.get_all_by_label("Vermelho").nth(1).unwrap().click();
        (0..3).for_each(|_| h.step());
        assert_eq!(looks(&h).keys().collect::<Vec<_>>(), ["Paper B550"]);
    }
    #[test]
    fn no_colour_is_marked_before_one_is_known() {
        use egui_kittest::kittest::NodeT;
        let marked = |s| ready(s).get_all_by_label("Vermelho").map(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)).collect::<Vec<_>>();
        assert_eq!(marked(Saved::default()), [false; 4], "nobody knows the colour of these parts");
        assert_eq!(marked(Saved { looks: [("Paper RAM".to_string(), Look::default())].into(), ..Default::default() }), [true, false, true, false]);
    }
    /// DarkHub was opened again, over the colours of yesterday.
    #[test]
    fn the_brightness_of_all_keeps_the_colour_of_each() {
        let look = |colour, effect| Look { colour, effect, ..Default::default() };
        let blue = look([20, 70, 255], Effect::Named("Breathing".into()));
        let mut h = ready(Saved { looks: [("Paper B550".to_string(), blue.clone()), ("Paper RAM".to_string(), look([0, 255, 70], Effect::Still))].into(), ..Default::default() });
        h.get_by_label("Brilho: O PC inteiro").focus();
        h.step();
        h.key_press(egui::Key::ArrowDown);
        (0..3).for_each(|_| h.step());
        let l = looks(&h);
        assert_eq!((l["Paper B550"].colour, l["Paper RAM"].colour, l["Paper RAM #2"].colour), ([20, 70, 255], [0, 255, 70], [20, 70, 255]), "it painted the PC");
        assert!(l.values().all(|l| l.bright < 100) && l["Paper B550"].effect == blue.effect);
    }
    /// The person installed or opened OpenRGB and came back.
    #[test]
    fn what_was_missing_is_looked_for_again() {
        for s in [State { step: Step::Missing, ..Default::default() }, State { error: Some("10061".into()), ..Default::default() }] {
            let mut h = on(s, Lang::Pt);
            h.step();
            let (t, sensors) = (I18n::new(Lang::Pt), testkit::still(testkit::pc()));
            dh_core::Page::hidden(h.state_mut(), &mut Cx { t: &t, sensors: &sensors, go: &mut None });
            assert!(h.state().talk.is_none());
        }
    }
    #[test]
    fn a_header_that_got_its_size_lights_up() {
        let (port, heard) = rgb::tests::server(5);
        let mut h = ready(Saved { looks: [("Paper B550".to_string(), Look { colour: [1, 2, 3], ..Default::default() })].into(), ..Default::default() });
        h.state_mut().talk = Some(Talk::with(port, None, || {}));
        testkit::wait(&mut h, "3 peças com luz");
        for _ in 0..200 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
            if h.state().talk.as_ref().unwrap().state().step == Step::Ready { break }
        }
        h.state_mut().size = Some((0, 0, 60));
        for _ in 0..100 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        let l: Vec<u32> = heard.lock().unwrap().iter().map(|h| h.1).filter(|n| *n >= 1000).collect();
        assert_eq!(l, [1000, 1101], "the size, and then the colour that this part has");
    }
    #[test]
    fn one_colour_for_the_whole_pc() {
        let mut h = on(State { step: Step::Ready, devices: rgb::tests::parts(), error: None }, Lang::Pt);
        testkit::wait(&mut h, "3 peças com luz");
        testkit::wait(&mut h, "Com zero ele fica apagado");
        h.get_all_by_label("Azul").next().unwrap().click();
        (0..3).for_each(|_| h.step());
        let looks = h.state().saved.clone().unwrap().looks;
        assert_eq!((looks.len(), looks["Paper RAM #2"].colour, &looks["Paper B550"].effect), (3, [20, 70, 255], &Effect::Still));
        h.get_by_label("Respirando").click();
        (0..3).for_each(|_| h.step());
        let looks = h.state().saved.clone().unwrap().looks;
        assert_eq!((&looks["Paper B550"].effect, &looks["Paper RAM"].effect), (&Effect::Named("Breathing".into()), &Effect::Still), "a part without it keeps the colour");
        h.get_by_label("Apagado").click();
        (0..3).for_each(|_| h.step());
        assert!(h.state().saved.clone().unwrap().looks.values().all(|l| l.effect == Effect::Off));
    }
}
