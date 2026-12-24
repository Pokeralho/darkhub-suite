//! Window, title bar and menu.
use crate::{home, shell, update};
use dh_core::motion;
use dh_core::i18n::{I18n, Lang};
use dh_core::sensors::Sensors;
use dh_core::settings::{self, Settings};
use dh_core::theme::{self, P};
use dh_core::{Cx, Page, nav, ui};
use eframe::egui::{self, Align, Color32, CornerRadius, CursorIcon, Key, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Ui, ViewportCommand, pos2, vec2};
use std::collections::HashMap;
use std::path::PathBuf;

pub struct Shot {
    pub page: String,
    pub file: PathBuf,
    pub after: f64,
    pub tab: Option<String>,
    pub asked: bool,
}

type Pages = HashMap<&'static str, Box<dyn Page>>;

fn pages() -> Pages {
    #[allow(unused_mut)] // no area enabled
    let mut all = Pages::new();
    #[cfg(feature = "dh_optimizer")]
    all.extend(dh_optimizer::pages());
    #[cfg(feature = "dh_system")]
    all.extend(dh_system::pages());
    #[cfg(feature = "dh_hardware")]
    all.extend(dh_hardware::pages());
    #[cfg(feature = "dh_network")]
    all.extend(dh_network::pages());
    #[cfg(feature = "dh_games")]
    all.extend(dh_games::pages());
    #[cfg(feature = "dh_media")]
    all.extend(dh_media::pages());
    #[cfg(feature = "dh_tools")]
    all.extend(dh_tools::pages());
    all
}

fn show_page(pages: &mut Pages, id: &'static str, ui: &mut Ui, cx: &mut Cx) {
    if id == "home" {
        home::show(ui, cx);
    } else if let Some(p) = pages.get_mut(nav::host(id)) {
        p.show(ui, cx);
    } else {
        ui::title(ui, nav::find(id).map_or(id, |i| cx.t.t(i.key)), "");
        ui::notice(ui, P.warn, cx.t.tx("Esta página não existe nesta versão do DarkHub.", "This page does not exist in this version of DarkHub."));
    }
}

