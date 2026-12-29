//! The disk drawn as a bar, each partition with its share of it.
use crate::disk::{Disk, Kind, Layout, Role, What};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::{self, Color32, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

pub fn name(d: &Disk, w: &What) -> String {
    match w {
        What::Free => "Livre".into(),
        What::New(Role::Efi, _) => "Inicialização".into(),
        What::New(Role::Msr, _) => "Reservada".into(),
        What::New(Role::Recovery, _) => "Recuperação".into(),
        What::New(_, label) => label.clone(),
        What::Old(i) => {
            let p = &d.parts[*i];
            match p.kind {
                _ if p.windows => if p.label.is_empty() || p.label == "Windows" { "Windows atual".into() } else { format!("Windows atual ({})", p.label) },
                Kind::Efi => "Inicialização".into(),
                Kind::Msr => "Reservada".into(),
                Kind::Recovery => "Recuperação".into(),
                _ if p.locked => "Protegida pelo BitLocker".into(),
                _ if !p.label.is_empty() => p.label.clone(),
                Kind::Data if p.fs.is_empty() => "Sem formato".into(),
                Kind::Data => "Arquivos".into(),
                Kind::Other => "Outro sistema".into(),
            }
        }
    }
}
fn tint(d: &Disk, w: &What) -> Color32 {
    match w {
        What::Free => P.faint,
        What::New(Role::Windows, _) => P.corona,
        What::New(Role::Data, _) => P.teal,
        What::New(..) => P.muted,
        What::Old(i) if d.parts[*i].windows => P.sky,
        What::Old(i) if d.parts[*i].kind == Kind::Data => P.violet,
        What::Old(_) => P.muted,
    }
}

pub struct Answer {
    pub clicked: Option<usize>,
    /// How many bytes the edge of DarkOS was pulled, to the right.
    pub pulled: Option<i64>,
}

/// `edge`: the segment whose border with its neighbour can be dragged, and whether it is its left one.
pub fn show(ui: &mut Ui, t: &I18n, d: &Disk, l: &Layout, picked: Option<usize>, edge: Option<(usize, bool)>) -> Answer {
    const GAP: f32 = 3.0;
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    let total: f64 = l.segs.iter().map(|s| s.size as f64).sum::<f64>().max(1.0);
    // the small ones can still be seen and pressed; the others share what is left
    let room = all.width() - GAP * l.segs.len().saturating_sub(1) as f32;
    let least = 14.0f32.min(room / l.segs.len().max(1) as f32);
    let spare = room - least * l.segs.len() as f32;
    let id = ui.scope_id().with(("bar", d.n));
    let mut answer = Answer { clicked: None, pulled: None };
    let mut x = all.left();
    for (n, s) in l.segs.iter().enumerate() {
        let wide = least + spare * (s.size as f64 / total) as f32;
        let r = Rect::from_min_size(pos2(x, all.top()), vec2(wide, all.height()));
        x += wide + GAP;
        let (name, size, tint) = (name(d, &s.what), t.bytes(s.size as f64), tint(d, &s.what));
        let resp = ui.interact(r, id.with(n), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, picked == Some(n), format!("{name}, {size}")));
        let hot = motion::on(ui.ctx(), id.with(("hot", n)), resp.hovered() || resp.has_focus() || picked == Some(n), motion::FAST);
        let (free, new) = (s.what == What::Free, matches!(s.what, What::New(Role::Windows, _)));
        let fill = if free { P.card.gamma_multiply(0.5) } else { P.card.lerp_to_gamma(tint, if new { 0.30 } else { 0.13 }) };
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
        p.rect_filled(r, 7, fill.lerp_to_gamma(tint, 0.10 * hot));
        if let What::Old(i) = s.what
            && let Some(used) = d.parts[i].used
        {
            // how full it is
            let k = (used as f64 / s.size as f64).clamp(0.0, 1.0) as f32;
            p.rect_filled(Rect::from_min_size(pos2(r.left(), r.bottom() - 6.0), vec2(r.width() * k, 6.0)), 0, tint.gamma_multiply(0.55));
        }
        if new {
            ui::glow(ui, r, r.center(), 160.0, P.corona, 0.10);
        }
        if wide > 58.0 {
            let title = ui::text_in(ui, &name, theme::semibold(12.5), if free { P.muted } else { P.strong }, wide - 20.0, 1);
            let sub = ui::text_in(ui, &size, theme::mono(11.0), P.soft, wide - 20.0, 1);
            p.galley(r.left_top() + vec2(11.0, 26.0), title, P.strong);
            p.galley(r.left_top() + vec2(11.0, 46.0), sub, P.soft);
        }
        let line = if picked == Some(n) { Stroke::new(1.5, P.corona) } else { Stroke::new(1.0, P.line_strong.lerp_to_gamma(tint, if new { 0.7 } else { 0.25 + 0.4 * hot })) };
        ui.painter().rect_stroke(r, 7, line, StrokeKind::Inside);
        if resp.on_hover_text(format!("{name}  ·  {size}")).clicked() {
            answer.clicked = Some(n);
        }
        if let Some((_, left)) = edge.filter(|e| e.0 == n) {
            let at = if left { r.left() } else { r.right() };
            let grip = Rect::from_center_size(pos2(at, r.center().y), vec2(18.0, r.height()));
            let g = ui.interact(grip, Id::unique("edge"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
            let h = motion::on(ui.ctx(), Id::unique("edge-hot"), g.hovered() || g.dragged(), motion::FAST);
            let knob = Rect::from_center_size(grip.center(), vec2(6.0 + 2.0 * h, 34.0 + 6.0 * h));
            ui.painter().rect(knob, 4, P.corona.lerp_to_gamma(P.corona_hover, h), Stroke::new(2.0, P.bg), StrokeKind::Outside);
            if g.dragged() {
                answer.pulled = Some((f64::from(g.drag_delta().x) / f64::from(spare.max(1.0)) * total) as i64);
            }
        }
    }
    answer
}
