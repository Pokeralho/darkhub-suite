//! Window, title bar and menu.
use crate::{guide_page, home, shell, update, welcome};
use dh_core::motion;
use dh_core::i18n::I18n;
use dh_core::sensors::Sensors;
use dh_core::settings::{self, Settings};
use dh_core::theme::{self, P};
use dh_core::{Cx, Page, choices, eclipse, guide, nav, ui};
use eframe::egui::{self, Align, Color32, CornerRadius, Key, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Ui, ViewportCommand, pos2, vec2};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

// a child, to reach the fields of `App`
#[path = "prefs.rs"]
mod prefs;

pub struct Shot {
    pub page: String,
    pub file: PathBuf,
    pub after: f64,
    pub tab: Option<String>,
    pub asked: bool,
}

pub type Pages = HashMap<&'static str, Box<dyn Page>>;

/// A mistake in a page does not take the whole app, nor what the others are doing. What failed is not called again until
/// the person asks: every frame would fail too, with the page half changed, and push the record of the first out of the file.
fn net<R>(stopped: &Cell<bool>, call: impl FnOnce() -> R) -> Option<R> {
    if stopped.get() {
        return None;
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).ok();
    stopped.set(r.is_none());
    r
}
/// The same for what is drawn. In its place, afterwards, a message and a button.
fn draw_in_net(ui: &mut Ui, t: &I18n, stopped: &Cell<bool>, draw: impl FnOnce(&mut Ui)) {
    if !stopped.get() {
        if net(stopped, || draw(ui)).is_none() {
            ui.ctx().request_repaint();
        }
        return;
    }
    ui::empty(ui, "Bug", t.tx("Esta página falhou", "This page failed"), t.tx("O resto do DarkHub continua funcionando. O registro está em Opções, em Diagnóstico.", "The rest of DarkHub goes on working. The record is in Settings, under Diagnostics."), |ui| {
        stopped.set(!ui::primary(ui, t.tx("Abrir de novo", "Open again"), true).clicked());
    });
}
/// A page with the net under everything it is asked.
struct Safe {
    page: Box<dyn Page>,
    stopped: Cell<bool>,
}
impl Page for Safe {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        draw_in_net(ui, cx.t, &self.stopped, |ui| self.page.show(ui, cx));
    }
    fn start(&mut self, ctx: &egui::Context) {
        net(&self.stopped, || self.page.start(ctx));
    }
    fn hidden(&mut self, cx: &mut Cx) {
        net(&self.stopped, || self.page.hidden(cx));
    }
    fn open_tab(&mut self, tab: &str) {
        net(&self.stopped, || self.page.open_tab(tab));
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        net(&self.stopped, || self.page.badge(t)).flatten()
    }
    fn background(&self, t: &I18n) -> Option<dh_core::Background> {
        net(&self.stopped, || self.page.background(t)).flatten()
    }
    fn set_background(&mut self, on: bool, ctx: &egui::Context) {
        net(&self.stopped, || self.page.set_background(on, ctx));
    }
    fn choose(&mut self, on: bool, t: &I18n, ctx: &egui::Context) -> bool {
        net(&self.stopped, || self.page.choose(on, t, ctx)).unwrap_or(true) // one that stopped is not waited for
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        net(&Cell::new(false), || self.page.close()).flatten() // also one that failed gives back what it changed
    }
    fn widget(&mut self, ui: &mut Ui, cx: &mut Cx) {
        net(&self.stopped, || self.page.widget(ui, cx));
    }
}

fn pages() -> Pages {
    #[allow(unused_mut)] // no area enabled
    let mut all = Pages::new();
    #[cfg(feature = "dh_optimizer")]
    all.extend(dh_optimizer::pages());
    #[cfg(feature = "dh_system")]
    all.extend(dh_system::pages());
    #[cfg(feature = "dh_hardware")]
    all.extend(dh_hardware::pages());
    #[cfg(feature = "dh_tuning")]
    all.extend(dh_tuning::pages());
    #[cfg(feature = "dh_network")]
    all.extend(dh_network::pages());
    #[cfg(feature = "dh_games")]
    all.extend(dh_games::pages());
    #[cfg(feature = "dh_media")]
    all.extend(dh_media::pages());
    #[cfg(feature = "dh_tools")]
    all.extend(dh_tools::pages());
    #[cfg(feature = "dh_devices")]
    all.extend(dh_devices::pages());
    #[cfg(feature = "dh_clips")]
    all.extend(dh_clips::pages());
    #[cfg(feature = "dh_desk")]
    all.extend(dh_desk::pages());
    all.insert("guide", Box::new(guide_page::Page::default()));
    all.into_iter().map(|(id, page)| (id, Box::new(Safe { page, stopped: Cell::new(false) }) as Box<dyn Page>)).collect()
}

/// `tools`: the ones this person uses, for the home page.
fn show_page(pages: &mut Pages, id: &'static str, ui: &mut Ui, cx: &mut Cx, tools: &[&'static str]) {
    let icon = if id == "settings" { "Settings" } else { nav::find(id).map_or_else(|| nav::section(id).map_or("Puzzle", |s| s.icon), |i| i.icon) };
    ui::set_here(ui.ctx(), ui::Here { id, icon, tint: hue(id) });
    // the home page and the sections have no page of their own to keep it
    let key = egui::Id::unique(("dh-stopped", id));
    let stopped = Cell::new(ui.data(|d| d.get_temp(key)) == Some(true));
    draw_in_net(ui, cx.t, &stopped, |ui| draw_page(pages, id, ui, cx, tools));
    ui.data_mut(|d| d.insert_temp(key, stopped.get()));
}

fn draw_page(pages: &mut Pages, id: &'static str, ui: &mut Ui, cx: &mut Cx, tools: &[&'static str]) {
    let hub = nav::SECTIONS.iter().find(|s| s.id == id);
    // a file let go on a page that has nothing to do with it goes to where the tools for files are
    if (id == "home" || hub.is_some()) && id != "utilities" {
        let files: Vec<_> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !files.is_empty() {
            shell::drop_again(files);
            *cx.go = Some("utilities");
            ui.ctx().request_repaint();
        }
    }
    if id == "home" {
        home::show(ui, cx, pages, tools);
    } else if let Some(s) = hub {
        home::section(ui, cx, pages, s);
    } else if let Some(p) = pages.get_mut(nav::host(id)) {
        p.show(ui, cx);
    } else {
        ui::title(ui, id, "");
        ui::notice(ui, P.warn, cx.t.tx("Esta página não existe nesta versão do DarkHub.", "This page does not exist in this version of DarkHub."));
    }
}

/// What the installer left, on the first opening of who has nothing, and the language of the command line, which wins.
fn hand_over(mut s: Settings, left: Option<choices::Choices>, lang: Option<&str>) -> Settings {
    if let Some(c) = left {
        if let Some(l) = c.language {
            s.language = l;
        }
        s.invited |= !c.on.is_empty(); // the desktop was asked there
        s.pending = c.on;
    }
    if let Some(l) = lang.and_then(choices::language) {
        s.language = l.into();
    }
    s
}

/// Whether what was chosen goes to the pages now. Never before the welcome, nor on the run that installs the drivers.
fn ready(s: &Settings, drivers: bool) -> bool {
    s.welcomed && !drivers && !s.pending.is_empty()
}

/// One round: the driver first, then each to its page. Each takes it (true) or is asked again; the driver stays until its
/// installation ended, so that closing DarkHub in the middle does not lose it.
fn pass_on(pending: &mut choices::On, mut ask: impl FnMut(&str, bool) -> bool) {
    if let Some(&on) = pending.get(choices::DRIVER)
        && ask(choices::DRIVER, on)
    {
        pending.remove(choices::DRIVER);
    }
    pending.retain(|id, on| id == choices::DRIVER || !ask(id, *on));
}

/// The switches that are not as they were last seen. One seen for the first time is not a change.
fn flipped(seen: &choices::On, now: &choices::On) -> Vec<String> {
    now.iter().filter(|(id, on)| seen.get(*id).is_some_and(|was| was != *on)).map(|(id, _)| id.clone()).collect()
}

/// The person turned it on or off by hand: what the installer had for it is not passed on any more.
pub fn take_over(s: &mut Settings, id: &str) -> bool {
    s.pending.remove(id).is_some()
}

fn hue(id: &str) -> Color32 {
    if id == "settings" { P.text } else { nav::section(id).map_or(P.corona, nav::Section::tint) }
}