pub struct App {
    t: I18n,
    settings: Settings,
    sensors: Sensors,
    page: &'static str,
    query: String,
    focus_search: bool,
    pages: Pages,
    shot: Option<Shot>,
    /// The page changed: bring its menu item into view once.
    reveal: bool,
    window: Option<shell::Window>,
    tray: Option<shell::Tray>,
    autostart: shell::Autostart,
    asking_autostart: ui::Job<shell::Autostart>,
    setting_autostart: ui::Job<Result<(), String>>,
    /// The settings page has just opened: ask Windows again, another program may have changed it.
    look: bool,
    /// Ctrl+K opened the icon-only menu for a search.
    peek: bool,
    /// DarkHub stopped by itself last time.
    crashed: bool,
    /// Started with `--tray`: hide right after eframe shows the window, which it always does on the first frame.
    hide_at: Option<u64>,
    /// Result of the last action of the settings page.
    notice: Option<(bool, String)>,
    update: ui::Job<Result<Option<update::New>, String>>,
    newer: Option<update::New>,
    installing: ui::Job<Result<(), String>>,
    step: std::sync::Arc<update::Step>,
    #[cfg(debug_assertions)]
    film: Option<crate::film::Film>,
    /// Closing was asked with work in progress: the question is on screen.
    leaving: bool,
    leave: bool,
    /// The user asked to check: also say when there is nothing new or it failed.
    asked: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<Shot>, start: Option<String>, link: Option<String>, hidden: bool) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::install(&cc.egui_ctx);
        let first = shot.is_none() && !settings::data_dir().join("settings.json").exists();
        let mut settings = settings::load::<Settings>("settings");
        if first {
            shell::old_settings(&mut settings);
            // the installer moved the start with Windows from the task of the Electron edition, which was as administrator
            settings.admin_tip = shell::in_run_list();
        }
        let last = shell::last_crash();
        let crashed = shot.is_none() && last > settings.crash_seen;
        if first || crashed {
            settings.crash_seen = last;
            let _ = settings::save("settings", &settings);
        }
        let ctx = cc.egui_ctx.clone();
        let mut pages = pages();
        let known = |p: &str| if p == "settings" { "settings" } else { nav::find(p).map_or("home", |i| i.id) };
        let mut page = start.as_deref().map_or("home", known);
        if let Some(s) = &shot {
            page = known(&s.page);
            if let (Some(p), Some(t)) = (pages.get_mut(page), &s.tab) {
                p.open_tab(t);
            }
        } else {
            pages.values_mut().for_each(|p| p.start(&cc.egui_ctx));
            update::clean();
        }
        if let (Some(p), Some(id)) = (pages.get_mut("presets"), &link) {
            p.open_tab(&format!("install:{id}"));
        }
        let mut t = I18n::new(settings.lang());
        if let Ok(b) = std::fs::read(settings::data_dir().join(TRANSLATION)) {
            let _ = t.import(&b); // a file that no longer fits just leaves the built-in texts
        }
        let window = shell::Window::of(cc);
        if shot.is_none() {
            motion::set(&cc.egui_ctx, motion::of_windows());
            if window.zip(settings.window).is_some_and(|(w, at)| w.put(at)) {
                if settings.maximized {
                    cc.egui_ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
                }
            } else {
                shell::fit(&cc.egui_ctx);
            }
            update::watch(&cc.egui_ctx, window, hidden);
        }
        let tray = window.filter(|_| shot.is_none()).and_then(|w| shell::tray(&cc.egui_ctx, w, &t));
        #[cfg(debug_assertions)]
        let film = shot.as_ref().and_then(|s| crate::film::Film::from_env(s.after));
        Self {
            #[cfg(debug_assertions)]
            film,
            t, window, tray, autostart: shell::Autostart { on: shell::in_run_list(), admin: false }, look: true, asking_autostart: ui::Job::default(), setting_autostart: ui::Job::default(), peek: false, crashed, notice: None, update: ui::Job::default(), newer: None, installing: ui::Job::default(), step: Default::default(), asked: false, leaving: false, leave: false, hide_at: hidden.then_some(1), settings, sensors: Sensors::start(move || ctx.request_repaint()), page, query: String::new(), focus_search: false, pages, shot, reveal: true }
    }

    fn ask_to_leave(&mut self, ctx: &egui::Context) {
        if !self.leaving {
            return;
        }
        let work: Vec<_> = dh_core::proc::busy().iter().map(|b| format!("• {}", self.t.tx(b.0, b.1))).collect();
        if work.is_empty() {
            self.leaving = false; // it ended meanwhile; the user is still here and closes when they want
            return;
        }
        let text = format!("{}\n{}", self.t.tx("Fechar agora interrompe:", "Closing now interrupts:"), work.join("\n"));
        if let Some(yes) = ui::confirm(ctx, &self.t, "leave", self.t.tx("Fechar com trabalho em andamento?", "Close with work in progress?"), &text, self.t.tx("Fechar mesmo assim", "Close anyway")) {
            self.leaving = false;
            if yes {
                self.leave = true;
                ui::quit(ctx);
            }
        }
    }

    fn open(&mut self, id: &'static str) {
        if id != self.page {
            let mut go = None;
            if let Some(p) = self.pages.get_mut(nav::host(self.page)) {
                p.hidden(&mut Cx { t: &self.t, sensors: &self.sensors, go: &mut go });
            }
            if matches!(self.page, "settings" | "home") {
                self.notice = None; // it was read there
            }
        }
        self.peek = false;
        self.look = true;
        self.page = id;
        self.reveal = true;
        self.query.clear();
        if id.starts_with("ext__") && let Some(p) = self.pages.get_mut("presets") {
            p.open_tab(id);
        }
    }

    /// The tool that Enter opens for what was typed. One whose own name matches wins over one found by a related word.
    fn best(&self) -> Option<&'static str> {
        let q = nav::plain(self.query.trim());
        if q.is_empty() {
            return None;
        }
        let all = || nav::SECTIONS.iter().flat_map(|s| s.items.iter().map(|i| (self.t.t(s.key), i))).chain([("", &nav::SETTINGS)]);
        all().find(|(_, i)| { let l = nav::plain(self.t.t(i.key)); q.split_whitespace().all(|w| l.contains(w)) })
            .or_else(|| all().find(|(s, i)| nav::matches(&q, self.t.t(i.key), s, i))).map(|(_, i)| i.id)
            .or_else(|| nav::extra(&self.t, &self.query).first().map(|x| x.id))
    }

    fn save_settings(&self) {
        if self.shot.is_some() {
            return; // pictures leave the user's preferences alone
        }
        // a preference that could not be saved is not worth stopping the user: it applies until the app closes
        let _ = settings::save("settings", &self.settings);
    }

    fn title_bar(&mut self, ui: &mut Ui) {
        let bar = ui.max_rect();
        let r = ui.interact(bar, ui.scope_id().with("drag"), Sense::click_and_drag());
        if r.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        if r.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        }
        ui.horizontal_centered(|ui| {
            ui.add_space(16.0);
            ui::icon(ui, "DarkHubMark", 18.0, P.corona);
            ui.label(RichText::new("DarkHub").font(theme::display(14.0)).color(P.strong));
            ui.label(RichText::new(env!("CARGO_PKG_VERSION")).font(theme::mono(10.5)).color(P.faint));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (icon, key, cmd, bad) in [("X", "window.close", ViewportCommand::Close, true), ("Square", "window.maximize", ViewportCommand::Maximized(!max), false), ("Minus", "window.minimize", ViewportCommand::Minimized(true), false)] {
                    let (rect, r) = ui.allocate_exact_size(vec2(46.0, bar.height()), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, self.t.t(key)));
                    let h = motion::on(ui.ctx(), r.id, r.hovered() || r.has_focus(), motion::FAST);
                    ui.painter().rect_filled(rect, 0.0, (if bad { Color32::from_rgb(196, 43, 28) } else { P.raised }).gamma_multiply(h));
                    ui::icon_at(ui, icon, rect.center(), if icon == "Square" { 12.0 } else { 14.0 }, P.muted.lerp_to_gamma(P.strong, h));
                    if r.clicked() {
                        ui.ctx().send_viewport_cmd(cmd);
                    }
                }
            });
        });
    }

    fn menu(&mut self, ui: &mut Ui, narrow: bool) {
        let mut go = None;
        if !narrow {
            let edit = egui::TextEdit::singleline(&mut self.query).id_salt("menu-search").hint_text(format!("{}   Ctrl K", self.t.t("nav.search"))).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7));
            let r = ui.add(edit);
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(self.t.t("nav.search")));
            if std::mem::take(&mut self.focus_search) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.query.clear();
                self.peek = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = self.best();
            }
            ui.add_space(4.0);
        }
        let best = if narrow { None } else { self.best() };
        let foot = if narrow { 72.0 } else { 40.0 };
        let list_h = (ui.available_height() - foot).max(60.0);
        egui::ScrollArea::vertical().id_salt("menu").max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let searching = !self.query.trim().is_empty();
            let mut any = false;
            let light = ui.painter().add(egui::Shape::Noop);
            let origin = ui.min_rect().top();
            let mut here = None;
            for (n, s) in nav::SECTIONS.iter().enumerate() {
                let name = self.t.t(s.key);
                let items: Vec<_> = s.items.iter().filter(|i| !searching || nav::matches(&self.query, self.t.t(i.key), name, i)).collect();
                if items.is_empty() {
                    continue;
                }
                any = true;
                if n > 0 {
                    ui.add_space(10.0);
                }
                let closed = self.settings.nav_closed.iter().any(|c| c == s.id);
                if !narrow {
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if searching { name.to_string() } else { format!("{name}, {}", if closed { self.t.tx("fechada", "closed") } else { self.t.tx("aberta", "open") }) }));
                    ring(ui, rect, &r);
                    let c = if r.hovered() { P.text } else { P.muted };
                    ui.painter_at(rect.with_max_x(rect.right() - 24.0)).text(pos2(rect.left() + 10.0, rect.center().y), egui::Align2::LEFT_CENTER, name, theme::medium(11.5), c);
                    if !searching {
                        let v = motion::to(ui.ctx(), r.id.with("open"), f32::from(u8::from(!closed)), motion::BASE);
                        ui::chevron(ui, pos2(rect.right() - 14.0, rect.center().y), v, c);
                        if r.clicked() {
                            if closed { self.settings.nav_closed.retain(|c| c != s.id) } else { self.settings.nav_closed.push(s.id.into()) }
                            self.save_settings();
                        }
                    }
                }
                let shut = closed && !searching && !narrow;
                let v = motion::to(ui.ctx(), egui::Id::unique(("menu-section", s.id)), f32::from(u8::from(!shut)), if searching { 0.0 } else { motion::BASE });
                if v <= 0.0 {
                    continue;
                }
                // while it folds only the top part of the items shows
                let full = items.len() as f32 * 33.0;
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), (full * v - 1.0).max(0.0)), Sense::hover());
                let ui = &mut ui.new_child(egui::UiBuilder::new().id_salt(s.id).max_rect(area));
                if v < 1.0 {
                    ui.shrink_clip_rect(area);
                }
                for i in items {
                    let ready = |id| id == "home" || self.pages.contains_key(id);
                    let top = ui.cursor().min;
                    if menu_item(ui, self.t.t(i.key), i.icon, self.page == i.id, ready(i.id), narrow, best == Some(i.id)) {
                        go = Some(i.id);
                    }
                    if self.page == i.id {
                        here = Some(egui::Rect::from_min_size(top, vec2(area.width(), (area.bottom() - top.y).clamp(0.0, 32.0))));
                    }
                    if self.reveal && self.page == i.id {
                        // no alignment given: scrolls only when the item is out of sight
                        ui.scroll_to_rect(egui::Rect::from_min_size(top, vec2(1.0, 32.0)), None);
                        self.reveal = false;
                    }
                }
            }
            let extra = nav::extra(&self.t, &self.query);
            if !extra.is_empty() {
                any = true;
                ui.add_space(10.0);
                if !narrow {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                    ui.painter().text(pos2(rect.left() + 10.0, rect.center().y), egui::Align2::LEFT_CENTER, self.t.t("nav.cat.extensions"), theme::medium(11.5), P.muted);
                }
            }
            for x in extra {
                if self.page == x.id {
                    here = Some(egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 32.0)));
                }
                if menu_item(ui, x.title(&self.t), x.icon, self.page == x.id, true, narrow, best == Some(x.id)) {
                    go = Some(x.id);
                }
            }
            if searching && nav::matches(&self.query, self.t.t("nav.settings"), "", &nav::SETTINGS) {
                any = true;
                ui.add_space(10.0);
                if menu_item(ui, self.t.t("nav.settings"), "Settings", self.page == "settings", true, narrow, best == Some("settings")) {
                    go = Some("settings");
                }
            }
            if !any {
                ui::help(ui, self.t.t("nav.searchEmpty"));
            }
            if let Some(r) = here {
                // the light and its bead travel to the page that opened
                let y = origin + motion::to(ui.ctx(), egui::Id::unique(("menu-light", narrow)), r.top() - origin, if searching { 0.0 } else { motion::SLOW });
                let mut p = ui.painter().clone();
                p.set_opacity(r.height() / 32.0); // goes away with the section that folds
                p.set(light, lit(r.with_min_y(y).with_max_y(y + r.height())));
            }
        });
        ui.add_space(4.0);
        if narrow && icon_button(ui, "ChevronRight", self.t.tx("Mostrar os nomes do menu", "Show the names of the menu"), vec2(ui.available_width(), 28.0), 1.5) {
            self.settings.nav_collapsed = false;
            self.save_settings();
        }
        ui.horizontal(|ui| {
            let w = ui.available_width() - if narrow { 0.0 } else { 36.0 };
            ui.allocate_ui(vec2(w, 32.0), |ui| {
                let on = motion::on(ui.ctx(), egui::Id::unique("settings-light"), self.page == "settings", motion::BASE);
                if on > 0.0 {
                    let mut p = ui.painter().clone();
                    p.set_opacity(on);
                    p.add(lit(egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 32.0))));
                }
                if menu_item(ui, self.t.t("nav.settings"), "Settings", self.page == "settings", true, narrow, false) {
                    go = Some("settings");
                }
            });
            if !narrow {
                if icon_button(ui, "ChevronLeft", self.t.t("nav.collapse"), vec2(28.0, 32.0), -1.5) {
                    self.peek = false;
                    self.settings.nav_collapsed = true;
                    self.save_settings();
                }
            }
        });
        if let Some(id) = go {
            self.open(id);
        }
    }

    fn update_notice(&mut self, ui: &mut Ui) {
        let Some(n) = self.newer.clone() else { return };
        let busy = self.installing.running();
        let work: Vec<_> = dh_core::proc::busy().iter().map(|b| self.t.tx(b.0, b.1)).collect();
        ui::card(ui, |ui| {
            ui::section(ui, &format!("{} {}", self.t.tx("Nova versão disponível:", "New version available:"), n.version));
            if busy {
                use std::sync::atomic::Ordering::Relaxed;
                let (done, total) = (self.step.done.load(Relaxed), n.size.max(1));
                ui::bar(ui, done as f32 / total as f32, P.corona, 320.0);
                ui.horizontal(|ui| {
                    ui.label(if done < total { format!("{} / {}", self.t.bytes(done as f64), self.t.bytes(total as f64)) } else { self.t.tx("Conferindo. O Windows vai pedir permissão para instalar.", "Checking. Windows will ask for permission to install.").into() });
                    if ui::button(ui, self.t.tx("Cancelar", "Cancel"), done < total).clicked() {
                        self.step.cancel.store(true, Relaxed);
                    }
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
            ui::help(ui, self.t.tx("O DarkHub baixa, confere e instala. Ele fecha e abre de novo sozinho; suas configurações e senhas ficam.", "DarkHub downloads, checks and installs it. It closes and opens again by itself; your settings and passwords stay."));
            if !work.is_empty() {
                ui.label(RichText::new(format!("{} {}.", self.t.tx("Para atualizar, espere terminar:", "To update, wait for this to end:"), work.join("; "))).color(P.warn));
            }
            ui.horizontal(|ui| {
                if ui::primary(ui, self.t.tx("Atualizar agora", "Update now"), work.is_empty()).clicked() {
                    self.step = Default::default();
                    self.notice = None;
                    let (step, n) = (self.step.clone(), n.clone());
                    self.installing.start(ui.ctx(), move || update::install(&n, &step));
                }
                if ui::button(ui, self.t.tx("O que mudou", "What changed"), true).clicked() {
                    dh_core::sys::open_url(&n.page);
                }
            });
        });
        if self.page == "home" && let Some((false, s)) = &self.notice {
            ui::notice(ui, P.bad, s);
        }
        ui.add_space(8.0);
    }

    /// What happened while the user was not looking, once.
    fn home_notices(&mut self, ui: &mut Ui) {
        if self.crashed {
            ui::card(ui, |ui| {
                ui::section(ui, self.t.tx("O DarkHub registrou uma falha na última vez", "DarkHub recorded a failure last time"));
                ui::help(ui, self.t.tx("O registro fica só neste PC. Ele ajuda se você relatar o problema no GitHub.", "The record stays on this PC only. It helps if you report the problem on GitHub."));
                ui.horizontal(|ui| {
                    if ui::button(ui, self.t.tx("Abrir registro", "Open record"), true).clicked() {
                        dh_core::sys::open_path(&shell::crash_log());
                    }
                    if ui::button(ui, self.t.tx("Fechar", "Close"), true).clicked() {
                        self.crashed = false;
                    }
                });
            });
            ui.add_space(8.0);
        }
        if self.settings.admin_tip {
            let (mut done, mut open) = (false, false);
            ui::card(ui, |ui| {
                ui::section(ui, self.t.tx("O início com o Windows mudou", "The start with Windows changed"));
                ui::help(ui, self.t.tx("A versão anterior já abria como administrador. Esta abre sem isso, e o que precisa de administrador fica esperando você reabrir. Você pode voltar ao que era nas Configurações.", "The previous version opened as administrator. This one does not, and what needs administrator waits until you reopen it. You can bring that back in Settings."));
                ui.horizontal(|ui| {
                    open = ui::button(ui, self.t.tx("Abrir Configurações", "Open Settings"), true).clicked();
                    done = ui::button(ui, self.t.tx("Assim está bom", "Leave it like this"), true).clicked();
                });
            });
            ui.add_space(8.0);
            if done || open {
                self.settings.admin_tip = false;
                self.save_settings();
            }
            if open {
                self.open("settings");
            }
        }
    }

    fn start_card(&mut self, ui: &mut Ui) {
        if std::mem::take(&mut self.look) {
            self.asking_autostart.start(ui.ctx(), shell::autostart);
        }
        let mut want = self.autostart;
        let idle = !self.setting_autostart.running() && !self.asking_autostart.running();
        let elevated = dh_core::sys::elevated();
        // the task belongs to administrators
        ui.add_enabled_ui(idle && (elevated || !self.autostart.admin), |ui| ui::check(ui, &mut want.on, self.t.t("settings.startupToggle")));
        ui::help(ui, self.t.tx("Abre na área de notificação, sem janela.", "Opens in the notification area, without a window."));
        if want.on {
            let may = shell::may_start_as_admin();
            ui.add_enabled_ui(idle && may, |ui| ui::check(ui, &mut want.admin, self.t.tx("Já como administrador, sem perguntar", "As administrator, without asking")));
            if !elevated {
                ui::help(ui, self.t.tx("Para mudar isto, reabra o DarkHub como administrador, no botão abaixo.", "To change this, reopen DarkHub as administrator with the button below."));
            } else if !may {
                ui::help(ui, self.t.tx("Só com o DarkHub instalado em Arquivos de Programas.", "Only with DarkHub installed in Program Files."));
            }
        } else {
            want.admin = false;
        }
        if want != self.autostart {
            self.notice = None;
            self.autostart = want;
            self.setting_autostart.start(ui.ctx(), move || shell::set_autostart(want));
        }
        ui::check(ui, &mut self.settings.close_to_tray, self.t.t("settings.closeToTray"));
        ui::check(ui, &mut self.settings.nav_collapsed, self.t.tx("Menu lateral só com ícones", "Icon-only side menu"));
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        ui::title(ui, self.t.t("nav.settings"), self.t.tx("Idioma, inicialização e atualizações.", "Language, startup and updates."));
        let before = self.settings.clone();
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(self.t.t("settings.language"));
                dh_core::ui::combo("lang").selected_text(if self.t.lang == Lang::Pt { "Português (Brasil)" } else { "English" }).show_ui(ui, |ui| {
                    dh_core::ui::choice(ui, &mut self.settings.language, "pt-BR".into(), "Português (Brasil)");
                    dh_core::ui::choice(ui, &mut self.settings.language, "en-US".into(), "English");
                });
            });
            ui.horizontal(|ui| {
                ui.label(self.t.tx("Tradução da comunidade", "Community translation"));
                if ui::button(ui, self.t.tx("Importar JSON...", "Import JSON..."), true).clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                        self.notice = Some(match std::fs::read(f).map_err(|e| e.to_string()).and_then(|b| self.t.import(&b).map(|n| (n, b))) {
                            Ok((n, b)) => match settings::write_atomic(&settings::data_dir().join(TRANSLATION), &b) {
                                Ok(()) => (true, format!("{n} {}", self.t.tx("textos em uso.", "texts in use."))),
                                Err(e) => (false, e.to_string()),
                            },
                            Err(e) if e.is_empty() => (false, self.t.tx("Este arquivo não tem nenhum texto do DarkHub. Nada mudou.", "This file has no text of DarkHub. Nothing changed.").into()),
                            Err(e) => (false, format!("{} {e}", self.t.tx("Não deu para ler a tradução. Nada mudou:", "The translation could not be read. Nothing changed:"))),
                        });
                    }
                }
                if ui::button(ui, self.t.tx("Salvar modelo...", "Save template..."), true).clicked() {
                    if let Some(f) = rfd::FileDialog::new().set_file_name("darkhub-translation.json").save_file() {
                        self.notice = Some(match std::fs::write(f, self.t.model()) {
                            Ok(()) => (true, self.t.tx("Modelo salvo. Traduza só o lado direito de cada linha e importe o arquivo aqui.", "Template saved. Translate only the right side of each line and import the file here.").into()),
                            Err(e) => (false, e.to_string()),
                        });
                    }
                }
                let file = settings::data_dir().join(TRANSLATION);
                if self.t.imported() && ui::button(ui, self.t.tx("Remover", "Remove"), true).clicked() {
                    match std::fs::remove_file(file) {
                        Ok(()) => self.t.clear_import(),
                        Err(e) => self.notice = Some((false, e.to_string())),
                    }
                }
            });
        });
        ui::card(ui, |ui| {
            self.start_card(ui);
        });
        if let Some((ok, s)) = &self.notice {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        ui::card(ui, |ui| {
            ui::facts(ui, "about", &[
                (self.t.tx("Versão", "Version").into(), env!("CARGO_PKG_VERSION").into()),
                (self.t.tx("Administrador", "Administrator").into(), if dh_core::sys::elevated() { self.t.tx("sim", "yes") } else { self.t.tx("não", "no") }.into()),
                (self.t.tx("Pasta de dados", "Data folder").into(), settings::data_dir().display().to_string()),
            ]);
            ui.horizontal(|ui| {
                if ui::button(ui, self.t.tx("Abrir pasta de dados", "Open data folder"), true).clicked() {
                    dh_core::sys::open_path(&settings::data_dir());
                }
                if ui::button(ui, self.t.tx("Procurar atualização", "Check for updates"), !self.update.running()).clicked() {
                    self.asked = true;
                    self.update.start(ui.ctx(), update::check);
                }
                if ui::button(ui, "GitHub", true).clicked() {
                    dh_core::sys::open_url("https://github.com/Pokeralho/darkhub-suite");
                }
                if !dh_core::sys::elevated() {
                    ui::reopen_admin(ui, &self.t, "settings");
                }
                if self.update.running() {
                    ui.spinner();
                }
            });
        });
        if self.settings != before {
            self.t.lang = self.settings.lang();
            if let Some(t) = &self.tray {
                t.texts(&self.t);
            }
            self.save_settings();
        }
    }
}

