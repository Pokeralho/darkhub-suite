//! Layout editor: blocks, look, position, and the preview drawn by the same code as the overlay.
use crate::css;
use crate::layout::{self, Item, KINDS, Layout, Line, METRICS, Now, PRESETS, SAMPLE, SERIES, Theme, Widget};
use crate::overlay::Config;
use crate::overlay_page::{corner, percent};
use crate::say::Say;
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui;
use eframe::egui::{self, Color32, DragValue, Rect, Sense, TextEdit, Ui, pos2, vec2};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Block,
    Theme,
    Position,
    Css,
}
#[derive(Default)]
pub struct Editor {
    /// Being edited; the file only changes with Save.
    draft: Option<Layout>,
    sel: usize,
    tab: Tab,
    import: Option<String>,
    delete: bool,
    /// Waiting for the answer about unsaved changes.
    next: Option<Layout>,
    say: Say,
}

impl Editor {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, live: Option<Arc<Now>>) {
        let saved = |l: &Layout, c: &Config| c.layouts.iter().any(|x| x == l);
        let mut l = match self.draft.take() {
            Some(l) => l,
            None => c.layouts.iter().find(|l| l.id == c.active).unwrap_or(&c.layouts[0]).clone(),
        };
        let dirty = !saved(&l, c);
        let mut open: Option<Layout> = None;
        ui::help(ui, t.tx("Monte o overlay do seu jeito: blocos, cores, fonte e posição. A prévia usa números reais quando o overlay está ligado.", "Build the overlay your way: blocks, colours, font and position. The preview uses real numbers while the overlay is on."));
        ui.horizontal_wrapped(|ui| {
            let lb = ui.label(t.t("ovle.layouts"));
            dh_core::ui::combo("layouts").width(200.0).selected_text(&l.name).show_ui(ui, |ui| {
                for x in &c.layouts {
                    let used = if x.id == c.active { format!(" ({})", t.t("ovle.inUse")) } else { String::new() };
                    if dh_core::ui::pick(ui, x.id == l.id, format!("{}{used}", x.name)).clicked() && x.id != l.id {
                        open = Some(x.clone());
                    }
                }
            }).response.labelled_by(lb.id);
            let more = c.layouts.len() < 50;
            ui.add_enabled_ui(more, |ui| ui.menu_button(t.t("ovle.new"), |ui| {
                for p in PRESETS {
                    if ui.button(t.t(&format!("ovle.preset.{p}"))).clicked() {
                        let mut n = layout::preset(p);
                        n.name = t.t(&format!("ovle.preset.{p}")).into();
                        open = Some(n);
                    }
                }
            }));
            if ui::button(ui, t.t("ovle.duplicate"), more).clicked() {
                let mut n = l.clone();
                n.id = layout::new_id("layout");
                n.name = format!("{} ({})", l.name.chars().take(30).collect::<String>(), t.t("ovle.copy"));
                open = Some(n);
            }
            if ui::button(ui, t.t("ovle.export"), true).clicked() {
                ui.ctx().copy_text(l.code());
                self.say.ok(t.t("ovle.exported"));
            }
            if ui::button(ui, t.t("ovle.import"), more).clicked() {
                self.import = Some(String::new());
            }
            if ui::danger(ui, t.t("ovle.delete"), c.layouts.len() > 1 && c.layouts.iter().any(|x| x.id == l.id)).clicked() {
                self.delete = true;
            }
        });
        if let Some(code) = &mut self.import {
            ui::help(ui, t.t("ovle.importHint"));
            ui.add(TextEdit::multiline(code).desired_rows(3).desired_width(f32::INFINITY));
            let (mut yes, mut no) = (false, false);
            ui.horizontal(|ui| {
                yes = ui::button(ui, t.t("ovle.import"), !code.trim().is_empty()).clicked();
                no = ui::button(ui, t.t("ovle.cancel"), true).clicked();
            });
            if yes {
                match Layout::from_code(code) {
                    Some(n) => {
                        open = Some(n);
                        self.import = None;
                        self.say.ok(t.t("ovle.imported"));
                    }
                    None => self.say.warn(t.t("ovle.badCode")),
                }
            } else if no {
                self.import = None;
            }
        }
        if let Some(n) = open {
            if dirty {
                self.next = Some(n);
            } else {
                l = n;
                self.sel = 0;
            }
        }
        if self.next.is_some() {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "ovl-discard", t.t("ovle.discard"), &l.name, t.tx("Descartar", "Discard")) {
                if let (true, Some(n)) = (yes, self.next.take()) {
                    l = n;
                    self.sel = 0;
                }
                self.next = None;
            }
        }
        if self.delete {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "ovl-delete", t.t("ovle.confirmDelete"), &l.name, t.t("ovle.delete")) {
                self.delete = false;
                if yes {
                    c.layouts.retain(|x| x.id != l.id);
                    if c.active == l.id {
                        c.active = c.layouts[0].id.clone();
                    }
                    l = c.layouts[0].clone();
                    self.sel = 0;
                }
            }
        }
        ui.horizontal(|ui| {
            let lb = ui.label(t.t("ovle.name"));
            ui.add(TextEdit::singleline(&mut l.name).char_limit(40).desired_width(220.0)).labelled_by(lb.id);
            let ok = !l.name.trim().is_empty();
            let mut save = ui::button(ui, t.t("ovle.save"), dirty && ok).clicked();
            let used = c.active == l.id && c.settings.layout == "custom";
            if ui::primary(ui, t.t("ovle.use"), ok && (dirty || !used)).clicked() {
                save = true;
                c.active = l.id.clone();
                c.settings.layout = "custom".into();
            }
            if save {
                l = l.clone().checked();
                match c.layouts.iter_mut().find(|x| x.id == l.id) {
                    Some(x) => *x = l.clone(),
                    None => c.layouts.push(l.clone()),
                }
                self.say.ok(t.t(if c.active == l.id && c.settings.layout == "custom" { "ovl.layout.custom" } else { "ovle.saved" }).to_string() + if c.active == l.id && c.settings.layout == "custom" { t.tx(": salvo e em uso no overlay.", ": saved and in use in the overlay.") } else { "" });
            } else if dirty {
                ui.colored_label(P.warn, t.t("ovle.unsaved"));
            }
        });
        self.say.show(ui);
        ui.label(egui::RichText::new(t.t(if live.is_some() { "ovle.live" } else { "ovle.sample" })).size(12.0).color(if live.is_some() { P.ok } else { P.text }));
        preview(ui, &mut l, t, live.as_ref().unwrap_or(&SAMPLE));
        ui::tabs(ui, &mut self.tab, &[(Tab::Block, t.t("ovle.blocks")), (Tab::Theme, t.t("ovle.tab.theme")), (Tab::Position, t.t("ovle.tab.position")), (Tab::Css, "CSS")]);
        match self.tab {
            Tab::Block => {
                self.blocks(ui, t, &mut l);
            }
            Tab::Theme => theme(ui, t, &mut l.theme),
            Tab::Position => {
                corner(ui, t, &mut l.anchor, &mut l.offset_x, &mut l.offset_y);
                field(ui, t.t("ovle.scale"), |ui| ui.add(percent(&mut l.scale, 0.4..=4.0)));
                field(ui, t.t("ovle.opacity"), |ui| ui.add(percent(&mut l.opacity, 0.1..=1.0)));
            }
            Tab::Css => css_tab(ui, t, &mut l),
        }
        self.draft = Some(l);
    }

    fn blocks(&mut self, ui: &mut Ui, t: &I18n, l: &mut Layout) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(300.0);
                ui.add_enabled_ui(l.widgets.len() < 60, |ui| ui.menu_button(t.t("ovle.add"), |ui| {
                    for k in KINDS {
                        if ui.button(t.t(&format!("ovle.t.{k}"))).clicked() {
                            l.widgets.push(Widget::new(k));
                            self.sel = l.widgets.len() - 1;
                        }
                    }
                }));
                let mut act: Option<(usize, i32)> = None;
                let count = l.widgets.len();
                for (i, w) in l.widgets.iter_mut().enumerate() {
                    ui.push_id(&w.id, |ui| ui.horizontal(|ui| {
                        let mut on = !w.hidden;
                        let r = dh_core::ui::check(ui, &mut on, "").on_hover_text(t.t("ovle.hide"));
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, t.t("ovle.hide")));
                        w.hidden = !on;
                        let extra = [&w.label, &w.title, &w.text].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default();
                        let name = format!("{} {extra}", t.t(&format!("ovle.t.{}", w.kind)));
                        if ui.add_sized([170.0, 22.0], egui::Button::selectable(self.sel == i, name.trim()).truncate()).clicked() {
                            self.sel = i;
                        }
                        for (text, key, d, ok) in [("↑", "ovle.up", -1, i > 0), ("↓", "ovle.down", 1, i + 1 < count), ("×", "ovle.remove", 0, true)] {
                            let r = ui.add_enabled(ok, egui::Button::new(text).small()).on_hover_text(t.t(key));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ok, t.t(key)));
                            if r.clicked() {
                                act = Some((i, d));
                            }
                        }
                    }));
                }
                match act {
                    Some((i, 0)) => {
                        l.widgets.remove(i);
                        self.sel = self.sel.min(l.widgets.len().saturating_sub(1));
                    }
                    Some((i, d)) => {
                        let to = (i as i32 + d) as usize;
                        l.widgets.swap(i, to);
                        self.sel = to;
                    }
                    None => {}
                }
            });
            ui.vertical(|ui| match l.widgets.get_mut(self.sel) {
                Some(w) => {
                    ui.push_id(&w.id.clone(), |ui| block(ui, t, w, &l.theme));
                }
                None => {
                    ui::help(ui, t.t("ovle.pick"));
                }
            });
        });
    }
}

