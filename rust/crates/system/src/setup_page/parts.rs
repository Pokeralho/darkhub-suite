//! What this PC is made of, and the official page of each maker. Drivers are looked for in the Driver Center.
use crate::pieces::{self, Card, card};
use crate::setup;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, links::Link, motion, sys};
use eframe::egui::{self, FontId, Layout, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};

#[derive(Default)]
pub struct Parts {
    list: Option<Result<Vec<setup::Card>, String>>,
    read: Job<Result<Vec<setup::Card>, String>>,
}

impl Parts {
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.list.is_none() && !self.read.running() {
            self.read.start(ui.ctx(), setup::parts);
        }
        if let Some(r) = self.read.poll() {
            self.list = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        let tint = ui::here(ui.ctx()).tint;
        pieces::hero(ui, tint, "Cpu", None, t.tx("Drivers em dia, sem procurar um por um", "Drivers up to date, without hunting for each one"), t.tx("A Central de drivers vê o que está velho, baixa do fabricante e instala.", "The Driver center sees what is old, gets it from the maker and installs it."), |ui| {
            if ui::go(ui, "ArrowRight", t.tx("Abrir a Central de drivers", "Open the Driver center"), true).clicked() {
                *cx.go = Some("driver");
            }
        });
        ui.add_space(8.0);
        ui::section(ui, t.tx("Este PC", "This PC"));
        let s = cx.sensors.snapshot();
        let mut l = vec![];
        if s.ready {
            l.push(setup::Card { icon: "Cpu", kind: ("Processador", "Processor"), name: s.cpu_name.clone(), detail: s.cores_physical.map_or(String::new(), |n| format!("{n} {}", t.tx("núcleos", "cores"))), links: setup::cpu_links(&s.cpu_name) });
            l.extend(s.gpus.iter().map(|g| setup::Card { icon: "Gpu", kind: ("Placa de vídeo", "Graphics card"), name: g.name.clone(), detail: format!("driver {}", if g.driver.is_empty() { "--" } else { &g.driver }), links: setup::gpu_links(&g.name) }));
        }
        let more = self.list.as_ref().and_then(|r| r.as_ref().ok()).map_or(&[] as &[setup::Card], Vec::as_slice);
        let (board, rest): (Vec<_>, Vec<_>) = more.iter().partition(|c| c.kind.1 == "Motherboard");
        let drives: Vec<setup::Card> = s.drives.iter().map(|d| setup::Card { icon: "HardDrive", kind: ("Disco", "Disk"), name: d.model.clone(), detail: format!("{} · {}", d.bus, d.size.map_or("--".into(), |b| t.bytes(b as f64))), links: &[] }).collect();
        let all: Vec<&setup::Card> = l.iter().chain(board).chain(rest).chain(&drives).collect();
        let waits = if self.list.is_none() { 4 } else { 0 };
        ui::grid(ui, 300.0, all.len() + waits, |ui, n| match all.get(n) {
            Some(c) => part(ui, t, c),
            None => _ = ui::skeleton(ui, vec2(ui.available_width(), TALL)),
        });
        if let Some(Err(e)) = &self.list && ui::waiting(ui, t, Some(&format!("{} {}", t.t("setuphub.failedHardware"), crate::explain(t, e))), 0, 0.0) {
            self.list = None;
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Bibliotecas", "Libraries"));
            ui::tip(ui, t.t("setuphub.runtimesDesc"));
        });
        ui::grid(ui, 236.0, setup::RUNTIMES.len(), |ui, n| {
            let (name, url) = setup::RUNTIMES[n];
            let site = url.split('/').nth(2).unwrap_or_default().trim_start_matches("www.");
            if card(ui, Card::new("Layers", P.lime, name, site)).on_hover_text(url).clicked() {
                sys::open_url(url);
            }
        });
    }
}

const TALL: f32 = 74.0;
/// One part: what it is and, at the right, the page of its maker.
fn part(ui: &mut Ui, t: &I18n, c: &setup::Card) {
    motion::staged(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let g = Rect::from_min_size(pos2(r.left() + 14.0, r.center().y - 20.0), Vec2::splat(40.0));
        ui::glyph_at(ui, c.icon, ui::here(ui.ctx()).tint, g, 0.0);
        let mut right = ui.new_child(UiBuilder::new().id_salt("links").max_rect(r.shrink(10.0)).layout(Layout::right_to_left(egui::Align::Center)));
        links(&mut right, c.links);
        if let Some(url) = c.search() && ui::icon_button(&mut right, "Search", t.tx("Procurar os drivers desta placa na internet", "Look for the drivers of this board on the web")).clicked() {
            sys::open_url(&url);
        }
        let wide = right.min_rect().left().min(r.right() - 10.0) - g.right() - 20.0;
        let x = g.right() + 11.0;
        let kind = ui::text_in(ui, &if c.detail.is_empty() { t.tx(c.kind.0, c.kind.1).to_string() } else { format!("{} · {}", t.tx(c.kind.0, c.kind.1), c.detail) }, FontId::proportional(11.5), P.muted, wide, 1);
        let name = ui::text_in(ui, if c.name.is_empty() { "--" } else { &c.name }, theme::semibold(13.0), P.strong, wide, 2);
        let y = r.center().y - (name.size().y + 3.0 + kind.size().y) / 2.0;
        let below = y + name.size().y + 3.0;
        ui.painter().galley(pos2(x, y), name, P.strong);
        ui.painter().galley(pos2(x, below), kind, P.muted);
        ui.interact(r, ui.scope_id().with("part"), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{}: {}. {}", t.tx(c.kind.0, c.kind.1), c.name, c.detail)));
    });
}
fn links(ui: &mut Ui, l: &[Link]) {
    match l {
        [] => {}
        [(n, u)] => {
            if ui::icon_button(ui, "ExternalLink", n).clicked() {
                sys::open_url(u);
            }
        }
        l => {
            let r = ui::icon_button(ui, "ExternalLink", "Sites");
            egui::Popup::menu(&r).show(|ui| {
                for (n, u) in l {
                    if ui.button(*n).on_hover_text(*u).clicked() {
                        sys::open_url(u);
                    }
                }
            });
        }
    }
}
