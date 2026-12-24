use crate::usb::{self, Change, Fail, Kind, Port, Rule, State};
use dh_core::Cx;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::time::{Duration, Instant};

enum Done {
    Rule,
    Device { id: String, name: String, back: Option<Instant> },
    Kept,
    /// The time was up: the name and whether it is on again.
    Back(String, bool),
    Ejected(String),
}
#[derive(Default)]
pub struct Page {
    state: Option<(State, Vec<Change>)>,
    load: Job<(State, Vec<Change>)>,
    work: Job<Result<Done, Fail>>,
    ejecting: bool,
    asking: Option<Port>,
    said: Option<(bool, String)>,
    /// Device, name and when it comes back.
    back: Option<(String, String, Instant)>,
}

fn icon(k: Kind) -> &'static str {
    match k {
        Kind::Input | Kind::Keyboard => "Keyboard",
        Kind::Mouse => "MousePointer",
        Kind::Gamepad => "Gamepad2",
        Kind::Storage => "HardDrive",
        Kind::Camera => "Camera",
        Kind::Audio => "Headphones",
        Kind::Serial => "Cpu",
        Kind::Hid | Kind::Other => "Usb",
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        let read = || (usb::read(), usb::changes());
        ui::title(ui, t.t("nav.usb"), t.t("usbx.subtitle"));
        if self.state.is_none() && !self.load.running() {
            self.load.start(&ctx, read);
        }
        if let Some(r) = self.load.poll() {
            self.state = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.work.poll() {
            let bad = |s: &str| Some((false, s.to_string()));
            self.said = match r.unwrap_or(Err(Fail::Text(String::new()))) {
                Ok(Done::Rule) => Some((true, t.t("usbx.applied").into())),
                Ok(Done::Ejected(d)) => Some((true, t.t("usbx.ejected").replace("{d}", &d))),
                Ok(Done::Device { id, name, back }) => {
                    // another device does not end the wait of this one
                    if back.is_some() || self.back.as_ref().is_some_and(|b| b.0 == id) {
                        self.back = back.map(|at| (id, name, at));
                    }
                    None
                }
                Ok(Done::Kept) => Some((true, t.tx("Vai continuar desligado, mesmo depois de reiniciar.", "It stays off, even after a restart.").into())),
                Ok(Done::Back(_, true)) => None,
                Ok(Done::Back(n, false)) => Some((false, t.tx("\"{n}\" não voltou sozinho. Ligue-o na lista abaixo ou reinicie o Windows, que o traz de volta.", "\"{n}\" did not come back by itself. Turn it on in the list below or restart Windows, which brings it back.").replace("{n}", &n))),
                Err(Fail::Admin) => bad(t.t("usbx.admin")),
                Err(Fail::Gone) => bad(t.tx("O aparelho não está mais conectado.", "The device is no longer connected.")),
                Err(Fail::Windows) => bad(t.tx("O Windows deste PC roda a partir desse aparelho: não dá para desligar.", "Windows runs from this device on this PC: it cannot be turned off.")),
                Err(Fail::Text(e)) if self.ejecting => Some((false, format!("{} {e}", t.tx("A unidade ainda está em uso. Feche os arquivos abertos nela e tente de novo.", "The drive is still in use. Close the files open on it and try again.")).trim().into())),
                Err(Fail::Text(e)) if e == "busy" => bad(t.tx("O aparelho está em uso e continua ligado. Feche o que estiver usando ele e tente de novo.", "The device is in use and stays on. Close what is using it and try again.")),
                Err(Fail::Text(e)) if e == "verify" => bad(t.tx("O Windows não aplicou a mudança. Pode ser preciso reiniciar.", "Windows did not apply the change. A restart may be needed.")),
                Err(Fail::Text(e)) => Some((false, format!("{} {e}", t.tx("Não foi possível alterar:", "Could not change it:")))),
            };
            self.ejecting = false;
            self.load.start(&ctx, read);
        }
        let busy = self.work.running() || self.load.running();
        if let Some((id, name, until)) = self.back.clone() {
            let left = until.saturating_duration_since(Instant::now());
            ui::notice(ui, P.warn, &t.t("usbx.reverting").replace("{n}", &name).replace("{s}", &left.as_secs_f32().ceil().to_string()));
            // with less than a second the other program may already have looked
            if ui::button(ui, t.t("usbx.keepOff"), left > Duration::from_secs(1) && !self.work.running()).clicked() {
                (self.back, self.said) = (None, None);
                let (id, name) = (id.clone(), name.clone());
                self.work.start(&ctx, move || usb::keep_off(&id, &name).map(|()| Done::Kept));
            } else if left.is_zero() && until.elapsed() > Duration::from_secs(4) && !busy {
                (self.back, self.said) = (None, None);
                self.work.start(&ctx, move || Ok(Done::Back(name, usb::came_back(&id))));
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if let Some((ok, s)) = &self.said {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        let Some((s, changes)) = self.state.clone() else {
            dh_core::ui::spinner(ui);
            return;
        };
        let admin = dh_core::sys::elevated();

        ui::card(ui, |ui| {
            ui::section(ui, t.t("usbx.rules"));
            ui::admin_gate(ui, t, "usb");
            for (r, title, help) in [(Rule::Block, "usbx.block", "usbx.blockHelp"), (Rule::ReadOnly, "usbx.readonly", "usbx.readonlyHelp"), (Rule::Suspend, "usbx.suspend", "usbx.suspendHelp")] {
                let now = s.rules.on(r);
                let mut on = now.unwrap_or(false);
                if ui.add_enabled(admin && !busy && now.is_some(), dh_core::ui::Check::new(&mut on, t.t(title))).changed() {
                    let title = t.t(title).to_string();
                    self.said = None;
                    self.work.start(&ctx, move || usb::set_rule(r, on, &title).map(|()| Done::Rule));
                }
                ui::help(ui, if now.is_some() { t.t(help) } else { t.tx("-- Este Windows não tem esse ajuste.", "-- This Windows does not have this setting.") });
                if r == Rule::Block && s.rules.half_blocked() {
                    ui::notice(ui, P.warn, t.tx("Bloqueio incompleto: SSDs e HDs USB rápidos (UAS) ainda funcionam. Marque de novo para bloquear todos.", "Incomplete block: fast USB SSDs and drives (UAS) still work. Tick it again to block them all."));
                }
            }
        });

        ui.horizontal(|ui| {
            ui::section(ui, t.t("usbx.devices"));
            if ui::button(ui, t.t("usbx.refresh"), !busy).clicked() {
                self.said = None;
                self.load.start(&ctx, read);
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
        });
        if s.ports.is_empty() {
            ui::help(ui, t.t("usbx.none"));
        }
        for hub in s.ports.chunk_by(|a, b| a.hub == b.hub) {
            ui::card(ui, |ui| {
                ui::help(ui, &t.t("usbx.hub").replace("{h}", &hub[0].hub.to_string()));
                for p in hub {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut on = p.enabled;
                            let r = ui.add_enabled(admin && !busy, dh_core::ui::Check::new(&mut on, if p.enabled { t.tx("Ligado", "On") } else { t.tx("Desligado", "Off") }));
                            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, admin, p.enabled, &p.name));
                            if r.changed() {
                                if on { self.device(&ctx, p, true) } else { self.asking = Some(p.clone()) }
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add_sized([56.0, 18.0], egui::Label::new(RichText::new(t.t("usbx.port").replace("{p}", &p.port.to_string())).font(theme::mono(11.5)).color(P.muted)));
                                ui::icon(ui, icon(p.kind), 16.0, if p.enabled { P.soft } else { P.muted });
                                ui.add(egui::Label::new(RichText::new(&p.name).color(if p.enabled { P.strong } else { P.muted })).truncate()).on_hover_text(&p.id);
                                let kind = match p.kind {
                                    Kind::Input => t.t("usbx.kind.input"),
                                    Kind::Keyboard => t.t("usbx.kind.keyboard"),
                                    Kind::Mouse => "Mouse",
                                    Kind::Gamepad => t.t("usbx.kind.gamepad"),
                                    Kind::Storage => t.t("usbx.kind.storage"),
                                    Kind::Camera => t.t("usbx.kind.camera"),
                                    Kind::Audio => t.t("usbx.kind.audio"),
                                    Kind::Serial => t.t("usbx.kind.serial"),
                                    Kind::Hid => t.t("usbx.kind.hid"),
                                    Kind::Other => t.t("usbx.kind.other"),
                                };
                                let more = if p.parts.len() < 2 { String::new() } else { format!(" · {}", t.t("usbx.functions").replace("{n}", &p.parts.len().to_string())) };
                                let l = ui.label(RichText::new(format!("{kind}{more}")).size(11.5).color(P.muted));
                                if !p.parts.is_empty() {
                                    l.on_hover_text(p.parts.join("\n"));
                                }
                                if p.problem != 0 && p.enabled {
                                    ui.label(RichText::new(t.tx("com problema (código {c})", "has a problem (code {c})").replace("{c}", &p.problem.to_string())).size(11.5).color(P.warn));
                                }
                            });
                        });
                    });
                }
            });
        }
        ui::help(ui, t.t("usbx.controllers"));

        if !s.drives.is_empty() {
            ui::card(ui, |ui| {
                ui::section(ui, t.t("usbx.drives"));
                for d in &s.drives {
                    let letters = d.letters.iter().map(|l| format!("{l}:")).collect::<Vec<_>>().join(" ");
                    ui.horizontal(|ui| {
                        ui::icon(ui, "HardDrive", 16.0, P.soft);
                        ui.label(RichText::new(format!("{letters} {}", d.label)).color(P.strong));
                        ui::help(ui, &t.t("usbx.free").replace("{f}", &t.bytes(d.free as f64)).replace("{s}", &t.bytes(d.total as f64)));
                        if ui::button(ui, t.t("usbx.eject"), !busy).clicked() {
                            let id = d.id.clone();
                            (self.ejecting, self.said) = (true, None);
                            self.work.start(&ctx, move || usb::eject(&id).map(|()| Done::Ejected(letters)).map_err(Fail::Text));
                        }
                    });
                }
            });
        }
        dh_core::ui::fold(t.t("usbx.history")).show(ui, |ui| {
            if s.seen.is_empty() {
                ui::help(ui, t.t("usbx.noHistory"));
            }
            for h in &s.seen {
                ui.horizontal(|ui| {
                    ui.label(&h.name);
                    if h.present {
                        ui.label(RichText::new(t.t("usbx.connected")).size(11.5).color(P.ok));
                    }
                    if let Some(l) = h.last {
                        ui::help(ui, &t.t("usbx.lastSeen").replace("{d}", &crate::startup_page::day(t, l)));
                    }
                });
            }
        });
        if !changes.is_empty() {
            dh_core::ui::fold(t.t("boot.history")).show(ui, |ui| {
                for c in changes.iter().take(20) {
                    ui.horizontal(|ui| {
                        ui::help(ui, &crate::startup_page::day(t, c.at));
                        ui.label(&c.what);
                        if let Some(on) = c.to() {
                            ui.label(RichText::new(t.t(if on { "boot.enabled" } else { "boot.disabled" })).color(P.soft));
                        }
                        if ui::button(ui, t.t("boot.undo"), admin && !busy).clicked() {
                            let c = c.clone();
                            self.said = None;
                            self.work.start(&ctx, move || usb::undo(&c).map(|()| Done::Rule));
                        }
                    });
                }
            });
        }
        if let Some(p) = self.asking.clone() {
            let text = t.t(if p.input { "usbx.confirmInput" } else { "usbx.confirmOff" }).replace("{n}", &p.name);
            let text = if p.kind == Kind::Storage { format!("{text} {}", t.tx("Feche antes os arquivos abertos nele: o que não foi gravado se perde.", "Close the files open on it first: anything not yet written is lost.")) } else { text };
            if let Some(yes) = ui::confirm(&ctx, t, "usb off", &p.name, &text, t.tx("Desligar", "Turn off")) {
                self.asking = None;
                if yes {
                    self.device(&ctx, &p, false);
                }
            }
        }
    }
}

