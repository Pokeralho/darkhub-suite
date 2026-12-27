//! The window where a clip is cut: a strip of its pictures with a handle at each end.
use crate::engine::Engine;
use crate::ff::{self, Info};
use crate::files::Clip;
use crate::trim::{self, Do};
use crate::{R, Say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, ColorImage, CursorIcon, Key, Rect, Role, Sense, Stroke, TextureHandle, Ui, WidgetInfo, pos2, vec2};
use std::sync::Arc;

const PICTURES: u32 = 12;
const WIDE: f32 = 620.0;
const TALL: f32 = 52.0;

struct Read {
    info: Info,
    keys: Vec<f64>,
    strip: Option<TextureHandle>,
}
pub struct Cut {
    clip: Clip,
    load: Job<R<Read>>,
    read: Option<Result<Read, Say>>,
    from: f64,
    to: f64,
    /// The place of the big picture: the one of the handle that was moved last.
    at: f64,
    seen: Option<(f64, TextureHandle)>,
    look: Job<Option<(f64, TextureHandle)>>,
}
fn texture(ctx: &egui::Context, i: &image::RgbaImage) -> TextureHandle {
    ctx.load_texture("clip", ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i), Default::default())
}
/// `1:02:03.4`, `02:03.4`
pub fn exact(s: f64) -> String {
    let tenths = (s.max(0.0) * 10.0).round() as u64;
    format!("{}.{}", time(tenths / 10), tenths % 10)
}
pub fn time(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

impl Cut {
    pub fn new(ctx: &egui::Context, clip: Clip) -> Self {
        let (c, f) = (ctx.clone(), clip.file.clone());
        let mut load = Job::default();
        load.start(ctx, move || {
            let (info, _) = ff::look(&f, 0.0, 64)?;
            // the pictures are a help: without them it can still be cut
            let strip = trim::strip(&f, info.seconds, PICTURES, 96, 104).ok().map(|i| texture(&c, &i));
            Ok(Read { keys: trim::keys(&f), info, strip })
        });
        Self { clip, load, read: None, from: 0.0, to: 0.0, at: 0.0, seen: None, look: Job::default() }
    }
    /// `true` when it is over.
    pub fn show(&mut self, ctx: &egui::Context, t: &I18n, e: &Arc<Engine>) -> bool {
        if let Some(r) = self.load.poll() {
            let r = r.unwrap_or_else(|()| Err(ff::cancelled()));
            if let Ok(r) = &r {
                self.to = r.info.seconds;
            }
            self.read = Some(r);
        }
        if let Some(Ok(Some(s))) = self.look.poll() {
            self.seen = Some(s);
        }
        if matches!(self.read, Some(Ok(_))) && !self.look.running() && self.seen.as_ref().is_none_or(|s| (s.0 - self.at).abs() > 0.001) {
            let (c, f, at) = (ctx.clone(), self.clip.file.clone(), self.at);
            // the end of a video is after its last picture
            let near = at.min((self.end() - 0.05).max(0.0));
            self.look.start(ctx, move || ff::look(&f, near, 960).ok()?.1.map(|i| (at, texture(&c, &i))));
        }
        let mut over = false;
        let m = ui::modal(ctx, egui::Id::unique("clips-cut")).show(ctx, |ui| {
            ui.set_width(WIDE.min(ui.ctx().content_rect().width() - 80.0));
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| over |= ui::icon_button(ui, "X", t.tx("Fechar", "Close")).clicked());
                ui::section(ui, t.tx("Cortar ou diminuir", "Cut or make smaller"));
            });
            match &self.read {
                None => {
                    ui::skeleton(ui, vec2(ui.available_width(), 300.0));
                    ui::skeleton(ui, vec2(ui.available_width(), TALL));
                    return;
                }
                Some(Err(m)) => return ui::notice(ui, P.bad, m.of(t)),
                Some(Ok(_)) => {}
            }
            let tall = (ui.ctx().content_rect().height() - 330.0).clamp(140.0, 340.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
            ui.painter().rect_filled(r, 10.0, P.bg);
            if let Some((_, i)) = &self.seen {
                egui::Image::new(i).fit_to_exact_size(r.size()).corner_radius(8).paint_at(ui, egui::Align2::CENTER_CENTER.align_size_within_rect(fit(i.resolution_vec2(), r.size()), r));
            }
            ui.add_space(4.0);
            self.strip(ui, t);
            over |= self.foot(ui, t, e);
        });
        over || m.should_close()
    }
    fn end(&self) -> f64 {
        self.read.as_ref().and_then(|r| r.as_ref().ok()).map_or(0.0, |r| r.info.seconds)
    }

    fn strip(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(Ok(read)) = &self.read else { return };
        let (all, fps) = (read.info.seconds.max(0.1), read.info.fps.max(1.0));
        let (whole, back) = ui.allocate_exact_size(vec2(ui.available_width(), TALL + 8.0), Sense::click());
        let r = whole.shrink2(vec2(9.0, 4.0));
        let x = |s: f64| r.left() + r.width() * (s / all) as f32;
        let place = |x: f32| f64::from((x - r.left()) / r.width()).clamp(0.0, 1.0) * all;
        let p = ui.painter();
        p.rect_filled(r, 6.0, P.raised);
        if let Some(s) = &read.strip {
            egui::Image::new(s).corner_radius(6).paint_at(ui, r);
        }
        let least = (0.5f64).min(all);
        let reach = f64::from(6.0 / r.width()) * all;
        let mut moved = None;
        for (n, name) in [t.tx("Começo do corte", "Start of the cut"), t.tx("Fim do corte", "End of the cut")].into_iter().enumerate() {
            let at = if n == 0 { self.from } else { self.to };
            let grip = Rect::from_center_size(pos2(x(at) + if n == 0 { -4.0 } else { 4.0 }, r.center().y), vec2(18.0, TALL + 8.0));
            let resp = ui.interact(grip, back.id.with(n), Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
            resp.widget_info(|| WidgetInfo { value: Some(at), ..WidgetInfo::labeled(Role::Slider, true, format!("{name}: {}", exact(at))) });
            if resp.dragged() && let Some(m) = resp.interact_pointer_pos() {
                moved = Some((n, trim::snap(place(m.x), if n == 0 { &read.keys } else { &[] }, reach)));
            }
            if resp.clicked() {
                resp.request_focus();
            }
            if resp.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
                let (l, g, big) = ui.input(|i| (i.num_presses(Key::ArrowLeft), i.num_presses(Key::ArrowRight), i.modifiers.shift));
                if l + g > 0 {
                    moved = Some((n, at + (g as f64 - l as f64) * if big { 1.0 } else { 1.0 / fps }));
                }
            }
        }
        if back.clicked() && let Some(m) = back.interact_pointer_pos() {
            let at = place(m.x);
            moved = Some((usize::from((at - self.to).abs() < (at - self.from).abs()), at));
        }
        if let Some((n, to)) = moved {
            if n == 0 { self.from = to.clamp(0.0, (self.to - least).max(0.0)) } else { self.to = to.clamp((self.from + least).min(all), all) }
            self.at = if n == 0 { self.from } else { self.to };
        }
        // what stays out is dark, and what stays has a frame
        let (a, b) = (x(self.from), x(self.to));
        let p = ui.painter();
        for out in [r.with_max_x(a), r.with_min_x(b)] {
            p.rect_filled(out, 6.0, P.bg.gamma_multiply(0.8));
        }
        let keep = Rect::from_x_y_ranges(a..=b, r.y_range());
        p.rect_stroke(keep, 4.0, Stroke::new(2.0, P.corona), egui::StrokeKind::Outside);
        for (n, at) in [a - 4.0, b + 4.0].into_iter().enumerate() {
            let g = Rect::from_center_size(pos2(at, r.center().y), vec2(9.0, r.height() + 4.0));
            let on = ui.memory(|m| m.has_focus(back.id.with(n)));
            p.rect(g, 3.0, if on { P.corona_hover } else { P.corona }, Stroke::new(if on { 2.0 } else { 0.0 }, P.strong), egui::StrokeKind::Outside);
            p.vline(at, g.center().y - 7.0..=g.center().y + 7.0, Stroke::new(1.5, P.ink));
        }
    }
    fn foot(&self, ui: &mut Ui, t: &I18n, e: &Arc<Engine>) -> bool {
        let Some(Ok(read)) = &self.read else { return false };
        let long = self.to - self.from;
        let all = long >= read.info.seconds - 0.01;
        let whole = trim::whole(self.from, &read.keys, read.info.fps);
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| {
                if !all {
                    let (a, b) = if whole { (t.tx("sem perder qualidade", "no quality lost"), P.ok) } else { (t.tx("será codificado de novo", "will be encoded again"), P.soft) };
                    ui::badge(ui, a, b).on_hover_text(t.tx("Começando em certos pontos do vídeo, o corte só copia o que já está gravado. O começo gruda neles quando chega perto.", "From certain places of the video, the cut only copies what is recorded. The start sticks to them when it gets near."));
                }
            });
            ui.label(egui::RichText::new(format!("{}  {}  {}", exact(self.from), t.tx("até", "to"), exact(self.to))).font(theme::mono(13.0)).color(P.text));
            ui.label(egui::RichText::new(format!("{} {}", exact(long), t.tx("de vídeo", "of video"))).size(12.5).color(P.muted));
        });
        ui.add_space(6.0);
        let mut over = false;
        ui.horizontal(|ui| {
            if ui::primary(ui, t.tx("Salvar o corte", "Save the cut"), !all).on_disabled_hover_text(t.tx("Mova o começo ou o fim primeiro.", "Move the start or the end first.")).clicked() {
                e.make(&self.clip.file, &read.info, Do::Cut { from: self.from, to: self.to, copy: whole });
                over = true;
            }
            let fits = trim::budget(&read.info, long, trim::DISCORD).is_some();
            if ui::act(ui, "Discord", t.tx("Fazer caber no Discord (10 MB)", "Make it fit in Discord (10 MB)"), fits).on_disabled_hover_text(t.tx("Longo demais para 10 MB: escolha um trecho menor.", "Too long for 10 MB: choose a shorter part.")).clicked() {
                e.make(&self.clip.file, &read.info, Do::Fit { from: self.from, to: self.to, bytes: trim::DISCORD });
                over = true;
            }
        });
        ui::help(ui, t.tx("O vídeo original continua como está: o resultado é um arquivo novo ao lado dele.", "The original video stays as it is: the result is a new file beside it."));
        over
    }
}
fn fit(i: egui::Vec2, r: egui::Vec2) -> egui::Vec2 {
    i * (r.x / i.x.max(1.0)).min(r.y / i.y.max(1.0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn times() {
        assert_eq!((super::exact(62.349), super::time(3723), super::exact(-1.0), super::exact(59.96)), ("01:02.3".into(), "1:02:03".into(), "00:00.0".into(), "01:00.0".into()));
    }
}
