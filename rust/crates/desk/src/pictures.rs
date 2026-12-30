//! Videos that Wallpaper Engine already downloaded, and small pictures of everything that can be chosen.
use dh_games::steam;
use eframe::egui::{ColorImage, Context, TextureHandle};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub title: String,
    pub video: PathBuf,
    pub picture: Option<PathBuf>,
}
/// Only the videos: the scenes of Wallpaper Engine are in a format of its own.
pub fn wallpaper_engine() -> Vec<Found> {
    let mut all: Vec<Found> = steam::libraries().iter().flat_map(|l| look(&l.join(r"steamapps\workshop\content\431960"))).collect();
    all.sort_by_key(|f| f.title.to_lowercase());
    all.dedup_by(|a, b| a.video == b.video);
    all
}
fn look(dir: &Path) -> Vec<Found> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let b = std::fs::read(e.path().join("project.json")).ok().filter(|b| b.len() < 1 << 20)?;
        let v: serde_json::Value = serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()?;
        let text = |k: &str| v[k].as_str().unwrap_or_default();
        // what an item of the workshop says stays inside its own folder
        let inside = |name: &str| (!name.is_empty() && !name.contains(['/', '\\', ':'])).then(|| e.path().join(name)).filter(|p| p.is_file());
        if !text("type").eq_ignore_ascii_case("video") {
            return None;
        }
        Some(Found { video: inside(text("file"))?, picture: inside(text("preview")), title: Some(text("title").trim()).filter(|t| !t.is_empty()).map_or_else(|| e.file_name().to_string_lossy().into(), |t| t.chars().take(80).collect()) })
    }).collect()
}

/// Pictures by file, read a few at a time on another thread. `None`: it could not be read.
#[derive(Default)]
pub struct Album {
    have: HashMap<PathBuf, Option<TextureHandle>>,
    job: dh_core::ui::Job<Vec<(PathBuf, Option<ColorImage>)>>,
    want: Vec<PathBuf>,
}
impl Album {
    pub fn tick(&mut self, ctx: &Context) {
        if let Some(Ok(l)) = self.job.poll() {
            for (p, i) in l {
                let t = i.map(|i| ctx.load_texture("desk", i, Default::default()));
                self.have.insert(p, t);
            }
        }
        if !self.want.is_empty() && !self.job.running() {
            let l: Vec<PathBuf> = self.want.drain(..self.want.len().min(8)).collect();
            self.want.clear(); // what is still on the screen asks again
            self.job.start(ctx, move || l.into_iter().map(|p| {
                let i = read(&p);
                (p, i)
            }).collect());
        }
    }
    pub fn get(&mut self, p: &Path) -> Option<&TextureHandle> {
        if !self.have.contains_key(p) {
            if !self.want.iter().any(|w| w == p) {
                self.want.push(p.into());
            }
            return None;
        }
        self.have[p].as_ref()
    }
}
fn read(p: &Path) -> Option<ColorImage> {
    let mut r = image::ImageReader::open(p).ok()?.with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    (l.max_image_width, l.max_image_height) = (Some(16384), Some(16384));
    r.limits(l);
    let i = r.decode().ok()?;
    let i = if i.width() > 960 { i.thumbnail(960, 960) } else { i }.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_videos_that_are_really_there() {
        let d = std::env::temp_dir().join(format!("dh-desk-we-{}", std::process::id()));
        let item = |id: &str, json: &str, files: &[&str]| {
            std::fs::create_dir_all(d.join(id)).unwrap();
            std::fs::write(d.join(id).join("project.json"), json).unwrap();
            files.iter().for_each(|f| std::fs::write(d.join(id).join(f), "x").unwrap());
        };
        item("1", "\u{feff}{\"type\":\"Video\",\"file\":\"a.mp4\",\"title\":\" Rain \",\"preview\":\"preview.jpg\"}", &["a.mp4", "preview.jpg"]);
        item("2", r#"{"type":"scene","file":"scene.json"}"#, &["scene.json"]);
        item("3", r#"{"type":"video","file":"..\\1\\a.mp4"}"#, &[]);
        item("4", r#"{"type":"video","file":"gone.mp4"}"#, &[]);
        item("5", r#"{"type":"video","file":"b.webm"}"#, &["b.webm"]);
        item("6", "{", &[]);
        let mut l = look(&d);
        l.sort_by_key(|f| f.video.clone());
        assert_eq!(l.iter().map(|f| (f.title.as_str(), f.picture.is_some())).collect::<Vec<_>>(), [("Rain", true), ("5", false)]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
