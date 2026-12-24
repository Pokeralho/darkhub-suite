//! Small pictures in lists: files of this PC and pictures of the web. Read and decoded away from the screen, one at a
//! time, and only the ones in view.
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use eframe::egui::{self, ColorImage, Sense, TextureHandle, Ui, vec2};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

/// Pixels of the side: sharp at 200% in every list.
const SIDE: u32 = 80;
const MAX: u64 = 40 << 20;

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum From {
    File(PathBuf),
    Web(String),
}
#[derive(Default)]
pub struct Pictures {
    /// `None`: it could not be read, so the icon stays.
    have: HashMap<From, Option<TextureHandle>>,
    job: Job<Option<ColorImage>>,
    doing: Option<From>,
}
impl Pictures {
    /// The picture as a square, or the icon while there is none. Only decoration: the row says what it is.
    pub fn show(&mut self, ui: &mut Ui, from: Option<From>, side: f32, icon: &'static str) {
        if let Some(r) = self.job.poll()
            && let Some(f) = self.doing.take()
        {
            let i = r.ok().flatten().map(|i| ui.ctx().load_texture("picture", i, Default::default()));
            self.have.insert(f, i);
        }
        let (at, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        if !ui.is_rect_visible(at) {
            return;
        }
        if let Some(Some(i)) = from.as_ref().and_then(|f| self.have.get(f)) {
            egui::Image::new(i).corner_radius(5).paint_at(ui, at);
            return;
        }
        ui.painter().rect_filled(at, 5.0, P.raised);
        ui::icon_at(ui, icon, at.center(), side * 0.45, P.muted);
        if let Some(f) = from.filter(|f| !self.have.contains_key(f) && !self.job.running()) {
            if self.have.len() >= 200 {
                self.have.clear();
            }
            self.doing = Some(f.clone());
            self.job.start(ui.ctx(), move || read(&f));
        }
    }
}

fn read(f: &From) -> Option<ColorImage> {
    square(&match f {
        From::File(p) => {
            if p.metadata().ok()?.len() > MAX {
                return None;
            }
            std::fs::read(p).ok()?
        }
        From::Web(_) if cfg!(test) => return None,
        From::Web(u) => {
            // no cookie and no session: only the address goes out
            let mut r = crate::api(Duration::from_secs(20)).get(u).config().max_redirects(3).build().call().ok()?;
            if r.status().as_u16() != 200 {
                return None;
            }
            r.body_mut().with_config().limit(MAX).read_to_vec().ok()?
        }
    })
}
/// The middle of the picture. The decoder has its own limits, so a small file cannot take all the memory.
fn square(b: &[u8]) -> Option<ColorImage> {
    let r = image::ImageReader::new(Cursor::new(b)).with_guessed_format().ok()?;
    let i = r.decode().ok()?.resize_to_fill(SIDE, SIDE, image::imageops::FilterType::Triangle).to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([SIDE as usize; 2], &i))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn squares() {
        let mut b = Cursor::new(vec![]);
        image::RgbaImage::from_fn(300, 100, |x, _| if (100..200).contains(&x) { image::Rgba([0, 255, 0, 255]) } else { image::Rgba([255, 0, 0, 255]) }).write_to(&mut b, image::ImageFormat::Png).unwrap();
        let i = square(b.get_ref()).unwrap();
        assert_eq!(i.resolution(), [80, 80]);
        assert_eq!(i.pixels()[80 * 40 + 40], egui::Color32::GREEN, "the middle, not the whole squeezed");
        assert!(square(b"<html>").is_none() && square(&b.get_ref()[..60]).is_none());
    }
}
