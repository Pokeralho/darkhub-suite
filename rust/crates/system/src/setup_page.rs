//! Post-install: programs in bulk, this PC's parts with their drivers, and the parts of Windows that are gone.
mod components;
mod parts;

use crate::pieces::{self, Card, card, many};
use crate::setup::{self, App, Category, PRESETS, Seen, There};
use crate::winget::{self, Outcome};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::work::Stream;
use dh_core::{Cx, activity, motion, nav, sys, ui};
use dh_optimizer::icon::Icons;
use eframe::egui::{self, Align, Color32, FontId, Id, Label, Layout, Rect, Response, RichText, Role, Sense, Shape, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Apps,
    Drivers,
    Components,
}

/// How far a program of the round is.
#[derive(Debug, PartialEq)]
enum Step {
    Waits,
    Runs(Instant),
    Done(Outcome),
}
/// What the installation tells while it works. The numbers are places in the round.
enum News {
    Starts(usize),
    Says(String),
    Ends(usize, Outcome),
}
#[derive(PartialEq)]
enum Question {
    Install,
    Cut,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    search: String,
    picked: BTreeSet<&'static str>,
    /// What is on this PC already. None: not looked yet.
    there: Option<There>,
    look: Stream<Seen>,
    no_winget: bool,
    icons: Icons,
    /// The icons that came with DarkHub, each one decoded when it first shows.
    packed: HashMap<String, Option<egui::TextureHandle>>,
    /// The round that is going on, or the last one until it is closed.
    queue: Vec<(&'static str, Step)>,
    work: Stream<News>,
    log: Vec<String>,
    /// Ends the round after the program that is being installed.
    after: Arc<AtomicBool>,
    /// Cuts the installer that is running.
    cut: Arc<AtomicBool>,
    ask: Option<Question>,
    shop: Shop,
    parts: parts::Parts,
    components: components::Components,
}

/// Where in the long list of programs the person is.
#[derive(Default)]
struct Shop {
    /// The category that is lit in the list at the left.
    at: usize,
    /// The one that the last frame had at the top.
    top: usize,
    /// Asked for in the list: scroll there. Until it arrives the ones in between do not light up.
    jump: Option<usize>,
    until: Option<Instant>,
    tall: f32,
}

/// A program of the list, at its narrowest, and the room between two.
const CARD: Vec2 = vec2(236.0, 70.0);
const GAP: f32 = 10.0;

/// Every category, what anybody needs after a fresh Windows first.
const ORDER: [&str; 17] = ["browsers", "communication", "gaming", "media", "office", "cloud", "utilities", "compression", "design", "video", "audio", "cad", "dev", "runtimes", "drivers", "disks", "diagnostics"];
static SHELVES: LazyLock<Vec<&'static Category>> = LazyLock::new(|| ORDER.iter().filter_map(|k| setup::CATALOG.iter().find(|c| short(&c.key) == *k)).collect());
fn short(key: &str) -> &str {
    key.trim_start_matches("setuphub.cat.")
}
fn shelf<'a>(t: &'a I18n, key: &str) -> (&'static str, Color32, &'a str) {
    match short(key) {
        "browsers" => ("Globe", P.sky, t.tx("Navegadores", "Browsers")),
        "communication" => ("Send", P.lime, t.tx("Conversa", "Chat")),
        "gaming" => ("Gamepad2", P.violet, t.tx("Jogos", "Games")),
        "media" => ("PlayCircle", P.rose, t.tx("Vídeo e música", "Video and music")),
        "office" => ("FileText", P.teal, t.tx("Escritório e PDF", "Office and PDF")),
        "cloud" => ("Cloud", P.sky, t.tx("Nuvem", "Cloud")),
        "utilities" => ("Wand", P.peach, t.tx("Utilidades", "Utilities")),
        "compression" => ("FileArchive", P.lime, t.tx("Compactadores", "Archivers")),
        "design" => ("Palette", P.rose, t.tx("Imagem e design", "Pictures and design")),
        "video" => ("Film", P.violet, t.tx("Edição de vídeo", "Video editing")),
        "audio" => ("Headphones", P.teal, t.tx("Áudio", "Audio")),
        "cad" => ("Package", P.peach, t.tx("3D e CAD", "3D and CAD")),
        "dev" => ("Code", P.sky, t.tx("Programação", "Coding")),
        "runtimes" => ("Layers", P.lime, t.tx("Bibliotecas", "Libraries")),
        "drivers" => ("Eraser", P.rose, t.tx("Drivers e limpeza", "Drivers and cleaning")),
        "disks" => ("HardDrive", P.teal, t.tx("Discos e backup", "Disks and backup")),
        _ => ("Activity", P.peach, t.tx("Diagnóstico", "Diagnostics")),
    }
}

