//! See rust/PORTING.md.
mod bench;
mod covers;
mod css;
mod discover;
mod dlss;
mod dlss_page;
mod float;
mod frames;
mod fsx;
mod gpubench;
mod injector;
mod launch;
mod layer;
mod layout;
mod library;
mod library_page;
mod optiscaler;
mod optiscaler_page;
mod overlay;
mod overlay_editor;
mod overlay_page;
mod pacer;
mod power;
mod psu;
mod saves;
mod saves_page;
mod say;
#[cfg(test)]
mod testing;

use dh_core::Page;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    vec![
        ("library", Box::<library_page::Page>::default()),
        ("savebackup", Box::<saves_page::Page>::default()),
        ("optiscaler", Box::<optiscaler_page::Page>::default()),
        ("dlss5", Box::<dlss_page::Page>::default()),
        ("overlay", Box::<overlay_page::Page>::default()),
        ("darkpacer", Box::<pacer::Page>::default()),
        ("benchmark", Box::<bench::Page>::default()),
        ("gpubench", Box::<gpubench::Page>::default()),
        ("dll-injector", Box::<injector::Page>::default()),
    ]
}