pub struct App {
    t: I18n,
    settings: Settings,
    sensors: Sensors,
    page: &'static str,
    /// The one whose tools the menu shows.
    section: &'static nav::Section,
    query: String,
    focus_search: bool,
    pages: Pages,
    shot: Option<Shot>,
    /// The page changed: bring its menu item into view once.
    reveal: bool,
    window: Option<shell::Window>,
    tray: Option<shell::Tray>,
    /// `None` until Windows answers, and `Some(None)` when DarkHub runs as another account than the one at the desktop.
    autostart: Option<Option<bool>>,
    asking_autostart: ui::Job<Option<bool>>,
    setting_autostart: ui::Job<Result<(), String>>,
    /// The settings page has just opened: ask Windows again, another program may have changed it.
    look: bool,
    /// Failures and freezes written down.
    records: [usize; 2],
    count_records: ui::Job<[usize; 2]>,
    /// How many texts of the translation are in use, once it is kept.
    keep_import: ui::Job<Result<usize, String>>,
    ask_import: ui::Ask<Result<Vec<u8>, String>>,
    ask_model: ui::Ask<Result<(), String>>,
    /// Preferences saved for another PC or brought from one: whether they wait for the next start, whether it went well, and what to say.
    ask_carry: ui::Ask<(bool, bool, String)>,
    /// Ctrl+K opened the icon-only menu for a search.
    peek: bool,
    /// DarkHub stopped by itself last time.
    crashed: bool,
    /// As it was left; on the first frame, because doing it to a hidden window shows it.
    maximize: bool,
    /// It opened in the notification area and the window was never shown: winit thinks that it is hidden.
    unseen: bool,
    /// The X hid the window and nobody opened it again.
    away: bool,
    /// What the pages keep working in the background, and when they were asked: each writes a line of text to answer.
    on: Option<(std::time::Instant, Vec<(&'static str, bool)>)>,
    /// Result of the last action of the settings page.
    notice: Option<(bool, String)>,
    update: ui::Job<Result<Option<update::New>, String>>,
    newer: Option<update::New>,
    installing: ui::Job<Result<(), String>>,
    step: std::sync::Arc<update::Step>,
    #[cfg(debug_assertions)]
    film: Option<crate::film::Film>,
    /// The first opening is on screen, and whether it is going away already.
    intro: Option<bool>,
    /// Closing was asked with work in progress: the question is on screen.
    leaving: bool,
    /// Preferences brought from a file wait for the next start, and the person asked for it now.
    brought: bool,
    reopen: bool,
    leave: bool,
    /// The user asked to check: also say when there is nothing new or it failed.
    asked: bool,
    boost: Option<Boost>,
    /// The pages before this one and, after going back, the ones to go forward to.
    past: Vec<&'static str>,
    ahead: Vec<&'static str>,
    /// When this frame began, for `shell::DRAWN`.
    began: std::time::Instant,
    /// Opened to install the drivers: nothing of `pending` is passed on.
    drivers: bool,
    /// Since when `pending` waits for a page in this run, and when the pages were last asked.
    passing: Option<std::time::Instant>,
    passed: Option<std::time::Instant>,
    /// The switches of the pages with something in `pending`, as last seen: a change that `choose` did not make was made by hand.
    seen: choices::On,
    /// The switches that the welcome offers: the ones chosen when it came up.
    offered: Vec<&'static str>,
    /// This person is new, or saw the welcome now: no invitation to the desktop in this run.
    new_here: bool,
    eleven: bool,
    /// A picture of the invitation.
    show_invite: bool,
}
/// What was turned on with the game that the menu of the desktop opened, to be turned off with it.
struct Boost {
    on: Vec<&'static str>,
    over: Arc<std::sync::atomic::AtomicBool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<Shot>, link: Option<String>, hidden: bool, drivers: bool, lang: Option<&'static str>, at: Option<[i32; 4]>, #[cfg(debug_assertions)] birth: std::time::Instant) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::install(&cc.egui_ctx);
        let first = shot.is_none() && !settings::data_dir().join("settings.json").exists();
        // asked before anything is saved: after that this person has something, and what the installer left is not read again
        let newcomer = shot.is_none() && choices::newcomer();
        let mut settings = settings::load::<Settings>("settings");
        if first {
            shell::old_settings(&mut settings);
        }
        settings = hand_over(settings, newcomer.then(choices::read).flatten(), lang);
        // the invitation to the desktop is for who updated (a newcomer is also `first`, which saves below)
        settings.invited |= newcomer;
        // tools that changed name or joined another one
        let mut seen = std::collections::HashSet::new();
        settings.pins = settings.pins.iter().map(|p| nav::id(p).map_or_else(|| p.clone(), Into::into)).filter(|p| seen.insert(p.clone())).collect();
        let last = shell::last_crash();
        let crashed = shot.is_none() && last > settings.crash_seen;
        if first || crashed {
            settings.crash_seen = last;
        }
        if first || crashed || shot.is_none() && lang.is_some() {
            settings::save_later("settings", &settings);
        }
        let ctx = cc.egui_ctx.clone();
        let mut pages = pages();
        let asked = link.as_deref().and_then(|l| l.strip_prefix("page.")).and_then(known);
        let link = match link {
            Some(o) if shell::quiet(&o) => {
                shell::ORDERS.lock().unwrap_or_else(|e| e.into_inner()).push(o);
                None
            }
            l => l.filter(|l| !shell::is_order(l)),
        };
        let mut page = if let Some(p) = asked { p } else if link.is_some() { "presets" } else if drivers { "driver" } else { "home" };
        if let Some(s) = &shot {
            page = known(&s.page).unwrap_or("home");
            // `DARKHUB_ZOOM=1.5`: everything larger, as with a larger scale in Windows
            if let Some(z) = std::env::var("DARKHUB_ZOOM").ok().and_then(|z| z.parse().ok()) {
                cc.egui_ctx.set_zoom_factor(z);
            }
            if s.page == "welcome" {
                settings.pending = choices::Preset::Recommended.on(dh_core::sys::eleven());
            }
            if std::env::var_os("DARKHUB_EN").is_some() {
                settings.language = "en-US".into();
            }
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
        if let (Some(p), true) = (pages.get_mut("driver"), drivers) {
            p.open_tab("setup");
        }
        let mut t = I18n::new(settings.lang());
        if let Ok(b) = std::fs::read(settings::data_dir().join(prefs::TRANSLATION)) {
            let _ = t.import(&b); // a file that no longer fits just leaves the built-in texts
        }
        let (window, mut maximize) = (shell::Window::of(cc), false);
        dh_core::sys::set_window(window.map_or(0, shell::Window::handle));
        let _ = dh_core::sys::AUTOSTART.set((shell::autostart, shell::set_autostart));
        if shot.is_none() {
            motion::set(&cc.egui_ctx, motion::of_windows());
            settings.window = at.or(settings.window);
            if window.zip(settings.window).is_some_and(|(w, at)| w.put(at)) {
                maximize = settings.maximized;
            } else {
                dh_core::window::fit(&cc.egui_ctx);
            }
            if let (false, Some(w)) = (hidden, window) {
                dh_core::window::first_picture(&cc.egui_ctx, w.handle());
            }
            update::watch(&cc.egui_ctx, window, hidden);
            if let Ok(exe) = std::env::current_exe() {
                dh_core::autostart::tidy(exe);
            }
            if let Some(w) = window {
                shell::listen(w, &cc.egui_ctx);
                shell::watch_stops(w, cc.egui_ctx.clone());
                let ctx = cc.egui_ctx.clone();
                let _ = nav::ON_CALL.set(Box::new(move || {
                    w.show();
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }));
            }
        }
        let tray = window.filter(|_| shot.is_none()).and_then(|w| shell::tray(&cc.egui_ctx, w, &t, hidden));
        if let (true, false, Some(w)) = (hidden, tray.as_ref().is_some_and(shell::Tray::there), window) {
            w.show(); // without the icon near the clock nothing would open it
        }
        #[cfg(debug_assertions)]
        let film = shot.as_ref().map_or_else(|| crate::film::Film::live(birth), |s| crate::film::Film::from_env(s.after));
        let intro = match &shot {
            Some(s) => (s.page == "welcome").then_some(false),
            None if !settings.welcomed && link.is_none() && asked.is_none() && !drivers => Some(false),
            None => at.map(|_| true), // an update: the picture of the installer goes away over the page
        };
        let on = |id: &str| settings.pending.get(id) == Some(&true);
        let offered = choices::switches().map(|f| f.id).filter(|id| on(id) || *id == choices::DRIVER && on(choices::FANS)).collect();
        let show_invite = shot.as_ref().is_some_and(|s| s.page == "home" && s.tab.as_deref() == Some("invite"));
        Self {
            #[cfg(debug_assertions)]
            film,
            intro,
            drivers, passing: None, passed: None, seen: Default::default(), offered, new_here: newcomer || intro == Some(false), eleven: dh_core::sys::eleven(), show_invite,
            t, window, maximize, unseen: hidden, away: false, tray, autostart: None, look: true, records: [0; 2], count_records: Default::default(), keep_import: Default::default(), ask_import: Default::default(), ask_model: Default::default(), ask_carry: Default::default(), asking_autostart: ui::Job::default(), setting_autostart: ui::Job::default(), peek: false, crashed, on: None, notice: None, update: ui::Job::default(), newer: None, installing: ui::Job::default(), step: Default::default(), asked: false, boost: None, past: vec![], ahead: vec![], began: std::time::Instant::now(), leaving: false, brought: false, reopen: false, leave: false, settings, sensors: Sensors::start(move || ctx.request_repaint_of(egui::ViewportId::ROOT)), page, section: nav::section(page).unwrap_or(&nav::SECTIONS[0]), query: String::new(), focus_search: false, pages, shot, reveal: true }
    }

    /// The switch of every page that has one, not older than a moment.
    fn switches(&mut self) -> Vec<(&'static str, bool)> {
        let fresh = self.on.take().filter(|o| o.0.elapsed() < std::time::Duration::from_millis(250));
        let read = || (std::time::Instant::now(), self.pages.iter().filter_map(|(id, p)| Some((*id, p.background(&self.t)?.on))).collect());
        self.on.insert(fresh.unwrap_or_else(read)).1.clone()
    }

    /// From the menus of the desktop: nothing of it needs the window.
    fn order(&mut self, ctx: &egui::Context, o: &str) {
        if let Some(p) = self.pages.get_mut("clips") {
            p.open_tab(""); // what it read at the start is only taken by its page, which may never have been seen
        }
        if let Some(id) = o.strip_prefix("flip.").and_then(known) {
            if let Some(p) = self.pages.get_mut(id) && let Some(b) = p.background(&self.t) {
                p.set_background(!b.on, ctx);
                self.chosen(id);
            }
        }
        #[cfg(all(feature = "dh_desk", feature = "dh_games"))]
        if let Some((with, game)) = dh_desk::Play::read(o) {
            let again = self.boost.is_some();
            if !again {
                self.on = None;
                let now = self.switches();
                let on: Vec<_> = [(with.latency, "ultra-latency"), (with.overlay, "overlay"), (with.clips, "clips"), (with.fps > 0, "darkpacer")].into_iter().filter(|w| w.0 && now.contains(&(w.1, false))).map(|w| w.1).collect();
                if with.fps > 0 && let Some(p) = self.pages.get_mut("darkpacer") {
                    p.open_tab(&format!("hold:{}", with.fps));
                }
                for id in &on {
                    if let Some(p) = self.pages.get_mut(id) {
                        // the page itself only arms it, when it waits for another game
                        if *id == "ultra-latency" { p.open_tab("now") } else { p.set_background(true, ctx) }
                    }
                }
                self.boost = Some(Boost { on, over: Default::default() });
            }
            let over = self.boost.as_ref().map(|b| b.over.clone()).unwrap_or_default();
            let (c, gpu) = (ctx.clone(), self.sensors.snapshot().main_gpu().map_or(String::new(), |g| g.name.clone()));
            let r = dh_games::play(game, with.windows, &gpu, move || {
                over.store(true, std::sync::atomic::Ordering::Relaxed);
                c.request_repaint_of(egui::ViewportId::ROOT);
            });
            if let Err([pt, en]) = r {
                dh_core::sys::notify("DarkHub", self.t.tx(&pt, &en), true);
                if !again {
                    self.unboost(ctx);
                }
            }
        }
        self.on = None;
        ctx.request_repaint_after(std::time::Duration::from_millis(600)); // what was asked is on by then, and the menus know
    }
    fn unboost(&mut self, ctx: &egui::Context) {
        let Some(b) = self.boost.take() else { return };
        for id in b.on {
            if let Some(p) = self.pages.get_mut(id) {
                if id == "ultra-latency" { p.open_tab("off") } else { p.set_background(false, ctx) }
            }
        }
        if let Some(p) = self.pages.get_mut("darkpacer") {
            p.open_tab("hold:");
        }
        self.on = None;
    }

    /// A switch was flipped by hand.
    fn chosen(&mut self, id: &str) {
        if take_over(&mut self.settings, id) {
            self.save_settings();
        }
    }

    /// The switches of the pages that still have something pending. One that does not know yet is left out.
    fn pending_switches(&self) -> choices::On {
        self.settings.pending.keys().filter_map(|id| Some((id.clone(), self.pages.get(id.as_str())?.background(&self.t)?.on))).collect()
    }

    /// What was chosen in the installer goes to its pages, which may still be reading their files: asked again in a moment,
    /// for two minutes. What is left then waits for the next start.
    fn pass_choices(&mut self, ctx: &egui::Context) {
        const AGAIN: std::time::Duration = std::time::Duration::from_millis(300);
        if self.shot.is_some() || self.settings.pending.is_empty() {
            return;
        }
        // a switch flipped on the screen of its page, also before the welcome or while the item waits
        let now = self.pending_switches();
        for id in flipped(&self.seen, &now) {
            self.chosen(&id);
        }
        self.seen.extend(now);
        if !ready(&self.settings, self.drivers) || self.passing.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() >= 120 {
            return;
        }
        if self.passed.is_none_or(|t| t.elapsed() >= AGAIN) {
            self.passed = Some(std::time::Instant::now());
            let had = self.settings.pending.len();
            let (pages, t) = (&mut self.pages, &self.t);
            pass_on(&mut self.settings.pending, |id, on| {
                if id != choices::DRIVER {
                    return pages.get_mut(id).is_none_or(|p| p.choose(on, t, ctx));
                }
                let Some(p) = pages.get_mut(choices::FANS).filter(|_| on) else { return true };
                p.open_tab("pawnio"); // it ignores the repeats
                choices::BROUGHT.load(std::sync::atomic::Ordering::Relaxed)
            });
            // what `choose` changed is not by hand
            let now = self.pending_switches();
            self.seen.extend(now);
            if self.settings.pending.len() != had {
                self.on = None;
                self.save_settings();
            }
        }
        if !self.settings.pending.is_empty() {
            ctx.request_repaint_after_for(AGAIN, egui::ViewportId::ROOT);
        }
    }

    /// For who updated: the desktop is there and off. Gives the page to open.
    fn invitation(&mut self, ui: &mut Ui) -> Option<&'static str> {
        let open = self.settings.welcomed && !self.settings.invited && !self.new_here && self.eleven;
        let desk = self.pages.get("desk").and_then(|p| p.background(&self.t)).map(|b| b.on);
        let what = if self.show_invite { home::Invite::Show } else { home::invite(open, desk) };
        let answer = match what {
            home::Invite::Show => home::invitation(ui, &self.t),
            home::Invite::Done => Some(false),
            home::Invite::Wait => None,
        }?;
        self.settings.invited = true;
        self.save_settings();
        answer.then_some("desk")
    }

    fn ask_to_leave(&mut self, ctx: &egui::Context) {
        if !self.leaving {
            return;
        }
        let work: Vec<_> = dh_core::proc::busy().iter().map(|b| format!("• {}", self.t.tx(b.0, b.1))).collect();
        if work.is_empty() {
            (self.leaving, self.reopen) = (false, false); // it ended meanwhile; the user is still here and closes when they want
            return;
        }
        let text = format!("{}\n{}", self.t.tx("Fechar agora interrompe:", "Closing now interrupts:"), work.join("\n"));
        if let Some(yes) = ui::confirm(ctx, &self.t, "leave", self.t.tx("Fechar com trabalho em andamento?", "Close with work in progress?"), &text, self.t.tx("Fechar mesmo assim", "Close anyway")) {
            self.leaving = false;
            self.reopen &= yes;
            if yes {
                self.leave = true;
                ui::quit(ctx);
            }
        }
    }

    /// The page on screen stops being seen: it goes quiet and covers what is secret.
    fn page_hidden(&mut self) {
        if let Some(p) = self.pages.get_mut(nav::host(self.page)) {
            p.hidden(&mut Cx { t: &self.t, sensors: &self.sensors, go: &mut None });
        }
    }

    fn open(&mut self, id: &'static str) {
        if id != self.page {
            self.page_hidden();
            self.past.push(self.page);
            self.ahead.clear();
            if matches!(self.page, "settings" | "home") {
                self.notice = None; // it was read there
            }
        }
        self.peek = false;
        self.look = true;
        self.page = id;
        if let Some(s) = nav::section(id) {
            self.section = s;
        } else if id.starts_with("ext__") {
            self.section = &nav::SECTIONS[0];
        }
        if nav::find(id).is_some() && !matches!(id, "home" | "guide") {
            self.settings.opened.insert(0, id.into());
            self.settings.opened.truncate(60);
            self.save_settings();
        }
        self.reveal = true;
        self.query.clear();
        if let (Some(tab), Some(p)) = (nav::take_tab(id), self.pages.get_mut(nav::host(id))) {
            p.open_tab(&tab);
        }
        if id.starts_with("ext__") && let Some(p) = self.pages.get_mut("presets") {
            p.open_tab(id);
        }
    }

    /// The page before this one, or the one that going back left.
    fn step_page(&mut self, back: bool) {
        let (mut past, mut ahead) = (std::mem::take(&mut self.past), std::mem::take(&mut self.ahead));
        let (from, to) = if back { (&mut past, &mut ahead) } else { (&mut ahead, &mut past) };
        // a screen of an extension that was removed meanwhile is skipped
        while let Some(id) = from.pop() {
            if known(id).is_some() && id != self.page {
                to.push(self.page);
                self.open(id);
                break;
            }
        }
        (self.past, self.ahead) = (past, ahead);
    }

    /// Where the window is now, for the next start.
    fn keep_place(&mut self) {
        if let Some((at, max)) = self.window.and_then(shell::Window::place) {
            (self.settings.window, self.settings.maximized) = (Some(at), max || self.maximize); // still waiting for the first frame
            self.save_settings();
        }
    }

    fn save_settings(&self) {
        if self.shot.is_some() {
            return; // pictures leave the user's preferences alone
        }
        settings::save_later("settings", &self.settings);
    }

    fn pin(&mut self, id: &str) {
        let had = self.settings.pins.len();
        self.settings.pins.retain(|p| p != id);
        if self.settings.pins.len() == had {
            self.settings.pins.push(id.into());
        }
        self.save_settings();
    }

    /// What the home page keeps at hand: the pinned tools, then the ones opened the most lately, then a few good ones to start with.
    fn tools(&self) -> Vec<&'static str> {
        let mut used: Vec<(&str, usize)> = vec![];
        for id in &self.settings.opened {
            match used.iter_mut().find(|u| u.0 == id) {
                Some(u) => u.1 += 1,
                None => used.push((id, 1)),
            }
        }
        used.sort_by_key(|u| std::cmp::Reverse(u.1)); // stable: the newest first among equals
        let first = ["library", "optimizer", "overlay", "cleaner", "driver", "spacesniffer", "monitor", "converter"];
        let mut all: Vec<&'static str> = vec![];
        for id in self.settings.pins.iter().map(String::as_str).chain(used.iter().map(|u| u.0)).chain(first) {
            if let Some(i) = nav::id(id).and_then(nav::find).filter(|i| !all.contains(&i.id)) {
                all.push(i.id);
            }
        }
        all.truncate(8);
        all
    }

