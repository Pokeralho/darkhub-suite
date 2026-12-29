//! What DarkHub does, one tool at a time, while an installer copies the files.
use crate::i18n::I18n;
use crate::theme::{self, P};
use crate::{guide, motion, nav, ui};
use eframe::egui::{self, FontId, Id, Rect, Role, Sense, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};

#[derive(Default)]
pub struct Tour {
    card: usize,
    /// When the card on screen came, by the clock of the window.
    since: f64,
}
impl Tour {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, r: Rect, y: f32) {
        let all: Vec<_> = guide::tools().collect();
        let wide = (r.width() - 64.0).min(820.0);
        let card = Rect::from_min_size(pos2(r.center().x - wide / 2.0, y), vec2(wide, 156.0f32.min(r.bottom() - y - 40.0)));
        let now = ui.input(|i| i.time);
        // the pointer stays here after the click on the button: only one that moves is of somebody who reads
        let over = ui.rect_contains_pointer(card) && ui.input(|i| i.pointer.is_moving());
        if self.since == 0.0 || over {
            self.since = now; // it waits for who is reading
        }
        let mut step = 0;
        if now - self.since > 7.0 {
            step = 1;
        }
        ui.painter().add(ui::plate(card, P.card, P.line));
        for (icon, name, x, by) in [("ArrowLeft", t.tx("Ferramenta anterior", "Previous tool"), card.left() + 12.0, all.len() - 1), ("ArrowRight", t.tx("Próxima ferramenta", "Next tool"), card.right() - 42.0, 1)] {
            let mut side = ui.new_child(UiBuilder::new().id_salt(icon).max_rect(Rect::from_min_size(pos2(x, card.center().y - 14.0), vec2(30.0, 28.0))));
            if ui::icon_button(&mut side, icon, name).clicked() {
                step = by;
            }
        }
        if step > 0 {
            self.card = (self.card + step) % all.len();
            self.since = now;
        }
        let x = all[self.card];
        let (Some(item), Some(section)) = (nav::find(x.id), nav::section(x.id)) else { return };
        ui::glow(ui, card.shrink(1.0), card.left_center() + vec2(100.0, 0.0), 260.0, section.tint(), 0.10);
        let e = motion::enter(ui.ctx(), Id::unique(("tour", self.card)), motion::SLOW);
        motion::arriving(ui, e, 6.0, |ui| {
            let g = Rect::from_center_size(pos2(card.left() + 100.0, card.center().y), Vec2::splat(76.0));
            ui::glyph_at(ui, item.icon, section.tint(), g, 0.0);
            let (left, right) = (g.right() + 24.0, card.right() - 58.0);
            let text = ui::text_in(ui, x.what.of(t), FontId::proportional(13.5), P.soft, right - left, 4);
            let name = ui::text_in(ui, nav::name(t, x.id), theme::display(20.0), P.strong, right - left, 1);
            let mut y = card.center().y - (name.size().y + text.size().y + 24.0) / 2.0;
            ui.painter().text(pos2(left, y), egui::Align2::LEFT_TOP, section.name(t), theme::medium(11.5), P.muted);
            ui.painter().text(pos2(right, y), egui::Align2::RIGHT_TOP, format!("{} / {}", self.card + 1, all.len()), theme::mono(10.5), P.muted);
            y += 17.0;
            let at = pos2(left, y + name.size().y + 5.0);
            ui.interact(Rect::from_min_size(at, text.size()), Id::unique("tour-text"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {}", nav::name(t, x.id), x.what.of(t))));
            ui.painter().galley(pos2(left, y), name, P.strong);
            ui.painter().galley(at, text, P.soft);
        });
    }
}
