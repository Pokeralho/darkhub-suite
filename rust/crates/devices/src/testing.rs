use dh_core::{Cx, Page, i18n, sensors::Sensors, theme};
use eframe::egui;
use egui_kittest::Harness;
use std::sync::LazyLock;

/// One page in Portuguese, without the rest of the app.
pub fn harness<P: Page + 'static>(page: P) -> Harness<'static, P> {
    static T: LazyLock<i18n::I18n> = LazyLock::new(|| i18n::I18n::new(i18n::Lang::Pt));
    static S: LazyLock<Sensors> = LazyLock::new(|| Sensors::start(|| {}));
    let mut ready = false;
    Harness::builder().with_size(egui::vec2(1100.0, 1400.0)).build_ui_state(move |ui, p: &mut P| {
        if !ready {
            egui_extras::install_image_loaders(ui.ctx());
            theme::install(ui.ctx());
            ready = true;
            return; // fonts exist from the next pass on
        }
        p.show(ui, &mut Cx { t: &T, sensors: &S, go: &mut None });
    }, page)
}