    fn title_bar(&mut self, ui: &mut Ui) {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let size = if max { ("Restore", self.t.tx("Restaurar", "Restore")) } else { ("Square", self.t.t("window.maximize")) };
        eclipse::title_bar(ui, env!("CARGO_PKG_VERSION"), max, &[
            ("X", self.t.t("window.close"), ViewportCommand::Close),
            (size.0, size.1, ViewportCommand::Maximized(!max)),
            ("Minus", self.t.t("window.minimize"), ViewportCommand::Minimized(true)),
        ]);
    }

    /// The sections: always in sight, each with its icon and hue.
    fn rail(&mut self, ui: &mut Ui) {
        let mut go = None;
        ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
        let light = ui.painter().add(egui::Shape::Noop);
        let mut here = None;
        // in the smallest window all of them fit too: under them come the search, the button of the list and the settings
        let tall = ((ui.available_height() - 72.0) / (nav::SECTIONS.len() + 1) as f32 - 4.0).clamp(42.0, 54.0).floor();
        for s in nav::SECTIONS {
            let on = self.page != "settings" && self.section.id == s.id;
            let r = rail_item(ui, tall, s.name(&self.t), s.icon, s.tint(), on, if s.id == "overview" { "" } else { s.about(&self.t) });
            if on {
                here = Some(r.rect);
            }
            if r.clicked() {
                go = Some(s.front());
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let r = rail_item(ui, tall, nav::name(&self.t, "settings"), "Settings", P.text, self.page == "settings", if self.newer.is_some() { self.t.tx("Há uma versão nova do DarkHub", "There is a new version of DarkHub") } else { nav::about(&self.t, "settings") });
            if self.newer.is_some() {
                ui.painter().circle_filled(r.rect.center_top() + vec2(13.0, 12.0), 3.5, P.corona);
            }
            if self.page == "settings" {
                here = Some(r.rect);
            }
            if r.clicked() {
                go = Some("settings");
            }
            let folded = self.folded(ui.ctx());
            // in a narrow window the list folds by itself, and the button opens it over that
            let tip = if folded { self.t.t("nav.expand") } else { self.t.t("nav.collapse") };
            if icon_button(ui, "PanelLeft", tip, vec2(ui.available_width(), 28.0)) {
                if narrow(ui.ctx()) {
                    self.peek = folded;
                } else {
                    self.peek = false;
                    self.settings.nav_collapsed = !folded; // what is seen, also when a search opened it over the preference
                    self.save_settings();
                }
            }
            if folded && icon_button(ui, "Search", &format!("{} (Ctrl K)", self.t.t("nav.search")), vec2(ui.available_width(), 28.0)) {
                (self.peek, self.focus_search) = (true, true);
            }
        });
        if let Some(r) = here {
            // the light travels to the section that opened
            let y = motion::to(ui.ctx(), egui::Id::unique("rail-light"), r.top(), motion::SLOW);
            ui.painter().set(light, egui::epaint::RectShape::filled(r.with_min_y(y).with_max_y(y + r.height()), 12, P.raised));
        }
        if let Some(id) = go {
            self.open(id);
        }
    }