pub fn result_text(t: &I18n, o: &Outcome) -> (String, Color32) {
    let s = |pt, en| t.tx(pt, en).to_string();
    match o {
        Outcome::Ok => (s("Instalado agora", "Installed now"), P.ok),
        Outcome::Installed => (s("Já estava instalado e em dia", "Already installed and up to date"), P.ok),
        Outcome::Reboot => (s("Instalado; reinicie o PC para concluir", "Installed; restart the PC to finish"), P.warn),
        Outcome::RebootFirst => (s("Reinicie o PC e tente de novo", "Restart the PC and try again"), P.warn),
        Outcome::Hash => (s("O arquivo do fabricante mudou e ainda não confere com o catálogo do winget. Tente em alguns dias.", "The publisher's file changed and does not match winget's catalogue yet. Try again in a few days."), P.bad),
        Outcome::Store => (s("A Microsoft Store não respondeu", "Microsoft Store did not answer"), P.bad),
        Outcome::NotFound => (s("Não está mais no catálogo do winget", "No longer in winget's catalogue"), P.bad),
        Outcome::Cancelled => (s("Cancelado", "Cancelled"), P.muted),
        Outcome::Known(pt, en) => (s(pt, en), P.bad),
        Outcome::Failed(e) => (format!("{} {}", s("Falhou:", "Failed:"), crate::explain(t, e)), P.bad),
    }
}

fn describe<'a>(t: &'a I18n, a: &'static App) -> std::borrow::Cow<'a, str> {
    let k = format!("app.desc.{}", a.id);
    let d = t.t(&k);
    if d == k { a.desc.as_str().into() } else { d.to_string().into() }
}
fn name(id: &str) -> &str {
    setup::app(id).map_or(id, |a| &a.name)
}
fn ago(t: &I18n, at: Instant) -> String {
    match at.elapsed().as_secs() / 60 {
        0 => t.tx("há menos de 1 min", "for less than 1 min").into(),
        m => t.tx("há {n} min", "for {n} min").replace("{n}", &m.to_string()),
    }
}