/// A 1920x1080 screen in miniature with the overlay at its place, dragged with the mouse.
fn preview(ui: &mut Ui, l: &mut Layout, t: &I18n, n: &Now) {
    let width = ui.available_width().min(1000.0);
    let (r, resp) = ui.allocate_exact_size(vec2(width, 330.0), Sense::drag());
    let p = ui.painter().with_clip_rect(r);
    // a scene with dark and light areas, to judge the reading over both
    let mut m = egui::Mesh::default();
    for (x, y, c) in [(r.left(), r.top(), Color32::from_rgb(28, 38, 52)), (r.right(), r.top(), Color32::from_rgb(150, 160, 150)), (r.left(), r.bottom(), Color32::from_rgb(14, 18, 14)), (r.right(), r.bottom(), Color32::from_rgb(64, 78, 54))] {
        m.colored_vertex(pos2(x, y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    p.add(egui::Shape::mesh(m));
    // real size, showing the part of the screen around the overlay's corner
    let id = resp.id.with("size");
    let size = ui.data(|d| d.get_temp::<egui::Vec2>(id)).unwrap_or(vec2(200.0, 100.0));
    let k = (r.height() / size.y.max(1.0)).min(r.width() / size.x.max(1.0)).min(1.0);
    let at = crate::float::place(r, size * k, &l.anchor, vec2(l.offset_x, l.offset_y) * k);
    // far offsets stay visible at the edge
    let at = at.clamp(r.min, (r.max - size * k).max(r.min));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, size * k)).id_salt("preview"));
    child.set_clip_rect(r);
    let got = layout::draw(&mut child, l, t, n, k, 1.0).size() / k;
    if (got - size).abs().max_elem() > 1.0 {
        ui.data_mut(|d| d.insert_temp(id, got));
        ui.ctx().request_repaint();
    }
    if resp.dragged() {
        let d = resp.drag_delta() / k;
        (l.offset_x, l.offset_y) = ((l.offset_x + d.x).clamp(-4000.0, 4000.0).round(), (l.offset_y + d.y).clamp(-4000.0, 4000.0).round());
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t.tx("Prévia do overlay, arraste para mover", "Overlay preview, drag to move")));
}