    /// The list of tools is out of sight.
    fn folded(&self, ctx: &egui::Context) -> bool {
        (self.settings.nav_collapsed || narrow(ctx)) && !self.peek
    }

    /// The tools of the section, or what was found.
    fn column(&mut self, ui: &mut Ui) {
        let (mut go, mut pin, mut tab, mut part) = (None, None, "", None);
        let r = ui::search(ui, &mut self.query, self.t.t("nav.search"), ui.available_width());
        if self.query.is_empty() {
            ui.painter().text(pos2(r.rect.right() - 10.0, r.rect.center().y), egui::Align2::RIGHT_CENTER, "Ctrl K", theme::mono(10.0), P.muted);
        }
        if std::mem::take(&mut self.focus_search) {
            r.request_focus();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.peek = false;
        }
        let searching = !self.query.trim().is_empty();
        // the arrow down leaves the field for what is after the one that Enter opens
        let down = searching && r.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown));
        let (hint, mut rows) = (!searching || r.has_focus() || r.lost_focus(), vec![]);
        let found = nav::find_tools(&self.t, &self.query);
        // what Enter opens
        let best = found.first().copied().or_else(|| nav::extra(&self.t, &self.query).first().map(|x| x.id)).filter(|_| searching);
        let entered = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if entered {
            go = best;
        }
        ui.add_space(8.0);
        egui::ScrollArea::vertical().id_salt(("menu", searching, self.section.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let light = ui.painter().add(egui::Shape::Noop);
            let origin = ui.min_rect().top();
            let (mut any, mut here) = (false, None);
            let head = |ui: &mut Ui, text: &str| {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                ui.painter().text(pos2(rect.left() + 10.0, rect.bottom() - 6.0), egui::Align2::LEFT_BOTTOM, text, theme::medium(11.5), P.muted);
            };
            for s in nav::SECTIONS {
                let name = s.name(&self.t);
                let items: Vec<_> = s.items.iter().filter(|i| if searching { found.contains(&i.id) } else { s.id == self.section.id }).collect();
                if items.is_empty() {
                    continue;
                }
                any = true;
                head(ui, name);
                for i in items {
                    let on = self.page == i.id;
                    let r = self.tool(ui, i, s.tint(), on, hint && best == Some(i.id), &mut pin);
                    rows.push((r.id, best == Some(i.id)));
                    if on {
                        here = Some(r.rect);
                        if std::mem::take(&mut self.reveal) {
                            ui.scroll_to_rect(r.rect, None); // no alignment given: only when the item is out of sight
                        }
                    }
                    if r.clicked() {
                        go = Some(i.id);
                    }
                }
            }
            // the section of one tool has room for the ones of the person too
            let home = !searching && (self.section.id == "overview" || self.section.items.len() == 1);
            let extra = if searching || home { nav::extra(&self.t, &self.query) } else { vec![] };
            if !extra.is_empty() {
                any = true;
                ui.add_space(8.0);
                head(ui, self.t.t("nav.cat.extensions"));
            }
            for x in extra {
                let r = menu_item(ui, &Row { name: x.title(&self.t), icon: x.icon, tint: P.corona, on: self.page == x.id, enter: hint && best == Some(x.id), about: "", state: None, pin: None }).0;
                rows.push((r.id, best == Some(x.id)));
                if self.page == x.id {
                    here = Some(r.rect);
                }
                if r.clicked() {
                    go = Some(x.id);
                }
            }
            if home {
                // the ones of this section are right above
                let other = |id: &String| nav::find(id).filter(|i| nav::section(i.id).is_some_and(|s| s.id != "overview" && s.id != self.section.id));
                let pins: Vec<_> = self.settings.pins.iter().filter_map(other).collect();
                let mut lately: Vec<_> = vec![];
                for i in self.settings.opened.iter().filter_map(other) {
                    if lately.len() < 5 && ![&pins, &lately].iter().any(|l| l.iter().any(|x| x.id == i.id)) {
                        lately.push(i);
                    }
                }
                for (title, list) in [(self.t.tx("Fixados", "Pinned"), pins), (self.t.tx("Usados há pouco", "Used lately"), lately)] {
                    if list.is_empty() {
                        continue;
                    }
                    ui.add_space(8.0);
                    head(ui, title);
                    for i in list {
                        if self.tool(ui, i, hue(i.id), false, false, &mut pin).clicked() {
                            go = Some(i.id);
                        }
                    }
                }
            }
            if searching && found.contains(&"settings") {
                any = true;
                ui.add_space(8.0);
                let r = menu_item(ui, &Row { name: nav::name(&self.t, "settings"), icon: "Settings", tint: P.text, on: self.page == "settings", enter: hint && best == Some("settings"), about: nav::about(&self.t, "settings"), state: None, pin: None }).0;
                rows.push((r.id, best == Some("settings")));
                if r.clicked() {
                    go = Some("settings");
                }
            }
            // what a tool does is found too, and opens in its place
            let parts = if searching { guide::search(&self.t, &self.query, 6) } else { vec![] };
            if !parts.is_empty() {
                any = true;
                ui.add_space(8.0);
                head(ui, self.t.tx("Funções", "Functions"));
            }
            for (x, p) in parts {
                let enter = best.is_none() && part.is_none();
                let icon = nav::find(x.id).map_or("Settings", |i| i.icon);
                let r = menu_item(ui, &Row { name: p.name.of(&self.t), icon, tint: hue(x.id), on: false, enter: hint && enter, about: &format!("{}: {}", nav::name(&self.t, x.id), p.text.of(&self.t)), state: None, pin: None }).0;
                rows.push((r.id, enter));
                if enter {
                    part = Some((x.id, p.tab)); // the first one: Enter opens it when no tool fits
                }
                if r.clicked() || enter && entered {
                    (go, tab) = (Some(x.id), p.tab);
                }
            }
            if !any {
                ui::help(ui, self.t.t("nav.searchEmpty"));
            }
            if down && let Some(id) = rows.iter().position(|r| r.1).and_then(|n| rows.get(n + 1)).or(rows.first()) {
                ui.memory_mut(|m| {
                    m.request_focus(id.0);
                    m.move_focus(egui::FocusDirection::None); // egui would go one further with the same key
                });
            }
            if let Some(r) = here {
                let y = origin + motion::to(ui.ctx(), egui::Id::unique(("menu-light", self.section.id)), r.top() - origin, if searching { 0.0 } else { motion::SLOW });
                ui.painter().set(light, lit(r.with_min_y(y).with_max_y(y + r.height())));
            }
        });
        if let Some(id) = pin {
            self.pin(id);
        }
        if let Some(id) = go {
            if searching {
                // the list that comes in its place would show the keyboard on another tool
                ui.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
            }
            if !tab.is_empty() {
                nav::set_tab(id, tab);
            }
            self.open(id);
        }
    }

    /// A tool in the menu: the dot at its end says that it is on or that it waits for something, without opening it.
    fn tool(&self, ui: &mut Ui, i: &'static nav::Item, tint: Color32, on: bool, enter: bool, pin: &mut Option<&'static str>) -> egui::Response {
        let state = self.pages.get(i.id).and_then(|p| p.badge(&self.t)).filter(|s| s.1 != P.muted);
        let pinned = self.settings.pins.iter().any(|p| p == i.id);
        let words = if pinned { self.t.tx("Desafixar", "Unpin") } else { self.t.tx("Fixar no início", "Pin to home") };
        let row = Row { name: nav::name(&self.t, i.id), icon: i.icon, tint, on, enter, about: nav::about(&self.t, i.id), state: state.as_ref().map(|s| (s.0.as_str(), s.1)), pin: (i.id != "home").then_some((pinned, words)) };
        let (r, toggled) = menu_item(ui, &row);
        if toggled {
            *pin = Some(i.id);
        }
        r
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
                    ui.label(if done < total { format!("{} / {}", self.t.bytes(done as f64), self.t.bytes(total as f64)) } else { self.t.tx("Conferindo e instalando.", "Checking and installing.").into() });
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
    }
}

