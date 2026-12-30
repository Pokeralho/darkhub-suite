//! Videos that Wallpaper Engine already downloaded, and small pictures of everything that can be chosen.
use dh_games::steam;
use eframe::egui::{ColorImage, Context, TextureHandle};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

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

/// What the window to choose a file offers. ffmpeg makes the ones that Windows does not play into one that it does.
pub const VIDEOS: [&str; 9] = ["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "gif", "mpg"];
/// Whether a file chosen by the person may be a video, before the desktop spends time with it: `Err` has the reason of `plain`.
pub fn playable(f: &Path) -> Result<(), String> {
    let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match std::fs::metadata(f) {
        _ if !VIDEOS.contains(&ext.as_str()) => Err("kind".into()),
        Ok(m) if m.is_file() && m.len() > 0 => Ok(()),
        Ok(_) => Err("empty".into()),
        Err(_) => Err("gone".into()),
    }
}

/// How wide a picture is kept, for a tile and for the big one.
const SIZES: [u32; 2] = [480, 960];
/// More than these are kept only while they are on the screen.
const KEPT: usize = 40;
struct Shown {
    picture: Option<TextureHandle>,
    used: Instant,
}
/// Pictures by file, read a few at a time on another thread. They go to the graphics card one in each frame: a card that is
/// busy with a game takes long with each of them. `None`: it could not be read.
#[derive(Default)]
pub struct Album {
    have: HashMap<(PathBuf, u32), Shown>,
    job: dh_core::ui::Job<Vec<((PathBuf, u32), Option<ColorImage>)>>,
    ready: Vec<((PathBuf, u32), Option<ColorImage>)>,
    want: Vec<(PathBuf, u32)>,
}
impl Album {
    pub fn tick(&mut self, ctx: &Context) {
        if let Some(Ok(l)) = self.job.poll() {
            self.ready = l;
        }
        if let Some((k, i)) = self.ready.pop() {
            let picture = i.map(|i| ctx.load_texture("desk", i, Default::default()));
            self.have.insert(k, Shown { picture, used: Instant::now() });
            ctx.request_repaint();
        }
        if self.have.len() > KEPT {
            self.have.retain(|_, s| s.used.elapsed().as_secs() < 5);
        }
        let want = std::mem::take(&mut self.want); // what is still on the screen asks again
        if !want.is_empty() && self.ready.is_empty() && !self.job.running() {
            self.job.start(ctx, move || want.into_iter().take(8).map(|k| {
                let i = read(&k.0, k.1);
                (k, i)
            }).collect());
        }
    }
    /// `wide`: in how many pixels it is shown.
    pub fn get(&mut self, p: &Path, wide: f32) -> Option<&TextureHandle> {
        let k = (p.to_path_buf(), if wide <= SIZES[0] as f32 { SIZES[0] } else { SIZES[1] });
        if !self.have.contains_key(&k) {
            if !self.want.contains(&k) && !self.ready.iter().any(|r| r.0 == k) {
                self.want.push(k);
            }
            return None;
        }
        let s = self.have.get_mut(&k)?;
        s.used = Instant::now();
        s.picture.as_ref()
    }
}
fn read(p: &Path, most: u32) -> Option<ColorImage> {
    let mut r = image::ImageReader::open(p).ok()?.with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    (l.max_image_width, l.max_image_height) = (Some(16384), Some(16384));
    r.limits(l);
    let i = r.decode().ok()?;
    let i = if i.width().max(i.height()) > most { i.thumbnail(most, most) } else { i }.to_rgba8();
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
    #[test]
    fn a_wrong_file_is_told_before_it_is_tried() {
        let d = std::env::temp_dir().join(format!("dh-desk-play-{}", std::process::id()));
        std::fs::create_dir_all(d.join("folder.mp4")).unwrap();
        for (name, bytes, want) in [("a.MP4", "x", Ok(())), ("a.gif", "x", Ok(())), ("a.png", "x", Err("kind")), ("a", "x", Err("kind")), ("b.mp4", "", Err("empty"))] {
            std::fs::write(d.join(name), bytes).unwrap();
            assert_eq!(playable(&d.join(name)), want.map_err(String::from), "{name}");
        }
        assert_eq!((playable(&d.join("folder.mp4")), playable(&d.join("no.mp4"))), (Err("empty".into()), Err("gone".into())));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// The library of Wallpaper Engine may have hundreds, and the card may be busy with a game.
    #[test]
    fn a_frame_takes_one_picture_to_the_card() {
        let d = std::env::temp_dir().join(format!("dh-desk-album-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let files: Vec<PathBuf> = (0..60).map(|n| d.join(format!("{n}.png"))).collect();
        files.iter().for_each(|f| image::RgbImage::new(1280, 720).save(f).unwrap());
        let (ctx, mut album, mut most, mut seen) = (Context::default(), Album::default(), 0, 0);
        let until = Instant::now() + std::time::Duration::from_secs(60);
        while seen < 60 && Instant::now() < until {
            // twelve at a time are on the screen, and the big one
            let page = seen / 12 * 12;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                for f in &files[page.min(48)..(page + 12).min(60)] {
                    _ = album.get(f, 300.0);
                }
                album.tick(ui.ctx());
            });
            let bytes: usize = out.textures_delta.set.iter().filter(|t| *t.0 != eframe::egui::TextureId::default()).flat_map(|t| t.1.iter()).map(|d| d.image.bytes_per_pixel() * d.image.width() * d.image.height()).sum();
            out.textures_delta.clear();
            most = most.max(bytes);
            seen += usize::from(bytes > 0);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        println!("{seen} pictures, at most {} KB in a frame, {} kept", most / 1024, album.have.len());
        assert!(seen == 60 && most <= 480 * 270 * 4, "{seen} {most}");
        std::fs::remove_dir_all(d).unwrap();
    }
}
