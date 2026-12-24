//! One page on a virtual screen, for the tests of this crate.
use dh_core::{Cx, i18n::{I18n, Lang}, sensors::Sensors, theme};
use egui_kittest::{Harness, kittest::Queryable};

pub fn screen<P: dh_core::Page + 'static>(page: P, lang: Lang) -> Harness<'static, P> {
    let (t, sensors, mut first) = (I18n::new(lang), Sensors::start(|| {}), true);
    Harness::builder().with_size([1100.0, 1400.0]).build_ui_state(
        move |ui, page: &mut P| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
        },
        page,
    )
}

#[track_caller]
pub fn wait<P>(h: &mut Harness<'static, P>, what: &str) {
    for _ in 0..600 {
        h.step();
        if h.query_all_by_label_contains(what).next().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("{what} never showed");
}
