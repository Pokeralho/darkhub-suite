//! What every area of the app shares. Read `rust/PORTING.md` before adding a page.
pub mod activity;
pub mod chart;
pub mod choices;
pub mod drive;
pub mod eclipse;
pub mod guide;
pub mod history;
pub mod i18n;
pub mod icon;
pub mod keyname;
pub mod kit;
pub mod links;
pub mod motion;
pub mod nav;
pub mod parts;
pub mod autostart;
pub mod proc;
pub mod sensors;
pub mod settings;
pub mod sys;
pub mod theme;
pub mod tour;
pub mod ui;
pub mod user;
pub mod web;
pub mod window;
pub mod work;

/// What a page can reach.
pub struct Cx<'a> {
    pub t: &'a i18n::I18n,
    pub sensors: &'a sensors::Sensors,
    /// Set to a menu id to open that page.
    pub go: &'a mut Option<&'static str>,
}

/// Something that goes on working with the window closed: low latency, an overlay, a shortcut.
pub struct Background {
    pub on: bool,
    /// What it is doing, or what it does when on.
    pub line: String,
}

/// A page lives as long as the app: work that must go on while another page is open belongs in its fields (`ui::Job`, threads).
pub trait Page {
    fn show(&mut self, ui: &mut eframe::egui::Ui, cx: &mut Cx);
    /// Called once when the app opens: hotkeys, watchers and whatever the user left on.
    fn start(&mut self, _ctx: &eframe::egui::Context) {}
    /// Called when the page stops being the visible one.
    fn hidden(&mut self, _cx: &mut Cx) {}
    /// `--shot` and deep links: opens a tab by name.
    fn open_tab(&mut self, _tab: &str) {}
    /// A few words for the tile of this page in its section: what is on, what waits for the user. Asked on every frame, so only what is already known.
    fn badge(&self, _t: &i18n::I18n) -> Option<(String, eframe::egui::Color32)> {
        None
    }
    /// What this page keeps working in the background, if it has such a thing, as it really is now. Settings lists them all with a
    /// switch each, and the icon near the clock has some of them. Asked on every frame.
    fn background(&self, _t: &i18n::I18n) -> Option<Background> {
        None
    }
    /// The switch of `background` was changed there: the same as on the page.
    fn set_background(&mut self, _on: bool, _ctx: &eframe::egui::Context) {}
    /// What the person chose for `background` in the installer, on the first opening: asked again in a moment until it answers
    /// true. False: the page is still reading its own file, and what it set now would be lost. The page may never have been shown.
    fn choose(&mut self, on: bool, t: &i18n::I18n, ctx: &eframe::egui::Context) -> bool {
        let Some(b) = self.background(t) else { return false };
        if b.on != on {
            self.set_background(on, ctx);
        }
        true
    }
    /// DarkHub is closing: the work that gives back what this page changed for a while (low latency, a capture). All pages
    /// do it at the same time, on other threads, and have nine seconds; what does not fit must be given back by the next start.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        None
    }
    /// What this page puts on the home page. Nothing to show: draw nothing.
    fn widget(&mut self, _ui: &mut eframe::egui::Ui, _cx: &mut Cx) {}
}
