//! The guide: every tool and what can be done with it, in plain words (`dh_core::guide`), each one a click away.
use dh_core::guide::{self, Part, Tool};
use dh_core::theme::{self, P};
use dh_core::{Cx, i18n::I18n, motion, nav, ui};
use eframe::egui::{self, Align, Color32, FontId, Galley, Rect, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::sync::Arc;

#[derive(Default)]
pub struct Page {
    query: String,
    /// A section of the menu; empty = all of them.
    section: &'static str,
    open: Option<&'static Tool>,
}

/// Icon and hue of a tool, the same as in the menu.
pub fn face(id: &str) -> (&'static str, Color32) {
    match nav::find(id) {
        Some(i) => (i.icon, nav::section(id).map_or(P.corona, nav::Section::tint)),
        None => ("Settings", P.text),
    }
}

/// What was typed is in the words, each one of it.
fn fits(query: &[&str], text: &str) -> bool {
    query.iter().all(|w| text.contains(w))
}

impl dh_core::Page for Page {
    /// A tool, or a section of the menu.
    fn open_tab(&mut self, tab: &str) {
        self.query.clear();
        self.open = guide::find(tab);
        self.section = nav::SECTIONS.iter().find(|s| s.id == tab).map_or("", |s| s.id);
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if let Some(tool) = self.open {
            return self.tool(ui, cx, tool);
        }
        let t = cx.t;
        let count: usize = guide::all().map(|t| t.parts.len()).sum();
        let line = t.tx("{n} ferramentas e {f} funções, cada uma explicada", "{n} tools and {f} functions, each one explained");
        ui::page(ui, nav::name(t, "guide"), &line.replace("{n}", &guide::tools().count().to_string()).replace("{f}", &count.to_string()), |ui| {
            ui::search(ui, &mut self.query, t.tx("O que você quer fazer?", "What do you want to do?"), 280.0);
        });
        let query = nav::plain(&self.query);
        let query: Vec<&str> = query.split_whitespace().collect();
        if !query.is_empty() {
            return self.found(ui, cx, &query);
        }
        let mut tabs = vec![("", "LayoutGrid", t.tx("Tudo", "All"))];
        tabs.extend(nav::SECTIONS.iter().map(|s| (s.id, s.icon, s.name(t))));
        ui::tabs_with(ui, &mut self.section, &tabs);
        let only = self.section;
        for s in nav::SECTIONS.iter().filter(|s| only.is_empty() || only == s.id) {
            let mut l: Vec<_> = s.items.iter().filter_map(|i| guide::find(i.id)).collect();
            if s.id == "overview" {
                l.extend(guide::find("settings"));
            }
            ui.add_space(8.0);
            if only.is_empty() {
                ui::section(ui, s.name(t));
            }
            self.tiles(ui, t, &l);
        }
    }
}

impl Page {
    fn tiles(&mut self, ui: &mut Ui, t: &I18n, l: &[&'static Tool]) {
        ui::grid(ui, 320.0, l.len(), |ui, n| {
            let (icon, tint) = face(l[n].id);
            let parts = t.tx("{n} funções", "{n} functions").replace("{n}", &l[n].parts.len().to_string());
            if ui::tile(ui, icon, tint, nav::name(t, l[n].id), nav::about(t, l[n].id), Some((&parts, P.muted))).clicked() {
                self.open = Some(l[n]);
                ui.scroll_to_rect(Rect::from_min_size(ui.max_rect().min - vec2(0.0, 4000.0), Vec2::ZERO), Some(Align::TOP));
            }
        });
    }

    fn found(&mut self, ui: &mut Ui, cx: &mut Cx, query: &[&str]) {
        let t = cx.t;
        let plain = |l: &[&str]| nav::plain(&l.join(" "));
        let tools: Vec<_> = guide::all().filter(|x| fits(query, &plain(&[nav::name(t, x.id), nav::about(t, x.id), nav::find(x.id).map_or("", |i| i.words)]))).collect();
        let mut parts: Vec<(bool, &'static Tool, &'static Part)> = guide::all().flat_map(|x| x.parts.iter().map(move |p| (x, p))).filter_map(|(x, p)| {
            let name = plain(&[p.name.of(t)]);
            fits(query, &plain(&[&name, p.text.of(t), nav::name(t, x.id)])).then(|| (!fits(query, &name), x, p))
        }).collect();
        parts.sort_by_key(|p| p.0); // the ones with it in the name come first
        if tools.is_empty() && parts.is_empty() {
            return ui::empty(ui, "Search", t.tx("Nada com essas palavras", "Nothing with these words"), t.tx("Tente uma palavra só, como \"fps\", \"senha\" ou \"pdf\".", "Try a single word, like \"fps\", \"password\" or \"pdf\"."), |_| ());
        }
        if !tools.is_empty() {
            ui::section(ui, t.tx("Ferramentas", "Tools"));
            self.tiles(ui, t, &tools);
            ui.add_space(8.0);
        }
        if !parts.is_empty() {
            ui::section(ui, t.tx("Funções", "Functions"));
            let cards: Vec<_> = parts.iter().map(|(_, x, p)| Card { face: Some(face(x.id)), above: nav::name(t, x.id), name: p.name.of(t), text: p.text.of(t) }).collect();
            if let Some(n) = show_cards(ui, &cards) {
                nav::go_to(cx, parts[n].1.id, parts[n].2.tab);
            }
        }
    }

    fn tool(&mut self, ui: &mut Ui, cx: &mut Cx, x: &'static Tool) {
        let t = cx.t;
        if ui::act(ui, "ArrowLeft", t.tx("Todas as ferramentas", "All the tools"), true).clicked() {
            self.open = None;
        }
        ui.add_space(6.0);
        let (icon, tint) = face(x.id);
        ui::set_here(ui.ctx(), ui::Here { id: "guide", icon, tint });
        ui::page(ui, nav::name(t, x.id), nav::about(t, x.id), |ui| {
            if ui::go(ui, icon, &t.tx("Abrir {n}", "Open {n}").replace("{n}", nav::name(t, x.id)), true).clicked() {
                *cx.go = Some(x.id);
            }
        });
        facts(ui, tint, &[
            ("Lightbulb", t.tx("Para que serve", "What it is for"), x.what.of(t)),
            ("Target", t.tx("Quando usar", "When to use it"), x.when.of(t)),
            ("Shield", t.tx("O que muda no PC", "What it changes on the PC"), x.safe.of(t)),
        ]);
        ui.add_space(12.0);
        ui::section(ui, t.tx("O que dá para fazer", "What you can do"));
        let cards: Vec<_> = x.parts.iter().map(|p| Card { face: None, above: "", name: p.name.of(t), text: p.text.of(t) }).collect();
        if let Some(n) = show_cards(ui, &cards) {
            nav::go_to(cx, x.id, x.parts[n].tab);
        }
        ui.add_space(8.0);
        let all: Vec<_> = guide::all().collect();
        let at = all.iter().position(|y| y.id == x.id).unwrap_or(0);
        ui.horizontal(|ui| {
            for (n, icon) in [(at.checked_sub(1), "ArrowLeft"), (Some(at + 1), "ArrowRight")] {
                if let Some(y) = n.and_then(|n| all.get(n)) && ui::act(ui, icon, nav::name(t, y.id), true).clicked() {
                    self.open = Some(y);
                }
            }
        });
    }
}

/// Three things side by side on one card, or one under the other in a narrow window.
fn facts(ui: &mut Ui, tint: Color32, l: &[(&'static str, &str, &str)]) {
    const PAD: f32 = 18.0;
    motion::staged(ui, |ui| {
        let wide = ui.available_width();
        let cols = if wide > 760.0 { l.len() } else { 1 };
        let cell = (wide - PAD * 2.0 - 24.0 * (cols - 1) as f32) / cols as f32;
        let texts: Vec<Arc<Galley>> = l.iter().map(|x| ui::text_in(ui, x.2, FontId::proportional(13.0), P.text, cell - 46.0, 12)).collect();
        let tall = |g: &Arc<Galley>| (g.size().y + 24.0).max(40.0);
        let height = if cols > 1 { texts.iter().map(tall).fold(0.0, f32::max) } else { texts.iter().map(|g| tall(g) + 14.0).sum::<f32>() - 14.0 };
        let (r, _) = ui.allocate_exact_size(vec2(wide, height + PAD * 2.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let mut at = r.min + Vec2::splat(PAD);
        for ((icon, name, text), g) in l.iter().zip(texts) {
            ui::glyph_at(ui, icon, tint, Rect::from_min_size(at, Vec2::splat(34.0)), 0.0);
            ui.painter().text(at + vec2(46.0, 0.0), egui::Align2::LEFT_TOP, name, theme::semibold(13.0), P.strong);
            let step = tall(&g) + 14.0;
            let place = Rect::from_min_size(at + vec2(46.0, 22.0), g.size());
            ui.painter().galley(place.min, g, P.text);
            // painted by hand: a screen reader reads it from here
            ui.interact(place, ui.scope_id().with(name), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {text}")));
            if cols > 1 { at.x += cell + 24.0 } else { at.y += step }
        }
    });
}

struct Card<'a> {
    face: Option<(&'static str, Color32)>,
    /// Whose function it is, when the tool is not on the page.
    above: &'a str,
    name: &'a str,
    text: &'a str,
}

/// Cards of the same height on each line, with the whole text. Gives the one that was clicked.
fn show_cards(ui: &mut Ui, l: &[Card]) -> Option<usize> {
    const GAP: f32 = 10.0;
    let mut clicked = None;
    let all = ui.available_width();
    let cols = (((all + GAP) / (330.0 + GAP)) as usize).max(1);
    let wide = (all - GAP * (cols - 1) as f32) / cols as f32;
    for (line, row) in l.chunks(cols).enumerate() {
        let left = |c: &Card| if c.face.is_some() { 58.0 } else { 16.0 };
        let texts: Vec<_> = row.iter().map(|c| ui::text_in(ui, c.text, FontId::proportional(12.5), Color32::PLACEHOLDER, wide - left(c) - 34.0, 6)).collect();
        let above = |c: &Card| if c.above.is_empty() { 0.0 } else { 16.0 };
        let tall = row.iter().zip(&texts).map(|(c, g)| g.size().y + above(c) + 48.0).fold(0.0, f32::max);
        motion::staged(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(all, tall), Sense::hover());
            for (n, (c, g)) in row.iter().zip(texts).enumerate() {
                let r = Rect::from_min_size(r.min + vec2((wide + GAP) * n as f32, 0.0), vec2(wide, tall));
                let resp = ui.interact(r, ui.scope_id().with(("card", line * cols + n)), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}. {}", c.above, c.name, c.text)));
                if resp.clicked() {
                    clicked = Some(line * cols + n);
                }
                let tint = c.face.map_or_else(|| ui::here(ui.ctx()).tint, |f| f.1);
                let hot = ui::surface(ui, r, &resp, tint, false);
                if let Some((icon, tint)) = c.face {
                    ui::glyph_at(ui, icon, tint, Rect::from_min_size(r.min + vec2(14.0, 14.0), Vec2::splat(32.0)), hot);
                }
                let (x, mut y) = (r.left() + left(c), r.top() + 13.0);
                if !c.above.is_empty() {
                    ui.painter().text(pos2(x, y), egui::Align2::LEFT_TOP, c.above, FontId::proportional(11.0), P.muted);
                    y += 16.0;
                }
                let name = ui::text_in(ui, c.name, theme::semibold(13.5), P.strong, r.right() - x - 34.0, 1);
                ui.painter().galley(pos2(x, y), name, P.strong);
                ui.painter().galley(pos2(x, y + 21.0), g, ui::quiet(hot));
                ui::chevron(ui, pos2(r.right() - 17.0 + 2.0 * hot, r.center().y), 0.0, P.muted.lerp_to_gamma(P.corona, hot));
            }
        });
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
    clicked
}