/// The id of a page, of a section or of the settings.
fn known(p: &str) -> Option<&'static str> {
    if p == "settings" { Some("settings") } else { nav::id(p).or_else(|| nav::section(p).filter(|s| s.id != "overview").map(nav::Section::front)) }
}

/// The chosen item of the menu: light behind it and the bead of the brand on the edge.
fn lit(r: egui::Rect) -> egui::Shape {
    egui::Shape::Vec(vec![egui::Shape::rect_filled(r, 10.0, P.raised), egui::Shape::circle_filled(pos2(r.left(), r.center().y), 3.0, P.corona)])
}

/// Where the keyboard is.
fn ring(ui: &Ui, rect: egui::Rect, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, P.corona), StrokeKind::Inside);
    }
}

fn icon_button(ui: &mut Ui, icon: &'static str, name: &str, size: egui::Vec2) -> bool {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    ring(ui, rect, &r);
    let h = motion::on(ui.ctx(), r.id, r.hovered(), motion::FAST);
    ui.painter().rect_filled(rect, 10.0, P.raised.gamma_multiply(0.8 * h));
    ui::icon_lit(ui, icon, rect.center(), 17.0, P.muted.lerp_to_gamma(P.strong, h), h);
    r.on_hover_text(name).clicked()
}

/// The list of tools would squeeze the page.
fn narrow(ctx: &egui::Context) -> bool {
    ctx.content_rect().width() < 1200.0
}

/// Beside the menu, so that it never covers the next item.
fn aside(r: &egui::Response, add: impl FnOnce(&mut Ui)) {
    let mut tip = egui::Tooltip::for_enabled(r);
    tip.popup = tip.popup.align(egui::RectAlign::RIGHT).gap(10.0);
    tip.show(add);
}

/// A section: its icon over its name.
fn rail_item(ui: &mut Ui, tall: f32, label: &str, icon: &'static str, tint: Color32, on: bool, about: &str) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
    let less = (54.0 - tall) / 2.0;
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    let h = motion::on(ui.ctx(), r.id.with("hot"), r.hovered(), motion::FAST);
    if !on {
        ui.painter().rect_filled(rect, 10.0, P.raised.gamma_multiply(0.8 * h));
    }
    ring(ui, rect, &r);
    let lit = motion::on(ui.ctx(), r.id.with("on"), on || r.hovered(), motion::BASE);
    ui::icon_lit(ui, icon, rect.center_top() + vec2(0.0, 21.0 - less - h), 23.0, P.soft.lerp_to_gamma(tint, lit), lit);
    ui.painter().text(rect.center_bottom() - vec2(0.0, 7.0 - less), egui::Align2::CENTER_BOTTOM, label, theme::medium(10.5), if on { P.strong } else { P.muted.lerp_to_gamma(P.text, h) });
    if !about.is_empty() {
        aside(&r, |ui| { ui.label(about); });
    }
    r
}

struct Row<'a> {
    name: &'a str,
    icon: &'static str,
    tint: Color32,
    on: bool,
    /// Enter opens this one.
    enter: bool,
    about: &'a str,
    state: Option<(&'a str, Color32)>,
    /// Pinned already, and what the button does.
    pin: Option<(bool, &'a str)>,
}

/// The item and whether its pin was clicked.
fn menu_item(ui: &mut Ui, i: &Row) -> (egui::Response, bool) {
    let (label, icon, tint, on, enter) = (i.name, i.icon, i.tint, i.on, i.enter);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, i.state.map_or(label.to_string(), |s| format!("{label}, {}", s.0))));
    if !ui.is_rect_visible(rect) {
        return (r, false);
    }
    let over = r.contains_pointer();
    let h = motion::on(ui.ctx(), r.id.with("hot"), over, motion::FAST);
    if (h > 0.0 || enter) && !on {
        ui.painter().rect_filled(rect, 10.0, P.raised.gamma_multiply(if enter { 0.8 } else { h * 0.8 }));
    }
    let end = pos2(rect.right() - 15.0, rect.center().y);
    let (mut toggled, mut busy) = (false, enter);
    if enter {
        ui.painter().text(end + vec2(5.0, 0.0), egui::Align2::RIGHT_CENTER, "Enter", theme::mono(10.0), P.muted);
    } else if let Some((pinned, words)) = i.pin.filter(|_| over) {
        busy = true;
        let b = ui.interact(egui::Rect::from_center_size(end, egui::Vec2::splat(24.0)), r.id.with("pin"), Sense::click());
        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{words}: {label}")));
        ui::icon_at(ui, "Pin", end, 14.0, if b.hovered() || pinned { P.corona } else { P.muted });
        toggled = b.clicked();
        aside(&b, |ui| { ui.label(words); });
    } else if let Some((_, c)) = i.state {
        busy = true;
        ui.painter().circle_filled(end, 3.0, c);
    }
    if let Some((_, words)) = i.pin {
        r.context_menu(|ui| {
            if ui::act(ui, "Pin", words, true).clicked() {
                toggled = true;
                ui.close();
            }
        });
    }
    ring(ui, rect, &r);
    let color = if on { P.strong } else { P.soft.lerp_to_gamma(P.strong, h) };
    ui::icon_lit(ui, icon, pos2(rect.left() + 20.0, rect.center().y), 17.0, if on { tint } else { P.muted.lerp_to_gamma(tint, h) }, if on { 1.0 } else { h });
    let font = if on { theme::medium(12.5) } else { egui::FontId::proportional(12.5) };
    let g = ui::text_in(ui, label, font, color, rect.width() - if enter { 81.0 } else if busy { 61.0 } else { 46.0 }, 1);
    ui.painter().galley(pos2(rect.left() + 38.0, rect.center().y - g.size().y / 2.0), g, color);
    if !i.about.is_empty() || i.state.is_some() {
        aside(&r, |ui| {
            if let Some((s, c)) = i.state {
                ui.label(RichText::new(s).color(c));
            }
            ui.label(i.about);
        });
    }
    (r, toggled)
}