const TRANSLATION: &str = "translation.json";

/// The chosen item of the menu: light behind it and the bead of the brand on the edge.
fn lit(r: egui::Rect) -> egui::Shape {
    egui::Shape::Vec(vec![egui::Shape::rect_filled(r, 8.0, P.raised), egui::Shape::circle_filled(pos2(r.left(), r.center().y), 3.0, P.corona)])
}

/// Where the keyboard is.
fn ring(ui: &Ui, rect: egui::Rect, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, P.corona), StrokeKind::Inside);
    }
}

/// An arrow that moves a little, `to` one side, under the mouse.
fn icon_button(ui: &mut Ui, icon: &'static str, name: &str, size: egui::Vec2, to: f32) -> bool {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    ring(ui, rect, &r);
    let h = motion::on(ui.ctx(), r.id, r.hovered(), motion::FAST);
    ui::icon_at(ui, icon, rect.center() + vec2(to * h, 0.0), 14.0, P.muted.lerp_to_gamma(P.strong, h));
    r.on_hover_text(name).clicked()
}

fn menu_item(ui: &mut Ui, label: &str, icon: &'static str, on: bool, ready: bool, narrow: bool, enter: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    if !ui.is_rect_visible(rect) {
        return r.clicked();
    }
    let h = motion::on(ui.ctx(), r.id.with("hot"), r.hovered(), motion::FAST);
    if (h > 0.0 || enter) && !on {
        ui.painter().rect_filled(rect, 8.0, P.card.gamma_multiply(if enter { 1.0 } else { h }));
    }
    if enter {
        ui.painter().text(pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, "Enter", theme::mono(10.0), P.muted);
    }
    ring(ui, rect, &r);
    let color = if on { P.strong } else if !ready { P.muted } else { P.soft.lerp_to_gamma(P.text, h) };
    let x = rect.left() + 18.0; // the same place in both widths, so the icons stay put while the menu folds
    ui::icon_at(ui, icon, pos2(x, rect.center().y), 16.0, if on { P.corona } else { color });
    if !narrow {
        let font = if on { theme::medium(12.5) } else { egui::FontId::proportional(12.5) };
        let g = ui.painter().layout_no_wrap(label.to_string(), font, color);
        ui.painter().with_clip_rect(rect.shrink2(vec2(6.0, 0.0)).with_max_x(rect.right() - if enter { 46.0 } else { 6.0 })).galley(pos2(rect.left() + 36.0, rect.center().y - g.size().y / 2.0), g, color);
    }
    if narrow { r.on_hover_text(label).clicked() } else { r.clicked() }
}

