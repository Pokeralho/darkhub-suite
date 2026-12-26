//! What opens with Windows: how long the last starts took, and a switch for each thing.
use crate::startup::{self, Boots, Care, Change, Impact, Item, Kind, PARTS, Refused};
use dh_core::i18n::{I18n, Lang};
use dh_core::icon::Icons;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::work::{self, Stream};
use dh_core::{Cx, motion, nav, sys};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::collections::VecDeque;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Tab {
    #[default]
    Apps,
    Services,
    Tasks,
    Changes,
}

/// What a look at this PC finds, each part as soon as it is known.
enum Piece {
    Items(usize, Result<Vec<Item>, String>),
    Changes(Vec<Change>),
    Boots(Result<Boots, String>),
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    look: Stream<Piece>,
    looked: bool,
    /// In the order of `PARTS`.
    items: [Option<Result<Vec<Item>, String>>; 3],
    changes: Option<Vec<Change>>,
    boots: Option<Result<Boots, String>>,
    /// Switches that the person moved, in order; the first one is being done.
    want: VecDeque<(Item, bool)>,
    work: Job<(Result<bool, Refused>, Vec<Change>)>,
    asking: Option<(Item, Care)>,
    /// The item with its details open.
    open: Option<(Kind, bool, &'static str, String)>,
    show_system: bool,
    find: String,
    /// What did not change, and why.
    error: Option<(String, Refused)>,
    icons: Icons,
}

fn seconds(t: &I18n, ms: f64) -> String {
    format!("{} s", t.num(ms / 1000.0, 1))
}
pub fn day(t: &I18n, ms: i64) -> String {
    when(ms, if t.lang == Lang::Pt { "%d/%m/%Y %H:%M" } else { "%Y-%m-%d %H:%M" })
}
fn when(ms: i64, f: &str) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(f).to_string())
}
fn icon(k: Kind) -> &'static str {
    match k {
        Kind::Run | Kind::Folder => "AppWindow",
        Kind::Store => "Bag",
        Kind::Service => "Settings2",
        Kind::Task => "Calendar",
    }
}
/// `one` or `more`, with the number in the place of `{n}`.
fn many(n: usize, one: &str, more: &str) -> String {
    (if n == 1 { one } else { more }).replace("{n}", &n.to_string())
}
/// Slow enough to be worth a look, or not.
fn weight(m: &Impact) -> Color32 {
    if m.average >= 3000.0 { P.bad } else if m.average >= 1000.0 { P.warn } else { P.soft }
}

