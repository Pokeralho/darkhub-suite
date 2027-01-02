//! What works in the background, asked of somebody who has nothing of DarkHub yet: each function with what it does, what it
//! costs and its switch, and three shortcuts.
use crate::{Setup, Step};
use dh_core::choices::{self, FEATURES, Feature, Group, Preset};
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Align, Layout, Rect, RichText, Stroke, Ui, UiBuilder, pos2};

/// The bar that stays at the bottom.
const BAR: f32 = 66.0;

impl Setup {
    pub(crate) fn functions(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t.clone();
        // three columns at most
        let wide = (r.width() - 48.0).min(1260.0);
        let left = r.center().x - wide / 2.0;
        let floor = r.bottom() - BAR;
        let mut head = ui.new_child(UiBuilder::new().id_salt("head").max_rect(Rect::from_min_max(pos2(left, r.top() + 4.0), pos2(left + wide, floor))));
        head.label(RichText::new(t.tx("O que fica ligado em segundo plano", "What works in the background")).font(theme::display(24.0)).color(P.strong));
        head.label(RichText::new(t.tx("Cada uma pode ser ligada ou desligada depois, dentro do DarkHub.", "Each one can be turned on or off later, inside DarkHub.")).size(13.0).color(P.soft));
        head.add_space(4.0);
        head.horizontal(|ui| {
            let now = Preset::of(&self.on, self.eleven);
            for p in Preset::ALL {
                if ui::pick(ui, now == Some(p), p.name().of(&t)).clicked() {
                    self.on = p.on(self.eleven);
                }
            }
            ui.add_space(8.0);
            let about = now.map_or_else(|| t.tx("Do seu jeito", "Your own choice"), |p| p.about().of(&t));
            ui.add(egui::Label::new(RichText::new(about).size(12.0).color(P.muted)).wrap());
        });
        let top = head.min_rect().bottom() + 10.0;
        let mut body = ui.new_child(UiBuilder::new().id_salt("body").max_rect(Rect::from_min_max(pos2(r.left(), top), pos2(r.right(), floor))));
        let end = self.shot.as_ref().is_some_and(|s| s.0 == "functions-end");
        egui::ScrollArea::vertical().id_salt("functions").auto_shrink(false).show(&mut body, |ui| {
            ui.horizontal_top(|ui| {
                ui.add_space(left - r.left());
                ui.vertical(|ui| {
                    ui.set_width(wide);
                    for group in Group::ALL {
                        ui.push_id(group.icon(), |ui| self.group(ui, group));
                        ui.add_space(8.0);
                    }
                    if end {
                        ui.scroll_to_cursor(Some(Align::BOTTOM));
                    }
                });
            });
        });
        self.bar(ui, r, left, wide);
    }

    fn group(&mut self, ui: &mut Ui, group: Group) {
        let t = self.t.clone();
        ui.horizontal(|ui| {
            ui::glyph(ui, group.icon(), P.corona, 34.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(group.name().of(&t)).font(theme::semibold(15.0)).color(P.strong));
                ui.add(egui::Label::new(RichText::new(group.about().of(&t)).size(12.0).color(P.muted)).wrap());
            });
        });
        ui.add_space(4.0);
        let all: Vec<&Feature> = FEATURES.iter().filter(|f| f.group == group).collect();
        ui::grid(ui, 380.0, all.len(), |ui, n| self.card(ui, all[n]));
    }

    fn card(&mut self, ui: &mut Ui, f: &Feature) {
        let t = self.t.clone();
        ui::card(ui, |ui| {
            let name = f.name.of(&t);
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                // first: what was before it in the line would be drawn over
                ui::at_right(ui, |ui| {
                    if f.group == Group::Later {
                        ui::badge(ui, t.tx("configurar no DarkHub", "set up in DarkHub"), P.soft);
                        return;
                    }
                    let mut on = self.on.get(f.id).copied().unwrap_or_default();
                    let switch = ui::switch(ui, &mut on, name);
                    // reached with the Tab key below what is seen
                    if switch.gained_focus() {
                        switch.scroll_to_me(None);
                    }
                    if switch.changed() {
                        choices::flip(&mut self.on, f.id, on);
                    }
                });
                ui::glyph(ui, f.icon, P.corona, 34.0);
                ui.add(egui::Label::new(RichText::new(name).font(theme::medium(13.5)).color(P.strong)).wrap());
            });
            ui.add(egui::Label::new(RichText::new(f.what.of(&t)).size(12.5).color(P.soft)).wrap());
            ui.add(egui::Label::new(RichText::new(f.weight.text().of(&t)).size(11.5).color(P.muted)).wrap());
            if let Some(w) = f.warning {
                ui.add(egui::Label::new(RichText::new(w.of(&t)).size(12.0).color(P.warn)).wrap());
            }
            if f.id == "desk" && !self.eleven {
                ui.add(egui::Label::new(RichText::new(t.tx("No Windows 10 a área de trabalho é experimental.", "On Windows 10 the desktop is experimental.")).size(12.0).color(P.warn)).wrap());
            }
        });
    }

    /// What installs, always in sight under the list.
    fn bar(&mut self, ui: &mut Ui, r: Rect, left: f32, wide: f32) {
        let t = self.t.clone();
        let floor = r.bottom() - BAR;
        ui.painter().hline(r.x_range(), floor, Stroke::new(1.0, P.line));
        const BUTTONS: f32 = 250.0;
        let mut facts = ui.new_child(UiBuilder::new().id_salt("facts").max_rect(Rect::from_min_max(pos2(left, floor + 8.0), pos2(left + wide - BUTTONS, r.bottom()))));
        facts.spacing_mut().item_spacing.y = 2.0;
        facts.horizontal(|ui| self.start_with_windows(ui));
        facts.horizontal(|ui| {
            let size = if self.size > 0 { format!("{}  ·  ", t.bytes(self.size as f64)) } else { String::new() };
            ui.label(RichText::new(format!("{size}{}", crate::engine::folder().display())).font(theme::mono(11.0)).color(P.muted));
            ui.add_space(10.0);
            self.accepts(ui);
        });
        let at = Rect::from_min_max(pos2(left + wide - BUTTONS, floor), pos2(left + wide, r.bottom()));
        let mut buttons = ui.new_child(UiBuilder::new().id_salt("buttons").max_rect(at).layout(Layout::right_to_left(Align::Center)));
        if ui::go(&mut buttons, "Download", t.tx("Instalar", "Install"), true).clicked() {
            self.install(buttons.ctx());
        }
        if ui::button(&mut buttons, t.tx("Voltar", "Back"), true).clicked() {
            self.step = Step::Language;
        }
    }
}