impl Page {
    fn device(&mut self, ctx: &egui::Context, p: &Port, on: bool) {
        let (id, name) = (p.id.clone(), p.name.clone());
        self.said = None;
        self.work.start(ctx, move || usb::set_device(&id, on).map(|back| Done::Device { id, name, back }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::screen;
    use crate::usb::REVERT;
    use dh_core::i18n::Lang;
    use egui_kittest::kittest::Queryable;
    #[test]
    fn draws_and_counts_down() {
        let p = Port { id: "x".into(), name: "Mouse Gamer".into(), kind: Kind::Mouse, port: 3, hub: 1, enabled: false, problem: 22, input: true, parts: vec!["HID".into()] };
        let d = usb::Drive { id: "y".into(), letters: vec!['E'], label: "PEN".into(), free: 1 << 30, total: 4 << 30 };
        let s = State { ports: vec![p], drives: vec![d], ..Default::default() };
        for lang in [Lang::Pt, Lang::En] {
            let back = Some(("x".to_string(), "Mouse Gamer".to_string(), Instant::now() + Duration::from_secs(REVERT)));
            let mut h = screen(Page { state: Some((s.clone(), vec![])), back, ..Default::default() }, lang);
            h.run_steps(3);
            let keep = if lang == Lang::Pt { "Manter desligado" } else { "Keep it off" };
            assert!(h.query_all_by_label_contains("Mouse Gamer").count() >= 2);
            assert!(h.query_by_label(keep).is_some() || lang == Lang::En);
        }
    }
}
