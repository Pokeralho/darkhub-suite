//! The first opening. It begins with the picture that the installer ends with, in the same place, and becomes DarkHub.
use dh_core::theme::P;
use dh_core::{choices, eclipse, guide, i18n::I18n, motion, nav, ui};
use eframe::egui::{self, Id, Rect, RichText, Ui, UiBuilder, pos2, vec2};

pub enum Go {
    Home,
    /// The guide, on this section or on all of it.
    Guide(&'static str),
}

/// `on`: what the installer left for the first opening; `offered`: the switches of it that are shown here.
pub fn show(ui: &mut Ui, t: &I18n, on: &mut choices::On, offered: &[&'static str]) -> Option<Go> {
    let r = ui.available_rect_before_wrap();
    let (_, y) = eclipse::stage(ui, r, 0.0, 1.0, 1.0);
    let mut go = None;
    let e = motion::enter(ui.ctx(), Id::unique("welcome"), 0.45);
    motion::arriving(ui, e, 14.0, |ui| {
        let n = guide::tools().count().to_string();
        let y = eclipse::words(ui, r, y, t.tx("Bem-vindo ao DarkHub", "Welcome to DarkHub"), &t.tx("São {n} ferramentas para o seu PC. O Guia explica cada função e abre a que você quiser.", "There are {n} tools for your PC. The Guide explains each function and opens the one you want.").replace("{n}", &n));
        let wide = (r.width() - 24.0).min(1260.0); // the six areas in one line, from 1280 on
        let chips = !on.is_empty() && !offered.is_empty();
        let mut y = y + if chips { 12.0 } else { 26.0 };
        if chips {
            // what is left over the two ways out; in a short window it scrolls
            let room = (r.bottom() - y - 60.0).max(0.0);
            let mut inside = ui.new_child(UiBuilder::new().id_salt("chosen").max_rect(Rect::from_min_size(pos2(r.left() + 40.0, y), vec2(r.width() - 80.0, room))));
            egui::ScrollArea::vertical().max_height(room).min_scrolled_height(0.0).auto_shrink([false, true]).show(&mut inside, |ui| chosen(ui, t, on, offered));
            y += inside.min_rect().height().min(room) + 12.0;
        }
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

/// What will be on, each with its switch, in lines of chips in the middle.
fn chosen(ui: &mut Ui, t: &I18n, on: &mut choices::On, offered: &[&'static str]) {
    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
    ui::middle(ui, |ui| {
        ui.label(RichText::new(t.tx("Ligadas com o DarkHub", "On with DarkHub")).color(P.strong));
        ui::help(ui, t.tx("Dá para mudar tudo depois, em Opções.", "All of it can be changed later, in Settings."));
    });
    // the width of each is measured to break the lines: a line that wraps by itself would not stay in the middle
    let (font, around) = (egui::TextStyle::Button.resolve(ui.style()), 2.0 * ui.spacing().button_padding.x + 14.0 + ui.spacing().icon_spacing);
    let mut lines: Vec<(f32, Vec<&choices::Feature>)> = vec![];
    for f in offered.iter().filter_map(|id| choices::feature(id)) {
        let wide = ui::text_in(ui, f.name.of(t), font.clone(), P.soft, f32::INFINITY, 1).size().x + around;
        match lines.last_mut().filter(|l| l.0 + 6.0 + wide <= ui.available_width()) {
            Some(l) => {
                l.0 += 6.0 + wide;
                l.1.push(f);
            }
            None => lines.push((wide, vec![f])),
        }
    }
    for (_, line) in lines {
        ui::middle(ui, |ui| {
            for f in line {
                let now = on.get(f.id) == Some(&true);
                let warn = f.warning.is_some();
                let icon = ui::icon_image(f.icon, 14.0, if warn { P.warn } else if now { P.strong } else { P.soft });
                let name = RichText::new(f.name.of(t));
                let name = if warn { name.color(P.warn) } else { name };
                let chip = ui::pick(ui, now, (icon, name)).on_hover_text(f.warning.unwrap_or(f.what).of(t));
                // reached with the Tab key below what is seen
                if chip.gained_focus() {
                    chip.scroll_to_me(None);
                }
                if chip.clicked() {
                    choices::flip(on, f.id, !now);
                }
            }
        });
    }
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