impl Page {
    fn going(&self) -> bool {
        self.work.running()
    }
    fn step(&self, id: &str) -> Option<&Step> {
        self.queue.iter().find(|q| q.0 == id).map(|q| &q.1)
    }
    fn has(&self, id: &str) -> bool {
        self.there.as_ref().is_some_and(|l| l.contains_key(id))
    }
    /// The icon that Windows shows for a program that is here; until it is read, and for all the others, the one of DarkHub.
    fn icon(&mut self, ctx: &egui::Context, id: &str) -> Option<egui::TextureId> {
        let own = self.there.as_ref().and_then(|l| l.get(id)).and_then(|file| self.icons.get(file, 0).flatten());
        own.or_else(|| self.packed(ctx, id))
    }
    /// A 64 point PNG: cheap enough to decode while drawing, and only what is in sight asks for it.
    fn packed(&mut self, ctx: &egui::Context, id: &str) -> Option<egui::TextureId> {
        if !self.packed.contains_key(id) {
            let t = setup::icon(id).and_then(|png| eframe::icon_data::from_png_bytes(png).ok()).map(|i| {
                let pic = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
                // drawn at a third of its size: without the smaller copies it would shimmer
                ctx.load_texture(id, pic, egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR })
            });
            self.packed.insert(id.into(), t);
        }
        self.packed[id].as_ref().map(egui::TextureHandle::id)
    }

    // ---- the work

    fn listen(&mut self, ctx: &egui::Context, t: &I18n) {
        for s in self.look.poll() {
            match s {
                Seen::Winget(there) => self.no_winget = !there,
                Seen::There(l) => {
                    let all = self.there.get_or_insert_default();
                    for (id, icon) in l {
                        all.entry(id).or_insert(icon);
                    }
                }
            }
        }
        let was = self.going();
        for n in self.work.poll() {
            self.take(n);
        }
        if was && !self.going() {
            self.ended(t);
            self.look.start(ctx, setup::look);
        }
    }

    fn take(&mut self, n: News) {
        match n {
            News::Says(s) => self.log.push(s),
            News::Starts(n) => {
                self.log.push(format!("[{}/{}] {}", n + 1, self.queue.len(), self.queue[n].0));
                self.queue[n].1 = Step::Runs(Instant::now());
            }
            News::Ends(n, o) => {
                if o.good() {
                    self.picked.remove(self.queue[n].0); // what failed stays ticked, ready to try again
                    self.there.get_or_insert_default().entry(self.queue[n].0).or_default();
                }
                self.queue[n].1 = Step::Done(o);
            }
        }
    }

    fn ended(&mut self, t: &I18n) {
        for q in self.queue.iter_mut().filter(|q| !matches!(q.1, Step::Done(_))) {
            q.1 = Step::Done(Outcome::Failed(String::new())); // the thread died: nobody knows
        }
        let good: Vec<&str> = self.queue.iter().filter(|q| matches!(&q.1, Step::Done(o) if o.good())).map(|q| name(q.0)).collect();
        if !good.is_empty() {
            activity::add("setuphub", t.tx("Programas instalados", "Programs installed"), &good.join(", "));
        }
    }

    fn install(&mut self, ctx: &egui::Context) {
        let mut ids: Vec<&'static str> = self.picked.iter().copied().collect();
        // the others may need the libraries
        let library = |id: &str| setup::CATALOG.iter().any(|c| short(&c.key) == "runtimes" && c.apps.iter().any(|a| a.id == id));
        ids.sort_by_key(|i| !library(i));
        self.queue = ids.iter().map(|i| (*i, Step::Waits)).collect();
        self.log.clear();
        (self.after, self.cut) = Default::default();
        let (after, cut) = (self.after.clone(), self.cut.clone());
        self.work.start(ctx, move |out| {
            for (n, id) in ids.iter().enumerate() {
                let end = if after.load(Relaxed) {
                    Outcome::Cancelled
                } else {
                    out.send(News::Starts(n));
                    // an installer cut in the middle leaves a broken program: only the button that says so does it
                    winget::install(id, &cut, &mut |s| _ = out.send(News::Says(s)))
                };
                out.send(News::Ends(n, end));
            }
        });
    }

    // ---- the programs

    fn apps(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let busy = self.going();
        if self.no_winget && pieces::alert(ui, "Package", P.warn, t.tx("O winget não está neste Windows", "winget is not on this Windows"), t.tx("É ele que baixa e confere os programas. O DarkHub traz ele de volta.", "It downloads and checks the programs. DarkHub brings it back."), "Restore", t.tx("Trazer de volta", "Bring it back")) {
            self.tab = Tab::Components;
            self.components.restore("winget");
        }
        let s = cx.sensors.snapshot();
        // Windows shows a picture without a driver too, only slowly
        if s.ready && s.gpus.iter().all(|g| g.name.contains("Basic")) && pieces::alert(ui, "Gpu", P.warn, t.tx("A placa de vídeo está sem o driver dela", "The graphics card is without its driver"), t.tx("Comece por ele: até lá, tudo na tela fica lento.", "Start with it: until then everything on the screen is slow."), "ArrowRight", t.tx("Central de drivers", "Driver center")) {
            *cx.go = Some("driver");
        }
        if self.search.trim().is_empty() {
            if self.queue.is_empty() {
                let gpus: Vec<&str> = s.gpus.iter().map(|g| g.name.as_str()).collect();
                self.kits(ui, t, &setup::recommended(&gpus.join(" "), &s.cpu_name));
            } else {
                self.round(ui, t);
            }
            ui.add_space(8.0);
        }
        self.shop(ui, t);
        self.icons.keep(ui.ctx());
        if self.search.trim().is_empty() {
            also(ui, t);
        }
        if busy {
            self.dock_round(ui, t);
        } else if !self.picked.is_empty() {
            self.dock_pick(ui, t);
        }
        self.questions(ui, t);
    }

    /// Ready-made selections: a click ticks what is missing.
    fn kits(&mut self, ui: &mut Ui, t: &I18n, this: &[&'static str]) {
        let of = |k: &str| PRESETS.iter().find(|p| p.0 == k).map_or(&[] as &[&str], |p| p.1);
        let kits = [
            ("Star", P.corona, t.tx("Essenciais", "Essentials"), of("essentials")),
            ("Gamepad2", P.violet, t.tx("Jogos", "Gaming"), of("gaming")),
            ("Code", P.sky, t.tx("Programação", "Coding"), of("dev")),
            ("Wrench", P.peach, t.tx("Manutenção", "Maintenance"), of("maintenance")),
            ("Monitor", P.teal, t.tx("Para este PC", "For this PC"), this),
        ];
        let none = There::new();
        let there = self.there.as_ref().unwrap_or(&none);
        let mut hit = None;
        ui::grid(ui, 150.0, kits.len(), |ui, n| {
            let (icon, tint, title, ids) = kits[n];
            let (has, on) = (ids.iter().filter(|i| there.contains_key(*i)).count(), setup::chosen(ids, there, &self.picked));
            let line = match has {
                0 => many(ids.len(), t.tx("1 programa", "1 program"), t.tx("{n} programas", "{n} programs")),
                h if h == ids.len() => t.tx("Tudo instalado", "All installed").into(),
                h => t.tx("{n} de {all} instalados", "{n} of {all} installed").replace("{n}", &h.to_string()).replace("{all}", &ids.len().to_string()),
            };
            let resp = card(ui, Card { share: Some(has as f32 / ids.len() as f32), tone: (has == ids.len()).then_some(P.ok), on, tall: 112.0, ..Card::new(icon, tint, title, &line) });
            let v = motion::to(ui.ctx(), resp.id.with("on"), f32::from(u8::from(on)), motion::BASE);
            pieces::tick(ui, resp.rect.right_top() + vec2(-27.0, 25.0), v, f32::from(u8::from(resp.hovered())));
            let list = |ui: &mut Ui| {
                for i in ids {
                    let here = there.contains_key(i);
                    ui.horizontal(|ui| {
                        ui::icon(ui, if here { "Check" } else { "Plus" }, 12.0, if here { P.ok } else { P.soft });
                        ui.label(RichText::new(name(i)).size(12.5).color(if here { P.muted } else { P.text }));
                    });
                }
            };
            if resp.on_hover_ui(list).clicked() {
                hit = Some(n);
            }
        });
        if let Some(n) = hit {
            setup::toggle(kits[n].3, there, &mut self.picked);
        }
    }

    /// Every program: the categories at the left, always in sight, and all of them one after the other at the right.
    fn shop(&mut self, ui: &mut Ui, t: &I18n) {
        let q = self.search.trim().to_lowercase();
        let hit = |c: &'static Category, a: &'static App| q.is_empty() || a.name.to_lowercase().contains(&q) || a.id.to_lowercase().contains(&q) || shelf(t, &c.key).2.to_lowercase().contains(&q) || describe(t, a).to_lowercase().contains(&q);
        let all: Vec<(&'static Category, Vec<&'static App>)> = SHELVES.iter().map(|c| (*c, c.apps.iter().filter(|a| hit(c, a)).collect())).collect();
        if all.iter().all(|s| s.1.is_empty()) {
            let mut clear = false;
            ui::empty(ui, "Search", t.tx("Nenhum programa com esse nome", "No program with that name"), t.tx("Procure por parte do nome, pelo que ele faz ou pelo id do winget.", "Search by part of the name, by what it does or by its winget id."), |ui| clear = ui::act(ui, "X", t.tx("Limpar a busca", "Clear the search"), true).clicked());
            if clear {
                self.search.clear();
            }
            return;
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            self.categories(ui, t, &all);
            ui.add_space(16.0);
            let from = ui.cursor().top();
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                self.shelves(ui, t, &all);
            });
            self.shop.tall = ui.min_rect().bottom() - from;
        });
    }

    fn shelves(&mut self, ui: &mut Ui, t: &I18n, all: &[(&'static Category, Vec<&'static App>)]) {
        let see = ui.clip_rect();
        let (mut top, mut flip, mut whole) = (0, None, None);
        for (n, (c, apps)) in all.iter().enumerate().filter(|s| !s.1.1.is_empty()) {
            let (icon, tint, title) = shelf(t, &c.key);
            let (_, r) = ui.allocate_space(vec2(ui.available_width(), 34.0));
            if self.shop.jump == Some(n) {
                self.shop.jump = None;
                ui.scroll_to_rect(r.expand2(vec2(0.0, 14.0)), Some(Align::TOP));
            }
            if r.top() < see.top() + 120.0 {
                top = n;
            }
            let ids: Vec<&'static str> = apps.iter().map(|a| a.id.as_str()).collect();
            if ui.is_rect_visible(r) {
                ui::icon_at(ui, icon, r.left_center() + vec2(9.0, 0.0), 17.0, tint);
                let g = ui::text_in(ui, title, theme::semibold(14.5), P.strong, r.width() - 160.0, 1);
                let x = r.left() + 27.0 + g.size().x;
                ui.painter().galley(pos2(r.left() + 27.0, r.center().y - g.size().y / 2.0), g, P.strong);
                ui.painter().text(pos2(x + 9.0, r.center().y + 1.0), egui::Align2::LEFT_CENTER, apps.len(), theme::mono(11.5), P.muted);
                let on = setup::chosen(&ids, self.there.as_ref().unwrap_or(&There::new()), &self.picked);
                if everything(ui, r, t, title, on).clicked() {
                    whole = Some(ids);
                }
            }
            // lines of cards as `ui::grid` makes them, but only the ones in sight: there are hundreds of programs
            let cols = (((r.width() + GAP) / (CARD.x + GAP)) as usize).clamp(1, apps.len());
            let wide = (r.width() - GAP * (cols - 1) as f32) / cols as f32;
            for line in apps.chunks(cols) {
                let (_, row) = ui.allocate_space(vec2(r.width(), CARD.y));
                ui.add_space(GAP - ui.spacing().item_spacing.y);
                // a margin, so that the keyboard reaches the next line before it is in sight
                if !ui.is_rect_visible(row.expand2(vec2(0.0, 160.0))) {
                    continue;
                }
                for (n, &a) in line.iter().enumerate() {
                    let at = Rect::from_min_size(row.min + vec2((wide + GAP) * n as f32, 0.0), vec2(wide, CARD.y));
                    if self.program(ui, t, a, at).clicked() {
                        flip = Some(a.id.as_str());
                    }
                }
            }
            ui.add_space(6.0);
        }
        if let Some(ids) = whole {
            let none = There::new();
            setup::toggle(&ids, self.there.as_ref().unwrap_or(&none), &mut self.picked);
        }
        if let Some(id) = flip.filter(|id| !matches!(self.step(id), Some(Step::Waits | Step::Runs(_)))) && !self.picked.remove(id) {
            self.picked.insert(id);
        }
        let s = &mut self.shop;
        if s.top != top {
            s.top = top;
            if s.until.is_none_or(|u| u < Instant::now()) {
                s.at = top;
            }
        }
    }

    /// One program of the list, at `r`: all of it ticks.
    fn program(&mut self, ui: &mut Ui, t: &I18n, a: &'static App, r: Rect) -> Response {
        // an id of its own: the lines above it come and go with the scroll
        let resp = ui.interact(r, Id::unique(("setup-app", a.id.as_str())), Sense::click());
        let icon = if ui.is_rect_visible(r) { self.icon(ui.ctx(), &a.id) } else { None };
        let (on, step) = (self.picked.contains(a.id.as_str()), self.step(&a.id));
        let enabled = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, format!("{}. {}", a.name, describe(t, a))));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let hot = ui::surface(ui, r, &resp, P.corona, on);
        let f = Rect::from_min_size(pos2(r.left() + 12.0, r.center().y - 19.0), Vec2::splat(38.0));
        pieces::face(ui, icon, &a.name, f);
        let mark = pos2(r.right() - 24.0, r.center().y);
        let (line, tone) = match step {
            Some(Step::Waits) => (t.tx("Na fila", "Waiting").to_string(), P.soft),
            Some(Step::Runs(at)) => (format!("{} {}", t.tx("Instalando", "Installing"), ago(t, *at)), P.corona),
            Some(Step::Done(o)) => result_text(t, o),
            None if self.has(&a.id) => (t.tx("Instalado", "Installed").into(), P.ok),
            None => (describe(t, a).into(), ui::quiet(hot)),
        };
        match step {
            Some(Step::Runs(_)) => _ = ui::spinner(&mut ui.new_child(UiBuilder::new().id_salt("runs").max_rect(Rect::from_center_size(mark, Vec2::splat(18.0))))),
            Some(Step::Waits) => ui::icon_at(ui, "Clock", mark, 15.0, P.muted),
            _ => pieces::tick(ui, mark, motion::to(ui.ctx(), resp.id.with("on"), f32::from(u8::from(on)), motion::BASE), hot),
        }
        let x = f.right() + 11.0;
        let wide = mark.x - 18.0 - x;
        let g = ui::text_in(ui, &a.name, theme::semibold(13.0), P.strong, wide, 1);
        let l = ui::text_in(ui, &line, FontId::proportional(11.5), tone, wide, 2);
        let y = r.center().y - (g.size().y + 2.0 + l.size().y) / 2.0;
        let below = y + g.size().y + 2.0;
        ui.painter().galley(pos2(x, y), g, P.strong);
        ui.painter().galley(pos2(x, below), l, tone);
        resp.on_hover_ui(|ui| {
            ui.set_max_width(340.0);
            ui.label(RichText::new(&a.name).font(theme::medium(13.0)).color(P.strong));
            ui.label(RichText::new(describe(t, a)).size(12.5));
            if step.is_some() {
                ui.label(RichText::new(&line).size(12.5).color(tone));
            }
            if a.id.starts_with("gh:") {
                ui.label(RichText::new(t.t("setuphub.githubSource")).size(12.0).color(P.muted));
            }
            ui.label(RichText::new(&a.id).font(theme::mono(11.0)).color(P.muted));
        })
    }

    fn categories(&mut self, ui: &mut Ui, t: &I18n, all: &[(&'static Category, Vec<&'static App>)]) {
        const WIDE: f32 = 190.0;
        let see = ui.clip_rect();
        // in a low window the lines get lower, so that the last one still fits over the buttons at the bottom
        let line = ((see.height() - 108.0) / all.len() as f32).clamp(25.0, 34.0).floor();
        let (top, tall) = (ui.cursor().min, line * all.len() as f32);
        let stay = (see.top() + 16.0 - top.y).clamp(0.0, (self.shop.tall - tall).max(0.0));
        let area = Rect::from_min_size(top + vec2(0.0, stay), vec2(WIDE, tall));
        ui.allocate_space(vec2(WIDE, tall));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("categories").max_rect(area).layout(Layout::top_down(Align::Min)));
        ui.spacing_mut().item_spacing.y = 0.0;
        let ctx = ui.ctx().clone();
        let light = ui.painter().add(Shape::Noop);
        for (n, (c, apps)) in all.iter().enumerate() {
            let (icon, tint, title) = shelf(t, &c.key);
            let (r, resp) = ui.allocate_exact_size(vec2(WIDE, line), if apps.is_empty() { Sense::hover() } else { Sense::click() });
            let (on, ticked) = (n == self.shop.at && !apps.is_empty(), apps.iter().filter(|a| self.picked.contains(a.id.as_str())).count());
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, !apps.is_empty(), on, title));
            if on {
                let y = motion::to(&ctx, Id::unique("setup-category"), n as f32 * line, motion::BASE);
                let at = Rect::from_min_size(area.min + vec2(0.0, y + 1.0), vec2(WIDE, line - 2.0));
                ui.painter().set(light, Shape::Vec(vec![Shape::rect_filled(at, 8.0, P.raised), Shape::rect_filled(Rect::from_center_size(at.left_center() + vec2(1.5, 0.0), vec2(3.0, 15.0)), 1.5, tint)]));
            }
            let hot = motion::on(&ctx, resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            if hot > 0.0 {
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.0)), 8.0, if on { P.line_strong.gamma_multiply(0.35 * hot) } else { P.raised.gamma_multiply(0.8 * hot) });
            }
            let dim = if apps.is_empty() { 0.35 } else { 1.0 };
            let color = if on { P.strong } else { P.soft.lerp_to_gamma(P.strong, hot).gamma_multiply(dim) };
            ui::icon_lit(&ui, icon, pos2(r.left() + 20.0, r.center().y), 16.0, tint.gamma_multiply(if on { 1.0 } else { dim * (0.75 + 0.25 * hot) }), if on { 1.0 } else { hot });
            // how many are ticked there, or how many there are
            let (count, tone) = if ticked > 0 { (ticked, P.corona) } else { (apps.len(), P.muted.gamma_multiply(dim)) };
            let g = ui::text_in(&ui, &count.to_string(), if ticked > 0 { theme::semibold(11.5) } else { theme::mono(11.0) }, tone, 40.0, 1);
            let at = pos2(r.right() - 11.0 - g.size().x, r.center().y - g.size().y / 2.0);
            if ticked > 0 {
                ui.painter().rect_filled(Rect::from_min_size(at, g.size()).expand2(vec2(6.0, 1.5)), 8.0, P.corona.gamma_multiply(0.14));
            }
            ui.painter().galley(at, g, tone);
            let g = ui::text_in(&ui, title, if on { theme::medium(12.5) } else { FontId::proportional(12.5) }, color, WIDE - 74.0, 1);
            ui.painter().galley(pos2(r.left() + 37.0, r.center().y - g.size().y / 2.0), g, color);
            if resp.has_focus() {
                ui.painter().rect_stroke(r.shrink(1.0), 8.0, egui::Stroke::new(1.0, P.corona), egui::StrokeKind::Inside);
            }
            if resp.clicked() {
                (self.shop.at, self.shop.jump, self.shop.until) = (n, Some(n), Some(Instant::now() + Duration::from_millis(800)));
            }
        }
    }

    // ---- the round

    /// What the installation is doing, program by program, and how each one ended.
    fn round(&mut self, ui: &mut Ui, t: &I18n) {
        let going = self.going();
        let all = self.queue.len();
        let good = self.queue.iter().filter(|q| matches!(&q.1, Step::Done(o) if o.good())).count();
        let again: Vec<&str> = self.queue.iter().filter(|q| matches!(q.1, Step::Done(Outcome::Reboot | Outcome::RebootFirst))).map(|q| name(q.0)).collect();
        let (title, line) = match self.queue.iter().find_map(|q| match q.1 { Step::Runs(at) => Some((q.0, at)), _ => None }) {
            Some((id, at)) => {
                let slow = at.elapsed() > Duration::from_secs(20 * 60);
                (format!("{} {}", t.tx("Instalando", "Installing"), name(id)), if slow { t.tx("Já são {t}. Programas grandes demoram, mas um pequeno pode estar travado.", "It has been going {t}. Large programs take long, but a small one may be stuck.").replace("{t}", &ago(t, at)) } else { self.log.last().cloned().unwrap_or_default() })
            }
            None if going => (t.tx("Preparando", "Getting ready").into(), String::new()),
            None => (
                if good == all { many(all, t.tx("1 programa pronto", "1 program ready"), t.tx("{n} programas prontos", "{n} programs ready")) } else { t.tx("{n} de {all} programas prontos", "{n} of {all} programs ready").replace("{n}", &good.to_string()).replace("{all}", &all.to_string()) },
                if !again.is_empty() { format!("{} {}", t.tx("Reinicie o PC para concluir:", "Restart the PC to finish:"), again.join(", ")) } else if good == all { t.tx("Tudo baixado do fabricante e conferido.", "All of it downloaded from the maker and checked.").into() } else { t.tx("O que faltou continua marcado, para tentar de novo.", "What is missing stays ticked, to try again.").into() },
            ),
        };
        let tint = if going { ui::here(ui.ctx()).tint } else if good == all { P.ok } else { P.warn };
        let mut close = false;
        pieces::hero(ui, tint, "Download", Some((good as f32 / all.max(1) as f32, &format!("{good}/{all}"))), &title, &line, |ui| {
            if going {
                ui::help(ui, t.tx("Você pode continuar usando o PC.", "You can go on using the PC."));
            } else {
                close = ui::act(ui, "Check", t.tx("Fechar", "Close"), true).clicked();
            }
        });
        ui.add_space(2.0);
        ui::grid(ui, 200.0, all, |ui, n| {
            let id = self.queue[n].0;
            let icon = self.icon(ui.ctx(), id);
            let step = &self.queue[n].1;
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            let (says, tone) = match step {
                Step::Waits => (t.tx("na fila", "waiting").to_string(), P.muted),
                Step::Runs(at) => (ago(t, *at), P.corona),
                Step::Done(o) => result_text(t, o),
            };
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {says}", name(id))));
            let bad = matches!(step, Step::Done(o) if !o.good());
            ui.painter().rect(r, 9.0, P.card, egui::Stroke::new(1.0, if bad { P.bad.gamma_multiply(0.4) } else { P.line }), egui::StrokeKind::Inside);
            let f = Rect::from_center_size(pos2(r.left() + 21.0, r.center().y), Vec2::splat(24.0));
            pieces::face(ui, icon, name(id), f);
            let mark = pos2(r.right() - 19.0, r.center().y);
            match step {
                Step::Runs(_) => _ = ui::spinner(&mut ui.new_child(UiBuilder::new().id_salt("runs").max_rect(Rect::from_center_size(mark, Vec2::splat(18.0))))),
                Step::Waits => ui::icon_at(ui, "Clock", mark, 14.0, P.muted),
                Step::Done(o) => ui::icon_at(ui, if o.good() { "Check" } else { "AlertTriangle" }, mark, 14.0, tone),
            }
            let g = ui::text_in(ui, name(id), theme::medium(12.5), P.text, mark.x - 14.0 - f.right() - 9.0, 1);
            ui.painter().galley(pos2(f.right() + 9.0, r.center().y - g.size().y / 2.0), g, P.text);
            resp.on_hover_text(says);
        });
        // why, in full: the cards above only have room for the names
        for (id, o) in self.queue.iter().filter_map(|(id, s)| match s { Step::Done(o) if !o.good() && *o != Outcome::Cancelled => Some((id, o)), _ => None }) {
            let (why, tone) = result_text(t, o);
            ui.horizontal(|ui| {
                ui::icon(ui, "AlertTriangle", 14.0, tone);
                ui.add(Label::new(RichText::new(format!("{}: {why}", name(id))).size(12.5).color(P.soft)).wrap());
            });
        }
        if !self.log.is_empty() {
            ui::fold(t.tx("Registro da instalação", "Installation log")).show(ui, |ui| pieces::log(ui, "setup-log", &self.log, 180.0));
        }
        if close {
            self.queue.clear();
        }
        if going {
            ui.ctx().request_repaint_after(Duration::from_secs(5));
        }
    }

    fn dock_round(&mut self, ui: &mut Ui, t: &I18n) {
        let (done, all) = (self.queue.iter().filter(|q| matches!(q.1, Step::Done(_))).count(), self.queue.len());
        ui::dock(ui, "setup", |ui| {
            ui::at_right(ui, |ui| {
                let (ending, cutting) = (self.after.load(Relaxed), self.cut.load(Relaxed));
                if ui::risk(ui, "X", t.tx("Interromper", "Interrupt"), !cutting).clicked() {
                    self.ask = Some(Question::Cut);
                }
                if done + 1 < all && ui::act(ui, "StopFill", if ending { t.tx("Para depois deste", "Stops after this one") } else { t.tx("Parar depois deste", "Stop after this one") }, !ending).clicked() {
                    self.after.store(true, Relaxed);
                }
            });
            ui::ring(ui, 40.0, Some(done as f32 / all.max(1) as f32), ui::here(ui.ctx()).tint, t.tx("Programas instalados", "Programs installed"), "");
            ui.add_space(6.0);
            let now = self.queue.iter().find(|q| matches!(q.1, Step::Runs(_))).map_or("", |q| name(q.0));
            ui::lines(ui, &format!("{} {now}", t.tx("Instalando", "Installing")), &format!("{} {} {all}", (done + 1).min(all), t.tx("de", "of")));
        });
    }

    fn dock_pick(&mut self, ui: &mut Ui, t: &I18n) {
        let ids: Vec<&'static str> = self.picked.iter().copied().collect();
        ui::dock(ui, "setup", |ui| {
            ui::at_right(ui, |ui| {
                if ui::go(ui, "Download", &many(ids.len(), t.tx("Instalar 1 programa", "Install 1 program"), t.tx("Instalar {n} programas", "Install {n} programs")), true).clicked() {
                    self.ask = Some(Question::Install);
                }
                if ui::icon_button(ui, "X", t.tx("Desmarcar tudo", "Untick everything")).clicked() {
                    self.picked.clear();
                }
            });
            // the first ones, one over the other
            let shown = ids.len().min(5);
            let (r, _) = ui.allocate_exact_size(vec2(32.0 + 21.0 * (shown - 1) as f32, 34.0), Sense::hover());
            for (n, id) in ids.iter().take(shown).enumerate().rev() {
                let f = Rect::from_min_size(r.min + vec2(21.0 * n as f32, 1.0), Vec2::splat(32.0));
                ui.painter().rect_filled(f.expand(2.0), 11.0, P.raised);
                let icon = self.icon(ui.ctx(), id);
                pieces::face(ui, icon, name(id), f);
            }
            ui.add_space(4.0);
            let names = ids.iter().map(|i| name(i)).collect::<Vec<_>>().join(", ");
            ui::lines(ui, &names, t.tx("Baixados do fabricante e conferidos", "Downloaded from the maker and checked"));
        });
    }

    fn questions(&mut self, ui: &Ui, t: &I18n) {
        match self.ask {
            Some(Question::Install) => {
                let ids: Vec<&'static str> = self.picked.iter().copied().collect();
                let m = ui::modal(ui.ctx(), Id::unique("setup-install")).show(ui.ctx(), |ui| {
                    ui.set_width(520.0);
                    ui::section(ui, &many(ids.len(), t.tx("Instalar este programa?", "Install this program?"), t.tx("Instalar estes {n} programas?", "Install these {n} programs?")));
                    ui.add_space(2.0);
                    egui::ScrollArea::vertical().max_height(270.0).show(ui, |ui| {
                        ui::grid(ui, 160.0, ids.len(), |ui, n| {
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                            let icon = self.icon(ui.ctx(), ids[n]);
                            pieces::face(ui, icon, name(ids[n]), Rect::from_min_size(r.min + vec2(0.0, 2.0), Vec2::splat(24.0)));
                            ui.new_child(UiBuilder::new().max_rect(r.with_min_x(r.left() + 32.0)).layout(egui::Layout::left_to_right(Align::Center))).add(Label::new(RichText::new(name(ids[n])).size(12.5)).truncate());
                        });
                    });
                    ui::help(ui, t.tx("Cada um vem do fabricante, é conferido e instalado em silêncio. Ao instalar, você aceita os termos deles.", "Each one comes from its maker, is checked and installed silently. By installing you accept their terms."));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| (ui::go(ui, "Download", t.tx("Instalar", "Install"), true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
                });
                let (yes, no) = m.inner;
                if yes || no || m.should_close() {
                    self.ask = None;
                }
                if yes {
                    self.install(ui.ctx());
                }
            }
            Some(Question::Cut) => {
                let asked = ui::confirm(ui.ctx(), t, "setup-cut", t.tx("Interromper a instalação?", "Interrupt the installation?"), t.tx("O instalador que está rodando é encerrado no meio, e o programa pode ficar incompleto. Os próximos da lista não são instalados.", "The installer that is running is ended midway, and the program may be left incomplete. The next ones on the list are not installed."), t.tx("Interromper", "Interrupt"));
                if !self.going() || asked.is_some() {
                    self.ask = None;
                }
                if asked == Some(true) {
                    self.after.store(true, Relaxed);
                    self.cut.store(true, Relaxed);
                }
            }
            None => {}
        }
    }
}

/// Ticks a whole category, at the right end of its header `r`.
fn everything(ui: &Ui, r: Rect, t: &I18n, category: &str, on: bool) -> Response {
    let word = t.tx("Todos", "All");
    let g = ui::text_in(ui, word, theme::medium(12.0), Color32::PLACEHOLDER, 80.0, 1);
    let r = Rect::from_min_max(pos2(r.right() - g.size().x - 52.0, r.top() + 2.0), pos2(r.right(), r.bottom() - 2.0));
    let resp = ui.interact(r, ui.scope_id().with((category, "all")), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, format!("{category}: {word}")));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
    ui.painter().rect_filled(r, 9.0, P.raised.gamma_multiply(hot));
    let c = P.muted.lerp_to_gamma(P.strong, hot);
    ui.painter().galley(pos2(r.left() + 10.0, r.center().y - g.size().y / 2.0), g, c);
    pieces::tick(ui, pos2(r.right() - 24.0, r.center().y), motion::to(ui.ctx(), resp.id.with("on"), f32::from(u8::from(on)), motion::BASE), hot);
    resp
}