impl Page {
    fn look(&mut self, ctx: &egui::Context) {
        self.looked = true;
        self.look.start(ctx, |out| std::thread::scope(|s| {
            s.spawn(|| {
                work::quiet();
                out.send(Piece::Boots(startup::boots()));
            });
            out.send(Piece::Changes(startup::history()));
            work::each((0..PARTS.len()).collect(), PARTS.len(), |n| out.send(Piece::Items(n, startup::list(PARTS[n]))));
        }));
    }
    fn arrived(&mut self, ctx: &egui::Context) {
        let pieces = self.look.poll();
        let some = !pieces.is_empty();
        for p in pieces {
            match p {
                Piece::Items(n, l) => self.items[n] = Some(l),
                Piece::Changes(l) => self.changes = Some(l),
                Piece::Boots(b) => self.boots = Some(b),
            }
        }
        if self.look.died() {
            self.items.iter_mut().for_each(|i| _ = i.get_or_insert(Err(String::new())));
        }
        if some {
            // the slowest first
            let boots = self.boots.as_ref().and_then(|b| b.as_ref().ok());
            let delay = |i: &Item| boots.and_then(|b| b.impact(&i.exe)).map_or(0, |m| -m.average as i64);
            for l in self.items.iter_mut().flatten().flatten() {
                l.sort_by_cached_key(|i| (i.system, delay(i), nav::plain(&i.name)));
            }
        }
        if let Some(r) = self.work.poll() {
            let done = self.want.pop_front();
            let (r, changes) = r.unwrap_or_else(|()| (Err(Refused::Failed(String::new())), self.changes.take().unwrap_or_default()));
            self.changes = Some(changes);
            if let Some((i, on)) = done {
                match r {
                    Ok(changed) => for x in self.items.iter_mut().flatten().flatten().flatten().filter(|x| x.id() == i.id()) {
                        x.enabled = on;
                        x.off_since = (!on && changed && matches!(x.kind, Kind::Run | Kind::Folder)).then(|| chrono::Utc::now().timestamp_millis());
                    },
                    Err(e) => self.error = Some((i.name, e)),
                }
            }
            if self.look.running() {
                self.look(ctx); // what it was reading may be from before
            }
        }
        if !self.work.running() && let Some((i, on)) = self.want.front() {
            let ((kind, machine, sub, key), on) = (i.id(), *on);
            self.work.start(ctx, move || (startup::set(kind, machine, sub, &key, on), startup::history()));
        }
    }
    /// The way it is, or is about to be.
    fn on(&self, i: &Item) -> bool {
        self.want.iter().rev().find(|w| w.0.id() == i.id()).map_or(i.enabled, |w| w.1)
    }
    fn switch(&mut self, i: Item, on: bool) {
        self.error = None;
        self.want.push_back((i, on));
    }
    fn all(&self, n: usize) -> &[Item] {
        self.items[n].as_ref().and_then(|l| l.as_ref().ok()).map_or(&[], Vec::as_slice)
    }

