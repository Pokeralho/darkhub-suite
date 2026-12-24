//! What every area of the app shares. Read `rust/PORTING.md` before adding a page.
pub mod history;
pub mod i18n;
pub mod motion;
pub mod nav;
pub mod proc;
pub mod sensors;
pub mod shot;
pub mod settings;
pub mod sys;
pub mod theme;
pub mod ui;
pub mod web;

/// What a page can reach.
pub struct Cx<'a> {
    pub t: &'a i18n::I18n,
    pub sensors: &'a sensors::Sensors,
    /// Set to a menu id to open that page.
    pub go: &'a mut Option<&'static str>,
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
}