/// The free CSS, and the parts of it that are not drawn.
fn css_tab(ui: &mut Ui, t: &I18n, l: &mut Layout) {
    ui::help(ui, t.t("ovle.cssHelp"));
    let names = ["#box.custom", ".w-metrics .lbl", ".val", ".unit", ".val.warn", ".val.bad", ".w-graph"].map(String::from).into_iter().chain(l.widgets.iter().map(|w| format!("#w-{}", w.id)));
    let mut add = None;
    ui.horizontal_wrapped(|ui| for n in names {
        if dh_core::ui::small(ui, egui::RichText::new(&n).monospace()).clicked() {
            add = Some(n);
        }
    });
    if let Some(n) = add {
        l.css += &format!("{}{n} {{\n  \n}}", if l.css.is_empty() { "" } else { "\n" });
    }
    let r = ui.add(TextEdit::multiline(&mut l.css).code_editor().char_limit(css::MAX).desired_rows(12).desired_width(f32::INFINITY));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "CSS"));
    ui::help(ui, t.t("ovle.cssSafe"));
    ui::help(ui, &format!("{} {}", t.tx("Desenhado aqui:", "Drawn here:"), css::DRAWN));
    if css::is_mono(&l.theme.font_family) {
        ui::help(ui, t.tx("A fonte de largura fixa tem um peso só: font-weight aparece com a fonte normal.", "The fixed-width font has a single weight: font-weight shows with the regular font."));
    }
    let sheet = layout::sheet(ui.ctx(), l);
    if !sheet.ignored.is_empty() {
        ui.colored_label(P.warn, t.tx("Não desenhado aqui (continua guardado e vai junto ao exportar):", "Not drawn here (still kept and exported):"));
        for i in &sheet.ignored {
            ui.label(egui::RichText::new(i).monospace().size(12.0));
        }
    }
}