    /// How long the last starts took, or how much opens with Windows while nobody measured it.
    fn hero(&self, ui: &mut Ui, t: &I18n, part: usize) {
        const TALL: f32 = 132.0;
        let tint = ui::here(ui.ctx()).tint;
        let on = self.all(part).iter().filter(|i| self.on(i) && (part == 0 || !i.system)).count();
        let boots: Vec<_> = self.boots.iter().flatten().flat_map(|b| &b.boots).filter_map(|b| Some((b, b.total?))).take(24).collect();
        let what = match part {
            0 => many(on, "1 app", "{n} apps"),
            1 => many(on, t.tx("1 serviço", "1 service"), t.tx("{n} serviços", "{n} services")),
            _ => many(on, t.tx("1 tarefa", "1 task"), t.tx("{n} tarefas", "{n} tasks")),
        };
        let (label, big, line) = match boots.first() {
            Some((b, total)) => {
                let desk = b.desktop.map(|d| format!("{} {}, ", t.tx("Área de trabalho em", "Desktop in"), seconds(t, d))).unwrap_or_default();
                (t.tx("Última inicialização", "Last start"), seconds(t, *total), format!("{desk}{}", day(t, b.at)))
            }
            None => (t.tx("Abrem com o Windows", "Open with Windows"), if self.items[part].is_none() { "...".into() } else { what }, match &self.boots {
                None => t.tx("Lendo os tempos que o Windows mediu", "Reading the times that Windows measured").into(),
                Some(Ok(_)) => t.t("boot.noBoots").into(),
                Some(Err(e)) => format!("{} {e}", t.tx("Não foi possível ler os tempos:", "Could not read the times:")),
            }),
        };
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{label}: {big}. {line}")));
            ui.painter().add(ui::plate(r, P.card, P.line));
            let round = Rect::from_center_size(pos2(r.left() + 62.0, r.center().y), Vec2::splat(68.0));
            ui::glow(ui, r.shrink(1.0), round.center(), 300.0, tint, 0.10);
            ui::glyph_at(ui, "Rocket", tint, round, 0.0);
            let chart = (!boots.is_empty()).then(|| Rect::from_min_max(pos2(r.right() - 24.0 - (r.width() * 0.44).min(460.0), r.top() + 18.0), r.max - vec2(24.0, 12.0)));
            let left = round.right() + 22.0;
            let wide = chart.map_or(r.right() - 20.0, |c| c.left() - 24.0) - left;
            let texts = [(label, theme::medium(12.0), tint, 1), (&*big, theme::display(34.0), P.strong, 1), (&*line, FontId::proportional(12.5), P.muted, 2)].map(|(s, f, c, rows)| ui::text_in(ui, s, f, c, wide, rows));
            let mut y = r.center().y - texts.iter().map(|g| g.size().y).sum::<f32>() / 2.0 - 1.0;
            for g in texts {
                let h = g.size().y;
                ui.painter().galley(pos2(left, y), g, P.text);
                y += h + 1.0;
            }
            if let Some(c) = chart {
                bars(ui, t, c, &resp, &boots, tint);
            }
        });
        ui.add_space(2.0);
    }

    fn tools(&mut self, ui: &mut Ui, t: &I18n, part: usize) {
        ui.horizontal(|ui| {
            let hidden = self.all(part).iter().filter(|i| i.system).count();
            if part > 0 && hidden > 0 {
                let label = format!("{} ({hidden})", t.tx("Do Windows", "Windows' own"));
                if ui::at_right(ui, |ui| ui::pick(ui, self.show_system, label)).clicked() {
                    self.show_system = !self.show_system;
                }
            }
            let wide = ui.available_width().min(340.0);
            ui::search(ui, &mut self.find, t.t("boot.search"), wide);
            if part == 1 {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t.tx("Desligado aqui, o serviço ainda abre se um programa precisar", "Turned off here, a service still opens if a program needs it")).size(12.0).color(P.muted)).truncate());
            }
        });
        ui.add_space(4.0);
    }

    fn list(&mut self, ui: &mut Ui, t: &I18n, part: usize) {
        let l = match &self.items[part] {
            Some(Ok(l)) => l,
            other => {
                let e = other.as_ref().and_then(|r| r.as_ref().err()).map(|e| match part {
                    2 => format!("{} {e}", t.tx("O Agendador de Tarefas do Windows não respondeu.", "The Windows Task Scheduler did not answer.")),
                    _ => format!("{} {e}", t.tx("Não foi possível ler a lista.", "The list could not be read.")),
                });
                if ui::waiting(ui, t, e.as_deref(), 7, 46.0) {
                    self.items[part] = None;
                    self.look(&ui.ctx().clone());
                }
                return;
            }
        };
        let q = nav::plain(self.find.trim());
        let shown: Vec<&Item> = l.iter().filter(|i| (part == 0 || self.show_system || !i.system) && (q.is_empty() || nav::plain(&format!("{} {} {} {}", i.name, i.maker, i.key, i.command)).contains(&q))).collect();
        if shown.is_empty() {
            return if q.is_empty() {
                ui::empty(ui, icon(PARTS[part][0]), t.tx("Nada além do Windows", "Nothing but Windows"), t.tx("Nenhum programa colocou algo aqui.", "No program put anything here."), |_| {})
            } else {
                ui::empty(ui, "Search", t.tx("Nada com esse nome", "Nothing with that name"), "", |_| {})
            };
        }
        let (mut icons, mut flip, mut open) = (std::mem::take(&mut self.icons), None, None);
        let boots = self.boots.as_ref().and_then(|b| b.as_ref().ok());
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for i in shown {
                let (id, now, impact) = (i.id(), self.on(i), boots.and_then(|b| b.impact(&i.exe)));
                let opened = self.open.as_ref() == Some(&id);
                let r = ui::row(ui, &id, &i.name, opened, 46.0, |ui| {
                    ui::at_right(ui, |ui| {
                        if i.kind == Kind::Store {
                            if ui::small(ui, t.tx("Mudar no Windows", "Change in Windows")).on_hover_text(t.tx("App da Microsoft Store: quem liga e desliga é o próprio Windows.", "Microsoft Store app: Windows itself switches it.")).clicked() {
                                sys::open_settings("ms-settings:startupapps");
                            }
                            ui::badge(ui, if now { t.tx("ligado", "on") } else { t.tx("desligado", "off") }, P.soft);
                        } else if i.can_change() {
                            let mut on = now;
                            if ui::switch(ui, &mut on, &i.name).changed() {
                                flip = Some((i.clone(), on));
                            }
                        } else {
                            ui.add_space(9.0);
                            ui::icon(ui, "Lock", 16.0, P.muted).on_hover_text(t.tx("O Windows precisa deste serviço.", "Windows needs this service."));
                            ui.add_space(10.0);
                        }
                        ui.add_space(6.0);
                        if let Some(m) = &impact {
                            ui::badge(ui, &format!("{} {}", t.tx("atrasa", "delays"), seconds(t, m.average)), weight(m)).on_hover_text(t.tx("Medido pelo próprio Windows, em média", "Measured by Windows itself, on average"));
                        }
                        if matches!(i.care(), Some(Care::Security | Care::Driver)) && i.kind != Kind::Store {
                            ui::badge(ui, if i.care() == Some(Care::Driver) { t.tx("driver: deixe ligado", "driver: leave it on") } else { t.tx("proteção: deixe ligado", "protection: leave it on") }, if now { P.soft } else { P.warn });
                        }
                    });
                    let (c, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
                    ui::chevron(ui, c.center(), motion::on(ui.ctx(), ui.scope_id().with((&id, "open")), opened, motion::FAST), P.muted);
                    let (c, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                    match icons.get(&i.exe) {
                        Some(pic) => egui::Image::new((pic, Vec2::splat(24.0))).tint(Color32::WHITE.gamma_multiply(if now { 1.0 } else { 0.45 })).paint_at(ui, Rect::from_center_size(c.center(), Vec2::splat(24.0))),
                        None => ui::icon_at(ui, icon(i.kind), c.center(), 20.0, if now { P.soft } else { P.faint }),
                    }
                    ui.add_space(4.0);
                    ui::lines(ui, &i.name, if i.maker.is_empty() && i.system { "Microsoft Windows" } else if i.maker.is_empty() { &i.key } else { &i.maker });
                });
                if r.clicked() {
                    open = Some((!opened).then(|| id.clone()));
                }
                if opened {
                    details(ui, t, i, impact.as_ref());
                }
            }
        });
        icons.keep(ui.ctx());
        self.icons = icons;
        if let Some(o) = open {
            self.open = o;
        }
        if let Some((i, on)) = flip {
            match i.care().filter(|_| !on) {
                Some(c) => self.asking = Some((i, c)),
                None => self.switch(i, on),
            }
        }
    }

    fn history(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(l) = &self.changes else {
            ui::waiting(ui, t, None, 5, 46.0);
            return;
        };
        if l.is_empty() {
            return ui::empty(ui, "History", t.tx("Nada mudou por aqui", "Nothing changed here"), t.tx("O que você ligar ou desligar fica anotado, com um botão para voltar.", "What you turn on or off is written down, with a button to go back."), |_| {});
        }
        let mut back = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (n, c) in l.iter().take(50).enumerate() {
                let item = (0..PARTS.len()).flat_map(|p| self.all(p)).find(|i| c.of(i));
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui::at_right(ui, |ui| match item {
                        Some(i) if self.on(i) != c.from => {
                            let r = ui::act(ui, "Undo2", t.t("boot.undo"), true);
                            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}", t.t("boot.undo"), c.name)));
                            if r.clicked() {
                                back = Some((n, i.clone(), c.from));
                            }
                        }
                        Some(_) => _ = ui.label(RichText::new(t.tx("já voltou", "already back")).size(12.0).color(P.muted)),
                        None if self.look.running() => _ = ui::spinner(ui),
                        None => _ = ui.label(RichText::new(t.tx("não abre mais com o Windows", "no longer opens with Windows")).size(12.0).color(P.muted)),
                    });
                    ui::glyph(ui, icon(c.kind), ui::here(ui.ctx()).tint, 32.0);
                    ui.add_space(4.0);
                    ui::lines(ui, &c.name, &format!("{} {}", if c.to { t.tx("Ligado em", "Turned on") } else { t.tx("Desligado em", "Turned off") }, day(t, c.at)));
                });
            }
        });
        if let Some((_, i, on)) = back {
            self.switch(i, on);
        }
    }
}

