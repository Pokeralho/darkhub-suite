//! What the pages about text share: panels as tall as the window, a field to write in and a button that says it copied.
use dh_core::theme::{self, P};
use dh_core::{i18n::I18n, motion, ui};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align, Color32, FontId, Frame, Id, Layout, Pos2, Rect, Response, ScrollArea, Shape, TextBuffer, TextEdit, Ui, UiBuilder, pos2, vec2};
use std::ops::Range;
use std::path::PathBuf;

/// Height of the first line of a panel.
pub const HEAD: f32 = 48.0;
/// What `ui::dock` takes after the panels.
pub const DOCK: f32 = 84.0;

/// The height that the window still has under the cursor when `below` points of other things come after it.
pub fn room(ui: &Ui, below: f32) -> f32 {
    (ui.clip_rect().bottom() - ui.cursor().top() - 24.0 - below).max(250.0).floor()
}

/// The space for `share` of the width and the one for the rest, side by side.
pub fn split(r: Rect, share: f32) -> (Rect, Rect) {
    let x = (r.left() + (r.width() - 10.0) * share).round();
    (r.with_max_x(x), r.with_min_x(x + 10.0))
}

/// A panel: `head` on its first line, from the left, and `body` in the rest of it.
pub fn panel(ui: &mut Ui, id: &'static str, r: Rect, head: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui)) {
    motion::staged(ui, |ui| {
        ui.painter().add(ui::plate(r, P.card, P.line));
        let line = r.with_max_y(r.top() + HEAD);
        ui.painter().hline(r.x_range().shrink(1.0), line.bottom(), egui::Stroke::new(1.0, P.line));
        head(&mut ui.new_child(UiBuilder::new().id_salt((id, "head")).max_rect(line.shrink2(vec2(14.0, 0.0))).layout(Layout::left_to_right(Align::Center))));
        let inside = Rect::from_min_max(pos2(r.left() + 14.0, line.bottom() + 1.0), r.max - vec2(14.0, 10.0));
        body(&mut ui.new_child(UiBuilder::new().id_salt((id, "body")).max_rect(inside).layout(Layout::top_down(Align::Min))));
    });
}

/// A text to read and to correct. It takes what is left of the panel and scrolls by itself. `goal`: characters to bring into sight.
/// `marks`: pieces with a light behind them, by their bytes, in order.
pub fn field(ui: &mut Ui, id: Id, text: &mut dyn TextBuffer, hint: &str, live: bool, goal: Option<usize>, marks: &[(Range<usize>, Color32)]) -> egui::text_edit::TextEditOutput {
    let tall = ui.available_height();
    // letters to read and not to look at: larger than the ones of a control, and with air between the lines
    let mut lay = |ui: &Ui, s: &dyn TextBuffer, wide: f32| {
        let s = s.as_str();
        let look = |background| TextFormat { font_id: FontId::proportional(14.0), color: P.text, line_height: Some(22.0), background, expand_bg: 2.0, ..Default::default() };
        let mut job = LayoutJob::default();
        job.wrap.max_width = wide;
        let mut at = 0;
        // the text may have changed since they were found
        for (r, c) in marks.iter().filter(|(r, _)| s.is_char_boundary(r.start) && s.is_char_boundary(r.end)) {
            if r.start >= at {
                job.append(&s[at..r.start], 0.0, look(Color32::TRANSPARENT));
                job.append(&s[r.clone()], 0.0, look(*c));
                at = r.end;
            }
        }
        job.append(&s[at..], 0.0, look(Color32::TRANSPARENT));
        ui.painter().layout_job(job)
    };
    ScrollArea::vertical().id_salt(id).auto_shrink(false).max_height(tall).show(ui, |ui| {
        let edit = TextEdit::multiline(text).id(id).hint_text(egui::RichText::new(hint).size(14.0).color(P.muted)).frame(Frame::NONE.inner_margin(egui::Margin { left: 2, right: 10, top: 14, bottom: 14 })).interactive(live);
        let o = edit.layouter(&mut lay).desired_width(f32::INFINITY).min_size(vec2(0.0, tall)).show(ui);
        if let Some(n) = goal {
            let at = o.galley.pos_from_cursor(egui::text::CCursor::new(n)).translate(o.galley_pos.to_vec2());
            ui.scroll_to_rect(at, Some(Align::Center));
        }
        o
    }).inner
}

/// Copies, and says that it did for a moment. `main`: it is what the page is for.
pub fn copy(ui: &mut Ui, t: &I18n, name: &str, main: bool, enabled: bool, text: impl FnOnce() -> String) -> Response {
    const SAID: f64 = 1.6;
    let id = ui.next_auto_id().with("copied");
    let now = ui.input(|i| i.time);
    let since = ui.data(|d| d.get_temp::<f64>(id)).map_or(SAID, |x| now - x);
    let (icon, word) = if since < SAID { ("Check", t.tx("Copiado", "Copied")) } else { ("Copy", name) };
    if since < SAID {
        ui.ctx().request_repaint_after_secs((SAID - since) as f32);
    }
    let r = if main { ui::go(ui, icon, word, enabled) } else { ui::act(ui, icon, word, enabled) };
    if r.clicked() {
        ui.ctx().copy_text(text());
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    r
}

/// The dashed line of a place for files, inside the edge of its card.
pub fn dashes(ui: &Ui, r: Rect, hot: f32) {
    if let Shape::Path(p) = ui::plate(r.shrink(8.0), P.card, P.line) {
        let round: Vec<Pos2> = p.points.iter().chain(p.points.first()).copied().collect();
        ui.painter().extend(Shape::dashed_line(&round, egui::Stroke::new(1.2, P.line_strong.lerp_to_gamma(P.corona, hot)), 6.0, 5.0));
    }
}

/// A title and a line under it, at the bottom of a card. Gives where they begin.
pub fn words(ui: &Ui, r: Rect, title: &str, size: f32, line: &str, hot: f32) -> f32 {
    let wide = r.width() - 36.0;
    let quiet = ui::quiet(hot);
    let name = ui::text_in(ui, title, theme::semibold(size), P.strong, wide, 1);
    let mut job = LayoutJob::simple(line.to_owned(), FontId::proportional(12.5), quiet, wide);
    (job.halign, job.wrap.max_rows) = (Align::Center, 2);
    let about = ui.painter().layout_job(job);
    let y = r.bottom() - 18.0 - about.size().y;
    let top = y - 4.0 - name.size().y;
    ui.painter().galley(pos2(r.center().x - name.size().x / 2.0, top), name, P.strong);
    ui.painter().galley(pos2(r.center().x, y), about, quiet);
    top
}

/// The first file that was let go over the window.
pub fn dropped(ui: &Ui) -> Option<PathBuf> {
    ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()))
}

/// The file in the name of a tab: another page of DarkHub hands it over as `file:<path>`.
pub fn handed(tab: &str) -> Option<PathBuf> {
    Some(PathBuf::from(tab.strip_prefix("file:").unwrap_or(tab))).filter(|p| p.is_absolute())
}
