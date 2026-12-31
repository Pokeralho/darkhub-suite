//! The first opening. It begins with the picture that the installer ends with, in the same place, and becomes DarkHub.
use dh_core::theme::P;
use dh_core::{eclipse, guide, i18n::I18n, motion, nav, ui};
use eframe::egui::{self, Id, Rect, Ui, UiBuilder, pos2, vec2};

pub enum Go {
    Home,
    /// The guide, on this section or on all of it.
    Guide(&'static str),
}

pub fn show(ui: &mut Ui, t: &I18n) -> Option<Go> {
    let r = ui.available_rect_before_wrap();
    let (_, y) = eclipse::stage(ui, r, 0.0, 1.0, 1.0);
    let mut go = None;
    let e = motion::enter(ui.ctx(), Id::unique("welcome"), 0.45);
    motion::arriving(ui, e, 14.0, |ui| {
        let n = guide::tools().count().to_string();
        let y = eclipse::words(ui, r, y, t.tx("Bem-vindo ao DarkHub", "Welcome to DarkHub"), &t.tx("São {n} ferramentas para o seu PC. O Guia explica cada função e abre a que você quiser.", "There are {n} tools for your PC. The Guide explains each function and opens the one you want.").replace("{n}", &n));
        let wide = (r.width() - 24.0).min(1260.0); // the six areas in one line, from 1280 on
        let mut y = y + 26.0;
        // a short window keeps what matters: the two ways out
        if r.bottom() - y > 190.0 {
            let mut inside = ui.new_child(UiBuilder::new().id_salt("areas").max_rect(Rect::from_min_size(pos2(r.center().x - wide / 2.0, y), vec2(wide, 92.0))));
            let l: Vec<_> = nav::SECTIONS.iter().filter(|s| s.items.len() > 1 && s.id != "overview").collect();
            // on one line with their gaps, or none: half of them would look like all
            if wide >= l.len() as f32 * 210.0 - 10.0 {
                ui::grid(&mut inside, 200.0, l.len(), |ui, n| {
                    if ui::tile(ui, l[n].icon, l[n].tint(), l[n].name(t), l[n].about(t), None).clicked() {
                        go = Some(Go::Guide(l[n].id));
                    }
                });
                y += 92.0 + 26.0;
            }
        }
        let mut row = ui.new_child(UiBuilder::new().id_salt("go").max_rect(Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), 40.0))));
        ui::middle(&mut row, |ui| {
            if ui::go(ui, "Grimoire", t.tx("Conhecer as funções", "See what it does"), true).clicked() {
                go = Some(Go::Guide(""));
            }
            if ui::button(ui, t.tx("Ir para o início", "Go to the home page"), true).clicked() {
                go = Some(Go::Home);
            }
        });
        if r.bottom() - 64.0 >= y + 48.0 {
            let mut row = ui.new_child(UiBuilder::new().id_salt("links").max_rect(Rect::from_min_size(pos2(r.left(), r.bottom() - 64.0), vec2(r.width(), 40.0))));
            ui::middle(&mut row, ui::links);
        }
    });
    go
}

/// The same picture going away over DarkHub. False when it is gone.
pub fn leaving(ctx: &egui::Context, r: Rect) -> bool {
    let e = motion::enter(ctx, Id::unique("welcome-out"), 0.45);
    if e < 1.0 {
        egui::Area::new(Id::unique("welcome-out")).order(egui::Order::Foreground).fixed_pos(r.min).interactable(false).show(ctx, |ui| {
            ui.set_clip_rect(r);
            ui.multiply_opacity(1.0 - e);
            ui.painter().rect_filled(r, 0.0, P.bg);
            eclipse::stage(ui, r, 0.0, 1.0, 1.0);
        });
    }
    e < 1.0
}
