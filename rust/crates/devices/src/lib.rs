//! Pages of what is on the desk: display, sound, controllers and keyboard.
mod audio;
mod board;
mod display;
mod hotkey;
mod inputs;
mod pad;
mod proof;
mod rate;
mod raw;
mod screen;
mod sign;
mod sound;
mod trial;

pub fn pages() -> Vec<(&'static str, Box<dyn dh_core::Page>)> {
    vec![
        ("display", Box::<display::Page>::default()),
        ("inputs", Box::<inputs::Page>::default()),
        ("sound", Box::<sound::Page>::default()),
    ]
}
#[cfg(test)]
mod testing;