/// The page follows the keyboard: what Tab reaches comes into view, and the keys of every document move it when nothing
/// on the page took them.
fn scroll_keys(ui: &Ui) {
    let ctx = ui.ctx();
    if ctx.text_edit_focused() || ctx.any_popup_open() || ctx.memory(|m| m.top_modal_layer().is_some()) {
        return;
    }
    let (page, free) = (ui.clip_rect().height() - 60.0, ctx.memory(|m| m.focused()).is_none());
    let by = ctx.input(|i| {
        let hit = |k| if i.modifiers.any() { 0.0 } else { i.num_presses(k) as f32 };
        let line = if free { 60.0 * (hit(Key::ArrowDown) - hit(Key::ArrowUp)) + page * hit(Key::Space) } else { 0.0 };
        line + page * (hit(Key::PageDown) - hit(Key::PageUp)) + 1e6 * (hit(Key::End) - hit(Key::Home))
    });
    if by != 0.0 {
        ui.scroll_with_delta_animation(vec2(0.0, -by), egui::style::ScrollAnimation::none());
    }
}

impl eframe::App for App {
    /// Pages give back what they changed for a while (latency settings, PresentMon), all at once, with the window already gone.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        shell::closing(); // first: who opens DarkHub from now on waits for this copy instead of calling it
        if self.reopen && let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg(shell::AGAIN).spawn();
        }
        let from = std::time::Instant::now();
        self.unboost(&egui::Context::default());
        self.tray = None;
        self.keep_place();
        if let Some(w) = self.window {
            w.hide();
        }
        settings::flush();
        // a page whose end hangs does not keep the program, and its mutex, alive: the next start gives back what is left.
        // The installer waits ten seconds
        let left = Arc::new(Mutex::new(vec!["pages"]));
        let l = left.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(9500));
            settings::flush();
            shell::slow_close(&l.lock().unwrap_or_else(|e| e.into_inner()).join(", "), from);
            shell::end_now();
        });
        let (tx, rx) = std::sync::mpsc::channel();
        for (id, f) in self.pages.iter_mut().filter_map(|(id, p)| Some((*id, p.close()?))) {
            let tx = tx.clone();
            left.lock().unwrap_or_else(|e| e.into_inner()).push(id);
            std::thread::spawn(move || {
                f();
                let _ = tx.send(id);
            });
        }
        drop(tx);
        let done = |id: &str| {
            left.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| *x != id);
            shell::slow_close(id, from);
        };
        self.pages.clear(); // what the others have to save is quick and does not wait for the slow ones
        done("pages");
        settings::flush();
        while let Ok(id) = rx.recv() {
            done(id);
        }
        settings::flush();
        // nothing is left to save. In a virtual machine the rest of the way out sometimes took 7 to 16 s, with no window on the screen
        shell::end_now();
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if raw.viewport_id == egui::ViewportId::ROOT {
            raw.dropped_files.append(&mut shell::dropped());
        }
        #[cfg(debug_assertions)]
        if let Some(f) = &mut self.film {
            f.input(_ctx, raw);
        }
    }

    /// Here and not in `ui`, which a window minimized or in the notification area does not get.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.began = std::time::Instant::now();
        for id in std::mem::take(&mut *shell::FLIPPED.lock().unwrap_or_else(|e| e.into_inner())) {
            if let Some(p) = self.pages.get_mut(id)
                && let Some(b) = p.background(&self.t)
            {
                p.set_background(!b.on, ctx);
                self.on = None;
                self.chosen(id);
            }
        }
        let orders = std::mem::take(&mut *shell::ORDERS.lock().unwrap_or_else(|e| e.into_inner()));
        orders.iter().for_each(|o| self.order(ctx, o));
        if self.boost.as_ref().is_some_and(|b| b.over.load(std::sync::atomic::Ordering::Relaxed)) {
            self.unboost(ctx);
        }
        self.pass_choices(ctx);
        // minimized, near the clock or behind a game
        let unseen = self.shot.is_none() && ctx.input(|i| i.viewport().visible()) == Some(false);
        self.sensors.unseen(unseen);
        #[cfg(feature = "dh_network")]
        dh_network::web::covered(unseen);
        let on = self.switches();
        #[cfg(feature = "dh_desk")]
        if self.shot.is_none() {
            dh_desk::tell(&on);
        }
        if let Some(tray) = &self.tray {
            // also when it was not possible: the mark in the menu follows what really is
            tray.follow(|id| Some(on.iter().any(|s| *s == (id, true))));
        }
        if !ctx.input(|i| i.viewport().close_requested()) {
            if ui::QUIT.load(std::sync::atomic::Ordering::Relaxed) {
                ctx.request_repaint(); // the order to close is read next time, and a hidden window has no next time of its own
            }
            return;
        }
        if self.settings.stay_in_tray && self.tray.as_ref().is_some_and(shell::Tray::there) && !ui::QUIT.load(std::sync::atomic::Ordering::Relaxed) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if ctx.input(|i| i.viewport().fullscreen == Some(true)) {
                // a film: the page that made the window full closes with it and would not give it back
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                return ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            if !std::mem::replace(&mut self.settings.tray_told, true) {
                let t = &self.t;
                dh_core::sys::notify(t.tx("O DarkHub continua aberto", "DarkHub is still open"), t.tx("Ele está perto do relógio. Para sair de vez, clique com o botão direito no ícone. Dá para mudar isso em Opções.", "It is near the clock. To really quit, right-click the icon. You can change this in Settings."), false);
            }
            self.keep_place(); // Windows may shut down from here, and that does not go through `on_exit`
            if let Some(w) = self.window {
                w.hide();
            }
            (self.away, self.look) = (true, true);
            self.page_hidden();
        } else if !self.leave && !dh_core::proc::busy().is_empty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ui::QUIT.store(false, std::sync::atomic::Ordering::Relaxed);
            self.leaving = true;
            if let Some(w) = self.window {
                w.show();
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, #[cfg_attr(not(debug_assertions), allow(unused_variables))] frame: &mut eframe::Frame) {
        #[cfg(debug_assertions)]
        let began = std::time::Instant::now();
        let ctx = ui.ctx().clone();
        let seen = self.window.is_some_and(shell::Window::visible);
        if self.away && !seen {
            return; // drawing the page would start what it has just stopped
        }
        self.away = false;
        if self.unseen && seen {
            self.unseen = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true)); // or winit hides it at the next change: maximised, minimized
        }
        if !self.unseen && std::mem::take(&mut self.maximize) {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
        if let Some(id) = nav::called() {
            self.open(id);
        }
        for (id, on) in nav::switches(self.switches()) {
            if let Some(p) = self.pages.get_mut(id) {
                p.set_background(on, &ctx);
                self.on = None;
                self.chosen(id);
            }
        }
        *shell::PAGE.lock().unwrap_or_else(|e| e.into_inner()) = self.page;
        if let Some(id) = shell::LINK.swap(false, std::sync::atomic::Ordering::Relaxed).then(shell::take_link).flatten() {
            if shell::is_order(&id) {
                if let Some(p) = id.strip_prefix("page.").and_then(known) {
                    self.open(p);
                }
            } else {
                self.open("presets");
                if let Some(p) = self.pages.get_mut("presets") {
                    p.open_tab(&format!("install:{id}"));
                }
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
            self.autostart = Some(a);
        }
        self.ask_to_leave(&ctx);
        follow_focus(&ctx);
        ui::set_words(&ctx, &self.t);
        ui.painter().rect_filled(ctx.content_rect(), 0.0, P.bg);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::K)) {
            self.peek = true;
            self.focus_search = true;
        }
        let bare = egui::Frame::new().fill(P.bg);
        egui::Panel::top("title").exact_size(40.0).show_separator_line(false).resizable(false).frame(bare).show(ui, |ui| self.title_bar(ui));
        if self.intro == Some(false) {
            let mut go = None;
            let before = self.settings.pending.clone();
            egui::CentralPanel::default().frame(bare).show(ui, |ui| go = welcome::show(ui, &self.t, &mut self.settings.pending, &self.offered));
            if self.settings.pending != before {
                self.save_settings();
            }
            if let Some(go) = go {
                if let welcome::Go::Guide(section) = go {
                    self.open("guide");
                    if let Some(p) = self.pages.get_mut("guide") {
                        p.open_tab(section);
                    }
                }
                self.intro = Some(true);
                self.settings.welcomed = true;
                self.save_settings();
                ctx.request_repaint();
            }
            eclipse::resize_border(ui);
            return self.take_shot(&ctx);
        }
        egui::Panel::left("rail").exact_size(76.0).resizable(false).show_separator_line(false).frame(bare.inner_margin(Margin { left: 8, right: 4, top: 2, bottom: 8 })).show(ui, |ui| self.rail(ui));
        let below = ui.available_rect_before_wrap();
        let rail = egui::Rect::from_min_max(pos2(ctx.content_rect().left(), below.top()), below.max);
        if self.intro == Some(true) && !welcome::leaving(&ctx, rail) {
            self.intro = None;
        }
        const COLUMN: f32 = 206.0;
        let wide = motion::to(&ctx, egui::Id::unique("menu-wide"), if self.folded(&ctx) { 0.0 } else { COLUMN }, motion::SLOW);
        if wide > 1.0 {
            egui::Panel::left("menu").exact_size(wide).resizable(false).show_separator_line(false).frame(bare).show(ui, |ui| {
                // while it folds the names stay where they are and the edge covers them
                let r = egui::Rect::from_min_size(ui.max_rect().min + vec2(4.0, 2.0), vec2(COLUMN - 12.0, ui.available_height() - 10.0));
                ui.shrink_clip_rect(ui.max_rect());
                self.column(&mut ui.new_child(egui::UiBuilder::new().max_rect(r)));
            });
        }
        let main = egui::Frame::new().fill(P.panel).stroke(Stroke::new(1.0, P.line)).corner_radius(CornerRadius { nw: 14, ..Default::default() });
        let e = motion::page(&ctx, egui::Id::unique(self.page));
        egui::CentralPanel::default().frame(main).show(ui, |ui| {
            // each section has its own light, high in the corner
            let top = ui.max_rect().shrink(1.0).with_max_y(ui.max_rect().top() + 580.0);
            ui::glow(ui, top, top.left_top() + vec2(120.0, -60.0), 640.0, hue(self.page), 0.075);
            if !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
                ui.spacing_mut().scroll.bar_outer_margin = 6.0; // clear of the edge that resizes the window
            }
            // the bar stands on the margin of the page: when it comes or goes, nothing moves
            let room = std::mem::take(&mut ui.spacing_mut().scroll.floating_allocated_width);
            egui::ScrollArea::vertical().id_salt(self.page).auto_shrink([false, false]).show(ui, |ui| {
                (ui.spacing_mut().scroll.bar_outer_margin, ui.spacing_mut().scroll.floating_allocated_width) = (0.0, room);
                egui::Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 24 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // lines too long to follow are no better than a margin; what fills the space as a picture keeps it all
                    const ALL: [&str; 7] = ["library", "spacesniffer", "texteditor", "ssh", "luluflix", "juuzou", "anteiku"];
                    let side = if ALL.contains(&self.page) { 0.0 } else { ((ui.available_width() - 1240.0) / 2.0).max(0.0) };
                    let all = ui.available_rect_before_wrap();
                    let middle = egui::Rect::from_min_max(all.min + vec2(side, 0.0), pos2(all.right() - side, all.bottom()));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(middle), |ui| motion::arriving(ui, e, 8.0, |ui| {
                    if self.page == "home" {
                        self.update_notice(ui);
                        self.home_notices(ui);
                    }
                    if self.page == "settings" {
                        ui::set_here(ui.ctx(), ui::Here { id: "settings", icon: "Settings", tint: P.text });
                        return self.settings_page(ui);
                    }
                    let mut go = if self.page == "home" { self.invitation(ui) } else { None };
                    let tools = if self.page == "home" { self.tools() } else { vec![] };
                    let mut cx = Cx { t: &self.t, sensors: &self.sensors, go: &mut go };
                    show_page(&mut self.pages, self.page, ui, &mut cx, &tools);
                    if let Some(id) = go {
                        self.open(id);
                    }
                    }));
                });
                scroll_keys(ui);
            });
        });
        if let Some(back) = ui::step_keys(&ctx) {
            self.step_page(back);
        }
        ui::toast(&ctx, below.with_min_x(rail.left() + 76.0 + wide));
        eclipse::resize_border(ui);
        shell::DRAWN.store(self.began.elapsed().as_millis() as u32, std::sync::atomic::Ordering::Relaxed);
        #[cfg(debug_assertions)]
        if let Some(f) = &mut self.film {
            f.trace(self.page, began, frame.info().cpu_usage);
            let over = f.frame(&ctx, self.shot.as_ref().map_or(std::path::Path::new(""), |s| &s.file), frame.info().cpu_usage);
            if let Some(id) = f.go.take().and_then(|p| known(&p)) {
                self.open(id);
            }
            if over {
                self.leave = true;
                ui::quit(&ctx);
            }
            return;
        }
        self.take_shot(&ctx);
    }
}