/// Two programs of the same author. The button opens the official page: nothing is downloaded here.
fn also(ui: &mut Ui, t: &I18n) {
    let two = [
        ("Music", P.rose, "RizeTune", t.tx("Suas músicas, sem anúncios. Baixe a edição Local.", "Your music, without ads. Get the Local edition."), crate::ours::RIZETUNE),
        ("Snowflake", P.sky, "Kalkan-RS", t.tx("Temas para o display do water cooler Kalkan Aura LCD 240", "Themes for the display of the Kalkan Aura LCD 240 cooler"), crate::ours::KALKAN),
    ];
    ui.add_space(4.0);
    ui::section(ui, t.tx("Também do DarkHub", "Also from DarkHub"));
    ui::grid(ui, 330.0, 2, |ui, n| {
        let (icon, tint, title, line, url) = two[n];
        let resp = card(ui, Card { mark: Some(("GitHub", P.soft)), ..Card::new(icon, tint, title, line) });
        if resp.on_hover_text(url).clicked() {
            sys::open_url(url);
        }
    });
}

impl dh_core::Page for Page {
    fn start(&mut self, _ctx: &egui::Context) {
        components::give_back();
    }

    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "drivers" => Tab::Drivers,
            "restore" | "components" => Tab::Components,
            _ => Tab::Apps,
        };
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let done = self.queue.iter().filter(|q| matches!(q.1, Step::Done(_))).count();
        self.going().then(|| (format!("{} {}/{}", t.tx("Instalando", "Installing"), (done + 1).min(self.queue.len()), self.queue.len()), P.corona))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.there.is_none() && !self.look.running() {
            self.there = Some(There::new());
            self.look.start(ui.ctx(), setup::look);
        }
        self.listen(ui.ctx(), t);
        if self.components.listen(t) {
            self.look.start(ui.ctx(), setup::look); // the programs tab says whether winget is there
        }
        let tab = self.tab;
        ui::page(ui, nav::name(t, "setuphub"), nav::about(t, "setuphub"), |ui| match tab {
            Tab::Apps => _ = ui::search(ui, &mut self.search, t.tx("Buscar programa", "Search a program"), 250.0),
            Tab::Drivers => {}
            Tab::Components => self.components.actions(ui, t),
        });
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Apps, "Package", t.tx("Programas", "Programs")), (Tab::Drivers, "Cpu", t.tx("Peças e drivers", "Parts and drivers")), (Tab::Components, "Puzzle", t.tx("Partes do Windows", "Parts of Windows"))]);
        match tab {
            Tab::Apps => self.apps(ui, cx),
            Tab::Drivers => self.parts.show(ui, cx),
            Tab::Components => self.components.show(ui, t),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    #[test]
    fn a_round_goes_program_by_program() {
        let mut p = Page { queue: ["7zip.7zip", "Git.Git", "Valve.Steam"].map(|i| (i, Step::Waits)).into(), ..Default::default() };
        p.picked.extend(["7zip.7zip", "Git.Git", "Valve.Steam"]);
        p.take(News::Starts(0));
        p.take(News::Says("Found 7-Zip".into()));
        assert!(matches!(p.step("7zip.7zip"), Some(Step::Runs(_))) && p.log.last().unwrap() == "Found 7-Zip");
        p.take(News::Ends(0, Outcome::RebootFirst));
        p.take(News::Ends(1, Outcome::Installed));
        // what is here is not ticked any more; what failed is, ready to try again
        assert!(p.has("Git.Git") && !p.has("7zip.7zip"));
        assert_eq!(p.picked, BTreeSet::from(["7zip.7zip", "Valve.Steam"]));
        // no answer about the last one: the thread died. No activity is written, since nothing new was installed by it
        p.queue.remove(1);
        p.ended(&I18n::new(Lang::Pt));
        assert_eq!(p.step("Valve.Steam"), Some(&Step::Done(Outcome::Failed(String::new()))));
    }
    #[test]
    fn every_program_says_what_it_is_in_both_languages() {
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            for a in setup::CATALOG.iter().flat_map(|c| &c.apps) {
                let k = format!("app.desc.{}", a.id);
                assert_ne!(t.t(&k), k, "{l:?}");
            }
        }
    }
    #[test]
    fn every_category_has_a_place_an_icon_and_a_name() {
        assert_eq!(SHELVES.len(), setup::CATALOG.len());
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            let names: BTreeSet<_> = SHELVES.iter().map(|c| shelf(&t, &c.key).2).collect();
            assert_eq!(names.len(), ORDER.len(), "two with the same name, or one without");
            assert!(SHELVES.iter().all(|c| ui::has_icon(shelf(&t, &c.key).0)));
        }
    }
}