/// The last starts, the oldest at the left: until the desktop in full colour, until everything was open above it.
fn bars(ui: &Ui, t: &I18n, r: Rect, over: &egui::Response, boots: &[(&startup::Boot, f64)], tint: Color32) {
    let p = ui.painter();
    let top = boots.iter().map(|b| b.1).fold(1.0, f64::max);
    let ground = r.bottom() - 16.0;
    let step = (r.width() / boots.len() as f32).min(34.0);
    let left = r.right() - step * boots.len() as f32;
    let small = |x, a, s: String| _ = p.text(pos2(x, r.bottom()), a, s, theme::mono(10.0), P.muted);
    p.hline(left..=r.right(), ground, egui::Stroke::new(1.0, P.line));
    let short = if t.lang == Lang::Pt { "%d/%m" } else { "%m-%d" };
    small(r.right(), Align2::RIGHT_BOTTOM, when(boots[0].0.at, short));
    if step * boots.len() as f32 > 90.0 {
        small(left, Align2::LEFT_BOTTOM, when(boots[boots.len() - 1].0.at, short));
    }
    let mouse = over.hover_pos().filter(|m| r.expand(8.0).contains(*m));
    for (n, (b, total)) in boots.iter().rev().enumerate() {
        let x = left + step * n as f32;
        let last = n + 1 == boots.len();
        let hot = mouse.is_some_and(|m| m.x >= x && m.x < x + step);
        let y = |ms: f64| ground - 2.0 - (ground - r.top()) * (ms / top) as f32 * motion::grow(ui.ctx(), over.id.with("bars"), 0.3);
        let bar = |from: f64, to: f64| Rect::from_min_max(pos2(x + step * 0.18, y(to)), pos2(x + step * 0.82, y(from)));
        let power = if hot { 1.0 } else if last { 0.9 } else { 0.5 };
        let desk = b.desktop.unwrap_or(0.0).min(*total);
        p.rect_filled(bar(0.0, *total), 3.0, tint.gamma_multiply(power * 0.45));
        if desk > 0.0 {
            p.rect_filled(bar(0.0, desk), 3.0, tint.gamma_multiply(power));
        }
        if hot {
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), over.id.with("bar"), egui::PopupAnchor::Pointer).gap(12.0).show(|ui| {
                ui.label(RichText::new(day(t, b.at)).color(P.muted));
                ui.label(RichText::new(format!("{} {}", seconds(t, *total), t.tx("até tudo abrir", "until everything is open"))).color(P.strong));
                if let Some(d) = b.desktop {
                    ui.label(format!("{} {}", seconds(t, d), t.tx("até a área de trabalho", "until the desktop")));
                }
            });
        }
    }
}

