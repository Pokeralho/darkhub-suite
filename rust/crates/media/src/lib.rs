//! See rust/PORTING.md.
mod coderun;
mod colours;
mod converter;
mod desk;
mod docs;
mod examples;
mod heif;
mod img;
mod kind;
mod media;
mod meta;
mod metadata;
mod ocr;
mod page;
mod pdf;
mod recognize;
mod region;
mod sketch;
mod summarizer;
mod tesseract;
mod texteditor;
mod textfile;
mod tool;
mod youtube;
mod ytdlp;
mod ytlogin;
mod ytqueue;

use dh_core::Page;
pub use recognize::read_lines;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    vec![
        ("converter", Box::<converter::Page>::default()),
        ("metadata", Box::<metadata::Page>::default()),
        ("ocr", Box::<ocr::Page>::default()),
        ("youtube", Box::<youtube::Page>::default()),
        ("texteditor", Box::<texteditor::Page>::default()),
        ("summarizer", Box::<summarizer::Page>::default()),
    ]
}

/// One page alone, as the app shows it.
#[cfg(test)]
fn harness<P: Page + 'static>(page: P, t: dh_core::i18n::I18n) -> egui_kittest::Harness<'static, P> {
    let sensors = dh_core::sensors::Sensors::start(|| {});
    let mut first = true;
    egui_kittest::Harness::builder().with_size(eframe::egui::vec2(1100.0, 900.0)).build_ui_state(
        move |ui, p: &mut P| {
            if std::mem::take(&mut first) {
                dh_core::theme::install(ui.ctx());
            }
            p.show(ui, &mut dh_core::Cx { t: &t, sensors: &sensors, go: &mut None });
        },
        page,
    )
}