/// A window without the system frame has no resize border of its own.
fn resize_border(ui: &Ui) {
    use egui::viewport::ResizeDirection as D;
    let ctx = ui.ctx();
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let r = ctx.content_rect();
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let e = 5.0;
    let (w, ea, n, s) = (p.x < r.left() + e, p.x > r.right() - e, p.y < r.top() + e, p.y > r.bottom() - e);
    let (dir, cur) = match (n, s, w, ea) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNwSe),
        (true, _, _, true) => (D::NorthEast, CursorIcon::ResizeNeSw),
        (_, true, true, _) => (D::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (D::North, CursorIcon::ResizeVertical),
        (_, true, ..) => (D::South, CursorIcon::ResizeVertical),
        (_, _, true, _) => (D::West, CursorIcon::ResizeHorizontal),
        (_, _, _, true) => (D::East, CursorIcon::ResizeHorizontal),
        _ => return,
    };
    ctx.set_cursor_icon(cur);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

impl eframe::App for App {
    /// Pages give back what they changed for a while (latency settings, PresentMon) when they go away.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.tray = None;
        if let Some(w) = self.window {
            if let Some((at, max)) = w.place() {
                (self.settings.window, self.settings.maximized) = (Some(at), max);
                self.save_settings();
            }
            w.hide();
        }
        self.pages.clear();
    }

    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(f) = &mut self.film {
            f.input(ctx, raw);
        }
    }

    /// Here and not in `ui`, which a minimised window does not get.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.settings.close_to_tray && self.tray.is_some() && !ui::QUIT.load(std::sync::atomic::Ordering::Relaxed) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if let Some(w) = self.window {
                w.hide();
            }
        } else if !self.leave && !dh_core::proc::busy().is_empty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ui::QUIT.store(false, std::sync::atomic::Ordering::Relaxed);
            self.leaving = true;
            if let Some(w) = self.window {
                w.show();
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.hide_at.is_some_and(|n| ctx.cumulative_frame_nr() >= n) {
            self.hide_at = None;
            if let (Some(w), Some(_)) = (self.window, &self.tray) {
                w.hide();
            }
        } else if self.hide_at.is_some() {
            ctx.request_repaint();
        }
        if let Some(id) = shell::LINK.swap(false, std::sync::atomic::Ordering::Relaxed).then(shell::take_link).flatten() {
            self.open("presets");
            if let Some(p) = self.pages.get_mut("presets") {
                p.open_tab(&format!("install:{id}"));
            }
        }
        if let Some(r) = self.installing.poll() {
            match r.unwrap_or_else(|()| Err("--".into())) {
                Ok(()) => ui::quit(&ctx), // the installer waits for this copy to leave
                Err(e) => self.notice = Some((false, match e.as_str() {
                    "busy" => self.t.tx("A nova versão está baixada. Quando o que está em andamento terminar, clique em Atualizar agora.", "The new version is downloaded. When the work in progress ends, click Update now.").into(),
                    "refused" => self.t.tx("O Windows não abriu o instalador. O download está guardado: clique em Atualizar agora para tentar de novo.", "Windows did not open the installer. The download is kept: click Update now to try again.").into(),
                    "cancelled" => self.t.tx("Atualização cancelada. Nada foi alterado.", "Update cancelled. Nothing was changed.").into(),
                    "SHA-256" => self.t.tx("O arquivo baixado não confere com o publicado. Nada foi instalado.", "The downloaded file does not match the published one. Nothing was installed.").into(),
                    e => format!("{} {e}", self.t.tx("Não deu para atualizar:", "Could not update:")),
                })),
            }
        }
        if let Some(r) = self.update.poll() {
            let asked = std::mem::take(&mut self.asked);
            match r.unwrap_or_else(|()| Err("--".into())) {
                Ok(Some(n)) => self.newer = Some(n),
                Ok(None) if asked => self.notice = Some((true, self.t.tx("Você já usa a versão mais nova.", "You already have the newest version.").into())),
                Err(e) if asked => self.notice = Some((false, format!("{} {e}", self.t.tx("Não deu para consultar o GitHub:", "Could not reach GitHub:")))),
                _ => {}
            }
        }
        if let Some(n) = update::FOUND.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.newer = Some(n);
        }
        if let Some(r) = self.setting_autostart.poll() {
            if let Err(e) = r.unwrap_or_else(|()| Err("--".into())) {
                self.notice = Some((false, format!("{} {e}", self.t.tx("Não deu para mudar o início com o Windows:", "The start with Windows could not be changed:"))));
            }
            self.asking_autostart.start(&ctx, shell::autostart); // what Windows really has now
        }
        if let Some(Ok(a)) = self.asking_autostart.poll() {
            self.autostart = a;
        }
        self.ask_to_leave(&ctx);
        ui.painter().rect_filled(ctx.content_rect(), 0.0, P.bg);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::K)) {
            self.peek = true;
            self.focus_search = true;
        }
        let bare = egui::Frame::new().fill(P.bg);
        egui::Panel::top("title").exact_size(40.0).show_separator_line(false).resizable(false).frame(bare).show(ui, |ui| self.title_bar(ui));
        let wide = motion::to(&ctx, egui::Id::unique("menu-wide"), if self.settings.nav_collapsed && !self.peek { 60.0 } else { 232.0 }, motion::SLOW);
        egui::Panel::left("menu").exact_size(wide).resizable(false).show_separator_line(false).frame(bare.inner_margin(Margin { left: 10, right: 10, top: 2, bottom: 6 })).show(ui, |ui| self.menu(ui, wide < 150.0));
        let main = egui::Frame::new().fill(P.panel).stroke(Stroke::new(1.0, P.line)).corner_radius(CornerRadius { nw: 14, ..Default::default() });
        let e = motion::page(&ctx, egui::Id::unique(self.page));
        egui::CentralPanel::default().frame(main).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(self.page).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 24 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    motion::arriving(ui, e, 8.0, |ui| {
                    if matches!(self.page, "home" | "settings") {
                        self.update_notice(ui);
                    }
                    if self.page == "home" {
                        self.home_notices(ui);
                    }
                    if self.page == "settings" {
                        return self.settings_page(ui);
                    }
                    let mut go = None;
                    let mut cx = Cx { t: &self.t, sensors: &self.sensors, go: &mut go };
                    show_page(&mut self.pages, self.page, ui, &mut cx);
                    if let Some(id) = go {
                        self.open(id);
                    }
                    });
                });
            });
        });
        resize_border(ui);
        #[cfg(debug_assertions)]
        if let (Some(f), Some(s)) = (&mut self.film, &self.shot) {
            if f.frame(&ctx, &s.file, _frame.info().cpu_usage) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        self.take_shot(&ctx);
    }
}