impl App {
    fn take_shot(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shot else { return };
        // `DARKHUB_REST=1`, in a test build: draws only when the page asks for it, to measure what an open DarkHub costs at rest
        let left = s.after - ctx.input(|i| i.time);
        if cfg!(debug_assertions) && left > 0.0 && std::env::var_os("DARKHUB_REST").is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        } else {
            ctx.request_repaint();
        }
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

/// What the Tab key or an arrow reached comes into view, in whatever list it is: egui does it when a screen reader asks.
fn follow_focus(ctx: &egui::Context) {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    let (now, key) = (ctx.memory(|m| m.focused()), egui::Id::unique("dh-focus"));
    if ctx.data(|d| d.get_temp(key)) == Some(now) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, now));
    let Some(r) = now.and_then(|id| ctx.read_response(id)) else { return };
    // a click has no direction, and what is whole on the screen stays where it is
    if r.interact_rect != r.rect && r.focused_via().is_some_and(|d| d != egui::FocusDirection::None) {
        let ask = ActionRequest { action: Action::ScrollIntoView, target_tree: TreeId::ROOT, target_node: r.id.accesskit_id(), data: None };
        ctx.input_mut(|i| i.events.push(egui::Event::AccessKitActionRequest(ask)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn a_page_that_fails_stops_alone_until_the_person_asks() {
        struct Bad(std::rc::Rc<Cell<u32>>);
        impl Page for Bad {
            fn show(&mut self, ui: &mut Ui, _: &mut Cx) {
                self.0.set(self.0.get() + 1);
                assert!(self.0.get() > 1, "the first time (a test: this failure is wanted)");
                ui.label("it works");
            }
            fn badge(&self, _: &I18n) -> Option<(String, Color32)> {
                Some(("on".into(), P.ok))
            }
        }
        let calls = std::rc::Rc::new(Cell::new(0));
        let (t, sensors) = (I18n::new(Lang::En), Sensors::start(|| {}));
        let page = Safe { page: Box::new(Bad(calls.clone())), stopped: Cell::new(false) };
        assert!(page.badge(&t).is_some());
        let mut dressed = false;
        let mut h = Harness::builder().build_ui_state(move |ui, p: &mut Safe| {
            if !std::mem::replace(&mut dressed, true) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            p.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
        }, page);
        h.run_steps(5);
        assert_eq!(calls.get(), 1, "it was called again on its own");
        assert!(h.state().badge(&I18n::new(Lang::En)).is_none());
        h.get_by_label("Open again").click();
        h.run_steps(3);
        h.get_by_label("it works");
    }

    #[test]
    fn the_keyboard_never_works_on_what_is_out_of_sight() {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut press = |key: Option<Key>| {
            let mut seen = None;
            for n in 0..4 {
                time += 0.02;
                let key = key.filter(|_| n == 0);
                let events = [true, false].into_iter().filter_map(|pressed| Some(egui::Event::Key { key: key?, physical_key: None, pressed, repeat: false, modifiers: Default::default() })).collect();
                let input = egui::RawInput { time: Some(time), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0))), events, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    follow_focus(ui.ctx());
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for i in 0..40 {
                            let r = ui.button(format!("line {i}"));
                            if r.has_focus() {
                                seen = Some((i, r.interact_rect == r.rect));
                            }
                        }
                        scroll_keys(ui);
                    });
                });
                out.textures_delta.clear();
            }
            seen
        };
        press(None);
        for (key, times) in [(Key::Tab, 20), (Key::ArrowDown, 15), (Key::ArrowUp, 25)] {
            for _ in 0..times {
                let at = press(Some(key));
                assert!(at.is_some_and(|x| x.1), "{key:?}: {at:?}");
            }
        }
    }
    use egui_kittest::{Harness, kittest::{NodeT, Queryable}};

    #[test]
    fn what_the_installer_left_comes_in_and_the_command_line_wins() {
        let mine = Settings { language: "pt-BR".into(), ..Default::default() };
        let left = |language: Option<&str>, on: &[(&str, bool)]| Some(choices::Choices { language: language.map(Into::into), on: on.iter().map(|(id, x)| (id.to_string(), *x)).collect() });
        assert_eq!(hand_over(mine.clone(), None, None), mine);
        let s = hand_over(mine.clone(), left(Some("en-US"), &[("desk", false)]), None);
        assert_eq!((&*s.language, s.pending.get("desk"), s.invited), ("en-US", Some(&false), true));
        let s = hand_over(mine.clone(), left(None, &[]), None);
        assert_eq!((&*s.language, s.pending.len(), s.invited), ("pt-BR", 0, false));
        assert_eq!(hand_over(mine.clone(), left(Some("en-US"), &[]), Some("pt-BR")).language, "pt-BR");
        assert_eq!(hand_over(mine.clone(), None, Some("EN-us")).language, "en-US");
        assert_eq!(hand_over(mine.clone(), None, Some("fr")), mine);
    }

    #[test]
    fn what_was_chosen_waits_for_the_welcome_and_for_its_page() {
        let mut s = Settings { pending: choices::Preset::Recommended.on(true), ..Default::default() };
        assert!(!ready(&s, false), "not before the welcome");
        s.welcomed = true;
        assert!(ready(&s, false) && !ready(&s, true), "never on the run of the drivers");
        s.pending = [("clips", true), ("desk", true), (choices::DRIVER, true), ("overlay", false)].map(|(id, x)| (id.to_string(), x)).into();
        let mut asked = vec![];
        pass_on(&mut s.pending, |id, on| {
            asked.push((id.to_string(), on));
            id == "overlay"
        });
        assert_eq!(asked[0], (choices::DRIVER.to_string(), true), "the driver goes first");
        assert_eq!(s.pending.keys().collect::<Vec<_>>(), ["clips", "desk", choices::DRIVER], "the driver waits for the end of its installation");
        assert_eq!(asked.iter().filter(|a| a.0 == choices::DRIVER).count(), 1, "asked once in a round");
        assert!(take_over(&mut s, "desk") && !take_over(&mut s, "desk"));
        asked.clear();
        pass_on(&mut s.pending, |id, on| {
            asked.push((id.to_string(), on));
            true
        });
        assert_eq!(asked, [(choices::DRIVER.to_string(), true), ("clips".to_string(), true)]);
        assert!(!ready(&s, false));
    }

    #[test]
    fn only_a_change_made_by_hand_is_one() {
        let on = |v: &[(&str, bool)]| v.iter().map(|(id, x)| (id.to_string(), *x)).collect::<choices::On>();
        let mut seen = choices::On::new();
        // not known, then known: only recorded
        assert!(flipped(&seen, &on(&[])).is_empty() && flipped(&seen, &on(&[("clips", false)])).is_empty());
        seen.extend(on(&[("clips", false), ("desk", false)]));
        // not known for a moment is not a change, and what was seen stays
        assert!(flipped(&seen, &on(&[("desk", false)])).is_empty());
        assert_eq!(flipped(&seen, &on(&[("clips", true), ("desk", false)])), ["clips"]);
        // `choose` turned it on: it is seen right after the round, before the next comparison
        seen.extend(on(&[("desk", true)]));
        assert!(flipped(&seen, &on(&[("desk", true)])).is_empty());
    }

    #[test]
    fn a_page_that_stopped_is_not_waited_for() {
        struct Never;
        impl Page for Never {
            fn show(&mut self, _: &mut Ui, _: &mut Cx) {}
        }
        let (t, ctx) = (I18n::new(Lang::En), egui::Context::default());
        let mut page = Safe { page: Box::new(Never), stopped: Cell::new(false) };
        assert!(!page.choose(true, &t, &ctx), "a page with nothing to say yet is asked again");
        page.stopped.set(true);
        assert!(page.choose(true, &t, &ctx));
    }

    /// One without a page would be dropped without a word.
    #[cfg(all(feature = "dh_desk", feature = "dh_games", feature = "dh_hardware", feature = "dh_network", feature = "dh_system", feature = "dh_tools", feature = "dh_clips", feature = "dh_devices"))]
    #[test]
    fn every_switch_of_the_installer_has_its_page() {
        let p = pages();
        let missing: Vec<_> = choices::switches().map(|f| f.id).filter(|id| *id != choices::DRIVER && !p.contains_key(id)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    fn harness(lang: Lang, page: &'static str, sensors: Sensors) -> Harness<'static, Pages> {
        dh_core::sys::keep_com();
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
                show_page(p, page, ui, &mut Cx { t: &I18n::new(lang), sensors: &sensors, go: &mut go }, &["library", "driver"]);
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
            for id in nav::SECTIONS.iter().flat_map(|s| s.items.iter().map(|i| i.id).chain([s.id])) {
                let mut h = harness(lang, id, sensors.clone());
                h.step();
                h.step();
            }
        }
    }

    /// Everything that can be clicked looks different under the mouse. Takes a minute or two, so it is run by hand.
    #[test]
    #[ignore]
    fn what_can_be_clicked_answers_to_the_mouse() {
        use egui::accesskit::Role;
        let sensors = Sensors::start(|| {});
        let only = std::env::var("DH_PAGE").ok();
        let (mut dull, mut tried) = (vec![], 0);
        for id in nav::SECTIONS.iter().flat_map(|s| s.items.iter().map(|i| i.id).chain([s.id])).filter(|i| only.as_deref().is_none_or(|o| o == *i)) {
            let mut h = harness(Lang::Pt, id, sensors.clone());
            h.run_steps(3);
            std::thread::sleep(std::time::Duration::from_millis(700));
            h.run_steps(3);
            let all: Vec<_> = h.query_all_by(|n| matches!(n.role(), Role::Button | Role::Link | Role::CheckBox | Role::RadioButton | Role::ComboBox | Role::Switch | Role::Tab) && !n.is_disabled() && n.is_selected() != Some(true)).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect())).collect();
            for (name, r) in all {
                // a list of its own may have it scrolled out of sight, where no mouse gets
                let away = h.ctx.viewport(|v| v.prev_pass.widgets.layers().any(|(_, l)| l.iter().any(|w| w.rect == r && !w.interact_rect.contains(r.center()))));
                if away || !egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1100.0, 900.0)).contains(r.center()) {
                    continue;
                }
                let look = |h: &Harness<'_, Pages>| h.output().shapes.iter().map(|s| s.shape.clone()).filter(|s| r.expand(8.0).contains_rect(s.visual_bounding_rect())).collect::<Vec<_>>();
                h.remove_cursor();
                h.run_steps(3);
                let rest = look(&h);
                h.hover_at(r.center());
                h.run_steps(3);
                tried += 1;
                if look(&h) == rest {
                    dull.push(format!("{id}: {name:?} at {r:?}"));
                }
            }
        }
        println!("{tried} tried");
        assert!(dull.is_empty(), "no answer to the mouse:\n{}", dull.join("\n"));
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
        rust(&root.join("files/src"), &mut all);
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
        let missing: Vec<_> = nav::SECTIONS.iter().flat_map(|s| s.items).filter(|i| !p.contains_key(nav::host(i.id))).map(|i| i.id).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// Simulates for real (read only), opens the confirmation and cancels: nothing is ever deleted here.
    #[test]
    fn cleaner_simulates_and_asks_before_deleting() {
        let mut h = harness(Lang::En, "cleaner", Sensors::start(|| {}));
        // it counts by itself: the button wakes up when all is counted
        wait(&mut h, "the count", |h| h.query_by_label("Delete").is_some_and(|n| !n.accesskit_node().is_disabled()));
        h.get_by_label("Delete").click();
        wait(&mut h, "the question", |h| h.query_by_label("Delete for good?").is_some());
        h.get_by_label("Cancel").click();
        wait(&mut h, "the question to close", |h| h.query_by_label("Delete for good?").is_none());
        assert!(h.query_by_label_contains("Cleaning done").is_none());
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