/// What the row does not say: the command, where it comes from and what Windows measured.
fn details(ui: &mut Ui, t: &I18n, i: &Item, impact: Option<&Impact>) {
    egui::Frame::new().inner_margin(egui::Margin { left: 60, right: 14, top: 2, bottom: 10 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        if !i.command.is_empty() {
            ui.add(egui::Label::new(RichText::new(&i.command).font(theme::mono(11.5)).color(P.soft)).wrap());
        }
        let place = match i.kind {
            Kind::Run => t.tx("Registro do Windows", "Windows registry"),
            Kind::Folder => t.tx("Pasta Inicializar", "Startup folder"),
            Kind::Task => t.tx("Agendador de Tarefas", "Task Scheduler"),
            Kind::Service => t.tx("Serviços do Windows", "Windows services"),
            Kind::Store => "Microsoft Store",
        };
        let mut l = vec![format!("{place}: {}", i.key)];
        if i.machine && matches!(i.kind, Kind::Run | Kind::Folder) {
            l.push(t.tx("Vale para todos os usuários deste PC", "For all users of this PC").into());
        }
        if let Some(d) = i.off_since.filter(|_| !i.enabled) {
            l.push(format!("{} {}", t.tx("Desligado em", "Turned off on"), day(t, d)));
        }
        l.push(match impact {
            Some(m) => many(m.count, t.tx("O Windows mediu {a} de atraso, uma vez", "Windows measured a delay of {a}, once"), t.tx("O Windows mediu {a} de atraso médio em {n} inicializações, {l} na última", "Windows measured an average delay of {a} over {n} starts, {l} in the last one")).replace("{a}", &seconds(t, m.average)).replace("{l}", &seconds(t, m.last)),
            None => t.tx("O Windows não mediu nenhum atraso dele", "Windows measured no delay from it").into(),
        });
        for s in l {
            ui.add(egui::Label::new(RichText::new(s).size(12.0).color(P.muted)).wrap());
        }
        if let Some(f) = i.file() {
            ui.add_space(2.0);
            if ui::act(ui, "FolderOpen", t.tx("Abrir pasta", "Open folder"), true).clicked() {
                sys::show_in_folder(&f);
            }
        }
    });
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "tasks" => Tab::Tasks,
            "services" => Tab::Services,
            "history" => Tab::Changes,
            _ => Tab::Apps,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.arrived(&ctx);
        if !self.looked {
            self.look(&ctx);
        }
        let mut again = false;
        ui::head(ui, t, |ui| {
            again = ui::act(ui, "RefreshCw", t.t("boot.refresh"), !self.look.running()).clicked();
            if self.look.running() && self.items.iter().all(Option::is_some) {
                ui::spinner(ui);
            }
        });
        if again {
            self.error = None;
            self.look(&ctx);
        }
        let named = |name: &str, n: Option<usize>| n.filter(|n| *n > 0).map_or(name.to_string(), |n| format!("{name}  {n}"));
        let count = |p: usize| self.items[p].as_ref().map(|_| self.all(p).len());
        let labels = [named("Apps", count(0)), named(t.t("boot.tab.services"), count(1)), named(t.tx("Tarefas", "Tasks"), count(2)), named(t.tx("O que mudei", "What I changed"), self.changes.as_ref().map(Vec::len))];
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Apps, "AppWindow", &labels[0]), (Tab::Services, "Settings2", &labels[1]), (Tab::Tasks, "Calendar", &labels[2]), (Tab::Changes, "History", &labels[3])]);
        if let Some((name, e)) = &self.error {
            let why = match e {
                Refused::Gone => t.tx("ele não abre mais com o Windows.", "it no longer opens with Windows."),
                Refused::Essential => t.tx("o Windows precisa deste serviço.", "Windows needs this service."),
                Refused::Failed(e) if e == "verify" => t.tx("o Windows aceitou, mas ele continua como estava. Outro programa pode estar mantendo.", "Windows accepted it, but it stayed as it was. Another program may be keeping it."),
                Refused::Failed(e) => e,
            };
            ui::notice(ui, P.bad, &format!("{} \"{name}\": {why}", t.tx("Não foi possível mudar", "Could not change")));
        }
        let part = match self.tab {
            Tab::Apps => 0,
            Tab::Services => 1,
            Tab::Tasks => 2,
            Tab::Changes => 3,
        };
        if part == 3 {
            self.history(ui, t);
        } else {
            self.hero(ui, t, part);
            self.tools(ui, t, part);
            self.list(ui, t, part);
        }
        if let Some((i, care)) = &self.asking {
            let text = match care {
                Care::Security => t.t("boot.confirmSecurity"),
                Care::System => t.t("boot.confirmSystem"),
                Care::Driver => t.tx("\"{name}\" vem com o driver de um aparelho. Desligado, o aparelho pode perder funções. Continuar?", "\"{name}\" comes with the driver of a device. Without it, the device may lose features. Continue?"),
            }.replace("{name}", &i.name);
            if let Some(yes) = ui::confirm(&ctx, t, "startup care", &i.name, &text, t.tx("Desligar", "Turn off")) {
                let asked = self.asking.take();
                if let Some((i, _)) = asked.filter(|_| yes) {
                    self.switch(i, false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{screen, wait};
    use egui_kittest::kittest::Queryable;

    /// Nothing is read from this PC nor written to it: the page believes that it has looked.
    fn page(items: [Option<Result<Vec<Item>, String>>; 3]) -> Page {
        Page { items, looked: true, changes: Some(vec![]), ..Default::default() }
    }
    fn app(name: &str, exe: &str) -> Item {
        Item { kind: Kind::Run, name: name.into(), maker: "Maker".into(), key: name.into(), command: format!("{exe} -q"), exe: exe.into(), off_since: None, enabled: true, machine: false, sub: "Run", system: false }
    }

    #[test]
    fn asks_before_turning_off_what_protects() {
        for lang in [Lang::Pt, Lang::En] {
            let store = Item { kind: Kind::Store, enabled: false, ..app("Terminal", "") };
            let mut h = screen(page([Some(Ok(vec![app("Malwarebytes", r"C:\m\mbam.exe"), store])), Some(Ok(vec![])), Some(Err("x".into()))]), lang);
            h.run_steps(3);
            h.get_by_role_and_label(Role::Switch, "Malwarebytes").click();
            // the question comes first; nothing is written by this test
            wait(&mut h, if lang == Lang::Pt { "Desligar" } else { "Turn off" });
            assert!(h.state().asking.is_some() && h.state().want.is_empty());
            assert!(h.query_by_label(if lang == Lang::Pt { "Mudar no Windows" } else { "Change in Windows" }).is_some());
            for (tab, sign) in [(Tab::Services, ["Nada além do Windows", "Nothing but Windows"]), (Tab::Tasks, ["Agendador de Tarefas", "Task Scheduler"]), (Tab::Changes, ["Nada mudou por aqui", "Nothing changed here"])] {
                h.state_mut().asking = None;
                h.state_mut().tab = tab;
                h.run_steps(2);
                assert!(h.query_all_by_label_contains(sign[usize::from(lang == Lang::En)]).next().is_some(), "{tab:?}");
            }
        }
    }

    /// The command and what Windows measured are only in the open row; the slow one comes with its badge.
    #[test]
    fn a_click_opens_the_details() {
        let mut p = page([Some(Ok(vec![app("Slow", r"C:\s\slow.exe")])), None, None]);
        p.boots = Some(Ok(startup::tests::boots_of(&[(r"C:\s\slow.exe", 3500.0), (r"C:\s\slow.exe", 2500.0)])));
        let mut h = screen(p, Lang::En);
        h.run_steps(3);
        assert!(h.query_by_label("delays 3 s").is_some() || h.query_by_label("delays 3.0 s").is_some());
        assert!(h.query_by_label_contains("slow.exe -q").is_none());
        h.get_by_role_and_label(Role::Button, "Slow").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("slow.exe -q").is_some() && h.query_by_label_contains("over 2 starts").is_some());
    }

    /// A switch answers at once, and the changes wait for their turn.
    #[test]
    fn what_was_asked_is_shown_before_it_is_done() {
        let mut p = page([Some(Ok(vec![app("A", "a.exe"), app("B", "b.exe")])), None, None]);
        let (a, b) = (p.all(0)[0].clone(), p.all(0)[1].clone());
        p.switch(a.clone(), false);
        p.switch(b.clone(), false);
        p.switch(a.clone(), true);
        assert_eq!((p.on(&a), p.on(&b), p.want.len()), (true, false, 3));
    }
}