impl App {
    fn take_shot(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shot else { return };
        ctx.request_repaint();
        if s.asked || ctx.input(|i| i.time) < s.after {
            return;
        }
        s.asked = true;
        let (file, ctx2) = (s.file.clone(), ctx.clone());
        ctx.request_screenshot(move |i| {
            if let Err(e) = image::save_buffer(&file, i.as_raw(), i.width() as u32, i.height() as u32, image::ColorType::Rgba8) {
                eprintln!("{e}");
            }
            ctx2.send_viewport_cmd(ViewportCommand::Close);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::{NodeT, Queryable}};

    fn harness(lang: Lang, page: &'static str, sensors: Sensors) -> Harness<'static, Pages> {
        let mut first = true;
        Harness::builder().with_size(vec2(1100.0, 900.0)).build_ui_state(
            move |ui, p: &mut Pages| {
                if std::mem::take(&mut first) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                    motion::set(ui.ctx(), motion::Level::Full);
                }
                motion::page(ui.ctx(), egui::Id::unique(page));
                let mut go = None;
                show_page(p, page, ui, &mut Cx { t: &I18n::new(lang), sensors: &sensors, go: &mut go });
            },
            pages(),
        )
    }
    fn wait(h: &mut Harness<'_, Pages>, what: &str, ok: impl Fn(&Harness<'_, Pages>) -> bool) {
        for _ in 0..600 {
            h.step();
            if ok(h) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("waited too long for {what}");
    }

    #[test]
    fn every_page_draws_in_both_languages() {
        let sensors = Sensors::start(|| {});
        for lang in [Lang::Pt, Lang::En] {
            for i in nav::SECTIONS.iter().flat_map(|s| s.items) {
                let mut h = harness(lang, i.id, sensors.clone());
                h.step();
                h.step();
            }
        }
    }

    /// `DH_UPDATE=1` writes the file again after texts changed.
    #[test]
    fn the_template_has_every_text() {
        use regex::Regex;
        fn rust(dir: &std::path::Path, all: &mut String) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    rust(&p, all);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    all.push_str(&std::fs::read_to_string(p).unwrap().replace("\r\n", "\n"));
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut all = String::new();
        rust(&root.join("app/src"), &mut all);
        rust(&root.join("core/src"), &mut all);
        for c in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
            rust(&c.path().join("src"), &mut all);
        }
        const TEXT: &str = r#""((?:[^"\\]|\\.)*)""#;
        let plain = |s: &str| Regex::new(r"\\\n\s*").unwrap().replace_all(s, "").replace("\\n", "\n").replace("\\\"", "\"").replace("\\\\", "\\");
        let pair = Regex::new(&format!(r"(?s)(?:\btx|Busy::new)\(\s*{TEXT}\s*,\s*{TEXT}")).unwrap();
        let texts = pair.captures_iter(&all).map(|c| plain(&c[2])).filter(|s| s.chars().any(char::is_alphabetic)).collect();
        // a key is in use when written in full, when it fits one put together at run time ("optimizer.{id}.title"), or when
        // each of its parts is written somewhere, here or in the lists the pages read: better one text too many
        let words: std::collections::HashSet<&str> = Regex::new(r#""([\w.-]+)""#).unwrap().captures_iter(&all).map(|c| c.get(1).unwrap().as_str()).collect();
        let hole = Regex::new(r"\{[^}]*\}").unwrap();
        let made: std::collections::HashSet<&str> = Regex::new(r#""([\w.{}:-]*\{[\w.{}:-]*)""#).unwrap().captures_iter(&all).map(|c| c.get(1).unwrap().as_str()).filter(|s| { let s = hole.replace_all(s, ""); s.contains('.') && s.chars().filter(|c| c.is_alphabetic()).count() > 3 }).collect();
        let made: Vec<_> = made.iter().map(|s| hole.split(s).map(regex::escape).collect::<Vec<_>>().join(".+")).collect();
        let made = Regex::new(&format!("^(?:{})$", made.join("|"))).unwrap();
        let mut lists = all.clone();
        for c in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
            for f in ["assets", "src"].iter().flat_map(|d| std::fs::read_dir(c.path().join(d))).flatten().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")) {
                lists.push_str(&std::fs::read_to_string(f.path()).unwrap());
            }
        }
        let quoted = Regex::new(r#""([\w.{}:-]+)""#).unwrap();
        let parts: std::collections::HashSet<&str> = quoted.captures_iter(&lists).flat_map(|c| c.get(1).unwrap().as_str().split('.')).collect();
        let unused = I18n::new(Lang::En).keys().filter(|k| !words.contains(k.as_str()) && !made.is_match(k) && !k.split('.').all(|p| parts.contains(p))).cloned().collect();
        let now = dh_core::i18n::Template { texts, unused };
        if std::env::var_os("DH_UPDATE").is_some() {
            println!("{} texts, {} unused keys", now.texts.len(), now.unused.len());
            std::fs::write(root.join("core/assets/i18n/template.json"), serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
            return;
        }
        assert!(now == dh_core::i18n::Template::load(), "texts changed: run `DH_UPDATE=1 cargo test -p darkhub the_template`");
    }

    #[cfg(all(feature = "dh_media", feature = "dh_network"))]
    #[test]
    fn every_menu_item_has_a_page() {
        let p = pages();
        let missing: Vec<_> = nav::SECTIONS.iter().flat_map(|s| s.items).filter(|i| i.id != "home" && !p.contains_key(i.id)).map(|i| i.id).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// Simulates for real (read only), opens the confirmation and cancels: nothing is ever deleted here.
    #[test]
    fn cleaner_simulates_and_asks_before_deleting() {
        let mut h = harness(Lang::En, "cleaner", Sensors::start(|| {}));
        wait(&mut h, "the list", |h| h.query_by_label("Analyze (simulation)").is_some());
        assert!(h.get_by_label("Clean...").accesskit_node().is_disabled());
        h.get_by_label("Analyze (simulation)").click();
        wait(&mut h, "the simulation", |h| h.query_by_label("Clean...").is_some_and(|n| !n.accesskit_node().is_disabled()));
        h.get_by_label("Clean...").click();
        wait(&mut h, "the question", |h| h.query_by_label("Delete for good?").is_some());
        h.get_by_label("Cancel").click();
        wait(&mut h, "the question to close", |h| h.query_by_label("Delete for good?").is_none());
        assert!(h.query_by_label_contains("freed.").is_none());
    }

    #[cfg(feature = "dh_media")]
    #[test]
    fn youtube_refuses_a_bad_link_without_the_network() {
        let mut h = harness(Lang::En, "youtube", Sensors::start(|| {}));
        h.step();
        h.get_by_role(egui::accesskit::Role::TextInput).focus();
        h.step();
        h.get_by_role(egui::accesskit::Role::TextInput).type_text("not a link");
        h.step();
        h.step();
        let t = I18n::new(Lang::En);
        h.get_by_label(t.t("youtube.search")).click();
        wait(&mut h, "the message", |h| h.query_by_label(t.t("youtube.err.bad-url")).is_some());
    }
}
