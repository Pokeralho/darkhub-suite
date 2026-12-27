//! The keyboard as it is on the desk: each key in its place, by the code it sends.
use crate::raw::{Keys, Press};
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{Color32, Rect, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Abnt2,
    Ansi,
    /// The European one: like ABNT2, without its two keys more.
    Iso,
}
/// The one of the language in use: Brazil has its own, and the ones of Europe have a tall Enter.
pub fn detect() -> Layout {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, MAPVK_VSC_TO_VK_EX, MapVirtualKeyExW};
    unsafe {
        let h = GetKeyboardLayout(0);
        match (h.0 as usize & 0xFFFF, h.0 as usize >> 16 & 0xFFFF) {
            // Portuguese written on an American keyboard keeps the language; only ABNT2 knows its own key (VK_ABNT_C1)
            (0x0416, _) if MapVirtualKeyExW(0x73, MAPVK_VSC_TO_VK_EX, Some(h)) == 0xC1 => Layout::Abnt2,
            // English of the United States, Portuguese on an American keyboard, Chinese, Japanese, Korean
            (0x0409 | 0x0416 | 0x0804 | 0x0404 | 0x0411 | 0x0412, _) => Layout::Ansi,
            (_, 0x0409) => Layout::Ansi,
            _ => Layout::Iso,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub code: u16,
    pub label: &'static str,
    /// In widths of a key, from the left end.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

type Row<'a> = &'a [(u16, &'static str, f32)];
/// The whole keyboard. A code of zero is a gap.
pub fn keys(l: Layout) -> Vec<Key> {
    let mut all = vec![];
    let mut row = |x: f32, y: f32, r: Row| {
        let mut x = x;
        for (code, label, w) in r {
            if *code != 0 {
                all.push(Key { code: *code, label, x, y, w: *w, h: 1.0 });
            }
            x += w;
        }
    };
    let (br, us) = (l == Layout::Abnt2, l == Layout::Ansi);
    let two = |a, b| if br { a } else { b };
    row(0.0, 0.0, &[(1, "Esc", 1.0), (0, "", 1.0), (0x3B, "F1", 1.0), (0x3C, "F2", 1.0), (0x3D, "F3", 1.0), (0x3E, "F4", 1.0), (0, "", 0.5), (0x3F, "F5", 1.0), (0x40, "F6", 1.0), (0x41, "F7", 1.0), (0x42, "F8", 1.0), (0, "", 0.5), (0x43, "F9", 1.0), (0x44, "F10", 1.0), (0x57, "F11", 1.0), (0x58, "F12", 1.0)]);
    row(0.0, 1.25, &[(0x29, two("'", "`"), 1.0), (2, "1", 1.0), (3, "2", 1.0), (4, "3", 1.0), (5, "4", 1.0), (6, "5", 1.0), (7, "6", 1.0), (8, "7", 1.0), (9, "8", 1.0), (10, "9", 1.0), (11, "0", 1.0), (12, "-", 1.0), (13, "=", 1.0), (14, "Back", 2.0)]);
    row(0.0, 2.25, &[(15, "Tab", 1.5), (0x10, "Q", 1.0), (0x11, "W", 1.0), (0x12, "E", 1.0), (0x13, "R", 1.0), (0x14, "T", 1.0), (0x15, "Y", 1.0), (0x16, "U", 1.0), (0x17, "I", 1.0), (0x18, "O", 1.0), (0x19, "P", 1.0), (0x1A, two("´", "["), 1.0), (0x1B, two("[", "]"), 1.0)]);
    row(0.0, 3.25, &[(0x3A, "Caps", 1.75), (0x1E, "A", 1.0), (0x1F, "S", 1.0), (0x20, "D", 1.0), (0x21, "F", 1.0), (0x22, "G", 1.0), (0x23, "H", 1.0), (0x24, "J", 1.0), (0x25, "K", 1.0), (0x26, "L", 1.0), (0x27, two("Ç", ";"), 1.0), (0x28, two("~", "'"), 1.0)]);
    if us {
        row(13.5, 2.25, &[(0x2B, "\\", 1.5)]);
        row(12.75, 3.25, &[(0x1C, "Enter", 2.25)]);
        row(0.0, 4.25, &[(0x2A, "Shift", 2.25)]);
    } else {
        row(12.75, 3.25, &[(0x2B, two("]", "#"), 1.0)]);
        row(0.0, 4.25, &[(0x2A, "Shift", 1.25), (0x56, "\\", 1.0)]);
    }
    row(2.25, 4.25, &[(0x2C, "Z", 1.0), (0x2D, "X", 1.0), (0x2E, "C", 1.0), (0x2F, "V", 1.0), (0x30, "B", 1.0), (0x31, "N", 1.0), (0x32, "M", 1.0), (0x33, ",", 1.0), (0x34, ".", 1.0), (0x35, two(";", "/"), 1.0)]);
    if br {
        row(12.25, 4.25, &[(0x73, "/", 1.0), (0x36, "Shift", 1.75)]);
    } else {
        row(12.25, 4.25, &[(0x36, "Shift", 2.75)]);
    }
    row(0.0, 5.25, &[(0x1D, "Ctrl", 1.25), (0x15B, "Win", 1.25), (0x38, "Alt", 1.25), (0x39, "", 6.25), (0x138, if us { "Alt" } else { "AltGr" }, 1.25), (0x15C, "Win", 1.25), (0x15D, "Menu", 1.25), (0x11D, "Ctrl", 1.25)]);
    // the middle: what moves the cursor
    row(15.25, 0.0, &[(0x137, "PrtSc", 1.0), (0x46, "ScrLk", 1.0), (0x21D, "Pause", 1.0)]);
    row(15.25, 1.25, &[(0x152, "Ins", 1.0), (0x147, "Home", 1.0), (0x149, "PgUp", 1.0)]);
    row(15.25, 2.25, &[(0x153, "Del", 1.0), (0x14F, "End", 1.0), (0x151, "PgDn", 1.0)]);
    row(16.25, 4.25, &[(0x148, "↑", 1.0)]);
    row(15.25, 5.25, &[(0x14B, "←", 1.0), (0x150, "↓", 1.0), (0x14D, "→", 1.0)]);
    // the numbers
    row(18.5, 1.25, &[(0x45, "Num", 1.0), (0x135, "/", 1.0), (0x37, "*", 1.0), (0x4A, "-", 1.0)]);
    row(18.5, 2.25, &[(0x47, "7", 1.0), (0x48, "8", 1.0), (0x49, "9", 1.0)]);
    row(18.5, 3.25, &[(0x4B, "4", 1.0), (0x4C, "5", 1.0), (0x4D, "6", 1.0)]);
    row(18.5, 4.25, &[(0x4F, "1", 1.0), (0x50, "2", 1.0), (0x51, "3", 1.0)]);
    row(18.5, 5.25, &[(0x52, "0", 2.0), (0x53, two(",", "."), 1.0)]);
    if br {
        row(21.5, 3.25, &[(0x7E, ".", 1.0)]);
    }
    let mut tall = |code, label, x, y, w, h| all.push(Key { code, label, x, y, w, h });
    tall(0x4E, "+", 21.5, 2.25, 1.0, if br { 1.0 } else { 2.0 });
    tall(0x11C, "Enter", 21.5, 4.25, 1.0, 2.0);
    if !us {
        tall(0x1C, "Enter", 13.5, 2.25, 1.5, 2.0);
    }
    all
}
pub const SIZE: Vec2 = vec2(22.5, 6.25);

/// Draws it as wide as there is room. `now`: the clock of the presses.
pub fn paint(ui: &Ui, area: Rect, l: Layout, k: &Keys, now: f64, live: bool) {
    let tint = ui::here(ui.ctx()).tint;
    let unit = (area.width() / SIZE.x).min(area.height() / SIZE.y);
    let from = area.center() - SIZE * unit / 2.0;
    let p = ui.painter();
    for c in keys(l) {
        let press = k.all.get(&c.code).copied().unwrap_or_default();
        let r = Rect::from_min_size(from + vec2(c.x, c.y) * unit, vec2(c.w, c.h) * unit).shrink((unit * 0.045).max(1.0));
        let enter = c.code == 0x1C && c.h > 1.0;
        let (fill, line, ink) = look(&press, tint, live);
        let sunk = if press.down { unit * 0.03 } else { 0.0 };
        let round = (unit * 0.13).min(7.0);
        // the side of the key, under its face
        let face = |r: Rect| Rect::from_min_max(r.min + vec2(0.0, sunk), pos2(r.right(), r.bottom() - unit * 0.07 + sunk));
        if enter {
            // the tall Enter: wider above than below
            let (top, leg) = (r.with_max_y(r.top() + unit * 0.92), r.with_min_x(r.left() + unit * 0.25));
            for (grow, f, dy) in [(0.0, line, 0.0), (-1.0, fill, 0.0)] {
                for part in [top, leg] {
                    p.rect_filled(face(part).expand(grow).translate(vec2(0.0, dy)), round, f);
                }
            }
        } else {
            p.rect_filled(r, round, P.bg);
            p.rect(face(r), round, fill, Stroke::new(1.0, line), StrokeKind::Inside);
        }
        let size = if c.label.chars().count() > 1 { unit * 0.235 } else { unit * 0.34 };
        if size >= 5.5 && !c.label.is_empty() {
            let g = ui::text_in(ui, c.label, theme::medium(size.min(16.0)), ink, r.width() + 4.0, 1);
            let at = if enter { r.with_min_x(r.left() + unit * 0.25) } else { r };
            p.galley(face(at).center() - g.size() / 2.0, g, ink);
        }
        if press.faults > 0 {
            // how fast it repeated by itself
            let at = r.right_top() + vec2(-unit * 0.16, unit * 0.16);
            let new = press.fault_at.map_or(0.0, |f| 1.0 - ((now - f) as f32 / 0.8).clamp(0.0, 1.0));
            p.circle_filled(at, unit * (0.09 + 0.10 * new), P.bad);
        }
    }
}
// no transparent colour: the tall Enter is drawn in two parts, one over the other
fn look(k: &Press, tint: Color32, live: bool) -> (Color32, Color32, Color32) {
    if k.down {
        return (P.corona, P.corona_hover, P.ink);
    }
    if k.faults > 0 {
        return (P.raised.lerp_to_gamma(P.bad, 0.18), P.bad, P.strong);
    }
    if k.count > 0 {
        return (P.raised.lerp_to_gamma(tint, 0.26), P.bg.lerp_to_gamma(tint, 0.75), P.strong);
    }
    (P.bg.lerp_to_gamma(P.raised, if live { 1.0 } else { 0.6 }), P.line_strong, if live { P.text } else { P.muted })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_key_has_its_own_place_and_code() {
        for (l, n) in [(Layout::Abnt2, 107), (Layout::Ansi, 104), (Layout::Iso, 105)] {
            let all = keys(l);
            assert_eq!(all.len(), n, "{l:?}");
            let mut codes: Vec<_> = all.iter().map(|k| k.code).collect();
            codes.sort_unstable();
            codes.dedup();
            assert_eq!(codes.len(), n, "{l:?}: one code twice");
            let r = |k: &Key| Rect::from_min_size(pos2(k.x, k.y), vec2(k.w, k.h)).shrink(0.01);
            for (i, a) in all.iter().enumerate() {
                assert!(a.x + a.w <= SIZE.x + 1e-3 && a.y + a.h <= SIZE.y + 1e-3, "{a:?}");
                for b in &all[i + 1..] {
                    // the tall Enter leaves its lower corner to the key beside it
                    let corner = a.code == 0x1C || b.code == 0x1C;
                    assert!(corner || !r(a).intersects(r(b)), "{a:?} {b:?}");
                }
            }
        }
    }
}