/// Field names of one width, so the controls line up.
fn tag(ui: &mut Ui, text: &str) -> egui::Response {
    ui.allocate_ui_with_layout(vec2(150.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(150.0);
        ui.label(text)
    }).inner
}
fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> egui::Response) {
    ui.horizontal(|ui| {
        let l = tag(ui, label);
        add(ui).labelled_by(l.id);
    });
}
/// Colour as text in the layout; None or empty is the default one.
fn colour(ui: &mut Ui, t: &I18n, label: &str, v: &mut String, default: &str, clear: bool) {
    ui.horizontal(|ui| {
        let l = tag(ui, label);
        let mut c = layout::color(v).or(layout::color(default)).unwrap_or(Color32::WHITE);
        if ui.color_edit_button_srgba(&mut c).labelled_by(l.id).changed() {
            *v = c.to_hex();
        }
        if clear && !v.is_empty() && ui::button(ui, t.t("ovle.resetColor"), true).clicked() {
            v.clear();
        }
    });
}
fn colour_opt(ui: &mut Ui, t: &I18n, label: &str, v: &mut Option<String>, default: &str) {
    let mut s = v.clone().unwrap_or_default();
    colour(ui, t, label, &mut s, default, true);
    *v = Some(s).filter(|s| !s.is_empty());
}
fn number(ui: &mut Ui, label: &str, v: &mut Option<f32>, default: f32, r: std::ops::RangeInclusive<f32>) {
    let mut x = v.unwrap_or(default);
    field(ui, label, |ui| ui.add(DragValue::new(&mut x).range(r).max_decimals(1)));
    if x != v.unwrap_or(default) {
        *v = Some(x);
    }
}
fn metric_box(ui: &mut Ui, t: &I18n, id: impl egui::AsIdSalt, v: &mut String) {
    let name = |k: &str| layout::metric(k).map_or(k.to_string(), |m| layout::name(t, m));
    let now = name(v);
    dh_core::ui::combo(id).width(210.0).height(360.0).selected_text(&now).show_ui(ui, |ui| {
        let mut group = "";
        for m in METRICS.iter() {
            if m.group != group {
                group = m.group;
                ui.weak(t.t(&format!("ovle.group.{group}")));
            }
            dh_core::ui::choice(ui, v, m.id.clone(), layout::name(t, m));
        }
    }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, now.as_str()));
}
/// Fields of one value. An empty box means the default.
fn value(ui: &mut Ui, t: &I18n, i: &mut Item, th: &Theme, size: Option<f32>) {
    let m = layout::metric(&i.metric);
    let text = |ui: &mut Ui, label: &str, hint: &str, v: &mut Option<String>, or: &str, max: usize| {
        let mut s = v.clone().unwrap_or_default();
        field(ui, label, |ui| ui.add(TextEdit::singleline(&mut s).hint_text(or).desired_width(110.0).char_limit(max)).on_hover_text(hint));
        *v = Some(s).filter(|s| !s.is_empty());
    };
    text(ui, t.t("ovle.unit"), t.t("ovle.unitHint"), &mut i.unit, m.map_or("", |m| m.unit), 12);
    text(ui, t.t("ovle.prefix"), "", &mut i.prefix, m.map_or("", |m| m.prefix), 16);
    number(ui, t.t("ovle.decimals"), &mut i.decimals, m.map_or(0.0, |m| m.digits as f32), 0.0..=3.0);
    i.decimals = i.decimals.map(f32::round);
    number(ui, t.t("ovle.fontSize"), &mut i.size, size.unwrap_or(th.font_size), 6.0..=160.0);
    colour_opt(ui, t, t.t("ovle.color"), &mut i.color, &th.color);
    let tone = i.warn.zip(i.bad).or(m.and_then(|m| m.tone));
    let mut on = tone.is_some();
    let own = i.warn.is_some() && i.bad.is_some();
    // the built-in limits of a metric can be changed, not turned off
    if ui.add_enabled(own || !on, dh_core::ui::Check::new(&mut on, t.tx("Mudar de cor por limite", "Change colour by limit"))).changed() {
        (i.warn, i.bad) = if on { (Some(80.0), Some(95.0)) } else { (None, None) };
    }
    if let Some((mut w, mut b)) = tone {
        field(ui, t.t("ovle.warn"), |ui| ui.add(DragValue::new(&mut w)).on_hover_text(t.t("ovle.warnHint")));
        field(ui, t.t("ovle.bad"), |ui| ui.add(DragValue::new(&mut b)).on_hover_text(t.t("ovle.badHint")));
        if Some((w, b)) != tone {
            (i.warn, i.bad) = (Some(w), Some(b));
        }
    }
}
fn block(ui: &mut Ui, t: &I18n, w: &mut Widget, th: &Theme) {
    ui::section(ui, t.t(&format!("ovle.t.{}", w.kind)));
    let line = |ui: &mut Ui, label: &str, v: &mut String, max: usize| field(ui, label, |ui| ui.add(TextEdit::singleline(v).desired_width(200.0).char_limit(max)));
    match w.kind.clone().as_str() {
        "metrics" => {
            line(ui, t.t("ovle.label"), &mut w.label, 24);
            colour(ui, t, t.t("ovle.labelColor"), &mut w.label_color, &th.label_color, true);
            let mut gone = None;
            for (n, i) in w.items.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    metric_box(ui, t, ("item", n), &mut i.metric);
                    if ui::button(ui, t.t("ovle.remove"), true).clicked() {
                        gone = Some(n);
                    }
                });
                dh_core::ui::fold(t.tx("Aparência do valor", "Look of the value")).id_salt(("look", n)).show(ui, |ui| value(ui, t, i, th, None));
            }
            if let Some(n) = gone {
                w.items.remove(n);
            }
            if ui::button(ui, t.t("ovle.addValue"), w.items.len() < 12).clicked() {
                w.items.push(Item { metric: "gpu.load".into(), ..Default::default() });
            }
        }
        "value" => {
            metric_box(ui, t, "metric", &mut w.metric);
            line(ui, t.t("ovle.label"), &mut w.label, 24);
            let mut i = w.item();
            value(ui, t, &mut i, th, Some(28.0));
            w.set_item(i);
        }
        "graph" => {
            line(ui, t.t("ovle.gtitle"), &mut w.title, 30);
            let mut gone = None;
            let many = w.series.len() > 1;
            for (n, s) in w.series.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let now = t.t(&format!("ovle.s.{}", s.source)).to_string();
                    dh_core::ui::combo(("series", n)).width(170.0).selected_text(&now).show_ui(ui, |ui| {
                        for (id, ..) in SERIES {
                            dh_core::ui::choice(ui, &mut s.source, id.into(), t.t(&format!("ovle.s.{id}")));
                        }
                    }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, now.as_str()));
                    let mut c = layout::color(&s.color).unwrap_or(Color32::WHITE);
                    if ui.color_edit_button_srgba(&mut c).changed() {
                        s.color = c.to_hex();
                    }
                    if ui::button(ui, t.t("ovle.remove"), many).clicked() {
                        gone = Some(n);
                    }
                });
            }
            if let Some(n) = gone {
                w.series.remove(n);
            }
            if ui::button(ui, t.t("ovle.addSeries"), w.series.len() < 4).clicked() {
                w.series.push(Line { source: "gpu.load".into(), color: "#4ade80".into() });
            }
            number(ui, t.t("ovle.height"), &mut w.height, 40.0, 16.0..=200.0);
            number(ui, t.t("ovle.width"), &mut w.width, 0.0, 0.0..=1200.0);
            number(ui, t.t("ovle.lineWidth"), &mut w.line_width, 1.5, 0.5..=6.0);
            for (v, k, d) in [(&mut w.fill, "ovle.fill", false), (&mut w.info, "ovle.info", true), (&mut w.grid, "ovle.grid", true)] {
                let mut on = v.unwrap_or(d);
                if dh_core::ui::check(ui, &mut on, t.t(k)).changed() {
                    *v = Some(on);
                }
            }
        }
        "bars" => {
            line(ui, t.t("ovle.gtitle"), &mut w.title, 30);
            number(ui, t.t("ovle.height"), &mut w.height, 26.0, 10.0..=200.0);
            colour_opt(ui, t, t.t("ovle.barColor"), &mut w.color, "#60a5fa");
            colour_opt(ui, t, t.t("ovle.barWarn"), &mut w.warn_color, "#fbbf24");
            colour_opt(ui, t, t.t("ovle.barBad"), &mut w.bad_color, "#f87171");
        }
        "stats" => {
            number(ui, t.t("ovle.columns"), &mut w.columns, 2.0, 1.0..=4.0);
            w.columns = w.columns.map(f32::round);
            let mut gone = None;
            for (n, k) in w.keys.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    metric_box(ui, t, ("key", n), k);
                    if ui::button(ui, t.t("ovle.remove"), true).clicked() {
                        gone = Some(n);
                    }
                });
            }
            if let Some(n) = gone {
                w.keys.remove(n);
            }
            if ui::button(ui, t.t("ovle.addValue"), w.keys.len() < 24).clicked() {
                w.keys.push("session.avgFps".into());
            }
        }
        "text" => {
            line(ui, t.t("ovle.text"), &mut w.text, 120);
        }
        "spacer" => number(ui, t.t("ovle.height"), &mut w.height, 6.0, 1.0..=120.0),
        _ => {}
    }
    if matches!(w.kind.as_str(), "spacer" | "separator") {
        return;
    }
    dh_core::ui::fold(t.t("ovle.style")).show(ui, |ui| {
        for (key, label, default) in [("color", "ovle.color", &th.color), ("background", "ovle.background", &th.background)] {
            let mut v = w.style.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let before = v.clone();
            colour(ui, t, t.t(label), &mut v, default, true);
            if v.is_empty() {
                w.style.shift_remove(key);
            } else if v != before {
                w.style.insert(key.into(), v.into());
            }
        }
    });
}
fn theme(ui: &mut Ui, t: &I18n, th: &mut Theme) {
    ui.horizontal(|ui| {
        tag(ui, t.t("ovle.font"));
        let mono = th.font_family.to_lowercase().contains("mono");
        for (on, name, css) in [(true, t.tx("Largura fixa", "Fixed width"), Theme::default().font_family), (false, t.tx("Normal", "Regular"), r#""Segoe UI", system-ui, sans-serif"#.to_string())] {
            if dh_core::ui::pick(ui, mono == on, name).clicked() && mono != on {
                th.font_family = css;
            }
        }
    });
    ui.horizontal(|ui| {
        tag(ui, t.t("ovle.direction"));
        for d in ["column", "row"] {
            dh_core::ui::choice(ui, &mut th.direction, d.into(), t.t(&format!("ovle.{d}")));
        }
    });
    let d = Theme::default();
    for (v, k, r) in [(&mut th.font_size, "ovle.fontSize", 6.0..=64.0), (&mut th.radius, "ovle.radius", 0.0..=60.0), (&mut th.padding, "ovle.padding", 0.0..=60.0), (&mut th.gap, "ovle.gap", 0.0..=40.0)] {
        field(ui, t.t(k), |ui| ui.add(DragValue::new(v).range(r).max_decimals(1)));
    }
    field(ui, t.t("ovle.bgOpacity"), |ui| ui.add(percent(&mut th.background_opacity, 0.0..=1.0)));
    for (v, k, d) in [(&mut th.color, "ovle.color", &d.color), (&mut th.label_color, "ovle.labelColor", &d.label_color), (&mut th.unit_color, "ovle.unitColor", &d.unit_color), (&mut th.background, "ovle.background", &d.background), (&mut th.good, "ovle.good", &d.good), (&mut th.warn, "ovle.warnColor", &d.warn), (&mut th.bad, "ovle.badColor", &d.bad)] {
        colour(ui, t, t.t(k), v, d, false);
    }
    dh_core::ui::check(ui, &mut th.text_shadow, t.t("ovle.textShadow"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    /// Add a block, save and use it: only then the configuration changes.
    #[test]
    fn edit_and_use() {
        let c = Config::from_electron(std::path::Path::new("none"));
        let before = c.layouts[0].widgets.len();
        let t = I18n::new(dh_core::i18n::Lang::En);
        let mut ready = false;
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1100.0, 1500.0)).build_ui_state(move |ui, s: &mut (Editor, Config)| {
            if !ready {
                egui_extras::install_image_loaders(ui.ctx());
                dh_core::theme::install(ui.ctx());
                ready = true;
                return;
            }
            s.0.show(ui, &t, &mut s.1, None);
        }, (Editor::default(), c));
        h.run_steps(4);
        assert!(h.state().1.settings.layout == "compact");
        h.get_by_label("+ Add block").click();
        h.run_steps(3);
        h.get_by_label("Per-thread bars").click();
        h.run_steps(3);
        assert_eq!(h.state().1.layouts[0].widgets.len(), before); // not saved yet
        for tab in ["Theme", "Position", "CSS", "Blocks"] {
            h.get_by_label(tab).click();
            h.run_steps(3);
        }
        h.get_by_label("Save and use in the overlay").click();
        h.run_steps(3);
        let c = &h.state().1;
        assert_eq!((c.layouts[0].widgets.len(), c.layouts[0].widgets[before].kind.as_str(), c.settings.layout.as_str()), (before + 1, "bars", "custom"));
    }
}
