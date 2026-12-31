//! "My PC": the graphics card first, then one tile per part, and behind each one its devices.
use super::*;
use crate::driver::areas::{self, Area, Kind, State};
use crate::driver::picture;
use crate::driver::search::{NO_NEWER, Wu};
use crate::driver::versions as other;
use crate::pnp;
use dh_core::links::{self, Link};
use dh_core::sensors::Gpu;
use dh_core::theme::{self, part};
use dh_core::{motion, sys};
use eframe::egui::{Align, FontId, Layout, Rect, RichText, Sense, UiBuilder, Vec2, pos2, vec2};

/// How the driver of the graphics card is, and the one thing to do about it.
struct Shape {
    text: String,
    color: Color32,
    /// Only when there is something to install: icon and words of the main button.
    go: Option<(Item, &'static str, String)>,
}

impl Page {
    pub(super) fn pc(&mut self, ui: &mut Ui, cx: &Cx) -> Option<Act> {
        let t = cx.t;
        self.said(ui, t, Tab::Pc);
        if let Some(k) = self.area {
            return self.part(ui, t, k);
        }
        let mut todo = self.first(ui, cx);
        ui.add_space(4.0);
        if self.s.devices.is_empty() {
            ui::grid(ui, 280.0, 9, |ui, _| {
                ui::skeleton(ui, vec2(ui.available_width(), 92.0));
            });
            return todo;
        }
        let tint = ui::here(ui.ctx()).tint;
        let l = areas::areas(&self.s.devices, &self.asked());
        ui::grid(ui, 280.0, l.len(), |ui, n| {
            let a = &l[n];
            let (line, mark) = self.words(t, a);
            if ui::tile(ui, a.kind.icon(), tint, a.kind.name(t), &line, mark.as_ref().map(|m| (m.0.as_str(), m.1))).clicked() {
                todo = Some(Act::Area(Some(a.kind), None));
            }
        });
        todo
    }

