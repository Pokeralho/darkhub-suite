//! The Auto Clicker page alone in a window, to try it without the rest of DarkHub:
//! `cargo run -p dh_tools --example autoclicker`. It reads and writes the same files as DarkHub.
#![windows_subsystem = "windows"]
use dh_core::{Cx, Page, i18n::I18n, motion, sensors::Sensors, settings, theme};
use eframe::egui;

struct App {
    page: Box<dyn Page>,
    t: I18n,
    sensors: Sensors,
}
impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.page.show(ui, &mut Cx { t: &self.t, sensors: &self.sensors, go: &mut None }));
        });
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if let Some(end) = self.page.close() {
            end();
        }
    }
}

fn main() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default().with_title("DarkHub Auto Clicker").with_inner_size([1100.0, 860.0]).with_min_inner_size([560.0, 480.0]);
    eframe::run_native("DarkHub Auto Clicker", eframe::NativeOptions { viewport, centered: true, ..Default::default() }, Box::new(|cc| {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::install(&cc.egui_ctx);
        motion::set(&cc.egui_ctx, motion::of_windows());
        let mut page = dh_tools::pages().into_iter().find(|p| p.0 == "autoclicker").expect("the page is in the list").1;
        page.start(&cc.egui_ctx);
        page.open_tab("window");
        Ok(Box::new(App { page, t: I18n::new(settings::lang()), sensors: Sensors::still(Default::default(), Default::default()) }))
    }))
}
