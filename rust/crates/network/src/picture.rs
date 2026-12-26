//! Small pictures in lists: files of this PC and pictures of the web. Read and decoded away from the screen, one at a
//! time, and only the ones in view.
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use eframe::egui::{self, ColorImage, Rect, Response, Sense, TextureHandle, Ui, vec2};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Pixels of the side: sharp at 200% in every list.
const SIDE: u32 = 80;
/// Of a capture, and of the picture that a game has in the Steam store.
const WIDE: [u32; 2] = [576, 324];
const STORE: [u32; 2] = [172, 80];
const MAX: u64 = 40 << 20;
/// Without internet every picture fails, and it may be back by now.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum From {
    /// A capture of the screen, wide.
    Shot(PathBuf),
    Web(String),
    /// The wide picture of a game of the Steam store, by its number.
    Steam(u64),
}
#[derive(Default)]
pub struct Pictures {
    /// `Err`: when it could not be read; the icon stays, and it is asked again after a while.
    have: HashMap<From, Result<TextureHandle, Instant>>,
    job: Job<Option<ColorImage>>,
    doing: Option<From>,
}
impl Pictures {
    /// The picture as a square (a game's is wider), or the icon while there is none. Only decoration: the row says what it is.
    pub fn show(&mut self, ui: &mut Ui, from: Option<From>, side: f32, icon: &'static str) -> Response {
        let wide = if matches!(from, Some(From::Steam(_))) { side * STORE[0] as f32 / STORE[1] as f32 } else { side };
        let (at, resp) = ui.allocate_exact_size(vec2(wide, side), Sense::hover());
        self.paint(ui, at, from, icon);
        resp
    }
    /// The same in a place already allocated, which has the shape of the picture.
    pub fn paint(&mut self, ui: &Ui, at: Rect, from: Option<From>, icon: &'static str) {
        if let Some(r) = self.job.poll()
            && let Some(f) = self.doing.take()
        {
            let i = r.ok().flatten().map(|i| ui.ctx().load_texture("picture", i, Default::default())).ok_or_else(Instant::now);
            self.have.insert(f, i);
        }
        if !ui.is_rect_visible(at) {
            return;
        }
        if let Some(Ok(i)) = from.as_ref().and_then(|f| self.have.get(f)) {
            egui::Image::new(i).corner_radius(5).paint_at(ui, at);
            return;
        }
        ui.painter().rect_filled(at, 5.0, P.raised);
        ui::icon_at(ui, icon, at.center(), at.height() * 0.45, P.muted);
        if let Some(f) = from.filter(|f| !self.job.running() && self.have.get(f).is_none_or(|h| h.as_ref().is_err_and(|at| at.elapsed() > AGAIN))) {
            if self.have.len() >= 200 {
                self.have.clear();
            }
            self.doing = Some(f.clone());
            self.job.start(ui.ctx(), move || read(&f));
        }
    }
}

fn read(f: &From) -> Option<ColorImage> {
    match f {
        From::Shot(p) => {
            if p.metadata().ok()?.len() > MAX {
                return None;
            }
            cover(&std::fs::read(p).ok()?, WIDE)
        }
        From::Web(u) => cover(&fetch(u)?, [SIDE; 2]),
        From::Steam(id) => cover(&fetch(&format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/header.jpg"))?, STORE),
    }
}
/// No cookie and no session: only the address goes out.
fn fetch(url: &str) -> Option<Vec<u8>> {
    if cfg!(test) {
        return None;
    }
    let mut r = crate::api(Duration::from_secs(20)).get(url).config().max_redirects(3).build().call().ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    r.body_mut().with_config().limit(MAX).read_to_vec().ok()
}
/// The middle of the picture. The decoder has its own limits, so a small file cannot take all the memory.
fn cover(b: &[u8], [w, h]: [u32; 2]) -> Option<ColorImage> {
    let r = image::ImageReader::new(Cursor::new(b)).with_guessed_format().ok()?;
    let i = r.decode().ok()?.resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &i))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn squares() {
        let mut b = Cursor::new(vec![]);
        image::RgbaImage::from_fn(300, 100, |x, _| if (100..200).contains(&x) { image::Rgba([0, 255, 0, 255]) } else { image::Rgba([255, 0, 0, 255]) }).write_to(&mut b, image::ImageFormat::Png).unwrap();
        let i = cover(b.get_ref(), [80; 2]).unwrap();
        assert_eq!(i.resolution(), [80, 80]);
        assert_eq!(i.pixels()[80 * 40 + 40], egui::Color32::GREEN, "the middle, not the whole squeezed");
        assert_eq!(cover(b.get_ref(), WIDE).unwrap().resolution(), [576, 324]);
        assert!(cover(b"<html>", WIDE).is_none() && cover(&b.get_ref()[..60], WIDE).is_none());
    }
}
