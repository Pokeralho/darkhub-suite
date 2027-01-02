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
mod pictures;
mod playtime;
mod power;
mod psu;
mod raster;
mod saves;
mod saves_page;
mod say;
pub mod steam;
#[cfg(test)]
mod testing;
mod upscale;
mod watch;
mod upscale_page;

use dh_core::Page;

/// The library and the cover of a game, for the page of the desktop, which chooses the games of a widget.
pub use covers::paint as cover;
pub use library::{Game, get as read_library, shared as library_now};

/// Menu id and page. Ids come from `dh_core::nav`.
/// Loads a DLL into a running program, unless it is protected or has an anti-cheat. The error in Portuguese and English.
pub fn load_dll(pid: u32, name: &str, dll: &std::path::Path) -> Result<(), [String; 2]> {
    use dh_core::i18n::{I18n, Lang};
    injector::inject(pid, name, dll).map_err(|e| [Lang::Pt, Lang::En].map(|l| e.text(&I18n::new(l))))
}
/// Programs with a window now, by the name of their file. On a thread.
pub fn open_programs() -> Vec<String> {
    overlay::programs().into_iter().map(|p| p.1).collect()
}
/// Opens a game of the library, asked for from outside its page. `windows`: with Windows ready for it, this time, also when
/// its page has that off. `done` runs when it closed.
pub fn play(id: &str, windows: bool, gpu: &str, done: impl FnOnce() + Send + 'static) -> Result<(), [String; 2]> {
    use dh_core::i18n::{I18n, Lang};
    let said = |e: &fsx::Fail| [Lang::Pt, Lang::En].map(|l| e.text(&I18n::new(l)));
    let mut g = library::all().get(id).cloned().ok_or_else(|| ["Este jogo não está mais na biblioteca.", "This game is not in the library any more."].map(String::from))?;
    if windows {
        g.prepare(true, "DarkHub");
    }
    let place = launch::claim(&g).map_err(|e| said(&e))?;
    let gpu = optiscaler::gpu(gpu);
    std::thread::spawn(move || {
        launch::follow(g, place, gpu, |e| {
            let t = I18n::new(dh_core::settings::lang());
            // what went wrong is said where the person is: the window of DarkHub may be closed
            match e {
                launch::Event::Opened(name, bad) if !bad.is_empty() => dh_core::sys::notify(&name, &bad.iter().map(|b| b.text(&t)).collect::<Vec<_>>().join("\n"), true),
                launch::Event::Closed(name, Err(e), _) => dh_core::sys::notify(&name, &e.text(&t), true),
                _ => {}
            }
        });
        done();
    });
    Ok(())
}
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
