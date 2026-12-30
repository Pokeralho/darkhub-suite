//! Layout editor: blocks, look, position, and the preview drawn by the same code as the overlay.
use crate::css;
use crate::float::Sky;
use crate::layout::{self, ICONS, Item, KINDS, Layout, Line, METRICS, Now, PARTS, SAMPLE, SERIES, SHAPES, Theme, Widget};
use crate::overlay::Config;
use crate::overlay_page::{self, level, monitor, offsets, places, skies, stage, title};
use crate::say::Say;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::{self, Color32, RichText, Role, Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, vec2};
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
    /// Being edited; the settings only change with Save.
    draft: Layout,
    /// As it was when it opened or was last saved.
    first: Layout,
    sel: usize,
    tab: Tab,
    sky: Sky,
    /// Asking whether the changes may be lost.
    leave: bool,
    say: Say,
}

impl Editor {
    /// The layout in use. One that is not the user's is copied first: the copy is theirs, and only exists once it is saved.
    pub fn open(t: &I18n, c: &mut Config) -> Self {
        let draft = c.own().cloned().unwrap_or_else(|| {
            let (l, scale, opacity) = c.current();
            let name = format!("{} ({})", title(t, &l.id), t.t("ovle.copy"));
            Layout { id: layout::new_id("layout"), name, scale: l.scale * scale, opacity: l.opacity * opacity, ..l }.checked()
        });
        Self { first: draft.clone(), draft, ..Default::default() }
    }
    pub fn name(&self) -> &str {
        &self.draft.name
    }
    /// It has changes that would be lost.
    pub fn unsaved(&self, c: &Config) -> bool {
        self.draft != self.first && !c.layouts.contains(&self.draft)
    }
    /// True when it is closed.
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, live: Option<Arc<Now>>) -> bool {
        let l = &mut self.draft;
        let dirty = !c.layouts.contains(l);
        let (mut close, mut save) = (false, false);
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            close = ui::act(ui, "ArrowLeft", t.tx("Voltar", "Back"), true).clicked();
            ui.add_space(4.0);
            let name = ui.add(TextEdit::singleline(&mut l.name).char_limit(40).desired_width(260.0).font(theme::semibold(16.0)).margin(egui::Margin::symmetric(10, 7)));
            name.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, t.t("ovle.name")));
            ui::at_right(ui, |ui| {
                let ok = !l.name.trim().is_empty() && !l.widgets.is_empty();
                let used = c.settings.layout == "custom" && c.active == l.id;
                save = ui::go(ui, "Check", t.tx("Salvar e usar", "Save and use"), ok && (dirty || !used)).clicked();
                if dirty {
                    ui.label(RichText::new(t.t("ovle.unsaved")).size(12.0).color(P.muted));
                }
            });
        });
        ui.add_space(8.0);
        if save {
            *l = l.clone().checked();
            match c.layouts.iter_mut().find(|x| x.id == l.id) {
                Some(x) => *x = l.clone(),
                None => c.layouts.push(l.clone()),
            }
            (c.settings.layout, c.active) = ("custom".into(), l.id.clone());
            self.first = l.clone();
            self.say.ok(t.tx("Salvo e em uso no overlay.", "Saved and in use in the overlay."));
        }
        if close && self.unsaved(c) {
            (self.leave, close) = (true, false);
        }
        if self.leave && let Some(yes) = ui::confirm(ui.ctx(), t, "ovl-discard", t.t("ovle.discard"), &self.draft.name, t.tx("Descartar", "Discard")) {
            (self.leave, close) = (false, yes);
        }
        self.say.show(ui);
        self.preview(ui, t, live);
        ui.add_space(4.0);
        let wide = ui.available_width();
        const LIST: f32 = 312.0;
        let parts = |ui: &mut Ui, me: &mut Self| ui::card(ui, |ui| me.list(ui, t));
        if wide < 720.0 {
            parts(ui, self);
            ui::card(ui, |ui| self.tabs(ui, t));
        } else {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(LIST);
                    parts(ui, self);
                });
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui::card(ui, |ui| self.tabs(ui, t));
                });
            });
        }
        close
    }
    /// The layout on a screen: a click on a block chooses it, and the whole thing goes where it is dragged.
    fn preview(&mut self, ui: &mut Ui, t: &I18n, live: Option<Arc<Now>>) {
        // in the smallest window the settings under it must still be seen
        let high = (ui.ctx().content_rect().height() * 0.42).clamp(230.0, 330.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
        let screen = monitor(ui, r, self.sky);
        let l = &mut self.draft;
        let s = stage(ui, "editor", t, screen, l, live.as_deref().unwrap_or(&SAMPLE), (1.0, 1.0), true);
        if let Some((corner, to)) = s.dropped {
            (l.anchor, l.offset_x, l.offset_y) = (corner.into(), to.x, to.y);
        }
        for (id, r) in s.blocks {
            let Some(i) = l.widgets.iter().position(|w| w.id == id) else { continue };
            let r = r.expand(3.0).intersect(screen);
            let resp = ui.interact(r, ui.scope_id().with(("block", &id)), Sense::click()).on_hover_cursor(egui::CursorIcon::Grab);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, self.sel == i, block_name(t, &l.widgets[i]).0));
            let on = motion::on(ui.ctx(), resp.id.with("on"), self.sel == i, motion::FAST);
            let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            let edge = Color32::from_white_alpha(70).gamma_multiply(hot).lerp_to_gamma(P.corona, on);
            ui.painter().rect_stroke(r, 4.0, Stroke::new(1.0 + 0.4 * on, edge), StrokeKind::Outside);
            if resp.clicked() {
                (self.sel, self.tab) = (i, Tab::Block);
            }
        }
        skies(ui, t, screen, &mut self.sky, live.is_some(), &self.draft.anchor);
    }
    /// The blocks, in the order they are drawn.
    fn list(&mut self, ui: &mut Ui, t: &I18n) {
        let l = &mut self.draft;
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.horizontal(|ui| {
            ui::section(ui, t.t("ovle.blocks"));
            ui::at_right(ui, |ui| {
                let r = ui.add_enabled_ui(l.widgets.len() < 60, |ui| ui::act(ui, "Plus", t.tx("Adicionar", "Add"), true)).inner;
                egui::Popup::menu(&r).show(|ui| {
                    ui.set_min_width(190.0);
                    for k in KINDS {
                        if ui.add(egui::Button::image_and_text(ui::icon_image(kind_icon(k), 15.0, P.soft), kind_name(t, k))).clicked() {
                            let at = (self.sel + 1).min(l.widgets.len());
                            l.widgets.insert(at, Widget::new(k));
                            (self.sel, self.tab) = (at, Tab::Block);
                        }
                    }
                });
            });
        });
        ui.add_space(5.0);
        let count = l.widgets.len();
        let mut act: Option<(usize, i32)> = None;
        for (i, w) in l.widgets.iter_mut().enumerate() {
            let (name, kind) = block_name(t, w);
            let r = ui::row(ui, ("list", &w.id), &name, self.sel == i, 44.0, |ui| {
                // the buttons of the others only show under the mouse: a list of names, not of buttons
                let mine = self.sel == i || ui.rect_contains_pointer(ui.max_rect());
                ui::at_right(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if mine {
                        for (icon, key, d, ok) in [("Trash2", "ovle.remove", 0, true), ("ChevronDown", "ovle.down", 1, i + 1 < count), ("ChevronUp", "ovle.up", -1, i > 0)] {
                            if ui.add_enabled_ui(ok, |ui| ui::icon_button(ui, icon, t.t(key))).inner.clicked() {
                                act = Some((i, d));
                            }
                        }
                    }
                    if mine || w.hidden {
                        let (icon, name) = if w.hidden { ("EyeOff", t.tx("Mostrar", "Show")) } else { ("Eye", t.t("ovle.hide")) };
                        if ui::icon_button(ui, icon, name).clicked() {
                            w.hidden = !w.hidden;
                        }
                    }
                });
                if w.hidden {
                    ui.set_opacity(0.5);
                }
                ui::icon(ui, kind_icon(&w.kind), 16.0, P.violet);
                ui.add_space(3.0);
                ui::lines(ui, &name, &kind);
            });
            if r.clicked() {
                (self.sel, self.tab) = (i, Tab::Block);
            }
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
    }
    fn tabs(&mut self, ui: &mut Ui, t: &I18n) {
        ui::tabs(ui, &mut self.tab, &[(Tab::Block, t.t("ovle.tab.block")), (Tab::Theme, t.t("ovle.tab.theme")), (Tab::Position, t.t("ovle.tab.position")), (Tab::Css, "CSS")]);
        let l = &mut self.draft;
        match self.tab {
            Tab::Block => match l.widgets.get_mut(self.sel) {
                Some(w) => {
                    ui.push_id(&w.id.clone(), |ui| block(ui, t, w, &l.theme));
                }
                None => {
                    ui::help(ui, t.t("ovle.pick"));
                }
            },
            Tab::Theme => look(ui, t, &mut l.theme),
            Tab::Position => {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(230.0);
                        if places(ui, t, &mut l.anchor, 230.0) {
                            let m = crate::hud::margin(&l.anchor, &l.theme.shape);
                            (l.offset_x, l.offset_y) = (m.x, m.y);
                        }
                        offsets(ui, t, &mut l.offset_x, &mut l.offset_y);
                    });
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().min(280.0));
                        level(ui, t.t("ovle.scale"), &mut l.scale, 0.4..=4.0);
                        ui.add_space(6.0);
                        level(ui, t.t("ovle.opacity"), &mut l.opacity, 0.1..=1.0);
                    });
                });
            }
            Tab::Css => css_tab(ui, t, l),
        }
    }
}
fn kind_icon(k: &str) -> &'static str {
    match k {
        "metrics" => "SlidersHorizontal",
        "value" => "Hash",
        "graph" => "Activity",
        "dials" => "Gauge",
        "bars" => "BarChart",
        "stats" => "History",
        "text" => "Type",
        "separator" => "Minus",
        _ => "Expand",
    }
}
fn kind_name<'a>(t: &'a I18n, k: &'a str) -> &'a str {
    match k {
        "dials" => t.tx("Mostradores", "Dials"),
        "metrics" => t.t("ovle.t.metrics"),
        "value" => t.t("ovle.t.value"),
        "graph" => t.t("ovle.t.graph"),
        "bars" => t.t("ovle.t.bars"),
        "stats" => t.t("ovle.t.stats"),
        "text" => t.t("ovle.t.text"),
        "separator" => t.t("ovle.t.separator"),
        _ => t.t("ovle.t.spacer"),
    }
}
/// Which one it is, and what: "GPU", "Linha de métricas". The second is empty when there is nothing more to say.
fn block_name(t: &I18n, w: &Widget) -> (String, String) {
    let own = [&w.label, &w.title, &w.text].into_iter().find(|s| !s.is_empty()).cloned();
    let read = || w.items.first().map(|i| &i.metric).or(Some(&w.metric)).and_then(|m| layout::metric(m)).map(|m| layout::name(t, m));
    let line = || w.series.first().map(|s| t.t(&format!("ovle.s.{}", s.source)).to_string());
    let kind = kind_name(t, &w.kind).to_string();
    match own.or_else(read).or_else(line) {
        Some(n) => (n, kind),
        None => (kind, String::new()),
    }
}

