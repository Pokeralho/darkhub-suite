//! The desktop of DarkHub, in programs that are the same file with another first word (docs/plans/desk-rust.md):
//!   (nothing) | --start    the guard: small, always there, decides what is shown and starts the others
//!   scene                  the wallpaper that moves; sleeps with its last picture while a game is open
//!   shell                  bars, dock and widgets, in place of the bar of Windows
//!   programs               what other programs add to the menu of the desktop
//!   make, card, test       short work: pictures and videos, what the card is, the self-test
//!   give-back              ends the guard and leaves Windows as it was
//! Any of them takes `--data <folder>` in place of the data folder of DarkHub.
#![cfg_attr(not(test), windows_subsystem = "windows")]
mod bake;
mod draw;
mod dress;
mod ear;
mod guard;
mod look;
mod picture;
mod scene;
mod shell;
mod taskbar;
mod test;
mod video;
mod win;

use desk_model::files;
use std::path::{Path, PathBuf};

/// Why something was not done, for the page and for who reads the state file.
pub struct Fail(pub String);
pub type R<T> = Result<T, Fail>;
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::fmt::Debug for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
macro_rules! from { ($($t:ty),*) => { $(impl From<$t> for Fail { fn from(e: $t) -> Self { Self(e.to_string()) } })* } }
from!(windows::core::Error, std::io::Error, image::ImageError, String, &str);

/// Where things are.
pub struct Home {
    pub data: PathBuf,
}
impl Home {
    pub fn config(&self) -> files::Config {
        files::load(&self.data.join(files::CONFIG)).unwrap_or_default()
    }
    /// What the engine writes.
    pub fn dir(&self) -> PathBuf {
        self.data.join(files::DIR)
    }
    pub fn state(&self) -> PathBuf {
        self.dir().join(files::STATE)
    }
    pub fn theme(&self, id: &str) -> R<Theme> {
        if !desk_model::theme::good_id(id) {
            return Err(format!("not a theme: {id:?}").into());
        }
        let dir = bundled(files::THEMES).map(|d| d.join(id)).filter(|d| d.is_dir()).unwrap_or_else(|| self.data.join("themes").join(id));
        let text = std::fs::read_to_string(dir.join(desk_model::theme::FILE)).map_err(|e| Fail(format!("{}: {e}", dir.display())))?;
        let t = desk_model::theme::Theme::read(&text).map_err(|w| Fail(w.join("; ")))?;
        if t.windows.min > win::build() {
            return Err(format!("the theme needs Windows build {}", t.windows.min).into());
        }
        let shader = std::fs::read_to_string(dir.join(&t.wallpaper.shader))?;
        Ok(Theme { key: desk_model::rules::key([text.as_bytes(), shader.as_bytes()]), t, dir, shader })
    }
    /// The one that was chosen, in the tone that was chosen.
    pub fn themed(&self, c: &files::Config) -> R<Theme> {
        let mut t = self.theme(&c.theme)?;
        if !c.tone.is_empty() {
            t.t.tone(&c.tone);
            t.key = desk_model::rules::key([t.key.as_bytes(), c.tone.as_bytes()]);
        }
        c.custom.theme(&mut t.t);
        let drawing = c.custom.drawing();
        if !drawing.is_empty() {
            t.key = desk_model::rules::key([t.key.as_bytes(), drawing.as_bytes()]);
        }
        Ok(t)
    }
}
pub struct Theme {
    pub t: desk_model::theme::Theme,
    pub dir: PathBuf,
    pub shader: String,
    /// Another text or another drawing is another key: what was made from them is made again.
    pub key: String,
}

/// What ships with DarkHub, by its path in the repository. Installed: `<exe>\resources\<path>`. In development: the repository.
pub fn bundled(rel: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let installed = me.parent()?.join("resources").join(rel);
    if installed.exists() {
        return Some(installed);
    }
    let target = me.ancestors().find(|p| p.file_name().is_some_and(|n| n == "target"))?;
    Some(target.parent()?.parent()?.join(rel)).filter(|p| p.exists())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let data = args.iter().position(|a| a == "--data").filter(|n| n + 1 < args.len()).map(|n| args.drain(n..n + 2).nth(1).expect("two"));
    let home = Home { data: data.map_or_else(|| std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("DarkHub Native"), PathBuf::from) };
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let n = |i: usize| a.get(i).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let done: R<()> = match a.first().copied().unwrap_or_default() {
        "" | "--start" => guard::run(home, a.first().is_some()),
        "scene" => scene::run(&home, a.get(1).map(Path::new)),
        "make" => match a.get(1).copied() {
            Some("stills") => picture::make(&home),
            Some("video") => bake::theme(&home, [n(2), n(3)]),
            _ => bake::own(&home),
        },
        "card" => draw::Gpu::new(false).map(|g| println!("{}", if g.soft { "none" } else if g.strong { "strong" } else { "weak" })),
        "shell" => shell::run(home, n(1)),
        "picture" => shell::picture(&home, Path::new(a.get(1).copied().unwrap_or("desk.png")), [n(2).max(640), n(3).max(400)], a.get(4).copied().unwrap_or("code"), a.get(5).copied().unwrap_or("theme"), n(6).max(100) as f32 / 100.0, a.get(7).copied().unwrap_or_default()),
        "programs" => shell::programs(),
        "test" => test::run(&home),
        "give-back" => guard::give_back(&home),
        "ear" => test::ear(),
        "cost" => test::cost(&home, a.get(1).map(Path::new)),
        other => Err(format!("unknown: {other}").into()),
    };
    if let Err(e) = done {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