    /// How many devices and how they are. Green only where the maker itself was asked.
    fn words(&self, t: &I18n, a: &Area) -> (String, Option<(String, Color32)>) {
        let n = count(a.devices.len(), t.tx("1 dispositivo", "1 device"), t.tx("dispositivos", "devices"));
        let compared = a.kind == Kind::Video && self.compared() && !self.s.items.iter().any(|i| i.source == Source::Maker(Vendor::Nvidia));
        // of a card and its screens, the card is what matters
        let l: Vec<&Device> = a.devices.iter().map(|n| &self.s.devices[*n]).filter(|d| d.display || a.kind != Kind::Video).collect();
        let (line, mark) = match a.state {
            State::Bad(k) => (count(k, t.tx("1 precisa de driver", "1 needs a driver"), t.tx("precisam de driver", "need a driver")), Some((t.tx("Sem driver", "No driver").to_string(), P.bad))),
            State::Restart => (t.tx("Falta reiniciar o PC", "The PC must restart").into(), Some((t.tx("Reiniciar", "Restart").into(), P.warn))),
            State::Updates(k) => (count(k, t.tx("1 driver mais novo", "1 newer driver"), t.tx("drivers mais novos", "newer drivers")), Some((t.tx("Atualização", "Update").into(), P.corona))),
            State::Fine if compared => (t.tx("A NVIDIA não tem versão mais nova", "NVIDIA has no newer version").into(), Some((t.tx("Em dia", "Up to date").into(), P.ok))),
            State::Fine => (self.nothing(t, &l).into(), None),
        };
        (format!("{n}\n{line}"), mark)
    }
    /// NVIDIA said that every one of its cards here has the newest driver.
    fn compared(&self) -> bool {
        let mut cards = self.s.devices.iter().filter(|d| d.display && !d.virtual_one()).peekable();
        cards.peek().is_some() && self.s.answered(Source::Maker(Vendor::Nvidia)) && cards.all(|d| d.gpu == Some(Vendor::Nvidia) && self.s.package(d).is_some())
    }
    /// What can be said about devices for which nothing was found, by who was asked about them.
    fn nothing<'a>(&self, t: &'a I18n, l: &[&Device]) -> &'a str {
        let s = &self.s;
        let silent = if matches!(s.wu, Some(Wu::Blocked(_))) { t.tx("O Windows Update está desligado", "Windows Update is turned off") } else { t.tx("O Windows Update não respondeu", "Windows Update did not answer") };
        match &s.wu {
            None => t.tx("Procurando", "Looking"),
            Some(Wu::Ok) => t.tx("Nada mais novo no Windows Update", "Nothing newer on Windows Update"),
            Some(Wu::Stopped) => t.tx("Busca interrompida", "Search stopped"),
            // from here on only the catalogue is left, and it is not asked about every device
            Some(_) if !l.iter().any(|d| d.own()) => t.tx("Com o driver que vem no Windows", "With the driver that comes with Windows"),
            Some(_) if !l.iter().any(|d| d.in_catalog()) => silent,
            Some(_) if !s.ready(Source::Catalog) => t.tx("Procurando no catálogo da Microsoft", "Looking in the Microsoft catalogue"),
            Some(_) if s.was_cut(Source::Catalog) => t.tx("Busca interrompida", "Search stopped"),
            Some(_) if s.catalog_error.is_none() => t.tx("Nada mais novo no catálogo da Microsoft", "Nothing newer in the Microsoft catalogue"),
            Some(_) => silent,
        }
    }

    // ---- the graphics card

    fn first(&self, ui: &mut Ui, cx: &Cx) -> Option<Act> {
        let t = cx.t;
        let shot = cx.sensors.snapshot();
        let d = self.s.card();
        let g: Option<&Gpu> = shot.main_gpu();
        const TALL: f32 = 172.0;
        if d.is_none() && g.is_none() {
            if self.s.devices.is_empty() {
                ui::skeleton(ui, vec2(ui.available_width(), TALL));
            }
            return None;
        }
        let how = d.map(|d| self.shape(t, d));
        let name = d.map_or_else(|| g.map_or("", |g| &g.name), |d| match d.gpu {
            // without its driver the card has the name of Microsoft's
            Some(v) if d.needs() => match v { Vendor::Nvidia => t.tx("Placa NVIDIA", "NVIDIA card"), Vendor::Amd => t.tx("Placa AMD", "AMD card"), Vendor::Intel => t.tx("Vídeo Intel", "Intel graphics") },
            _ => &d.name,
        }).to_string();
        let about = card_line(t, d, d.map(|d| d.vram).filter(|v| *v > 0).or(g.and_then(|g| g.vram_total)).unwrap_or(0));
        let version = match d {
            Some(d) if d.needs() => String::new(), // Microsoft's own number says nothing
            Some(d) => d.shown(),
            None => g.map_or(String::new(), |g| g.driver.clone()),
        };
        let day = d.map_or(String::new(), |d| date(t, &d.date));

        let mut todo = None;
        motion::staged(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
            ui.painter().add(ui::plate(r, P.card, P.line));
            ui::glow(ui, r.shrink(1.0), r.left_center() + vec2(130.0, 0.0), 330.0, part::gpu(), 0.10);
            let mut left = r.left() + 26.0;
            if r.width() > 720.0 {
                let at = Rect::from_center_size(pos2(left + 122.0, r.center().y + 3.0), vec2(244.0, 126.0));
                picture::card(ui, at, part::gpu(), self.look.running() || self.busy());
                left = at.right() + 30.0;
            }
            let right = Rect::from_min_max(pos2(r.right() - 330.0, r.top()), r.max - vec2(24.0, 0.0));
            let mut side = ui.new_child(UiBuilder::new().id_salt("card actions").max_rect(right).layout(Layout::right_to_left(Align::Center)));
            if let Some(d) = d {
                todo = self.menu(&mut side, t, d);
                if let Some((i, icon, text)) = how.as_ref().and_then(|h| h.go.as_ref()) {
                    side.add_space(4.0);
                    if ui::go(&mut side, icon, text, !self.busy()).clicked() {
                        todo = Some(Act::Ask(vec![i.clone()]));
                    }
                }
            }
            let used = side.min_rect().left();
            let words = Rect::from_min_max(pos2(left, r.top()), pos2(used - 18.0, r.bottom()));
            let mut c = ui.new_child(UiBuilder::new().id_salt("card words").max_rect(words).layout(Layout::top_down(Align::Min)));
            c.spacing_mut().item_spacing.y = 3.0;
            c.add_space(if version.is_empty() { 38.0 } else { 26.0 });
            c.label(RichText::new(t.tx("Placa de vídeo", "Graphics card")).font(theme::medium(12.0)).color(P.muted));
            c.add(egui::Label::new(RichText::new(&name).font(theme::display(21.0)).color(P.strong)).truncate());
            c.label(RichText::new(if about.is_empty() { " " } else { &about }).size(12.5).color(P.muted));
            c.add_space(9.0);
            if !version.is_empty() {
                c.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new("Driver").size(13.0).color(P.muted));
                    ui.label(RichText::new(&version).font(theme::semibold(14.5)).color(P.strong));
                    if !day.is_empty() {
                        ui.label(RichText::new(t.tx("de {d}", "from {d}").replace("{d}", &day)).size(13.0).color(P.muted));
                    }
                });
            }
            match &how {
                Some(h) => c.add(egui::Label::new(RichText::new(&h.text).size(12.5).color(h.color)).wrap()),
                None => c.label(RichText::new(" ").size(12.5)),
            };
        });
        todo
    }

    fn shape(&self, t: &I18n, d: &Device) -> Shape {
        let s = &self.s;
        let maker = d.gpu.map_or("", Vendor::name);
        let offer = s.items.iter().filter(|i| i.on.contains(&d.id) && !i.firmware && !self.choices.ignores(i)).min_by_key(|i| i.alternative);
        let size = |i: &Item| if i.size > 0 { format!(" · {}", t.bytes(i.size as f64)) } else { String::new() };
        let looking = self.look.running();
        if d.needs() {
            let text = match d.reason {
                Some(Reason::Generic) => t.tx("Sem o driver da {v}: jogos e vídeos ficam muito lentos", "Without {v}'s driver games and videos are very slow").replace("{v}", maker),
                _ => reason(t, d),
            };
            let and = |more: &str| Shape { text: format!("{text}. {more}"), color: P.bad, go: None };
            return match offer {
                Some(i) => Shape { text: format!("{text}{}", size(i)), color: P.bad, go: Some((i.clone(), "Download", t.tx("Instalar o driver", "Install the driver").into())) },
                None if looking => and(t.tx("Procurando o driver.", "Looking for the driver.")),
                None if s.incomplete() => and(t.tx("A busca parou antes de achar o driver.", "The search stopped before it found the driver.")),
                None => and(t.tx("Nenhuma fonte respondeu com um driver: veja os links no menu ao lado.", "No source answered with a driver: see the links in the menu.")),
            };
        }
        if d.reason == Some(Reason::Restart) {
            return Shape { text: t.tx("Reinicie o PC para o driver novo valer.", "Restart the PC to use the new driver.").into(), color: P.warn, go: None };
        }
        if let Some(i) = offer {
            let day = date(t, &i.date);
            let text = format!("{} {}{}", t.tx("Versão nova:", "New version:"), line([i.version.as_str(), &day]), size(i));
            return Shape { text, color: P.corona, go: Some((i.clone(), "Download", t.tx("Atualizar", "Update").into())) };
        }
        let quiet = |s: &str| Shape { text: s.into(), color: P.muted, go: None };
        if let Some(i) = s.items.iter().find(|i| i.on.contains(&d.id) && !i.firmware && !i.version.is_empty()) {
            return quiet(&t.tx("Você pediu para ignorar a versão {v}.", "You asked to ignore version {v}.").replace("{v}", &i.version));
        }
        if d.gpu == Some(Vendor::Nvidia) {
            return match s.package(d) {
                Some(_) => Shape { text: t.tx("Em dia: a NVIDIA não tem versão mais nova.", "Up to date: NVIDIA has no newer version.").into(), color: P.ok, go: None },
                None if s.errors.iter().any(|e| e.1.starts_with(&d.name) && e.1.ends_with(NO_NEWER)) => quiet(t.tx("A NVIDIA não faz mais drivers novos para esta placa.", "NVIDIA makes no more new drivers for this card.")),
                None if looking => quiet(t.tx("Comparando com a NVIDIA", "Comparing with NVIDIA")),
                None if s.was_cut(Source::Maker(Vendor::Nvidia)) => quiet(t.tx("A busca parou antes da resposta da NVIDIA.", "The search stopped before NVIDIA answered.")),
                None => Shape { text: t.tx("A NVIDIA não respondeu.", "NVIDIA did not answer.").into(), color: P.warn, go: None },
            };
        }
        let said = self.nothing(t, &[d]);
        match (d.gpu, &s.wu) {
            // Windows Update is often months behind the makers, and neither AMD nor Intel says to a program what it has
            (Some(_), Some(Wu::Ok)) => quiet(&format!("{said}. {}", t.tx("A {v} pode ter um mais novo: veja no menu ao lado.", "{v} may have a newer one: see the menu.").replace("{v}", maker))),
            _ => quiet(said),
        }
    }

    /// Everything else that can be done with the card.
    fn menu(&self, ui: &mut Ui, t: &I18n, d: &Device) -> Option<Act> {
        let b = ui::icon_button(ui, "MoreVertical", t.tx("Mais opções da placa de vídeo", "More for the graphics card"));
        egui::Popup::menu(&b).show(|ui| self.choices_of(ui, t, d)).and_then(|r| r.inner)
    }
    fn choices_of(&self, ui: &mut Ui, t: &I18n, d: &Device) -> Option<Act> {
        let mut todo = None;
        let free = !self.busy();
        ui.set_width(264.0);
        if let Some(p) = self.s.package(d) {
            let i = package_item(p, &self.s.devices);
            let text = if p.vendor == Vendor::Amd { t.tx("Abrir a ferramenta da AMD", "Open AMD's tool").to_string() } else { t.tx("Reinstalar {v}", "Reinstall {v}").replace("{v}", &p.version) };
            if !d.needs() && entry(ui, "RotateCcw", &text, free) {
                todo = Some(Act::Ask(vec![i]));
            }
            if !p.notes.is_empty() && entry(ui, "FileText", &t.tx("O que mudou na {v}", "What changed in {v}").replace("{v}", &p.version), true) {
                sys::open_url(&p.notes);
            }
        }
        for (v, _) in self.saved.kept.iter().filter(|k| d.gpu == Some(Vendor::Nvidia) && k.0 != d.shown()) {
            if entry(ui, "Undo2", &t.tx("Voltar para a {v}", "Go back to {v}").replace("{v}", v), free) {
                todo = Some(Act::Open(Window::Back(v.clone(), d.clone())));
            }
        }
        if other::can_choose(d) && entry(ui, "Layers", t.tx("Outras versões neste PC", "Other versions on this PC"), free) {
            todo = Some(Act::Open(Window::versions(d.clone())));
        }
        if self.area.is_none() && entry(ui, "Info", t.tx("Ver os detalhes", "See the details"), true) {
            todo = Some(Act::Area(Some(Kind::Video), Some(d.id.clone())));
        }
        let Some(v) = d.gpu else { return todo };
        ui.separator();
        let [detect, app, manual] = v.pages();
        for (text, url) in [(t.tx("Detecção automática da {v}", "{v}'s automatic detection"), detect), (t.tx("Aplicativo da {v}", "{v}'s app"), app), (t.tx("Escolher no site da {v}", "Choose on {v}'s site"), manual)] {
            if entry(ui, "ExternalLink", &text.replace("{v}", v.name()), true) {
                sys::open_url(url);
            }
        }
        let clean = v.cleaner().map_or((t.tx("Tirar tudo com o DDU", "Remove everything with DDU"), links::DDU.1), |u| (t.tx("Tirar tudo com a ferramenta da AMD", "Remove everything with AMD's tool"), u));
        if entry(ui, "Eraser", clean.0, true) {
            sys::open_url(clean.1);
        }
        todo
    }

    // ---- one part of the PC

    fn part(&mut self, ui: &mut Ui, t: &I18n, k: Kind) -> Option<Act> {
        let tint = ui::here(ui.ctx()).tint;
        let l = areas::areas(&self.s.devices, &self.asked());
        let Some(a) = l.into_iter().find(|a| a.kind == k) else {
            if self.s.devices.is_empty() {
                ui::waiting(ui, t, None, 5, 52.0);
                return None;
            }
            return Some(Act::Area(None, None)); // nothing of it is plugged in any more
        };
        let mut todo = None;
        let here = ui::here(ui.ctx());
        ui::set_here(ui.ctx(), ui::Here { icon: k.icon(), tint, ..here });
        if ui::inner(ui, t.tx("Voltar", "Back"), k.name(t), &self.words(t, &a).0.replace('\n', " · "), |ui| for (name, url) in self.links(k, &a).into_iter().rev() {
            if ui::act(ui, "ExternalLink", name, true).clicked() {
                sys::open_url(url);
            }
        }) {
            todo = Some(Act::Area(None, None));
        }
        // what somebody installed a driver for comes first; the rest works with what came with Windows
        let all: Vec<&Device> = a.devices.iter().map(|n| &self.s.devices[*n]).collect();
        let asks = |d: &Device| d.reason.is_some() || d.code == 22 || d.own() || self.offer(d).is_some();
        let (main, rest): (Vec<&Device>, Vec<&Device>) = if all.len() > 8 && all.iter().any(|d| asks(d)) { all.iter().partition(|d| asks(d)) } else { (all, vec![]) };
        let mut flip = None;
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for d in main {
                self.device_row(ui, t, k, d, &mut flip, &mut todo);
            }
            if !rest.is_empty() {
                ui.add_space(4.0);
                let text = t.tx("{n} com o driver que vem no Windows", "{n} with the driver that comes with Windows").replace("{n}", &rest.len().to_string());
                let open = rest.iter().any(|d| self.device.as_ref() == Some(&d.id)).then_some(true);
                ui::fold(text).id_salt(("rest", k.key())).open(open).show(ui, |ui| for d in rest {
                    self.device_row(ui, t, k, d, &mut flip, &mut todo);
                });
            }
        });
        if let Some(id) = flip {
            self.device = if self.device.as_ref() == Some(&id) { None } else { Some(id) };
        }
        todo
    }

    /// The three that matter most.
    fn links(&self, k: Kind, a: &Area) -> Vec<Link> {
        // in the order of Windows: the one on the screen changes while the search goes on, and a link would move under the mouse
        let mut of = a.devices.clone();
        of.sort_unstable();
        let names = of.iter().map(|n| self.s.devices[*n].name.as_str());
        let maker = links::board_links(&self.s.pc.board);
        let mut l: Vec<Link> = match k {
            Kind::Video => names.flat_map(links::gpu_links).copied().collect(),
            Kind::Board => [maker, links::cpu_links(&self.s.pc.cpu)].concat(),
            Kind::Net | Kind::Bluetooth => {
                let word = if k == Kind::Net { "Bluetooth" } else { "Wi-Fi" };
                names.flat_map(links::net_links).filter(|l| !l.0.contains(word) && !(k == Kind::Bluetooth && l.0.contains("LAN"))).copied().collect()
            }
            Kind::Audio => names.flat_map(links::sound_links).copied().collect(),
            _ => vec![],
        };
        // where to look for what no source has
        if of.iter().any(|n| self.s.devices[*n].needs()) {
            l.splice(0..0, maker.iter().copied());
        }
        let mut seen = HashSet::new();
        l.retain(|l| seen.insert(l.1));
        l.truncate(3);
        l
    }
    fn offer(&self, d: &Device) -> Option<&Item> {
        self.s.items.iter().filter(|i| i.on.contains(&d.id) && !self.choices.ignores(i)).min_by_key(|i| i.alternative)
    }
    /// Without what the person does not want to hear about again.
    fn asked(&self) -> Vec<Item> {
        self.s.items.iter().filter(|i| !self.choices.ignores(i)).cloned().collect()
    }

    fn device_row(&self, ui: &mut Ui, t: &I18n, k: Kind, d: &Device, flip: &mut Option<String>, todo: &mut Option<Act>) {
        let open = self.device.as_ref() == Some(&d.id);
        let offer = self.offer(d);
        let version = if d.needs() { String::new() } else { d.shown() };
        let about = line([maker_of(d), &version, &date(t, &d.date)]);
        let row = ui::row(ui, &d.id, &d.name, open, 50.0, |ui| {
            ui::at_right(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                ui::chevron(ui, r.center(), motion::on(ui.ctx(), ui.scope_id().with((&d.id, "chevron")), open, motion::FAST), P.muted);
                let why = reason(t, d);
                if !why.is_empty() {
                    ui::badge(ui, &why, if d.needs() { P.bad } else if d.reason.is_some() { P.warn } else { P.muted });
                }
                if let Some(i) = offer.filter(|_| !d.needs()) {
                    let text = if i.version.is_empty() { t.tx("Atualização", "Update").to_string() } else { t.tx("Nova: {v}", "New: {v}").replace("{v}", &i.version) };
                    ui::badge(ui, &text, P.corona);
                }
            });
            let tint = ui::here(ui.ctx()).tint;
            ui::glyph(ui, areas::picture(d), tint, 34.0);
            ui.add_space(4.0);
            ui::lines(ui, &d.name, &about);
        });
        if row.clicked() {
            *flip = Some(d.id.clone());
        }
        if open {
            let e = motion::enter(ui.ctx(), ui.scope_id().with((&d.id, "open")), motion::BASE);
            motion::arriving(ui, e, -6.0, |ui| egui::Frame::new().inner_margin(egui::Margin { left: 58, right: 14, top: 6, bottom: 14 }).show(ui, |ui| self.details(ui, t, k, d, offer, todo)));
        }
    }

    fn details(&self, ui: &mut Ui, t: &I18n, k: Kind, d: &Device, offer: Option<&Item>, todo: &mut Option<Act>) {
        let version = if d.shown() == d.version || d.version.is_empty() { d.version.clone() } else { format!("{} ({})", d.shown(), d.version) };
        let rows = [
            (t.tx("Placa", "Card"), if d.display { card_line(t, Some(d), d.vram) } else { String::new() }),
            (t.tx("Fabricante", "Maker"), maker_of(d).to_string()),
            (t.tx("Versão do driver", "Driver version"), version),
            (t.tx("Data do driver", "Driver date"), date(t, &d.date)),
            // said only when it is somebody else: Microsoft's driver for a part of another maker
            (t.tx("Entregue por", "Delivered by"), if maker_of(d).to_lowercase().starts_with(&d.provider.to_lowercase()) { String::new() } else { d.provider.clone() }),
            (t.tx("Arquivo", "File"), d.inf.clone()),
            (t.tx("Instalado", "Installed"), if d.since > 0 { when(t, d.since) } else { String::new() }),
            ("ID", d.ids.first().unwrap_or(&d.id).clone()),
        ];
        ui::facts(ui, &d.id, &rows.into_iter().filter(|r| !r.1.is_empty()).map(|(k, v)| (k.to_string(), v)).collect::<Vec<_>>());
        ui.add_space(6.0);
        if d.needs() && offer.is_none() && !self.look.running() {
            ui::help(ui, &self.nobody(t, d));
        }
        let free = !self.busy();
        ui.horizontal_wrapped(|ui| {
            if let Some(i) = offer {
                let text = if d.needs() { t.tx("Instalar o driver", "Install the driver").to_string() } else if i.version.is_empty() { t.tx("Atualizar", "Update").into() } else { t.tx("Atualizar para {v}", "Update to {v}").replace("{v}", &i.version) };
                if ui::go(ui, "Download", &text, free).clicked() {
                    *todo = Some(Act::Ask(vec![i.clone()]));
                }
            } else if d.needs() && ui::act(ui, "Search", t.tx("Procurar de novo", "Look again"), free && !self.look.running()).clicked() {
                *todo = Some(Act::Look(false));
            }
            if d.code == 22 && ui::act(ui, "Power", t.tx("Ligar o dispositivo", "Turn the device on"), free).clicked() {
                let id = d.id.clone();
                *todo = Some(Act::Change(Busy::new("ligar um dispositivo", "turning a device on"), Box::new(move || pnp::node(&id, false).ok_or("--")?.enable().map(|()| Did::TurnedOn))));
            }
            if restartable(d) && ui::act(ui, "RotateCcw", t.tx("Reiniciar o dispositivo", "Restart the device"), free).clicked() {
                let id = d.id.clone();
                *todo = Some(Act::Change(Busy::new("reiniciar um dispositivo", "restarting a device"), Box::new(move || {
                    let n = pnp::node(&id, false).ok_or("--")?;
                    n.disable(false)?;
                    n.enable().map(|()| Did::Restarted)
                })));
            }
            if other::can_choose(d) && !d.needs() && ui::act(ui, "Layers", t.tx("Outras versões", "Other versions"), free).clicked() {
                *todo = Some(Act::Open(Window::versions(d.clone())));
            }
            if ui::act(ui, "Copy", t.tx("Copiar o ID", "Copy the ID"), true).clicked() {
                ui.ctx().copy_text(d.ids.first().unwrap_or(&d.id).clone());
            }
            if ui::act(ui, "MonitorCog", t.tx("Gerenciador de Dispositivos", "Device Manager"), true).clicked() {
                sys::open_path(&crate::driver::system32("devmgmt.msc"));
            }
            if k == Kind::Video && d.gpu.is_some() && let Some(a) = self.menu(ui, t, d) {
                *todo = Some(a);
            }
        });
    }
}