/// The free CSS, and the parts of it that are not drawn.
fn css_tab(ui: &mut Ui, t: &I18n, l: &mut Layout) {
    ui::help(ui, t.t("ovle.cssHelp"));
    let names = ["#box.custom", ".w-metrics .lbl", ".val", ".unit", ".val.warn", ".val.bad", ".w-graph"].map(String::from).into_iter().chain(l.widgets.iter().map(|w| format!("#w-{}", w.id)));
    let mut add = None;
    ui.horizontal_wrapped(|ui| for n in names {
        if ui::small(ui, egui::RichText::new(&n).monospace()).clicked() {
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
        if clear && !v.is_empty() && ui::icon_button(ui, "RotateCcw", t.t("ovle.resetColor")).clicked() {
            v.clear();
        }
    });
}
fn colour_opt(ui: &mut Ui, t: &I18n, label: &str, v: &mut Option<String>, default: &str) {
    let mut s = v.clone().unwrap_or_default();
    colour(ui, t, label, &mut s, default, true);
    if s != v.as_deref().unwrap_or("") {
        *v = Some(s).filter(|s| !s.is_empty());
    }
}
fn number(ui: &mut Ui, t: &I18n, key: &str, v: &mut Option<f32>, default: f32, r: std::ops::RangeInclusive<f32>) {
    let mut x = v.unwrap_or(default);
    field(ui, t.t(key), |ui| ui.add(overlay_page::digits(t, &mut x, 1).range(r)));
    if x != v.unwrap_or(default) {
        *v = Some(x);
    }
}
fn metric_box(ui: &mut Ui, t: &I18n, id: impl egui::AsIdSalt, v: &mut String) {
    let name = |k: &str| layout::metric(k).map_or(k.to_string(), |m| layout::name(t, m));
    let now = name(v);
    ui::combo(id).width(210.0).height(360.0).selected_text(&now).show_ui(ui, |ui| {
        let mut group = "";
        for m in METRICS.iter() {
            if m.group != group {
                group = m.group;
                ui.weak(t.t(&format!("ovle.group.{group}")));
            }
            ui::choice(ui, v, m.id.clone(), layout::name(t, m));
        }
    }).response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, now.as_str()));
}
/// Fields of one value. An empty box means the default.
fn value(ui: &mut Ui, t: &I18n, i: &mut Item, th: &Theme, size: Option<f32>) {
    let m = layout::metric(&i.metric);
    let text = |ui: &mut Ui, label: &str, hint: &str, v: &mut Option<String>, or: &str, max: usize| {
        // an empty one is hidden, and a space says it: the box shows the space, or it would look like the usual unit
        let mut s = match v {
            Some(s) if s.is_empty() => " ".into(),
            _ => v.clone().unwrap_or_default(),
        };
        let mut typed = false;
        field(ui, label, |ui| {
            let r = ui.add(TextEdit::singleline(&mut s).hint_text(or).desired_width(110.0).char_limit(max)).on_hover_text(hint);
            typed = r.changed();
            r
        });
        if typed {
            *v = Some(s).filter(|s| !s.is_empty());
        }
    };
    text(ui, t.t("ovle.unit"), t.t("ovle.unitHint"), &mut i.unit, m.map_or("", |m| m.unit), 12);
    text(ui, t.t("ovle.prefix"), "", &mut i.prefix, m.map_or("", |m| m.prefix), 16);
    number(ui, t, "ovle.decimals", &mut i.decimals, m.map_or(0.0, |m| m.digits as f32), 0.0..=3.0);
    i.decimals = i.decimals.map(f32::round);
    number(ui, t, "ovle.fontSize", &mut i.size, size.unwrap_or(th.font_size), 6.0..=160.0);
    colour_opt(ui, t, t.t("ovle.color"), &mut i.color, &th.color);
    let tone = i.warn.zip(i.bad).or(m.and_then(|m| m.tone));
    let mut on = tone.is_some();
    let own = i.warn.is_some() && i.bad.is_some();
    // the built-in limits of a metric can be changed, not turned off
    if ui.add_enabled(own || !on, ui::Check::new(&mut on, t.tx("Mudar de cor por limite", "Change colour by limit"))).changed() {
        (i.warn, i.bad) = if on { (Some(80.0), Some(95.0)) } else { (None, None) };
    }
    if let Some((mut w, mut b)) = tone {
        field(ui, t.t("ovle.warn"), |ui| ui.add(overlay_page::digits(t, &mut w, 2)).on_hover_text(t.t("ovle.warnHint")));
        field(ui, t.t("ovle.bad"), |ui| ui.add(overlay_page::digits(t, &mut b, 2)).on_hover_text(t.t("ovle.badHint")));
        if Some((w, b)) != tone {
            (i.warn, i.bad) = (Some(w), Some(b));
        }
    }
}
/// A few words or pictures of which one is on.
fn few(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        tag(ui, label);
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal_wrapped(add);
    });
}
/// Something in a list of the block, with a way to take it out.
fn removable<T>(ui: &mut Ui, t: &I18n, all: &mut Vec<T>, least: usize, mut each: impl FnMut(&mut Ui, usize, &mut T)) {
    let (mut gone, free) = (None, all.len() > least);
    for (n, x) in all.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            each(ui, n, x);
            if ui.add_enabled_ui(free, |ui| ui::icon_button(ui, "X", t.t("ovle.remove"))).inner.clicked() {
                gone = Some(n);
            }
        });
    }
    gone.map(|n| all.remove(n));
}
fn on_off(ui: &mut Ui, v: &mut Option<bool>, name: &str, default: bool) {
    let mut on = v.unwrap_or(default);
    if ui::check(ui, &mut on, name).changed() {
        *v = Some(on);
    }
}
fn block(ui: &mut Ui, t: &I18n, w: &mut Widget, th: &Theme) {
    ui.horizontal(|ui| {
        ui::icon(ui, kind_icon(&w.kind), 17.0, P.violet);
        ui::section(ui, kind_name(t, &w.kind));
    });
    ui.add_space(4.0);
    let line = |ui: &mut Ui, label: &str, v: &mut String, max: usize| field(ui, label, |ui| ui.add(TextEdit::singleline(v).desired_width(210.0).char_limit(max)));
    match w.kind.clone().as_str() {
        "metrics" => {
            line(ui, t.t("ovle.label"), &mut w.label, 24);
            colour(ui, t, t.t("ovle.labelColor"), &mut w.label_color, &th.label_color, true);
            few(ui, t.tx("Ícone", "Icon"), |ui| {
                if ui::pick(ui, w.icon.is_empty(), t.tx("Nenhum", "None")).clicked() {
                    w.icon.clear();
                }
                for i in ICONS {
                    let r = ui::pick(ui, w.icon == i, ui::icon_image(i, 15.0, if w.icon == i { P.strong } else { P.soft }));
                    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, w.icon == i, i));
                    if r.clicked() {
                        w.icon = i.into();
                    }
                }
            });
            ui.horizontal(|ui| {
                tag(ui, t.tx("Barra de nível", "Level bar"));
                let now = layout::metric(&w.meter).map_or(t.tx("Nenhuma", "None").to_string(), |m| layout::name(t, m));
                ui::combo("meter").width(210.0).selected_text(&now).show_ui(ui, |ui| {
                    ui::choice(ui, &mut w.meter, String::new(), t.tx("Nenhuma", "None"));
                    for m in METRICS.iter().filter(|m| matches!(m.unit, "%" | "°C")) {
                        ui::choice(ui, &mut w.meter, m.id.clone(), layout::name(t, m));
                    }
                }).response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, now.as_str()));
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t.tx("Valores", "Values")).font(theme::medium(12.5)).color(P.soft));
            for (n, i) in w.items.iter_mut().enumerate() {
                ui::fold(layout::metric(&i.metric).map_or(i.metric.clone(), |m| layout::name(t, m))).id_salt(("look", n)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        tag(ui, t.tx("Leitura", "Reading"));
                        metric_box(ui, t, ("item", n), &mut i.metric);
                    });
                    value(ui, t, i, th, None);
                    if ui::act(ui, "Trash2", t.t("ovle.remove"), true).clicked() {
                        i.metric.clear();
                    }
                });
            }
            w.items.retain(|i| !i.metric.is_empty());
            if ui::act(ui, "Plus", t.t("ovle.addValue"), w.items.len() < 12).clicked() {
                w.items.push(Item { metric: "gpu.load".into(), ..Default::default() });
            }
        }
        "value" => {
            ui.horizontal(|ui| {
                tag(ui, t.tx("Leitura", "Reading"));
                metric_box(ui, t, "metric", &mut w.metric);
            });
            line(ui, t.t("ovle.label"), &mut w.label, 24);
            ui::check(ui, &mut w.stack, t.tx("Rótulo em cima do número", "Label over the number"));
            let mut i = w.item();
            value(ui, t, &mut i, th, Some(28.0));
            w.set_item(i);
        }
        "graph" => {
            line(ui, t.t("ovle.gtitle"), &mut w.title, 30);
            removable(ui, t, &mut w.series, 1, |ui, n, s| {
                tag(ui, if n == 0 { t.tx("Linhas", "Lines") } else { "" });
                let now = t.t(&format!("ovle.s.{}", s.source)).to_string();
                ui::combo(("series", n)).width(210.0).selected_text(&now).show_ui(ui, |ui| {
                    for (id, ..) in SERIES {
                        ui::choice(ui, &mut s.source, id.into(), t.t(&format!("ovle.s.{id}")));
                    }
                }).response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, now.as_str()));
                let mut c = layout::color(&s.color).unwrap_or(Color32::WHITE);
                if ui.color_edit_button_srgba(&mut c).changed() {
                    s.color = c.to_hex();
                }
            });
            ui.horizontal(|ui| {
                tag(ui, "");
                if ui::act(ui, "Plus", t.t("ovle.addSeries"), w.series.len() < 4).clicked() {
                    w.series.push(Line { source: "gpu.load".into(), color: "#4ade80".into() });
                }
            });
            number(ui, t, "ovle.height", &mut w.height, 40.0, 1.0..=200.0);
            number(ui, t, "ovle.width", &mut w.width, 0.0, 0.0..=1200.0);
            number(ui, t, "ovle.lineWidth", &mut w.line_width, 1.5, 0.5..=6.0);
            ui.horizontal_wrapped(|ui| {
                on_off(ui, &mut w.fill, t.t("ovle.fill"), false);
                on_off(ui, &mut w.info, t.t("ovle.info"), true);
                on_off(ui, &mut w.grid, t.t("ovle.grid"), true);
                ui::check(ui, &mut w.marks, t.tx("Marcar engasgos", "Mark stutters"));
            });
        }
        "dials" => few(ui, t.tx("Partes", "Parts"), |ui| {
            for (id, name, ..) in PARTS {
                let on = w.keys.iter().any(|k| k == id);
                if ui::pick(ui, on, name).clicked() {
                    w.keys.retain(|k| k != id);
                    if !on {
                        w.keys.push(id.into());
                    }
                }
            }
        }),
        "bars" => {
            line(ui, t.t("ovle.gtitle"), &mut w.title, 30);
            number(ui, t, "ovle.height", &mut w.height, 26.0, 1.0..=200.0);
            colour_opt(ui, t, t.t("ovle.barColor"), &mut w.color, "#60a5fa");
            colour_opt(ui, t, t.t("ovle.barWarn"), &mut w.warn_color, "#fbbf24");
            colour_opt(ui, t, t.t("ovle.barBad"), &mut w.bad_color, "#f87171");
        }
        "stats" => {
            number(ui, t, "ovle.columns", &mut w.columns, 2.0, 1.0..=4.0);
            w.columns = w.columns.map(f32::round);
            removable(ui, t, &mut w.keys, 1, |ui, n, k| metric_box(ui, t, ("key", n), k));
            if ui::act(ui, "Plus", t.t("ovle.addValue"), w.keys.len() < 24).clicked() {
                w.keys.push("session.avgFps".into());
            }
        }
        "text" => {
            line(ui, t.t("ovle.text"), &mut w.text, 120);
        }
        "spacer" => number(ui, t, "ovle.height", &mut w.height, 6.0, 1.0..=200.0),
        _ => {
            ui::help(ui, t.tx("Uma linha entre dois blocos.", "A line between two blocks."));
        }
    }
    if matches!(w.kind.as_str(), "spacer" | "separator") {
        return;
    }
    ui::fold(t.t("ovle.style")).show(ui, |ui| {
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
fn look(ui: &mut Ui, t: &I18n, th: &mut Theme) {
    few(ui, t.tx("Forma", "Shape"), |ui| {
        for (s, name) in SHAPES.into_iter().zip([t.tx("Caixa", "Box"), t.tx("Corte", "Cut"), t.tx("Pílula", "Pill"), t.tx("Presa à borda", "Hangs from the edge")]) {
            ui::choice(ui, &mut th.shape, s.into(), name);
        }
    });
    few(ui, t.t("ovle.direction"), |ui| {
        for d in ["column", "row"] {
            ui::choice(ui, &mut th.direction, d.into(), t.t(&format!("ovle.{d}")));
        }
    });
    few(ui, t.t("ovle.font"), |ui| {
        let mono = css::is_mono(&th.font_family);
        for (on, name, css) in [(false, t.tx("Normal", "Regular"), r#""Segoe UI", system-ui, sans-serif"#.to_string()), (true, t.tx("Largura fixa", "Fixed width"), Theme::default().font_family)] {
            if ui::pick(ui, mono == on, name).clicked() && mono != on {
                th.font_family = css;
            }
        }
    });
    ui.add_space(4.0);
    let d = Theme::default();
    let boxed = th.shape.is_empty();
    // a colour with its button asks for 236: with more between the columns they do not fit in the smallest window
    ui.spacing_mut().item_spacing.x = 26.0;
    ui.columns(2, |cols| {
        cols.iter_mut().for_each(|c| c.spacing_mut().item_spacing.x = 8.0);
        let ui = &mut cols[0];
        for (v, k, r, on) in [(&mut th.font_size, "ovle.fontSize", 6.0..=64.0, true), (&mut th.padding, "ovle.padding", 0.0..=60.0, true), (&mut th.gap, "ovle.gap", 0.0..=40.0, true), (&mut th.radius, "ovle.radius", 0.0..=60.0, boxed)] {
            ui.add_enabled_ui(on, |ui| field(ui, t.t(k), |ui| ui.add(overlay_page::digits(t, v, 1).range(r))));
        }
        level(ui, t.t("ovle.bgOpacity"), &mut th.background_opacity, 0.0..=1.0);
        ui.add_space(4.0);
        ui::check(ui, &mut th.text_shadow, t.t("ovle.textShadow"));
        let ui = &mut cols[1];
        for (v, k, d) in [(&mut th.color, "ovle.color", &d.color), (&mut th.label_color, "ovle.labelColor", &d.label_color), (&mut th.unit_color, "ovle.unitColor", &d.unit_color), (&mut th.background, "ovle.background", &d.background), (&mut th.good, "ovle.good", &d.good), (&mut th.warn, "ovle.warnColor", &d.warn), (&mut th.bad, "ovle.badColor", &d.bad)] {
            colour(ui, t, t.t(k), v, d, false);
        }
        if !boxed {
            colour(ui, t, t.tx("Cor da borda", "Edge colour"), &mut th.light, "#f7f7f5", true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::shots;
    use egui_kittest::kittest::Queryable;
    /// What each part of it looks like, only with a folder in `DH_RASTER`.
    #[test]
    fn pictures() {
        if std::env::var_os("DH_RASTER").is_none() {
            return;
        }
        for (name, from, sel, tab) in [("block", "dh-compact", 3, Tab::Block), ("value", "dh-stream", 0, Tab::Block), ("graph", "dh-smooth", 1, Tab::Block), ("theme", "dh-full", 0, Tab::Theme), ("place", "dh-bar", 0, Tab::Position), ("css", "neon", 0, Tab::Css)] {
            shots::rooms(&format!("ed-{name}"), "overlay", |t| {
                let mut c = Config::default();
                c.settings.layout = from.into();
                (Editor { sel, tab, ..Editor::open(t, &mut c) }, c)
            }, |(e, c), ui, t| _ = e.show(ui, t, c, None));
        }
        for (name, from, sel, tab, lang) in [("line", "dh-compact", 3, Tab::Block, dh_core::i18n::Lang::Pt), ("graph", "dh-smooth", 1, Tab::Block, dh_core::i18n::Lang::Pt), ("theme-en", "dh-full", 0, Tab::Theme, dh_core::i18n::Lang::En), ("place", "dh-bar", 0, Tab::Position, dh_core::i18n::Lang::Pt), ("css", "neon", 0, Tab::Css, dh_core::i18n::Lang::Pt)] {
            let (t, mut c) = (I18n::new(lang), Config::default());
            c.settings.layout = from.into();
            let mut e = Editor { sel, tab, ..Editor::open(&t, &mut c) };
            let size = [1060, 1000];
            let px = shots::frame(size, 1.0, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0, P.panel);
                ui::set_here(ui.ctx(), ui::Here { id: "overlay", icon: "Overlay", tint: P.violet });
                ui.scope_builder(egui::UiBuilder::new().max_rect(ui.max_rect().shrink(17.0)), |ui| e.show(ui, &t, &mut c, None));
            });
            shots::save(&format!("editor-{name}"), size, &px);
        }
    }
    /// Going through every tab and every block to look at them is not an edit, whatever the layout has.
    #[test]
    fn looking_changes_nothing() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let mut all: Vec<Layout> = layout::PRESETS.into_iter().chain(layout::READY.map(|r| r.0)).map(layout::ready).collect();
        // the ends of what a shared code may bring
        for v in [-1e9f32, 1e9] {
            let mut l = layout::ready("dh-full");
            l.widgets = layout::KINDS.map(|k| Widget { height: Some(v), width: Some(v), line_width: Some(v), columns: Some(v), size: Some(v), decimals: Some(v), unit: Some(String::new()), prefix: Some(String::new()), color: Some(String::new()), ..Widget::new(k) }).to_vec();
            (l.theme.font_size, l.theme.padding, l.theme.gap, l.theme.radius, l.scale, l.opacity, l.offset_x) = (v, v, v, v, v, v, v);
            all.push(l.checked());
        }
        let mut bad = vec![];
        for l in all {
            let mut c = Config::default();
            (c.layouts, c.active) = (vec![l.clone()], l.id.clone());
            c.settings.layout = "custom".into();
            let mut e = Editor::open(&t, &mut c);
            let was = e.draft.clone();
            for (tab, sel) in [(Tab::Theme, 0), (Tab::Position, 0), (Tab::Css, 0)].into_iter().chain((0..was.widgets.len()).map(|n| (Tab::Block, n))) {
                (e.tab, e.sel) = (tab, sel);
                shots::frame([1100, 1300], 1.0, |ui| _ = e.show(ui, &t, &mut c, None));
                if e.draft != was {
                    let (a, b) = (serde_json::to_string(&was).unwrap(), serde_json::to_string(&e.draft).unwrap());
                    let n = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
                    let cut = |s: &str| s.chars().skip(n.saturating_sub(40)).take(90).collect::<String>();
                    bad.push(format!("{} {} {:?}: {} -> {}", l.id, tab as u8, was.widgets.get(sel).map(|w| &w.id), cut(&a), cut(&b)));
                    e.draft = was.clone();
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
    /// Add a block, save and use it: only then the settings change.
    #[test]
    fn edit_and_use() {
        let t = I18n::new(dh_core::i18n::Lang::En);
        let mut c = Config::default();
        let e = Editor::open(&t, &mut c);
        let before = e.draft.widgets.len();
        assert!(c.layouts.is_empty() && e.draft.name == "Compact (copy)", "{}", e.draft.name);
        let mut ready = false;
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1100.0, 1300.0)).build_ui_state(move |ui, s: &mut (Editor, Config, bool)| {
            if !ready {
                egui_extras::install_image_loaders(ui.ctx());
                dh_core::theme::install(ui.ctx());
                ready = true;
                return;
            }
            s.2 |= s.0.show(ui, &t, &mut s.1, None);
        }, (e, c, false));
        h.run_steps(4);
        h.get_by_label("Add").click();
        h.run_steps(3);
        h.get_by_label("Per-thread bars").click();
        h.run_steps(3);
        for tab in ["Theme", "Position", "CSS", "Block"] {
            h.get_by_label(tab).click();
            h.run_steps(3);
        }
        assert!(h.state().1.layouts.is_empty(), "not saved yet");
        // leaving asks first
        h.get_by_label("Back").click();
        h.run_steps(3);
        assert!(h.state().0.leave && !h.state().2);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        h.get_by_label("Save and use").click();
        h.run_steps(3);
        let c = &h.state().1;
        assert_eq!((c.layouts[0].widgets.len(), c.layouts[0].widgets[1].kind.as_str(), c.settings.layout.as_str()), (before + 1, "bars", "custom"));
        assert_eq!(c.own().map(|l| &l.id), Some(&h.state().0.draft.id));
        h.get_by_label("Back").click();
        h.run_steps(3);
        assert!(h.state().2, "nothing to lose: it closes");
    }
}
