//! See rust/PORTING.md.
mod art;
mod bench;
mod covers;
mod css;
mod discover;
mod dlss;
mod float;
mod frames;
mod fsx;
mod game_page;
mod glass;
mod gpubench;
mod hud;
mod hud_panel;
mod injector;
mod launch;
mod layer;
mod layout;
mod library;
mod library_page;
mod optiscaler;
mod overlay;
mod overlay_editor;
mod overlay_page;
mod pacer;
mod playtime;
mod power;
mod psu;
mod raster;
mod saves;
mod saves_page;
mod say;
mod steam;
#[cfg(test)]
mod testing;
mod upscale;
mod watch;
mod upscale_page;

use dh_core::Page;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    vec![
        ("library", Box::<library_page::Page>::default()),
        ("savebackup", Box::<saves_page::Page>::default()),
        ("optiscaler", Box::<upscale_page::Page>::default()),
        ("overlay", Box::<overlay_page::Page>::default()),
        ("darkpacer", Box::<pacer::Page>::default()),
        ("benchmark", Box::<bench::Page>::default()),
        ("gpubench", Box::<gpubench::Page>::default()),
        ("dll-injector", Box::<injector::Page>::default()),
    ]
}
