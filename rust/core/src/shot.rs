//! Shows one area without the rest of the app: `cargo run -p dh_<area> --example shot_<area> -- <page> <file.png> <seconds> [tab]`.
//! Without a file it stays open.
use crate::{Cx, Page, i18n, sensors::Sensors, theme};
use eframe::egui::{self, Margin, ViewportCommand};

struct Viewer {
    page: Box<dyn Page>,
    t: i18n::I18n,
    sensors: Sensors,
    file: Option<std::path::PathBuf>,
    after: f64,
}

pub fn run(pages: Vec<(&'static str, Box<dyn Page>)>) -> eframe::Result {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let id = a.first().cloned().unwrap_or_default();
    let mut page = pages.into_iter().find(|p| p.0 == id).unwrap_or_else(|| panic!("no page {id}")).1;
    if let Some(t) = a.get(3) {
        page.open_tab(t);
    }
    let lang = if std::env::var_os("DARKHUB_EN").is_some() { i18n::Lang::En } else { i18n::Lang::Pt };
    let o = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1134.0, 780.0]), ..Default::default() };
    eframe::run_native("DarkHub shot", o, Box::new(move |cc| {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::install(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        Ok(Box::new(Viewer { page, t: i18n::I18n::new(lang), sensors: Sensors::start(move || ctx.request_repaint()), file: a.get(1).map(Into::into), after: a.get(2).and_then(|s| s.parse().ok()).unwrap_or(4.0) }))
    }))
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut go = None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::P.panel)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin::symmetric(28, 24)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.page.show(ui, &mut Cx { t: &self.t, sensors: &self.sensors, go: &mut go });
                });
            });
        });
        if self.file.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if ctx.input(|i| i.time) > self.after {
            if let Some(file) = self.file.take() {
                let c = ctx.clone();
                ctx.request_screenshot(move |i| {
                    image::save_buffer(&file, i.as_raw(), i.width() as u32, i.height() as u32, image::ColorType::Rgba8).expect("the picture is saved");
                    c.send_viewport_cmd(ViewportCommand::Close);
                });
            }
        }
    }
}