/// A line of a menu.
pub(super) fn entry(ui: &mut Ui, icon: &'static str, text: &str, enabled: bool) -> bool {
    let b = egui::Button::image_and_text(ui::icon_image(icon, 14.0, Color32::WHITE), RichText::new(text).font(FontId::proportional(13.0))).image_tint_follows_text_color(true).gap(9.0);
    ui.add_enabled(enabled, b.min_size(vec2(ui.available_width(), 30.0))).clicked()
}
/// Who built the card, its memory, and whether it is one of its own: "MSI · 8,0 GB · dedicada".
fn card_line(t: &I18n, d: Option<&Device>, memory: u64) -> String {
    let memory = if memory > 0 { t.bytes(memory as f64) } else { String::new() };
    let of = d.filter(|d| d.gpu.is_some() && !d.needs()).map_or("", |d| if d.dedicated() { t.tx("dedicada", "dedicated") } else { t.tx("integrada", "integrated") });
    line([d.and_then(|d| board_partner(&d.id)).unwrap_or(""), &memory, of])
}
/// Where there is no maker, Windows writes "(Standard keyboards)" and the like, or the name of the device again.
fn maker_of(d: &Device) -> &str {
    [&d.maker, &d.provider].into_iter().find(|m| !m.is_empty() && !m.starts_with('(') && **m != d.name).map_or("", |m| m.as_str())
}
/// Off and on again solves what stopped answering. Not for what the person needs to click with.
fn restartable(d: &Device) -> bool {
    matches!(d.code, 10 | 43) && ["net", "bluetooth", "media", "camera", "image", "usb"].contains(&d.class.to_lowercase().as_str())
}
